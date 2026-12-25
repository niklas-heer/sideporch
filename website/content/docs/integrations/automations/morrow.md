+++
title = "Automations in Morrow"
description = "Write automations in Morrow, a small language with types and tests, next to the ones in Lua."
weight = 6
+++

Automations can be written in two languages, Lua and [Morrow](https://morrow-lang.org). Both react to the same events, keep data, call other services and run side by side. Choose the language when you create an automation or library; it stays the same after that. New in 0.8.0.

| | Lua | Morrow |
| --- | --- | --- |
| **Good for** | short scripts, quick ideas | scripts others rely on, or that a model writes for you |
| **Mistakes** | the linter finds many, the rest show when a line runs | the compiler finds wrong names, types and missing cases before the script runs |
| **Tests** | made-up events in the editor | made-up events, and tests you write into the script |
| **What it may do** | you read the script | the page lists it, such as *post messages, call other services* |

## A first script

On the Automations page, choose **New automation**, then **Morrow** above the editor.

```morrow
/// Answers !ping.
import sideporch

pub fn on_message(message: sideporch.Message) {
    if message.text.starts_with("!ping") {
        sideporch.reply(message, "Pong! :ping_pong:")
    }
}
```

`import sideporch` brings in everything a script can use. Sideporch finds `on_message` by its name and calls it for every new message in a public channel. `pub` makes the function visible to Sideporch. If you forget it, or misspell the name, the editor tells you.

## What a script can react to

Write the functions you need and leave out the rest:

| Function | When Sideporch calls it |
| --- | --- |
| `on_message(message: sideporch.Message)` | someone posts in a public channel |
| `on_message_changed`, `on_message_deleted` | someone edits or deletes a message |
| `on_reaction_added(reaction: sideporch.Reaction)`, `on_reaction_removed` | someone adds or removes a reaction |
| `on_member_joined(member: sideporch.Member)` | someone creates an account |
| `on_channel_created(channel: sideporch.Channel)` | someone creates a public channel |
| `on_button(click: sideporch.Click)` | someone clicks a button this automation posted |
| `on_command(call: sideporch.CommandCall)` | someone uses one of its slash commands |
| `on_schedule(name: String)` | one of its schedules is due |
| `on_webhook(request: sideporch.Request) -> sideporch.Response` | a service calls its webhook URL |

There are no filters to learn. Start with an `if`, as in the first script.

## Commands and kept data

`commands()` lists the slash commands, and `on_command` answers them. Variables are gone after each call, so keep what matters with `sideporch.set` and read it with `sideporch.get`.

```morrow
import sideporch

pub pure fn commands() -> List<sideporch.Command> {
    [sideporch.Command(name: "coffee", description: "Count the coffees")]
}

pub fn on_command(call: sideporch.CommandCall) {
    let saved = sideporch.get("coffees").and_then(|text| text.parse_int())
    let count = saved.unwrap_or(0) + 1
    sideporch.set("coffees", count.to_string())
    sideporch.respond(f"That's coffee number {count} today. :coffee:")
}
```

`sideporch.get` returns an `Option`: `Some(text)`, or `None` when nothing is saved yet. Morrow has no `nil`, so the compiler makes you say what happens then. Here, `unwrap_or(0)` starts at zero.

`sideporch.respond` answers only the person who typed the command. To answer for everyone, use `sideporch.post(call.channel, …)`.

## Buttons

```morrow
import sideporch

pub pure fn commands() -> List<sideporch.Command> {
    [sideporch.Command(name: "lunch", description: "Ask who's in for lunch")]
}

pub fn on_command(call: sideporch.CommandCall) {
    sideporch.send(
        sideporch.Post(
            channel: call.channel,
            text: "Lunch at 12:30, who's in?",
            buttons: [
                sideporch.Button(label: "I'm in", value: "in", style: sideporch.ButtonStyle::Primary),
                sideporch.Button(label: "Close the list", value: "close"),
            ],
        ),
    )
}

pub fn on_button(click: sideporch.Click) {
    if click.value == "in" {
        let text = f"{click.message.text}\n- {click.user}"
        sideporch.update(click.message, sideporch.Edit(text: Some(text)))
    } else {
        sideporch.update(click.message, sideporch.Edit(buttons: Some([])))
    }
}
```

## Schedules

`schedules()` lists when the script runs, and `on_schedule` receives the name of the one that is due.

```morrow
import sideporch

pub pure fn schedules() -> List<sideporch.Schedule> {
    [
        sideporch.Schedule(
            name: "standup",
            when: sideporch.When::Cron("0 9 * * mon-fri"),
            timezone: Some("Europe/Berlin"),
        ),
        sideporch.Schedule(name: "check", when: sideporch.When::Every(300)),
    ]
}

pub fn on_schedule(name: String) {
    match name {
        "standup" => sideporch.post("general", "Good morning! What are you working on today?"),
        _ => sideporch.log("five minutes passed"),
    }
}
```

The [cron syntax](@/docs/integrations/automations/triggers.md#schedules) is the same as in Lua.

## Calling other services

`sideporch.fetch` sends a request and returns a `Result`: `Ok(response)`, or `Err(why)` when no answer came. Records describe the JSON you expect, and `parse_json` checks that it fits.

```morrow
import sideporch

record Fact {
    fact: String,
}

fn cat_fact() -> Result<String, String> {
    let response = sideporch.fetch(sideporch.HttpRequest(url: "https://catfact.ninja/fact"))?
    if !response.ok() {
        return Err(f"status {response.status}")
    }
    let answer: Fact = response.body.parse_json()?
    Ok(answer.fact)
}

pub pure fn commands() -> List<sideporch.Command> {
    [sideporch.Command(name: "fact", description: "A random cat fact")]
}

pub fn on_command(call: sideporch.CommandCall) {
    match cat_fact() {
        Ok(fact) => sideporch.post(call.channel, ":cat: " + fact),
        Err(problem) => {
            sideporch.log(problem)
            sideporch.respond("The cats are asleep. Try again later.")
        },
    }
}

test "says why there is no fact" {
    mock sideporch.fetch = |request| Ok(sideporch.HttpResponse(status: 503))
    assert_eq(cat_fact(), Err("status 503"))
}

test "reads the fact" {
    mock sideporch.fetch = |request| Ok(sideporch.HttpResponse(body: "{\"fact\": \"Cats sleep a lot.\"}"))
    assert_eq(cat_fact(), Ok("Cats sleep a lot."))
}
```

The `?` after a call hands an error on to the caller, so the rest of the function only deals with the good case. Tokens belong in [secrets](@/docs/integrations/automations/data-and-services.md#secrets), which `sideporch.secret("NAME")` reads.

## Tests in the script

A `test` block, like the two above, runs with every **Test run** in the editor. `mock` stands in for a Sideporch function, so a test never posts anything or calls another service. When a check fails, the result shows the line and both values. A script whose tests fail can still be saved, and running automations skip the tests.

## Webhooks

```morrow
import sideporch

record Deploy {
    service: String,
    ok: Bool = true,
}

pub fn on_webhook(request: sideporch.Request) -> sideporch.Response {
    let parsed: Result<Deploy, String> = request.body.parse_json()
    let Ok(deploy) = parsed else {
        return sideporch.Response(status: 400, body: "Send JSON with a service")
    }
    let state = if deploy.ok { "is live" } else { "failed to deploy" }
    sideporch.post("deploys", f"**{deploy.service}** {state}")
    sideporch.Response(body: "thanks")
}
```

## Libraries

Code that several automations share goes into a library. Its `pub` functions, records and constants are what others can use:

```morrow
// library: greetings
/// Says hello to `name`.
pub fn hello(name: String) -> String {
    f"Make yourself at home, {name}! :wave:"
}
```

```morrow
import sideporch

import greetings

pub fn on_member_joined(member: sideporch.Member) {
    sideporch.post("general", greetings.hello(member.user))
}
```

Morrow automations use Morrow libraries, and Lua automations use Lua libraries.

## What a script may do

Because the compiler knows every call, Sideporch can work out what a Morrow script is able to do. The automation's page lists it under **What it may do**, for example *post messages, keep data*. The preview shows the same before you [import](@/docs/integrations/automations/sharing.md) a script from someone else. A script that only answers its own command privately shows that it can't post, call other services or read secrets.

## Coming from Lua

| Lua | Morrow |
| --- | --- |
| `sideporch.on("message", { channel = "alerts" }, …)` | `on_message` with `if message.channel != "alerts" { return }` |
| `sideporch.on("message", { pattern = "^!ping" }, …)` | `message.text.starts_with("!ping")`, or `import std.regex` |
| `sideporch.post("general", text, { thread = id })` | `sideporch.send(sideporch.Post(channel: "general", text: text, thread: Some(id)))` |
| `sideporch.http.get(url)` | `sideporch.fetch(sideporch.HttpRequest(url: url))` |
| `sideporch.json.decode(text)` | `let answer: MyRecord = text.parse_json()?` |
| `sideporch.set(key, nil)` | `sideporch.delete(key)` |
| `print(…)` | `sideporch.log(…)` |
| `pcall(…)` | `match` on a `Result`, or `?` |

The [Morrow reference](@/docs/integrations/automations/morrow-api.md) has every function and record, and the [limits](@/docs/integrations/automations/limits.md) are the same kind as for Lua. To learn the language itself, read the [Morrow guide](https://morrow-lang.org).
