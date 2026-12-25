+++
title = "Morrow reference"
description = "The functions Sideporch calls in a Morrow automation, and every function and record of the sideporch module."
weight = 12

[extra]
edit_path = "src/automations/morrow/sideporch.mr"
+++

<!-- Generated from src/automations/morrow/sideporch.mr and check.rs. Change them, then run
     SIDEPORCH_BLESS=1 cargo test website_page_is_current -->

Everything a [Morrow automation](@/docs/integrations/automations/morrow.md) can use. A script exports the functions it needs from the first list, and gets the rest with `import sideporch`.

{% raw %}
## Functions Sideporch calls

- `pub fn on_message(message: sideporch.Message)`: Someone posted a message in a public channel or a thread there.
- `pub fn on_message_changed(message: sideporch.Message)`: Someone edited a message. It holds the new text.
- `pub fn on_message_deleted(message: sideporch.Message)`: Someone deleted a message. It holds what the message said.
- `pub fn on_reaction_added(reaction: sideporch.Reaction)`: Someone added a reaction to a message.
- `pub fn on_reaction_removed(reaction: sideporch.Reaction)`: Someone removed a reaction from a message.
- `pub fn on_member_joined(member: sideporch.Member)`: Someone created an account.
- `pub fn on_channel_created(channel: sideporch.Channel)`: Someone created a public channel.
- `pub fn on_button(click: sideporch.Click)`: Someone clicked a button under one of this automation's messages.
- `pub fn on_webhook(request: sideporch.Request) -> sideporch.Response`: Another service called this automation's webhook URL and waits for the answer.
- `pub pure fn commands() -> List<sideporch.Command>`: The slash commands this automation answers. Sideporch asks once, when the script loads.
- `pub fn on_command(call: sideporch.CommandCall)`: Someone ran one of the commands that `commands()` lists.
- `pub pure fn schedules() -> List<sideporch.Schedule>`: When this automation runs by itself. Sideporch asks once, when the script loads.
- `pub fn on_schedule(name: String)`: A schedule that `schedules()` lists is due. `name` says which.

Each call may use 20,000,000 units of fuel, which count the steps a script takes, post 20 messages or reactions and make 10 HTTP requests; a script may use 16 MB of memory. Scripts have no file or process access, and reach the network only through `sideporch.fetch`.

## The sideporch module

```morrow
/// A message in a public channel.
pub record Message {
    id: Int = 1,
    /// The channel's name, without `#`.
    channel: String = "general",
    channel_id: Int = 1,
    /// The text as written, in Markdown.
    text: String = "",
    /// The author's display name.
    author: String = "Someone",
    /// The author's username; `None` for bots and webhooks.
    username: Option<String> = Some("someone"),
    is_bot: Bool = false,
    /// The thread's first message, or `None` outside threads.
    thread_id: Option<Int> = None,
}

/// Someone added or removed a reaction.
pub record Reaction {
    /// The emoji's name, such as `thumbsup`.
    emoji: String,
    user: String = "Someone",
    username: String = "someone",
    message: Message = Message(),
}

/// Someone created an account.
pub record Member {
    user: String,
    username: String = "someone",
}

/// Someone created a public channel.
pub record Channel {
    channel: String,
    channel_id: Int = 1,
    user: String = "Someone",
    username: String = "someone",
}

/// Someone clicked a button under one of this automation's messages.
pub record Click {
    /// The button's value.
    value: String,
    label: String = "",
    user: String = "Someone",
    username: String = "someone",
    /// The message with the button.
    message: Message = Message(),
}

/// A slash command this automation answers. List them in `commands()`.
pub record Command {
    /// The name people type after `/`.
    name: String,
    /// One line for `/help` and the message box's suggestions.
    description: String = "",
    /// What may follow the name, such as `<service>`.
    usage: String = "",
}

/// Someone ran one of this automation's slash commands.
pub record CommandCall {
    name: String,
    /// Everything typed after the name.
    text: String = "",
    /// The words of `text`.
    args: List<String> = [],
    user: String = "Someone",
    username: String = "someone",
    /// The channel's name, or an empty string in direct messages.
    channel: String = "general",
    channel_id: Int = 1,
    thread_id: Option<Int> = None,
}

/// When a schedule fires.
pub enum When {
    /// Every so many seconds, at least 10. The first run comes one interval after the script loads.
    Every(Int),
    /// A cron expression, `minute hour day-of-month month day-of-week`, such as `0 9 * * mon-fri` or `@daily`.
    Cron(String),
}

/// A schedule this automation runs on. List them in `schedules()`.
pub record Schedule {
    /// The name `on_schedule` receives.
    name: String,
    when: When,
    /// A time zone such as `Europe/Berlin`. `None` uses the one in the automation settings.
    timezone: Option<String> = None,
}

/// An HTTP request to this automation's webhook URL.
pub record Request {
    method: String = "POST",
    /// The part of the URL after the webhook token, such as `/deploy`, or an empty string.
    path: String = "",
    query: Map<String, String> = [:],
    /// Header names are in lower case.
    headers: Map<String, String> = [:],
    body: String = "",
}

/// The answer to a webhook request.
pub record Response {
    status: Int = 200,
    body: String = "",
    content_type: String = "text/plain; charset=utf-8",
}

/// How a button looks.
pub enum ButtonStyle {
    Plain,
    Primary,
    Danger,
}

/// A button under a message. Clicking it calls `on_button`.
pub record Button {
    label: String,
    value: String,
    style: ButtonStyle = ButtonStyle::Plain,
}

/// A message to send.
pub record Post {
    /// A public channel's name, with or without `#`.
    channel: String,
    text: String,
    /// The id of a message to answer in its thread.
    thread: Option<Int> = None,
    /// Up to five buttons.
    buttons: List<Button> = [],
}

/// A change to one of this automation's own messages. What is `None` stays as it is.
pub record Edit {
    text: Option<String> = None,
    /// The new buttons; `Some([])` removes them.
    buttons: Option<List<Button>> = None,
}

/// An HTTP request to another service.
pub record HttpRequest {
    url: String,
    method: String = "GET",
    headers: Map<String, String> = [:],
    body: String = "",
    /// How long to wait, in seconds, from 1 to 30.
    timeout: Int = 10,
}

/// What another service answered.
pub record HttpResponse {
    status: Int = 200,
    /// Header names are in lower case.
    headers: Map<String, String> = [:],
    body: String = "",
}

impl HttpResponse {
    /// Whether the status is between 200 and 299.
    pub pure fn ok(self) -> Bool {
        self.status >= 200 && self.status < 300
    }
}

/// Posts to the public channel `channel` under the automation's name. Text is GitHub-flavored Markdown.
pub extern fn post(channel: String, text: String)

/// Posts with a thread or up to five buttons.
pub extern fn send(post: Post)

/// Answers `message` in its thread.
pub extern fn reply(message: Message, text: String)

/// Changes a message this automation posted, such as `click.message`.
pub extern fn update(message: Message, edit: Edit)

/// Adds the reaction `emoji`, by name, such as `white_check_mark` or a custom emoji.
pub extern fn react(message: Message, emoji: String)

/// Answers a slash command with Markdown that only the person who typed it sees. Works in `on_command`.
pub extern fn respond(text: String)

/// Writes a line to the automation's run log.
pub extern fn log(text: String)

/// The string saved under `key`. Saved data belongs to this automation and survives restarts and edits.
pub extern fn get(key: String) -> Option<String>

/// Saves `value` under `key`. Keys take up to 200 bytes and values up to 64 kB; save records with `value.to_json()` and read them back with `parse_json()`.
pub extern fn set(key: String, value: String)

/// Forgets what is saved under `key`.
pub extern fn delete(key: String)

/// The current Unix time in seconds.
pub extern fn now() -> Int

/// Sends an HTTP request. `Err` says why no answer came; an answer with an error status is `Ok`. Redirects are not followed.
pub extern fn fetch(request: HttpRequest) -> Result<HttpResponse, String>

/// The secret `name`, such as an API token. Secret values are replaced in run logs.
pub extern fn secret(name: String) -> Option<String>

/// The value of the setting `name` on the automation's page, or its default. Numbers and booleans come as text.
pub extern fn setting(name: String) -> Option<String>
```
{% endraw %}
