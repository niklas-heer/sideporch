+++
title = "Backups"
description = "Download a complete backup from the browser, write them on a schedule, and restore with one command."
weight = 2
aliases = ["/docs/community/backups/"]
+++

Everything Sideporch keeps lives in its data directory:

- `sideporch.db`, the SQLite database with all messages, accounts and settings;
- `files/`, uploaded files and pictures, named by their SHA-256, so they never change once written;
- `secret.key`, which decrypts stored secrets such as API tokens and the SMTP password.

## Back up from the browser

Under **Admin → Backups**, **download a backup**: one `.tar.gz` archive with all of it, made while Sideporch keeps running. The database is copied as a consistent snapshot, so nothing is half-written.

## Back up on a schedule

On the same page, let Sideporch write backups by itself:

- **How often**: every 6 or 12 hours, daily or weekly.
- **Where**: a directory, relative to the data directory unless you give a full path. Best on another disk or a mounted volume, so a broken disk doesn't take the backups with it.
- **How many to keep**: the newest 1 to 100; 7 by default. Older ones are removed.
- Whether to include `secret.key`. Without it, a restored server can't read stored secrets; keep the key somewhere else then.

The page shows when the last backup ran, and any error. If an uploaded file is missing from the data directory or damaged, the backup is still written without it, the page says so, and no older backup is removed, since it may still hold the file.

{{<shot name="backups" alt="Admin, Backups: a Download backup button, and a daily schedule that keeps the newest 7 backups in the backups directory, including the secret key." caption="A download button, and backups written every day." />}}

{% <note kind="warning"> %}
A backup holds every message, including private channels and direct messages, and usually `secret.key`. Keep backups as private as the server.
{% </note> %}

Only the user Sideporch runs as can read the backups it writes. The same goes for the data directory: Sideporch creates it for that user alone, and at every start takes other users' access away from it, from its database and key, and from earlier backups. If another user's job copies backups, run it as the Sideporch user or as root. A data directory or backup directory that is a symbolic link keeps its permissions.

## Restore

Stop Sideporch and unpack an archive into an empty data directory:

```sh
sudo systemctl stop sideporch
sudo sideporch restore sideporch-20260928-101500.tar.gz --data /var/lib/sideporch
sudo chown -R sideporch:sideporch /var/lib/sideporch
sudo systemctl start sideporch
```

To replace a database that is already there, add `--force`. Sideporch unpacks and checks the whole archive first, so a damaged one changes nothing. If the restore is cut short, by a power cut for example, everything is back as it was at the next start. The database that was there moves to `replaced/` in the data directory; delete it once you're happy with the restored one. The same command restores the copies Sideporch keeps [before each upgrade](@/docs/get-started/update.md#go-back-to-the-version-before).

## Other ways

- Stop Sideporch and copy the whole data directory.
- To back up while it runs with your own tools, copy the database first, with `sqlite3 sideporch-data/sideporch.db ".backup backup.db"`, then the rest of the directory, for example with rsync or restic. Files are only ever added, so copying them after the database is safe.
- [Litestream](https://litestream.io) can replicate the database continuously; back up `files/` and `secret.key` alongside it.

## Moving to another server

Download a backup, [install](@/docs/get-started/install.md) Sideporch on the new server, restore the backup there, and point your domain at it.
