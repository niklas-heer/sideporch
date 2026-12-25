//! What automations share, whichever language they are written in.
//!
//! A loaded [`Script`] is a Lua state ([`sandbox`]) or a Morrow program
//! ([`morrow`]) behind one set of calls: dispatch an event, run a command,
//! answer a webhook, fire a schedule. The limits on what a call may do, the
//! run log, stored data and the actions themselves live here, so both
//! languages follow the same rules.
//!
//! An [`Environment`] decides where actions go (carried out or only
//! described), where data is kept (the database or a scratch copy), and
//! whether HTTP requests go out. The same engine runs live scripts, dry runs
//! from the editor, and the checks on AI drafts.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
    time::Duration,
};

use jiff::{Timestamp, tz::TimeZone};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc as async_mpsc;

use super::{
    cron::Cron,
    events::{CommandCall, Event, EventKind, WebhookRequest},
    http::{self, Http},
    morrow, sandbox,
    settings::SettingValue,
};
use crate::store;

/// Messages and reactions a single call may send.
pub const ACTION_LIMIT: usize = 20;
/// HTTP requests a single call may make.
pub const HTTP_LIMIT: usize = 10;
/// Memory one script may use.
pub const MEMORY_LIMIT: usize = 16 * 1024 * 1024;
pub const MIN_INTERVAL_SECS: u64 = 10;
/// The longest message a script may post, in characters.
pub const MAX_TEXT_CHARS: usize = 10_000;
const MAX_KEY_BYTES: usize = 200;
const MAX_VALUE_BYTES: usize = 64 * 1024;
const MAX_LOG_LINES: usize = 200;
const MAX_LOG_LINE: usize = 2_000;
const MAX_BUTTONS: usize = 5;
pub const MAX_RESPONSE_BYTES: usize = 256 * 1024;

/// The language an automation or library is written in. It is chosen when
/// the script is created and stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Lua,
    Morrow,
}

impl Language {
    pub const ALL: [Self; 2] = [Self::Lua, Self::Morrow];

    /// How the database, files and the API name it.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Lua => "lua",
            Self::Morrow => "morrow",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Lua => "Lua",
            Self::Morrow => "Morrow",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|language| language.key() == key)
    }

    /// The code that loads the library `name`.
    pub fn loads(self, name: &str) -> String {
        match self {
            Self::Lua => format!("require(\"{name}\")"),
            Self::Morrow => format!("import {name}"),
        }
    }

    /// Everything someone needs to write scripts, as Markdown.
    pub fn reference(self) -> String {
        match self {
            Self::Lua => super::api::reference(),
            Self::Morrow => morrow::check::reference(),
        }
    }

    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::Lua => "text/x-lua",
            Self::Morrow => "text/x-morrow",
        }
    }
}

/// The library automations scripts can load: Lua's with `require`, Morrow's
/// with `import`. A script only finds libraries in its own language.
#[derive(Debug, Clone, Default)]
pub struct Libraries(BTreeMap<String, (Language, String)>);

impl Libraries {
    /// The source of the library `name`, if it is written in `language`.
    pub fn get(&self, language: Language, name: &str) -> Option<&str> {
        self.0
            .get(name)
            .filter(|(written_in, _)| *written_in == language)
            .map(|(_, source)| source.as_str())
    }

    /// The language of the library `name`, for a helpful error.
    pub fn language_of(&self, name: &str) -> Option<Language> {
        self.0.get(name).map(|(language, _)| *language)
    }

    pub fn insert(&mut self, language: Language, name: String, source: String) {
        self.0.insert(name, (language, source));
    }

    /// Names and sources of the libraries in `language`, by name.
    pub fn in_language(&self, language: Language) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .filter(move |(_, (written_in, _))| *written_in == language)
            .map(|(name, (_, source))| (name.as_str(), source.as_str()))
    }

    /// The libraries among `automations`.
    pub fn from_automations<'a>(
        automations: impl IntoIterator<Item = &'a store::Automation>,
    ) -> Self {
        let mut libraries = Self::default();
        for library in automations
            .into_iter()
            .filter(|automation| automation.kind == super::KIND_LIBRARY)
        {
            libraries.insert(
                library.language,
                library.name.clone(),
                library.source.clone(),
            );
        }
        libraries
    }
}

/// Something a script asked Sideporch to do.
#[derive(Debug, Clone)]
pub enum Action {
    Post {
        automation_id: i64,
        name: String,
        channel: ChannelRef,
        text: String,
        thread: Option<i64>,
        buttons: Vec<crate::store::Button>,
    },
    /// Changes the text or buttons of a message the automation posted.
    Update {
        automation_id: i64,
        message_id: i64,
        text: Option<String>,
        buttons: Option<Vec<crate::store::Button>>,
    },
    React {
        automation_id: i64,
        channel_id: i64,
        message_id: i64,
        emoji: String,
    },
}

#[derive(Debug, Clone)]
pub enum ChannelRef {
    /// A channel id, with the channel's name for run logs if known.
    Id(i64, Option<String>),
    Name(String),
}

impl Action {
    /// One line for run logs and dry runs.
    pub fn describe(&self) -> String {
        match self {
            Self::Post {
                channel,
                text,
                thread,
                buttons,
                ..
            } => {
                let place = match channel {
                    ChannelRef::Name(name) => format!("#{}", name.trim_start_matches('#')),
                    ChannelRef::Id(_, Some(name)) => format!("#{name}"),
                    ChannelRef::Id(id, None) => format!("channel {id}"),
                };
                let thread = thread.map_or_else(String::new, |id| format!(" (thread {id})"));
                format!(
                    "→ post in {place}{thread}: {text}{}",
                    describe_buttons(buttons)
                )
            }
            Self::Update {
                message_id,
                text,
                buttons,
                ..
            } => format!(
                "→ update message {message_id}: {}{}",
                text.as_deref().unwrap_or("(same text)"),
                buttons
                    .as_deref()
                    .map_or_else(String::new, describe_buttons)
            ),
            Self::React {
                message_id, emoji, ..
            } => format!("→ react :{emoji}: to message {message_id}"),
        }
    }
}

fn describe_buttons(buttons: &[crate::store::Button]) -> String {
    if buttons.is_empty() {
        return String::new();
    }
    let labels: Vec<String> = buttons
        .iter()
        .map(|button| format!("[{}]", button.label))
        .collect();
    format!(" {}", labels.join(" "))
}

/// Checks a message's buttons: at most five, each with a label.
pub fn checked_buttons(
    buttons: impl IntoIterator<Item = store::Button>,
) -> Result<Vec<store::Button>, String> {
    let mut checked = Vec::new();
    for button in buttons {
        if !matches!(button.style.as_str(), "" | "primary" | "danger") {
            return Err("button style is \"primary\", \"danger\" or nothing".to_owned());
        }
        let label: String = button.label.trim().chars().take(40).collect();
        if label.is_empty() {
            return Err("every button needs a label".to_owned());
        }
        checked.push(store::Button {
            label,
            value: button.value.chars().take(200).collect(),
            style: button.style,
        });
    }
    if checked.len() > MAX_BUTTONS {
        return Err("a message can have at most 5 buttons".to_owned());
    }
    Ok(checked)
}

/// Text to post, trimmed and cut to the longest message; `None` if empty.
pub fn checked_text(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.chars().take(MAX_TEXT_CHARS).collect())
}

/// Where a script's actions go.
#[derive(Clone)]
pub enum Sink {
    Live(async_mpsc::UnboundedSender<Action>),
    /// Collects actions instead of carrying them out.
    Dry(Arc<Mutex<Vec<Action>>>),
}

/// Where `sideporch.get` and `sideporch.set` keep data.
#[derive(Clone)]
pub enum Storage {
    Live(Arc<Mutex<Connection>>),
    /// A scratch copy, so dry runs never change saved data.
    Dry(Arc<Mutex<HashMap<String, String>>>),
}

impl Storage {
    /// The value saved under `key` for the automation `id`.
    pub fn get(&self, id: i64, key: &str) -> Result<Option<String>, String> {
        match self {
            Self::Live(conn) => {
                let conn = conn.lock().map_err(|_| unavailable())?;
                store::automation_value(&conn, id, key).map_err(|error| error.to_string())
            }
            Self::Dry(data) => Ok(data.lock().map_err(|_| unavailable())?.get(key).cloned()),
        }
    }

    /// Saves `value` under `key`, or forgets the key.
    pub fn set(&self, id: i64, key: &str, value: Option<&str>) -> Result<(), String> {
        if key.len() > MAX_KEY_BYTES || value.is_some_and(|value| value.len() > MAX_VALUE_BYTES) {
            return Err("sideporch.set: key or value is too long".to_owned());
        }
        match self {
            Self::Live(conn) => {
                let conn = conn.lock().map_err(|_| unavailable())?;
                store::set_automation_value(&conn, id, key, value)
                    .map_err(|error| error.to_string())
            }
            Self::Dry(data) => {
                let mut data = data.lock().map_err(|_| unavailable())?;
                match value {
                    Some(value) => data.insert(key.to_owned(), value.to_owned()),
                    None => data.remove(key),
                };
                drop(data);
                Ok(())
            }
        }
    }
}

fn unavailable() -> String {
    "data storage is unavailable".to_owned()
}

/// Who a script acts as.
#[derive(Debug, Clone)]
pub struct Identity {
    pub id: i64,
    pub name: String,
}

/// Everything a script runs with.
#[derive(Clone)]
pub struct Environment {
    pub identity: Identity,
    pub storage: Storage,
    pub sink: Sink,
    pub libraries: Arc<Libraries>,
    pub secrets: Arc<BTreeMap<String, String>>,
    /// The automation's settings, as `sideporch.setting` reads them.
    pub settings: Arc<BTreeMap<String, SettingValue>>,
    /// `None` switches `sideporch.http` off.
    pub http: Option<Arc<Http>>,
    /// The default time zone for `sideporch.cron`.
    pub timezone: TimeZone,
}

/// A response to a webhook request.
#[derive(Debug, Clone, Serialize)]
pub struct WebhookResponse {
    pub status: u16,
    pub content_type: String,
    pub body: String,
}

impl WebhookResponse {
    pub fn text(status: u16, body: &str) -> Self {
        Self {
            status,
            content_type: "text/plain; charset=utf-8".to_owned(),
            body: body.to_owned(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Schedule {
    Every(Duration),
    Cron(Box<Cron>, TimeZone),
}

impl Schedule {
    /// A schedule that repeats every `seconds`.
    pub fn every(seconds: u64) -> Result<Self, String> {
        if seconds < MIN_INTERVAL_SECS {
            return Err("use at least 10 seconds".to_owned());
        }
        Ok(Self::Every(Duration::from_secs(seconds)))
    }

    /// A cron schedule, in `timezone` or else in `default_zone`.
    pub fn cron(
        expression: &str,
        timezone: Option<&str>,
        default_zone: &TimeZone,
    ) -> Result<Self, String> {
        let cron = Cron::parse(expression)?;
        let zone = match timezone {
            Some(name) => TimeZone::get(name).map_err(|_| {
                format!("unknown time zone `{name}`; use a name such as Europe/Berlin")
            })?,
            None => default_zone.clone(),
        };
        Ok(Self::Cron(Box::new(cron), zone))
    }

    /// The first run after `now`.
    pub fn next_after(&self, now: Timestamp) -> Option<Timestamp> {
        match self {
            Self::Every(every) => now
                .checked_add(jiff::SignedDuration::try_from(*every).ok()?)
                .ok(),
            Self::Cron(cron, zone) => cron.next_after(now, zone),
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Every(every) => format!("every {}", human_seconds(every.as_secs())),
            Self::Cron(cron, zone) => format!(
                "cron `{}` ({})",
                cron.expression(),
                zone.iana_name().unwrap_or("UTC")
            ),
        }
    }
}

fn human_seconds(seconds: u64) -> String {
    match seconds {
        s if s % 86_400 == 0 => format!("{} day(s)", s / 86_400),
        s if s % 3_600 == 0 => format!("{} hour(s)", s / 3_600),
        s if s % 60 == 0 => format!("{} minute(s)", s / 60),
        s => format!("{s} seconds"),
    }
}

/// A schedule a script registered, and when it fires next.
#[derive(Debug, Clone)]
pub struct Timer {
    pub schedule: Schedule,
    pub next: Option<Timestamp>,
}

impl Timer {
    pub fn new(schedule: Schedule, now: Timestamp) -> Self {
        Self {
            next: schedule.next_after(now),
            schedule,
        }
    }
}

/// Something a script may do beyond reading what happens in public
/// channels, worked out from its code before it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    Post,
    React,
    Http,
    Secrets,
    Store,
}

impl Permission {
    /// What an admin reads before switching a script on.
    pub const fn describe(self) -> &'static str {
        match self {
            Self::Post => "post messages",
            Self::React => "add reactions",
            Self::Http => "call other services",
            Self::Secrets => "read secrets",
            Self::Store => "keep data",
        }
    }
}

/// What a script listens to, for the automation list, MCP and dispatch.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Triggers {
    pub events: Vec<EventTrigger>,
    pub schedules: Vec<ScheduleTrigger>,
    pub commands: Vec<CommandTrigger>,
    pub webhook: bool,
    /// All a script can do, when its language can tell; Lua can't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permissions: Option<Vec<Permission>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EventTrigger {
    pub event: EventKind,
    pub description: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScheduleTrigger {
    pub description: String,
    /// Milliseconds since the Unix epoch.
    pub next_run: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CommandTrigger {
    pub name: String,
    pub description: String,
    pub usage: String,
}

impl Triggers {
    pub fn listens_to(&self, kind: EventKind) -> bool {
        self.events.iter().any(|trigger| trigger.event == kind)
    }

    pub const fn is_empty(&self) -> bool {
        self.events.is_empty()
            && self.schedules.is_empty()
            && self.commands.is_empty()
            && !self.webhook
    }
}

/// What one call did.
#[derive(Debug, Default)]
pub struct Outcome {
    /// Printed lines and descriptions of actions and requests, in order.
    pub log: Vec<String>,
    pub error: Option<String>,
    /// Lua instructions, or Morrow's fuel.
    pub instructions: u64,
    pub duration: Duration,
    /// Private answers from `sideporch.respond`.
    pub responses: Vec<String>,
}

impl Outcome {
    /// Adds a later call's log and result to this one.
    pub fn absorb(&mut self, other: Self) {
        self.log.extend(other.log);
        self.responses.extend(other.responses);
        if self.error.is_none() {
            self.error = other.error;
        }
        self.instructions = self.instructions.saturating_add(other.instructions);
        self.duration = self.duration.saturating_add(other.duration);
    }

    pub fn failed(error: String) -> Self {
        Self {
            error: Some(error),
            ..Self::default()
        }
    }
}

/// Limits and output of the current call.
#[derive(Debug, Default)]
pub struct Call {
    pub instructions: u64,
    actions: usize,
    requests: usize,
    pub log: Vec<String>,
    /// `Some` while a command runs, collecting `sideporch.respond`.
    responses: Option<Vec<String>>,
}

impl Call {
    /// A fresh call; `command` allows private answers.
    pub fn new(command: bool) -> Self {
        Self {
            responses: command.then(Vec::new),
            ..Self::default()
        }
    }

    /// Adds a line to the run log.
    pub fn push(&mut self, line: &str) {
        if self.log.len() < MAX_LOG_LINES {
            self.log.push(line.chars().take(MAX_LOG_LINE).collect());
        } else if self.log.len() == MAX_LOG_LINES {
            self.log.push("… more output was dropped".to_owned());
        }
    }

    /// Counts an action against the limit, logs it, and hands it to `sink`.
    pub fn act(&mut self, sink: &Sink, action: Action) -> Result<(), String> {
        self.actions = self.actions.saturating_add(1);
        if self.actions > ACTION_LIMIT {
            return Err("stopped: too many posts or reactions in one run".to_owned());
        }
        self.push(&action.describe());
        match sink {
            Sink::Live(actions) => actions
                .send(action)
                .map_err(|_| "Sideporch is shutting down".to_owned()),
            Sink::Dry(actions) => {
                actions
                    .lock()
                    .map_err(|_| "dry run failed".to_owned())?
                    .push(action);
                Ok(())
            }
        }
    }

    /// Answers a slash command privately.
    pub fn respond(&mut self, text: &str) -> Result<(), String> {
        let Some(answer) = checked_text(text) else {
            return Err("sideporch.respond: the text is empty".to_owned());
        };
        self.push(&format!("→ respond privately: {}", text.trim()));
        let responses = self
            .responses
            .as_mut()
            .ok_or("sideporch.respond only works in a command handler")?;
        if responses.len() >= ACTION_LIMIT {
            return Err("stopped: too many responses in one run".to_owned());
        }
        responses.push(answer);
        Ok(())
    }

    /// Checks that the call may make another HTTP request, and counts it.
    pub fn may_request(&mut self) -> Result<(), String> {
        self.requests = self.requests.saturating_add(1);
        if self.requests > HTTP_LIMIT {
            return Err("stopped: more than 10 HTTP requests in one run".to_owned());
        }
        Ok(())
    }

    /// Sends an HTTP request and logs what came of it.
    pub fn send(
        &mut self,
        client: &Http,
        request: http::Request,
    ) -> Result<http::Response, String> {
        let shown = format!(
            "{} {}",
            request.method.to_uppercase(),
            request.url.split('?').next().unwrap_or_default()
        );
        match client.send(request) {
            Ok(response) => {
                self.push(&format!(
                    "→ {shown} {} ({} ms)",
                    response.status,
                    response.elapsed.as_millis()
                ));
                Ok(response)
            }
            Err(error) => {
                self.push(&format!("→ {shown} failed: {error}"));
                Err(error)
            }
        }
    }

    /// What the call did, once it is over.
    pub fn finish(self, error: Option<String>, duration: Duration) -> Outcome {
        Outcome {
            log: self.log,
            error,
            instructions: self.instructions,
            duration,
            responses: self.responses.unwrap_or_default(),
        }
    }
}

/// A loaded script, ready for events, commands, requests and schedules.
pub struct Script {
    pub timers: Vec<Timer>,
    program: Program,
}

/// One value per running automation, so the size difference costs nothing.
#[allow(clippy::large_enum_variant)]
enum Program {
    Lua(sandbox::Script),
    Morrow(morrow::Script),
}

/// Loads `source`: Lua runs its top level, which registers handlers; Morrow
/// compiles and asks the program for its commands and schedules.
pub fn load(
    environment: &Environment,
    language: Language,
    source: &str,
) -> (Option<Script>, Outcome) {
    let now = Timestamp::now();
    let start = |schedules: Vec<Schedule>| {
        schedules
            .into_iter()
            .map(|schedule| Timer::new(schedule, now))
            .collect()
    };
    match language {
        Language::Lua => {
            let (script, outcome) = sandbox::load(environment, source);
            let script = script.map(|script| Script {
                timers: start(script.schedules()),
                program: Program::Lua(script),
            });
            (script, outcome)
        }
        Language::Morrow => {
            let (script, outcome) = morrow::load(environment, source);
            let script = script.map(|script| Script {
                timers: start(script.schedules()),
                program: Program::Morrow(script),
            });
            (script, outcome)
        }
    }
}

impl Script {
    pub fn triggers(&self) -> Triggers {
        let mut triggers = match &self.program {
            Program::Lua(script) => script.triggers(),
            Program::Morrow(script) => script.triggers(),
        };
        triggers.schedules = self
            .timers
            .iter()
            .map(|timer| ScheduleTrigger {
                description: timer.schedule.describe(),
                next_run: timer.next.map(Timestamp::as_millisecond),
            })
            .collect();
        triggers
    }

    /// For a library, the names other scripts can use.
    pub fn exports(&self) -> &[String] {
        match &self.program {
            Program::Lua(script) => &script.exports,
            Program::Morrow(script) => script.exports(),
        }
    }

    /// Runs the handlers that `event` reaches, in order.
    pub fn dispatch(&mut self, event: &Event) -> Vec<Outcome> {
        match &mut self.program {
            Program::Lua(script) => sandbox::dispatch(script, event),
            Program::Morrow(script) => script.dispatch(event).into_iter().collect(),
        }
    }

    /// Runs a command's handler, or `None` if the script has none for it.
    pub fn command(&mut self, command: &CommandCall) -> Option<Outcome> {
        match &mut self.program {
            Program::Lua(script) => sandbox::run_command(script, command),
            Program::Morrow(script) => script.command(command),
        }
    }

    /// Answers a webhook request, or `None` if the script has no handler.
    pub fn webhook(
        &mut self,
        request: &WebhookRequest,
    ) -> Option<(Outcome, Option<WebhookResponse>)> {
        match &mut self.program {
            Program::Lua(script) => sandbox::call_webhook(script, request),
            Program::Morrow(script) => script.webhook(request),
        }
    }

    /// Runs the schedule at `index` in `timers`.
    pub fn fire(&mut self, index: usize) -> Outcome {
        match &mut self.program {
            Program::Lua(script) => sandbox::fire(script, index),
            Program::Morrow(script) => script.fire(index),
        }
    }
}

/// A dry environment: actions are collected, data is a scratch copy.
pub fn dry_environment(
    name: &str,
    data: HashMap<String, String>,
    libraries: Arc<Libraries>,
    secrets: Arc<BTreeMap<String, String>>,
    settings: Arc<BTreeMap<String, SettingValue>>,
    http: Option<Arc<Http>>,
    timezone: TimeZone,
) -> Environment {
    Environment {
        identity: Identity {
            id: 0,
            name: name.to_owned(),
        },
        storage: Storage::Dry(Arc::new(Mutex::new(data))),
        sink: Sink::Dry(Arc::default()),
        libraries,
        secrets,
        settings,
        http,
        timezone,
    }
}
