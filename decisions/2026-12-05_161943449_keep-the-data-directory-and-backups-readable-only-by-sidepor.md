+++
schema_version = 1
id = "01M93G25PSSRQ2EYGXM5763D9D"
title = "Keep the data directory and backups readable only by Sideporch's user"
date = "2026-12-05"
status = "accepted"
tags = ["security", "operations"]
+++
## Decision

Only the user Sideporch runs as may read the data directory and the backups it writes.

- The `sideporch` command sets umask 077 before doing anything, so every file and directory it creates is private.
- A new data directory gets mode 0700. Backup archives are opened with mode 0600, whatever the process's umask.
- At every start Sideporch takes group and other access away from the data directory, the database and its journals, `secret.key`, the setup link, leftover snapshots, its subdirectories, and earlier backup archives, including those in a backup directory the admin chose.
- It never follows a symbolic link to change permissions, never changes a file that belongs to another user, and in a directory the admin chose it changes only files named like its own backups.

## Context

On 2026-12-05 a review on Linux found that a data directory made under the usual umask 022 was readable by every local user, as were scheduled backups, which include `secret.key` by default. Fixing only new files would have left existing servers open, so Sideporch also tightens what earlier versions wrote.

Walking the whole data directory was rejected: the stored files are out of reach once `files/` is private, and a recursive change could touch files Sideporch doesn't own.

The tightening happens before the database opens, because closing a second handle to an open SQLite database drops the locks SQLite holds on it.

## Consequences

- A backup job that runs as another user and relied on group or world access must now run as the Sideporch user or as root.
- A data directory or backup directory reached through a symbolic link keeps its permissions; Sideporch warns when others can reach through it.
- `sideporch restore` run with sudo leaves root-owned private files, so the documented `chown -R` afterwards is required.
