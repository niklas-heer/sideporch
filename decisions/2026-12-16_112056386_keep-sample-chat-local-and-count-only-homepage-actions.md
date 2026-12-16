+++
schema_version = 1
id = "01M9Z9AZT2H5HBTKXWAVJ8GMF0"
title = "Keep sample chat local and count only homepage actions"
date = "2026-12-16"
status = "accepted"
tags = ["website", "privacy"]
supersedes = []
superseded_by = []
depends_on = []
related_to = ["01M3PFR3VXT8N94T3QY94WYDXN"]
+++
## Decision

Keep the [sample chat](https://sideporch.app/#try) in the visitor’s tab.
Replies and ballot choices disappear on reload. The [live demo](https://sideporch-demo.fly.dev)
remains a separate server for people who want to try a real account.

Send a few fixed actions from the production homepage to the private counter
service for daily totals. Keep the self-hosted application, the live
demo and the documentation outside this counting path.

## Context

Niklas chose an interactive introduction and daily totals for Sideporch
as part of the project website rollout on 2026-12-16. The previous homepage
played a conversation about dinner. Visitors needed an account on the
demo server to try a thread or a poll.

The [Zola site](../website/README.md) already serves the documentation from
Vercel. A small Vercel handler can forward each approved action to a
Cloudflare Worker with a private service binding. This keeps the existing
hosting arrangement and avoids sending visitor headers to the counter service.

## Consequences

The [homepage script](../website/static/chat.js) counts each action once
per page load and respects privacy signals. These totals estimate activity.
People can repeat a visit or imitate the marker header. The sample chat
continues to work if counting fails.

The sample uses a fixed set of ballots so that a visitor can see a runoff.
Changes to the [poll rules](../src/polls.rs) or sample ballots need a review
of that calculation.
