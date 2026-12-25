+++
schema_version = 1
id = "01MAQ72JXVCKCNDJ649QQP4SRH"
title = "Decide notification sounds on the server and keep them off by default"
date = "2026-12-25"
status = "accepted"
tags = ["notifications"]
+++
## Decision

A person can turn on a sound for new messages in open tabs. The server decides who hears one, and one of the person's tabs plays it.

- Sounds are **off** until someone turns them on. The setting, the choice of messages and the chosen sound are stored per person.
- The server starts from the people a message notifies (`store::recipients`), leaves out anyone paused or in quiet hours, and anyone reading that channel in a focused tab on any device. Then it sends a `sound` event.
- In the browser, a Web Lock and a note in `localStorage` make sure one tab plays it. Another sound waits for five quiet seconds, or 30 seconds since the last one.
- The three sounds are synthesised with Web Audio.
- When the person has no tab in view, the event says that a push went out. A browser subscribed to push then leaves the sound to the system.

## Context

People asked for notification sounds (issue #8). Mute, pauses and quiet hours already decide which messages may disturb someone.

- **On by default** would make every open tab start making noise after an update, in offices too, without anyone having asked. Push notifications are opt-in as well.
- **Deciding in the browser** would repeat the rules for mutes, threads, pauses and quiet hours in JavaScript, and a tab can't know that the person reads the channel on another device.
- **A setting per browser** would have to be found again on each device.
- **Sound files** need a licence, and add to the binary.

## Consequences

- Few people find a setting that is off. The account menu names sounds for that reason.
- Browsers refuse audio until the page got a click or key press. A sound is then skipped, never played later.
- Over plain HTTP there are no Web Locks, so two tabs can rarely both play.
- A new rule that silences notifications belongs in `recipients` or `notifications::silenced`, so sounds follow it.
