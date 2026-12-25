+++
schema_version = 1
id = "01MAQ7AVEE5DJSKSGT2MF6Y4B4"
title = "Offer Morrow beside Lua for automations"
date = "2026-12-25"
status = "accepted"
tags = ["automations", "morrow"]
+++

## Decision

Write each automation or library in Lua or in Morrow. The language is chosen once and stored with the script. Existing scripts stay Lua.

## Why

Niklas asked for Morrow support while keeping Lua. Morrow checks names, types and missing cases before a script runs, carries its own tests, and shows what a script can reach. Lua stays the quickest start.

## Consequences

- Both languages share events, storage, HTTP limits and run logs through `src/automations/engine.rs`; a new capability needs a function in `api.rs` for Lua and in `sideporch.mr` for Morrow.
- Only Morrow scripts list what they may do, because Lua can look up functions while it runs.
- Libraries work within one language.
- Files with Morrow scripts use bundle version 2, which older servers refuse. Files with only Lua stay at version 1.
- The compiler and virtual machine add seven crates to the build.
