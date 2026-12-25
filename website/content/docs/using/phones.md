+++
title = "Phones and notifications"
description = "Install Sideporch like an app on iPhone and Android, turn on push notifications, and pick a sound."
weight = 6
+++

Sideporch works in any mobile browser, and installs like an app: its own icon and window, the number of unread conversations on the icon, and on Android a place in the share sheet, so links and text from other apps go straight into a conversation. When the connection drops, it says so instead of showing an error page.

{{<shot name="phones" alt="Sideporch on two phones: the channel list, and a thread." caption="The channel list and a thread on a phone." />}}

## Turn on notifications

Notifications need your server on HTTPS (see [Run it on a server](@/docs/get-started/run-on-a-server.md#put-it-behind-https)). Then:

- **iPhone and iPad** (iOS 16.4 or newer): open Sideporch in Safari, tap **Share**, then **Add to Home Screen**. Open it from the home screen and tap **Turn on** in the hint at the bottom of the sidebar, or **Notifications** in your account menu (your name at the bottom of the sidebar). iOS only lets installed web apps send notifications, so this step is needed.
- **Android**: open Sideporch in Chrome or Firefox and tap **Turn on**, or **Notifications** in your account menu. Installing it (**Install** in the hint, or *Add to Home screen*) is optional but gives it its own window.
- **Computers**: **Notifications** in your account menu works in every current browser.

Each device turns notifications on separately.

## What notifies you

Direct messages, mentions, replies that quote you and replies in your threads, but not the conversation you're looking at. For each channel you can also choose [every new message, or nothing](@/docs/using/keeping-up.md#notifications).

## Pauses and quiet hours

Account menu → **Pauses, quiet hours and sounds** (under your name, in the sidebar) holds both controls. They only stop push notifications on your devices and [sounds](#sounds). Mentions still appear in **Activity**, unread markers still update, and nothing is held back to send later.

- **Pause** stops notifications for an hour, for eight hours, or until 08:00 tomorrow, in your time zone. While it runs, the account menu says **Paused until 14:30** (or a later day and time). **Resume** ends it early.
- **Quiet hours** repeat every week: pick a start and end time and the days. They run on your own clock, in the time zone your browser reports. A window that crosses midnight counts for the day it starts on, so Friday 22:00 to 07:00 covers Friday night and the early hours of Saturday, but not Saturday night.

Each device still needs notifications turned on, and pauses and quiet hours apply to all of them.

## Sounds

Sideporch can play a sound for new messages while it's open in a browser, also in a tab in the background. Sounds are off until you turn them on: account menu → **Pauses, quiet hours and sounds**. There you also pick:

- **Which messages**: direct messages, mentions and replies that quote you, or every message that notifies you, which adds replies in your threads.
- **Which sound**: Chime, Knock or Drop. **Play** lets you hear each one.

The choice belongs to your account, so it applies in every browser you use. What keeps notifications quiet keeps sounds quiet too: muted channels, a pause and quiet hours. You don't hear your own messages, or the conversation you're reading. However many tabs are open, one of them plays the sound, and several messages in a row play it once.

Browsers only let a page make sounds after you clicked or typed something in it, so a tab you just opened may stay silent until then. When Sideporch isn't open, or its tab is in the background on a device with push notifications, you get the device's own notification sound instead.

## How notifications travel

Sideporch sends notifications itself, through the browsers' push services, so no app store account is involved and your messages never pass through a third-party notification service in readable form: push messages are encrypted for your device. Your server only needs to reach the internet.
