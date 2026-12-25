+++
schema_version = 1
id = "01MAQ8894QJ1ME7HS033R6FT0M"
title = "Never reuse ids of deleted rows"
date = "2026-12-25"
status = "accepted"
tags = ["database"]
+++

## Decision

Give messages, channels and files ids that no earlier row had, deleted ones included. A small table remembers the highest id used, and `next_id` in `src/db.rs` hands out the next.

## Why

SQLite gives a new row the highest existing id plus one, so deleting the newest message and posting again repeated its id. Read positions hid the new message, old links opened it, and browsers showed a cached file for another one.

## Consequences

- Every insert into these three tables must ask `next_id`.
- The tables keep their layout. AUTOINCREMENT would have meant rebuilding each of them on upgrade.
