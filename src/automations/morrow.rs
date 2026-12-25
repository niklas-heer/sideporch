//! Scripts written in [Morrow](https://morrow-lang.org), a small language
//! with static types.
//!
//! A script exports functions that Sideporch calls by name, such as
//! `on_message` ([`check::HANDLERS`] lists them), and uses the typed host
//! functions of `sideporch.mr`. The compiler checks both before anything
//! runs, and can tell which host functions a script may reach, so the
//! automation's page can say what it is allowed to do.
//!
//! Nothing a script holds survives a call: `sideporch.get` and
//! `sideporch.set` keep data. Every call has a fuel budget, which counts
//! work done by the program, and a memory limit.

pub mod check;
#[cfg(test)]
mod tests;
mod values;

use std::{sync::LazyLock, time::Instant};

use morrow::{
    CallError, HostError, HostValue, Instance, Limits, Linker, Program, Trap, TrapKind, Vm,
    export_reaches,
};

use super::{
    engine::{
        Action, Call, ChannelRef, CommandTrigger, Environment, EventTrigger, MEMORY_LIMIT, Outcome,
        Permission, Schedule, Triggers, WebhookResponse,
    },
    events::{CommandCall, Event, EventKind, WebhookRequest},
    settings::SettingValue,
};
use check::{HANDLERS, ROOT};
use values::unexpected;

/// The host functions and records scripts use, as Morrow declares them.
pub const INTERFACE: &str = include_str!("morrow/sideporch.mr");
/// The script a new Morrow automation starts with.
pub const EXAMPLE: &str = include_str!("morrow/example.mr");
/// The script a new Morrow library starts with.
pub const LIBRARY_EXAMPLE: &str = include_str!("morrow/library.mr");

/// Fuel for one call. Morrow charges about one unit per step of a program.
const FUEL: u64 = 20_000_000;
const CALL_DEPTH: u32 = 128;

/// What a call may use, with `fuel` as its budget.
fn limits(fuel: u64) -> Limits {
    Limits {
        fuel,
        memory_bytes: u64::try_from(MEMORY_LIMIT).unwrap_or(u64::MAX),
        call_depth: CALL_DEPTH,
    }
}

/// What host functions work with.
struct State {
    environment: Environment,
    call: Call,
}

impl State {
    fn act(&mut self, action: Action) -> Result<HostValue, HostError> {
        self.call
            .act(&self.environment.sink, action)
            .map_err(HostError::new)?;
        Ok(HostValue::Unit)
    }
}

/// A loaded script.
pub struct Script {
    instance: Instance<State>,
    vm: Vm,
    state: State,
    commands: Vec<CommandTrigger>,
    schedules: Vec<(String, Schedule)>,
    exports: Vec<String>,
}

/// Compiles a script and asks it for its commands and schedules.
pub fn load(environment: &Environment, source: &str) -> (Option<Script>, Outcome) {
    let started = Instant::now();
    let failed = |error: String| {
        let outcome = Outcome {
            duration: started.elapsed(),
            ..Outcome::failed(error)
        };
        (None, outcome)
    };
    let program = match check::compile(source, &environment.libraries) {
        Ok(program) => program,
        Err(error) => return failed(error),
    };
    let instance = match LINKER.as_ref().map(|linker| linker.instantiate(&program)) {
        Some(Ok(instance)) => instance,
        Some(Err(error)) => return failed(error.to_string()),
        None => return failed("Morrow is not available".to_owned()),
    };
    let mut script = Script {
        exports: check::library_exports(&program),
        instance,
        vm: Vm::new(),
        state: State {
            environment: environment.clone(),
            call: Call::default(),
        },
        commands: Vec::new(),
        schedules: Vec::new(),
    };
    let mut outcome = script.register();
    outcome.duration = started.elapsed();
    if outcome.error.is_some() {
        return (None, outcome);
    }
    (Some(script), outcome)
}

impl Script {
    /// Asks the program for its commands and schedules.
    fn register(&mut self) -> Outcome {
        let mut outcome = Outcome::default();
        if self.handles("commands") {
            let (part, value) = self.call("commands", &[], false);
            outcome.absorb(part);
            match value.as_ref().map(values::commands) {
                Some(Ok(commands)) => self.commands = commands,
                Some(Err(error)) => outcome.absorb(Outcome::failed(error)),
                None => {}
            }
        }
        if self.handles("schedules") {
            let (part, value) = self.call("schedules", &[], false);
            outcome.absorb(part);
            let zone = &self.state.environment.timezone;
            match value.as_ref().map(|value| values::schedules(value, zone)) {
                Some(Ok(schedules)) => self.schedules = schedules,
                Some(Err(error)) => outcome.absorb(Outcome::failed(error)),
                None => {}
            }
        }
        outcome
    }

    fn handles(&self, name: &str) -> bool {
        self.instance.program().find_export(name).is_some()
    }

    pub fn schedules(&self) -> Vec<Schedule> {
        self.schedules
            .iter()
            .map(|(_, schedule)| schedule.clone())
            .collect()
    }

    pub fn exports(&self) -> &[String] {
        &self.exports
    }

    pub fn triggers(&self) -> Triggers {
        Triggers {
            events: EventKind::ALL
                .into_iter()
                .filter(|kind| self.handles(handler(*kind)))
                .map(|kind| EventTrigger {
                    event: kind,
                    description: kind.name().to_owned(),
                })
                .collect(),
            commands: self.commands.clone(),
            webhook: self.handles("on_webhook"),
            permissions: Some(permissions(self.instance.program())),
            ..Triggers::default()
        }
    }

    pub fn dispatch(&mut self, event: &Event) -> Option<Outcome> {
        let name = handler(event.kind());
        self.handles(name)
            .then(|| self.call(name, &[values::event(event)], false).0)
    }

    pub fn command(&mut self, command: &CommandCall) -> Option<Outcome> {
        let registered = self.commands.iter().any(|known| known.name == command.name);
        (registered && self.handles("on_command")).then(|| {
            self.call("on_command", &[values::command_call(command)], true)
                .0
        })
    }

    pub fn webhook(
        &mut self,
        request: &WebhookRequest,
    ) -> Option<(Outcome, Option<WebhookResponse>)> {
        self.handles("on_webhook").then(|| {
            let (mut outcome, value) = self.call("on_webhook", &[values::request(request)], false);
            let response = match value.as_ref().map(values::response) {
                Some(Ok(response)) => Some(response),
                Some(Err(error)) => {
                    outcome.error = Some(error);
                    None
                }
                None => None,
            };
            (outcome, response)
        })
    }

    pub fn fire(&mut self, index: usize) -> Outcome {
        let Some((name, _)) = self.schedules.get(index) else {
            return Outcome::default();
        };
        let name = values::string(name);
        if self.handles("on_schedule") {
            self.call("on_schedule", &[name], false).0
        } else {
            Outcome::default()
        }
    }

    /// Calls the exported function `name` with a fresh budget and log.
    fn call(
        &mut self,
        name: &str,
        args: &[HostValue],
        command: bool,
    ) -> (Outcome, Option<HostValue>) {
        self.state.call = Call::new(command);
        let started = Instant::now();
        let result = self
            .instance
            .call(&mut self.vm, &mut self.state, name, args, limits(FUEL));
        let duration = started.elapsed();
        let mut call = std::mem::take(&mut self.state.call);
        match result {
            Ok(done) => {
                call.instructions = done.stats.fuel_used;
                (call.finish(None, duration), Some(done.value))
            }
            Err(error) => {
                let message = match &error {
                    CallError::Trap(trap) => {
                        call.instructions = trap.stats.fuel_used;
                        explain(trap)
                    }
                    CallError::ExportNotFound(_) => error.to_string(),
                };
                (call.finish(Some(message), duration), None)
            }
        }
    }
}

/// The function that handles events of `kind`.
const fn handler(kind: EventKind) -> &'static str {
    match kind {
        EventKind::Message => "on_message",
        EventKind::MessageChanged => "on_message_changed",
        EventKind::MessageDeleted => "on_message_deleted",
        EventKind::ReactionAdded => "on_reaction_added",
        EventKind::ReactionRemoved => "on_reaction_removed",
        EventKind::MemberJoined => "on_member_joined",
        EventKind::ChannelCreated => "on_channel_created",
        EventKind::Button => "on_button",
    }
}

/// Everything the program's handlers may do, however they get there.
fn permissions(program: &Program) -> Vec<Permission> {
    let mut found: Vec<Permission> = HANDLERS
        .iter()
        .filter_map(|handler| export_reaches(program, handler.name))
        .flatten()
        .filter_map(|function| match function.as_str() {
            "sideporch.post" | "sideporch.send" | "sideporch.reply" | "sideporch.update" => {
                Some(Permission::Post)
            }
            "sideporch.react" => Some(Permission::React),
            "sideporch.fetch" => Some(Permission::Http),
            "sideporch.secret" => Some(Permission::Secrets),
            "sideporch.get" | "sideporch.set" | "sideporch.delete" => Some(Permission::Store),
            _ => None,
        })
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

/// A readable error: `line 3: list index out of bounds`.
fn explain(trap: &Trap) -> String {
    let message = match trap.kind {
        TrapKind::OutOfFuel => "stopped: the script ran too long",
        TrapKind::OutOfMemory => "stopped: the script used too much memory",
        _ => trap.message.as_str(),
    };
    let inner = trap
        .frames
        .first()
        .and_then(|frame| Some((frame.module.as_deref()?, frame.line)))
        .filter(|(module, _)| {
            *module != ROOT && *module != "sideporch" && !module.starts_with("std.")
        })
        .map_or_else(String::new, |(module, line)| {
            format!(" (in the library `{module}`, line {line})")
        });
    trap.frames
        .iter()
        .find(|frame| frame.module.as_deref() == Some(ROOT))
        .map_or_else(
            || format!("{message}{inner}"),
            |frame| format!("line {}: {message}{inner}", frame.line),
        )
}

/// The host functions, which every script shares.
static LINKER: LazyLock<Option<Linker<State>>> = LazyLock::new(|| {
    let mut linker = Linker::new();
    let bound = bind_actions(&mut linker)
        .and_then(|()| bind_data(&mut linker))
        .and_then(|()| bind_services(&mut linker));
    match bound {
        Ok(()) => Some(linker),
        Err(error) => {
            tracing::error!(%error, "could not set up Morrow's host functions");
            None
        }
    }
});

/// `post`, `send`, `reply`, `update`, `react` and `respond`.
fn bind_actions(linker: &mut Linker<State>) -> Result<(), morrow::LinkError> {
    linker
        .bind("sideporch.post", |_, state: &mut State, args| {
            let [HostValue::String(channel), HostValue::String(text)] = args else {
                return Err(unexpected());
            };
            let action = values::message_action(
                &state.environment.identity,
                ChannelRef::Name(channel.clone()),
                text,
                None,
                Vec::new(),
            )?;
            state.act(action)
        })?
        .bind("sideporch.send", |_, state, args| {
            let [post] = args else {
                return Err(unexpected());
            };
            let action = values::post(&state.environment.identity, post)?;
            state.act(action)
        })?
        .bind("sideporch.reply", |_, state, args| {
            let [message, HostValue::String(text)] = args else {
                return Err(unexpected());
            };
            let message = values::target(message)?;
            let action = values::message_action(
                &state.environment.identity,
                ChannelRef::Id(message.channel_id, Some(message.channel)),
                text,
                message.thread_id.or(Some(message.id)),
                Vec::new(),
            )?;
            state.act(action)
        })?
        .bind("sideporch.update", |_, state, args| {
            let [message, edit] = args else {
                return Err(unexpected());
            };
            let message = values::target(message)?;
            let action = values::edit(&state.environment.identity, &message, edit)?;
            state.act(action)
        })?
        .bind("sideporch.react", |_, state, args| {
            let [message, HostValue::String(emoji)] = args else {
                return Err(unexpected());
            };
            let message = values::target(message)?;
            let emoji = emoji.trim().trim_matches(':').to_owned();
            if emoji.is_empty() {
                return Err(HostError::new("sideporch.react: name an emoji"));
            }
            state.act(Action::React {
                automation_id: state.environment.identity.id,
                channel_id: message.channel_id,
                message_id: message.id,
                emoji,
            })
        })?
        .bind("sideporch.respond", |_, state, args| {
            let [HostValue::String(text)] = args else {
                return Err(unexpected());
            };
            state.call.respond(text).map_err(HostError::new)?;
            Ok(HostValue::Unit)
        })?;
    Ok(())
}

/// `log`, `get`, `set` and `delete`.
fn bind_data(linker: &mut Linker<State>) -> Result<(), morrow::LinkError> {
    linker
        .bind("sideporch.log", |_, state: &mut State, args| {
            let [HostValue::String(text)] = args else {
                return Err(unexpected());
            };
            state.call.push(text);
            Ok(HostValue::Unit)
        })?
        .bind("sideporch.get", |_, state, args| {
            let [HostValue::String(key)] = args else {
                return Err(unexpected());
            };
            let environment = &state.environment;
            let value = environment
                .storage
                .get(environment.identity.id, key)
                .map_err(HostError::new)?;
            Ok(values::option(value.map(HostValue::String)))
        })?
        .bind("sideporch.set", |_, state, args| {
            let [HostValue::String(key), HostValue::String(value)] = args else {
                return Err(unexpected());
            };
            save(state, key, Some(value))
        })?
        .bind("sideporch.delete", |_, state, args| {
            let [HostValue::String(key)] = args else {
                return Err(unexpected());
            };
            save(state, key, None)
        })?;
    Ok(())
}

fn save(state: &State, key: &str, value: Option<&str>) -> Result<HostValue, HostError> {
    let environment = &state.environment;
    environment
        .storage
        .set(environment.identity.id, key, value)
        .map_err(HostError::new)?;
    Ok(HostValue::Unit)
}

/// `now`, `fetch`, `secret` and `setting`.
fn bind_services(linker: &mut Linker<State>) -> Result<(), morrow::LinkError> {
    linker
        .bind("sideporch.now", |_, _: &mut State, _| {
            Ok(HostValue::Int(jiff::Timestamp::now().as_second()))
        })?
        .bind("sideporch.fetch", |_, state, args| {
            let [request] = args else {
                return Err(unexpected());
            };
            let request = values::http_request(request)?;
            let Some(client) = &state.environment.http else {
                return Err(HostError::new(
                    "sideporch.fetch: requests are switched off in this run",
                ));
            };
            state.call.may_request().map_err(HostError::new)?;
            Ok(values::fetched(state.call.send(client, request)))
        })?
        .bind("sideporch.secret", |_, state, args| {
            let [HostValue::String(name)] = args else {
                return Err(unexpected());
            };
            let secret = state.environment.secrets.get(name);
            Ok(values::option(secret.map(|value| values::string(value))))
        })?
        .bind("sideporch.setting", |_, state, args| {
            let [HostValue::String(name)] = args else {
                return Err(unexpected());
            };
            let setting = state.environment.settings.get(name).map(|value| {
                HostValue::String(match value {
                    SettingValue::Text(text) => text.clone(),
                    SettingValue::Number(number) => number.to_string(),
                    SettingValue::Boolean(value) => value.to_string(),
                })
            });
            Ok(values::option(setting))
        })?;
    Ok(())
}
