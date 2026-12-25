+++
schema_version = 1
id = "01MAQ6PRAPQ0X53C8WBQXKAMFV"
title = "Play videos as uploaded, recognised from their bytes"
date = "2026-12-25"
status = "accepted"
tags = ["files", "video"]
+++
## Decision

Videos play inside the conversation as they were uploaded. Sideporch doesn't convert them.

- MP4, QuickTime and WebM count as videos when their headers hold a video track with a size. The type and the size come from the bytes, also for files from connected servers.
- They join the four image types on the short list of files served inline. Everything else stays a download.
- `/files/{id}` streams from disk and answers single range requests, with the content hash as the ETag.
- The page keeps a box of the video's size, never plays by itself, and offers a download when the browser can't decode the file.
- Videos stored earlier are recognised once by a background task, which reads only headers and continues after a restart.

## Context

People asked for videos in messages (issue #9). Safari plays no video without range requests, and reading 25 MB into memory for each request is wasteful once players ask many times.

- **Converting uploads to one format** would make HEVC recordings from phones play everywhere. It needs ffmpeg or a video encoder, which doesn't fit a single static binary, and it is slow on the small servers Sideporch runs on.
- **Trusting the file extension or the browser's type** is simpler, but lets anyone choose the type a file is served with.
- **Recognising old videos in the migration** would hold up the first start after an update on servers with many files.

## Consequences

- Whether a video plays depends on the browser's codecs. HEVC is the common gap.
- Videos get `sandbox allow-same-origin` in their Content-Security-Policy, because a video opened on its own is a page that has to load itself. Scripts stay blocked.
- A new inline type needs a check of its bytes and a place in `is_image` or `is_video` in `src/files.rs`.
