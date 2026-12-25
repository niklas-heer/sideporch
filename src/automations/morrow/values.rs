//! Values between Rust and Morrow: the records of `sideporch.mr`, field by
//! field in the order they are declared there.

use std::time::Duration;

use jiff::tz::TimeZone;
use morrow::{HostError, HostValue, MapKey};

use crate::{
    automations::{
        engine::{
            Action, ChannelRef, CommandTrigger, Identity, MAX_RESPONSE_BYTES, Schedule,
            WebhookResponse, checked_buttons, checked_text,
        },
        events::{CommandCall, Event, MessageEvent, WebhookRequest, valid_command_name},
        http,
    },
    store,
};

/// A value that doesn't have the shape `sideporch.mr` gives it. The
/// compiler checks scripts against that file, so this points at a mistake
/// in Sideporch.
pub fn unexpected() -> HostError {
    HostError::new("Sideporch passed or received a value of the wrong type")
}

fn record(name: &str, fields: Vec<HostValue>) -> HostValue {
    HostValue::Record {
        type_name: format!("sideporch.{name}"),
        fields,
    }
}

pub fn string(text: &str) -> HostValue {
    HostValue::String(text.to_owned())
}

fn variant(type_name: &str, variant_name: &str, fields: Vec<HostValue>) -> HostValue {
    HostValue::Variant {
        type_name: type_name.to_owned(),
        variant_name: variant_name.to_owned(),
        fields,
    }
}

pub fn option(value: Option<HostValue>) -> HostValue {
    value.map_or_else(
        || variant("Option", "None", Vec::new()),
        |value| variant("Option", "Some", vec![value]),
    )
}

fn map<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> HostValue {
    HostValue::map_from_entries(
        pairs
            .into_iter()
            .map(|(key, value)| (MapKey::String(key.to_owned()), string(value)))
            .collect(),
    )
}

fn message(event: &MessageEvent) -> HostValue {
    record(
        "Message",
        vec![
            HostValue::Int(event.id),
            string(&event.channel),
            HostValue::Int(event.channel_id),
            string(&event.text),
            string(&event.author),
            option(event.username.as_deref().map(string)),
            HostValue::Bool(event.is_bot),
            option(event.thread_id.map(HostValue::Int)),
        ],
    )
}

/// The record an event's handler receives.
pub fn event(event: &Event) -> HostValue {
    match event {
        Event::Message(event) | Event::MessageChanged(event) | Event::MessageDeleted(event) => {
            message(event)
        }
        Event::Reaction(event) => record(
            "Reaction",
            vec![
                string(&event.emoji),
                string(&event.user),
                string(&event.username),
                message(&event.message),
            ],
        ),
        Event::MemberJoined(event) => {
            record("Member", vec![string(&event.user), string(&event.username)])
        }
        Event::ChannelCreated(event) => record(
            "Channel",
            vec![
                string(&event.channel),
                HostValue::Int(event.channel_id),
                string(&event.user),
                string(&event.username),
            ],
        ),
        Event::Button(event) => record(
            "Click",
            vec![
                string(&event.value),
                string(&event.label),
                string(&event.user),
                string(&event.username),
                message(&event.message),
            ],
        ),
    }
}

pub fn command_call(call: &CommandCall) -> HostValue {
    record(
        "CommandCall",
        vec![
            string(&call.name),
            string(&call.text),
            HostValue::List(call.text.split_whitespace().map(string).collect()),
            string(&call.user),
            string(&call.username),
            string(&call.channel),
            HostValue::Int(call.channel_id),
            option(call.thread_id.map(HostValue::Int)),
        ],
    )
}

pub fn request(request: &WebhookRequest) -> HostValue {
    let headers: Vec<(String, &str)> = request
        .headers
        .iter()
        .map(|(name, value)| (name.to_ascii_lowercase(), value.as_str()))
        .collect();
    record(
        "Request",
        vec![
            string(&request.method),
            string(&request.path),
            map(request
                .query
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str()))),
            map(headers.iter().map(|(name, value)| (name.as_str(), *value))),
            string(&request.body),
        ],
    )
}

/// The `Result` that `fetch` returns.
pub fn fetched(answer: Result<http::Response, String>) -> HostValue {
    match answer {
        Ok(response) => {
            let response = record(
                "HttpResponse",
                vec![
                    HostValue::Int(i64::from(response.status)),
                    map(response
                        .headers
                        .iter()
                        .map(|(name, value)| (name.as_str(), value.as_str()))),
                    HostValue::String(response.body),
                ],
            );
            variant("Result", "Ok", vec![response])
        }
        Err(error) => variant("Result", "Err", vec![HostValue::String(error)]),
    }
}

/// The value inside an `Option`.
fn optional(value: &HostValue) -> Option<&HostValue> {
    match value {
        HostValue::Variant { fields, .. } => fields.first(),
        _ => None,
    }
}

fn optional_string(value: &HostValue) -> Option<&str> {
    match optional(value) {
        Some(HostValue::String(text)) => Some(text),
        _ => None,
    }
}

const fn optional_int(value: Option<&HostValue>) -> Option<i64> {
    match value {
        Some(HostValue::Int(number)) => Some(*number),
        _ => None,
    }
}

/// The fields of a record.
fn fields(value: &HostValue) -> &[HostValue] {
    match value {
        HostValue::Record { fields, .. } => fields,
        _ => &[],
    }
}

/// The parts of a `Message` that actions need.
pub struct Target {
    pub id: i64,
    pub channel: String,
    pub channel_id: i64,
    pub thread_id: Option<i64>,
}

pub fn target(value: &HostValue) -> Result<Target, HostError> {
    match fields(value) {
        [
            HostValue::Int(id),
            HostValue::String(channel),
            HostValue::Int(channel_id),
            ..,
            thread_id,
        ] => Ok(Target {
            id: *id,
            channel: channel.clone(),
            channel_id: *channel_id,
            thread_id: optional_int(optional(thread_id)),
        }),
        _ => Err(unexpected()),
    }
}

fn buttons(value: &HostValue) -> Result<Vec<store::Button>, HostError> {
    let HostValue::List(items) = value else {
        return Err(unexpected());
    };
    let buttons = items
        .iter()
        .map(|item| match fields(item) {
            [
                HostValue::String(label),
                HostValue::String(value),
                HostValue::Variant { variant_name, .. },
            ] => Ok(store::Button {
                label: label.clone(),
                value: value.clone(),
                style: match variant_name.as_str() {
                    "Primary" => "primary".to_owned(),
                    "Danger" => "danger".to_owned(),
                    _ => String::new(),
                },
            }),
            _ => Err(unexpected()),
        })
        .collect::<Result<Vec<_>, _>>()?;
    checked_buttons(buttons).map_err(HostError::new)
}

/// The action a `Post` record asks for.
pub fn post(identity: &Identity, value: &HostValue) -> Result<Action, HostError> {
    let [
        HostValue::String(channel),
        HostValue::String(text),
        thread,
        shown,
    ] = fields(value)
    else {
        return Err(unexpected());
    };
    message_action(
        identity,
        ChannelRef::Name(channel.clone()),
        text,
        optional_int(optional(thread)),
        buttons(shown)?,
    )
}

/// Posts `text`, unless it is empty.
pub fn message_action(
    identity: &Identity,
    channel: ChannelRef,
    text: &str,
    thread: Option<i64>,
    buttons: Vec<store::Button>,
) -> Result<Action, HostError> {
    Ok(Action::Post {
        automation_id: identity.id,
        name: identity.name.clone(),
        channel,
        text: checked_text(text).ok_or_else(|| HostError::new("the text is empty"))?,
        thread,
        buttons,
    })
}

/// The action an `Edit` record asks for.
pub fn edit(identity: &Identity, message: &Target, value: &HostValue) -> Result<Action, HostError> {
    let [text, shown] = fields(value) else {
        return Err(unexpected());
    };
    let text = optional_string(text)
        .map(|text| checked_text(text).ok_or_else(|| HostError::new("the text is empty")))
        .transpose()?;
    Ok(Action::Update {
        automation_id: identity.id,
        message_id: message.id,
        text,
        buttons: optional(shown).map(buttons).transpose()?,
    })
}

/// The request an `HttpRequest` record asks for.
pub fn http_request(value: &HostValue) -> Result<http::Request, HostError> {
    let [
        HostValue::String(url),
        HostValue::String(method),
        HostValue::Map(headers),
        HostValue::String(body),
        HostValue::Int(timeout),
    ] = fields(value)
    else {
        return Err(unexpected());
    };
    let timeout = u64::try_from(*timeout)
        .ok()
        .map(Duration::from_secs)
        .filter(|timeout| (Duration::from_secs(1)..=http::MAX_TIMEOUT).contains(timeout))
        .ok_or_else(|| HostError::new("the timeout is between 1 and 30 seconds"))?;
    Ok(http::Request {
        method: method.clone(),
        url: url.clone(),
        headers: headers
            .iter()
            .filter_map(|(name, value)| match (name, value) {
                (MapKey::String(name), HostValue::String(value)) => {
                    Some((name.clone(), value.clone()))
                }
                _ => None,
            })
            .collect(),
        body: body.clone().into_bytes(),
        timeout,
    })
}

/// The commands `commands()` returned.
pub fn commands(value: &HostValue) -> Result<Vec<CommandTrigger>, String> {
    let HostValue::List(items) = value else {
        return Err(unexpected().message);
    };
    let mut commands: Vec<CommandTrigger> = Vec::new();
    for item in items {
        let [
            HostValue::String(name),
            HostValue::String(description),
            HostValue::String(usage),
        ] = fields(item)
        else {
            return Err(unexpected().message);
        };
        let name = name.trim().trim_start_matches('/').to_ascii_lowercase();
        if !valid_command_name(&name) {
            return Err(format!(
                "commands(): `{name}` is not a command name; use a letter, then letters, digits, - or _"
            ));
        }
        if commands.iter().any(|command| command.name == name) {
            return Err(format!("commands(): /{name} is listed twice"));
        }
        commands.push(CommandTrigger {
            name,
            description: description.clone(),
            usage: usage.clone(),
        });
    }
    Ok(commands)
}

/// The schedules `schedules()` returned, by name.
pub fn schedules(
    value: &HostValue,
    default_zone: &TimeZone,
) -> Result<Vec<(String, Schedule)>, String> {
    let HostValue::List(items) = value else {
        return Err(unexpected().message);
    };
    let mut schedules: Vec<(String, Schedule)> = Vec::new();
    for item in items {
        let [
            HostValue::String(name),
            HostValue::Variant {
                variant_name,
                fields: when,
                ..
            },
            timezone,
        ] = fields(item)
        else {
            return Err(unexpected().message);
        };
        if schedules.iter().any(|(other, _)| other == name) {
            return Err(format!("schedules(): `{name}` is listed twice"));
        }
        let schedule = match (variant_name.as_str(), when.as_slice()) {
            // A negative number of seconds is as wrong as zero.
            ("Every", [HostValue::Int(seconds)]) => {
                Schedule::every(u64::try_from(*seconds).unwrap_or(0))
            }
            ("Cron", [HostValue::String(expression)]) => {
                Schedule::cron(expression, optional_string(timezone), default_zone)
            }
            _ => Err(unexpected().message),
        }
        .map_err(|error| format!("schedules(): `{name}`: {error}"))?;
        schedules.push((name.clone(), schedule));
    }
    Ok(schedules)
}

/// The answer `on_webhook` returned.
pub fn response(value: &HostValue) -> Result<WebhookResponse, String> {
    let [
        HostValue::Int(status),
        HostValue::String(body),
        HostValue::String(content_type),
    ] = fields(value)
    else {
        return Err(unexpected().message);
    };
    let status = u16::try_from(*status)
        .ok()
        .filter(|status| (200..=599).contains(status))
        .ok_or("webhook response: status must be between 200 and 599")?;
    if body.len() > MAX_RESPONSE_BYTES {
        return Err("webhook response: the body is too large".to_owned());
    }
    Ok(WebhookResponse {
        status,
        content_type: content_type.clone(),
        body: body.clone(),
    })
}
