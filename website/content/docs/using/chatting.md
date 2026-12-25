+++
title = "Chatting"
description = "Channels, threads, direct messages, formatting, reactions, files and everything else in a conversation."
weight = 1
+++

Sideporch works the way people know from Slack: conversations happen in channels, side conversations in threads, and private ones in direct messages.

{{<shot name="channel" alt="A Sideporch channel with a thread open on the right: messages with reactions, a checklist, and a ranked poll." caption="A channel with a thread open on the right." dark={true} />}}

## Channels, threads and direct messages

- **Public channels** are open to everyone. Find them under **Browse channels** and join the ones you care about; leave the ones you don't.
- **Private channels** are for the people added to them. Only their members see them, or can find their messages in search.
- **Direct messages** are between you and one other person. For several people at once, open **People**, tick them and start a **group conversation**. It holds up to nine people, you included, and everyone in it sees the same messages, with the names of the others in the sidebar. Members can't change once it starts: to add someone, start a new group. Starting the same group again with the same people opens the existing one.
- **Threads** keep side conversations out of the channel: reply to any message to start one. You follow the threads you've written in, and their replies show up in [Activity](@/docs/using/keeping-up.md). To follow a thread without replying, choose **Follow thread** in its panel or in a message's menu; **Unfollow thread** stops its replies reaching you, even in a thread you wrote in. Mentions of you still arrive, and replying in the thread follows it again. Other servers that share the channel never hear about it.

Messages arrive live. The sidebar marks channels with unread messages, and **someone is typing…** shows with moving dots under the box while someone writes; it clears as soon as they empty the box. When someone writes to you in a direct message, the dots show on that conversation in the sidebar too, wherever you are.

A line names the day where a new one starts: **Today**, **Yesterday**, or the date, in your own time zone, in channels and in threads.

While you're at the end of a conversation, you stay there: new messages come into view, and so does whatever the last ones gain, like a poll's votes, an edit, a link's preview or reactions. Scroll up to read back and the list stays where you put it.

## Write messages

Messages are Markdown, as on GitHub:

| Write | For |
| --- | --- |
| `**bold**`, `*italics*`, `~~struck~~` | Emphasis |
| `` `code` `` and fenced code blocks | Code, highlighted by language |
| `- item`, `1. item`, `- [ ] task` | Lists and checklists |
| `> quote` | Quotes |
| Tables with `\|` | Tables |
| `@ada`, `@channel`, `@here` | Mentioning someone, or everyone in the channel |
| `:tada:` | Emoji by name |

Code blocks marked ` ```mermaid ` are drawn as diagrams with [Mermaid](https://mermaid.js.org): flowcharts, sequence diagrams, timelines and more.

Press <kbd>Enter</kbd> to send and <kbd>Shift</kbd> <kbd>Enter</kbd> for a new line. On phones, Enter makes a new line and the send button sends. What you haven't sent yet waits in the box on this device, even after you close the tab, until you send it or sign out.

## Reply to a message

Choose **Reply** in a message's buttons or menu to answer it right in the conversation. Your message shows a short quote of the original above it, so people see what you mean. **Reply in thread** is for longer side conversations and works as before.

- The bar above the message box shows who and what you're answering. The cross on it, or <kbd>Esc</kbd>, cancels the reply and keeps your text. The reply is still there after a reload.
- From the keyboard, press <kbd>Shift</kbd> <kbd>↑</kbd> in an empty box to pick a message, and <kbd>Shift</kbd> <kbd>↑</kbd> or <kbd>↓</kbd> to move to another one.
- Select a quote to go to the original. If it's further back, the conversation opens around it.
- Whoever wrote the original is notified, as for a mention, unless they muted the channel. See [Activity](@/docs/using/keeping-up.md).
- The quote always shows what the original says now. If the original is edited, the quote changes with it. If it's deleted, the quote says **Original message deleted** and its text is gone.

You can reply this way in channels, direct messages, group conversations and threads, with files, GIFs and polls, and in messages you send later. A quote stays in its conversation: you can't quote a message from another channel, and a thread quotes only its own messages.

## Reactions, emoji and GIFs

- **React** to a message with any emoji. The picker shows your favourites first; choose them in your [profile](@/docs/using/themes-and-profiles.md).
- A message's buttons (react, reply, reply in a thread, and its menu) show while you point at it, or once you <kbd>Tab</kbd> into it.
- **Write emoji** with the smiley beside the message box, in channels, in threads and while editing. The same picker opens, with your favourites and the team's emoji, and puts the emoji where your cursor is. In the picker, type to search, <kbd>Enter</kbd> takes the first match, and the arrow keys move between emoji. You can also type a name, such as `:tada:`.
- **Custom emoji**: anyone allowed to can add the team's own, and use them in messages and reactions.
- **GIFs** come from the team's own library, or from GIPHY or KLIPY if an admin [sets them up](@/docs/community/server/server-settings.md).

## Files, images, videos and links {#files-images-and-links}

Paste or drop files into the box, or use the paperclip; the × beside a file takes it out again. Files can be up to 25 MB. Images show in the conversation, and **videos** (MP4, WebM and QuickTime) play there once you press play; links get a **preview** with their title, description and picture, unless an admin turns previews off.

Whether a video plays also depends on the browser: iPhones can record in HEVC, which some browsers don't know. The video then says so, and the button beside its name downloads it.

## Edit, delete and pin

- **Edit** your messages from their menu, or press <kbd>↑</kbd> in an empty box to edit your last one. Admins can limit editing to a while after sending; by default there's no limit.
- **Delete** your messages from the same menu.
- **Pin** important messages to the channel. The pin in the channel's header lists them.
- **Save** messages you want to come back to. They're under **Saved**.

## Announcement channels

A channel's managers can make it an announcement channel: only they start posts, while everyone else replies in threads and reacts. They can also limit replies and reactions. Use it for news, rules or releases, where the channel itself should stay readable.

## Buttons from automations

Messages from [automations](@/docs/integrations/automations/_index.md) can have buttons under them, for approvals and the like. Clicking one tells the automation, which usually updates the message to say who clicked.
