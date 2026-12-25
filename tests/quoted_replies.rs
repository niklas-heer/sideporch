//! Quoted replies: a message that answers another one in the same
//! conversation and shows a piece of it. Only people who can read the
//! original see it, it follows the original's edits, and nothing of a
//! deleted original stays behind.

// Tests fail by panicking, so their helpers may unwrap, index and slice.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::string_slice,
    clippy::arithmetic_side_effects
)]

mod common;

use std::time::Duration;

use common::{
    Browser, Live, PNG, Server, admin, between, home_channel, invite, last_message_id, location,
    start,
};
use reqwest::StatusCode;
use serde_json::{Value, json};

const DELETED: &str = "Original message deleted";

/// Sends `body` as an answer to message `quote`, the way app.js does.
async fn answer(
    browser: &Browser,
    channel: i64,
    body: &str,
    quote: i64,
    extra: &[(&str, &str)],
) -> reqwest::Response {
    let quote = quote.to_string();
    let mut form = vec![("body", body), ("quote_id", quote.as_str())];
    form.extend(extra);
    browser
        .client
        .post(browser.url(&format!("/c/{channel}/messages")))
        .header("cookie", &browser.cookie)
        .header("x-sideporch-fetch", "1")
        .form(&form)
        .send()
        .await
        .unwrap()
}

/// Sends `body` and returns the new message's id.
async fn say(server: &Server, browser: &Browser, channel: i64, body: &str) -> i64 {
    assert_eq!(
        browser.send(channel, body, None).await,
        StatusCode::NO_CONTENT
    );
    newest(server)
}

fn db(server: &Server) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open(server.data_dir().join("sideporch.db")).unwrap();
    conn.busy_timeout(Duration::from_secs(5)).unwrap();
    conn
}

fn newest(server: &Server) -> i64 {
    db(server)
        .query_row("SELECT MAX(id) FROM messages", [], |row| row.get(0))
        .unwrap()
}

fn count(server: &Server) -> i64 {
    db(server)
        .query_row("SELECT COUNT(*) FROM messages", [], |row| row.get(0))
        .unwrap()
}

/// One message's markup on a page.
fn item(page: &str, id: i64) -> &str {
    between(page, &format!(r#"<li id="m{id}""#), "</li>")
}

/// The words of the quote in a message, if it has a live one.
fn quoted(item: &str) -> Option<String> {
    item.contains("data-quote=").then(|| {
        let html = between(item, "data-quote=", "</a>");
        let mut text = String::new();
        for part in html.split('<').skip(1) {
            text.push_str(part.split_once('>').unwrap().1);
        }
        text
    })
}

async fn channel(admin: &Browser, name: &str, private: bool) -> i64 {
    let mut form = vec![("name", name)];
    if private {
        form.push(("private", "on"));
    }
    location(&admin.post("/channels", &form).await)
        .trim_start_matches("/c/")
        .parse()
        .unwrap()
}

async fn direct(from: &Browser, to: &Browser) -> i64 {
    location(&from.get(&format!("/dm/{}", to.user_id().await)).await)
        .trim_start_matches("/c/")
        .parse()
        .unwrap()
}

/// The next live event of one kind, if one comes soon.
async fn event(live: &mut Live, kind: &str) -> Option<Value> {
    while let Some(event) = live.next_event(Duration::from_millis(1500)).await {
        if event["type"] == kind {
            return Some(event);
        }
    }
    None
}

#[tokio::test]
async fn an_answer_shows_who_and_what_it_answers() {
    let server = start().await;
    let ada = admin(&server).await;
    let bea = invite(&server, &ada, "Bea", "bea").await;
    let general = home_channel(&ada).await;
    let original = say(
        &server,
        &ada,
        general,
        "**Lunch** at <noon> :tada:\n\n- with [soup](https://example.com/soup)",
    )
    .await;

    let mut live = ada.live_in(general).await;
    let sent = answer(&bea, general, "Count me in", original, &[]).await;
    assert_eq!(sent.status(), StatusCode::NO_CONTENT);
    let reply = newest(&server);

    let page = ada.page(&format!("/c/{general}")).await;
    let html = item(&page, reply);
    assert_eq!(
        quoted(html).unwrap(),
        "In reply to Ada Admin: Lunch at &lt;noon&gt; 🎉 with soup"
    );
    // A plain link to the original, which opens the conversation around it.
    let link = format!("/c/{general}/m/{original}");
    assert!(html.contains(&format!(r#"href="{link}" data-quote"#)));
    let target = location(&ada.get(&link).await);
    assert_eq!(
        target,
        format!("/c/{general}?around={original}#m{original}")
    );
    let around = ada.page(target.split('#').next().unwrap()).await;
    assert!(around.contains(&format!(r#"id="m{original}""#)));
    // The message it answers quotes nothing.
    assert_eq!(quoted(item(&page, original)), None);
    assert!(!item(&page, original).contains(DELETED));
    // Live, it arrives with its quote.
    let event = event(&mut live, "message").await.unwrap();
    assert_eq!(event["id"], reply);
    assert!(quoted(event["html"].as_str().unwrap()).is_some());
}

#[tokio::test]
async fn an_answer_keeps_its_name_right_after_the_same_author() {
    let server = start().await;
    let ada = admin(&server).await;
    let general = home_channel(&ada).await;
    let first = say(&server, &ada, general, "One").await;
    let second = say(&server, &ada, general, "Two").await;
    answer(&ada, general, "Three", first, &[]).await;
    let third = newest(&server);
    let page = ada.page(&format!("/c/{general}")).await;
    assert!(item(&page, second).contains(" data-compact"));
    assert!(!item(&page, third).contains(" data-compact"));
}

#[tokio::test]
async fn only_messages_of_the_same_conversation_can_be_quoted() {
    let server = start().await;
    let ada = admin(&server).await;
    let bea = invite(&server, &ada, "Bea", "bea").await;
    let cy = invite(&server, &ada, "Cy", "cy").await;
    let general = home_channel(&ada).await;
    let secret = channel(&ada, "secret", true).await;
    let private = say(&server, &ada, secret, "The surprise party is on Friday").await;
    let dm = direct(&ada, &cy).await;
    let whisper = say(&server, &ada, dm, "Bea doesn't know yet").await;
    let public = say(&server, &ada, general, "Hello").await;
    let own_dm = direct(&bea, &ada).await;
    let before = count(&server);

    // What Bea can't read, what is elsewhere, and what doesn't exist look
    // the same, so a refusal says nothing about a message.
    let mut refusals = Vec::new();
    for id in [private, whisper, 999_999, -1] {
        for place in [general, own_dm] {
            let refused = answer(&bea, place, "What's this?", id, &[]).await;
            assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
            refusals.push(refused.text().await.unwrap());
        }
    }
    refusals.dedup();
    assert_eq!(refusals.len(), 1, "{refusals:?}");
    assert!(!refusals[0].contains("surprise"));
    // Nor can someone who reads both carry a message from one to the other.
    for (place, id) in [(general, private), (secret, public), (dm, private)] {
        let refused = answer(&ada, place, "Look", id, &[]).await;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
        // Nor when it's sent later, or as a poll.
        let later = answer(&ada, place, "Look", id, &[("send_at", "in 1 hour")]).await;
        assert_eq!(later.status(), StatusCode::BAD_REQUEST);
        let poll = answer(&ada, place, "/poll Which? | A | B", id, &[]).await;
        assert_eq!(poll.status(), StatusCode::BAD_REQUEST);
        let id = id.to_string();
        let form = ada
            .post(
                &format!("/c/{place}/polls"),
                &[
                    ("question", "Which?"),
                    ("options", "A\nB"),
                    ("quote_id", &id),
                ],
            )
            .await;
        assert_eq!(form.status(), StatusCode::BAD_REQUEST);
    }
    let nonsense = ada
        .post(
            &format!("/c/{general}/messages"),
            &[("body", "Hi"), ("quote_id", "7 OR 1=1")],
        )
        .await;
    assert_eq!(nonsense.status(), StatusCode::BAD_REQUEST);
    assert_eq!(count(&server), before);

    // Neither do the pages around it give anything away.
    assert_eq!(
        bea.get(&format!("/c/{secret}/m/{private}/quote"))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        bea.get(&format!("/c/{general}/m/{private}/quote"))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let page = bea.page(&format!("/c/{general}?reply={private}")).await;
    assert!(!page.contains("surprise"), "{page}");

    // In each kind of conversation, its own messages can be.
    for (place, id) in [(general, public), (secret, private), (dm, whisper)] {
        let sent = answer(&ada, place, "Yes", id, &[]).await;
        assert_eq!(sent.status(), StatusCode::NO_CONTENT);
    }
}

#[tokio::test]
async fn threads_quote_their_own_messages() {
    let server = start().await;
    let ada = admin(&server).await;
    let general = home_channel(&ada).await;
    let root = say(&server, &ada, general, "Plan the trip").await;
    let other = say(&server, &ada, general, "Something else").await;
    let parent = root.to_string();
    let thread = [("parent_id", parent.as_str())];
    ada.send(general, "By train?", Some(root)).await;
    let reply = newest(&server);

    for id in [root, reply] {
        let sent = answer(&ada, general, "Good idea", id, &thread).await;
        assert_eq!(sent.status(), StatusCode::NO_CONTENT);
        let page = ada.page(&format!("/c/{general}/t/{root}")).await;
        assert!(quoted(item(&page, newest(&server))).is_some());
    }
    // From the channel into a thread, or out of it, the quote would lead
    // somewhere the reader isn't.
    let inside = answer(&ada, general, "Hm", other, &thread).await;
    assert_eq!(inside.status(), StatusCode::BAD_REQUEST);
    let outside = answer(&ada, general, "Hm", reply, &[]).await;
    assert_eq!(outside.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn editing_the_original_changes_its_quotes() {
    let server = start().await;
    let ada = admin(&server).await;
    let general = home_channel(&ada).await;
    let original = say(&server, &ada, general, "Meet at ten").await;
    let unquoted = say(&server, &ada, general, "Aside").await;
    answer(&ada, general, "Fine", original, &[]).await;
    let reply = newest(&server);

    let mut live = ada.live_in(general).await;
    ada.post(
        &format!("/c/{general}/m/{original}/edit"),
        &[("body", "Meet at eleven")],
    )
    .await;
    let changed = event(&mut live, "message_changed").await.unwrap();
    assert_eq!(changed["id"], original);
    let quote = changed["quote"].as_str().unwrap();
    assert!(quote.contains("Meet at eleven"), "{quote}");
    let page = ada.page(&format!("/c/{general}")).await;
    assert!(
        quoted(item(&page, reply))
            .unwrap()
            .contains("Meet at eleven")
    );
    assert!(!item(&page, reply).contains("Meet at ten"));

    // Editing the answer keeps what it answers.
    ada.post(
        &format!("/c/{general}/m/{reply}/edit"),
        &[("body", "Fine by me")],
    )
    .await;
    let edited = event(&mut live, "message_changed").await.unwrap();
    assert!(quoted(edited["html"].as_str().unwrap()).is_some());
    // Nobody quotes this one, so its change carries no quote.
    ada.post(
        &format!("/c/{general}/m/{unquoted}/edit"),
        &[("body", "Aside, edited")],
    )
    .await;
    let edited = event(&mut live, "message_changed").await.unwrap();
    assert_eq!(edited["quote"], Value::Null);
}

#[tokio::test]
async fn a_deleted_original_says_so_and_leaves_nothing_behind() {
    let server = start().await;
    let ada = admin(&server).await;
    let general = home_channel(&ada).await;
    // One is removed whole; the other starts a thread, so a placeholder stays.
    let gone = say(&server, &ada, general, "Rhubarb one").await;
    let kept = say(&server, &ada, general, "Rhubarb two").await;
    ada.send(general, "In its thread", Some(kept)).await;
    let mut replies = Vec::new();
    for original in [gone, kept] {
        answer(&ada, general, "Noted", original, &[]).await;
        replies.push(newest(&server));
    }
    let parent = kept.to_string();
    answer(&ada, general, "Noted", kept, &[("parent_id", &parent)]).await;
    let in_thread = newest(&server);
    let plain = say(&server, &ada, general, "Quotes nothing").await;

    let mut live = ada.live_in(general).await;
    for (original, kind) in [(gone, "message_deleted"), (kept, "message_changed")] {
        ada.post(&format!("/c/{general}/m/{original}/delete"), &[])
            .await;
        let event = event(&mut live, kind).await.unwrap();
        assert_eq!(event["id"], original);
        assert!(event["quote"].as_str().unwrap().contains(DELETED));
        assert!(!event.to_string().contains("Rhubarb"), "{event}");
    }

    let page = ada.page(&format!("/c/{general}")).await;
    for reply in &replies {
        assert!(item(&page, *reply).contains(DELETED));
        assert_eq!(quoted(item(&page, *reply)), None);
        assert!(item(&page, *reply).contains("Noted"));
    }
    assert!(!item(&page, plain).contains(DELETED));
    let thread = ada.page(&format!("/c/{general}/t/{kept}")).await;
    assert!(item(&thread, in_thread).contains(DELETED));

    // Not on any page, nor in search, nor for a page that catches up.
    let caught = ada
        .get(&format!("/c/{general}/since?after=0"))
        .await
        .text()
        .await
        .unwrap();
    let search = ada.page("/search?q=noted").await;
    assert!(search.contains("Noted") || search.contains("noted"));
    for text in [&page, &thread, &caught, &search] {
        assert!(!text.contains("Rhubarb"), "{text}");
    }
    let found = ada.page("/search?q=rhubarb").await;
    assert!(found.contains("No messages match"), "{found}");
    let stored: i64 = db(&server)
        .query_row(
            "SELECT COUNT(*) FROM messages WHERE body LIKE '%Rhubarb%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, 0);

    // A new message that gets the deleted one's id isn't what was quoted.
    let last = say(&server, &ada, general, "Last").await;
    answer(&ada, general, "To the last", last, &[]).await;
    let to_last = newest(&server);
    db(&server)
        .execute_batch("PRAGMA foreign_keys = ON; UPDATE messages SET id = id + 100 WHERE id = (SELECT MAX(id) FROM messages);")
        .unwrap();
    ada.post(&format!("/c/{general}/m/{last}/delete"), &[])
        .await;
    db(&server)
        .execute(
            "INSERT INTO messages (id, channel_id, user_id, body, created_at) VALUES (?1, ?2, 1, 'Impostor', 0)",
            [last, general],
        )
        .unwrap();
    let page = ada.page(&format!("/c/{general}")).await;
    assert!(item(&page, to_last + 100).contains(DELETED));

    // Answering a message that is gone is refused, not sent bare.
    let refused = answer(&ada, general, "Too late", gone, &[]).await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    let refused = answer(&ada, general, "Too late", kept, &[]).await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_retried_answer_is_stored_once_even_if_the_original_is_gone() {
    let server = start().await;
    let ada = admin(&server).await;
    let general = home_channel(&ada).await;
    let original = say(&server, &ada, general, "Who's in?").await;
    let nonce = [("client_nonce", "0123456789abcdef")];
    for _ in 0..2 {
        let sent = answer(&ada, general, "Me", original, &nonce).await;
        assert_eq!(sent.status(), StatusCode::NO_CONTENT);
    }
    assert_eq!(count(&server), 2);
    let page = ada.page(&format!("/c/{general}")).await;
    assert!(quoted(item(&page, last_message_id(&page))).is_some());

    // The first answer got lost, and the original was deleted meanwhile.
    ada.post(&format!("/c/{general}/m/{original}/delete"), &[])
        .await;
    let sent = answer(&ada, general, "Me", original, &nonce).await;
    assert_eq!(sent.status(), StatusCode::NO_CONTENT);
    assert_eq!(count(&server), 1);
}

#[tokio::test]
async fn the_original_author_is_notified_once() {
    let server = start().await;
    let ada = admin(&server).await;
    let bea = invite(&server, &ada, "Bea", "bea").await;
    let general = home_channel(&ada).await;
    let bea_id = bea.user_id().await;
    let original = say(&server, &bea, general, "Is the kettle fixed?").await;
    let other = say(&server, &ada, general, "Someone else's words").await;
    bea.post(
        "/settings/notifications/sounds",
        &[("enabled", "on"), ("messages", "direct"), ("sound", "drop")],
    )
    .await;
    let mut tab = bea.live().await;
    tab.send(&json!({ "type": "view", "channel_id": null }))
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    // An answer to her: one notice, one sound, one entry.
    answer(&ada, general, "It is", original, &[]).await;
    let notice = event(&mut tab, "message").await.unwrap();
    assert_eq!(notice["activity"], json!([bea_id]));
    assert!(event(&mut tab, "sound").await.is_some());
    assert!(event(&mut tab, "sound").await.is_none());
    let activity = bea.page("/activity").await;
    assert_eq!(activity.matches("Replied to you").count(), 1, "{activity}");

    // Mentioned as well: still once, as a mention.
    answer(&ada, general, "@bea try it", original, &[]).await;
    assert!(event(&mut tab, "sound").await.is_some());
    assert!(event(&mut tab, "sound").await.is_none());
    let activity = bea.page("/activity").await;
    assert_eq!(activity.matches("Mentioned you").count(), 1);
    assert_eq!(activity.matches("Replied to you").count(), 1);

    // Her own answer to herself, and an answer to someone else, are silent.
    answer(&bea, general, "Thanks", original, &[]).await;
    answer(&ada, general, "As I said", other, &[]).await;
    assert!(event(&mut tab, "sound").await.is_none());
    let entries = |server: &Server| -> i64 {
        db(server)
            .query_row("SELECT COUNT(*) FROM activity", [], |row| row.get(0))
            .unwrap()
    };
    assert_eq!(entries(&server), 2);

    // Not in a channel she muted, nor while she paused notifications.
    bea.post(&format!("/c/{general}/mute"), &[]).await;
    answer(&ada, general, "While muted", original, &[]).await;
    assert!(event(&mut tab, "sound").await.is_none());
    assert_eq!(entries(&server), 2);
    bea.post(&format!("/c/{general}/mute"), &[]).await;
    bea.post("/settings/notifications/pause", &[("duration", "1h")])
        .await;
    answer(&ada, general, "While paused", original, &[]).await;
    assert!(event(&mut tab, "sound").await.is_none());
    // Paused notifications still show on the Activity page, like mentions.
    assert_eq!(entries(&server), 3);
}

#[tokio::test]
async fn an_answer_in_a_thread_is_listed_once_too() {
    let server = start().await;
    let ada = admin(&server).await;
    let bea = invite(&server, &ada, "Bea", "bea").await;
    let general = home_channel(&ada).await;
    let root = say(&server, &bea, general, "Paint the porch?").await;
    let parent = root.to_string();
    answer(&ada, general, "Blue", root, &[("parent_id", &parent)]).await;
    let activity = bea.page("/activity").await;
    assert_eq!(activity.matches("Replied to you").count(), 1);
    assert_eq!(activity.matches("Replied in a thread").count(), 0);
}

#[tokio::test]
async fn scheduled_answers_keep_what_they_answer() {
    let server = start().await;
    let ada = admin(&server).await;
    let general = home_channel(&ada).await;
    let stays = say(&server, &ada, general, "Still here later").await;
    let goes = say(&server, &ada, general, "Gone by then").await;
    for (body, original) in [("First", stays), ("Second", goes)] {
        let scheduled = answer(&ada, general, body, original, &[("send_at", "in 1 hour")]).await;
        assert_eq!(scheduled.status(), StatusCode::OK);
    }
    assert_eq!(
        ada.page("/scheduled").await.matches("as a reply").count(),
        2
    );
    ada.post(&format!("/c/{general}/m/{goes}/delete"), &[])
        .await;
    for id in ["1", "2"] {
        ada.post(&format!("/scheduled/{id}/send"), &[]).await;
    }
    let page = ada.wait_for(&format!("/c/{general}"), "Second").await;
    let ids: Vec<i64> = db(&server)
        .prepare("SELECT id FROM messages WHERE body IN ('First', 'Second') ORDER BY body")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(
        quoted(item(&page, ids[0]))
            .unwrap()
            .contains("Still here later")
    );
    // Sent anyway: what it says may matter without the original.
    assert!(item(&page, ids[1]).contains(DELETED));
}

#[tokio::test]
async fn answering_works_without_scripts() {
    let server = start().await;
    let ada = admin(&server).await;
    let general = home_channel(&ada).await;
    let original = say(&server, &ada, general, "Which colour?").await;
    ada.send(general, "Blue", Some(original)).await;
    let inside = newest(&server);

    // The Reply link opens the page with the message box filled in.
    let page = ada.page(&format!("/c/{general}")).await;
    let href = format!("/c/{general}?reply={original}");
    assert!(item(&page, original).contains(&format!(r#"href="{href}#composer""#)));
    let page = ada.page(&href).await;
    assert!(page.contains(&format!(r#"name="quote_id" value="{original}""#)));
    let bar = between(&page, "data-reply-bar", "data-reply-status");
    assert!(
        bar.contains("Replying to") && bar.contains("Ada Admin") && bar.contains("Which colour?")
    );
    assert!(bar.contains(&format!(r#"href="/c/{general}" data-reply-cancel"#)));

    // The form as a browser without scripts posts it: multipart.
    let form = reqwest::multipart::Form::new()
        .text("body", "Green")
        .text("quote_id", original.to_string());
    let sent = ada
        .client
        .post(ada.url(&format!("/c/{general}/messages")))
        .header("cookie", &ada.cookie)
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(location(&sent), format!("/c/{general}"));
    let page = ada.page(&format!("/c/{general}")).await;
    assert!(quoted(item(&page, last_message_id(&page))).is_some());
    // An empty field answers nothing.
    let sent = ada
        .post(
            &format!("/c/{general}/messages"),
            &[("body", "Red"), ("quote_id", "")],
        )
        .await;
    assert_eq!(sent.status(), StatusCode::SEE_OTHER);

    // In a thread, both its messages and its start are answered there.
    let thread = format!("/c/{general}/t/{original}");
    let page = ada.page(&thread).await;
    let panel = &page[page.find("<aside").unwrap()..];
    for id in [original, inside] {
        assert!(panel.contains(&format!(r#"href="{thread}?reply={id}#thread-composer""#)));
    }
    let page = ada.page(&format!("{thread}?reply={inside}")).await;
    let panel = &page[page.find("<aside").unwrap()..];
    assert!(panel.contains(&format!(r#"name="quote_id" value="{inside}""#)));
    // The same in the page of a message's actions.
    let actions = ada
        .page(&format!("/c/{general}/m/{original}/actions"))
        .await;
    assert!(actions.contains(&format!(r#"href="{href}#composer" class="btn-quiet""#)));
}

#[tokio::test]
async fn files_and_polls_can_answer_and_be_answered() {
    let server = start().await;
    let ada = admin(&server).await;
    let general = home_channel(&ada).await;
    ada.upload(general, "", &[("cat.png", PNG)]).await;
    let image = newest(&server);
    ada.upload(general, "", &[("plan.txt", b"plans")]).await;
    let file = newest(&server);
    answer(&ada, general, "/poll Tea? | Yes | No", image, &[]).await;
    let poll = newest(&server);
    answer(&ada, general, "Nice", file, &[]).await;
    let nice = newest(&server);
    let id = poll.to_string();
    ada.post(
        &format!("/c/{general}/polls"),
        &[
            ("question", "Coffee?"),
            ("options", "Yes\nNo"),
            ("quote_id", &id),
        ],
    )
    .await;
    let second = newest(&server);
    let page = ada.page(&format!("/c/{general}")).await;
    for (message, label) in [
        (poll, "Image"),
        (nice, "File: plan.txt"),
        (second, "Poll: Tea?"),
    ] {
        assert_eq!(
            quoted(item(&page, message)).unwrap(),
            format!("In reply to Ada Admin: {label}")
        );
    }

    // A refused answer keeps no file behind.
    let form = reqwest::multipart::Form::new()
        .text("quote_id", "999999")
        .part(
            "files",
            reqwest::multipart::Part::bytes(PNG.to_vec()).file_name("dog.png"),
        );
    let refused = ada
        .client
        .post(ada.url(&format!("/c/{general}/messages")))
        .header("cookie", &ada.cookie)
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    let files: i64 = db(&server)
        .query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))
        .unwrap();
    assert_eq!(files, 2);
}

#[tokio::test]
async fn a_link_to_an_old_message_opens_the_conversation_around_it() {
    let server = start().await;
    let ada = admin(&server).await;
    let general = home_channel(&ada).await;
    {
        let mut conn = db(&server);
        let tx = conn.transaction().unwrap();
        for id in 1..=300 {
            tx.execute(
                "INSERT INTO messages (id, channel_id, user_id, body, created_at) VALUES (?1, ?2, 1, 'Entry', ?1)",
                [id, general],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    let page = ada.page(&format!("/c/{general}?around=150")).await;
    for (id, shown) in [
        (50, false),
        (51, true),
        (150, true),
        (175, true),
        (176, false),
    ] {
        assert_eq!(page.contains(&format!(r#"id="m{id}""#)), shown, "{id}");
    }
    assert!(page.contains("Show earlier messages") && page.contains("Jump to the newest messages"));
    assert!(page.contains("data-history"));
    // Near the end there is nothing left out, so it's the live page.
    let page = ada.page(&format!("/c/{general}?around=290")).await;
    assert!(page.contains(r#"id="m300""#) && !page.contains("data-history"));
    let page = ada.page(&format!("/c/{general}")).await;
    assert!(!page.contains("data-history"));
}
