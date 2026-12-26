+++
schema_version = 1
id = "01MAQTHDJ0QHAPKKCP34DYHZ5T"
title = "Write one changelog by hand for the website and the app"
date = "2026-12-26"
status = "accepted"
tags = ["website", "releases"]
+++
## Decision

What changed in each release is written by hand in one file, `website/data/changelog.toml`. The website shows it at `/changelog/`, and the app has it built in and shows it under **What's new**.

- A release needs an entry with its date. A test fails without one.
- An entry has parts for everyone and parts for whoever runs the server. The app shows the second kind to admins only.
- A release with a `title` is worth telling everyone about. A dot then marks the account menu until the person opens What's new. People who joined after the release don't get it.
- The release notes on GitHub still come from the commits.

## Context

The only record of what changed was the release notes on GitHub, made from commit subjects. They are written for people who run Sideporch, and most people who chat there never see them.

- **Showing the commit notes in the app** would give everyone a long list in which the few things they can use are hard to find.
- **Fetching the text from the website or GitHub** would make each server contact another one to show a page. It would fail without internet access, and could describe a version the server doesn't run yet.
- **Separate texts for the website and the app** would drift apart.
- **A pop-up after an update** interrupts people who came to read a message. A dot waits.

## Consequences

- Each release needs a few sentences written for the people who use it.
- A mistake in an entry can be corrected on the website at once. Servers show the correction with their next update.
- Admin → Updates links to the website's entry, so the website has to be deployed right after a release.
