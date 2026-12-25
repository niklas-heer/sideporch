+++
schema_version = 1
id = "01MAQ6J9TC6ZJ162D41VX33BW6"
title = "Set panels on the porch floor, with one accent"
date = "2026-12-25"
status = "accepted"
tags = ["frontend", "design"]
related_to = ["01M3HRKXNBNXQ3MMQB6FEC9CPT"]
+++

## Decision

In every theme, the sidebar colour runs around the page and each panel (a channel, its thread, a settings page) is a rounded, lighter surface on it. Cards, quiet buttons and reactions are filled surfaces without outlines. A theme has one `accent` for links, focus and primary buttons; the lamp colour stays for unread marks and focus on the sidebar. Sideporch's own palette moves to a bluer dusk green (`#1F3A3B`), a clearer accent (`#1C6E66`, `#8AD3C4` in dark mode) and warm white panels.

## Why

On 2026-12-25 Niklas asked for a refreshed default theme. The old one was one large slab of green with thin grey lines around everything, and in dark mode the sidebar was brighter than the messages. Doing the layout in shared styles lifts the other 19 palettes too.

## Consequences

- Tests check that every text pair of the default theme meets WCAG AA (4.5:1) in both modes, and text, links and the sidebar in all themes.
- Eleven of the popular light palettes needed a darker accent than their own colour, so links and buttons differ slightly from the originals.
- The high contrast theme, and systems asking for more contrast, draw the outlines again.
- Replaces the palette of 2026-09-27; the logo keeps its colours.
