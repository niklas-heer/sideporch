+++
schema_version = 1
id = "01MAQ99V76AK7024N2FHQ1WQSZ"
title = "Quote messages by reference and show the original as it is now"
date = "2026-12-25"
status = "accepted"
tags = ["messages", "privacy", "federation"]
+++
## Decision

A quoted reply stores which message it answers and never a copy of the text. The quote is made from the original whenever the reply is shown, sent live, read through the API or passed to a connected server.

A message can quote only a message in the same place: the channel itself, or the same thread. The server checks this for people, bots and connected servers.

## Why

People delete messages to take back what they said. A copied quote would keep that text in search, exports, the API and other servers. It would also go stale after an edit.

Threads and channels are read in different places, so a quote that crosses them would lead away from the conversation.

## Consequences

- `messages.quotes` says whether a message quotes one, and `messages.quoted_id` names it. Deleting the original clears only the id, so a deleted original differs from a message that never quoted anything. The same two columns exist on `scheduled_messages`.
- A page reads all its originals with one query. Edits and deletions look up replies through an index on `quoted_id`.
- Connected servers get the original's uid in an extra field, which 0.7.8 and older ignore. A server that lacks the original says it isn't available there.
- A reply that quotes someone notifies them once, listed as a mention if it also names them. It stays silent in channels they muted or left.
- A message scheduled before its original was deleted is still sent, with the note that the original is gone.

## Alternatives

- Copy the text when sending. This is simpler to show, but deleted text would stay in every reply.
- Write the quote into the message as Markdown. It needs no schema change, but it can be forged, can't be updated, and can't notify the author reliably.
