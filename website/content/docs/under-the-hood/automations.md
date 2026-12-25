+++
title = "Automations inside"
description = "How automations run: a worker per script, a sandbox for Lua and one for Morrow, budgets, and how events reach them."
weight = 3
+++

Each running automation gets its own thread, its own Lua 5.4 state or Morrow program, and its own database connection. Events, webhook requests, slash commands and timers reach it through a queue, and it handles them one at a time.

{% <diagram caption="How work reaches automations."> %}
flowchart LR
  M[New messages,<br/>reactions, members] --> R{Router}
  C[Slash commands] --> R
  H[Webhook requests] --> R
  R --> W1[Worker: Deploy approvals]
  R --> W2[Worker: Weather]
  R --> W3[Worker: Welcome]
  T[Timers and cron] --> W1
  W1 --> S1[(Lua state)]
  W2 --> S2[(Morrow program)]
  W3 --> S3[(Lua state)]
  W1 --> DB[(SQLite)]
  W2 --> DB
  W3 --> DB
{% </diagram> %}

## Why a thread each

A script that waits for a slow API only delays itself. Chat, other automations and the rest of the server carry on. When a script is saved, its worker finishes its current job and a new one starts with the new code.

## The sandbox

A Lua state has the safe parts of the standard library (`string`, `table`, `math`, `utf8`, `coroutine`) and nothing that touches the machine: no files, no processes, no loading of compiled code. [Morrow](@/docs/integrations/automations/morrow.md) scripts are compiled to bytecode for a virtual machine that knows only the functions Sideporch gives it. In both languages, what a script can do goes through `sideporch`, and ends in the same code:

- Actions (posting, replying, reacting, updating) are checked the same way as a person's, and only reach public channels.
- HTTP requests go through a client that refuses private, loopback and link-local addresses unless an admin allows them, so a script can't probe the server's network.
- Secrets are read through `sideporch.secret`, and their values are replaced wherever they would show up in a run log.

## Budgets

Every call has a budget and a memory limit. For Lua, a hook in the interpreter counts instructions. Morrow counts fuel for every step, so the same call always costs the same. A loop that never ends stops with an error after its budget instead of stalling anything. Each call may also post, react and make HTTP requests only so often. The numbers are in [Limits and safety](@/docs/integrations/automations/limits.md).

## Test runs

The editor's test runs use the same sandbox with a different environment: actions are described instead of carried out, saved data is a copy, and HTTP requests go out only when you allow it. That's also how Sideporch checks scripts that AI wrote before showing them.

## One description of the API

The API is described once, in the code. The linter's rules, the editor's completions, the reference in the editor and on this site, the prompt for AI and the MCP server are all generated from that description, so they can't drift apart. For Morrow, that description is a Morrow file, [`sideporch.mr`](https://github.com/niklas-heer/sideporch/blob/main/src/automations/morrow/sideporch.mr), which the compiler checks scripts against.

## What a Morrow script may do

The compiler knows which functions a script can reach from the ones Sideporch calls. From that, Sideporch lists the script's abilities, such as posting or calling other services, before the script has run once. Lua can look up functions by name while it runs, so there is no such list for Lua scripts.
