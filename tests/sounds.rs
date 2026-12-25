//! Notification sounds: who hears one, and what keeps them quiet.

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
    Browser, Live, Server, admin, home_channel, invite, last_message_id, location, start,
};
use reqwest::StatusCode;
use serde_json::{Value, json};

/// The admin, and Bea with a tab open that shows no channel.
struct Setup {
    /// Kept so the server runs for the whole test.
    _server: Server,
    admin: Browser,
    bea: Browser,
    tab: Live,
    general: i64,
    direct: i64,
}

async fn setup() -> Setup {
    let server = start().await;
    let admin = admin(&server).await;
    let bea = invite(&server, &admin, "Bea", "bea").await;
    let general = home_channel(&admin).await;
    let direct = location(&admin.get(&format!("/dm/{}", bea.user_id().await)).await)
        .trim_start_matches("/c/")
        .parse()
        .unwrap();
    let tab = open_tab(&bea, None, false).await;
    Setup {
        _server: server,
        admin,
        bea,
        tab,
        general,
        direct,
    }
}

/// Opens a tab showing `channel` and waits until the server knows about it.
async fn open_tab(browser: &Browser, channel: Option<i64>, focused: bool) -> Live {
    let mut tab = browser.live().await;
    tab.send(&json!({ "type": "view", "channel_id": channel }))
        .await;
    tab.send(&json!({ "type": "focus", "focused": focused }))
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    tab
}

async fn choose(bea: &Browser, fields: &[(&str, &str)]) -> StatusCode {
    bea.post("/settings/notifications/sounds", fields)
        .await
        .status()
}

/// The next sound `tab` is told to play, if one comes soon.
async fn sound(tab: &mut Live) -> Option<Value> {
    while let Some(event) = tab.next_event(Duration::from_millis(600)).await {
        if event["type"] == "sound" {
            return Some(event);
        }
    }
    None
}

#[tokio::test]
async fn sounds_are_off_until_someone_turns_them_on() {
    let mut s = setup().await;
    s.admin.send(s.direct, "Anyone home?", None).await;
    assert_eq!(sound(&mut s.tab).await, None);
    assert!(
        !s.bea
            .page(&format!("/c/{}", s.general))
            .await
            .contains("data-sounds")
    );

    // Nonsense is refused.
    for fields in [
        [("enabled", "on"), ("messages", "direct"), ("sound", "horn")],
        [("enabled", "on"), ("messages", "all"), ("sound", "drop")],
    ] {
        assert_eq!(choose(&s.bea, &fields).await, StatusCode::BAD_REQUEST);
    }
    let saved = choose(
        &s.bea,
        &[("enabled", "on"), ("messages", "direct"), ("sound", "drop")],
    )
    .await;
    assert_eq!(saved, StatusCode::SEE_OTHER);
    assert!(
        s.bea
            .page(&format!("/c/{}", s.general))
            .await
            .contains("data-sounds")
    );
    let page = s.bea.page("/settings/notifications").await;
    assert!(page.contains(r#"name="sound" value="drop" checked"#));

    s.admin.send(s.direct, "And now?", None).await;
    let event = sound(&mut s.tab).await.expect("a sound");
    assert_eq!(event["sound"], "drop");
    assert_eq!(event["channel_id"], s.direct);
    // Bea has no tab in view, so a push went out as well.
    assert_eq!(event["pushed"], true);
    s.tab
        .send(&json!({ "type": "visibility", "visible": true }))
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    s.admin.send(s.direct, "Hello!", None).await;
    assert_eq!(sound(&mut s.tab).await.unwrap()["pushed"], false);

    // Turning them off keeps the choice for later.
    choose(&s.bea, &[("messages", "direct"), ("sound", "drop")]).await;
    s.admin.send(s.direct, "Still there?", None).await;
    assert_eq!(sound(&mut s.tab).await, None);
    let page = s.bea.page("/settings/notifications").await;
    assert!(page.contains(r#"name="sound" value="drop" checked"#));
}

#[tokio::test]
async fn people_choose_which_messages_sound() {
    let mut s = setup().await;
    let direct = [
        ("enabled", "on"),
        ("messages", "direct"),
        ("sound", "chime"),
    ];
    let every = [("enabled", "on"), ("messages", "every"), ("sound", "chime")];
    choose(&s.bea, &direct).await;

    s.admin.send(s.general, "Good morning", None).await;
    assert_eq!(sound(&mut s.tab).await, None, "just a message");
    s.admin.send(s.general, "Morning @bea", None).await;
    assert!(sound(&mut s.tab).await.is_some(), "a mention");
    s.bea.send(s.general, "Note to self, @bea", None).await;
    assert_eq!(sound(&mut s.tab).await, None, "her own message");

    let root = last_message_id(&s.bea.page(&format!("/c/{}", s.general)).await);
    s.admin.send(s.general, "A reply", Some(root)).await;
    assert_eq!(sound(&mut s.tab).await, None, "a reply isn't chosen");
    choose(&s.bea, &every).await;
    s.admin.send(s.general, "Another reply", Some(root)).await;
    assert!(sound(&mut s.tab).await.is_some(), "a reply in her thread");
    s.admin.send(s.general, "Good night", None).await;
    assert_eq!(sound(&mut s.tab).await, None, "it doesn't notify either");
}

#[tokio::test]
async fn what_silences_notifications_silences_sounds() {
    let mut s = setup().await;
    let on = [("enabled", "on"), ("messages", "every"), ("sound", "knock")];
    choose(&s.bea, &on).await;

    s.admin.send(s.general, "@channel lunch", None).await;
    assert!(sound(&mut s.tab).await.is_some());
    s.bea.post(&format!("/c/{}/mute", s.general), &[]).await;
    s.admin.send(s.general, "@channel dinner", None).await;
    assert_eq!(sound(&mut s.tab).await, None, "a muted channel");

    let pause = "/settings/notifications/pause";
    s.bea.post(pause, &[("duration", "1h")]).await;
    s.admin.send(s.direct, "Are you there?", None).await;
    assert_eq!(sound(&mut s.tab).await, None, "a pause");
    s.bea.post(pause, &[("duration", "resume")]).await;
    s.admin.send(s.direct, "Welcome back", None).await;
    assert!(sound(&mut s.tab).await.is_some());
}

#[tokio::test]
async fn the_conversation_being_read_stays_silent_everywhere() {
    let mut s = setup().await;
    let on = [
        ("enabled", "on"),
        ("messages", "direct"),
        ("sound", "chime"),
    ];
    choose(&s.bea, &on).await;

    // Reading it in one tab keeps the other tab quiet too.
    let mut reading = open_tab(&s.bea, Some(s.direct), true).await;
    s.admin.send(s.direct, "You can see this", None).await;
    assert_eq!(sound(&mut s.tab).await, None);
    assert_eq!(sound(&mut reading).await, None);
    // Other conversations still sound, in every tab: they agree on one.
    s.admin.send(s.general, "Over here, @bea", None).await;
    assert!(sound(&mut s.tab).await.is_some());
    assert!(sound(&mut reading).await.is_some());

    // On screen but not in use, as beside another window.
    reading
        .send(&json!({ "type": "focus", "focused": false }))
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    s.admin.send(s.direct, "You might miss this", None).await;
    assert!(sound(&mut s.tab).await.is_some());

    // A closed tab reads nothing.
    reading
        .send(&json!({ "type": "focus", "focused": true }))
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(reading);
    tokio::time::sleep(Duration::from_millis(200)).await;
    s.admin.send(s.direct, "Gone?", None).await;
    assert!(sound(&mut s.tab).await.is_some());
}

#[tokio::test]
async fn a_channel_can_notify_about_every_new_message() {
    let mut s = setup().await;
    let on = [("enabled", "on"), ("messages", "every"), ("sound", "knock")];
    choose(&s.bea, &on).await;
    let hears = format!("/c/{}/hears", s.general);
    let settings = format!("/c/{}/settings", s.general);

    let answer = s.bea.post(&hears, &[("hears", "loud")]).await;
    assert_eq!(answer.status(), StatusCode::BAD_REQUEST);
    assert!(
        s.bea
            .page(&settings)
            .await
            .contains(r#"name="hears" value="mentions" checked"#)
    );

    s.bea.post(&hears, &[("hears", "every")]).await;
    assert!(
        s.bea
            .page(&settings)
            .await
            .contains(r#"name="hears" value="every" checked"#)
    );
    s.admin.send(s.general, "Disk almost full", None).await;
    assert!(sound(&mut s.tab).await.is_some(), "just a message");
    let root = last_message_id(&s.admin.page(&format!("/c/{}", s.general)).await);
    s.admin.send(s.general, "Fixed", Some(root)).await;
    assert_eq!(sound(&mut s.tab).await, None, "a thread she isn't in");
    s.bea.send(s.general, "Thanks", None).await;
    assert_eq!(sound(&mut s.tab).await, None, "her own message");

    // Muting wins, and unmuting brings the choice back.
    s.bea.post(&format!("/c/{}/mute", s.general), &[]).await;
    s.admin.send(s.general, "Full again", None).await;
    assert_eq!(sound(&mut s.tab).await, None, "a muted channel");
    s.bea.post(&format!("/c/{}/mute", s.general), &[]).await;
    s.admin.send(s.general, "And again", None).await;
    assert!(sound(&mut s.tab).await.is_some());

    // A channel she can't read stays out of reach.
    let secret = location(
        &s.admin
            .post("/channels", &[("name", "secret"), ("private", "on")])
            .await,
    );
    let answer = s
        .bea
        .post(&format!("{secret}/hears"), &[("hears", "every")])
        .await;
    assert_eq!(answer.status(), StatusCode::NOT_FOUND);
}
