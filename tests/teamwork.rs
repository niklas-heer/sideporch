// Tests fail by panicking, so their helpers may unwrap, index and slice.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::string_slice,
    clippy::arithmetic_side_effects
)]

//! Everyday chat features, driven through a real server: changing and
//! pinning messages, accounts, private channels, activity, reminders,
//! previews, backups, imports, polls and outgoing webhooks.

mod common;

use std::time::Duration;

use common::{Browser, admin, between, home_channel, invite, last_message_id, start};
use reqwest::StatusCode;
use serde_json::{Value, json};

/// Posts a form the way app.js does, in the background.
async fn fetch_post(browser: &Browser, path: &str, form: &[(&str, &str)]) -> reqwest::Response {
    browser
        .client
        .post(browser.url(path))
        .header("cookie", &browser.cookie)
        .header("x-sideporch-fetch", "1")
        .form(form)
        .send()
        .await
        .unwrap()
}

/// The next live event of `kind`, skipping others.
async fn next_of(live: &mut common::Live, kind: &str) -> Value {
    loop {
        let event = live
            .next_event(Duration::from_secs(5))
            .await
            .unwrap_or_else(|| panic!("no {kind} event"));
        if event["type"] == kind {
            return event;
        }
    }
}

#[tokio::test]
async fn messages_can_be_edited_deleted_pinned_and_saved() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let member = invite(&server, &admin, "Mo Member", "mo").await;
    let mut live = member.live_in(general).await;

    member.send(general, "Helo porch", None).await;
    let page = member.page(&format!("/c/{general}")).await;
    let id = last_message_id(&page);
    let base = format!("/c/{general}/m/{id}");
    next_of(&mut live, "message").await;

    // The author fixes a typo; everyone sees it live, marked as edited.
    let source: Value = member
        .get(&format!("{base}/source"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(source["body"], "Helo porch");
    let edited = fetch_post(
        &member,
        &format!("{base}/edit"),
        &[("body", "Hello **porch**")],
    )
    .await;
    assert_eq!(edited.status(), StatusCode::NO_CONTENT);
    let changed = next_of(&mut live, "message_changed").await;
    assert!(
        changed["html"]
            .as_str()
            .unwrap()
            .contains("<strong>porch</strong>")
    );
    let page = admin.page(&format!("/c/{general}")).await;
    assert!(page.contains("(edited)") && page.contains("<strong>porch</strong>"));
    // Search finds the new words, not the old ones.
    assert!(
        admin
            .page("/search?q=hello")
            .await
            .contains(&format!("#m{id}"))
    );
    // The old word no longer matches; search offers the new one instead.
    assert!(
        admin
            .page("/search?q=helo")
            .await
            .contains("Showing results for")
    );
    // Only the author edits.
    assert_eq!(
        fetch_post(&admin, &format!("{base}/edit"), &[("body", "hijacked")])
            .await
            .status(),
        StatusCode::FORBIDDEN
    );

    // Anyone in the channel pins; the channel lists pins.
    let pinned: Value = fetch_post(&admin, &format!("{base}/pin"), &[])
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(pinned["pinned"], true);
    assert!(
        next_of(&mut live, "message_changed").await["html"]
            .as_str()
            .unwrap()
            .contains("Pinned by Ada Admin")
    );
    let pins = member.page(&format!("/c/{general}/pins")).await;
    assert!(pins.contains("<strong>porch</strong>"));
    assert!(
        member
            .page(&format!("/c/{general}"))
            .await
            .contains("aria-label=\"Pinned messages: 1\"")
    );

    // Saved messages are personal.
    let saved: Value = fetch_post(&member, &format!("{base}/save"), &[])
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(saved["saved"], true);
    assert!(
        member
            .page("/saved")
            .await
            .contains("<strong>porch</strong>")
    );
    assert!(
        !admin
            .page("/saved")
            .await
            .contains("<strong>porch</strong>")
    );
    assert!(
        member
            .page(&format!("/c/{general}"))
            .await
            .contains("data-saved")
    );
}

#[tokio::test]
async fn deleting_keeps_threads_and_works_without_javascript() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let member = invite(&server, &admin, "Mo Member", "mo").await;
    member.send(general, "Start of a thread", None).await;
    let id = last_message_id(&member.page(&format!("/c/{general}")).await);
    let base = format!("/c/{general}/m/{id}");
    fetch_post(&member, &format!("{base}/save"), &[]).await;
    let mut live = member.live_in(general).await;

    // A thread's first message stays as a placeholder while replies exist.
    member.send(general, "A reply", Some(id)).await;
    next_of(&mut live, "message").await;
    let other = invite(&server, &admin, "Ola Other", "ola").await;
    assert_eq!(
        fetch_post(&other, &format!("{base}/delete"), &[])
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        fetch_post(&member, &format!("{base}/delete"), &[])
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    assert!(
        next_of(&mut live, "message_changed").await["html"]
            .as_str()
            .unwrap()
            .contains("This message was deleted.")
    );
    let thread = member.page(&format!("/c/{general}/t/{id}")).await;
    assert!(thread.contains("This message was deleted.") && thread.contains("A reply"));
    assert!(!member.page("/saved").await.contains("Start of a thread"));

    // Deleting the last reply removes the placeholder too.
    let reply = last_message_id(&format!(
        r#"id="messages"{}</ol>"#,
        between(&thread, r#"id="replies""#, "</ol>")
    ));
    assert_eq!(
        fetch_post(&admin, &format!("/c/{general}/m/{reply}/delete"), &[])
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    let deleted = next_of(&mut live, "message_deleted").await;
    assert_eq!(deleted["id"], reply);
    assert_eq!(deleted["reply_count"], 0);
    assert_eq!(
        member.get(&format!("{base}/source")).await.status(),
        StatusCode::NOT_FOUND
    );

    // Without JavaScript, the actions page offers the same.
    member.send(general, "Plain", None).await;
    let plain = last_message_id(&member.page(&format!("/c/{general}")).await);
    let actions = member
        .page(&format!("/c/{general}/m/{plain}/actions"))
        .await;
    assert!(
        actions.contains("Save changes")
            && actions.contains("Pin to channel")
            && actions.contains("Delete")
    );
    let admin_actions = admin.page(&format!("/c/{general}/m/{plain}/actions")).await;
    assert!(!admin_actions.contains("Save changes") && admin_actions.contains("Delete"));
    let redirect = member
        .post(
            &format!("/c/{general}/m/{plain}/edit"),
            &[("body", "Plain, edited")],
        )
        .await;
    assert_eq!(redirect.status(), StatusCode::SEE_OTHER);
    let permalink = member.get(&format!("/c/{general}/m/{plain}")).await;
    assert!(common::location(&permalink).ends_with(&format!("#m{plain}")));
}

/// Signs in with a username and password, returning the browser.
async fn sign_in(server: &common::Server, username: &str, password: &str) -> (Browser, StatusCode) {
    let mut browser = Browser::anonymous(server);
    let status = browser
        .submit("/login", &[("username", username), ("password", password)])
        .await
        .status();
    (browser, status)
}

#[tokio::test]
async fn accounts_change_passwords_reset_and_deactivate() {
    let server = start().await;
    let admin = admin(&server).await;
    let member = invite(&server, &admin, "Mo Member", "mo").await;
    let mo = member.user_id().await;

    // Changing the password needs the current one and signs out elsewhere.
    let (other_device, _) = sign_in(&server, "mo", "a long password").await;
    let wrong = member
        .post(
            "/settings/account",
            &[("current", "nope"), ("password", "brand new pass")],
        )
        .await;
    assert_eq!(wrong.status(), StatusCode::BAD_REQUEST);
    let changed = member
        .post(
            "/settings/account",
            &[
                ("current", "a long password"),
                ("password", "brand new pass"),
            ],
        )
        .await;
    assert_eq!(changed.status(), StatusCode::OK);
    assert_eq!(member.get("/home").await.status(), StatusCode::OK);
    assert_eq!(
        other_device.get("/home").await.status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        sign_in(&server, "mo", "brand new pass").await.1,
        StatusCode::SEE_OTHER
    );

    // Only admins hand out reset links, and not for themselves.
    assert_eq!(
        member
            .post(&format!("/people/{mo}/reset-link"), &[])
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let me = admin.user_id().await;
    assert_eq!(
        admin
            .post(&format!("/people/{me}/deactivate"), &[])
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let page = admin
        .post(&format!("/people/{mo}/reset-link"), &[])
        .await
        .text()
        .await
        .unwrap();
    let token = between(&page, "/reset/", "<").to_owned();
    let mut forgetful = Browser::anonymous(&server);
    assert!(
        forgetful
            .page(&format!("/reset/{token}"))
            .await
            .contains("Mo Member")
    );
    let reset = forgetful
        .submit(
            &format!("/reset/{token}"),
            &[("password", "remembered one")],
        )
        .await;
    assert_eq!(reset.status(), StatusCode::SEE_OTHER);
    assert_eq!(forgetful.get("/home").await.status(), StatusCode::OK);
    assert_eq!(member.get("/home").await.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        Browser::anonymous(&server)
            .get(&format!("/reset/{token}"))
            .await
            .status(),
        StatusCode::GONE
    );
}

#[tokio::test]
async fn admins_grant_rights_and_deactivate_accounts() {
    let server = start().await;
    let admin = admin(&server).await;
    let (forgetful, _) = {
        invite(&server, &admin, "Mo Member", "mo").await;
        sign_in(&server, "mo", "a long password").await
    };
    let mo = forgetful.user_id().await;
    // Admin rights and deactivation.
    admin
        .post(&format!("/people/{mo}/admin"), &[("admin", "true")])
        .await;
    assert!(forgetful.page("/admin/system").await.contains("Storage"));
    admin
        .post(&format!("/people/{mo}/admin"), &[("admin", "false")])
        .await;
    assert_eq!(
        forgetful.get("/admin/system").await.status(),
        StatusCode::FORBIDDEN
    );
    admin.post(&format!("/people/{mo}/deactivate"), &[]).await;
    assert_eq!(forgetful.get("/home").await.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        sign_in(&server, "mo", "a long password").await.1,
        StatusCode::UNAUTHORIZED
    );
    let people = admin.page("/people").await;
    assert!(between(&people, "Deactivated", "</section>").contains("Mo Member"));
    assert!(
        !invite(&server, &admin, "Ola Other", "ola")
            .await
            .page("/people")
            .await
            .contains("Deactivated")
    );
    admin.post(&format!("/people/{mo}/reactivate"), &[]).await;
    assert_eq!(
        sign_in(&server, "mo", "a long password").await.1,
        StatusCode::SEE_OTHER
    );
}

/// Creates a channel and returns its id.
async fn create_channel(browser: &Browser, name: &str, private: bool) -> i64 {
    let mut form = vec![("name", name)];
    if private {
        form.push(("private", "on"));
    }
    let created = browser.post("/channels", &form).await;
    assert_eq!(created.status(), StatusCode::SEE_OTHER);
    common::location(&created)
        .trim_start_matches("/c/")
        .parse()
        .unwrap()
}

#[tokio::test]
async fn private_channels_are_for_members_only() {
    let server = start().await;
    let admin = admin(&server).await;
    let member = invite(&server, &admin, "Mo Member", "mo").await;
    let outsider = invite(&server, &admin, "Ola Other", "ola").await;
    let mo = member.user_id().await;
    let secret = create_channel(&admin, "garden-plans", true).await;
    assert!(
        admin
            .page(&format!("/c/{secret}"))
            .await
            .contains("private channel")
    );
    assert_eq!(
        member.get(&format!("/c/{secret}")).await.status(),
        StatusCode::NOT_FOUND
    );
    assert!(
        !member
            .page("/channels/browse")
            .await
            .contains("garden-plans")
    );

    // Members add people, who then see it live and in search.
    admin
        .post(
            &format!("/c/{secret}/members"),
            &[("user_id", &mo.to_string())],
        )
        .await;
    assert!(member.page("/home").await.contains("garden-plans"));
    let mut member_live = member.live().await;
    let mut outsider_live = outsider.live().await;
    admin
        .send(secret, "Tomatoes go left @ola @channel", None)
        .await;
    next_of(&mut member_live, "message").await;
    assert!(
        outsider_live
            .next_event(Duration::from_millis(500))
            .await
            .is_none()
    );
    assert!(member.page("/search?q=tomatoes").await.contains("Tomatoes"));
    assert!(
        !outsider
            .page("/search?q=tomatoes")
            .await
            .contains("Tomatoes")
    );
    let message = last_message_id(&admin.page(&format!("/c/{secret}")).await);
    assert_eq!(
        outsider
            .get(&format!("/c/{secret}/m/{message}"))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );

    // Members leave; the last one can't.
    member.post(&format!("/c/{secret}/leave"), &[]).await;
    assert_eq!(
        member.get(&format!("/c/{secret}")).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        admin
            .post(&format!("/c/{secret}/leave"), &[])
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn public_channels_can_be_left_rejoined_and_muted() {
    let server = start().await;
    let admin = admin(&server).await;
    let member = invite(&server, &admin, "Mo Member", "mo").await;
    let noisy = create_channel(&admin, "alerts", false).await;
    assert!(member.page("/home").await.contains(">alerts<"));

    member.post(&format!("/c/{noisy}/leave"), &[]).await;
    assert!(!member.page("/home").await.contains(">alerts<"));
    let directory = member.page("/channels/browse").await;
    assert!(between(&directory, ">alerts<", "</li>").contains("Join"));
    assert!(
        member
            .page(&format!("/c/{noisy}"))
            .await
            .contains("You left #alerts")
    );
    member.post(&format!("/c/{noisy}/join"), &[]).await;
    assert!(member.page("/home").await.contains(">alerts<"));

    // Muted channels never look unread.
    let muted: Value = fetch_post(&member, &format!("/c/{noisy}/mute"), &[])
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(muted["muted"], true);
    admin.send(noisy, "Disk almost full", None).await;
    let home = member.page("/home").await;
    let link = between(&home, &format!("data-channel-link=\"{noisy}\""), ">");
    assert!(link.contains("data-muted") && !link.contains("data-unread"));
    fetch_post(&member, &format!("/c/{noisy}/mute"), &[]).await;
    let home = member.page("/home").await;
    assert!(between(&home, &format!("data-channel-link=\"{noisy}\""), ">").contains("data-unread"));
}

#[tokio::test]
async fn activity_collects_mentions_and_replies() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let member = invite(&server, &admin, "Mo Member", "mo").await;
    assert!(member.page("/activity").await.contains("shows up here"));

    member.send(general, "Anyone seen the ladder?", None).await;
    let question = last_message_id(&member.page(&format!("/c/{general}")).await);
    let mut live = member.live().await;
    admin.send(general, "In the shed", Some(question)).await;
    let event = next_of(&mut live, "message").await;
    assert_eq!(event["activity"], json!([member.user_id().await]));
    admin.send(general, "Thanks @mo!", None).await;

    let home = member.page("/home").await;
    assert!(between(&home, "href=\"/activity\"", ">").contains("data-unread"));
    let activity = member.page("/activity").await;
    assert!(activity.contains("Mentioned you") && activity.contains("Thanks"));
    assert!(activity.contains("Replied in a thread") && activity.contains("In the shed"));
    assert!(activity.contains("data-new"));
    // Seen now.
    assert!(!member.page("/activity").await.contains("data-new"));
    assert!(
        !between(&member.page("/home").await, "href=\"/activity\"", ">").contains("data-unread")
    );
    // Your own messages never land there.
    assert!(!admin.page("/activity").await.contains("Thanks"));
}

#[tokio::test]
async fn typing_shows_to_readers() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let member = invite(&server, &admin, "Mo Member", "mo").await;
    let mut writer = admin.live_in(general).await;
    let mut reader = member.live_in(general).await;
    writer
        .send(&json!({ "type": "typing", "channel_id": general, "parent_id": null }))
        .await;
    let typing = next_of(&mut reader, "typing").await;
    assert_eq!(typing["name"], "Ada Admin");
    assert_eq!(typing["channel_id"], general);
    // Nobody hears about channels they can't read.
    let secret = create_channel(&admin, "secret", true).await;
    writer
        .send(&json!({ "type": "typing", "channel_id": secret, "parent_id": null }))
        .await;
    tokio::time::sleep(Duration::from_millis(2100)).await;
    writer
        .send(&json!({ "type": "typing", "channel_id": secret, "parent_id": null }))
        .await;
    assert!(
        reader
            .next_event(Duration::from_millis(500))
            .await
            .is_none()
    );
}

#[tokio::test]
async fn typing_in_a_direct_message_reaches_the_other_person_anywhere() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let member = invite(&server, &admin, "Mo Member", "mo").await;
    let member_id = member.user_id().await;
    let dm: i64 = common::location(&admin.get(&format!("/dm/{member_id}")).await)
        .trim_start_matches("/c/")
        .parse()
        .unwrap();
    let mut writer = admin.live_in(dm).await;
    // Mo looks at another channel, and still sees that Ada writes to him.
    let mut elsewhere = member.live_in(general).await;
    writer
        .send(&json!({ "type": "typing", "channel_id": dm, "parent_id": null }))
        .await;
    let typing = next_of(&mut elsewhere, "typing").await;
    assert_eq!(typing["channel_id"], dm);
    assert_eq!(typing["stopped"], false);
    // Emptying the box says so right away, without waiting out the interval.
    writer
        .send(&json!({ "type": "typing", "channel_id": dm, "parent_id": null, "stopped": true }))
        .await;
    let stopped = next_of(&mut elsewhere, "typing").await;
    assert_eq!(stopped["stopped"], true);

    // Typing in a channel still only reaches the people looking at it.
    let mut writer = admin.live_in(general).await;
    let mut away = member.live_in(dm).await;
    writer
        .send(&json!({ "type": "typing", "channel_id": general, "parent_id": null }))
        .await;
    assert!(away.next_event(Duration::from_millis(500)).await.is_none());
}

/// A scheduled answer to a conversation that was deleted meanwhile comes
/// back to its writer instead of vanishing.
#[tokio::test]
async fn a_scheduled_message_without_a_conversation_comes_back() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let mo = invite(&server, &admin, "Mo Member", "mo").await;
    admin.send(general, "Who paints the porch?", None).await;
    let root = last_message_id(&admin.page(&format!("/c/{general}")).await);
    fetch_post(
        &mo,
        &format!("/c/{general}/messages"),
        &[
            ("body", "I can do it on Sunday"),
            ("parent_id", &root.to_string()),
            ("send_at", "tomorrow at 8:00"),
        ],
    )
    .await;
    admin
        .post(&format!("/c/{general}/m/{root}/delete"), &[])
        .await;
    let page = mo.page("/scheduled").await;
    assert!(page.contains("I can do it on Sunday"), "{page}");
    let id = between(&page, "/scheduled/", "/send").to_owned();
    mo.post(&format!("/scheduled/{id}/send"), &[]).await;
    let page = mo.page("/scheduled").await;
    assert!(page.contains("Nothing scheduled"), "{page}");
    let home = mo.page("/activity").await;
    let notes = between(&home, "data-me=\"", "\"").to_owned();
    let notes = mo.get(&format!("/dm/{notes}")).await;
    let page = mo.page(&common::location(&notes)).await;
    assert!(
        page.contains("was not sent") && page.contains("I can do it on Sunday"),
        "{page}"
    );
}

/// Schedules `body` for tomorrow and returns the id it waits under.
async fn schedule(browser: &Browser, channel: i64, body: &str) -> String {
    fetch_post(
        browser,
        &format!("/c/{channel}/messages"),
        &[("body", body), ("send_at", "tomorrow at 8:00")],
    )
    .await;
    let page = browser.page("/scheduled").await;
    assert!(page.contains(body), "{page}");
    between(&page, "/scheduled/", "/send").to_owned()
}

/// Someone's notes to self.
async fn notes(browser: &Browser) -> String {
    let own = format!("/dm/{}", browser.user_id().await);
    let page = common::location(&browser.get(&own).await);
    browser.page(&page).await
}

#[tokio::test]
async fn what_waits_is_sent_once_and_under_an_id_of_its_own() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let mo = invite(&server, &admin, "Mo Member", "mo").await;

    // A page from before the first was sent can't cancel the second.
    let first = schedule(&mo, general, "The first").await;
    mo.post(&format!("/scheduled/{first}/send"), &[]).await;
    let second = schedule(&mo, general, "The second").await;
    assert_ne!(first, second);

    // It isn't posted in a channel its writer left.
    mo.post(&format!("/c/{general}/leave"), &[]).await;
    mo.post(&format!("/scheduled/{second}/send"), &[]).await;
    let page = notes(&mo).await;
    assert!(
        page.contains("you left the channel") && page.contains("The second"),
        "{page}"
    );
    assert!(
        !admin
            .page(&format!("/c/{general}"))
            .await
            .contains("The second")
    );

    // A reminder that can't be taken off the list isn't sent either, so
    // it doesn't arrive twice.
    mo.type_message(general, "/remind me in 5 minutes to stretch")
        .await;
    let conn = rusqlite::Connection::open(server.data_dir().join("sideporch.db")).unwrap();
    conn.execute_batch(
        "UPDATE reminders SET remind_at = 0;
         CREATE TRIGGER broken BEFORE DELETE ON reminders BEGIN SELECT RAISE(ABORT, 'no'); END;",
    )
    .unwrap();
    // Sending something else delivers all that is due.
    let third = schedule(&mo, general, "The third").await;
    mo.post(&format!("/scheduled/{third}/send"), &[]).await;
    assert!(!notes(&mo).await.contains("Reminder: stretch"));
    conn.execute_batch("DROP TRIGGER broken; UPDATE reminders SET remind_at = 0;")
        .unwrap();
    let fourth = schedule(&mo, general, "The fourth").await;
    mo.post(&format!("/scheduled/{fourth}/send"), &[]).await;
    assert_eq!(notes(&mo).await.matches("Reminder: stretch").count(), 1);
}

#[tokio::test]
async fn reminders_and_scheduled_messages_arrive_later() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let mut live = admin.live().await;
    live.send(&json!({ "type": "timezone", "name": "Europe/Berlin" }))
        .await;

    // /remind answers privately and lists the reminder.
    let answer: Value = admin
        .type_message(general, "/remind me in 5 minutes to stretch")
        .await
        .json()
        .await
        .unwrap();
    let notice = answer["ephemeral"][0].as_str().unwrap();
    assert!(
        notice.contains("remind you on") && notice.contains("stretch"),
        "{notice}"
    );
    let unclear: Value = admin
        .type_message(general, "/remind me to do it someday")
        .await
        .json()
        .await
        .unwrap();
    assert!(
        unclear["ephemeral"][0]
            .as_str()
            .unwrap()
            .contains("tell when"),
        "{unclear}"
    );
    let scheduled = admin.page("/scheduled").await;
    assert!(scheduled.contains("stretch"));

    // A message scheduled for later waits, and Send now delivers it.
    let queued: Value = fetch_post(
        &admin,
        &format!("/c/{general}/messages"),
        &[
            ("body", "Good morning, porch"),
            ("send_at", "tomorrow at 8:00"),
        ],
    )
    .await
    .json()
    .await
    .unwrap();
    assert!(
        queued["ephemeral"][0]
            .as_str()
            .unwrap()
            .contains("Scheduled for")
    );
    assert!(
        !admin
            .page(&format!("/c/{general}"))
            .await
            .contains("Good morning, porch")
    );
    let scheduled = admin.page("/scheduled").await;
    assert!(scheduled.contains("Good morning, porch") && scheduled.contains("08:00"));
    let id = between(&scheduled, "/scheduled/", "/send");
    admin.post(&format!("/scheduled/{id}/send"), &[]).await;
    assert!(
        admin
            .page(&format!("/c/{general}"))
            .await
            .contains("Good morning, porch")
    );
    assert_eq!(
        fetch_post(
            &admin,
            &format!("/c/{general}/messages"),
            &[("body", "Too late"), ("send_at", "2020-01-01 09:00")],
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );

    // Reminding about a message, then cancelling one.
    let message = last_message_id(&admin.page(&format!("/c/{general}")).await);
    let answer: Value = fetch_post(
        &admin,
        &format!("/c/{general}/m/{message}/remind"),
        &[("when", "in 1 hour")],
    )
    .await
    .json()
    .await
    .unwrap();
    assert!(answer["at"].as_str().is_some());
    let scheduled = admin.page("/scheduled").await;
    assert!(scheduled.contains("See the message"));
    let reminder = between(&scheduled, "/reminders/", "/cancel");
    admin
        .post(&format!("/reminders/{reminder}/cancel"), &[])
        .await;
    // The soonest one, to stretch, is first.
    let scheduled = admin.page("/scheduled").await;
    assert!(!scheduled.contains("stretch") && scheduled.contains("See the message"));
}

/// A local web page with Open Graph tags, behind a redirect.
async fn fake_site() -> String {
    use axum::{
        Router,
        response::{Html, Redirect},
        routing::get,
    };
    let app = Router::new()
        .route("/old", get(|| async { Redirect::permanent("/guide") }))
        .route(
            "/guide",
            get(|| async {
                Html(
                    r#"<html><head><title>Fallback</title>
                    <meta property="og:title" content="Porch Building Guide">
                    <meta property="og:description" content="Everything about porches.">
                    <meta property="og:image" content="https://images.example/porch.png">
                    <meta property="og:site_name" content="Porch Weekly"></head></html>"#,
                )
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

#[tokio::test]
async fn links_get_previews_unless_turned_off() {
    let site = fake_site().await;
    let server = common::start_with(|config| config.allow_private_link_previews = true).await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let mut live = admin.live_in(general).await;
    admin
        .send(
            general,
            &format!("Read this: {site}/old, then `{site}/code`"),
            None,
        )
        .await;
    next_of(&mut live, "message").await;
    let changed = next_of(&mut live, "message_changed").await;
    let html = changed["html"].as_str().unwrap();
    assert!(
        html.contains("Porch Building Guide") && html.contains("Porch Weekly"),
        "{html}"
    );
    assert!(
        html.contains("https://images.example/porch.png") && html.contains(&format!("{site}/old"))
    );

    // Authors remove previews.
    let id = changed["id"].as_i64().unwrap();
    fetch_post(&admin, &format!("/c/{general}/m/{id}/preview/remove"), &[]).await;
    assert!(
        !admin
            .page(&format!("/c/{general}"))
            .await
            .contains("Porch Building Guide")
    );

    // Admins turn them off.
    admin
        .post("/admin/messages", &[("edit_minutes", "0")])
        .await;
    assert!(
        !admin
            .page("/admin/messages")
            .await
            .contains(r#"name="previews" value="on" checked"#)
    );
    admin
        .send(general, &format!("Again: {site}/guide"), None)
        .await;
    next_of(&mut live, "message").await;
    assert!(live.next_event(Duration::from_millis(800)).await.is_none());
}

#[tokio::test]
async fn previews_never_reach_private_addresses() {
    let site = fake_site().await;
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let mut live = admin.live_in(general).await;
    admin
        .send(general, &format!("Internal: {site}/guide"), None)
        .await;
    next_of(&mut live, "message").await;
    assert!(live.next_event(Duration::from_millis(800)).await.is_none());
    assert!(
        !admin
            .page(&format!("/c/{general}"))
            .await
            .contains("Porch Building Guide")
    );
}

/// Restoring over a database keeps it until the backup has proved whole,
/// and even then moves it aside.
#[tokio::test]
async fn a_damaged_backup_replaces_nothing() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    admin
        .upload(general, "The first backup", &[("a.txt", &[7_u8; 5000])])
        .await;
    let archive = admin
        .get("/admin/backups/download?key=on")
        .await
        .bytes()
        .await
        .unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let whole = scratch.path().join("whole.tar.gz");
    std::fs::write(&whole, &archive).unwrap();
    let data = scratch.path().join("data");
    sideporch::restore(&whole, &data, false).unwrap();
    let before = std::fs::read(data.join("sideporch.db")).unwrap();
    let names = || {
        let mut names: Vec<String> = std::fs::read_dir(&data)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let listed = names();

    // Cut short anywhere, one byte missing included, or a byte changed.
    let mut flipped = archive.to_vec();
    let middle = flipped.len() / 2;
    flipped[middle] ^= 0x55;
    let mut damaged: Vec<Vec<u8>> = [2, 10, 100]
        .iter()
        .map(|part| archive[..archive.len() - archive.len() / part].to_vec())
        .collect();
    damaged.push(archive[..archive.len() - 1].to_vec());
    damaged.push(flipped);
    damaged.push(b"not an archive".to_vec());
    for bytes in damaged {
        let file = scratch.path().join("damaged.tar.gz");
        std::fs::write(&file, &bytes).unwrap();
        assert!(sideporch::restore(&file, &data, true).is_err());
        assert_eq!(std::fs::read(data.join("sideporch.db")).unwrap(), before);
        assert_eq!(names(), listed, "nothing is left behind");
    }
    let empty = scratch.path().join("empty.db");
    std::fs::write(&empty, "SQLite format 3\0 and then nonsense").unwrap();
    assert!(sideporch::restore(&empty, &data, true).is_err());
    assert_eq!(std::fs::read(data.join("sideporch.db")).unwrap(), before);

    // A whole one replaces the database, which moves aside.
    let done = sideporch::restore(&whole, &data, true).unwrap();
    assert_eq!(std::fs::read(done.replaced.unwrap()).unwrap(), before);

    // Nobody restores under a running server.
    let _running = sideporch::lock_data_dir(&data).unwrap();
    let error = sideporch::restore(&whole, &data, true).unwrap_err();
    assert!(error.contains("already using"), "{error}");
}

/// A backup says when uploads are missing, and keeps the earlier ones that
/// may still hold them.
#[tokio::test]
async fn an_incomplete_backup_keeps_earlier_ones() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    admin.upload(general, "", &[("a.txt", b"only here")]).await;
    admin
        .post(
            "/admin/backups",
            &[("every_hours", "24"), ("keep", "1"), ("dir", "backups")],
        )
        .await;
    admin.post("/admin/backups/run", &[]).await;
    std::fs::remove_dir_all(server.data_dir().join("files")).unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    admin.post("/admin/backups/run", &[]).await;
    let page = admin.page("/admin/backups").await;
    assert!(page.contains("1 uploaded file"), "{page}");
    let stored = std::fs::read_dir(server.data_dir().join("backups")).unwrap();
    assert_eq!(stored.count(), 2);
}

/// The path of the only upload in a data directory.
fn only_upload(data: &std::path::Path) -> std::path::PathBuf {
    let only = |path: &std::path::Path| {
        let mut entries = std::fs::read_dir(path).unwrap().flatten();
        let path = entries.next().unwrap().path();
        assert!(entries.next().is_none());
        path
    };
    only(&only(&data.join("files")))
}

/// A damaged upload stays out of the backup, which says so, and doesn't
/// keep the rest from being restored.
#[tokio::test]
async fn a_damaged_upload_costs_no_backup() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    admin.upload(general, "", &[("a.txt", b"only here")]).await;
    let backups = [("every_hours", "24"), ("keep", "1"), ("dir", "backups")];
    admin.post("/admin/backups", &backups).await;
    admin.post("/admin/backups/run", &[]).await;
    std::fs::write(only_upload(server.data_dir()), b"only herf").unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    admin.post("/admin/backups/run", &[]).await;

    let page = admin.page("/admin/backups").await;
    assert!(page.contains("or damaged"), "{page}");
    let mut stored: Vec<_> = std::fs::read_dir(server.data_dir().join("backups"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    stored.sort();
    assert_eq!(stored.len(), 2, "the good one stays");
    let scratch = tempfile::tempdir().unwrap();
    let data = scratch.path().join("data");
    let newest = sideporch::restore(&stored[1], &data, false).unwrap();
    assert_eq!(newest.missing, 1);
    // The earlier backup still has it.
    let earlier = sideporch::restore(&stored[0], &data, true).unwrap();
    assert_eq!(earlier.missing, 0);
    assert_eq!(std::fs::read(only_upload(&data)).unwrap(), b"only here");

    // With a key Sideporch can't read, it wouldn't start.
    let before = std::fs::read(data.join("sideporch.db")).unwrap();
    let bad = scratch.path().join("bad-key.tar.gz");
    let mut archive = tar::Builder::new(flate2::write::GzEncoder::new(
        std::fs::File::create(&bad).unwrap(),
        flate2::Compression::fast(),
    ));
    archive
        .append_path_with_name(data.join("sideporch.db"), "sideporch.db")
        .unwrap();
    let mut header = tar::Header::new_gnu();
    header.set_size(1);
    archive
        .append_data(&mut header, "secret.key", &b"x"[..])
        .unwrap();
    archive.into_inner().unwrap().finish().unwrap();
    let error = sideporch::restore(&bad, &data, true).unwrap_err();
    assert!(error.contains("key"), "{error}");
    assert_eq!(std::fs::read(data.join("sideporch.db")).unwrap(), before);
}

#[tokio::test]
async fn backups_download_schedule_and_restore() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    admin.send(general, "Remember the porch paint", None).await;
    admin
        .upload(general, "", &[("colors.txt", b"sage green")])
        .await;
    let member = invite(&server, &admin, "Mo Member", "mo").await;
    assert_eq!(
        member.get("/admin/backups/download").await.status(),
        StatusCode::FORBIDDEN
    );

    let download = admin.get("/admin/backups/download?key=on").await;
    assert_eq!(download.status(), StatusCode::OK);
    assert!(
        download.headers()["content-disposition"]
            .to_str()
            .unwrap()
            .contains("sideporch-")
    );
    let archive = download.bytes().await.unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let file = scratch.path().join("backup.tar.gz");
    std::fs::write(&file, &archive).unwrap();
    // Downloads leave nothing behind in the data directory.
    assert!(
        std::fs::read_dir(server.data_dir())
            .unwrap()
            .flatten()
            .all(|entry| !entry.file_name().to_string_lossy().starts_with(".download"))
    );

    // Restoring refuses a directory with a database, then fills an empty one.
    assert!(sideporch::restore(&file, server.data_dir(), false).is_err());
    let restored = scratch.path().join("data");
    let done = sideporch::restore(&file, &restored, false).unwrap();
    assert!(done.files >= 3 && done.replaced.is_none() && done.missing == 0);
    assert!(restored.join("secret.key").exists());
    let copy = common::start_with(|config| config.data_dir = restored.clone()).await;
    let mut ada = Browser::anonymous(&copy);
    ada.submit(
        "/login",
        &[("username", "ada"), ("password", "correct horse")],
    )
    .await;
    let page = ada.page(&format!("/c/{general}")).await;
    assert!(page.contains("Remember the porch paint"));
    let file_id = between(&page, "/files/", "\"").to_owned();
    assert_eq!(
        ada.get(&format!("/files/{file_id}"))
            .await
            .bytes()
            .await
            .unwrap()
            .as_ref(),
        b"sage green"
    );

    // Scheduled backups keep the newest few.
    let saved = admin
        .post(
            "/admin/backups",
            &[("every_hours", "24"), ("keep", "1"), ("dir", "backups")],
        )
        .await;
    assert_eq!(saved.status(), StatusCode::SEE_OTHER);
    admin.post("/admin/backups/run", &[]).await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    admin.post("/admin/backups/run", &[]).await;
    let stored: Vec<_> = std::fs::read_dir(server.data_dir().join("backups"))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(stored.len(), 1);
    // A backup holds the secret key, so only the server's user reads it,
    // whatever permissions the process gives new files.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = stored[0].metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let page = admin.page("/admin/backups").await;
    let name = between(&page, "/admin/backups/files/", "\"").to_owned();
    let stored = admin.get(&format!("/admin/backups/files/{name}")).await;
    assert_eq!(stored.status(), StatusCode::OK);
    assert_eq!(
        admin
            .get("/admin/backups/files/..%2Fsideporch.db")
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
}

/// A small Slack export.
fn slack_export() -> Vec<u8> {
    use std::io::Write as _;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut add = |name: &str, value: &Value| {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(value.to_string().as_bytes()).unwrap();
    };
    add(
        "users.json",
        &json!([
            { "id": "U1", "name": "ada", "profile": { "display_name": "Ada" } },
            { "id": "U2", "name": "grace.h", "real_name": "Grace Hopper" },
            { "id": "U3", "name": "gone", "deleted": true },
            { "id": "B1", "name": "deploybot", "is_bot": true }
        ]),
    );
    add(
        "channels.json",
        &json!([
            { "id": "C1", "name": "general", "members": ["U1", "U2"] },
            { "id": "C2", "name": "garden", "members": ["U1"], "topic": { "value": "Tomatoes and more" } }
        ]),
    );
    add(
        "groups.json",
        &json!([{ "id": "G1", "name": "plans", "members": ["U1", "U2"] }]),
    );
    add(
        "dms.json",
        &json!([{ "id": "D1", "members": ["U1", "U2"] }]),
    );
    add(
        "garden/2020-07-29.json",
        &json!([
            { "type": "message", "subtype": "channel_join", "user": "U2", "text": "<@U2> has joined", "ts": "1596036000.000100" },
            { "type": "message", "user": "U2", "text": "Planting *today*, <@U1>?", "ts": "1596036100.000200",
              "reactions": [{ "name": "seedling", "users": ["U1"], "count": 1 }] },
            { "type": "message", "user": "U1", "text": "Yes!", "ts": "1596036200.000300", "thread_ts": "1596036100.000200" },
            { "type": "message", "subtype": "bot_message", "username": "Weather", "text": "Sunny all day", "ts": "1596036300.000400" },
            { "type": "message", "user": "U1", "text": "Photos", "ts": "1596036400.000500", "files": [{ "name": "beds.jpg" }] }
        ]),
    );
    add(
        "plans/2020-07-30.json",
        &json!([{ "type": "message", "user": "U1", "text": "Secret shed plans", "ts": "1596120000.000100" }]),
    );
    add(
        "D1/2020-07-30.json",
        &json!([{ "type": "message", "user": "U2", "text": "Psst, Ada", "ts": "1596120100.000100" }]),
    );
    zip.finish().unwrap().into_inner()
}

async fn upload_export(admin: &Browser, export: Vec<u8>) -> String {
    let form = reqwest::multipart::Form::new().part(
        "export",
        reqwest::multipart::Part::bytes(export).file_name("slack.zip"),
    );
    let response = admin
        .client
        .post(admin.url("/admin/import"))
        .header("cookie", &admin.cookie)
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response.text().await.unwrap()
}

#[tokio::test]
async fn slack_exports_import_once() {
    let server = start().await;
    let admin = admin(&server).await;
    let report = upload_export(&admin, slack_export()).await;
    assert!(
        report.contains("Imported.") && report.contains("6 messages"),
        "{report}"
    );
    assert!(report.contains("@grace.h") && report.contains("1 matched"));

    let directory = admin.page("/channels/browse").await;
    assert!(directory.contains(">garden<") && directory.contains("Tomatoes and more"));
    let garden: i64 = between(&directory, "href=\"/c/", "\"").parse().unwrap();
    let garden = if admin
        .page(&format!("/c/{garden}"))
        .await
        .contains("Sunny all day")
    {
        garden
    } else {
        garden + 1
    };
    let page = admin.page(&format!("/c/{garden}")).await;
    assert!(
        page.contains("<strong>today</strong>") && page.contains("@ada"),
        "{page}"
    );
    assert!(page.contains("Weather") && page.contains("Shared in Slack: beds.jpg"));
    assert!(page.contains("🌱") && page.contains("1 reply"));
    assert!(!page.contains("has joined"));
    assert!(admin.page("/search?q=secret").await.contains("shed plans"));

    // Private channels and direct messages keep their members.
    let home = admin.page("/home").await;
    assert!(home.contains("plans") && home.contains("Grace Hopper"));
    let people = admin.page("/people").await;
    assert!(between(&people, "Deactivated", "</section>").contains("gone"));

    // New people sign in only after an admin sends a reset link.
    assert_eq!(
        sign_in(&server, "grace.h", "").await.1,
        StatusCode::UNAUTHORIZED
    );

    // A second import adds nothing.
    let again = upload_export(&admin, slack_export()).await;
    assert!(
        again.contains("0 messages") && again.contains("already here"),
        "{again}"
    );
    let bad = reqwest::multipart::Form::new().part(
        "export",
        reqwest::multipart::Part::bytes(b"not a zip".to_vec()).file_name("x.zip"),
    );
    let response = admin
        .client
        .post(admin.url("/admin/import"))
        .header("cookie", &admin.cookie)
        .multipart(bad)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

async fn vote(who: &Browser, channel: i64, poll: i64, option: &str) -> reqwest::Response {
    fetch_post(
        who,
        &format!("/c/{channel}/m/{poll}/vote"),
        &[("option", option)],
    )
    .await
}

#[tokio::test]
async fn polls_count_one_vote_per_person() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let member = invite(&server, &admin, "Mo Member", "mo").await;
    let help: Value = admin
        .type_message(general, "/poll just one")
        .await
        .json()
        .await
        .unwrap();
    assert!(
        help["ephemeral"][0]
            .as_str()
            .unwrap()
            .contains("2 to 10 options")
    );
    assert_eq!(
        admin
            .send(general, "/poll Lunch? | Pizza | Tacos | Soup", None)
            .await,
        StatusCode::NO_CONTENT
    );
    let page = admin.page(&format!("/c/{general}")).await;
    let poll = last_message_id(&page);
    assert!(page.contains("Lunch?") && page.contains("Tacos") && page.contains("0 votes"));

    assert_eq!(
        vote(&admin, general, poll, "1").await.status(),
        StatusCode::NO_CONTENT
    );
    vote(&member, general, poll, "1").await;
    vote(&member, general, poll, "0").await;
    let page = admin.page(&format!("/c/{general}")).await;
    assert!(page.contains("2 votes"));
    let tacos = between(&page, "value=\"1\"", "</button>");
    assert!(tacos.contains("aria-pressed=\"true\"") && tacos.contains("width: 50%"));
    // Picking your option again takes the vote back.
    vote(&admin, general, poll, "1").await;
    assert!(
        admin
            .page(&format!("/c/{general}"))
            .await
            .contains("1 vote.")
    );
    assert_eq!(
        vote(&admin, general, poll, "7").await.status(),
        StatusCode::BAD_REQUEST
    );
}

async fn rank(who: &Browser, channel: i64, poll: i64, ranks: &[(&str, &str)]) -> StatusCode {
    fetch_post(who, &format!("/c/{channel}/m/{poll}/rank"), ranks)
        .await
        .status()
}

/// A team picks a restaurant by ranking: Pizza leads the first choices,
/// but once Soup is out its fans prefer Tacos, which wins.
#[tokio::test]
async fn ranked_polls_find_the_option_most_people_can_live_with() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let mo = invite(&server, &admin, "Mo Member", "mo").await;
    let jo = invite(&server, &admin, "Jo Member", "jo").await;
    let al = invite(&server, &admin, "Al Member", "al").await;
    let bo = invite(&server, &admin, "Bo Member", "bo").await;

    let response = fetch_post(
        &admin,
        &format!("/c/{general}/polls"),
        &[
            ("question", "Where do we eat on Friday?"),
            ("options", "Pizza\nTacos\n\nSoup\n"),
            ("kind", "ranked"),
        ],
    )
    .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let page = admin.page(&format!("/c/{general}")).await;
    let poll = last_message_id(&page);
    assert!(page.contains("No rankings yet."));

    // Pizza 2, Tacos 2, Soup 1 in the first round.
    assert_eq!(
        rank(&admin, general, poll, &[("r0", "1")]).await,
        StatusCode::NO_CONTENT
    );
    rank(&mo, general, poll, &[("r0", "1"), ("r1", "2")]).await;
    rank(&jo, general, poll, &[("r1", "1")]).await;
    rank(&al, general, poll, &[("r1", "1"), ("r0", "2")]).await;
    rank(&bo, general, poll, &[("r2", "1"), ("r1", "2")]).await;
    let page = admin.page(&format!("/c/{general}")).await;
    let result = between(&page, "data-poll-result", "</p>");
    assert!(
        result.contains("<strong>Tacos</strong> leads with 3 of 5 votes after 2 rounds"),
        "{result}"
    );
    assert!(page.contains("Soup is out"));
    assert!(page.contains("5 people ranked"));
    // The viewer sees their own ranking.
    let mine = mo.page(&format!("/c/{general}")).await;
    let pizza = between(&mine, "name=\"r0\"", "</select>");
    assert!(pizza.contains("value=\"1\" selected"), "{pizza}");

    // Changing a ranking changes the result; an empty one takes it back.
    rank(&bo, general, poll, &[]).await;
    let page = admin.page(&format!("/c/{general}")).await;
    assert!(page.contains("4 people ranked"));
    assert!(between(&page, "data-poll-result", "</p>").contains("are tied"));

    // Only the author (or an admin) ends it; then nobody can vote.
    assert_eq!(
        fetch_post(&mo, &format!("/c/{general}/m/{poll}/close-poll"), &[])
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        fetch_post(&admin, &format!("/c/{general}/m/{poll}/close-poll"), &[])
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    let page = admin.page(&format!("/c/{general}")).await;
    assert!(page.contains("were tied") && page.contains("Voting has ended"));
    assert_eq!(
        rank(&bo, general, poll, &[("r2", "1")]).await,
        StatusCode::BAD_REQUEST
    );
    // Single-choice voting doesn't apply to a ranked poll.
    assert_eq!(
        vote(&admin, general, poll, "0").await.status(),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn polls_where_people_pick_several_options() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let member = invite(&server, &admin, "Mo Member", "mo").await;
    assert_eq!(
        admin
            .send(
                general,
                "/poll multiple Which days work? | Mon | Tue | Wed",
                None
            )
            .await,
        StatusCode::NO_CONTENT
    );
    let page = admin.page(&format!("/c/{general}")).await;
    let poll = last_message_id(&page);
    assert!(page.contains("Pick every option that works for you."));
    vote(&admin, general, poll, "0").await;
    vote(&admin, general, poll, "1").await;
    vote(&member, general, poll, "1").await;
    let page = admin.page(&format!("/c/{general}")).await;
    assert!(page.contains("2 people voted"));
    // Tuesday suits both people.
    let tuesday = between(&page, "name=\"option\" value=\"1\"", "</button>");
    assert!(
        tuesday.contains("width: 100%") && tuesday.contains(">2<"),
        "{tuesday}"
    );
    // Picking again takes just that option back.
    vote(&admin, general, poll, "0").await;
    let page = admin.page(&format!("/c/{general}")).await;
    let monday = between(&page, "name=\"option\" value=\"0\"", "</button>");
    assert!(monday.contains(">0<"), "{monday}");
    assert!(page.contains("2 people voted"));
}

#[tokio::test]
async fn automation_buttons_reach_their_automation() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let saved = admin
        .post(
            "/automations",
            &[
                ("name", "Approver"),
                ("enabled", "on"),
                (
                    "source",
                    r#"sideporch.on("message", { pattern = "^deploy" }, function(msg)
  sideporch.reply(msg, "Deploy?", { buttons = {
    { label = "Approve", value = "yes", style = "primary" },
    { label = "Cancel", value = "no", style = "danger" },
  } })
end)
sideporch.on("button", function(click)
  sideporch.update(click.message, "Approved by " .. click.user, { buttons = {} })
end)"#,
                ),
            ],
        )
        .await;
    assert_eq!(saved.status(), StatusCode::SEE_OTHER);
    admin.send(general, "deploy garden", None).await;
    let root = last_message_id(&admin.page(&format!("/c/{general}")).await);
    let thread = admin
        .wait_for(&format!("/c/{general}/t/{root}"), "Deploy?")
        .await;
    assert!(thread.contains(">Approve<") && thread.contains(">Cancel<"));
    let replies = between(&thread, r#"id="replies""#, "</ol>");
    let question: i64 = between(replies, r#"data-message-id=""#, "\"")
        .parse()
        .unwrap();
    let clicked = fetch_post(
        &admin,
        &format!("/c/{general}/m/{question}/buttons"),
        &[("index", "0")],
    )
    .await;
    assert_eq!(clicked.status(), StatusCode::NO_CONTENT);
    let thread = admin
        .wait_for(&format!("/c/{general}/t/{root}"), "Approved by Ada Admin")
        .await;
    assert!(!thread.contains(">Approve<"));
}

#[tokio::test]
async fn outgoing_webhooks_send_messages_and_post_answers() {
    use axum::{Json, Router, routing::post};
    let (sent, mut received) = tokio::sync::mpsc::unbounded_channel::<Value>();
    let app = Router::new().route(
        "/hook",
        post(move |Json(body): Json<Value>| {
            let sent = sent.clone();
            async move {
                sent.send(body).unwrap();
                Json(json!({ "text": "Deploying now", "username": "Deployer", "response_type": "comment" }))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/hook", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    // Local services need the automations' private network setting.
    admin
        .post(
            "/settings/automations",
            &[("timezone", "UTC"), ("allow_private_network", "on")],
        )
        .await;
    let added = admin
        .post(
            &format!("/c/{general}/outgoing"),
            &[("name", "CI"), ("url", &url), ("triggers", "!deploy")],
        )
        .await;
    assert_eq!(added.status(), StatusCode::SEE_OTHER);
    admin.send(general, "just chatting", None).await;
    admin.send(general, "!deploy garden", None).await;
    let body = tokio::time::timeout(Duration::from_secs(5), received.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(body["text"], "!deploy garden");
    assert_eq!(body["trigger_word"], "!deploy");
    assert_eq!(body["user_name"], "ada");
    let settings = admin.page(&format!("/c/{general}/settings")).await;
    assert!(settings.contains(body["token"].as_str().unwrap()));
    let page = admin.wait_for(&format!("/c/{general}"), "1 reply").await;
    let root = last_message_id(&page);
    let thread = admin
        .wait_for(&format!("/c/{general}/t/{root}"), "Deploying now")
        .await;
    assert!(thread.contains("Deployer"));
    // Only the trigger word sent anything.
    assert!(received.try_recv().is_err());
}

#[tokio::test]
async fn phones_can_install_share_and_come_back_after_signing_in() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;

    // The manifest has PNG and maskable icons, shortcuts and a share target.
    let manifest: Value = admin
        .get("/manifest.webmanifest")
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(manifest["display"], "standalone");
    assert_eq!(manifest["share_target"]["action"], "/share");
    assert!(
        manifest["icons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|icon| icon["purpose"] == "maskable")
    );
    for path in [
        "/assets/icons/icon-192.png",
        "/assets/icons/icon-512.png",
        "/assets/icons/maskable-512.png",
        "/assets/icons/apple-touch-icon.png",
        "/assets/icons/badge-96.png",
    ] {
        let icon = admin.get(path).await;
        assert_eq!(icon.headers()["content-type"], "image/png", "{path}");
        assert!(
            icon.bytes().await.unwrap().starts_with(b"\x89PNG"),
            "{path}"
        );
    }
    let page = admin.page(&format!("/c/{general}")).await;
    assert!(page.contains(r#"rel="apple-touch-icon" href="/assets/icons/apple-touch-icon.png""#));
    assert!(page.contains("data-install"));
    let offline = Browser::anonymous(&server).page("/offline").await;
    assert!(offline.contains("You're offline"));
    let worker = admin.page("/sw.js").await;
    assert!(worker.contains("/offline") && worker.contains("setAppBadge"));

    // Sharing from another app.
    let shared = admin
        .page("/share?title=Porch%20ideas&text=Look%20at%20this&url=https%3A%2F%2Fexample.com%2Fporch")
        .await;
    assert!(shared.contains("Porch ideas\nLook at this\nhttps://example.com/porch"));
    let sent = admin
        .post(
            "/share",
            &[
                ("channel_id", &general.to_string()),
                ("body", "Look at this porch"),
            ],
        )
        .await;
    assert_eq!(common::location(&sent), format!("/c/{general}"));
    assert!(
        admin
            .page(&format!("/c/{general}"))
            .await
            .contains("Look at this porch")
    );

    // Signed out, a link leads through the login page and back.
    let mut phone = Browser::anonymous(&server);
    let bounce = phone.get("/share?text=hello").await;
    assert_eq!(
        common::location(&bounce),
        "/login?next=/share%3Ftext%3Dhello"
    );
    let login = phone.page("/login?next=/share%3Ftext%3Dhello").await;
    assert!(login.contains(r#"name="next" value="/share?text=hello""#));
    let signed_in = phone
        .submit(
            "/login",
            &[
                ("username", "ada"),
                ("password", "correct horse"),
                ("next", "/share?text=hello"),
            ],
        )
        .await;
    assert_eq!(common::location(&signed_in), "/share?text=hello");
    // Never to another site.
    let mut other = Browser::anonymous(&server);
    let evil = other
        .submit(
            "/login",
            &[
                ("username", "ada"),
                ("password", "correct horse"),
                ("next", "//evil.example"),
            ],
        )
        .await;
    assert_eq!(common::location(&evil), "/");
}

#[tokio::test]
async fn announcement_channels_let_only_managers_post() {
    let server = start().await;
    let admin = admin(&server).await;
    let member = invite(&server, &admin, "Mo Member", "mo").await;
    let news = create_channel(&admin, "news", false).await;
    admin.send(news, "Office closed on Friday", None).await;
    let first = last_message_id(&admin.page(&format!("/c/{news}")).await);

    // Members can't change the rules.
    let rules = [
        ("post", "managers"),
        ("reply", "everyone"),
        ("react", "everyone"),
    ];
    assert_eq!(
        member
            .post(&format!("/c/{news}/permissions"), &rules)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    admin.post(&format!("/c/{news}/permissions"), &rules).await;

    // Members reply and react, but don't start posts, polls or schedules.
    let refused = fetch_post(
        &member,
        &format!("/c/{news}/messages"),
        &[("body", "Hi all")],
    )
    .await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    assert!(
        refused
            .text()
            .await
            .unwrap()
            .contains("Reply in a thread instead")
    );
    for form in [
        vec![("body", "/poll Lunch? | Yes | No")],
        vec![("body", "Later"), ("send_at", "tomorrow")],
    ] {
        assert_eq!(
            fetch_post(&member, &format!("/c/{news}/messages"), &form)
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        member.send(news, "Enjoy the weekend", Some(first)).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        fetch_post(
            &member,
            &format!("/c/{news}/m/{first}/reactions"),
            &[("emoji", "tada")]
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let page = member.page(&format!("/c/{news}")).await;
    assert!(page.contains("Only managers start posts in #news"));
    assert!(!page.contains(r#"placeholder="Message #news""#));
    assert!(
        member
            .page("/home")
            .await
            .contains(&format!("data-channel-link=\"{news}\""))
    );
}

#[tokio::test]
async fn channels_can_limit_replies_and_reactions_to_managers() {
    let server = start().await;
    let admin = admin(&server).await;
    let member = invite(&server, &admin, "Mo Member", "mo").await;
    let mo = member.user_id().await;
    let news = create_channel(&admin, "news", false).await;
    admin.send(news, "Office closed on Friday", None).await;
    let first = last_message_id(&admin.page(&format!("/c/{news}")).await);

    // Reactions can be limited too.
    admin
        .post(
            &format!("/c/{news}/permissions"),
            &[
                ("post", "managers"),
                ("reply", "managers"),
                ("react", "managers"),
            ],
        )
        .await;
    assert_eq!(
        fetch_post(
            &member,
            &format!("/c/{news}/m/{first}/reactions"),
            &[("emoji", "eyes")]
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        member.send(news, "Thanks", Some(first)).await,
        StatusCode::BAD_REQUEST
    );

    // Managers post.
    admin
        .post(
            &format!("/c/{news}/managers"),
            &[("user_id", &mo.to_string())],
        )
        .await;
    assert_eq!(
        member.send(news, "New menu is up", None).await,
        StatusCode::NO_CONTENT
    );
    assert!(
        admin
            .page(&format!("/c/{news}/settings"))
            .await
            .contains("Mo Member")
    );
}

#[tokio::test]
async fn admins_limit_how_long_messages_stay_editable() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    assert_eq!(
        admin
            .post(
                "/admin/messages",
                &[("edit_minutes", "7"), ("previews", "on")]
            )
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    admin
        .post(
            "/admin/messages",
            &[("edit_minutes", "15"), ("previews", "on")],
        )
        .await;
    admin.send(general, "Fresh", None).await;
    let page = admin.page(&format!("/c/{general}")).await;
    assert!(page.contains(r#"data-edit-minutes="15""#));
    let id = last_message_id(&page);
    assert_eq!(
        fetch_post(
            &admin,
            &format!("/c/{general}/m/{id}/edit"),
            &[("body", "Still fresh")]
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn people_pick_themes_and_admins_set_the_default() {
    let server = start().await;
    let admin = admin(&server).await;
    let member = invite(&server, &admin, "Mo Member", "mo").await;
    let page = member.page("/settings/appearance").await;
    assert_eq!(page.matches("data-theme-card").count(), 20);
    assert!(page.contains(r#"data-theme="sideporch" data-appearance="system""#));
    let css = member.page("/assets/themes.css").await;
    assert!(css.contains(r#"[data-theme="nord"].dark{"#));

    // The admin's default applies to everyone who hasn't chosen.
    admin
        .post(
            "/admin/appearance",
            &[("theme", "nord"), ("appearance", "dark")],
        )
        .await;
    assert!(
        member
            .page("/home")
            .await
            .contains(r#"data-theme="nord" data-appearance="dark" class="dark""#)
    );

    // A person's own choice wins; dark-only themes stay dark.
    member
        .post(
            "/settings/appearance",
            &[("theme", "dracula"), ("appearance", "light")],
        )
        .await;
    assert!(
        member
            .page("/home")
            .await
            .contains(r#"data-theme="dracula" data-appearance="dark" class="dark""#)
    );
    assert_eq!(
        member
            .post(
                "/settings/appearance",
                &[("theme", "neon"), ("appearance", "")]
            )
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    member
        .post("/settings/appearance", &[("theme", ""), ("appearance", "")])
        .await;
    assert!(member.page("/home").await.contains(r#"data-theme="nord""#));

    // Everything about the account lives in one menu.
    let home = member.page("/home").await;
    assert!(
        home.contains("data-account-menu")
            && home.contains(">Appearance<")
            && home.contains("Sign out")
    );
    assert!(!home.contains(">Automations<"));
    assert!(admin.page("/home").await.contains(">Automations<"));
}
