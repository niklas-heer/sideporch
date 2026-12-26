use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use rusqlite::{Connection, OptionalExtension as _, Transaction, params};

use crate::error::{AppError, AppResult};

/// One step of the schema's history: SQL, or Rust code for changes SQL
/// can't express, such as rebuilding the search index.
enum Migration {
    Sql(&'static str),
    Code(fn(&Transaction<'_>) -> AppResult<()>),
}

/// Schema migrations, applied in order. `PRAGMA user_version` records how
/// many have run, so released entries must never change; append new ones.
const MIGRATIONS: &[Migration] = &[
    Migration::Sql(
        r"
CREATE TABLE users (
    id INTEGER PRIMARY KEY,
    username TEXT NOT NULL UNIQUE COLLATE NOCASE,
    display_name TEXT NOT NULL,
    password_hash TEXT NOT NULL,
    is_admin INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);

CREATE TABLE sessions (
    token_hash BLOB PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);

CREATE TABLE invites (
    token TEXT PRIMARY KEY,
    created_by INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    uses INTEGER NOT NULL DEFAULT 0,
    revoked INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE channels (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('public', 'dm')),
    name TEXT UNIQUE COLLATE NOCASE,
    topic TEXT NOT NULL DEFAULT '',
    dm_key TEXT UNIQUE,
    created_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE channel_members (
    channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (channel_id, user_id)
);

CREATE TABLE webhooks (
    id INTEGER PRIMARY KEY,
    channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    token TEXT NOT NULL UNIQUE,
    created_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE messages (
    id INTEGER PRIMARY KEY,
    channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    parent_id INTEGER REFERENCES messages(id) ON DELETE CASCADE,
    user_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
    webhook_id INTEGER REFERENCES webhooks(id) ON DELETE SET NULL,
    bot_name TEXT,
    bot_icon_url TEXT,
    body TEXT NOT NULL,
    attachments TEXT,
    created_at INTEGER NOT NULL
);
CREATE INDEX messages_by_channel ON messages (channel_id, parent_id, id);
CREATE INDEX messages_by_parent ON messages (parent_id, id);

CREATE TABLE reads (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    last_read_id INTEGER NOT NULL,
    PRIMARY KEY (user_id, channel_id)
);
",
    ),
    Migration::Sql(
        r"
-- Full-text search. Rows are written by the application (message text,
-- attachment text and file names); the trigger keeps deletions in sync.
CREATE VIRTUAL TABLE messages_fts USING fts5(content, tokenize = 'unicode61 remove_diacritics 2');
INSERT INTO messages_fts (rowid, content) SELECT id, body FROM messages;
CREATE TRIGGER messages_fts_delete AFTER DELETE ON messages BEGIN
    DELETE FROM messages_fts WHERE rowid = old.id;
END;

-- Uploaded files live in the database so one file holds everything.
CREATE TABLE files (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    mime TEXT NOT NULL,
    size INTEGER NOT NULL,
    data BLOB NOT NULL,
    uploaded_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE message_files (
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    PRIMARY KEY (message_id, file_id)
);
CREATE INDEX message_files_by_file ON message_files (file_id);

CREATE TABLE custom_emoji (
    name TEXT PRIMARY KEY,
    file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    created_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE reactions (
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    emoji TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (message_id, user_id, emoji)
);

CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE push_subscriptions (
    endpoint TEXT PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    p256dh TEXT NOT NULL,
    auth TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE automations (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    source TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    last_error TEXT,
    created_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE automation_data (
    automation_id INTEGER NOT NULL REFERENCES automations(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY (automation_id, key)
);

ALTER TABLE messages ADD COLUMN automation_id INTEGER REFERENCES automations(id) ON DELETE SET NULL;
",
    ),
    Migration::Sql(
        r"
ALTER TABLE automations ADD COLUMN hook_token TEXT;
UPDATE automations SET hook_token = lower(hex(randomblob(20)));
CREATE UNIQUE INDEX automations_by_hook_token ON automations (hook_token);

CREATE TABLE automation_versions (
    id INTEGER PRIMARY KEY,
    automation_id INTEGER NOT NULL REFERENCES automations(id) ON DELETE CASCADE,
    source TEXT NOT NULL,
    saved_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    saved_with TEXT NOT NULL,
    saved_at INTEGER NOT NULL
);
CREATE INDEX automation_versions_by_automation ON automation_versions (automation_id, id);
INSERT INTO automation_versions (automation_id, source, saved_by, saved_with, saved_at)
    SELECT id, source, created_by, 'editor', updated_at FROM automations;

CREATE TABLE automation_runs (
    id INTEGER PRIMARY KEY,
    automation_id INTEGER NOT NULL REFERENCES automations(id) ON DELETE CASCADE,
    trigger TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    duration_us INTEGER NOT NULL,
    output TEXT NOT NULL,
    error TEXT
);
CREATE INDEX automation_runs_by_automation ON automation_runs (automation_id, id);

CREATE TABLE automation_reactions (
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    automation_id INTEGER NOT NULL REFERENCES automations(id) ON DELETE CASCADE,
    emoji TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (message_id, automation_id, emoji)
);

CREATE TABLE api_tokens (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    token_hash BLOB NOT NULL UNIQUE,
    created_at INTEGER NOT NULL,
    last_used_at INTEGER
);
",
    ),
    Migration::Sql(
        r"
ALTER TABLE automations ADD COLUMN kind TEXT NOT NULL DEFAULT 'automation';

CREATE TABLE secrets (
    name TEXT PRIMARY KEY,
    nonce BLOB NOT NULL,
    value BLOB NOT NULL,
    updated_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    updated_at INTEGER NOT NULL
);
",
    ),
    Migration::Sql(
        r"
ALTER TABLE files ADD COLUMN sha256 TEXT;
CREATE INDEX files_by_sha256 ON files (sha256);

ALTER TABLE users ADD COLUMN avatar_file_id INTEGER REFERENCES files(id) ON DELETE SET NULL;
ALTER TABLE users ADD COLUMN status_emoji TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN status_text TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN bio TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN links TEXT NOT NULL DEFAULT '[]';
ALTER TABLE users ADD COLUMN favorite_emoji TEXT NOT NULL DEFAULT '';

ALTER TABLE messages ADD COLUMN gif TEXT;
",
    ),
    Migration::Sql(
        r"
CREATE TABLE gif_library (
    id INTEGER PRIMARY KEY,
    file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    tags TEXT NOT NULL DEFAULT '',
    width INTEGER NOT NULL DEFAULT 0,
    height INTEGER NOT NULL DEFAULT 0,
    added_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    uses INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX gif_library_by_file ON gif_library (file_id);
",
    ),
    Migration::Sql(
        r"
ALTER TABLE messages ADD COLUMN edited_at INTEGER;
ALTER TABLE messages ADD COLUMN deleted_at INTEGER;
ALTER TABLE messages ADD COLUMN pinned_at INTEGER;
ALTER TABLE messages ADD COLUMN pinned_by INTEGER REFERENCES users(id) ON DELETE SET NULL;
CREATE INDEX messages_pinned ON messages (channel_id, pinned_at) WHERE pinned_at IS NOT NULL;

CREATE TABLE saved_messages (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, message_id)
);
",
    ),
    Migration::Sql(
        r"
ALTER TABLE users ADD COLUMN deactivated_at INTEGER;

CREATE TABLE password_resets (
    token_hash BLOB PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);
",
    ),
    Migration::Sql(
        r"
ALTER TABLE channels ADD COLUMN private INTEGER NOT NULL DEFAULT 0;

-- Per person: `hidden` for a public channel they left, `muted` for one
-- that shouldn't draw attention.
CREATE TABLE channel_prefs (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    hidden INTEGER NOT NULL DEFAULT 0,
    muted INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (user_id, channel_id)
);
",
    ),
    Migration::Sql(
        r"
-- Mentions and thread replies for each person's Activity page.
CREATE TABLE activity (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    reason TEXT NOT NULL CHECK (reason IN ('mention', 'reply')),
    PRIMARY KEY (user_id, message_id)
);
CREATE INDEX activity_by_message ON activity (message_id);
ALTER TABLE users ADD COLUMN activity_seen_id INTEGER NOT NULL DEFAULT 0;
",
    ),
    Migration::Sql(
        r"
-- The browser reports each person's time zone, for reading `at 3pm`.
ALTER TABLE users ADD COLUMN timezone TEXT NOT NULL DEFAULT 'UTC';

CREATE TABLE reminders (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    text TEXT NOT NULL,
    message_id INTEGER REFERENCES messages(id) ON DELETE SET NULL,
    remind_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX reminders_due ON reminders (remind_at);

CREATE TABLE scheduled_messages (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    parent_id INTEGER REFERENCES messages(id) ON DELETE CASCADE,
    body TEXT NOT NULL,
    send_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX scheduled_messages_due ON scheduled_messages (send_at);
",
    ),
    Migration::Sql(
        r"
ALTER TABLE messages ADD COLUMN preview TEXT;
",
    ),
    Migration::Sql(
        r"
-- Where an imported message came from, so imports never add it twice.
ALTER TABLE messages ADD COLUMN import_id TEXT;
CREATE UNIQUE INDEX messages_by_import_id ON messages (import_id) WHERE import_id IS NOT NULL;
ALTER TABLE messages ADD COLUMN slack_format INTEGER NOT NULL DEFAULT 0;
",
    ),
    Migration::Sql(
        r"
-- A poll's question and options; votes are one per person.
ALTER TABLE messages ADD COLUMN poll TEXT;
CREATE TABLE poll_votes (
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    option INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (message_id, user_id)
);

-- Buttons under an automation's message.
ALTER TABLE messages ADD COLUMN buttons TEXT;

CREATE TABLE outgoing_webhooks (
    id INTEGER PRIMARY KEY,
    channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    url TEXT NOT NULL,
    triggers TEXT NOT NULL DEFAULT '',
    token TEXT NOT NULL,
    created_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    last_at INTEGER,
    last_status INTEGER,
    last_error TEXT
);
CREATE INDEX outgoing_webhooks_by_channel ON outgoing_webhooks (channel_id);
",
    ),
    Migration::Sql(
        r"
-- Who may start threads, reply and react in a channel: `everyone`, or
-- `managers` for announcement channels. Admins always manage.
ALTER TABLE channels ADD COLUMN post_policy TEXT NOT NULL DEFAULT 'everyone';
ALTER TABLE channels ADD COLUMN reply_policy TEXT NOT NULL DEFAULT 'everyone';
ALTER TABLE channels ADD COLUMN react_policy TEXT NOT NULL DEFAULT 'everyone';
CREATE TABLE channel_managers (
    channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (channel_id, user_id)
);
INSERT INTO channel_managers (channel_id, user_id)
    SELECT id, created_by FROM channels WHERE kind = 'public' AND created_by IS NOT NULL;
",
    ),
    Migration::Sql(
        r"
-- A theme name and `system`, `light` or `dark`; empty means the
-- instance's default.
ALTER TABLE users ADD COLUMN theme TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN appearance TEXT NOT NULL DEFAULT '';
",
    ),
    Migration::Sql(
        r"
-- Choices in polls where people pick several options (rank 0) or rank
-- them (1 is the favorite). Single-choice polls keep using poll_votes.
CREATE TABLE poll_marks (
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    option INTEGER NOT NULL,
    rank INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (message_id, user_id, option)
);
",
    ),
    Migration::Code(rebuild_search),
    Migration::Sql(
        r"
-- Trust levels: 0 New, 1 Basic, 2 Member, 3 Regular, 4 Leader. People who
-- were already here keep doing everything they could: members start at 2.
ALTER TABLE users ADD COLUMN trust_level INTEGER NOT NULL DEFAULT 1;
ALTER TABLE users ADD COLUMN trust_locked INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN days_visited INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN last_visit_day TEXT NOT NULL DEFAULT '';
-- Timed out by a moderator until then: they read but don't post.
ALTER TABLE users ADD COLUMN muted_until INTEGER;
UPDATE users SET trust_level = CASE WHEN is_admin THEN 4 ELSE 2 END;
CREATE INDEX messages_by_user ON messages (user_id, created_at);

CREATE TABLE roles (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    description TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL
);
CREATE TABLE user_roles (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role_id INTEGER NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, role_id)
);
CREATE TABLE role_permissions (
    role_id INTEGER NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    permission TEXT NOT NULL,
    PRIMARY KEY (role_id, permission)
);
-- The trust level a permission asks for, when an admin changed it from
-- the default; NULL for admins and roles only.
CREATE TABLE permission_levels (
    permission TEXT PRIMARY KEY,
    min_level INTEGER
);

-- People who asked to join and wait for approval.
CREATE TABLE signups (
    id INTEGER PRIMARY KEY,
    username TEXT NOT NULL UNIQUE COLLATE NOCASE,
    display_name TEXT NOT NULL,
    password_hash TEXT NOT NULL,
    note TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL
);

CREATE TABLE reports (
    id INTEGER PRIMARY KEY,
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    reporter_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    reason TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    resolved_at INTEGER,
    resolved_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    outcome TEXT,
    UNIQUE (message_id, reporter_id)
);
CREATE INDEX reports_open ON reports (resolved_at);
",
    ),
    Migration::Sql(
        r"
-- Passkeys: a public key per device, in SPKI form, and its COSE algorithm.
CREATE TABLE passkeys (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    credential_id BLOB NOT NULL UNIQUE,
    public_key BLOB NOT NULL,
    algorithm INTEGER NOT NULL,
    sign_count INTEGER NOT NULL DEFAULT 0,
    transports TEXT NOT NULL DEFAULT '',
    name TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    last_used_at INTEGER
);
CREATE INDEX passkeys_by_user ON passkeys (user_id);
ALTER TABLE users ADD COLUMN webauthn_handle BLOB;

-- Authenticator apps: the secret, sealed with the secret key, and the
-- last 30-second step used, so a code works once.
ALTER TABLE users ADD COLUMN totp_secret TEXT;
ALTER TABLE users ADD COLUMN totp_last_step INTEGER NOT NULL DEFAULT 0;
CREATE TABLE recovery_codes (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    code_hash BLOB NOT NULL,
    used_at INTEGER,
    PRIMARY KEY (user_id, code_hash)
);

-- A confirmed address, for sign-in links and password resets.
ALTER TABLE users ADD COLUMN email TEXT;
CREATE UNIQUE INDEX users_by_email ON users (email) WHERE email IS NOT NULL;
CREATE TABLE login_links (
    token_hash BLOB PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    purpose TEXT NOT NULL,
    email TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);

-- Between the password and the second step of signing in.
CREATE TABLE pending_logins (
    token_hash BLOB PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0
);
",
    ),
    Migration::Sql(
        r"
-- How someone likes messages read aloud: a voice and a speed; empty and 1
-- follow the instance's choice.
ALTER TABLE users ADD COLUMN speech_voice TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN speech_speed REAL NOT NULL DEFAULT 1.0;
",
    ),
    Migration::Sql(
        r"
-- Other Sideporch servers: connected ones, requests either way, and
-- servers only known because a shared channel's host passed on people
-- from them ('relayed'). `handle` is the host and port people's names
-- carry there, as in `ada@chat.example.org`.
CREATE TABLE instances (
    id INTEGER PRIMARY KEY,
    url TEXT NOT NULL UNIQUE,
    handle TEXT NOT NULL UNIQUE COLLATE NOCASE,
    name TEXT NOT NULL DEFAULT '',
    public_key BLOB,
    status TEXT NOT NULL CHECK (status IN ('requested', 'pending', 'connected', 'declined', 'disconnected', 'relayed')),
    note TEXT NOT NULL DEFAULT '',
    allow_direct INTEGER NOT NULL DEFAULT 1,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

-- People from other servers are accounts here that can't sign in.
ALTER TABLE users ADD COLUMN instance_id INTEGER REFERENCES instances(id) ON DELETE SET NULL;
ALTER TABLE users ADD COLUMN remote_id INTEGER;
CREATE UNIQUE INDEX users_by_remote ON users (instance_id, remote_id) WHERE instance_id IS NOT NULL;

-- Channels shared between servers. The host keeps the channel and passes
-- everything on; each guest keeps a copy. `remote_channel_id` is the
-- channel's id on the other server.
CREATE TABLE shared_channels (
    channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    instance_id INTEGER NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('host', 'guest')),
    remote_channel_id INTEGER,
    status TEXT NOT NULL CHECK (status IN ('invited', 'active', 'ended')),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (channel_id, instance_id)
);
CREATE INDEX shared_channels_by_remote ON shared_channels (instance_id, remote_channel_id);

-- Channels other servers offered to share, waiting for an admin here.
CREATE TABLE channel_offers (
    id INTEGER PRIMARY KEY,
    instance_id INTEGER NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
    remote_channel_id INTEGER NOT NULL,
    name TEXT NOT NULL,
    topic TEXT NOT NULL DEFAULT '',
    private INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    UNIQUE (instance_id, remote_channel_id)
);

-- Messages written on another server, as `handle#id` there.
ALTER TABLE messages ADD COLUMN remote_uid TEXT;
CREATE UNIQUE INDEX messages_by_remote_uid ON messages (channel_id, remote_uid) WHERE remote_uid IS NOT NULL;

-- What other servers still have to hear, oldest first.
CREATE TABLE federation_outbox (
    id INTEGER PRIMARY KEY,
    instance_id INTEGER NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
    event TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    next_at INTEGER NOT NULL,
    last_error TEXT,
    created_at INTEGER NOT NULL
);
CREATE INDEX federation_outbox_by_instance ON federation_outbox (instance_id, id);

-- Recent request nonces, so a signed request can't be sent twice.
CREATE TABLE federation_nonces (
    instance_id INTEGER NOT NULL,
    nonce TEXT NOT NULL,
    seen_at INTEGER NOT NULL,
    PRIMARY KEY (instance_id, nonce)
);
",
    ),
    Migration::Sql(
        r"
-- Statistics: people may leave the rankings, and periods are read by time.
ALTER TABLE users ADD COLUMN hide_from_rankings INTEGER NOT NULL DEFAULT 0;
CREATE INDEX messages_by_time ON messages (created_at);
",
    ),
    Migration::Sql(
        r"
-- Statistics read only these columns, so a period is read from the
-- indexes alone, several times faster than from the tables.
DROP INDEX messages_by_time;
CREATE INDEX messages_for_statistics ON messages (created_at, channel_id, user_id, deleted_at, webhook_id, automation_id);
CREATE INDEX reactions_for_statistics ON reactions (created_at, message_id, user_id, emoji);
",
    ),
    Migration::Sql(
        r"
-- The addresses each account used lately, kept for 30 days.
CREATE TABLE addresses (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    ip TEXT NOT NULL,
    first_seen INTEGER NOT NULL,
    last_seen INTEGER NOT NULL,
    PRIMARY KEY (user_id, ip)
);
CREATE INDEX addresses_by_ip ON addresses (ip);

-- Addresses, ranges, emails and email domains that may not use the server.
CREATE TABLE bans (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('address', 'email')),
    value TEXT NOT NULL,
    reason TEXT NOT NULL DEFAULT '',
    created_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER
);
",
    ),
    Migration::Sql(
        r"
-- Roles can show as a badge next to their people's names, in a color.
ALTER TABLE roles ADD COLUMN badge INTEGER NOT NULL DEFAULT 0;
ALTER TABLE roles ADD COLUMN color TEXT NOT NULL DEFAULT 'gray';
-- The trust level someone was last told about; NULL until first noted.
ALTER TABLE users ADD COLUMN level_noticed INTEGER;
",
    ),
    Migration::Sql(
        r"
-- Channels that demo resets keep.
ALTER TABLE channels ADD COLUMN kept INTEGER NOT NULL DEFAULT 0;
",
    ),
    Migration::Sql(
        r"
-- When `sideporch reset-link --reset-sign-in` began recovering the
-- account; until a new password is set, only reset links sign it in.
ALTER TABLE users ADD COLUMN recovering_since INTEGER;
",
    ),
    Migration::Sql(
        r"
-- Notification controls: a pause that ends at `notifications_paused_until`
-- (milliseconds), and quiet hours that repeat weekly on the person's own
-- clock. Times are minutes after midnight; days are a bitmask with Monday
-- as bit 0 and Sunday as bit 6.
ALTER TABLE users ADD COLUMN notifications_paused_until INTEGER;
ALTER TABLE users ADD COLUMN quiet_hours_enabled INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN quiet_hours_start INTEGER NOT NULL DEFAULT 1320;
ALTER TABLE users ADD COLUMN quiet_hours_end INTEGER NOT NULL DEFAULT 420;
ALTER TABLE users ADD COLUMN quiet_hours_days INTEGER NOT NULL DEFAULT 127;
",
    ),
    Migration::Sql(
        r"
-- Threads people follow on purpose. `following = 0` is an explicit
-- unfollow, which holds even while they are still among the people who
-- wrote in the thread; `following = 1` follows it without posting.
CREATE TABLE thread_follows (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    root_message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    following INTEGER NOT NULL CHECK (following IN (0, 1)),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, root_message_id)
);
CREATE INDEX thread_follows_by_root ON thread_follows (root_message_id);

-- The newest reply each person has seen in a thread. Replies after it
-- from other people are unread. Without a row, every reply is unread.
CREATE TABLE thread_reads (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    root_message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    last_read_id INTEGER NOT NULL,
    PRIMARY KEY (user_id, root_message_id)
);
-- People who already took part in a thread with replies have read it, so
-- upgrading doesn't mark every old thread unread.
INSERT INTO thread_reads (user_id, root_message_id, last_read_id)
SELECT p.user_id, p.root, MAX(r.id)
FROM (SELECT DISTINCT user_id, COALESCE(parent_id, id) AS root FROM messages WHERE user_id IS NOT NULL) p
JOIN messages r ON r.parent_id = p.root
GROUP BY p.user_id, p.root;
",
    ),
    Migration::Sql(
        r"
-- Sign-ins through an OpenID Connect provider, from the redirect to the
-- provider until its answer comes back. Each one is used once.
CREATE TABLE oidc_logins (
    state_hash BLOB PRIMARY KEY,
    browser_hash BLOB NOT NULL,
    nonce TEXT NOT NULL,
    verifier TEXT NOT NULL,
    issuer TEXT NOT NULL,
    purpose TEXT NOT NULL CHECK (purpose IN ('sign-in', 'link')),
    user_id INTEGER REFERENCES users(id) ON DELETE CASCADE,
    next TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);
-- The account each provider identity signs in: the issuer and the subject it
-- gives someone. An email address proves nothing about an account, so it
-- never links one.
CREATE TABLE oidc_identities (
    issuer TEXT NOT NULL,
    subject TEXT NOT NULL,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    last_used_at INTEGER,
    PRIMARY KEY (issuer, subject)
);
CREATE INDEX oidc_identities_by_user ON oidc_identities (user_id);
",
    ),
    Migration::Sql(
        r"
-- The browser's id for a send, so a retried send is stored once. Scoped to
-- the author: two people's ids never meet, and nobody learns another's.
ALTER TABLE messages ADD COLUMN client_nonce TEXT;
CREATE UNIQUE INDEX messages_by_client_nonce ON messages (user_id, client_nonce) WHERE client_nonce IS NOT NULL;
",
    ),
    Migration::Sql(
        r"
-- Bots: named identities for the chat API, each with its own tokens. A
-- token is kept only as its SHA-256 hash. Channel scope `all` means every
-- public channel; `list` means the channels in bot_token_channels.
CREATE TABLE bots (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    display_name TEXT NOT NULL,
    icon TEXT,
    created_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    revoked_at INTEGER
);

CREATE TABLE bot_tokens (
    id INTEGER PRIMARY KEY,
    bot_id INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    token_hash BLOB NOT NULL UNIQUE,
    label TEXT NOT NULL,
    scopes TEXT NOT NULL,
    channel_scope TEXT NOT NULL CHECK (channel_scope IN ('all', 'list')),
    expires_at INTEGER,
    last_used_at INTEGER,
    created_at INTEGER NOT NULL,
    revoked_at INTEGER
);
CREATE INDEX bot_tokens_by_bot ON bot_tokens (bot_id);

CREATE TABLE bot_token_channels (
    token_id INTEGER NOT NULL REFERENCES bot_tokens(id) ON DELETE CASCADE,
    channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    PRIMARY KEY (token_id, channel_id)
);

-- The bot a message was posted through, if any, so it can be traced.
ALTER TABLE messages ADD COLUMN bot_id INTEGER REFERENCES bots(id) ON DELETE SET NULL;
",
    ),
    Migration::Sql(
        r"
-- Where an automation was installed from, so Sideporch can offer a newer
-- version. NULL for automations written here or imported from a file.
ALTER TABLE automations ADD COLUMN origin_url TEXT;
ALTER TABLE automations ADD COLUMN origin_version TEXT;
ALTER TABLE automations ADD COLUMN origin_sha256 TEXT;
",
    ),
    Migration::Sql(
        r"
-- The settings an automation declares in its file (a JSON list), and the
-- values an admin set for them.
ALTER TABLE automations ADD COLUMN settings TEXT;
CREATE TABLE automation_settings (
    automation_id INTEGER NOT NULL REFERENCES automations(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY (automation_id, name)
);
",
    ),
    Migration::Sql(
        r"
-- The size a video is shown at. Videos stored before this are recognised
-- in the background (see files.rs).
ALTER TABLE files ADD COLUMN width INTEGER;
ALTER TABLE files ADD COLUMN height INTEGER;
",
    ),
    Migration::Sql(
        r"
-- Sounds in open tabs (see sounds.rs). Off until someone turns them on.
ALTER TABLE users ADD COLUMN sounds_enabled INTEGER NOT NULL DEFAULT 0;
-- Whether every message that notifies plays one, or only direct messages
-- and mentions.
ALTER TABLE users ADD COLUMN sounds_every INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN sound TEXT NOT NULL DEFAULT 'chime';
",
    ),
    Migration::Sql(
        r"
-- The language an automation or library is written in: 'lua' or 'morrow'.
ALTER TABLE automations ADD COLUMN language TEXT NOT NULL DEFAULT 'lua';
",
    ),
    Migration::Sql(
        r"
-- Quoted replies: a message can answer another one in its conversation.
-- `quotes` says whether it does, so a quote whose original is gone still
-- shows as one: 0 for no quote, 1 for a message (`quoted_id` is NULL once
-- it is deleted), 2 for one another server never sent here.
ALTER TABLE messages ADD COLUMN quotes INTEGER NOT NULL DEFAULT 0;
ALTER TABLE messages ADD COLUMN quoted_id INTEGER REFERENCES messages(id) ON DELETE SET NULL;
CREATE INDEX messages_by_quoted ON messages (quoted_id) WHERE quoted_id IS NOT NULL;
ALTER TABLE scheduled_messages ADD COLUMN quotes INTEGER NOT NULL DEFAULT 0;
ALTER TABLE scheduled_messages ADD COLUMN quoted_id INTEGER REFERENCES messages(id) ON DELETE SET NULL;
CREATE INDEX scheduled_by_quoted ON scheduled_messages (quoted_id) WHERE quoted_id IS NOT NULL;
-- Activity also lists replies that quote you.
CREATE TABLE activity_with_quotes (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    reason TEXT NOT NULL CHECK (reason IN ('mention', 'quote', 'reply')),
    PRIMARY KEY (user_id, message_id)
);
INSERT INTO activity_with_quotes (user_id, message_id, reason)
    SELECT user_id, message_id, reason FROM activity;
DROP TABLE activity;
ALTER TABLE activity_with_quotes RENAME TO activity;
CREATE INDEX activity_by_message ON activity (message_id);
",
    ),
    Migration::Sql(
        r"
-- The highest id ever given out, so a new row never takes the id of a
-- deleted one: links, read positions, connected servers and browser caches
-- would mistake it for the old one. See next_id.
CREATE TABLE used_ids (name TEXT PRIMARY KEY, last_id INTEGER NOT NULL) WITHOUT ROWID;
INSERT INTO used_ids (name, last_id) VALUES
    ('messages', MAX(COALESCE((SELECT MAX(id) FROM messages), 0),
                     COALESCE((SELECT MAX(last_read_id) FROM reads), 0),
                     COALESCE((SELECT MAX(last_read_id) FROM thread_reads), 0))),
    ('channels', COALESCE((SELECT MAX(id) FROM channels), 0)),
    ('files', COALESCE((SELECT MAX(id) FROM files), 0));
CREATE TRIGGER messages_used_ids AFTER DELETE ON messages BEGIN
    UPDATE used_ids SET last_id = old.id WHERE name = 'messages' AND last_id < old.id;
END;
CREATE TRIGGER channels_used_ids AFTER DELETE ON channels BEGIN
    UPDATE used_ids SET last_id = old.id WHERE name = 'channels' AND last_id < old.id;
END;
CREATE TRIGGER files_used_ids AFTER DELETE ON files BEGIN
    UPDATE used_ids SET last_id = old.id WHERE name = 'files' AND last_id < old.id;
END;
",
    ),
    Migration::Sql(
        r"
-- A scheduled message outlives the thread or channel it was meant for, so
-- its writer gets the text back when it can't be sent (see later.rs).
CREATE TABLE scheduled_messages_kept (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    channel_id INTEGER NOT NULL,
    parent_id INTEGER,
    body TEXT NOT NULL,
    send_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    quotes INTEGER NOT NULL DEFAULT 0,
    quoted_id INTEGER REFERENCES messages(id) ON DELETE SET NULL
);
INSERT INTO scheduled_messages_kept (id, user_id, channel_id, parent_id, body, send_at, created_at, quotes, quoted_id)
    SELECT id, user_id, channel_id, parent_id, body, send_at, created_at, quotes, quoted_id FROM scheduled_messages;
DROP TABLE scheduled_messages;
ALTER TABLE scheduled_messages_kept RENAME TO scheduled_messages;
CREATE INDEX scheduled_messages_due ON scheduled_messages (send_at);
CREATE INDEX scheduled_by_quoted ON scheduled_messages (quoted_id) WHERE quoted_id IS NOT NULL;
",
    ),
    Migration::Sql(
        r"
-- Push notifications belong to the sign-in that asked for them, and end with
-- it. Older ones are tied to one when their browser next opens a page.
ALTER TABLE push_subscriptions ADD COLUMN session BLOB REFERENCES sessions(token_hash) ON DELETE CASCADE;
CREATE INDEX push_subscriptions_session ON push_subscriptions (session);
CREATE INDEX push_subscriptions_user ON push_subscriptions (user_id);
",
    ),
    Migration::Sql(
        r"
-- What every page and message looks up. The newest message of a channel
-- needs an index without the thread in the middle.
CREATE INDEX messages_by_channel_id ON messages (channel_id, id);
CREATE INDEX messages_by_user_id ON messages (user_id, id);
CREATE INDEX reactions_by_user ON reactions (user_id, emoji, created_at);
CREATE INDEX users_by_avatar ON users (avatar_file_id) WHERE avatar_file_id IS NOT NULL;
CREATE INDEX users_admins ON users (id) WHERE is_admin = 1;
CREATE INDEX custom_emoji_by_file ON custom_emoji (file_id);
",
    ),
    Migration::Sql(
        r"
-- Per person: `every` for a channel whose every post notifies them, not
-- only the ones that mention them.
ALTER TABLE channel_prefs ADD COLUMN every INTEGER NOT NULL DEFAULT 0;
CREATE INDEX channel_prefs_every ON channel_prefs (channel_id) WHERE every = 1;
",
    ),
    Migration::Sql(
        r"
-- An old page must not cancel a newer scheduled message or reminder.
INSERT INTO used_ids (name, last_id) VALUES
    ('scheduled_messages', COALESCE((SELECT MAX(id) FROM scheduled_messages), 0)),
    ('reminders', COALESCE((SELECT MAX(id) FROM reminders), 0));
CREATE TRIGGER scheduled_messages_used_ids AFTER DELETE ON scheduled_messages BEGIN
    UPDATE used_ids SET last_id = old.id WHERE name = 'scheduled_messages' AND last_id < old.id;
END;
CREATE TRIGGER reminders_used_ids AFTER DELETE ON reminders BEGIN
    UPDATE used_ids SET last_id = old.id WHERE name = 'reminders' AND last_id < old.id;
END;
",
    ),
    Migration::Sql(
        r"
-- The version a person ran when they last looked at What's new.
ALTER TABLE users ADD COLUMN news_seen TEXT NOT NULL DEFAULT '';
",
    ),
];

/// Recreates the search index with prefix indexes, which make the prefix
/// matching every search does fast, and a view of its vocabulary for
/// spelling suggestions. Poll options become searchable too.
fn rebuild_search(tx: &Transaction<'_>) -> AppResult<()> {
    tx.execute_batch(
        "DROP TABLE messages_fts;
         CREATE VIRTUAL TABLE messages_fts USING fts5(
             content, tokenize = 'unicode61 remove_diacritics 2', prefix = '2 3');
         CREATE VIRTUAL TABLE messages_fts_terms USING fts5vocab(messages_fts, 'row');",
    )?;
    crate::store::rebuild_search_index(tx)?;
    tx.execute_batch("INSERT INTO messages_fts (messages_fts) VALUES ('optimize');")?;
    Ok(())
}

/// The schema version this build writes: one per migration.
pub fn schema_version() -> i64 {
    i64::try_from(MIGRATIONS.len()).unwrap_or(i64::MAX)
}

/// The `SQLite` database. rusqlite is synchronous, so every query runs on
/// Tokio's blocking pool: writes behind one connection, and reads on a few
/// read-only ones, which neither wait for writes nor hold them up.
#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
    readers: Arc<Readers>,
}

/// Read-only connections, opened when more reads run at once than before.
struct Readers {
    path: PathBuf,
    /// One permit per connection that may exist.
    free: Arc<tokio::sync::Semaphore>,
    idle: Mutex<Vec<Connection>>,
}

impl Readers {
    fn new(path: &Path) -> Self {
        let count = std::thread::available_parallelism()
            .map_or(4, std::num::NonZero::get)
            .clamp(2, 6);
        Self {
            path: path.to_owned(),
            free: Arc::new(tokio::sync::Semaphore::new(count)),
            idle: Mutex::default(),
        }
    }

    /// A connection nobody uses; the caller holds a permit.
    fn take(&self) -> AppResult<Connection> {
        let idle = self
            .idle
            .lock()
            .map_err(|_| AppError::internal("database lock poisoned"))?
            .pop();
        idle.map_or_else(|| connect_reader(&self.path), Ok)
    }

    fn give_back(&self, conn: Connection) {
        if let Ok(mut idle) = self.idle.lock() {
            idle.push(conn);
        }
    }
}

impl Db {
    /// Opens the database and brings its schema up to date. Before changing
    /// a database an older version wrote, it keeps a copy in
    /// `upgrade-backups/` next to it.
    pub fn open(path: &Path) -> AppResult<Self> {
        let mut conn = connect(path)?;
        let applied = user_version(&conn)?;
        check_not_newer(&conn, applied)?;
        if applied > 0 && applied < schema_version() {
            let kept = keep_copy(&conn, path, applied)?;
            tracing::info!(
                from = applied,
                to = schema_version(),
                copy = %kept.display(),
                "upgrading the database; kept a copy of it first"
            );
        }
        migrate(&mut conn, schema_version())?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            readers: Arc::new(Readers::new(path)),
        })
    }

    /// Runs `f` on a read-only connection, where it sees everything
    /// committed so far, and nothing that is committed while it runs: all of
    /// a page shows the same moment. With the write-ahead log, reads there neither wait
    /// for writes nor hold them up, so whatever only reads goes here.
    pub async fn read<T, F>(&self, f: F) -> AppResult<T>
    where
        F: FnOnce(&Connection) -> AppResult<T> + Send + 'static,
        T: Send + 'static,
    {
        let permit = Arc::clone(&self.readers.free)
            .acquire_owned()
            .await
            .map_err(AppError::internal)?;
        let readers = Arc::clone(&self.readers);
        tokio::task::spawn_blocking(move || {
            // Held here, because the read goes on when nobody waits for it
            // any more, such as after a browser gave up on the page.
            let _permit = permit;
            let conn = readers.take()?;
            let result = conn
                .unchecked_transaction()
                .map_err(Into::into)
                .and_then(|snapshot| f(&snapshot));
            readers.give_back(conn);
            result
        })
        .await
        .map_err(AppError::internal)?
    }

    /// Runs `f` with exclusive access to the connection.
    pub async fn call<T, F>(&self, f: F) -> AppResult<T>
    where
        F: FnOnce(&mut Connection) -> AppResult<T> + Send + 'static,
        T: Send + 'static,
    {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let mut guard = conn
                .lock()
                .map_err(|_| AppError::internal("database lock poisoned"))?;
            f(&mut guard)
        })
        .await
        .map_err(AppError::internal)?
    }
}

/// Opens a connection with Sideporch's settings. Besides the main one,
/// the automation runtime keeps its own for automation data.
pub fn connect(path: &Path) -> AppResult<Connection> {
    let conn = Connection::open(path)?;
    TEMP_DIRECTORY.call_once(|| keep_temp_files_beside(&conn, path));
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "busy_timeout", 5000)?;
    // 16 MB of pages, up from 2 MB.
    conn.pragma_update(None, "cache_size", -16_000)?;
    Ok(conn)
}

/// Whether `SQLite` has been given a place for its temporary files. Checked
/// once, on the first connection, before anything else uses `SQLite`: the
/// setting is global, and changing it while another thread is in `SQLite`
/// isn't safe.
static TEMP_DIRECTORY: std::sync::Once = std::sync::Once::new();

/// `SQLite` writes some temporary files (sorting, building an index, a
/// statement's undo journal) to the first writable directory among
/// `SQLITE_TMPDIR`, `TMPDIR`, `/var/tmp`, `/usr/tmp`, `/tmp` and the
/// working directory. A minimal container image running as its own user
/// has none of them, and the first query that needs one fails with only
/// "disk I/O error". Then the database's own directory takes them; `SQLite`
/// deletes each file as soon as it has opened it.
#[cfg(unix)]
fn keep_temp_files_beside(conn: &Connection, path: &Path) {
    if sqlite_temp_candidates()
        .iter()
        .any(|dir| is_writable_dir(dir))
    {
        return;
    }
    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let dir = parent.canonicalize().unwrap_or_else(|_| parent.to_owned());
    match conn.pragma_update(None, "temp_store_directory", dir.to_string_lossy()) {
        Ok(()) => tracing::info!(
            dir = %dir.display(),
            "no writable temporary directory (such as /tmp); keeping SQLite's temporary files in the data directory"
        ),
        Err(error) => tracing::warn!(
            %error,
            "no writable temporary directory (such as /tmp), and the data directory can't take SQLite's temporary files; set SQLITE_TMPDIR"
        ),
    }
}

#[cfg(not(unix))]
fn keep_temp_files_beside(_conn: &Connection, _path: &Path) {}

/// Where `SQLite` looks for a temporary directory on Unix, in its order.
#[cfg(unix)]
fn sqlite_temp_candidates() -> Vec<PathBuf> {
    ["SQLITE_TMPDIR", "TMPDIR"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .chain(["/var/tmp", "/usr/tmp", "/tmp", "."].map(PathBuf::from))
        .collect()
}

/// Whether a file can be created in `dir`, tried by making one.
#[cfg(unix)]
fn is_writable_dir(dir: &Path) -> bool {
    let probe = dir.join(format!(".sideporch-temp-check-{}", std::process::id()));
    if std::fs::File::create_new(&probe).is_err() {
        return false;
    }
    let _ = std::fs::remove_file(&probe);
    true
}

/// A connection that can't change anything, next to the one [`connect`]
/// opens.
pub fn connect_reader(path: &Path) -> AppResult<Connection> {
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.pragma_update(None, "busy_timeout", 5000)?;
    conn.pragma_update(None, "cache_size", -8_000)?;
    // Sorting a page of results needs little memory, and no file.
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    Ok(conn)
}

/// Tables whose ids people and other servers hold on to.
#[derive(Debug, Clone, Copy)]
pub enum Numbered {
    Messages,
    Channels,
    Files,
    Scheduled,
    Reminders,
}

/// The id for a new row: higher than any the table has given out, deleted
/// rows included.
pub fn next_id(conn: &Connection, table: Numbered) -> AppResult<i64> {
    let sql = match table {
        Numbered::Messages => {
            "SELECT 1 + MAX(last_id, COALESCE((SELECT MAX(id) FROM messages), 0)) FROM used_ids WHERE name = 'messages'"
        }
        Numbered::Channels => {
            "SELECT 1 + MAX(last_id, COALESCE((SELECT MAX(id) FROM channels), 0)) FROM used_ids WHERE name = 'channels'"
        }
        Numbered::Files => {
            "SELECT 1 + MAX(last_id, COALESCE((SELECT MAX(id) FROM files), 0)) FROM used_ids WHERE name = 'files'"
        }
        Numbered::Scheduled => {
            "SELECT 1 + MAX(last_id, COALESCE((SELECT MAX(id) FROM scheduled_messages), 0)) FROM used_ids WHERE name = 'scheduled_messages'"
        }
        Numbered::Reminders => {
            "SELECT 1 + MAX(last_id, COALESCE((SELECT MAX(id) FROM reminders), 0)) FROM used_ids WHERE name = 'reminders'"
        }
    };
    Ok(conn.prepare_cached(sql)?.query_row([], |row| row.get(0))?)
}

fn user_version(conn: &Connection) -> AppResult<i64> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

/// Which Sideporch release applied each schema version, so a database
/// from a newer release can name it. Not part of the numbered schema.
const HISTORY: &str = "CREATE TABLE IF NOT EXISTS schema_history (
    version INTEGER PRIMARY KEY,
    app_version TEXT NOT NULL,
    applied_at INTEGER NOT NULL
)";

/// Refuses a database written by a newer Sideporch: this build would not
/// know its tables, and could damage data it doesn't understand.
fn check_not_newer(conn: &Connection, applied: i64) -> AppResult<()> {
    if applied <= schema_version() {
        return Ok(());
    }
    let writer: Option<String> = conn
        .query_row(
            "SELECT app_version FROM schema_history WHERE version = ?1",
            [applied],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let writer = writer.map_or_else(
        || "a newer Sideporch".to_owned(),
        |version| format!("Sideporch {version}"),
    );
    Err(AppError::internal(format!(
        "this database was written by {writer} (schema {applied}), but this is Sideporch {} (schema {}). \
         Run {writer} or later, or restore a backup made with this version; going back would lose data.",
        env!("CARGO_PKG_VERSION"),
        schema_version(),
    )))
}

/// How many pre-upgrade copies to keep.
const KEEP_COPIES: usize = 3;
pub const UPGRADE_DIR: &str = "upgrade-backups";

/// Copies the database into `upgrade-backups/` before migrating it, and
/// removes all but the newest few copies. Uploaded files are stored by
/// content and never changed by migrations, so the database is enough.
fn keep_copy(conn: &Connection, path: &Path, applied: i64) -> AppResult<PathBuf> {
    let dir = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(UPGRADE_DIR);
    crate::data_dir::create(&dir).map_err(AppError::internal)?;
    let stamp = jiff::Timestamp::now().strftime("%Y%m%d-%H%M%S");
    let copy = dir.join(format!("sideporch-schema{applied}-{stamp}.db"));
    let target = copy
        .to_str()
        .ok_or_else(|| AppError::internal("the data directory path is not UTF-8"))?;
    if copy.exists() {
        std::fs::remove_file(&copy).map_err(AppError::internal)?;
    }
    conn.execute("VACUUM INTO ?1", [target])?;
    let mut copies: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map_err(AppError::internal)?
        .flatten()
        .map(|entry| entry.path())
        .filter(|file| {
            file.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("sideporch-schema"))
                && file.extension().is_some_and(|extension| extension == "db")
        })
        .collect();
    // Names sort by time within a schema; the modification time orders all.
    copies.sort_by_key(|file| {
        std::cmp::Reverse(
            file.metadata()
                .and_then(|meta| meta.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH),
        )
    });
    for old in copies.into_iter().skip(KEEP_COPIES) {
        drop(std::fs::remove_file(old));
    }
    Ok(copy)
}

/// Applies the migrations after the database's version, up to `target`,
/// each in its own transaction. The version is read inside the
/// transaction, so two servers starting on one database can't both apply
/// a step.
fn migrate(conn: &mut Connection, target: i64) -> AppResult<()> {
    conn.execute_batch(HISTORY)?;
    for (version, migration) in (1_i64..).zip(MIGRATIONS) {
        if version > target {
            break;
        }
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if user_version(&tx)? >= version {
            continue;
        }
        match migration {
            Migration::Sql(sql) => tx.execute_batch(sql)?,
            Migration::Code(step) => step(&tx)?,
        }
        tx.pragma_update(None, "user_version", version)?;
        tx.execute(
            "INSERT OR REPLACE INTO schema_history (version, app_version, applied_at) VALUES (?1, ?2, ?3)",
            params![version, env!("CARGO_PKG_VERSION"), crate::now_ms()],
        )?;
        tx.commit()?;
    }
    let broken: i64 =
        conn.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })?;
    if broken > 0 {
        tracing::warn!(broken, "rows point at rows that no longer exist");
    }
    Ok(())
}

/// Opens the database from a backup to look at it, if it is whole and this
/// version can read it.
pub fn open_for_restore(path: &Path) -> AppResult<Connection> {
    let conn = connect_reader(path)?;
    let damaged = |error: &dyn std::fmt::Display| {
        AppError::bad_request(format!("the backup's database is damaged: {error}"))
    };
    let check: String = conn
        .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
        .map_err(|error| damaged(&error))?;
    if check != "ok" {
        return Err(damaged(&check));
    }
    let applied = user_version(&conn)?;
    if applied == 0 || !conn.table_exists(None, "messages")? {
        return Err(AppError::bad_request(
            "the file is not a Sideporch database",
        ));
    }
    check_not_newer(&conn, applied)?;
    Ok(conn)
}

/// Builds a database at an old schema version, for upgrade tests.
#[doc(hidden)]
pub fn create_at_version(path: &Path, version: i64) -> AppResult<()> {
    let mut conn = connect(path)?;
    migrate(&mut conn, version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_temp_directory_counts_only_if_a_file_can_be_made_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a-file");
        std::fs::write(&file, "").unwrap();
        assert!(is_writable_dir(dir.path()));
        assert!(!is_writable_dir(&file));
        assert!(!is_writable_dir(&dir.path().join("missing")));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn this_sqlite_can_move_its_temporary_files() {
        // The fallback for images without /tmp needs the (deprecated)
        // temp_store_directory pragma. SQLite rejects a directory that
        // doesn't exist, leaving the setting alone; a build without the
        // pragma would silently ignore it instead.
        let conn = Connection::open_in_memory().unwrap();
        let missing = "/nonexistent/sideporch-temp-check";
        assert!(
            conn.pragma_update(None, "temp_store_directory", missing)
                .is_err()
        );
    }

    #[test]
    fn every_version_upgrades_to_the_latest() {
        let dir = tempfile::tempdir().unwrap();
        for version in 0..=schema_version() {
            let path = dir.path().join(format!("v{version}.db"));
            create_at_version(&path, version).unwrap();
            let db = Db::open(&path).unwrap();
            drop(db);
            let conn = connect(&path).unwrap();
            assert_eq!(user_version(&conn).unwrap(), schema_version());
        }
        // Each database older than the latest left a copy behind.
        let copies = std::fs::read_dir(dir.path().join(UPGRADE_DIR))
            .unwrap()
            .count();
        assert_eq!(copies, KEEP_COPIES);
    }

    /// Neither deleting the newest rows nor deleting a whole channel gives
    /// an id out twice, also right after the upgrade.
    #[test]
    fn deleted_ids_are_never_given_out_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sideporch.db");
        create_at_version(&path, 29).unwrap();
        let conn = connect(&path).unwrap();
        conn.execute_batch(
            "INSERT INTO users (id, username, display_name, password_hash, is_admin, created_at)
               VALUES (1, 'ada', 'Ada', 'x', 1, 0);
             INSERT INTO channels (id, kind, name, created_at) VALUES (1, 'public', 'general', 0), (4, 'public', 'attic', 0);
             INSERT INTO messages (id, channel_id, user_id, body, created_at) VALUES (1, 1, 1, 'a', 0), (6, 4, 1, 'b', 0);
             INSERT INTO reads (user_id, channel_id, last_read_id) VALUES (1, 1, 9);",
        )
        .unwrap();
        drop(conn);
        drop(Db::open(&path).unwrap());
        let conn = connect(&path).unwrap();
        // Message 9 was read and deleted before the upgrade.
        assert_eq!(next_id(&conn, Numbered::Messages).unwrap(), 10);
        conn.execute_batch(
            "INSERT INTO messages (id, channel_id, user_id, body, created_at) VALUES (12, 4, 1, 'c', 0);
             DELETE FROM channels WHERE id = 4;",
        )
        .unwrap();
        assert_eq!(next_id(&conn, Numbered::Messages).unwrap(), 13);
        assert_eq!(next_id(&conn, Numbered::Channels).unwrap(), 5);
        assert_eq!(next_id(&conn, Numbered::Files).unwrap(), 1);
    }

    #[tokio::test]
    async fn a_read_sees_one_moment() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sideporch.db");
        let db = Db::open(&path).unwrap();
        let count = |conn: &Connection| -> i64 {
            conn.query_row("SELECT COUNT(*) FROM settings", [], |row| row.get(0))
                .unwrap()
        };
        let (before, after) = db
            .read(move |conn| {
                let before = count(conn);
                connect(&path)?.execute(
                    "INSERT INTO settings (key, value) VALUES ('test', 'meanwhile')",
                    [],
                )?;
                Ok((before, count(conn)))
            })
            .await
            .unwrap();
        assert_eq!(before, after);
        let later = db.read(move |conn| Ok(count(conn))).await.unwrap();
        assert_eq!(later, before + 1);
    }

    #[tokio::test]
    async fn abandoned_reads_open_no_more_connections() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("sideporch.db")).unwrap();
        for _ in 0..30 {
            let read = db.read(|_| {
                std::thread::sleep(std::time::Duration::from_millis(100));
                Ok(())
            });
            let gave_up = tokio::time::timeout(std::time::Duration::from_millis(5), read);
            assert!(gave_up.await.is_err());
        }
        db.read(|_| Ok(())).await.unwrap();
        assert!(db.readers.idle.lock().unwrap().len() <= 6);
    }

    #[test]
    fn upgrading_keeps_old_threads_read_for_the_people_in_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sideporch.db");
        // The version just before `thread_reads` was added. Later migrations
        // only append, so this number stays right.
        create_at_version(&path, 29).unwrap();
        let conn = connect(&path).unwrap();
        conn.execute_batch(
            "INSERT INTO users (id, username, display_name, password_hash, is_admin, created_at)
               VALUES (1, 'ada', 'Ada', 'x', 1, 0), (2, 'bea', 'Bea', 'x', 0, 0);
             INSERT INTO channels (id, kind, name, created_at) VALUES (1, 'public', 'general', 0);
             INSERT INTO messages (id, channel_id, parent_id, user_id, body, created_at) VALUES
               (1, 1, NULL, 1, 'plan', 0),
               (2, 1, 1, 2, 'in', 0),
               (3, 1, NULL, 1, 'alone', 0);",
        )
        .unwrap();
        drop(conn);
        drop(Db::open(&path).unwrap());

        let conn = connect(&path).unwrap();
        let mut statement = conn
            .prepare(
                "SELECT user_id, root_message_id, last_read_id FROM thread_reads ORDER BY user_id",
            )
            .unwrap();
        let rows: Vec<(i64, i64, i64)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        // Both people read the thread up to its newest reply. A post with
        // no replies has no thread to read yet.
        assert_eq!(rows, [(1, 1, 2), (2, 1, 2)]);
    }

    #[test]
    fn upgrading_keeps_activity_and_quotes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sideporch.db");
        // The version just before quoted replies were added.
        create_at_version(&path, 38).unwrap();
        let conn = connect(&path).unwrap();
        conn.execute_batch(
            "INSERT INTO users (id, username, display_name, password_hash, is_admin, created_at)
               VALUES (1, 'ada', 'Ada', 'x', 1, 0), (2, 'bea', 'Bea', 'x', 0, 0);
             INSERT INTO channels (id, kind, name, created_at) VALUES (1, 'public', 'general', 0);
             INSERT INTO messages (id, channel_id, parent_id, user_id, body, created_at) VALUES
               (1, 1, NULL, 1, '@bea plan', 0),
               (2, 1, 1, 2, 'in', 0);
             INSERT INTO activity (user_id, message_id, reason) VALUES
               (2, 1, 'mention'), (1, 2, 'reply');",
        )
        .unwrap();
        drop(conn);
        drop(Db::open(&path).unwrap());

        let conn = connect(&path).unwrap();
        let mut statement = conn
            .prepare("SELECT user_id, message_id, reason FROM activity ORDER BY message_id")
            .unwrap();
        let rows: Vec<(i64, i64, String)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            rows,
            [(2, 1, "mention".to_owned()), (1, 2, "reply".to_owned())]
        );
        let quoting: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE quotes <> 0 OR quoted_id IS NOT NULL",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(quoting, 0);
        // Finding a message's quotes, for each edit and deletion, reads the
        // index and not every message.
        let plan: String = conn
            .query_row(
                "EXPLAIN QUERY PLAN SELECT 1 FROM messages WHERE quoted_id = 1 LIMIT 1",
                [],
                |row| row.get("detail"),
            )
            .unwrap();
        assert!(plan.contains("messages_by_quoted"), "{plan}");
        // Activity still goes when its message does.
        conn.execute("DELETE FROM messages WHERE id = 2", [])
            .unwrap();
        let left: i64 = conn
            .query_row("SELECT COUNT(*) FROM activity", [], |row| row.get(0))
            .unwrap();
        assert_eq!(left, 1);
    }

    #[test]
    fn refuses_a_database_from_a_newer_release() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sideporch.db");
        drop(Db::open(&path).unwrap());
        let newer = schema_version() + 1;
        let conn = connect(&path).unwrap();
        conn.pragma_update(None, "user_version", newer).unwrap();
        conn.execute(
            "INSERT INTO schema_history (version, app_version, applied_at) VALUES (?1, '9.9.9', 0)",
            [newer],
        )
        .unwrap();
        drop(conn);
        let error = Db::open(&path).err().unwrap().to_string();
        assert!(error.contains("Sideporch 9.9.9"), "{error}");
        // It was left alone.
        let conn = connect(&path).unwrap();
        assert_eq!(user_version(&conn).unwrap(), newer);
    }
}
