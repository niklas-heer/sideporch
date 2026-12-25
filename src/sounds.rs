//! Notification sounds in open tabs. The server decides who hears one,
//! with the same rules as push notifications: `store::recipients` leaves
//! out muted channels and one's own messages, and
//! `notifications::silenced` covers pauses and quiet hours. app.js
//! synthesises the sounds and plays one once, however many tabs are open.

use rusqlite::{Connection, params};

use crate::{
    AppState,
    error::{AppError, AppResult},
    notifications,
    realtime::Event,
    store::{Message, Recipients},
};

/// The sounds app.js can play, with the names people see.
pub const SOUNDS: [(&str, &str); 3] = [("chime", "Chime"), ("knock", "Knock"), ("drop", "Drop")];

/// A person's choice, kept while sounds are off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub enabled: bool,
    /// Every message that notifies, instead of only direct messages and
    /// mentions. That adds replies in threads.
    pub every: bool,
    /// A name from [`SOUNDS`].
    pub sound: String,
}

impl Settings {
    pub fn from_form(enabled: bool, messages: &str, sound: &str) -> Result<Self, &'static str> {
        if !SOUNDS.iter().any(|(name, _)| *name == sound) {
            return Err("Pick one of the sounds.");
        }
        Ok(Self {
            enabled,
            every: match messages {
                "direct" => false,
                "every" => true,
                _ => return Err("Pick which messages play a sound."),
            },
            sound: sound.to_owned(),
        })
    }
}

pub fn settings(conn: &Connection, user_id: i64) -> AppResult<Settings> {
    Ok(conn.query_row(
        "SELECT sounds_enabled, sounds_every, sound FROM users WHERE id = ?1",
        [user_id],
        |row| {
            Ok(Settings {
                enabled: row.get(0)?,
                every: row.get(1)?,
                sound: row.get(2)?,
            })
        },
    )?)
}

pub fn save(conn: &Connection, user_id: i64, settings: &Settings) -> AppResult<()> {
    conn.execute(
        "UPDATE users SET sounds_enabled = ?1, sounds_every = ?2, sound = ?3 WHERE id = ?4",
        params![settings.enabled, settings.every, settings.sound, user_id],
    )?;
    Ok(())
}

/// Tells the open tabs of people who hear about `message` to play their
/// sound, in the background.
pub fn announce(state: &AppState, message: &Message, recipients: &Recipients) {
    let listeners = state.hub.listeners(&recipients.notify, message.channel_id);
    if listeners.is_empty() {
        return;
    }
    // Everything in a direct conversation is addressed to its people.
    let addressed = if recipients.direct {
        listeners.clone()
    } else {
        [recipients.mentioned.as_slice(), &recipients.quoted].concat()
    };
    let (channel_id, id) = (message.channel_id, message.id);
    let state = state.clone();
    tokio::spawn(async move {
        let choices = state
            .db
            .read(move |conn| choices(conn, &listeners, &addressed, crate::now_ms()))
            .await;
        match choices {
            Ok(choices) => publish(&state, channel_id, id, choices),
            Err(error) => tracing::warn!(?error, "could not play notification sounds"),
        }
    });
}

/// The sound of each of `listeners` who wants one for this message now.
fn choices(
    conn: &Connection,
    listeners: &[i64],
    addressed: &[i64],
    now_ms: i64,
) -> AppResult<Vec<(i64, String)>> {
    let json = |ids: &[i64]| serde_json::to_string(ids).map_err(AppError::internal);
    let mut statement = conn.prepare_cached(
        "SELECT id, sound FROM users
         WHERE id IN (SELECT value FROM json_each(?1)) AND sounds_enabled
           AND (sounds_every OR id IN (SELECT value FROM json_each(?2)))",
    )?;
    let wanted = statement
        .query_map([json(listeners)?, json(addressed)?], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<Result<Vec<(i64, String)>, _>>()?;
    let mut choices = Vec::with_capacity(wanted.len());
    for (user, sound) in wanted {
        if !notifications::silenced(conn, user, now_ms)? {
            choices.push((user, sound));
        }
    }
    Ok(choices)
}

/// Sends one event per kind of listener, so `@channel` with a full house
/// doesn't fill everyone's queue of live events.
fn publish(state: &AppState, channel_id: i64, id: i64, choices: Vec<(i64, String)>) {
    let mut groups = std::collections::BTreeMap::<(String, bool), Vec<i64>>::new();
    for (user, sound) in choices {
        let pushed = !state.hub.is_watching(user);
        groups.entry((sound, pushed)).or_default().push(user);
    }
    for ((sound, pushed), people) in groups {
        state.hub.publish_everywhere(
            people,
            &Event::Sound {
                channel_id,
                id,
                sound,
                pushed,
            },
        );
    }
}
