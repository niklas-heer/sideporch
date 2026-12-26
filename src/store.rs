//! Queries over the `SQLite` database. Functions here are synchronous and
//! run inside [`crate::db::Db::call`].

use std::{collections::HashMap, fmt::Write as _};

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::{
    automations::engine::Language,
    db::{Numbered, next_id},
    error::{AppError, AppResult},
    quotes::{Quote, Quoting},
    webhook::Attachment,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelKind {
    Public,
    /// A named channel only its members see.
    Private,
    Direct,
}

#[derive(Debug, Clone)]
pub struct Channel {
    pub id: i64,
    pub kind: ChannelKind,
    pub name: String,
    /// How many people are in a direct conversation, the reader included.
    pub people: i64,
    pub topic: String,
    /// The reader left this public channel, so it is not in their sidebar.
    pub left: bool,
    /// What of it reaches the reader.
    pub hears: Hears,
    pub created_by: Option<i64>,
    /// Who may start threads, reply and react.
    pub posting: Posting,
    /// Whether the reader manages it: they are listed as a manager, or an
    /// admin.
    pub manager: bool,
}

/// What of a channel notifies someone, besides their own threads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Hears {
    /// Every post, mentions or not.
    Every,
    /// Posts that mention or quote them, and `@channel`.
    #[default]
    Mentions,
    /// Muted: only mentions by name, and no unread marks.
    Nothing,
}

impl Hears {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "every" => Some(Self::Every),
            "mentions" => Some(Self::Mentions),
            "nothing" => Some(Self::Nothing),
            _ => None,
        }
    }
}

/// Who may do something in a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Policy {
    #[default]
    Everyone,
    Managers,
}

impl Policy {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "everyone" => Some(Self::Everyone),
            "managers" => Some(Self::Managers),
            _ => None,
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Everyone => "everyone",
            Self::Managers => "managers",
        }
    }
}

/// A channel's rules for new posts, thread replies and reactions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Posting {
    pub post: Policy,
    pub reply: Policy,
    pub react: Policy,
}

impl Channel {
    /// A direct conversation with more than two people.
    pub fn is_group(&self) -> bool {
        self.kind == ChannelKind::Direct && self.people > 2
    }

    const fn allows(&self, policy: Policy) -> bool {
        matches!(policy, Policy::Everyone) || self.manager
    }

    /// Whether the reader may write here: a new post, or a thread reply.
    pub const fn may_write(&self, reply: bool) -> bool {
        self.allows(if reply {
            self.posting.reply
        } else {
            self.posting.post
        })
    }

    pub const fn may_react(&self) -> bool {
        self.allows(self.posting.react)
    }

    /// Why the reader can't write, for error messages.
    pub fn write_refusal(&self, reply: bool) -> String {
        if reply {
            format!(
                "Only the managers of #{} reply in threads there.",
                self.name
            )
        } else if self.posting.reply == Policy::Everyone {
            format!(
                "Only the managers of #{} start new posts. Reply in a thread instead.",
                self.name
            )
        } else {
            format!("Only the managers of #{} post there.", self.name)
        }
    }
}

#[derive(Debug, Clone)]
pub struct SidebarItem {
    pub channel_id: i64,
    pub label: String,
    pub unread: bool,
    pub muted: bool,
    pub look: SidebarLook,
}

/// Which icon a sidebar entry gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarLook {
    Channel,
    Private,
    /// Only managers start new posts.
    Announcement,
    Direct,
    /// A direct conversation with more than two people.
    Group,
}

#[derive(Debug, Clone)]
pub struct Sidebar {
    pub channels: Vec<SidebarItem>,
    pub direct: Vec<SidebarItem>,
    /// Whether there are mentions or replies the person hasn't seen.
    pub activity: bool,
    /// A reminder to update Sideporch, for admins.
    pub update: Option<crate::updates::Notice>,
    /// Whether the last backup failed, for admins.
    pub backup_failed: bool,
    /// A trust level the person reached and hasn't been told about, with
    /// what it lets them do.
    pub level_up: Option<(u8, Vec<&'static str>)>,
    /// On a demo server: when it starts over.
    pub demo: Option<String>,
    /// "Paused until 14:30" while the person has paused notifications.
    pub paused: Option<String>,
    /// Whether the person turned notification sounds on.
    pub sounds: bool,
    /// The version whose news the person hasn't looked at.
    pub news: Option<crate::updates::Version>,
}

#[derive(Debug, Clone)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub is_admin: bool,
    pub avatar_file_id: Option<i64>,
    pub status_emoji: String,
    pub status_text: String,
    pub bio: String,
    pub links: Vec<ProfileLink>,
    /// Shortcode names, in the order the person chose.
    pub favorite_emoji: Vec<String>,
    pub created_at: i64,
    /// Deactivated people can't sign in and get no notifications.
    pub deactivated: bool,
    /// For someone on a connected server: its handle, like `chat.example.org`.
    pub server: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct ProfileLink {
    pub label: String,
    pub url: String,
}

const USER_COLUMNS: &str = "id, username, display_name, is_admin, avatar_file_id, status_emoji, \
     status_text, bio, links, favorite_emoji, created_at, deactivated_at IS NOT NULL, \
     (SELECT handle FROM instances WHERE instances.id = users.instance_id)";

fn user_from_row(row: &Row<'_>) -> rusqlite::Result<User> {
    let links: String = row.get(8)?;
    let favorites: String = row.get(9)?;
    Ok(User {
        id: row.get(0)?,
        username: row.get(1)?,
        display_name: row.get(2)?,
        is_admin: row.get(3)?,
        avatar_file_id: row.get(4)?,
        status_emoji: row.get(5)?,
        status_text: row.get(6)?,
        bio: row.get(7)?,
        links: serde_json::from_str(&links).unwrap_or_default(),
        favorite_emoji: favorites
            .split_whitespace()
            .map(ToOwned::to_owned)
            .collect(),
        created_at: row.get(10)?,
        deactivated: row.get(11)?,
        server: row.get(12)?,
    })
}

pub fn user(conn: &Connection, id: i64) -> AppResult<Option<User>> {
    Ok(conn
        .query_row(
            &format!("SELECT {USER_COLUMNS} FROM users WHERE id = ?1"),
            [id],
            user_from_row,
        )
        .optional()?)
}

/// What someone can change about their profile.
pub struct ProfileEdit {
    pub display_name: String,
    pub status_emoji: String,
    pub status_text: String,
    pub bio: String,
    pub links: Vec<ProfileLink>,
    pub favorite_emoji: Vec<String>,
}

pub fn update_profile(conn: &Connection, id: i64, edit: &ProfileEdit) -> AppResult<()> {
    let links = serde_json::to_string(&edit.links).map_err(crate::error::AppError::internal)?;
    conn.execute(
        "UPDATE users SET display_name = ?1, status_emoji = ?2, status_text = ?3, bio = ?4,
             links = ?5, favorite_emoji = ?6 WHERE id = ?7",
        params![
            edit.display_name,
            edit.status_emoji,
            edit.status_text,
            edit.bio,
            links,
            edit.favorite_emoji.join(" "),
            id
        ],
    )?;
    Ok(())
}

/// Someone's theme and appearance; empty values mean the team's default.
pub fn set_user_appearance(
    conn: &Connection,
    id: i64,
    theme: &str,
    appearance: &str,
) -> AppResult<()> {
    conn.execute(
        "UPDATE users SET theme = ?1, appearance = ?2 WHERE id = ?3",
        params![theme, appearance, id],
    )?;
    Ok(())
}

/// Someone's own theme and appearance, empty when they use the default.
pub fn user_appearance(conn: &Connection, id: i64) -> AppResult<(String, String)> {
    Ok(conn.query_row(
        "SELECT theme, appearance FROM users WHERE id = ?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?)
}

pub fn set_avatar(conn: &Connection, id: i64, file_id: Option<i64>) -> AppResult<()> {
    conn.execute(
        "UPDATE users SET avatar_file_id = ?1 WHERE id = ?2",
        params![file_id, id],
    )?;
    Ok(())
}

/// The emoji the picker shows first for someone: their favorites, or else
/// the ones they use most, filled up with popular defaults.
pub fn picker_emoji(conn: &Connection, user_id: i64) -> AppResult<Vec<String>> {
    const SHOWN: usize = 12;
    let favorites: String = conn
        .query_row(
            "SELECT favorite_emoji FROM users WHERE id = ?1",
            [user_id],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or_default();
    let mut names: Vec<String> = favorites
        .split_whitespace()
        .map(ToOwned::to_owned)
        .collect();
    if names.is_empty() {
        names = most_used_emoji(conn, user_id, 12)?;
        for (name, _) in crate::markup::BUILTIN_EMOJI {
            if names.len() >= SHOWN {
                break;
            }
            if !names.iter().any(|known| known == name) {
                names.push((*name).to_owned());
            }
        }
    }
    Ok(names)
}

/// The emoji someone reacted with most, most used first.
pub fn most_used_emoji(conn: &Connection, user_id: i64, limit: u32) -> AppResult<Vec<String>> {
    let mut statement = conn.prepare(
        "SELECT emoji FROM reactions WHERE user_id = ?1
         GROUP BY emoji ORDER BY COUNT(*) DESC, MAX(created_at) DESC LIMIT ?2",
    )?;
    let names = statement.query_map(params![user_id, limit], |row| row.get(0))?;
    Ok(names.collect::<Result<_, _>>()?)
}

#[derive(Debug, Clone)]
pub enum Author {
    User {
        id: i64,
        display_name: String,
        avatar: Option<i64>,
        status_emoji: String,
    },
    Bot {
        name: String,
        icon: Option<String>,
    },
    Removed,
}

#[derive(Debug, Clone)]
pub struct Message {
    pub id: i64,
    pub channel_id: i64,
    pub parent_id: Option<i64>,
    pub author: Author,
    pub body: String,
    /// Written in Slack's mrkdwn by a webhook; everything else is Markdown.
    pub slack_format: bool,
    /// A GIF from a GIF service, shown from the service's own URL.
    pub gif: Option<Gif>,
    pub attachments: Vec<Attachment>,
    pub created_at: i64,
    pub reply_count: i64,
    pub files: Vec<FileRef>,
    pub reactions: Vec<Reaction>,
    pub edited_at: Option<i64>,
    /// Set when a message with replies was deleted; its thread stays.
    pub deleted: bool,
    /// Who pinned it, if it is pinned.
    pub pinned_by: Option<String>,
    /// What its first link shows.
    pub preview: Option<LinkPreview>,
    pub poll: Option<Poll>,
    /// Buttons an automation put under its message.
    pub buttons: Vec<Button>,
    /// The automation that posted it.
    pub automation_id: Option<i64>,
    /// The message it answers, if it quotes one.
    pub quote: Option<Quote>,
}

/// A poll: the message text is its question.
#[derive(Debug, Clone, Default)]
pub struct Poll {
    pub kind: crate::polls::Kind,
    pub options: Vec<PollOption>,
    /// Everyone's ranking, in ranked polls.
    pub ballots: Vec<Ballot>,
    pub closed: bool,
}

/// An option and who picked it. In ranked polls, who ranked it first.
#[derive(Debug, Clone, Default)]
pub struct PollOption {
    pub label: String,
    pub voters: Vec<i64>,
    pub names: Vec<String>,
}

/// One person's ranking: option indexes, favorite first.
#[derive(Debug, Clone, Default)]
pub struct Ballot {
    pub user_id: i64,
    pub name: String,
    pub ranking: Vec<usize>,
}

impl Poll {
    /// How many people voted.
    pub fn voters(&self) -> usize {
        match self.kind {
            crate::polls::Kind::Ranked => self.ballots.len(),
            crate::polls::Kind::Single => {
                self.options.iter().map(|option| option.voters.len()).sum()
            }
            crate::polls::Kind::Multiple => {
                let mut everyone: Vec<i64> = self
                    .options
                    .iter()
                    .flat_map(|option| option.voters.iter().copied())
                    .collect();
                everyone.sort_unstable();
                everyone.dedup();
                everyone.len()
            }
        }
    }

    /// Counts a ranked poll.
    pub fn outcome(&self) -> crate::polls::Outcome {
        let ballots: Vec<Vec<usize>> = self
            .ballots
            .iter()
            .map(|ballot| ballot.ranking.clone())
            .collect();
        crate::polls::instant_runoff(self.options.len(), &ballots)
    }

    pub fn ballot_of(&self, user_id: i64) -> Option<&Ballot> {
        self.ballots.iter().find(|ballot| ballot.user_id == user_id)
    }
}

/// A button under an automation's message. Clicking it tells the
/// automation, with `value`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct Button {
    pub label: String,
    pub value: String,
    /// `primary`, `danger`, or empty.
    #[serde(default)]
    pub style: String,
}

/// The title, description and image of a linked page.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct LinkPreview {
    pub url: String,
    pub title: String,
    pub description: Option<String>,
    pub image: Option<String>,
    pub site: Option<String>,
}

/// A GIF from a GIF service. Its media stays at the service's URLs, as the
/// service's terms require.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct Gif {
    pub provider: String,
    pub id: String,
    pub title: String,
    pub url: String,
    pub width: u32,
    pub height: u32,
}

/// A file attached to a message. The bytes are served from `/files/{id}`.
#[derive(Debug, Clone)]
pub struct FileRef {
    pub id: i64,
    pub name: String,
    pub mime: String,
    pub size: i64,
    /// The width and height a video is shown at.
    pub video_size: Option<(u32, u32)>,
}

/// Everyone who reacted to a message with one emoji.
#[derive(Debug, Clone)]
pub struct Reaction {
    pub emoji: String,
    pub user_ids: Vec<i64>,
    pub names: Vec<String>,
    /// Names of automations that reacted.
    pub bots: Vec<String>,
}

impl Reaction {
    pub const fn count(&self) -> usize {
        self.user_ids.len().saturating_add(self.bots.len())
    }
}

pub struct NewMessage<'a> {
    pub channel_id: i64,
    pub parent_id: Option<i64>,
    pub user_id: Option<i64>,
    pub webhook_id: Option<i64>,
    pub bot_name: Option<&'a str>,
    pub bot_icon: Option<&'a str>,
    /// The bot account that posted it through the API, if any.
    pub bot_id: Option<i64>,
    pub automation_id: Option<i64>,
    pub body: &'a str,
    pub attachments: &'a [Attachment],
    pub files: &'a [i64],
    pub gif: Option<&'a Gif>,
    /// A poll; the body is its question.
    pub poll: Option<&'a crate::polls::Spec>,
    pub buttons: &'a [Button],
    pub created_at: i64,
    /// The browser's id for the send, kept so a retry is stored once.
    pub client_nonce: Option<&'a str>,
    /// The message it answers, if any.
    pub quote: Option<Quoting>,
}

#[derive(Debug, Clone)]
pub struct Invite {
    pub token: String,
    pub created_by: String,
    pub expires_at: i64,
    pub uses: i64,
}

#[derive(Debug, Clone)]
pub struct Webhook {
    pub id: i64,
    pub channel_id: i64,
    pub name: String,
    pub token: String,
}

// Users

pub fn user_count(conn: &Connection) -> AppResult<i64> {
    Ok(conn.query_row("SELECT COUNT(*) FROM users", [], |row| row.get(0))?)
}

pub fn username_taken(conn: &Connection, username: &str) -> AppResult<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM users WHERE username = ?1",
            [username],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

pub fn create_user(
    conn: &Connection,
    username: &str,
    display_name: &str,
    password_hash: &str,
    is_admin: bool,
    now: i64,
) -> AppResult<i64> {
    conn.execute(
        "INSERT INTO users (username, display_name, password_hash, is_admin, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![username, display_name, password_hash, is_admin, now],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Returns the user's id and password hash.
pub fn login_record(conn: &Connection, username: &str) -> AppResult<Option<(i64, String)>> {
    Ok(conn
        .query_row(
            "SELECT id, password_hash FROM users WHERE username = ?1 AND deactivated_at IS NULL",
            [username],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

/// Everyone with an account here; people from other servers aren't listed.
pub fn users(conn: &Connection) -> AppResult<Vec<User>> {
    let mut statement = conn.prepare(&format!(
        "SELECT {USER_COLUMNS} FROM users WHERE instance_id IS NULL ORDER BY display_name COLLATE NOCASE"
    ))?;
    let rows = statement.query_map([], user_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn user_exists(conn: &Connection, id: i64) -> AppResult<bool> {
    Ok(conn
        .query_row("SELECT 1 FROM users WHERE id = ?1", [id], |_| Ok(()))
        .optional()?
        .is_some())
}

pub fn delete_expired_sessions(conn: &Connection, now: i64) -> AppResult<usize> {
    conn.execute("DELETE FROM password_resets WHERE expires_at <= ?1", [now])?;
    let expired = conn.execute("DELETE FROM sessions WHERE expires_at <= ?1", [now])?;
    // Subscriptions from before they belonged to a session end with their
    // person's last one.
    conn.execute(
        "DELETE FROM push_subscriptions
         WHERE session IS NULL AND user_id NOT IN (SELECT user_id FROM sessions)",
        [],
    )?;
    Ok(expired)
}

pub fn password_hash(conn: &Connection, user_id: i64) -> AppResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT password_hash FROM users WHERE id = ?1",
            [user_id],
            |row| row.get(0),
        )
        .optional()?)
}

/// Sets a new password, which also ends recovering the account.
pub fn set_password(conn: &Connection, user_id: i64, hash: &str) -> AppResult<()> {
    conn.execute(
        "UPDATE users SET password_hash = ?1, recovering_since = NULL WHERE id = ?2",
        params![hash, user_id],
    )?;
    conn.execute("DELETE FROM password_resets WHERE user_id = ?1", [user_id])?;
    conn.execute(
        "DELETE FROM login_links WHERE user_id = ?1 AND purpose = 'reset'",
        [user_id],
    )?;
    Ok(())
}

/// Signs someone out everywhere, except the session with `keep`.
/// Their push subscriptions go too, so a device that is signed out shows
/// nothing any more. Callers with a running server also tell its
/// connections, with [`crate::realtime::Hub::sessions_ended`].
pub fn end_sessions(conn: &Connection, user_id: i64, keep: Option<&[u8]>) -> AppResult<()> {
    conn.execute(
        "DELETE FROM sessions WHERE user_id = ?1 AND token_hash IS NOT ?2",
        params![user_id, keep],
    )?;
    // Subscriptions from before they belonged to a session.
    conn.execute(
        "DELETE FROM push_subscriptions WHERE user_id = ?1 AND session IS NULL",
        [user_id],
    )?;
    Ok(())
}

/// Replaces any earlier reset link for the user with a new one.
pub fn create_password_reset(
    conn: &Connection,
    token_hash: &[u8],
    user_id: i64,
    created_by: Option<i64>,
    now: i64,
    expires_at: i64,
) -> AppResult<()> {
    conn.execute("DELETE FROM password_resets WHERE user_id = ?1", [user_id])?;
    conn.execute(
        "INSERT INTO password_resets (token_hash, user_id, created_by, created_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![token_hash, user_id, created_by, now, expires_at],
    )?;
    Ok(())
}

/// Who a valid reset link is for.
pub fn password_reset_user(
    conn: &Connection,
    token_hash: &[u8],
    now: i64,
) -> AppResult<Option<User>> {
    let user_id: Option<i64> = conn
        .query_row(
            "SELECT u.id FROM users u WHERE u.deactivated_at IS NULL AND u.id IN (
                 SELECT r.user_id FROM password_resets r WHERE r.token_hash = ?1 AND r.expires_at > ?2
                 UNION ALL
                 SELECT l.user_id FROM login_links l
                 WHERE l.token_hash = ?1 AND l.purpose = 'reset' AND l.expires_at > ?2
                   -- While the server recovers the account, emailed links
                   -- can't stand in for its reset link.
                   AND NOT EXISTS (SELECT 1 FROM users r
                       WHERE r.id = l.user_id AND r.recovering_since IS NOT NULL))",
            params![token_hash, now],
            |row| row.get(0),
        )
        .optional()?;
    user_id.map_or(Ok(None), |id| user(conn, id))
}

/// Deactivates someone, signing them out everywhere, or reactivates them.
pub fn set_deactivated(conn: &Connection, user_id: i64, at: Option<i64>) -> AppResult<()> {
    conn.execute(
        "UPDATE users SET deactivated_at = ?1 WHERE id = ?2",
        params![at, user_id],
    )?;
    if at.is_some() {
        end_sessions(conn, user_id, None)?;
        conn.execute(
            "DELETE FROM push_subscriptions WHERE user_id = ?1",
            [user_id],
        )?;
        conn.execute("DELETE FROM password_resets WHERE user_id = ?1", [user_id])?;
    }
    Ok(())
}

pub fn set_admin(conn: &Connection, user_id: i64, is_admin: bool) -> AppResult<()> {
    conn.execute(
        "UPDATE users SET is_admin = ?1 WHERE id = ?2",
        params![is_admin, user_id],
    )?;
    Ok(())
}

// Channels

/// Whether `?{n}` may read channel `c`: public channels are open to
/// everyone; private channels and direct messages to their members.
fn can_read(user_param: u8) -> String {
    format!(
        "((c.kind = 'public' AND c.private = 0) OR EXISTS (
             SELECT 1 FROM channel_members cm WHERE cm.channel_id = c.id AND cm.user_id = ?{user_param}))"
    )
}

pub fn create_channel(
    conn: &Connection,
    name: &str,
    private: bool,
    created_by: i64,
    now: i64,
) -> AppResult<i64> {
    let id = next_id(conn, Numbered::Channels)?;
    conn.execute(
        "INSERT INTO channels (id, kind, name, private, created_by, created_at) VALUES (?1, 'public', ?2, ?3, ?4, ?5)",
        params![id, name, private, created_by, now],
    )?;
    if private {
        add_member(conn, id, created_by)?;
    }
    set_manager(conn, id, created_by, true)?;
    Ok(id)
}

/// Whether any channel, public or private, has `name`.
pub fn channel_name_taken(conn: &Connection, name: &str) -> AppResult<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM channels WHERE kind = 'public' AND name = ?1",
            [name],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// `channel_id` if it is a public channel.
pub fn public_channel(conn: &Connection, channel_id: i64) -> AppResult<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT id FROM channels WHERE kind = 'public' AND private = 0 AND id = ?1",
            [channel_id],
            |row| row.get(0),
        )
        .optional()?)
}

/// Names of all public channels, alphabetically.
pub fn public_channel_names(conn: &Connection) -> AppResult<Vec<String>> {
    let mut statement = conn
        .prepare("SELECT name FROM channels WHERE kind = 'public' AND private = 0 ORDER BY name")?;
    let names = statement.query_map([], |row| row.get(0))?;
    Ok(names.collect::<Result<_, _>>()?)
}

pub fn public_channel_id(conn: &Connection, name: &str) -> AppResult<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT id FROM channels WHERE kind = 'public' AND private = 0 AND name = ?1",
            [name],
            |row| row.get(0),
        )
        .optional()?)
}

pub fn set_topic(conn: &Connection, channel_id: i64, topic: &str) -> AppResult<()> {
    conn.execute(
        "UPDATE channels SET topic = ?1 WHERE id = ?2",
        params![topic, channel_id],
    )?;
    Ok(())
}

/// Returns the channel if `user_id` may read it. Private channels and
/// direct conversations are visible to their members only.
pub fn channel_for(conn: &Connection, channel_id: i64, user_id: i64) -> AppResult<Option<Channel>> {
    let channel = conn
        .query_row(
            &format!(
                "SELECT c.id, c.kind, c.name, c.topic,
                    (SELECT COUNT(*) FROM channel_members g WHERE g.channel_id = c.id),
                    c.private, COALESCE(p.hidden, 0), COALESCE(p.muted, 0), COALESCE(p.every, 0), c.created_by,
                    c.post_policy, c.reply_policy, c.react_policy,
                    COALESCE((SELECT is_admin FROM users WHERE id = ?2), 0)
                        OR EXISTS (SELECT 1 FROM channel_managers cm2 WHERE cm2.channel_id = c.id AND cm2.user_id = ?2)
                 FROM channels c
                 LEFT JOIN channel_prefs p ON p.channel_id = c.id AND p.user_id = ?2
                 WHERE c.id = ?1 AND {}",
                can_read(2)
            ),
            params![channel_id, user_id],
            |row| {
                let kind: String = row.get(1)?;
                let name: Option<String> = row.get(2)?;
                let people: i64 = row.get(4)?;
                let private: bool = row.get(5)?;
                // A direct conversation's label is worked out from its members below.
                let (kind, name) = if kind == "dm" {
                    (ChannelKind::Direct, String::new())
                } else if private {
                    (ChannelKind::Private, name.unwrap_or_default())
                } else {
                    (ChannelKind::Public, name.unwrap_or_default())
                };
                Ok(Channel {
                    id: row.get(0)?,
                    kind,
                    name,
                    people,
                    topic: row.get(3)?,
                    left: row.get(6)?,
                    hears: match (row.get(7)?, row.get(8)?) {
                        (true, _) => Hears::Nothing,
                        (false, true) => Hears::Every,
                        (false, false) => Hears::Mentions,
                    },
                    created_by: row.get(9)?,
                    // Direct conversations have no rules.
                    posting: if kind == ChannelKind::Direct {
                        Posting::default()
                    } else {
                        Posting {
                            post: Policy::parse(&row.get::<_, String>(10)?).unwrap_or_default(),
                            reply: Policy::parse(&row.get::<_, String>(11)?).unwrap_or_default(),
                            react: Policy::parse(&row.get::<_, String>(12)?).unwrap_or_default(),
                        }
                    },
                    manager: row.get(13)?,
                })
            },
        )
        .optional()?;
    match channel {
        Some(mut channel) => {
            if channel.kind == ChannelKind::Direct {
                channel.name = direct_label(conn, channel_id, user_id)?;
            }
            Ok(Some(channel))
        }
        None => Ok(None),
    }
}

/// The people in a direct conversation other than `user_id`, by name.
pub fn direct_names(conn: &Connection, channel_id: i64, user_id: i64) -> AppResult<Vec<String>> {
    let mut statement = conn.prepare(
        "SELECT u.display_name FROM channel_members m JOIN users u ON u.id = m.user_id
         WHERE m.channel_id = ?1 AND m.user_id != ?2
         ORDER BY u.display_name COLLATE NOCASE",
    )?;
    let names = statement
        .query_map(params![channel_id, user_id], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(names)
}

/// What a direct conversation is called to `user_id`: the other people's
/// names, or the person's own name with "(you)" for notes to self.
pub fn direct_label(conn: &Connection, channel_id: i64, user_id: i64) -> AppResult<String> {
    let names = direct_names(conn, channel_id, user_id)?;
    if names.is_empty() {
        let me: String = conn.query_row(
            "SELECT display_name FROM users WHERE id = ?1",
            [user_id],
            |row| row.get(0),
        )?;
        return Ok(format!("{me} (you)"));
    }
    Ok(join_names(&names))
}

/// Names as a sentence: "Ada", "Ada and Grace", "Ada, Grace and Linus". Past
/// three, the rest become a count, so a long group stays short in the
/// sidebar.
pub fn join_names(names: &[String]) -> String {
    const SHOWN: usize = 3;
    let rest = names.len().saturating_sub(SHOWN);
    let mut shown: Vec<&str> = names.iter().take(SHOWN).map(String::as_str).collect();
    if rest > 0 {
        return format!("{} and {rest} more", shown.join(", "));
    }
    match shown.pop() {
        None => String::new(),
        Some(last) if shown.is_empty() => last.to_owned(),
        Some(last) => format!("{} and {last}", shown.join(", ")),
    }
}

pub fn set_posting(conn: &Connection, channel_id: i64, posting: Posting) -> AppResult<()> {
    conn.execute(
        "UPDATE channels SET post_policy = ?1, reply_policy = ?2, react_policy = ?3 WHERE id = ?4",
        params![
            posting.post.key(),
            posting.reply.key(),
            posting.react.key(),
            channel_id
        ],
    )?;
    Ok(())
}

/// A channel's managers, not counting admins.
pub fn channel_managers(conn: &Connection, channel_id: i64) -> AppResult<Vec<User>> {
    let mut statement = conn.prepare(&format!(
        "SELECT {USER_COLUMNS} FROM users WHERE id IN
         (SELECT user_id FROM channel_managers WHERE channel_id = ?1)
         ORDER BY display_name COLLATE NOCASE"
    ))?;
    let managers = statement.query_map([channel_id], user_from_row)?;
    Ok(managers.collect::<Result<_, _>>()?)
}

pub fn set_manager(
    conn: &Connection,
    channel_id: i64,
    user_id: i64,
    manager: bool,
) -> AppResult<()> {
    if manager {
        conn.execute(
            "INSERT OR IGNORE INTO channel_managers (channel_id, user_id) VALUES (?1, ?2)",
            params![channel_id, user_id],
        )?;
    } else {
        conn.execute(
            "DELETE FROM channel_managers WHERE channel_id = ?1 AND user_id = ?2",
            params![channel_id, user_id],
        )?;
    }
    Ok(())
}

/// Members who receive live updates for a private channel or a direct
/// conversation, or `None` for a public channel that everyone can read.
pub fn audience(conn: &Connection, channel_id: i64) -> AppResult<Option<Vec<i64>>> {
    let (kind, private): (String, bool) = conn.query_row(
        "SELECT kind, private FROM channels WHERE id = ?1",
        [channel_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if kind != "dm" && !private {
        return Ok(None);
    }
    // Someone deactivated stays a member, in case they come back, but gets
    // nothing meanwhile.
    let mut statement = conn.prepare(
        "SELECT cm.user_id FROM channel_members cm JOIN users u ON u.id = cm.user_id
         WHERE cm.channel_id = ?1 AND u.deactivated_at IS NULL",
    )?;
    let audience = statement
        .query_map([channel_id], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(Some(audience))
}

/// People in a private channel or a direct conversation.
pub fn members(conn: &Connection, channel_id: i64) -> AppResult<Vec<User>> {
    let mut statement = conn.prepare(&format!(
        "SELECT {USER_COLUMNS} FROM users WHERE id IN
         (SELECT user_id FROM channel_members WHERE channel_id = ?1)
         ORDER BY display_name COLLATE NOCASE"
    ))?;
    let members = statement.query_map([channel_id], user_from_row)?;
    Ok(members.collect::<Result<_, _>>()?)
}

pub fn add_member(conn: &Connection, channel_id: i64, user_id: i64) -> AppResult<()> {
    conn.execute(
        "INSERT OR IGNORE INTO channel_members (channel_id, user_id) VALUES (?1, ?2)",
        params![channel_id, user_id],
    )?;
    Ok(())
}

pub fn remove_member(conn: &Connection, channel_id: i64, user_id: i64) -> AppResult<()> {
    conn.execute(
        "DELETE FROM channel_members WHERE channel_id = ?1 AND user_id = ?2",
        params![channel_id, user_id],
    )?;
    Ok(())
}

/// Leaves (hides) or rejoins a public channel for one person.
pub fn set_channel_hidden(
    conn: &Connection,
    user_id: i64,
    channel_id: i64,
    hidden: bool,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO channel_prefs (user_id, channel_id, hidden) VALUES (?1, ?2, ?3)
         ON CONFLICT (user_id, channel_id) DO UPDATE SET hidden = excluded.hidden",
        params![user_id, channel_id, hidden],
    )?;
    Ok(())
}

pub fn set_channel_muted(
    conn: &Connection,
    user_id: i64,
    channel_id: i64,
    muted: bool,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO channel_prefs (user_id, channel_id, muted) VALUES (?1, ?2, ?3)
         ON CONFLICT (user_id, channel_id) DO UPDATE SET muted = excluded.muted",
        params![user_id, channel_id, muted],
    )?;
    Ok(())
}

/// Sets what of a channel notifies someone.
pub fn set_channel_hears(
    conn: &Connection,
    user_id: i64,
    channel_id: i64,
    hears: Hears,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO channel_prefs (user_id, channel_id, muted, every) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (user_id, channel_id) DO UPDATE SET muted = excluded.muted, every = excluded.every",
        params![
            user_id,
            channel_id,
            hears == Hears::Nothing,
            hears == Hears::Every
        ],
    )?;
    Ok(())
}

/// A channel in the directory.
pub struct DirectoryEntry {
    pub id: i64,
    pub name: String,
    pub topic: String,
    pub private: bool,
    /// For public channels: whether it is in the person's sidebar.
    pub joined: bool,
    pub messages: i64,
}

/// Every public channel, and the private ones `user_id` is in.
pub fn channel_directory(conn: &Connection, user_id: i64) -> AppResult<Vec<DirectoryEntry>> {
    let mut statement = conn.prepare(&format!(
        "SELECT c.id, c.name, c.topic, c.private, NOT COALESCE(p.hidden, 0),
                (SELECT COUNT(*) FROM messages m WHERE m.channel_id = c.id)
         FROM channels c LEFT JOIN channel_prefs p ON p.channel_id = c.id AND p.user_id = ?1
         WHERE c.kind = 'public' AND {}
         ORDER BY c.name COLLATE NOCASE",
        can_read(1)
    ))?;
    let entries = statement.query_map([user_id], |row| {
        Ok(DirectoryEntry {
            id: row.get(0)?,
            name: row.get(1)?,
            topic: row.get(2)?,
            private: row.get(3)?,
            joined: row.get(4)?,
            messages: row.get(5)?,
        })
    })?;
    Ok(entries.collect::<Result<_, _>>()?)
}

/// Most people in one direct conversation, its creator included.
pub const MAX_DIRECT_MEMBERS: usize = 9;

/// The key that names a direct conversation: its members' ids, sorted and
/// without repeats, joined by `:`. So the same people always find the same
/// conversation. Notes to self keep the `id:id` form that two-person keys
/// have always used.
pub fn direct_key(members: &[i64]) -> String {
    let mut ids = members.to_vec();
    ids.sort_unstable();
    ids.dedup();
    if let [only] = ids.as_slice() {
        return format!("{only}:{only}");
    }
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(":")
}

/// Whether a conversation already exists between exactly these people.
pub fn direct_channel_exists(conn: &Connection, members: &[i64]) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM channels WHERE dm_key = ?1)",
        [direct_key(members)],
        |row| row.get(0),
    )?)
}

/// Finds or creates the direct conversation between two users.
pub fn direct_channel(conn: &mut Connection, user: i64, other: i64, now: i64) -> AppResult<i64> {
    open_direct(conn, user, &[user, other], now)
}

/// Finds or creates a direct conversation with `creator` and `others`, who
/// must all be accounts on this server that can sign in. Membership is fixed
/// from here on.
pub fn group_direct_channel(
    conn: &mut Connection,
    creator: i64,
    others: &[i64],
    now: i64,
) -> AppResult<i64> {
    let mut members: Vec<i64> = others.to_vec();
    members.push(creator);
    members.sort_unstable();
    members.dedup();
    if members.len() < 2 {
        return Err(AppError::bad_request("Choose at least one other person."));
    }
    if members.len() > MAX_DIRECT_MEMBERS {
        return Err(AppError::bad_request(format!(
            "A conversation can have up to {MAX_DIRECT_MEMBERS} people, you included."
        )));
    }
    for member in members.iter().copied().filter(|id| *id != creator) {
        let row: Option<(Option<i64>, Option<i64>)> = conn
            .query_row(
                "SELECT instance_id, deactivated_at FROM users WHERE id = ?1",
                [member],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        match row {
            None => return Err(AppError::NotFound),
            Some((Some(_), _)) => {
                return Err(AppError::bad_request(
                    "People from other servers can't join a group conversation yet.",
                ));
            }
            Some((None, Some(_))) => {
                return Err(AppError::bad_request(
                    "Deactivated accounts can't join a conversation.",
                ));
            }
            Some((None, None)) => {}
        }
    }
    open_direct(conn, creator, &members, now)
}

/// Returns the conversation for `members`, creating it on first use.
/// `members` includes `creator` and holds distinct, checked people.
fn open_direct(conn: &mut Connection, creator: i64, members: &[i64], now: i64) -> AppResult<i64> {
    let key = direct_key(members);
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let existing: Option<i64> = tx
        .query_row("SELECT id FROM channels WHERE dm_key = ?1", [&key], |row| {
            row.get(0)
        })
        .optional()?;
    let id = if let Some(id) = existing {
        id
    } else {
        let id = next_id(&tx, Numbered::Channels)?;
        tx.execute(
            "INSERT INTO channels (id, kind, dm_key, created_by, created_at) VALUES (?1, 'dm', ?2, ?3, ?4)",
            params![id, key, creator, now],
        )?;
        for member in members {
            tx.execute(
                "INSERT OR IGNORE INTO channel_members (channel_id, user_id) VALUES (?1, ?2)",
                params![id, member],
            )?;
        }
        id
    };
    tx.commit()?;
    Ok(id)
}

pub fn sidebar(conn: &Connection, user_id: i64) -> AppResult<Sidebar> {
    let unread = "COALESCE((SELECT MAX(m.id) FROM messages m WHERE m.channel_id = c.id), 0)
                  > COALESCE((SELECT r.last_read_id FROM reads r WHERE r.channel_id = c.id AND r.user_id = ?1), 0)";
    // Public channels someone left stay out; muted ones never look unread.
    let mut statement = conn.prepare(&format!(
        "SELECT c.id, c.name, {unread} AND NOT COALESCE(p.muted, 0), c.private, COALESCE(p.muted, 0),
                c.post_policy = 'managers'
         FROM channels c LEFT JOIN channel_prefs p ON p.channel_id = c.id AND p.user_id = ?1
         WHERE c.kind = 'public' AND NOT COALESCE(p.hidden, 0) AND {}
         ORDER BY c.name COLLATE NOCASE",
        can_read(1)
    ))?;
    let channels = statement
        .query_map([user_id], |row| {
            Ok(SidebarItem {
                channel_id: row.get(0)?,
                label: row.get(1)?,
                unread: row.get(2)?,
                muted: row.get(4)?,
                look: if row.get(3)? {
                    SidebarLook::Private
                } else if row.get(5)? {
                    SidebarLook::Announcement
                } else {
                    SidebarLook::Channel
                },
            })
        })?
        .collect::<Result<_, _>>()?;
    let mut statement = conn.prepare(&format!(
        "SELECT c.id, {unread},
                (SELECT COUNT(*) FROM channel_members g WHERE g.channel_id = c.id) > 2
         FROM channels c JOIN channel_members me ON me.channel_id = c.id AND me.user_id = ?1
         WHERE c.kind = 'dm'
         ORDER BY COALESCE((SELECT MAX(m.id) FROM messages m WHERE m.channel_id = c.id), 0) DESC"
    ))?;
    let rows: Vec<(i64, bool, bool)> = statement
        .query_map([user_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let mut direct = Vec::with_capacity(rows.len());
    for (channel_id, unread, group) in rows {
        direct.push(SidebarItem {
            channel_id,
            label: direct_label(conn, channel_id, user_id)?,
            unread,
            muted: false,
            look: if group {
                SidebarLook::Group
            } else {
                SidebarLook::Direct
            },
        });
    }
    let activity = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM activity a JOIN users u ON u.id = a.user_id
         WHERE a.user_id = ?1 AND a.message_id > u.activity_seen_id)",
        [user_id],
        |row| row.get(0),
    )?;
    Ok(Sidebar {
        channels,
        direct,
        activity,
        update: None,
        backup_failed: false,
        level_up: None,
        demo: None,
        paused: None,
        sounds: false,
        news: None,
    })
}

/// How many conversations look unread to `user_id`, for the app icon.
pub fn unread_count(conn: &Connection, user_id: i64) -> AppResult<usize> {
    let sidebar = sidebar(conn, user_id)?;
    Ok(sidebar
        .channels
        .iter()
        .chain(&sidebar.direct)
        .filter(|item| item.unread)
        .count())
}

/// The channel to open after signing in: `general` if it exists.
pub fn home_channel(conn: &Connection) -> AppResult<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT id FROM channels WHERE kind = 'public' AND private = 0
             ORDER BY name != 'general', id LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?)
}

// Messages

pub const MESSAGE_SELECT: &str = "SELECT m.id, m.channel_id, m.parent_id, m.user_id, u.display_name,
        m.bot_name, m.bot_icon_url, m.body, m.attachments, m.created_at, (m.webhook_id IS NOT NULL OR m.slack_format),
        u.avatar_file_id, COALESCE(u.status_emoji, ''), m.gif,
        (SELECT COUNT(*) FROM messages r WHERE r.parent_id = m.id),
        m.edited_at, m.deleted_at IS NOT NULL,
        CASE WHEN m.pinned_at IS NULL THEN NULL
             ELSE COALESCE((SELECT p.display_name FROM users p WHERE p.id = m.pinned_by), 'Someone') END,
        m.preview, m.poll, m.buttons, m.automation_id, m.quotes,
        (SELECT q.id FROM messages q
         WHERE q.id = m.quoted_id AND q.channel_id = m.channel_id AND q.deleted_at IS NULL)
    FROM messages m LEFT JOIN users u ON u.id = m.user_id";

/// How many columns [`MESSAGE_SELECT`] reads; queries add theirs after.
pub const MESSAGE_COLUMNS: usize = 24;

pub fn message_from_row(row: &Row<'_>) -> rusqlite::Result<Message> {
    let user_id: Option<i64> = row.get(3)?;
    let display_name: Option<String> = row.get(4)?;
    let bot_name: Option<String> = row.get(5)?;
    let author = match (user_id, display_name, bot_name) {
        (Some(id), Some(display_name), _) => Author::User {
            id,
            display_name,
            avatar: row.get(11)?,
            status_emoji: row.get(12)?,
        },
        (_, _, Some(name)) => Author::Bot {
            name,
            icon: row.get(6)?,
        },
        _ => Author::Removed,
    };
    let attachments: Option<String> = row.get(8)?;
    Ok(Message {
        id: row.get(0)?,
        channel_id: row.get(1)?,
        parent_id: row.get(2)?,
        author,
        body: row.get(7)?,
        attachments: attachments
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default(),
        created_at: row.get(9)?,
        slack_format: row.get(10)?,
        gif: row
            .get::<_, Option<String>>(13)?
            .and_then(|json| serde_json::from_str(&json).ok()),
        reply_count: row.get(14)?,
        files: Vec::new(),
        reactions: Vec::new(),
        edited_at: row.get(15)?,
        deleted: row.get(16)?,
        pinned_by: row.get(17)?,
        preview: row
            .get::<_, Option<String>>(18)?
            .and_then(|json| serde_json::from_str(&json).ok()),
        poll: row
            .get::<_, Option<String>>(19)?
            .and_then(|json| crate::polls::Spec::from_json(&json))
            .map(|spec| Poll {
                kind: spec.kind,
                options: spec
                    .options
                    .into_iter()
                    .map(|label| PollOption {
                        label,
                        ..PollOption::default()
                    })
                    .collect(),
                ballots: Vec::new(),
                closed: spec.closed_at.is_some(),
            }),
        buttons: row
            .get::<_, Option<String>>(20)?
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default(),
        automation_id: row.get(21)?,
        quote: Quoting::from_columns(row.get(22)?, row.get(23)?).map(Quote::from),
    })
}

/// Loads poll votes for already loaded messages.
fn hydrate_votes(conn: &Connection, messages: &mut [Message], ids: &str) -> AppResult<()> {
    let mut statement = conn.prepare(
        "SELECT v.message_id, v.option, v.user_id, COALESCE(u.display_name, 'Someone')
         FROM poll_votes v LEFT JOIN users u ON u.id = v.user_id
         WHERE v.message_id IN (SELECT value FROM json_each(?1)) ORDER BY v.created_at",
    )?;
    let votes = statement.query_map([ids], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, String>(3)?,
        ))
    })?;
    for vote in votes {
        let (message_id, option, user_id, name) = vote?;
        let option = messages
            .iter_mut()
            .find(|m| m.id == message_id)
            .and_then(|message| message.poll.as_mut())
            .and_then(|poll| poll.options.get_mut(usize::try_from(option).ok()?));
        if let Some(option) = option {
            option.voters.push(user_id);
            option.names.push(name);
        }
    }
    let mut statement = conn.prepare(
        "SELECT v.message_id, v.option, v.user_id, COALESCE(u.display_name, 'Someone')
         FROM poll_marks v LEFT JOIN users u ON u.id = v.user_id
         WHERE v.message_id IN (SELECT value FROM json_each(?1))
         ORDER BY v.message_id, v.user_id, v.rank, v.option",
    )?;
    let marks = statement.query_map([ids], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, String>(3)?,
        ))
    })?;
    for mark in marks {
        let (message_id, option, user_id, name) = mark?;
        let Some(poll) = messages
            .iter_mut()
            .find(|m| m.id == message_id)
            .and_then(|message| message.poll.as_mut())
        else {
            continue;
        };
        let Some(option) = usize::try_from(option)
            .ok()
            .filter(|option| *option < poll.options.len())
        else {
            continue;
        };
        match poll.kind {
            crate::polls::Kind::Ranked => {
                if let Some(ballot) = poll
                    .ballots
                    .iter_mut()
                    .find(|ballot| ballot.user_id == user_id)
                {
                    ballot.ranking.push(option);
                } else {
                    if let Some(first) = poll.options.get_mut(option) {
                        first.voters.push(user_id);
                        first.names.push(name.clone());
                    }
                    poll.ballots.push(Ballot {
                        user_id,
                        name,
                        ranking: vec![option],
                    });
                }
            }
            _ => {
                if let Some(option) = poll.options.get_mut(option) {
                    option.voters.push(user_id);
                    option.names.push(name);
                }
            }
        }
    }
    Ok(())
}

/// Loads files, reactions, votes and what quotes show for already loaded
/// messages.
pub fn hydrate(conn: &Connection, messages: &mut [Message]) -> AppResult<()> {
    if messages.is_empty() {
        return Ok(());
    }
    let ids = serde_json::to_string(&messages.iter().map(|m| m.id).collect::<Vec<_>>())
        .map_err(crate::error::AppError::internal)?;
    let mut statement = conn.prepare(
        "SELECT mf.message_id, f.id, f.name, f.mime, f.size, f.width, f.height
         FROM message_files mf JOIN files f ON f.id = mf.file_id
         WHERE mf.message_id IN (SELECT value FROM json_each(?1))
         ORDER BY mf.message_id, mf.position",
    )?;
    let files = statement.query_map([&ids], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            FileRef {
                id: row.get(1)?,
                name: row.get(2)?,
                mime: row.get(3)?,
                size: row.get(4)?,
                video_size: row.get::<_, Option<u32>>(5)?.zip(row.get(6)?),
            },
        ))
    })?;
    for file in files {
        let (message_id, file) = file?;
        if let Some(message) = messages.iter_mut().find(|m| m.id == message_id) {
            message.files.push(file);
        }
    }
    let mut statement = conn.prepare(
        "SELECT r.message_id, r.emoji, r.user_id, COALESCE(u.display_name, 'Someone')
         FROM reactions r LEFT JOIN users u ON u.id = r.user_id
         WHERE r.message_id IN (SELECT value FROM json_each(?1))
         ORDER BY r.message_id, r.created_at, r.user_id",
    )?;
    let rows = statement.query_map([&ids], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, String>(3)?,
        ))
    })?;
    for row in rows {
        let (message_id, emoji, user_id, name) = row?;
        let Some(message) = messages.iter_mut().find(|m| m.id == message_id) else {
            continue;
        };
        if let Some(reaction) = message.reactions.iter_mut().find(|r| r.emoji == emoji) {
            reaction.user_ids.push(user_id);
            reaction.names.push(name);
        } else {
            message.reactions.push(Reaction {
                emoji,
                user_ids: vec![user_id],
                names: vec![name],
                bots: Vec::new(),
            });
        }
    }
    hydrate_votes(conn, messages, &ids)?;
    crate::quotes::hydrate(conn, messages)?;
    let mut statement = conn.prepare(
        "SELECT r.message_id, r.emoji, a.name
         FROM automation_reactions r JOIN automations a ON a.id = r.automation_id
         WHERE r.message_id IN (SELECT value FROM json_each(?1))
         ORDER BY r.message_id, r.created_at, r.automation_id",
    )?;
    let rows = statement.query_map([&ids], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    for row in rows {
        let (message_id, emoji, name) = row?;
        let Some(message) = messages.iter_mut().find(|m| m.id == message_id) else {
            continue;
        };
        if let Some(reaction) = message.reactions.iter_mut().find(|r| r.emoji == emoji) {
            reaction.bots.push(name);
        } else {
            message.reactions.push(Reaction {
                emoji,
                user_ids: Vec::new(),
                names: Vec::new(),
                bots: vec![name],
            });
        }
    }
    Ok(())
}

/// The newest top-level messages of a channel, oldest first. With
/// `before`, returns the page of messages older than that id.
pub fn channel_messages(
    conn: &Connection,
    channel_id: i64,
    before: Option<i64>,
    limit: u32,
) -> AppResult<Vec<Message>> {
    let mut statement = conn.prepare(&format!(
        "{MESSAGE_SELECT} WHERE m.channel_id = ?1 AND m.parent_id IS NULL AND m.id < ?2
         ORDER BY m.id DESC LIMIT ?3"
    ))?;
    let before = before.unwrap_or(i64::MAX);
    let mut messages = statement
        .query_map(params![channel_id, before, limit], message_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    messages.reverse();
    hydrate(conn, &mut messages)?;
    Ok(messages)
}

pub fn message(conn: &Connection, id: i64) -> AppResult<Option<Message>> {
    let found = conn
        .query_row(
            &format!("{MESSAGE_SELECT} WHERE m.id = ?1"),
            [id],
            message_from_row,
        )
        .optional()?;
    let mut found: Vec<Message> = found.into_iter().collect();
    hydrate(conn, &mut found)?;
    Ok(found.pop())
}

pub fn replies(conn: &Connection, parent_id: i64) -> AppResult<Vec<Message>> {
    let mut statement = conn.prepare(&format!(
        "{MESSAGE_SELECT} WHERE m.parent_id = ?1 ORDER BY m.id"
    ))?;
    let mut replies = statement
        .query_map([parent_id], message_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    hydrate(conn, &mut replies)?;
    Ok(replies)
}

/// The start of the thread a reply to `parent_id` goes in. Threads are one
/// level deep, so a reply to a reply joins the same thread.
pub fn thread_root(conn: &Connection, channel_id: i64, parent_id: i64) -> AppResult<i64> {
    conn.query_row(
        "SELECT COALESCE(parent_id, id) FROM messages WHERE id = ?1 AND channel_id = ?2",
        params![parent_id, channel_id],
        |row| row.get(0),
    )
    .optional()?
    .ok_or(AppError::NotFound)
}

/// The message `user_id` stored with this client nonce, if any.
pub fn message_id_by_client_nonce(
    conn: &Connection,
    user_id: i64,
    nonce: &str,
) -> AppResult<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT id FROM messages WHERE user_id = ?1 AND client_nonce = ?2",
            params![user_id, nonce],
            |row| row.get(0),
        )
        .optional()?)
}

/// Deletes uploads no message uses yet, such as the files of a send that
/// turned out to be a retry of one already stored.
pub fn delete_unattached_files(conn: &Connection, file_ids: &[i64]) -> AppResult<()> {
    for file_id in file_ids {
        conn.execute(
            "DELETE FROM files WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM message_files WHERE file_id = files.id)",
            [file_id],
        )?;
    }
    Ok(())
}

/// Up to `limit` messages after `after` in a channel's list (`parent_id`
/// None) or in one thread, oldest first.
pub fn messages_after(
    conn: &Connection,
    channel_id: i64,
    parent_id: Option<i64>,
    after: i64,
    limit: u32,
) -> AppResult<Vec<Message>> {
    let mut statement = conn.prepare(&format!(
        "{MESSAGE_SELECT} WHERE m.channel_id = ?1 AND m.parent_id IS ?2 AND m.id > ?3 ORDER BY m.id LIMIT ?4"
    ))?;
    let mut messages = statement
        .query_map(
            params![channel_id, parent_id, after, limit],
            message_from_row,
        )?
        .collect::<Result<Vec<_>, _>>()?;
    hydrate(conn, &mut messages)?;
    Ok(messages)
}

/// Whether a channel's list goes on after the message `after`.
pub fn has_messages_after(conn: &Connection, channel_id: i64, after: i64) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM messages WHERE channel_id = ?1 AND parent_id IS NULL AND id > ?2)",
        params![channel_id, after],
        |row| row.get(0),
    )?)
}

/// The messages among `ids` that are in `channel_id`, oldest first. Ids
/// that are gone, or elsewhere, are left out.
pub fn messages_in(conn: &Connection, channel_id: i64, ids: &[i64]) -> AppResult<Vec<Message>> {
    let ids = serde_json::to_string(ids).map_err(crate::error::AppError::internal)?;
    let mut statement = conn.prepare(&format!(
        "{MESSAGE_SELECT} WHERE m.channel_id = ?1 AND m.id IN (SELECT value FROM json_each(?2)) ORDER BY m.id"
    ))?;
    let mut messages = statement
        .query_map(params![channel_id, ids], message_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    hydrate(conn, &mut messages)?;
    Ok(messages)
}

pub fn insert_message(conn: &Connection, new: &NewMessage<'_>) -> AppResult<i64> {
    let attachments = if new.attachments.is_empty() {
        None
    } else {
        Some(serde_json::to_string(new.attachments).map_err(crate::error::AppError::internal)?)
    };
    let id = next_id(conn, Numbered::Messages)?;
    let (quotes, quoted_id) = Quoting::columns(new.quote);
    conn.execute(
        "INSERT INTO messages (channel_id, parent_id, user_id, webhook_id, automation_id, bot_name, bot_icon_url, body, attachments, created_at, gif, poll, buttons, client_nonce, bot_id, quotes, quoted_id, id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
        params![
            new.channel_id,
            new.parent_id,
            new.user_id,
            new.webhook_id,
            new.automation_id,
            new.bot_name,
            new.bot_icon,
            new.body,
            attachments,
            new.created_at,
            new.gif.and_then(|gif| serde_json::to_string(gif).ok()),
            new.poll.map(crate::polls::Spec::to_json),
            (!new.buttons.is_empty())
                .then(|| serde_json::to_string(new.buttons).ok())
                .flatten(),
            new.client_nonce,
            new.bot_id,
            quotes,
            quoted_id,
            id,
        ],
    )?;
    let mut searchable = vec![new.body.to_owned()];
    for (position, file_id) in (0_i64..).zip(new.files) {
        conn.execute(
            "INSERT INTO message_files (message_id, file_id, position) VALUES (?1, ?2, ?3)",
            params![id, file_id, position],
        )?;
        let name: String =
            conn.query_row("SELECT name FROM files WHERE id = ?1", [file_id], |row| {
                row.get(0)
            })?;
        searchable.push(name);
    }
    for attachment in new.attachments {
        searchable.extend(attachment.searchable_text());
    }
    if let Some(gif) = new.gif {
        searchable.push(gif.title.clone());
    }
    if let Some(poll) = new.poll {
        searchable.extend(poll.options.iter().cloned());
    }
    conn.execute(
        "INSERT INTO messages_fts (rowid, content) VALUES (?1, ?2)",
        params![id, searchable.join("\n")],
    )?;
    Ok(id)
}

/// Records that `user_id` has seen `channel_id` up to `message_id`.
pub fn mark_read(
    conn: &Connection,
    user_id: i64,
    channel_id: i64,
    message_id: i64,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO reads (user_id, channel_id, last_read_id) VALUES (?1, ?2, ?3)
         ON CONFLICT (user_id, channel_id) DO UPDATE SET last_read_id = MAX(last_read_id, excluded.last_read_id)",
        params![user_id, channel_id, message_id],
    )?;
    Ok(())
}

/// Whether `user_id` follows the thread at `root_id`: their own choice if
/// they made one, otherwise whether they wrote in it.
pub fn following_thread(conn: &Connection, user_id: i64, root_id: i64) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT COALESCE(
             (SELECT following FROM thread_follows WHERE user_id = ?1 AND root_message_id = ?2),
             EXISTS (SELECT 1 FROM messages WHERE user_id = ?1 AND (id = ?2 OR parent_id = ?2)))",
        params![user_id, root_id],
        |row| row.get::<_, bool>(0),
    )?)
}

/// Follows or unfollows the thread at `root_id`. Following also marks the
/// thread read, as opening it does.
pub fn set_thread_following(
    conn: &Connection,
    user_id: i64,
    root_id: i64,
    following: bool,
    now: i64,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO thread_follows (user_id, root_message_id, following, updated_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (user_id, root_message_id) DO UPDATE SET following = excluded.following, updated_at = excluded.updated_at",
        params![user_id, root_id, following, now],
    )?;
    if following {
        mark_thread_read(conn, user_id, root_id)?;
    }
    Ok(())
}

/// Records that `user_id` has read the thread at `root_id` to its newest
/// message. Opening a thread does this.
pub fn mark_thread_read(conn: &Connection, user_id: i64, root_id: i64) -> AppResult<()> {
    conn.execute(
        "INSERT INTO thread_reads (user_id, root_message_id, last_read_id)
         SELECT ?1, ?2, MAX(id) FROM messages WHERE id = ?2 OR parent_id = ?2
         ON CONFLICT (user_id, root_message_id) DO UPDATE SET last_read_id = MAX(last_read_id, excluded.last_read_id)",
        params![user_id, root_id],
    )?;
    Ok(())
}

/// Marks a thread read for someone who has it open, if `root_id` really
/// starts a thread in `channel_id`. The caller has checked they can read it.
pub fn mark_thread_read_in(
    conn: &Connection,
    user_id: i64,
    channel_id: i64,
    root_id: i64,
) -> AppResult<()> {
    let is_root: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM messages WHERE id = ?1 AND channel_id = ?2 AND parent_id IS NULL)",
        params![root_id, channel_id],
        |row| row.get(0),
    )?;
    if is_root {
        mark_thread_read(conn, user_id, root_id)?;
    }
    Ok(())
}

/// Marks a channel read for someone who read the thread at `root_id` and
/// nothing else, unless something outside the thread is still new to them.
pub fn mark_read_but_for_thread(
    conn: &Connection,
    user_id: i64,
    channel_id: i64,
    root_id: i64,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO reads (user_id, channel_id, last_read_id)
         SELECT ?1, ?2, MAX(id) FROM messages WHERE channel_id = ?2
         HAVING MAX(id) IS NOT NULL AND NOT EXISTS (
             SELECT 1 FROM messages m WHERE m.channel_id = ?2 AND m.id != ?3
                AND m.parent_id IS NOT ?3
                AND m.id > COALESCE((SELECT last_read_id FROM reads WHERE user_id = ?1 AND channel_id = ?2), 0))
         ON CONFLICT (user_id, channel_id) DO UPDATE SET last_read_id = MAX(last_read_id, excluded.last_read_id)",
        params![user_id, channel_id, root_id],
    )?;
    Ok(())
}

/// Records a reply `user_id` just posted: they have read the thread up to
/// it, and an explicit unfollow ends, because replying is a way back in.
pub fn thread_replied(
    conn: &Connection,
    user_id: i64,
    root_id: i64,
    reply_id: i64,
    now: i64,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO thread_reads (user_id, root_message_id, last_read_id) VALUES (?1, ?2, ?3)
         ON CONFLICT (user_id, root_message_id) DO UPDATE SET last_read_id = MAX(last_read_id, excluded.last_read_id)",
        params![user_id, root_id, reply_id],
    )?;
    conn.execute(
        "UPDATE thread_follows SET following = 1, updated_at = ?3
         WHERE user_id = ?1 AND root_message_id = ?2 AND following = 0",
        params![user_id, root_id, now],
    )?;
    Ok(())
}

pub fn latest_message_id(conn: &Connection, channel_id: i64) -> AppResult<Option<i64>> {
    Ok(conn.query_row(
        "SELECT MAX(id) FROM messages WHERE channel_id = ?1",
        [channel_id],
        |row| row.get(0),
    )?)
}

/// Fills the search index from every message that isn't deleted. Used when
/// the index changes shape.
pub fn rebuild_search_index(conn: &Connection) -> AppResult<()> {
    let mut statement = conn.prepare(
        "SELECT m.id, m.body, m.attachments, m.gif, m.poll,
                (SELECT group_concat(f.name, char(10)) FROM message_files mf JOIN files f ON f.id = mf.file_id
                 WHERE mf.message_id = m.id)
         FROM messages m WHERE m.deleted_at IS NULL",
    )?;
    let mut insert = conn.prepare("INSERT INTO messages_fts (rowid, content) VALUES (?1, ?2)")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let mut searchable = vec![row.get::<_, String>(1)?];
        if let Some(files) = row.get::<_, Option<String>>(5)? {
            searchable.push(files);
        }
        let attachments: Vec<Attachment> = row
            .get::<_, Option<String>>(2)?
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        for attachment in &attachments {
            searchable.extend(attachment.searchable_text());
        }
        if let Some(gif) = row
            .get::<_, Option<String>>(3)?
            .and_then(|json| serde_json::from_str::<Gif>(&json).ok())
        {
            searchable.push(gif.title);
        }
        if let Some(poll) = row
            .get::<_, Option<String>>(4)?
            .and_then(|json| crate::polls::Spec::from_json(&json))
        {
            searchable.extend(poll.options);
        }
        insert.execute(params![id, searchable.join("\n")])?;
    }
    Ok(())
}

/// Rewrites a message's search entry from what it holds now.
fn reindex(conn: &Connection, id: i64) -> AppResult<()> {
    conn.execute("DELETE FROM messages_fts WHERE rowid = ?1", [id])?;
    let Some(message) = message(conn, id)? else {
        return Ok(());
    };
    if message.deleted {
        return Ok(());
    }
    let mut searchable = vec![message.body.clone()];
    searchable.extend(message.files.iter().map(|file| file.name.clone()));
    for attachment in &message.attachments {
        searchable.extend(attachment.searchable_text());
    }
    if let Some(gif) = &message.gif {
        searchable.push(gif.title.clone());
    }
    if let Some(poll) = &message.poll {
        searchable.extend(poll.options.iter().map(|option| option.label.clone()));
    }
    conn.execute(
        "INSERT INTO messages_fts (rowid, content) VALUES (?1, ?2)",
        params![id, searchable.join("\n")],
    )?;
    Ok(())
}

/// The message if `user_id` may read its channel.
pub fn readable_message(
    conn: &Connection,
    user_id: i64,
    channel_id: i64,
    message_id: i64,
) -> AppResult<Option<Message>> {
    if channel_for(conn, channel_id, user_id)?.is_none() {
        return Ok(None);
    }
    Ok(message(conn, message_id)?.filter(|message| message.channel_id == channel_id))
}

/// Replaces a message's text and marks it edited.
pub fn edit_message(conn: &Connection, id: i64, body: &str, now: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE messages SET body = ?1, edited_at = ?2 WHERE id = ?3 AND deleted_at IS NULL",
        params![body, now, id],
    )?;
    reindex(conn, id)
}

/// Deletes every message, reaction and vote `user_id` left, the way a
/// moderator would one by one: replies first, so threads they started
/// without anyone else's replies go too.
pub fn remove_everything_by(conn: &Connection, user_id: i64, now: i64) -> AppResult<()> {
    let mut statement = conn.prepare(
        "SELECT id FROM messages WHERE user_id = ?1 AND deleted_at IS NULL ORDER BY id DESC",
    )?;
    let ids: Vec<i64> = statement
        .query_map([user_id], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    for id in ids {
        delete_message(conn, id, now)?;
    }
    conn.execute("DELETE FROM reactions WHERE user_id = ?1", [user_id])?;
    conn.execute("DELETE FROM poll_marks WHERE user_id = ?1", [user_id])?;
    Ok(())
}

/// Deletes a message with its files and reactions. A message that starts a
/// thread with replies stays as a placeholder, so the thread does too.
pub fn delete_message(conn: &Connection, id: i64, now: i64) -> AppResult<()> {
    // Files only this message uses go with it.
    conn.execute(
        "DELETE FROM files WHERE id IN (
             SELECT mf.file_id FROM message_files mf WHERE mf.message_id = ?1
             AND NOT EXISTS (SELECT 1 FROM message_files o WHERE o.file_id = mf.file_id AND o.message_id != ?1))",
        [id],
    )?;
    let has_replies: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM messages WHERE parent_id = ?1)",
        [id],
        |row| row.get(0),
    )?;
    if has_replies {
        conn.execute(
            "UPDATE messages SET body = '', attachments = NULL, gif = NULL, preview = NULL, deleted_at = ?1,
                 pinned_at = NULL, pinned_by = NULL, quotes = 0, quoted_id = NULL WHERE id = ?2",
            params![now, id],
        )?;
        conn.execute("DELETE FROM message_files WHERE message_id = ?1", [id])?;
        conn.execute("DELETE FROM reactions WHERE message_id = ?1", [id])?;
        conn.execute(
            "DELETE FROM automation_reactions WHERE message_id = ?1",
            [id],
        )?;
        conn.execute("DELETE FROM saved_messages WHERE message_id = ?1", [id])?;
        conn.execute("DELETE FROM messages_fts WHERE rowid = ?1", [id])?;
    } else {
        let parent: Option<i64> = conn.query_row(
            "SELECT parent_id FROM messages WHERE id = ?1",
            [id],
            |row| row.get(0),
        )?;
        conn.execute("DELETE FROM messages WHERE id = ?1", [id])?;
        // A placeholder whose last reply is gone has nothing left to show.
        conn.execute(
            "DELETE FROM messages WHERE id = ?1 AND deleted_at IS NOT NULL
             AND NOT EXISTS (SELECT 1 FROM messages r WHERE r.parent_id = ?1)",
            [parent],
        )?;
    }
    Ok(())
}

/// Stores a message's link preview. Returns whether it changed.
pub fn set_preview(conn: &Connection, id: i64, preview: Option<&LinkPreview>) -> AppResult<bool> {
    let json = preview
        .map(serde_json::to_string)
        .transpose()
        .map_err(crate::error::AppError::internal)?;
    Ok(conn.execute(
        "UPDATE messages SET preview = ?1 WHERE id = ?2 AND preview IS NOT ?1 AND deleted_at IS NULL",
        params![json, id],
    )? > 0)
}

/// Votes for `option`, moves the vote there, or takes it back when it is
/// already there.
pub fn vote(
    conn: &Connection,
    message_id: i64,
    user_id: i64,
    option: i64,
    now: i64,
) -> AppResult<()> {
    let removed = conn.execute(
        "DELETE FROM poll_votes WHERE message_id = ?1 AND user_id = ?2 AND option = ?3",
        params![message_id, user_id, option],
    )?;
    if removed == 0 {
        conn.execute(
            "INSERT INTO poll_votes (message_id, user_id, option, created_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (message_id, user_id) DO UPDATE SET option = excluded.option, created_at = excluded.created_at",
            params![message_id, user_id, option, now],
        )?;
    }
    Ok(())
}

/// Picks `option` in a poll where people pick several, or takes it back.
pub fn toggle_mark(
    conn: &Connection,
    message_id: i64,
    user_id: i64,
    option: i64,
    now: i64,
) -> AppResult<()> {
    let removed = conn.execute(
        "DELETE FROM poll_marks WHERE message_id = ?1 AND user_id = ?2 AND option = ?3",
        params![message_id, user_id, option],
    )?;
    if removed == 0 {
        conn.execute(
            "INSERT INTO poll_marks (message_id, user_id, option, rank, created_at) VALUES (?1, ?2, ?3, 0, ?4)",
            params![message_id, user_id, option, now],
        )?;
    }
    Ok(())
}

/// Replaces someone's ranking in a ranked poll; an empty one takes it back.
pub fn set_ranking(
    conn: &Connection,
    message_id: i64,
    user_id: i64,
    ranking: &[usize],
    now: i64,
) -> AppResult<()> {
    conn.execute(
        "DELETE FROM poll_marks WHERE message_id = ?1 AND user_id = ?2",
        params![message_id, user_id],
    )?;
    for (rank, option) in (1_i64..).zip(ranking) {
        conn.execute(
            "INSERT INTO poll_marks (message_id, user_id, option, rank, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![message_id, user_id, i64::try_from(*option).unwrap_or(i64::MAX), rank, now],
        )?;
    }
    Ok(())
}

/// Ends voting in a poll.
pub fn close_poll(conn: &Connection, message_id: i64, now: i64) -> AppResult<()> {
    let json: Option<String> = conn
        .query_row(
            "SELECT poll FROM messages WHERE id = ?1",
            [message_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let Some(mut spec) = json.as_deref().and_then(crate::polls::Spec::from_json) else {
        return Err(crate::error::AppError::NotFound);
    };
    spec.closed_at.get_or_insert(now);
    conn.execute(
        "UPDATE messages SET poll = ?1 WHERE id = ?2",
        params![spec.to_json(), message_id],
    )?;
    Ok(())
}

/// Replaces an automation's message text and buttons, without marking it
/// edited.
pub fn update_bot_message(
    conn: &Connection,
    id: i64,
    body: Option<&str>,
    buttons: Option<&[Button]>,
) -> AppResult<()> {
    if let Some(body) = body {
        conn.execute(
            "UPDATE messages SET body = ?1 WHERE id = ?2",
            params![body, id],
        )?;
    }
    if let Some(buttons) = buttons {
        let json = (!buttons.is_empty())
            .then(|| serde_json::to_string(buttons))
            .transpose()
            .map_err(crate::error::AppError::internal)?;
        conn.execute(
            "UPDATE messages SET buttons = ?1 WHERE id = ?2",
            params![json, id],
        )?;
    }
    reindex(conn, id)
}

/// Pins or unpins a message. Returns whether it is pinned now.
pub fn toggle_pin(conn: &Connection, id: i64, user_id: i64, now: i64) -> AppResult<bool> {
    let pinned: bool = conn.query_row(
        "SELECT pinned_at IS NOT NULL FROM messages WHERE id = ?1",
        [id],
        |row| row.get(0),
    )?;
    if pinned {
        conn.execute(
            "UPDATE messages SET pinned_at = NULL, pinned_by = NULL WHERE id = ?1",
            [id],
        )?;
    } else {
        conn.execute(
            "UPDATE messages SET pinned_at = ?1, pinned_by = ?2 WHERE id = ?3 AND deleted_at IS NULL",
            params![now, user_id, id],
        )?;
    }
    Ok(!pinned)
}

/// A channel's pinned messages, most recently pinned first.
pub fn pinned_messages(conn: &Connection, channel_id: i64) -> AppResult<Vec<Message>> {
    let mut statement = conn.prepare(&format!(
        "{MESSAGE_SELECT} WHERE m.channel_id = ?1 AND m.pinned_at IS NOT NULL ORDER BY m.pinned_at DESC"
    ))?;
    let mut messages = statement
        .query_map([channel_id], message_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    hydrate(conn, &mut messages)?;
    Ok(messages)
}

pub fn pinned_count(conn: &Connection, channel_id: i64) -> AppResult<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM messages WHERE channel_id = ?1 AND pinned_at IS NOT NULL",
        [channel_id],
        |row| row.get(0),
    )?)
}

/// Saves a message for later, or forgets it. Returns whether it is saved now.
pub fn toggle_saved(conn: &Connection, user_id: i64, message_id: i64, now: i64) -> AppResult<bool> {
    let removed = conn.execute(
        "DELETE FROM saved_messages WHERE user_id = ?1 AND message_id = ?2",
        params![user_id, message_id],
    )?;
    if removed == 0 {
        conn.execute(
            "INSERT INTO saved_messages (user_id, message_id, created_at) VALUES (?1, ?2, ?3)",
            params![user_id, message_id, now],
        )?;
    }
    Ok(removed == 0)
}

/// The ids among `messages` that `user_id` saved.
pub fn saved_ids(
    conn: &Connection,
    user_id: i64,
    messages: &[&Message],
) -> AppResult<std::collections::HashSet<i64>> {
    let ids = serde_json::to_string(&messages.iter().map(|m| m.id).collect::<Vec<_>>())
        .map_err(crate::error::AppError::internal)?;
    let mut statement = conn.prepare(
        "SELECT message_id FROM saved_messages WHERE user_id = ?1
         AND message_id IN (SELECT value FROM json_each(?2))",
    )?;
    let rows = statement.query_map(params![user_id, ids], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// A message with where it was posted, for lists across channels.
pub struct Located {
    pub message: Message,
    pub channel: String,
    pub is_direct: bool,
}

/// Where a message lives, as the reader sees it: `#name` or a person.
fn locate(conn: &Connection, user_id: i64, message: Message) -> AppResult<Option<Located>> {
    Ok(
        channel_for(conn, message.channel_id, user_id)?.map(|channel| Located {
            is_direct: channel.kind == ChannelKind::Direct,
            channel: channel.name,
            message,
        }),
    )
}

/// What `user_id` saved, newest first, in channels they can still read.
pub fn saved_messages(conn: &Connection, user_id: i64) -> AppResult<Vec<Located>> {
    let mut statement = conn.prepare(&format!(
        "{MESSAGE_SELECT} JOIN saved_messages s ON s.message_id = m.id
         WHERE s.user_id = ?1 ORDER BY s.created_at DESC LIMIT 200"
    ))?;
    let mut messages = statement
        .query_map([user_id], message_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    hydrate(conn, &mut messages)?;
    let mut located = Vec::new();
    for message in messages {
        located.extend(locate(conn, user_id, message)?);
    }
    Ok(located)
}

// Reminders and scheduled messages

pub fn user_timezone(conn: &Connection, user_id: i64) -> AppResult<String> {
    Ok(conn
        .query_row(
            "SELECT timezone FROM users WHERE id = ?1",
            [user_id],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or_else(|| "UTC".to_owned()))
}

pub fn set_user_timezone(conn: &Connection, user_id: i64, name: &str) -> AppResult<()> {
    conn.execute(
        "UPDATE users SET timezone = ?1 WHERE id = ?2 AND timezone != ?1",
        params![name, user_id],
    )?;
    Ok(())
}

/// A person's notification pause and quiet hours.
pub fn notification_schedule(
    conn: &Connection,
    user_id: i64,
) -> AppResult<crate::notifications::Schedule> {
    Ok(conn.query_row(
        "SELECT notifications_paused_until, quiet_hours_enabled, quiet_hours_start,
                quiet_hours_end, quiet_hours_days
         FROM users WHERE id = ?1",
        [user_id],
        |row| {
            Ok(crate::notifications::Schedule {
                paused_until: row.get(0)?,
                quiet: crate::notifications::QuietHours {
                    enabled: row.get(1)?,
                    start: row.get(2)?,
                    end: row.get(3)?,
                    days: row.get(4)?,
                },
            })
        },
    )?)
}

pub fn set_notifications_paused_until(
    conn: &Connection,
    user_id: i64,
    until: Option<i64>,
) -> AppResult<()> {
    conn.execute(
        "UPDATE users SET notifications_paused_until = ?1 WHERE id = ?2",
        params![until, user_id],
    )?;
    Ok(())
}

pub fn set_quiet_hours(
    conn: &Connection,
    user_id: i64,
    quiet: crate::notifications::QuietHours,
) -> AppResult<()> {
    conn.execute(
        "UPDATE users SET quiet_hours_enabled = ?1, quiet_hours_start = ?2,
                quiet_hours_end = ?3, quiet_hours_days = ?4
         WHERE id = ?5",
        params![quiet.enabled, quiet.start, quiet.end, quiet.days, user_id],
    )?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct Reminder {
    pub id: i64,
    pub user_id: i64,
    pub text: String,
    /// A link to the message it is about.
    pub link: Option<String>,
    pub remind_at: i64,
}

pub fn add_reminder(
    conn: &Connection,
    user_id: i64,
    text: &str,
    message_id: Option<i64>,
    remind_at: i64,
    now: i64,
) -> AppResult<i64> {
    let id = next_id(conn, Numbered::Reminders)?;
    conn.execute(
        "INSERT INTO reminders (id, user_id, text, message_id, remind_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, user_id, text, message_id, remind_at, now],
    )?;
    Ok(id)
}

const REMINDER_SELECT: &str = "SELECT r.id, r.user_id, r.text,
        CASE WHEN m.id IS NULL THEN NULL ELSE '/c/' || m.channel_id || '/m/' || m.id END, r.remind_at
    FROM reminders r LEFT JOIN messages m ON m.id = r.message_id";

fn reminder_from_row(row: &Row<'_>) -> rusqlite::Result<Reminder> {
    Ok(Reminder {
        id: row.get(0)?,
        user_id: row.get(1)?,
        text: row.get(2)?,
        link: row.get(3)?,
        remind_at: row.get(4)?,
    })
}

pub fn reminders(conn: &Connection, user_id: i64) -> AppResult<Vec<Reminder>> {
    let mut statement = conn.prepare(&format!(
        "{REMINDER_SELECT} WHERE r.user_id = ?1 ORDER BY r.remind_at"
    ))?;
    let rows = statement.query_map([user_id], reminder_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn delete_reminder(conn: &Connection, user_id: i64, id: i64) -> AppResult<()> {
    conn.execute(
        "DELETE FROM reminders WHERE id = ?1 AND user_id = ?2",
        params![id, user_id],
    )?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct Scheduled {
    pub id: i64,
    pub user_id: i64,
    pub channel_id: i64,
    pub parent_id: Option<i64>,
    pub body: String,
    pub send_at: i64,
    pub created_at: i64,
    /// The message it answers, if any.
    pub quote: Option<Quoting>,
}

pub struct NewScheduled<'a> {
    pub user_id: i64,
    pub channel_id: i64,
    pub parent_id: Option<i64>,
    pub body: &'a str,
    pub send_at: i64,
    pub quote: Option<Quoting>,
}

pub fn add_scheduled(conn: &Connection, new: &NewScheduled<'_>, now: i64) -> AppResult<i64> {
    let (quotes, quoted_id) = Quoting::columns(new.quote);
    let id = next_id(conn, Numbered::Scheduled)?;
    conn.execute(
        "INSERT INTO scheduled_messages (id, user_id, channel_id, parent_id, body, send_at, created_at, quotes, quoted_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            id,
            new.user_id,
            new.channel_id,
            new.parent_id,
            new.body,
            new.send_at,
            now,
            quotes,
            quoted_id
        ],
    )?;
    Ok(id)
}

const SCHEDULED_SELECT: &str =
    "SELECT id, user_id, channel_id, parent_id, body, send_at, quotes,
        (SELECT q.id FROM messages q WHERE q.id = scheduled_messages.quoted_id AND q.deleted_at IS NULL),
        created_at
     FROM scheduled_messages";

fn scheduled_from_row(row: &Row<'_>) -> rusqlite::Result<Scheduled> {
    Ok(Scheduled {
        id: row.get(0)?,
        user_id: row.get(1)?,
        channel_id: row.get(2)?,
        parent_id: row.get(3)?,
        body: row.get(4)?,
        send_at: row.get(5)?,
        quote: Quoting::from_columns(row.get(6)?, row.get(7)?),
        created_at: row.get(8)?,
    })
}

/// Someone's scheduled messages with where they go, soonest first.
pub fn scheduled_messages(conn: &Connection, user_id: i64) -> AppResult<Vec<(Scheduled, Channel)>> {
    let mut statement = conn.prepare(&format!(
        "{SCHEDULED_SELECT} WHERE user_id = ?1 ORDER BY send_at"
    ))?;
    let rows = statement
        .query_map([user_id], scheduled_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    let mut located = Vec::new();
    for scheduled in rows {
        if let Some(channel) = channel_for(conn, scheduled.channel_id, user_id)? {
            located.push((scheduled, channel));
        }
    }
    Ok(located)
}

pub fn delete_scheduled(conn: &Connection, user_id: i64, id: i64) -> AppResult<()> {
    conn.execute(
        "DELETE FROM scheduled_messages WHERE id = ?1 AND user_id = ?2",
        params![id, user_id],
    )?;
    Ok(())
}

/// Makes a scheduled message due now.
pub fn send_scheduled_now(conn: &Connection, user_id: i64, id: i64, now: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE scheduled_messages SET send_at = ?1 WHERE id = ?2 AND user_id = ?3",
        params![now, id, user_id],
    )?;
    Ok(())
}

/// Every reminder and scheduled message that is due. Each stays until it
/// is delivered.
pub fn due(conn: &Connection, now: i64) -> AppResult<(Vec<Reminder>, Vec<Scheduled>)> {
    let reminders = conn
        .prepare(&format!(
            "{REMINDER_SELECT} WHERE r.remind_at <= ?1 ORDER BY r.remind_at"
        ))?
        .query_map([now], reminder_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    let scheduled = conn
        .prepare(&format!(
            "{SCHEDULED_SELECT} WHERE send_at <= ?1 ORDER BY send_at, id"
        ))?
        .query_map([now], scheduled_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok((reminders, scheduled))
}

/// Tries a due scheduled message again at `at`, after a fault here.
pub fn postpone_scheduled(conn: &Connection, id: i64, at: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE scheduled_messages SET send_at = ?1 WHERE id = ?2",
        params![at, id],
    )?;
    Ok(())
}

/// Tries a due reminder again at `at`, after a fault here.
pub fn postpone_reminder(conn: &Connection, id: i64, at: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE reminders SET remind_at = ?1 WHERE id = ?2",
        params![at, id],
    )?;
    Ok(())
}

// Invites

pub fn create_invite(
    conn: &Connection,
    token: &str,
    created_by: i64,
    now: i64,
    expires_at: i64,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO invites (token, created_by, created_at, expires_at) VALUES (?1, ?2, ?3, ?4)",
        params![token, created_by, now, expires_at],
    )?;
    Ok(())
}

pub fn active_invites(conn: &Connection, now: i64) -> AppResult<Vec<Invite>> {
    let mut statement = conn.prepare(
        "SELECT i.token, u.display_name, i.expires_at, i.uses
         FROM invites i JOIN users u ON u.id = i.created_by
         WHERE i.revoked = 0 AND i.expires_at > ?1 ORDER BY i.created_at DESC",
    )?;
    let invites = statement.query_map([now], |row| {
        Ok(Invite {
            token: row.get(0)?,
            created_by: row.get(1)?,
            expires_at: row.get(2)?,
            uses: row.get(3)?,
        })
    })?;
    Ok(invites.collect::<Result<_, _>>()?)
}

pub fn invite_is_valid(conn: &Connection, token: &str, now: i64) -> AppResult<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM invites WHERE token = ?1 AND revoked = 0 AND expires_at > ?2",
            params![token, now],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

pub fn record_invite_use(conn: &Connection, token: &str) -> AppResult<()> {
    conn.execute(
        "UPDATE invites SET uses = uses + 1 WHERE token = ?1",
        [token],
    )?;
    Ok(())
}

pub fn revoke_invite(conn: &Connection, token: &str) -> AppResult<()> {
    conn.execute("UPDATE invites SET revoked = 1 WHERE token = ?1", [token])?;
    Ok(())
}

// Webhooks

pub fn create_webhook(
    conn: &Connection,
    channel_id: i64,
    name: &str,
    token: &str,
    created_by: i64,
    now: i64,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO webhooks (channel_id, name, token, created_by, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![channel_id, name, token, created_by, now],
    )?;
    Ok(())
}

fn webhook_from_row(row: &Row<'_>) -> rusqlite::Result<Webhook> {
    Ok(Webhook {
        id: row.get(0)?,
        channel_id: row.get(1)?,
        name: row.get(2)?,
        token: row.get(3)?,
    })
}

pub fn webhooks(conn: &Connection, channel_id: i64) -> AppResult<Vec<Webhook>> {
    let mut statement = conn.prepare(
        "SELECT id, channel_id, name, token FROM webhooks WHERE channel_id = ?1 ORDER BY id",
    )?;
    let hooks = statement.query_map([channel_id], webhook_from_row)?;
    Ok(hooks.collect::<Result<_, _>>()?)
}

pub fn webhook_by_token(conn: &Connection, token: &str) -> AppResult<Option<Webhook>> {
    Ok(conn
        .query_row(
            "SELECT id, channel_id, name, token FROM webhooks WHERE token = ?1",
            [token],
            webhook_from_row,
        )
        .optional()?)
}

pub fn delete_webhook(conn: &Connection, channel_id: i64, webhook_id: i64) -> AppResult<()> {
    conn.execute(
        "DELETE FROM webhooks WHERE id = ?1 AND channel_id = ?2",
        params![webhook_id, channel_id],
    )?;
    Ok(())
}

// Outgoing webhooks

#[derive(Debug, Clone)]
pub struct OutgoingWebhook {
    pub id: i64,
    pub name: String,
    pub url: String,
    /// Words a message must start with, or empty for every message.
    pub triggers: Vec<String>,
    pub token: String,
    pub last_at: Option<i64>,
    pub last_error: Option<String>,
}

pub struct NewOutgoingWebhook<'a> {
    pub channel_id: i64,
    pub name: &'a str,
    pub url: &'a str,
    pub triggers: &'a [String],
    pub token: &'a str,
}

pub fn create_outgoing_webhook(
    conn: &Connection,
    hook: &NewOutgoingWebhook<'_>,
    created_by: i64,
    now: i64,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO outgoing_webhooks (channel_id, name, url, triggers, token, created_by, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            hook.channel_id,
            hook.name,
            hook.url,
            hook.triggers.join(" "),
            hook.token,
            created_by,
            now
        ],
    )?;
    Ok(())
}

pub fn outgoing_webhooks(conn: &Connection, channel_id: i64) -> AppResult<Vec<OutgoingWebhook>> {
    let mut statement = conn.prepare(
        "SELECT id, name, url, triggers, token, last_at, last_error
         FROM outgoing_webhooks WHERE channel_id = ?1 ORDER BY id",
    )?;
    let hooks = statement.query_map([channel_id], |row| {
        let triggers: String = row.get(3)?;
        Ok(OutgoingWebhook {
            id: row.get(0)?,
            name: row.get(1)?,
            url: row.get(2)?,
            triggers: triggers.split_whitespace().map(ToOwned::to_owned).collect(),
            token: row.get(4)?,
            last_at: row.get(5)?,
            last_error: row.get(6)?,
        })
    })?;
    Ok(hooks.collect::<Result<_, _>>()?)
}

pub fn delete_outgoing_webhook(conn: &Connection, channel_id: i64, id: i64) -> AppResult<()> {
    conn.execute(
        "DELETE FROM outgoing_webhooks WHERE id = ?1 AND channel_id = ?2",
        params![id, channel_id],
    )?;
    Ok(())
}

pub fn record_outgoing_result(
    conn: &Connection,
    id: i64,
    now: i64,
    status: Option<u16>,
    error: Option<&str>,
) -> AppResult<()> {
    conn.execute(
        "UPDATE outgoing_webhooks SET last_at = ?1, last_status = ?2, last_error = ?3 WHERE id = ?4",
        params![now, status, error, id],
    )?;
    Ok(())
}

// Files

/// A file's metadata, for a file already written with [`crate::blobs`].
pub struct NewFile<'a> {
    pub name: &'a str,
    pub kind: crate::files::Kind,
    pub sha256: &'a str,
    pub size: usize,
}

pub fn insert_file(
    conn: &Connection,
    file: &NewFile<'_>,
    uploaded_by: i64,
    now: i64,
) -> AppResult<i64> {
    let id = next_id(conn, Numbered::Files)?;
    conn.execute(
        "INSERT INTO files (name, mime, size, data, sha256, uploaded_by, created_at, width, height, id)
         VALUES (?1, ?2, ?3, X'', ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            file.name,
            file.kind.mime,
            i64::try_from(file.size).unwrap_or(i64::MAX),
            file.sha256,
            uploaded_by,
            now,
            file.kind.video_size.map(|(width, _)| width),
            file.kind.video_size.map(|(_, height)| height),
            id,
        ],
    )?;
    Ok(id)
}

/// A stored file whose contents haven't been recognised.
pub struct UnrecognisedFile {
    pub id: i64,
    pub mime: String,
    pub sha256: String,
}

/// Up to `limit` files after file `after` that aren't known to be an image
/// or a video of a known size.
pub fn unrecognised_files(
    conn: &Connection,
    after: i64,
    limit: u32,
) -> AppResult<Vec<UnrecognisedFile>> {
    let mut statement = conn.prepare(
        "SELECT id, mime, sha256 FROM files
         WHERE id > ?1 AND mime NOT LIKE 'image/%' AND width IS NULL AND sha256 IS NOT NULL
         ORDER BY id LIMIT ?2",
    )?;
    let rows = statement.query_map(params![after, limit], |row| {
        Ok(UnrecognisedFile {
            id: row.get(0)?,
            mime: row.get(1)?,
            sha256: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn set_file_kind(conn: &Connection, file_id: i64, kind: crate::files::Kind) -> AppResult<()> {
    conn.execute(
        "UPDATE files SET mime = ?1, width = ?2, height = ?3 WHERE id = ?4",
        params![
            kind.mime,
            kind.video_size.map(|(width, _)| width),
            kind.video_size.map(|(_, height)| height),
            file_id
        ],
    )?;
    Ok(())
}

/// A stored file. Its bytes are on disk under `sha256`.
pub struct StoredFile {
    pub name: String,
    pub mime: String,
    pub sha256: String,
}

/// Returns the file if `user_id` may see it: they uploaded it, it is a
/// custom emoji, or it is attached to a message in a channel they can read.
pub fn readable_file(
    conn: &Connection,
    file_id: i64,
    user_id: i64,
) -> AppResult<Option<StoredFile>> {
    Ok(conn
        .query_row(
            "SELECT f.name, f.mime, f.sha256 FROM files f
             WHERE f.id = ?1 AND f.sha256 IS NOT NULL AND (
                 f.uploaded_by = ?2
                 OR EXISTS (SELECT 1 FROM custom_emoji e WHERE e.file_id = f.id)
                 OR EXISTS (SELECT 1 FROM users u WHERE u.avatar_file_id = f.id)
                 OR EXISTS (SELECT 1 FROM gif_library g WHERE g.file_id = f.id)
                 OR EXISTS (
                     SELECT 1 FROM message_files mf
                     JOIN messages m ON m.id = mf.message_id
                     JOIN channels c ON c.id = m.channel_id
                     WHERE mf.file_id = f.id AND ((c.kind = 'public' AND c.private = 0) OR EXISTS (
                         SELECT 1 FROM channel_members cm WHERE cm.channel_id = c.id AND cm.user_id = ?2))))",
            params![file_id, user_id],
            |row| {
                Ok(StoredFile {
                    name: row.get(0)?,
                    mime: row.get(1)?,
                    sha256: row.get(2)?,
                })
            },
        )
        .optional()?)
}

/// Files the user uploaded that are not yet attached to anything.
pub fn owns_unattached_file(conn: &Connection, file_id: i64, user_id: i64) -> AppResult<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM files f WHERE f.id = ?1 AND f.uploaded_by = ?2
             AND NOT EXISTS (SELECT 1 FROM message_files mf WHERE mf.file_id = f.id)
             AND NOT EXISTS (SELECT 1 FROM custom_emoji e WHERE e.file_id = f.id)
             AND NOT EXISTS (SELECT 1 FROM gif_library g WHERE g.file_id = f.id)",
            params![file_id, user_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

// The team's GIF library

#[derive(Debug, Clone)]
pub struct LibraryGif {
    pub id: i64,
    pub file_id: i64,
    pub title: String,
    pub tags: String,
    pub width: u32,
    pub height: u32,
    pub added_by: Option<i64>,
    pub adder: Option<String>,
    pub uses: i64,
}

const LIBRARY_COLUMNS: &str = "g.id, g.file_id, g.title, g.tags, g.width, g.height, g.added_by, \
     u.display_name, g.uses FROM gif_library g LEFT JOIN users u ON u.id = g.added_by";

fn library_gif_from_row(row: &Row<'_>) -> rusqlite::Result<LibraryGif> {
    Ok(LibraryGif {
        id: row.get(0)?,
        file_id: row.get(1)?,
        title: row.get(2)?,
        tags: row.get(3)?,
        width: row.get(4)?,
        height: row.get(5)?,
        added_by: row.get(6)?,
        adder: row.get(7)?,
        uses: row.get(8)?,
    })
}

/// Library GIFs whose title or tags contain every word of `query`, most
/// used first. An empty query lists everything.
pub fn library_gifs(conn: &Connection, query: &str, limit: u32) -> AppResult<Vec<LibraryGif>> {
    let words: Vec<String> = query
        .split_whitespace()
        .take(5)
        .map(|word| {
            let escaped = word
                .to_lowercase()
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            format!("%{escaped}%")
        })
        .collect();
    let mut sql = format!("SELECT {LIBRARY_COLUMNS} WHERE 1 = 1");
    for index in 1..=words.len() {
        // Writing to a String cannot fail.
        let _ = write!(
            sql,
            " AND lower(g.title || ' ' || g.tags) LIKE ?{index} ESCAPE '\\'"
        );
    }
    let _ = write!(sql, " ORDER BY g.uses DESC, g.id DESC LIMIT {limit}");
    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map(
        rusqlite::params_from_iter(words.iter()),
        library_gif_from_row,
    )?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn library_gif(conn: &Connection, id: i64) -> AppResult<Option<LibraryGif>> {
    Ok(conn
        .query_row(
            &format!("SELECT {LIBRARY_COLUMNS} WHERE g.id = ?1"),
            [id],
            library_gif_from_row,
        )
        .optional()?)
}

pub struct NewLibraryGif<'a> {
    pub file_id: i64,
    pub title: &'a str,
    pub tags: &'a str,
    pub width: u32,
    pub height: u32,
}

pub fn add_library_gif(
    conn: &Connection,
    gif: &NewLibraryGif<'_>,
    user_id: i64,
    now: i64,
) -> AppResult<i64> {
    conn.execute(
        "INSERT INTO gif_library (file_id, title, tags, width, height, added_by, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            gif.file_id,
            gif.title,
            gif.tags,
            gif.width,
            gif.height,
            user_id,
            now
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Removes a library GIF. Its file stays for messages that show it.
/// Removes a GIF and its file, so messages that showed it do not anymore.
pub fn delete_library_gif(conn: &Connection, id: i64) -> AppResult<()> {
    conn.execute(
        "DELETE FROM files WHERE id = (SELECT file_id FROM gif_library WHERE id = ?1)",
        [id],
    )?;
    Ok(())
}

pub fn count_gif_use(conn: &Connection, id: i64) -> AppResult<()> {
    conn.execute("UPDATE gif_library SET uses = uses + 1 WHERE id = ?1", [id])?;
    Ok(())
}

// Custom emoji

pub struct CustomEmoji {
    pub name: String,
    pub file_id: i64,
    pub created_by: Option<i64>,
    pub creator: Option<String>,
}

pub fn custom_emoji(conn: &Connection) -> AppResult<Vec<CustomEmoji>> {
    let mut statement = conn.prepare(
        "SELECT e.name, e.file_id, e.created_by, u.display_name
         FROM custom_emoji e LEFT JOIN users u ON u.id = e.created_by ORDER BY e.name",
    )?;
    let emoji = statement.query_map([], |row| {
        Ok(CustomEmoji {
            name: row.get(0)?,
            file_id: row.get(1)?,
            created_by: row.get(2)?,
            creator: row.get(3)?,
        })
    })?;
    Ok(emoji.collect::<Result<_, _>>()?)
}

pub fn add_custom_emoji(
    conn: &Connection,
    name: &str,
    file_id: i64,
    user_id: i64,
    now: i64,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO custom_emoji (name, file_id, created_by, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![name, file_id, user_id, now],
    )?;
    Ok(())
}

pub fn delete_custom_emoji(conn: &Connection, name: &str) -> AppResult<()> {
    let file_id: Option<i64> = conn
        .query_row(
            "SELECT file_id FROM custom_emoji WHERE name = ?1",
            [name],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(file_id) = file_id {
        conn.execute("DELETE FROM files WHERE id = ?1", [file_id])?;
    }
    Ok(())
}

/// Everything message rendering needs: custom emoji and usernames.
///
/// Every message and page needs it, and with thousands of accounts building
/// it is real work, so it is kept per database until an account or custom
/// emoji is added or removed. Accounts are never deleted and usernames
/// never change, so the newest account id tells whether any were added.
pub fn render_context(conn: &Connection) -> AppResult<std::sync::Arc<crate::markup::Context>> {
    use std::{
        collections::HashMap as Map,
        sync::{Arc, LazyLock, Mutex},
    };
    type Cached = (String, Arc<crate::markup::Context>);
    static CACHE: LazyLock<Mutex<Map<String, Cached>>> = LazyLock::new(Mutex::default);

    // Anything that changes what renders: new people and emoji, and who
    // has which badge.
    let fingerprint: String = conn.query_row(
        "SELECT COALESCE((SELECT MAX(id) FROM users), 0) || ':' ||
                (SELECT COUNT(*) || ':' || COALESCE(MAX(created_at), 0) FROM custom_emoji) || ':' ||
                (SELECT COALESCE(group_concat(id), '') FROM users WHERE is_admin = 1) || ':' ||
                (SELECT COALESCE(group_concat(id || name || badge || color), '') FROM roles) || ':' ||
                (SELECT COUNT(*) || ':' || COALESCE(SUM(user_id * 1000003 + role_id), 0) FROM user_roles)",
        [],
        |row| row.get(0),
    )?;
    let key = conn.path().unwrap_or_default().to_owned();
    if let Ok(cache) = CACHE.lock()
        && let Some((cached, ctx)) = cache.get(&key)
        && *cached == fingerprint
    {
        return Ok(Arc::clone(ctx));
    }
    let mut ctx = crate::markup::Context::default();
    for emoji in custom_emoji(conn)? {
        ctx.custom_emoji
            .insert(emoji.name, format!("/files/{}", emoji.file_id));
    }
    let mut statement = conn.prepare("SELECT lower(username) FROM users")?;
    for username in statement.query_map([], |row| row.get::<_, String>(0))? {
        ctx.usernames.insert(username?);
    }
    let mut statement =
        conn.prepare("SELECT id, username FROM users WHERE instance_id IS NOT NULL")?;
    for remote in statement.query_map([], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
    })? {
        let (id, username) = remote?;
        ctx.remote.insert(id, username);
    }
    let mut statement = conn.prepare(
        "SELECT u.id, CASE WHEN u.is_admin THEN 'Admin' ELSE r.name END, CASE WHEN u.is_admin THEN '' ELSE r.color END
         FROM users u LEFT JOIN user_roles ur ON ur.user_id = u.id
         LEFT JOIN roles r ON r.id = ur.role_id AND r.badge = 1
         WHERE u.is_admin = 1 OR r.id IS NOT NULL
         ORDER BY u.id, r.name COLLATE NOCASE",
    )?;
    for badge in statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })? {
        let (id, label, color) = badge?;
        ctx.badges
            .entry(id)
            .or_insert(crate::markup::Badge { label, color });
    }
    let ctx = Arc::new(ctx);
    // An in-memory database has no path, so it can't share a cache entry.
    if !key.is_empty()
        && let Ok(mut cache) = CACHE.lock()
    {
        cache.insert(key, (fingerprint, Arc::clone(&ctx)));
    }
    Ok(ctx)
}

// Reactions

/// Adds the reaction, or removes it if the user already reacted that way.
/// Returns whether it was added.
pub fn toggle_reaction(
    conn: &Connection,
    message_id: i64,
    user_id: i64,
    emoji: &str,
    now: i64,
) -> AppResult<bool> {
    let removed = conn.execute(
        "DELETE FROM reactions WHERE message_id = ?1 AND user_id = ?2 AND emoji = ?3",
        params![message_id, user_id, emoji],
    )?;
    if removed == 0 {
        conn.execute(
            "INSERT INTO reactions (message_id, user_id, emoji, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![message_id, user_id, emoji, now],
        )?;
    }
    Ok(removed == 0)
}

/// Adds an automation's reaction. Returns false if it already reacted so.
pub fn add_automation_reaction(
    conn: &Connection,
    message_id: i64,
    automation_id: i64,
    emoji: &str,
    now: i64,
) -> AppResult<bool> {
    let added = conn.execute(
        "INSERT OR IGNORE INTO automation_reactions (message_id, automation_id, emoji, created_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![message_id, automation_id, emoji, now],
    )?;
    Ok(added > 0)
}

/// How much Sideporch holds, for the system page.
#[derive(Debug, Clone, Default)]
pub struct Counts {
    pub users: i64,
    pub channels: i64,
    pub messages: i64,
    pub files: i64,
    pub reactions: i64,
    pub automations: i64,
    pub push_subscriptions: i64,
}

pub fn counts(conn: &Connection) -> AppResult<Counts> {
    let count = |table: &str| -> AppResult<i64> {
        Ok(
            conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })?,
        )
    };
    Ok(Counts {
        users: count("users")?,
        channels: count("channels")?,
        messages: count("messages")?,
        files: count("files")?,
        reactions: count("reactions")?,
        automations: count("automations")?,
        push_subscriptions: count("push_subscriptions")?,
    })
}

// Settings

pub fn setting(conn: &Connection, key: &str) -> AppResult<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()?)
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> AppResult<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

pub fn delete_setting(conn: &Connection, key: &str) -> AppResult<()> {
    conn.execute("DELETE FROM settings WHERE key = ?1", [key])?;
    Ok(())
}

// Push subscriptions

#[derive(Debug, Clone)]
pub struct PushSubscription {
    pub endpoint: String,
    pub user_id: i64,
    pub p256dh: String,
    pub auth: String,
}

/// Saves a subscription for as long as `session` lasts.
pub fn save_push_subscription(
    conn: &Connection,
    subscription: &PushSubscription,
    session: &[u8],
    now: i64,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO push_subscriptions (endpoint, user_id, p256dh, auth, created_at, session) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (endpoint) DO UPDATE SET user_id = excluded.user_id, p256dh = excluded.p256dh, auth = excluded.auth,
             session = excluded.session",
        params![subscription.endpoint, subscription.user_id, subscription.p256dh, subscription.auth, now, session],
    )?;
    Ok(())
}

pub fn delete_push_subscription(
    conn: &Connection,
    endpoint: &str,
    user_id: Option<i64>,
) -> AppResult<()> {
    conn.execute(
        "DELETE FROM push_subscriptions WHERE endpoint = ?1 AND (?2 IS NULL OR user_id = ?2)",
        params![endpoint, user_id],
    )?;
    Ok(())
}

pub fn push_subscriptions(conn: &Connection, user_ids: &[i64]) -> AppResult<Vec<PushSubscription>> {
    let ids = serde_json::to_string(user_ids).map_err(crate::error::AppError::internal)?;
    let mut statement = conn.prepare(
        "SELECT endpoint, user_id, p256dh, auth FROM push_subscriptions p
         WHERE user_id IN (SELECT value FROM json_each(?1)) AND (session IS NULL OR EXISTS (
             SELECT 1 FROM sessions s WHERE s.token_hash = p.session AND s.expires_at > ?2))",
    )?;
    let subscriptions = statement.query_map(params![ids, crate::now_ms()], |row| {
        Ok(PushSubscription {
            endpoint: row.get(0)?,
            user_id: row.get(1)?,
            p256dh: row.get(2)?,
            auth: row.get(3)?,
        })
    })?;
    Ok(subscriptions.collect::<Result<_, _>>()?)
}

/// Who hears about a new message.
#[derive(Debug, Default)]
pub struct Recipients {
    /// Push notifications: the other members of a direct conversation,
    /// people in the thread, anyone mentioned, whom the message quotes, and
    /// people who want to hear about every post in the channel.
    pub notify: Vec<i64>,
    /// People mentioned by name, or by `@channel` and `@here`.
    pub mentioned: Vec<i64>,
    /// People who wrote in the thread or follow it, without having
    /// unfollowed it, for their Activity page.
    pub thread: Vec<i64>,
    /// The author of the message this one quotes.
    pub quoted: Vec<i64>,
    /// Whether this is a direct conversation.
    pub direct: bool,
}

/// The people `message` mentions by name, or with `@channel` or `@here`,
/// which don't reach into channels someone muted or left.
fn mentioned_people(conn: &Connection, message: &Message, direct: bool) -> AppResult<Vec<i64>> {
    let text = message.body.to_lowercase();
    let everyone = mentions(&text, "channel") || mentions(&text, "here");
    let mut mentioned = Vec::new();
    // Only look at everyone for @channel and @here; otherwise only at the
    // names written in the message.
    let names: Vec<String> = if everyone {
        Vec::new()
    } else {
        mentioned_names(&text)
    };
    if everyone || !names.is_empty() {
        let names = serde_json::to_string(&names).map_err(crate::error::AppError::internal)?;
        // Usernames compare without case, so the names find them by index.
        let who = if everyone {
            "?2 = ?2"
        } else {
            "u.username IN (SELECT value FROM json_each(?2))"
        };
        // Muted and left channels only reach people mentioned by name.
        let mut statement = conn.prepare(&format!(
            "SELECT u.id, lower(u.username), COALESCE(p.muted OR p.hidden, 0) FROM users u
             LEFT JOIN channel_prefs p ON p.user_id = u.id AND p.channel_id = ?1
             WHERE u.deactivated_at IS NULL AND {who}"
        ))?;
        for user in statement.query_map(params![message.channel_id, names], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
            ))
        })? {
            let (id, username, quiet) = user?;
            if (everyone && !quiet && !direct) || mentions(&text, &username) {
                mentioned.push(id);
            }
        }
    }
    Ok(mentioned)
}

/// People who hear about every post in a channel, until they mute or leave it.
fn wanting_every(conn: &Connection, channel_id: i64) -> AppResult<Vec<i64>> {
    let mut statement = conn.prepare_cached(
        "SELECT p.user_id FROM channel_prefs p JOIN users u ON u.id = p.user_id
         WHERE p.channel_id = ?1 AND p.every = 1 AND NOT p.muted AND NOT p.hidden
           AND u.deactivated_at IS NULL",
    )?;
    let people = statement
        .query_map([channel_id], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(people)
}

/// Works out who hears about `message`. Only people who can read the
/// channel are included, and never the sender.
pub fn recipients(
    conn: &Connection,
    message: &Message,
    sender: Option<i64>,
) -> AppResult<Recipients> {
    let members = audience(conn, message.channel_id)?;
    let readers: Option<std::collections::HashSet<i64>> = members
        .as_ref()
        .map(|members| members.iter().copied().collect());
    let direct = members.is_some()
        && conn.query_row(
            "SELECT kind = 'dm' FROM channels WHERE id = ?1",
            [message.channel_id],
            |row| row.get::<_, bool>(0),
        )?;
    let mut thread = Vec::new();
    if let Some(parent) = message.parent_id {
        // Everyone who wrote in the thread or follows it, except people who
        // explicitly unfollowed it.
        let mut statement = conn.prepare(
            "SELECT user_id FROM messages
             WHERE (id = ?1 OR parent_id = ?1) AND user_id IS NOT NULL
               AND user_id NOT IN (SELECT user_id FROM thread_follows WHERE root_message_id = ?1 AND following = 0)
             UNION
             SELECT user_id FROM thread_follows WHERE root_message_id = ?1 AND following = 1",
        )?;
        for user in statement.query_map([parent], |row| row.get::<_, i64>(0))? {
            thread.push(user?);
        }
    }
    let mut mentioned = mentioned_people(conn, message, direct)?;
    let mut quoted = Vec::new();
    if let Some(Quote::Message(original)) = &message.quote {
        // Like `@channel`, a reply doesn't reach into a channel its reader
        // muted or left.
        let mut statement = conn.prepare(
            "SELECT u.id FROM messages q JOIN users u ON u.id = q.user_id
             LEFT JOIN channel_prefs p ON p.user_id = u.id AND p.channel_id = q.channel_id
             WHERE q.id = ?1 AND u.deactivated_at IS NULL AND NOT COALESCE(p.muted OR p.hidden, 0)",
        )?;
        for user in statement.query_map([original.id], |row| row.get::<_, i64>(0))? {
            quoted.push(user?);
        }
    }
    let keep = |ids: &mut Vec<i64>| {
        ids.sort_unstable();
        ids.dedup();
        ids.retain(|id| {
            Some(*id) != sender && readers.as_ref().is_none_or(|readers| readers.contains(id))
        });
    };
    keep(&mut thread);
    keep(&mut mentioned);
    keep(&mut quoted);
    let mut notify: Vec<i64> = if direct {
        members.unwrap_or_default()
    } else if message.parent_id.is_none() {
        wanting_every(conn, message.channel_id)?
    } else {
        Vec::new()
    };
    // Everyone in a direct conversation hears about it, except replies in a
    // thread they unfollowed. Being mentioned still reaches them, below.
    if direct && let Some(parent) = message.parent_id {
        let mut statement = conn.prepare(
            "SELECT user_id FROM thread_follows WHERE root_message_id = ?1 AND following = 0",
        )?;
        let unfollowed = statement
            .query_map([parent], |row| row.get::<_, i64>(0))?
            .collect::<Result<std::collections::HashSet<i64>, _>>()?;
        notify.retain(|id| !unfollowed.contains(id));
    }
    notify.extend(&thread);
    notify.extend(&mentioned);
    notify.extend(&quoted);
    keep(&mut notify);
    Ok(Recipients {
        notify,
        mentioned,
        thread,
        quoted,
        direct,
    })
}

/// Adds a new message to the Activity pages of the people it concerns.
pub fn record_activity(
    conn: &Connection,
    message_id: i64,
    recipients: &Recipients,
) -> AppResult<()> {
    // One write, however many people `@channel` reaches.
    let tx = conn.unchecked_transaction()?;
    for (users, reason) in [
        (&recipients.thread, "reply"),
        (&recipients.quoted, "quote"),
        (&recipients.mentioned, "mention"),
    ] {
        for user in users {
            tx.execute(
                "INSERT INTO activity (user_id, message_id, reason) VALUES (?1, ?2, ?3)
                 ON CONFLICT (user_id, message_id) DO UPDATE SET reason = excluded.reason",
                params![user, message_id, reason],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Why a message is on someone's Activity page. A message is there once,
/// for the most direct reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// It mentions them.
    Mention,
    /// It quotes a message of theirs.
    Quote,
    /// It's in a thread they follow.
    Reply,
}

/// One entry on someone's Activity page.
pub struct ActivityItem {
    pub located: Located,
    pub reason: Reason,
    pub new: bool,
}

/// Recent mentions, quotes and thread replies for `user_id`, newest first. Marks
/// them seen.
pub fn activity(conn: &Connection, user_id: i64) -> AppResult<Vec<ActivityItem>> {
    let seen: i64 = conn.query_row(
        "SELECT activity_seen_id FROM users WHERE id = ?1",
        [user_id],
        |row| row.get(0),
    )?;
    let mut statement = conn.prepare(
        &format!(
            "{MESSAGE_SELECT} JOIN activity a ON a.message_id = m.id
         WHERE a.user_id = ?1 ORDER BY m.id DESC LIMIT 100"
        )
        .replace(
            "FROM messages m LEFT JOIN",
            ", a.reason FROM messages m LEFT JOIN",
        ),
    )?;
    let rows = statement
        .query_map([user_id], |row| {
            let reason = match row.get_ref(MESSAGE_COLUMNS)?.as_str()? {
                "mention" => Reason::Mention,
                "quote" => Reason::Quote,
                _ => Reason::Reply,
            };
            Ok((message_from_row(row)?, reason))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let (mut messages, reasons): (Vec<Message>, Vec<Reason>) = rows.into_iter().unzip();
    hydrate(conn, &mut messages)?;
    let mut items = Vec::new();
    for (message, reason) in messages.into_iter().zip(reasons) {
        let new = message.id > seen;
        if let Some(located) = locate(conn, user_id, message)? {
            items.push(ActivityItem {
                located,
                reason,
                new,
            });
        }
    }
    conn.execute(
        "UPDATE users SET activity_seen_id = MAX(activity_seen_id,
             COALESCE((SELECT MAX(message_id) FROM activity WHERE user_id = ?1), 0)) WHERE id = ?1",
        [user_id],
    )?;
    Ok(items)
}

/// A thread someone follows, for the Threads list on their Activity page.
pub struct FollowedThread {
    /// The thread's first message.
    pub located: Located,
    /// Whether it has replies from others that this person hasn't seen.
    pub unread: bool,
}

/// Threads `user_id` follows in channels they can still read: unread ones
/// first, then the most recent. A thread is followed if the person chose
/// to follow it or wrote in it, unless they chose to unfollow it.
pub fn followed_threads(conn: &Connection, user_id: i64) -> AppResult<Vec<FollowedThread>> {
    let mut statement = conn.prepare(&format!(
        "SELECT m.id,
             EXISTS (SELECT 1 FROM messages r WHERE r.parent_id = m.id AND r.deleted_at IS NULL
                 AND r.user_id IS NOT ?1
                 AND r.id > COALESCE((SELECT t.last_read_id FROM thread_reads t
                                      WHERE t.user_id = ?1 AND t.root_message_id = m.id), m.id)) AS unread
         FROM messages m JOIN channels c ON c.id = m.channel_id
         WHERE m.parent_id IS NULL AND m.deleted_at IS NULL AND {}
           AND m.id IN (SELECT root_message_id FROM thread_follows WHERE user_id = ?1 AND following = 1
                        UNION SELECT COALESCE(parent_id, id) FROM messages WHERE user_id = ?1)
           -- A post nobody has replied to is not a thread yet, unless followed.
           AND (EXISTS (SELECT 1 FROM messages r WHERE r.parent_id = m.id)
                OR EXISTS (SELECT 1 FROM thread_follows f
                           WHERE f.user_id = ?1 AND f.root_message_id = m.id AND f.following = 1))
           AND NOT EXISTS (SELECT 1 FROM thread_follows f
                           WHERE f.user_id = ?1 AND f.root_message_id = m.id AND f.following = 0)
         ORDER BY unread DESC,
             COALESCE((SELECT MAX(r.id) FROM messages r WHERE r.parent_id = m.id), m.id) DESC
         LIMIT 50",
        can_read(1)
    ))?;
    let rows = statement
        .query_map([user_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, bool>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut threads = Vec::new();
    for (id, unread) in rows {
        if let Some(message) = message(conn, id)?
            && let Some(located) = locate(conn, user_id, message)?
        {
            threads.push(FollowedThread { located, unread });
        }
    }
    Ok(threads)
}

/// Whether lowercase `text` notifies a whole channel.
pub fn mentions_everyone(text: &str) -> bool {
    mentions(text, "channel") || mentions(text, "here")
}

/// Whether lowercase `text` contains `@name` as a whole word. `@name@server`
/// names someone on another server, not the `name` here.
fn mentions(text: &str, name: &str) -> bool {
    let needle = format!("@{name}");
    text.match_indices(&needle).any(|(index, _)| {
        let before = text.get(..index).and_then(|t| t.chars().last());
        let rest = text.get(index.saturating_add(needle.len())..).unwrap_or("");
        let after = rest.chars().next();
        let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
        let elsewhere = after == Some('@') && rest.chars().nth(1).is_some_and(word);
        !before.is_some_and(word) && !after.is_some_and(|c| word(c) && c != '.') && !elsewhere
    })
}

/// The names `@mentioned` in `text`, including `name@server` for people on
/// other servers, in the order they appear.
pub fn mentioned_names(text: &str) -> Vec<String> {
    let name_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
    let server_char = |c: char| name_char(c) || c == ':';
    let mut names = Vec::new();
    let mut previous = None;
    for (index, c) in text.char_indices() {
        let at_word_start = !previous.is_some_and(name_char);
        previous = Some(c);
        if c != '@' || !at_word_start {
            continue;
        }
        let rest = text.get(index.saturating_add(1)..).unwrap_or("");
        let end = rest.find(|c: char| !name_char(c)).unwrap_or(rest.len());
        let name = rest.get(..end).unwrap_or("").trim_end_matches('.');
        if name.is_empty() {
            continue;
        }
        let after = rest.get(name.len()..).unwrap_or("");
        let server = after
            .strip_prefix('@')
            .map(|server| {
                let end = server
                    .find(|c: char| !server_char(c))
                    .unwrap_or(server.len());
                server.get(..end).unwrap_or("").trim_end_matches(['.', ':'])
            })
            .filter(|server| !server.is_empty());
        names.push(server.map_or_else(|| name.to_owned(), |server| format!("{name}@{server}")));
    }
    names
}

// Automations

#[derive(Debug, Clone)]
pub struct Automation {
    pub id: i64,
    pub name: String,
    pub source: String,
    pub enabled: bool,
    pub last_error: Option<String>,
    pub updated_at: i64,
    /// The secret part of the automation's webhook URL.
    pub hook_token: String,
    /// `automation`, or `library` for code other scripts `require`.
    pub kind: String,
    pub language: Language,
    /// The settings the automation's file declares.
    pub settings: Vec<crate::automations::settings::Declaration>,
}

const AUTOMATION_COLUMNS: &str = "id, name, source, enabled, last_error, updated_at, COALESCE(hook_token, ''), kind, COALESCE(settings, '[]'), language";

fn automation_from_row(row: &Row<'_>) -> rusqlite::Result<Automation> {
    // A list that no longer reads as declarations is treated as none.
    let settings: String = row.get(8)?;
    let language: String = row.get(9)?;
    Ok(Automation {
        id: row.get(0)?,
        name: row.get(1)?,
        source: row.get(2)?,
        enabled: row.get(3)?,
        last_error: row.get(4)?,
        updated_at: row.get(5)?,
        hook_token: row.get(6)?,
        kind: row.get(7)?,
        language: Language::from_key(&language).unwrap_or_default(),
        settings: serde_json::from_str(&settings).unwrap_or_default(),
    })
}

pub fn automations(conn: &Connection) -> AppResult<Vec<Automation>> {
    let mut statement = conn.prepare(&format!(
        "SELECT {AUTOMATION_COLUMNS} FROM automations ORDER BY name COLLATE NOCASE"
    ))?;
    let automations = statement.query_map([], automation_from_row)?;
    Ok(automations.collect::<Result<_, _>>()?)
}

pub fn automation(conn: &Connection, id: i64) -> AppResult<Option<Automation>> {
    Ok(conn
        .query_row(
            &format!("SELECT {AUTOMATION_COLUMNS} FROM automations WHERE id = ?1"),
            [id],
            automation_from_row,
        )
        .optional()?)
}

/// The automation whose webhook URL carries `token`.
pub fn automation_by_hook_token(conn: &Connection, token: &str) -> AppResult<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT id FROM automations WHERE hook_token = ?1",
            [token],
            |row| row.get(0),
        )
        .optional()?)
}

pub fn new_hook_token(conn: &Connection, id: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE automations SET hook_token = lower(hex(randomblob(20))) WHERE id = ?1",
        [id],
    )?;
    Ok(())
}

/// What to save, and who saved it with which tool.
pub struct AutomationEdit<'a> {
    pub name: &'a str,
    pub source: &'a str,
    pub enabled: bool,
    pub user_id: i64,
    /// `editor`, `AI`, `restore`, or `MCP: <token name>`.
    pub saved_with: &'a str,
    /// Only used when creating: `automation` or `library`.
    pub kind: &'a str,
    /// Only used when creating; an automation keeps its language.
    pub language: Language,
}

/// Versions kept per automation.
const KEPT_VERSIONS: i64 = 50;

/// Creates or updates an automation and records a version when the source
/// changed. Returns its id.
pub fn save_automation(
    conn: &mut Connection,
    id: Option<i64>,
    edit: &AutomationEdit<'_>,
    now: i64,
) -> AppResult<i64> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let id = if let Some(id) = id {
        tx.execute(
            "UPDATE automations SET name = ?1, source = ?2, enabled = ?3, last_error = NULL, updated_at = ?4 WHERE id = ?5",
            params![edit.name, edit.source, edit.enabled, now, id],
        )?;
        id
    } else {
        tx.execute(
            "INSERT INTO automations (name, source, enabled, created_by, created_at, updated_at, hook_token, kind, language)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, lower(hex(randomblob(20))), ?6, ?7)",
            params![
                edit.name,
                edit.source,
                edit.enabled,
                edit.user_id,
                now,
                edit.kind,
                edit.language.key()
            ],
        )?;
        tx.last_insert_rowid()
    };
    let latest: Option<String> = tx
        .query_row(
            "SELECT source FROM automation_versions WHERE automation_id = ?1 ORDER BY id DESC LIMIT 1",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    if latest.as_deref() != Some(edit.source) {
        tx.execute(
            "INSERT INTO automation_versions (automation_id, source, saved_by, saved_with, saved_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, edit.source, edit.user_id, edit.saved_with, now],
        )?;
        tx.execute(
            "DELETE FROM automation_versions WHERE automation_id = ?1 AND id NOT IN
             (SELECT id FROM automation_versions WHERE automation_id = ?1 ORDER BY id DESC LIMIT ?2)",
            params![id, KEPT_VERSIONS],
        )?;
    }
    tx.commit()?;
    Ok(id)
}

/// Whether another library than `except` is called `name`.
pub fn library_name_taken(conn: &Connection, name: &str, except: Option<i64>) -> AppResult<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM automations WHERE kind = 'library' AND name = ?1 AND id IS NOT ?2",
            params![name, except],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

pub fn delete_automation(conn: &Connection, id: i64) -> AppResult<()> {
    conn.execute("DELETE FROM automations WHERE id = ?1", [id])?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct AutomationVersion {
    pub id: i64,
    pub source: String,
    pub saved_by: Option<String>,
    pub saved_with: String,
    pub saved_at: i64,
}

/// Saved versions, newest first.
pub fn automation_versions(conn: &Connection, id: i64) -> AppResult<Vec<AutomationVersion>> {
    let mut statement = conn.prepare(
        "SELECT v.id, v.source, u.display_name, v.saved_with, v.saved_at
         FROM automation_versions v LEFT JOIN users u ON u.id = v.saved_by
         WHERE v.automation_id = ?1 ORDER BY v.id DESC",
    )?;
    let versions = statement.query_map([id], |row| {
        Ok(AutomationVersion {
            id: row.get(0)?,
            source: row.get(1)?,
            saved_by: row.get(2)?,
            saved_with: row.get(3)?,
            saved_at: row.get(4)?,
        })
    })?;
    Ok(versions.collect::<Result<_, _>>()?)
}

#[derive(Debug, Clone)]
pub struct AutomationRun {
    pub trigger: String,
    pub started_at: i64,
    pub duration_us: i64,
    pub output: String,
    pub error: Option<String>,
}

/// Runs kept per automation.
const KEPT_RUNS: i64 = 100;

pub fn record_automation_run(
    conn: &Connection,
    id: i64,
    trigger: &str,
    started_at: i64,
    duration_us: i64,
    output: &str,
    error: Option<&str>,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO automation_runs (automation_id, trigger, started_at, duration_us, output, error)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, trigger, started_at, duration_us, output, error],
    )?;
    conn.execute(
        "DELETE FROM automation_runs WHERE automation_id = ?1 AND id NOT IN
         (SELECT id FROM automation_runs WHERE automation_id = ?1 ORDER BY id DESC LIMIT ?2)",
        params![id, KEPT_RUNS],
    )?;
    Ok(())
}

/// The newest `limit` runs, newest first.
pub fn automation_runs(conn: &Connection, id: i64, limit: i64) -> AppResult<Vec<AutomationRun>> {
    let mut statement = conn.prepare(
        "SELECT trigger, started_at, duration_us, output, error FROM automation_runs
         WHERE automation_id = ?1 ORDER BY id DESC LIMIT ?2",
    )?;
    let runs = statement.query_map(params![id, limit], |row| {
        Ok(AutomationRun {
            trigger: row.get(0)?,
            started_at: row.get(1)?,
            duration_us: row.get(2)?,
            output: row.get(3)?,
            error: row.get(4)?,
        })
    })?;
    Ok(runs.collect::<Result<_, _>>()?)
}

/// All saved data of an automation, for dry runs.
pub fn automation_values(conn: &Connection, id: i64) -> AppResult<HashMap<String, String>> {
    let mut statement = conn
        .prepare("SELECT key, value FROM automation_data WHERE automation_id = ?1 LIMIT 10000")?;
    let values = statement.query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(values.collect::<Result<_, _>>()?)
}

/// Where an automation was installed from: the file's address, and the
/// version and checksum the store listed for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationOrigin {
    pub url: String,
    pub version: Option<String>,
    pub sha256: Option<String>,
}

/// The automations that were installed from somewhere, by id.
pub fn automation_origins(conn: &Connection) -> AppResult<HashMap<i64, AutomationOrigin>> {
    let mut statement = conn.prepare(
        "SELECT id, origin_url, origin_version, origin_sha256 FROM automations WHERE origin_url IS NOT NULL",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get(0)?,
            AutomationOrigin {
                url: row.get(1)?,
                version: row.get(2)?,
                sha256: row.get(3)?,
            },
        ))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn set_automation_origin(
    conn: &Connection,
    id: i64,
    origin: &AutomationOrigin,
) -> AppResult<()> {
    conn.execute(
        "UPDATE automations SET origin_url = ?1, origin_version = ?2, origin_sha256 = ?3 WHERE id = ?4",
        params![origin.url, origin.version, origin.sha256, id],
    )?;
    Ok(())
}

/// The settings an automation's file declares, replacing those it had.
pub fn set_automation_declarations(
    conn: &Connection,
    id: i64,
    declarations: &[crate::automations::settings::Declaration],
) -> AppResult<()> {
    let json = serde_json::to_string(declarations).map_err(crate::error::AppError::internal)?;
    conn.execute(
        "UPDATE automations SET settings = ?1 WHERE id = ?2",
        params![json, id],
    )?;
    // A value the new declaration wouldn't accept falls back to its default,
    // and counts as missing if the setting is required.
    for (name, text) in automation_setting_values(conn, id)? {
        let declared = declarations
            .iter()
            .find(|declaration| declaration.name == name);
        let fits = match declared {
            None => true,
            Some(declaration) => {
                match crate::automations::settings::check_value(declaration, &text) {
                    Err(_) => false,
                    // A channel setting can only name a public channel.
                    Ok(value) => {
                        declaration.kind != "channel" || public_channel_id(conn, &value)?.is_some()
                    }
                }
            }
        };
        if !fits {
            conn.execute(
                "DELETE FROM automation_settings WHERE automation_id = ?1 AND name = ?2",
                params![id, name],
            )?;
        }
    }
    Ok(())
}

/// The values an admin set for an automation's settings, by name.
pub fn automation_setting_values(conn: &Connection, id: i64) -> AppResult<HashMap<String, String>> {
    let mut statement =
        conn.prepare("SELECT name, value FROM automation_settings WHERE automation_id = ?1")?;
    let values = statement.query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(values.collect::<Result<_, _>>()?)
}

/// Sets, or with `None` clears, several settings of an automation at once.
pub fn save_automation_settings(
    conn: &mut Connection,
    id: i64,
    changes: &[(String, Option<String>)],
) -> AppResult<()> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    for (name, value) in changes {
        match value {
            Some(value) => tx.execute(
                "INSERT INTO automation_settings (automation_id, name, value) VALUES (?1, ?2, ?3)
                 ON CONFLICT (automation_id, name) DO UPDATE SET value = excluded.value",
                params![id, name, value],
            )?,
            None => tx.execute(
                "DELETE FROM automation_settings WHERE automation_id = ?1 AND name = ?2",
                params![id, name],
            )?,
        };
    }
    tx.commit()?;
    Ok(())
}

pub fn set_automation_error(conn: &Connection, id: i64, error: Option<&str>) -> AppResult<()> {
    conn.execute(
        "UPDATE automations SET last_error = ?1 WHERE id = ?2",
        params![error, id],
    )?;
    Ok(())
}

pub fn automation_value(conn: &Connection, id: i64, key: &str) -> AppResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM automation_data WHERE automation_id = ?1 AND key = ?2",
            params![id, key],
            |row| row.get(0),
        )
        .optional()?)
}

pub fn set_automation_value(
    conn: &Connection,
    id: i64,
    key: &str,
    value: Option<&str>,
) -> AppResult<()> {
    match value {
        Some(value) => conn.execute(
            "INSERT INTO automation_data (automation_id, key, value) VALUES (?1, ?2, ?3)
             ON CONFLICT (automation_id, key) DO UPDATE SET value = excluded.value",
            params![id, key, value],
        )?,
        None => conn.execute(
            "DELETE FROM automation_data WHERE automation_id = ?1 AND key = ?2",
            params![id, key],
        )?,
    };
    Ok(())
}

// API tokens for the MCP endpoint

#[derive(Debug, Clone)]
pub struct ApiToken {
    pub id: i64,
    pub name: String,
    pub owner: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

pub fn create_api_token(
    conn: &Connection,
    user_id: i64,
    name: &str,
    token_hash: &[u8],
    now: i64,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO api_tokens (user_id, name, token_hash, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![user_id, name, token_hash, now],
    )?;
    Ok(())
}

pub fn api_tokens(conn: &Connection) -> AppResult<Vec<ApiToken>> {
    let mut statement = conn.prepare(
        "SELECT t.id, t.name, u.display_name, t.created_at, t.last_used_at
         FROM api_tokens t JOIN users u ON u.id = t.user_id ORDER BY t.id DESC",
    )?;
    let tokens = statement.query_map([], |row| {
        Ok(ApiToken {
            id: row.get(0)?,
            name: row.get(1)?,
            owner: row.get(2)?,
            created_at: row.get(3)?,
            last_used_at: row.get(4)?,
        })
    })?;
    Ok(tokens.collect::<Result<_, _>>()?)
}

pub fn delete_api_token(conn: &Connection, id: i64) -> AppResult<()> {
    conn.execute("DELETE FROM api_tokens WHERE id = ?1", [id])?;
    Ok(())
}

/// The admin a token belongs to, as (user id, token name), recording the
/// use. Tokens of people who are no longer admins stop working.
pub fn use_api_token(
    conn: &Connection,
    token_hash: &[u8],
    now: i64,
) -> AppResult<Option<(i64, String)>> {
    let found: Option<(i64, i64, String)> = conn
        .query_row(
            "SELECT t.id, u.id, t.name FROM api_tokens t JOIN users u ON u.id = t.user_id
             WHERE t.token_hash = ?1 AND u.is_admin = 1 AND u.deactivated_at IS NULL",
            [token_hash],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((token_id, user_id, name)) = found else {
        return Ok(None);
    };
    conn.execute(
        "UPDATE api_tokens SET last_used_at = ?1 WHERE id = ?2",
        params![now, token_id],
    )?;
    Ok(Some((user_id, name)))
}

#[cfg(test)]
mod tests {
    use super::{direct_key, join_names, mentioned_names, mentions};

    #[test]
    fn a_new_declaration_drops_saved_values_it_would_not_accept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sideporch.db");
        crate::db::create_at_version(&path, crate::db::schema_version()).unwrap();
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "INSERT INTO automations (id, name, source, created_at, updated_at) VALUES (1, 'a', '', 0, 0);
             INSERT INTO channels (id, kind, name, created_at) VALUES (1, 'public', 'general', 0);
             INSERT INTO automation_settings (automation_id, name, value) VALUES
               (1, 'count', 'many'), (1, 'room', 'general'), (1, 'alerts', 'nowhere');",
        )
        .unwrap();
        let declarations: Vec<crate::automations::settings::Declaration> =
            serde_json::from_value(serde_json::json!([
                { "name": "count", "type": "number", "required": true },
                { "name": "room", "type": "channel" },
                { "name": "alerts", "type": "channel" },
            ]))
            .unwrap();
        super::set_automation_declarations(&conn, 1, &declarations).unwrap();
        let saved = super::automation_setting_values(&conn, 1).unwrap();
        assert_eq!(saved.get("count"), None, "no longer a valid number");
        assert_eq!(saved.get("room").map(String::as_str), Some("general"));
        assert_eq!(saved.get("alerts"), None, "no public channel has that name");
        assert_eq!(
            crate::automations::settings::missing_required(&declarations, &saved),
            ["count"]
        );
    }

    #[test]
    fn unfollowing_a_thread_in_a_conversation_stops_its_notices() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sideporch.db");
        crate::db::create_at_version(&path, crate::db::schema_version()).unwrap();
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "INSERT INTO users (id, username, display_name, password_hash, is_admin, created_at) VALUES
               (1, 'ada', 'Ada', 'x', 1, 0), (2, 'bea', 'Bea', 'x', 0, 0), (3, 'cy', 'Cy', 'x', 0, 0);
             INSERT INTO channels (id, kind, dm_key, created_at) VALUES (1, 'dm', '1:2:3', 0);
             INSERT INTO channel_members (channel_id, user_id) VALUES (1, 1), (1, 2), (1, 3);
             INSERT INTO messages (id, channel_id, parent_id, user_id, body, created_at) VALUES
               (1, 1, NULL, 1, 'plan', 0),
               (2, 1, 1, 1, 'first reply', 0),
               (3, 1, 1, 1, 'over to @bea', 0),
               (4, 1, NULL, 1, 'new topic', 0);
             INSERT INTO thread_follows (user_id, root_message_id, following, updated_at) VALUES (2, 1, 0, 0);",
        )
        .unwrap();
        let notified = |id: i64| {
            let message = super::message(&conn, id).unwrap().unwrap();
            super::recipients(&conn, &message, Some(1)).unwrap().notify
        };
        assert_eq!(notified(2), [3], "Bea unfollowed this thread");
        assert_eq!(notified(3), [2, 3], "a mention still reaches her");
        assert_eq!(notified(4), [2, 3], "the rest of the conversation does too");
    }

    #[test]
    fn a_conversation_is_keyed_by_its_sorted_people() {
        assert_eq!(direct_key(&[9, 2]), "2:9");
        assert_eq!(direct_key(&[2, 9]), "2:9");
        assert_eq!(direct_key(&[5, 2, 9]), "2:5:9");
        assert_eq!(direct_key(&[9, 5, 2]), "2:5:9");
        // Notes to self keep the two-person form they always had.
        assert_eq!(direct_key(&[4, 4]), "4:4");
        assert_eq!(direct_key(&[7]), "7:7");
    }

    #[test]
    fn names_read_as_a_sentence_and_stop_short() {
        let names = |list: &[&str]| {
            list.iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(join_names(&[]), "");
        assert_eq!(join_names(&names(&["Ada"])), "Ada");
        assert_eq!(join_names(&names(&["Ada", "Grace"])), "Ada and Grace");
        assert_eq!(
            join_names(&names(&["Ada", "Grace", "Linus"])),
            "Ada, Grace and Linus"
        );
        assert_eq!(
            join_names(&names(&["Ada", "Grace", "Linus", "Bea", "Cat"])),
            "Ada, Grace, Linus and 2 more"
        );
    }

    #[test]
    fn names_people_from_other_servers_with_their_server() {
        let text = "hi @ada, @bea@chat.b.org and @cy@127.0.0.1:8080. mail@x.y @here.";
        assert_eq!(
            mentioned_names(text),
            ["ada", "bea@chat.b.org", "cy@127.0.0.1:8080", "here"]
        );
    }

    #[test]
    fn a_mention_of_someone_elsewhere_is_not_a_mention_of_the_local_namesake() {
        let text = "thanks @bea@chat.b.org!";
        assert!(!mentions(text, "bea"));
        assert!(mentions(text, "bea@chat.b.org"));
        assert!(mentions("thanks @bea.", "bea"));
        assert!(!mentions("thanks @beatrice", "bea"));
    }
}
