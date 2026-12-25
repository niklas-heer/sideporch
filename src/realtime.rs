//! Live updates over WebSocket. Every event is rendered once on the server
//! and fanned out to the connections that may see it.
//!
//! Each browser says which channel it shows. Only those browsers get new
//! messages in full, edits, reactions and typing; the rest get a short
//! notice that the channel has something new, once until they read it, or
//! every time they are mentioned. That keeps the work per message close to
//! the number of people looking, not everyone online. Typing in a direct
//! conversation is the exception: it reaches its few people wherever they
//! are, so the sidebar can show it.
//!
//! A connection lasts as long as the sign-in it was opened with. The server
//! checks the session whenever it ends one of that person's. It also checks
//! all of them together every 25 seconds, since sessions expire or are ended
//! by `sideporch reset-link` in another process.

use std::{
    collections::{HashMap, hash_map::Entry},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    extract::{
        State,
        ws::{CloseFrame, Message as WsMessage, Utf8Bytes, WebSocket, WebSocketUpgrade},
    },
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use futures_util::{Sink, SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::{
    AppState,
    access::ClientIp,
    auth::{self, AuthRejection, CurrentUser},
    error::{AppError, AppResult},
    store,
};

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// A new message. `html` is the rendered message; `reply_count` is the
    /// parent's new reply count when the message is a thread reply.
    Message {
        channel_id: i64,
        id: i64,
        parent_id: Option<i64>,
        author: String,
        created_at: i64,
        html: String,
        reply_count: Option<i64>,
        /// People for whom this lands on their Activity page.
        activity: Vec<i64>,
    },
    /// A message changed: edited, pinned, deleted with replies left, or
    /// its preview or poll updated. `html` replaces the message.
    MessageChanged {
        channel_id: i64,
        id: i64,
        parent_id: Option<i64>,
        html: String,
        /// What replies that quote it show now, if there are any.
        quote: Option<String>,
    },
    /// A message is gone. `reply_count` is the parent's new count for a
    /// deleted reply, and `quote` what replies that quoted it show now.
    MessageDeleted {
        channel_id: i64,
        id: i64,
        parent_id: Option<i64>,
        reply_count: Option<i64>,
        quote: Option<String>,
    },
    /// Someone is writing in a channel or, with `parent_id`, a thread.
    /// `stopped` says they emptied the message box.
    Typing {
        channel_id: i64,
        parent_id: Option<i64>,
        user_id: i64,
        name: String,
        stopped: bool,
    },
    /// A message's reactions changed. `html` replaces its reaction bar.
    Reactions {
        channel_id: i64,
        message_id: i64,
        html: String,
    },
    /// Message `id` plays `sound` in one of the person's tabs. `pushed`
    /// says they have no tab in view, so their devices with push
    /// notifications already make the system's sound.
    Sound {
        channel_id: i64,
        id: i64,
        sound: String,
        pushed: bool,
    },
}

impl Event {
    const fn channel_id(&self) -> i64 {
        match self {
            Self::Message { channel_id, .. }
            | Self::MessageChanged { channel_id, .. }
            | Self::MessageDeleted { channel_id, .. }
            | Self::Typing { channel_id, .. }
            | Self::Reactions { channel_id, .. }
            | Self::Sound { channel_id, .. } => *channel_id,
        }
    }
}

/// What browsers not showing the channel learn about a new message.
#[derive(Serialize)]
struct Notice<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    channel_id: i64,
    id: i64,
    parent_id: Option<i64>,
    author: &'a str,
    activity: &'a [i64],
}

struct Envelope {
    /// `None` means every signed-in user may receive the event.
    audience: Option<Vec<i64>>,
    channel_id: i64,
    /// The event in full, for browsers showing the channel.
    json: Utf8Bytes,
    /// For new messages: the short notice for everyone else.
    notice: Option<Utf8Bytes>,
    /// Who the message mentions or answers; they always get the notice.
    activity: Vec<i64>,
    /// Who wrote it; their other browsers need no notice.
    author: Option<i64>,
    /// Goes to the whole audience in full, whatever they look at.
    everywhere: bool,
}

/// What goes to every connection.
enum Signal {
    Event(Envelope),
    /// Some of this person's sessions ended; their connections check whether
    /// it was theirs.
    SessionsEnded(i64),
}

/// A person, and the session they are signed in with.
type SignIn = (i64, Vec<u8>);

#[derive(Clone)]
pub struct Hub {
    sender: broadcast::Sender<Arc<Signal>>,
    /// Open, visible browser tabs per user. Push notifications skip people
    /// who are looking at Sideporch right now.
    visible: Arc<Mutex<HashMap<i64, usize>>>,
    /// What each connection of a person reads: the channel of a tab they
    /// are in right now, or nothing for a tab in the background.
    reading: Arc<Mutex<HashMap<i64, Vec<Option<i64>>>>>,
    /// Whose session connections were opened with, and how many each has.
    sessions: Arc<Mutex<HashMap<SignIn, usize>>>,
}

impl Default for Hub {
    fn default() -> Self {
        Self {
            sender: broadcast::channel(512).0,
            visible: Arc::default(),
            reading: Arc::default(),
            sessions: Arc::default(),
        }
    }
}

impl Hub {
    /// How many people have Sideporch open and visible right now.
    pub fn online_count(&self) -> usize {
        self.visible.lock().map_or(0, |visible| {
            visible.values().filter(|count| **count > 0).count()
        })
    }

    pub fn is_watching(&self, user_id: i64) -> bool {
        self.visible
            .lock()
            .is_ok_and(|visible| visible.get(&user_id).is_some_and(|count| *count > 0))
    }

    /// The people in `users` who have Sideporch open somewhere, without
    /// those reading `channel_id` right now.
    pub fn listeners(&self, users: &[i64], channel_id: i64) -> Vec<i64> {
        self.reading.lock().map_or_else(
            |_| Vec::new(),
            |reading| {
                users
                    .iter()
                    .copied()
                    .filter(|user| {
                        reading
                            .get(user)
                            .is_some_and(|tabs| !tabs.contains(&Some(channel_id)))
                    })
                    .collect()
            },
        )
    }

    fn connected(&self, opened: &Opened) {
        if let Ok(mut reading) = self.reading.lock() {
            reading.entry(opened.user_id).or_default().push(None);
        }
        if let Ok(mut sessions) = self.sessions.lock() {
            let count = sessions.entry(opened.sign_in()).or_default();
            *count = count.saturating_add(1);
        }
    }

    fn disconnected(&self, opened: &Opened, read: Option<i64>) {
        let user_id = opened.user_id;
        if let Ok(mut sessions) = self.sessions.lock()
            && let Entry::Occupied(mut count) = sessions.entry(opened.sign_in())
        {
            *count.get_mut() = count.get().saturating_sub(1);
            if *count.get() == 0 {
                count.remove();
            }
        }
        if let Ok(mut reading) = self.reading.lock()
            && let Some(tabs) = reading.get_mut(&user_id)
        {
            if let Some(tab) = tabs.iter().position(|tab| *tab == read) {
                tabs.swap_remove(tab);
            }
            if tabs.is_empty() {
                reading.remove(&user_id);
            }
        }
    }

    fn set_reading(&self, user_id: i64, was: Option<i64>, now: Option<i64>) {
        if was != now
            && let Ok(mut reading) = self.reading.lock()
            && let Some(tab) = reading
                .get_mut(&user_id)
                .and_then(|tabs| tabs.iter_mut().find(|tab| **tab == was))
        {
            *tab = now;
        }
    }

    fn set_visible(&self, user_id: i64, was: bool, now: bool) {
        if was == now {
            return;
        }
        if let Ok(mut visible) = self.visible.lock() {
            let count = visible.entry(user_id).or_default();
            *count = if now {
                count.saturating_add(1)
            } else {
                count.saturating_sub(1)
            };
        }
    }

    /// After some or all of `user_id`'s sessions ended: closes the
    /// connections opened with them.
    pub fn sessions_ended(&self, user_id: i64) {
        // Sending fails only when nobody is connected, which is fine.
        drop(self.sender.send(Arc::new(Signal::SessionsEnded(user_id))));
    }

    pub fn publish(&self, audience: Option<Vec<i64>>, event: &Event) {
        self.send(audience, event, false);
    }

    /// Sends `event` in full to everyone in `members`, whatever channel
    /// they look at. Only for small audiences, like a direct conversation.
    pub fn publish_everywhere(&self, members: Vec<i64>, event: &Event) {
        self.send(Some(members), event, true);
    }

    fn send(&self, audience: Option<Vec<i64>>, event: &Event, everywhere: bool) {
        let (notice, activity, author) = match event {
            Event::Message {
                channel_id,
                id,
                parent_id,
                author,
                activity,
                ..
            } => (
                serde_json::to_string(&Notice {
                    kind: "message",
                    channel_id: *channel_id,
                    id: *id,
                    parent_id: *parent_id,
                    author,
                    activity,
                })
                .ok(),
                activity.clone(),
                author.strip_prefix("u:").and_then(|id| id.parse().ok()),
            ),
            _ => (None, Vec::new(), None),
        };
        match serde_json::to_string(event) {
            // Sending fails only when nobody is connected, which is fine.
            Ok(json) => drop(self.sender.send(Arc::new(Signal::Event(Envelope {
                audience,
                channel_id: event.channel_id(),
                json: json.into(),
                notice: notice.map(Utf8Bytes::from),
                activity,
                author,
                everywhere,
            })))),
            Err(error) => tracing::error!(%error, "could not encode event"),
        }
    }
}

/// Messages the browser sends over the socket.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ClientMessage {
    Read {
        channel_id: i64,
        /// The newest message shown, or none when the page only shows a
        /// thread, as on a phone.
        #[serde(default)]
        message_id: Option<i64>,
        /// The thread open on the page, when the reader sees its replies.
        #[serde(default)]
        thread_id: Option<i64>,
    },
    Visibility {
        visible: bool,
    },
    /// Whether the person is in this tab, rather than another tab or app.
    Focus {
        focused: bool,
    },
    Typing {
        channel_id: i64,
        parent_id: Option<i64>,
        /// The writer emptied the message box.
        #[serde(default)]
        stopped: bool,
    },
    /// The browser's time zone, such as `Europe/Berlin`.
    Timezone {
        name: String,
    },
    /// The channel the page shows, if any.
    View {
        channel_id: Option<i64>,
    },
}

/// What one connection is looking at, to pick what it needs.
#[derive(Default)]
struct Viewer {
    channel: Option<i64>,
    /// Whether the person is in this tab.
    focused: bool,
    /// Channels this connection was told have something new.
    notified: std::collections::HashSet<i64>,
}

impl Viewer {
    /// The channel the person is reading right now.
    const fn reading(&self) -> Option<i64> {
        if self.focused { self.channel } else { None }
    }

    /// The text to send for `envelope`, if any.
    fn pick<'a>(&mut self, user_id: i64, envelope: &'a Envelope) -> Option<&'a Utf8Bytes> {
        if envelope
            .audience
            .as_ref()
            .is_some_and(|members| !members.contains(&user_id))
        {
            return None;
        }
        if envelope.everywhere || self.channel == Some(envelope.channel_id) {
            return Some(&envelope.json);
        }
        let notice = envelope.notice.as_ref()?;
        if envelope.author == Some(user_id) {
            return None;
        }
        (envelope.activity.contains(&user_id) || self.notified.insert(envelope.channel_id))
            .then_some(notice)
    }
}

/// The shortest gap between two typing notices from one connection.
const TYPING_INTERVAL: Duration = Duration::from_secs(2);

/// How a connection closes when its session ended; app.js then goes to the
/// login page.
const SIGNED_OUT: u16 = 4401;

/// What a connection was opened with.
struct Opened {
    user_id: i64,
    session: Vec<u8>,
    address: Option<std::net::IpAddr>,
}

impl Opened {
    fn sign_in(&self) -> SignIn {
        (self.user_id, self.session.clone())
    }
}

/// How often the server looks for sessions that ended without it.
const SESSIONS_EVERY: Duration = Duration::from_secs(25);

/// Starts the task that closes connections whose session ended elsewhere.
pub fn start(state: AppState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(SESSIONS_EVERY);
        loop {
            ticker.tick().await;
            if let Err(error) = end_stale(&state).await {
                tracing::warn!(?error, "could not check open connections");
            }
        }
    });
}

/// Checks every session with an open connection. One connection asking for
/// itself would be simpler, but with thousands of people online their
/// questions hold up the pages others open.
async fn end_stale(state: &AppState) -> AppResult<()> {
    let sessions: Vec<_> = state
        .hub
        .sessions
        .lock()
        .map(|sessions| sessions.keys().cloned().collect())
        .unwrap_or_default();
    // A few at a time, so that a page never waits long for its turn.
    for some in sessions.chunks(200).map(<[_]>::to_vec) {
        let ended = state
            .db
            .read(move |conn| {
                let mut ended = Vec::new();
                for (user_id, session) in some {
                    if !auth::session_open(conn, &session, user_id)? {
                        ended.push(user_id);
                    }
                }
                Ok(ended)
            })
            .await?;
        for user_id in ended {
            state.hub.sessions_ended(user_id);
        }
    }
    Ok(())
}

pub async fn connect(
    ws: WebSocketUpgrade,
    user: Result<CurrentUser, AuthRejection>,
    State(state): State<AppState>,
    ClientIp(address): ClientIp,
    headers: HeaderMap,
) -> Response {
    // Opening a socket is a GET, which another site's page can also make.
    if !auth::is_same_origin(&headers, state.public_url.as_deref()) {
        return AppError::Forbidden.into_response();
    }
    let user = match user {
        Ok(user) => user,
        // A page that reconnects after its session ended: browsers don't
        // tell it why a socket didn't open, so say it over the socket.
        Err(AuthRejection::Login(_)) => {
            return ws.on_upgrade(|mut socket| async move { say_goodbye(&mut socket).await });
        }
        Err(refused) => return refused.into_response(),
    };
    let Some(session) = auth::request_session(&headers) else {
        return AppError::Forbidden.into_response();
    };
    let opened = Opened {
        user_id: user.id,
        session,
        address,
    };
    // Browsers only send small notes, and events go out one at a time, so
    // small buffers suffice. The defaults (128 kB each) would dominate
    // memory with thousands of people online.
    ws.read_buffer_size(4 * 1024)
        .write_buffer_size(16 * 1024)
        .max_message_size(64 * 1024)
        .on_upgrade(move |socket| serve(socket, state, opened))
}

/// Whether the session a connection was opened with still lets its person
/// in. A database that can't answer right now ends nothing.
async fn still_welcome(state: &AppState, opened: &Opened) -> bool {
    if address_banned(state, opened) {
        return false;
    }
    let (user_id, session) = (opened.user_id, opened.session.clone());
    state
        .db
        .read(move |conn| auth::session_open(conn, &session, user_id))
        .await
        .unwrap_or(true)
}

fn address_banned(state: &AppState, opened: &Opened) -> bool {
    opened
        .address
        .is_some_and(|address| state.access.address_ban(address).is_some())
}

async fn serve(socket: WebSocket, state: AppState, opened: Opened) {
    let user_id = opened.user_id;
    let mut events = state.hub.sender.subscribe();
    let (mut sink, mut stream) = socket.split();
    let mut keepalive = tokio::time::interval(Duration::from_secs(25));
    let mut visible = false;
    let mut viewer = Viewer::default();
    let mut last_typing: Option<tokio::time::Instant> = None;
    state.hub.connected(&opened);
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(signal) => match &*signal {
                    Signal::Event(envelope) => {
                        if let Some(text) = viewer.pick(user_id, envelope)
                            && sink.send(WsMessage::Text(text.clone())).await.is_err()
                        {
                            break;
                        }
                    }
                    Signal::SessionsEnded(user) => {
                        if *user == user_id && !still_welcome(&state, &opened).await {
                            say_goodbye(&mut sink).await;
                            break;
                        }
                    }
                },
                // The client fell behind; it reloads to catch up.
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    if sink.send(WsMessage::Text(r#"{"type":"resync"}"#.into())).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
            incoming = stream.next() => match incoming {
                Some(Ok(WsMessage::Text(text))) => match serde_json::from_str(&text) {
                    Ok(ClientMessage::Read { channel_id, message_id, thread_id }) => {
                        viewer.notified.remove(&channel_id);
                        mark_read(&state, user_id, channel_id, message_id, thread_id).await;
                    }
                    Ok(ClientMessage::View { channel_id }) => {
                        if let Some(channel_id) = channel_id {
                            viewer.notified.remove(&channel_id);
                        }
                        let was = viewer.reading();
                        viewer.channel = channel_id;
                        state.hub.set_reading(user_id, was, viewer.reading());
                    }
                    Ok(ClientMessage::Focus { focused }) => {
                        let was = viewer.reading();
                        viewer.focused = focused;
                        state.hub.set_reading(user_id, was, viewer.reading());
                    }
                    Ok(ClientMessage::Visibility { visible: now }) => {
                        state.hub.set_visible(user_id, visible, now);
                        visible = now;
                    }
                    Ok(ClientMessage::Timezone { name }) => save_timezone(&state, user_id, name).await,
                    // A stop only follows a start, and lets the next start
                    // through at once.
                    Ok(ClientMessage::Typing { channel_id, parent_id, stopped: true }) => {
                        if last_typing.take().is_some() {
                            announce_typing(&state, user_id, channel_id, parent_id, true).await;
                        }
                    }
                    Ok(ClientMessage::Typing { channel_id, parent_id, stopped: false }) => {
                        let now = tokio::time::Instant::now();
                        if last_typing.is_none_or(|last| now.duration_since(last) >= TYPING_INTERVAL) {
                            last_typing = Some(now);
                            announce_typing(&state, user_id, channel_id, parent_id, false).await;
                        }
                    }
                    Err(_) => {}
                },
                Some(Ok(WsMessage::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
            _ = keepalive.tick() => {
                if address_banned(&state, &opened) {
                    say_goodbye(&mut sink).await;
                    break;
                }
                if sink.send(WsMessage::Ping(Vec::new().into())).await.is_err() {
                    break;
                }
            }
        }
    }
    state.hub.set_visible(user_id, visible, false);
    state.hub.disconnected(&opened, viewer.reading());
}

/// Closes a connection whose session ended.
async fn say_goodbye(sink: &mut (impl Sink<WsMessage> + Unpin + Send)) {
    let close = WsMessage::Close(Some(CloseFrame {
        code: SIGNED_OUT,
        reason: "signed out".into(),
    }));
    // It may be gone already.
    drop(sink.send(close).await);
}

/// Tells the channel's readers that `user_id` is writing, or stopped.
async fn announce_typing(
    state: &AppState,
    user_id: i64,
    channel_id: i64,
    parent_id: Option<i64>,
    stopped: bool,
) {
    let found = state
        .db
        .read(move |conn| {
            let Some(channel) = store::channel_for(conn, channel_id, user_id)? else {
                return Ok(None);
            };
            let name = store::user(conn, user_id)?.map(|user| user.display_name);
            Ok(name.map(|name| (channel, name, store::audience(conn, channel_id))))
        })
        .await;
    let Ok(Some((channel, name, Ok(audience)))) = found else {
        return;
    };
    let event = Event::Typing {
        channel_id: channel.id,
        parent_id,
        user_id,
        name,
        stopped,
    };
    publish_typing(
        &state.hub,
        channel.kind == store::ChannelKind::Direct,
        audience,
        &event,
    );
    crate::federation::typing::announce(state, channel_id, user_id, parent_id, stopped).await;
}

/// Sends a typing event to whoever may see it: a direct conversation's
/// people wherever they are, otherwise the people looking at the channel.
pub fn publish_typing(hub: &Hub, direct: bool, audience: Option<Vec<i64>>, event: &Event) {
    match audience {
        Some(members) if direct => hub.publish_everywhere(members, event),
        audience => hub.publish(audience, event),
    }
}

async fn save_timezone(state: &AppState, user_id: i64, name: String) {
    let Ok(name) = crate::later::valid_zone(&name) else {
        return;
    };
    // Every page says it; it hardly ever changes.
    let known = state
        .db
        .read(move |conn| store::user_timezone(conn, user_id))
        .await;
    if known.is_ok_and(|known| known == name) {
        return;
    }
    let saved = state
        .db
        .call(move |conn| store::set_user_timezone(conn, user_id, &name))
        .await;
    if let Err(error) = saved {
        tracing::warn!(?error, "could not save a time zone");
    }
}

async fn mark_read(
    state: &AppState,
    user_id: i64,
    channel_id: i64,
    message_id: Option<i64>,
    thread_id: Option<i64>,
) {
    let result = state
        .db
        .call(move |conn| {
            if store::channel_for(conn, channel_id, user_id)?.is_some() {
                if let Some(message_id) = message_id {
                    store::mark_read(conn, user_id, channel_id, message_id)?;
                }
                if let Some(root) = thread_id {
                    store::mark_thread_read_in(conn, user_id, channel_id, root)?;
                    if message_id.is_none() {
                        store::mark_read_but_for_thread(conn, user_id, channel_id, root)?;
                    }
                }
            }
            Ok(())
        })
        .await;
    if let Err(error) = result {
        tracing::warn!(?error, "could not record read position");
    }
}
