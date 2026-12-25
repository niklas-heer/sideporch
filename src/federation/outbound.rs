//! Telling other servers what happened in shared channels.
//!
//! The host of a channel passes every event on to all its guests, except
//! the one it came from. A guest tells only the host, and only about what
//! happened on the guest itself.

use rusqlite::Connection;

use super::{
    data::{self, Host, Own, Role, ShareStatus},
    events::{Event, FileRef, QuoteRef},
};
use crate::{
    AppState,
    error::AppResult,
    now_ms,
    quotes::Quote,
    store::{self, Author, Message},
};

/// A server to tell about a channel.
#[derive(Debug, Clone, Copy)]
pub struct Target {
    pub instance_id: i64,
    /// The host's id for the channel.
    pub channel: i64,
    /// Which side this server is on.
    pub role: Role,
}

impl Target {
    /// Who hosts the channel, as events say it.
    pub const fn host<'a>(&self, own: &Own<'a>) -> Host<'a> {
        match self.role {
            Role::Host => Host::Us(own.handle),
            Role::Guest => Host::Them,
        }
    }
}

/// Where an event about `channel_id` goes. `from` is the server the event
/// came from, if any.
pub fn targets(conn: &Connection, channel_id: i64, from: Option<i64>) -> AppResult<Vec<Target>> {
    let mut targets = Vec::new();
    for share in data::shares_of(conn, channel_id)? {
        if share.status != ShareStatus::Active {
            continue;
        }
        let channel = match share.role {
            Role::Guest => share.remote_channel_id.filter(|_| from.is_none()),
            Role::Host => (from != Some(share.instance_id)).then_some(channel_id),
        };
        if let Some(channel) = channel {
            targets.push(Target {
                instance_id: share.instance_id,
                channel,
                role: share.role,
            });
        }
    }
    Ok(targets)
}

/// The uid other servers know a message by.
pub fn uid_of(conn: &Connection, own: &Own<'_>, message_id: i64) -> AppResult<String> {
    let remote: Option<String> = conn.query_row(
        "SELECT remote_uid FROM messages WHERE id = ?1",
        [message_id],
        |row| row.get(0),
    )?;
    Ok(remote.unwrap_or_else(|| format!("{}#{message_id}", own.handle)))
}

/// The message here that other servers call `uid`, in `channel_id`.
pub fn resolve(
    conn: &Connection,
    own: &Own<'_>,
    channel_id: i64,
    uid: &str,
) -> AppResult<Option<i64>> {
    use rusqlite::OptionalExtension as _;
    if let Some(id) = uid
        .strip_prefix(own.handle)
        .and_then(|rest| rest.strip_prefix('#'))
        .and_then(|id| id.parse::<i64>().ok())
    {
        return Ok(conn
            .query_row(
                "SELECT id FROM messages WHERE id = ?1 AND channel_id = ?2 AND remote_uid IS NULL",
                [id, channel_id],
                |row| row.get(0),
            )
            .optional()?);
    }
    Ok(conn
        .query_row(
            "SELECT id FROM messages WHERE channel_id = ?1 AND remote_uid = ?2",
            rusqlite::params![channel_id, uid],
            |row| row.get(0),
        )
        .optional()?)
}

/// A message as an event naming `channel` (the host's id).
pub fn message_event(
    conn: &Connection,
    own: &Own<'_>,
    message: &Message,
    channel: i64,
) -> AppResult<Event> {
    let (author, bot) = match &message.author {
        Author::User { id, .. } => (data::person(conn, own, *id)?, None),
        Author::Bot { name, .. } => (None, Some(name.clone())),
        Author::Removed => (None, Some("Someone".to_owned())),
    };
    let parent = match message.parent_id {
        Some(parent) => Some(uid_of(conn, own, parent)?),
        None => None,
    };
    let quote = match &message.quote {
        None => None,
        Some(Quote::Message(original)) => Some(QuoteRef {
            uid: Some(uid_of(conn, own, original.id)?),
            deleted: false,
        }),
        Some(quote) => Some(QuoteRef {
            uid: None,
            deleted: *quote == Quote::Deleted,
        }),
    };
    Ok(Event::Message {
        channel,
        uid: uid_of(conn, own, message.id)?,
        parent,
        author,
        bot,
        body: message.body.clone(),
        slack_format: message.slack_format,
        attachments: message
            .attachments
            .iter()
            .filter_map(|attachment| serde_json::to_value(attachment).ok())
            .collect(),
        files: message
            .files
            .iter()
            .map(|file| FileRef {
                id: file.id,
                name: file.name.clone(),
                mime: file.mime.clone(),
                size: file.size,
            })
            .collect(),
        created_at: message.created_at,
        quote,
    })
}

/// Queues `make(target)` for every server that should hear about something
/// in `channel_id`, and wakes the outbox.
pub async fn tell(
    state: &AppState,
    channel_id: i64,
    from: Option<i64>,
    make: impl Fn(&Connection, &Own<'_>, Target) -> AppResult<Vec<Event>> + Send + 'static,
) -> AppResult<()> {
    let (Some(handle), Some(url)) = (
        state.federation.handle(),
        state.federation.url().map(ToOwned::to_owned),
    ) else {
        return Ok(());
    };
    let queued = state
        .db
        .call(move |conn| {
            let own = Own {
                handle: &handle,
                url: &url,
            };
            enqueue(conn, &own, channel_id, from, make)
        })
        .await?;
    if queued {
        state.federation.wake.notify_one();
    }
    Ok(())
}

/// Queues `make(target)` for every server that should hear about something
/// in `channel_id`. Returns whether there are any.
fn enqueue(
    conn: &Connection,
    own: &Own<'_>,
    channel_id: i64,
    from: Option<i64>,
    make: impl Fn(&Connection, &Own<'_>, Target) -> AppResult<Vec<Event>>,
) -> AppResult<bool> {
    let now = now_ms();
    let targets = targets(conn, channel_id, from)?;
    for target in &targets {
        for event in make(conn, own, *target)? {
            data::enqueue(conn, target.instance_id, target.host(own), event, now)?;
        }
    }
    Ok(!targets.is_empty())
}

/// The message a reply answers, if the guest it goes to may not have it. A
/// guest starts with the recent conversation; when someone answers in an
/// older thread, its first message goes along, or the guest couldn't place
/// the answer. A server that has it already ignores it.
fn missing_root(
    conn: &Connection,
    message: &Message,
    target: Target,
) -> AppResult<Option<Message>> {
    let (Role::Host, Some(root)) = (target.role, message.parent_id) else {
        return Ok(None);
    };
    let since = data::shared_since(conn, message.channel_id, target.instance_id)?;
    Ok(store::message(conn, root)?
        .filter(|root| root.created_at < since)
        .map(|root| {
            if root.deleted {
                Message {
                    body: "*This message was deleted.*".to_owned(),
                    ..root
                }
            } else {
                root
            }
        }))
}

/// Queues a message posted here or on `from` for the other servers in its
/// channel. In the transaction that stores the message, so no message is
/// posted here that they never hear of. Returns whether there are any.
pub fn posted(
    conn: &Connection,
    own: &Own<'_>,
    message: &Message,
    from: Option<i64>,
) -> AppResult<bool> {
    enqueue(conn, own, message.channel_id, from, |conn, own, target| {
        let mut events = Vec::new();
        if let Some(root) = missing_root(conn, message, target)? {
            events.push(message_event(conn, own, &root, target.channel)?);
        }
        events.push(message_event(conn, own, message, target.channel)?);
        Ok(events)
    })
}

/// After a message was edited or deleted, here or on `from`. A deleted
/// message may be gone, so `remote_uid` is what it had before.
pub async fn changed(
    state: &AppState,
    channel_id: i64,
    message_id: i64,
    remote_uid: Option<String>,
    from: Option<i64>,
) {
    if let Err(error) = tell(state, channel_id, from, move |conn, own, target| {
        let channel = target.channel;
        let uid = remote_uid
            .clone()
            .unwrap_or_else(|| format!("{}#{message_id}", own.handle));
        Ok(vec![match store::message(conn, message_id)? {
            Some(message) if !message.deleted => Event::Edited {
                channel,
                uid,
                body: message.body,
            },
            _ => Event::Deleted { channel, uid },
        }])
    })
    .await
    {
        tracing::warn!(%error, "could not pass a change on to other servers");
    }
}

/// After `user_id` added or removed a reaction, here or on `from`.
pub async fn reacted(
    state: &AppState,
    channel_id: i64,
    message_id: i64,
    user_id: i64,
    emoji: String,
    added: bool,
    from: Option<i64>,
) {
    if let Err(error) = tell(state, channel_id, from, move |conn, own, target| {
        let Some(person) = data::person(conn, own, user_id)? else {
            return Ok(Vec::new());
        };
        Ok(vec![Event::Reaction {
            channel: target.channel,
            uid: uid_of(conn, own, message_id)?,
            person,
            emoji: emoji.clone(),
            added,
        }])
    })
    .await
    {
        tracing::warn!(%error, "could not pass a reaction on to other servers");
    }
}

/// After someone joined or left a private shared channel, here or on
/// `from`.
pub async fn membership(
    state: &AppState,
    channel_id: i64,
    user_id: i64,
    joined: bool,
    from: Option<i64>,
) {
    if let Err(error) = tell(state, channel_id, from, move |conn, own, target| {
        let Some(person) = data::person(conn, own, user_id)? else {
            return Ok(Vec::new());
        };
        let channel = target.channel;
        Ok(vec![if joined {
            Event::Joined { channel, person }
        } else {
            Event::Left { channel, person }
        }])
    })
    .await
    {
        tracing::warn!(%error, "could not pass membership on to other servers");
    }
}

/// Everything a guest needs when it takes a channel: its members, if
/// private, and the recent conversation.
pub fn welcome(
    conn: &Connection,
    own: &Own<'_>,
    channel_id: i64,
    private: bool,
) -> AppResult<Vec<Event>> {
    let mut events = Vec::new();
    if private {
        for member in store::members(conn, channel_id)? {
            if let Some(person) = data::person(conn, own, member.id)? {
                events.push(Event::Joined {
                    channel: channel_id,
                    person,
                });
            }
        }
    }
    // The newest 50 conversations, each with its thread, oldest first.
    let mut statement = conn.prepare(
        "SELECT id FROM (SELECT id FROM messages WHERE channel_id = ?1 AND parent_id IS NULL
             AND deleted_at IS NULL ORDER BY id DESC LIMIT 50) ORDER BY id",
    )?;
    let roots: Vec<i64> = statement
        .query_map([channel_id], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    for root in roots {
        let mut thread = vec![root];
        let mut replies = conn.prepare(
            "SELECT id FROM messages WHERE parent_id = ?1 AND deleted_at IS NULL ORDER BY id",
        )?;
        for reply in replies.query_map([root], |row| row.get::<_, i64>(0))? {
            thread.push(reply?);
        }
        for id in thread {
            if let Some(message) = store::message(conn, id)? {
                events.push(message_event(conn, own, &message, channel_id)?);
            }
        }
    }
    Ok(events)
}
