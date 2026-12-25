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

use common::{Browser, admin, between, home_channel, invite, location, setup_path, start};
use reqwest::StatusCode;

#[tokio::test]
async fn the_first_visitor_creates_the_admin_account() {
    let server = start().await;
    let visitor = Browser::anonymous(&server);

    assert_eq!(location(&visitor.get("/").await), "/setup");
    let page = visitor.page("/setup").await;
    assert!(page.contains("The first person to open this page becomes the admin"));
    assert_eq!(
        visitor.get("/setup/not-the-token").await.status(),
        StatusCode::NOT_FOUND
    );

    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let page = admin.page(&format!("/c/{general}")).await;
    assert!(page.contains("This is the start of #general."));

    // Setup works once; afterwards new people need an invite.
    assert_eq!(location(&visitor.get(&setup_path(&server)).await), "/login");
    let late = visitor
        .post(
            "/setup",
            &[
                ("display_name", "Mallory"),
                ("username", "mallory"),
                ("password", "too late now"),
            ],
        )
        .await;
    assert_eq!(late.status(), StatusCode::NOT_FOUND);
    assert_eq!(location(&visitor.get("/").await), "/login");
}

#[tokio::test]
async fn signing_in_and_out() {
    let server = start().await;
    admin(&server).await;
    let mut browser = Browser::anonymous(&server);

    let wrong = browser
        .submit("/login", &[("username", "ada"), ("password", "nope")])
        .await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    assert!(wrong.text().await.unwrap().contains("don't match"));
    assert_eq!(location(&browser.get("/home").await), "/login?next=/home");

    let right = browser
        .submit(
            "/login",
            &[("username", "ADA"), ("password", "correct horse")],
        )
        .await;
    assert_eq!(right.status(), StatusCode::SEE_OTHER);
    assert!(browser.page("/home").await.contains("general"));

    browser.submit("/logout", &[]).await;
    assert_eq!(location(&browser.get("/home").await), "/login?next=/home");
}

#[tokio::test]
async fn invited_people_join_and_talk_in_channels() {
    let server = start().await;
    let admin = admin(&server).await;
    let bea = invite(&server, &admin, "Bea", "bea").await;
    let general = home_channel(&bea).await;

    let response = bea
        .post(
            &format!("/c/{general}/messages"),
            &[("body", "Hi **everyone** <script>alert(1)</script>")],
        )
        .await;
    assert_eq!(location(&response), format!("/c/{general}"));

    let page = admin.page(&format!("/c/{general}")).await;
    assert!(page.contains("Hi <strong>everyone</strong> &lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(!page.contains("<script>alert(1)"));

    // Only admins manage invites.
    assert_eq!(
        bea.post("/invites", &[]).await.status(),
        StatusCode::FORBIDDEN
    );

    // Usernames are unique, ignoring case.
    let mut newcomer = Browser::anonymous(&server);
    admin.post("/invites", &[]).await;
    let people = admin.page("/people").await;
    let token = between(&people, "/join/", "<");
    let duplicate = newcomer
        .submit(
            &format!("/join/{token}"),
            &[
                ("display_name", "Other Bea"),
                ("username", "BEA"),
                ("password", "a long password"),
            ],
        )
        .await;
    assert_eq!(duplicate.status(), StatusCode::BAD_REQUEST);
    assert!(
        duplicate
            .text()
            .await
            .unwrap()
            .contains("That username is taken")
    );
}

#[tokio::test]
async fn revoked_invites_stop_working() {
    let server = start().await;
    let admin = admin(&server).await;
    admin.post("/invites", &[]).await;
    let token = between(&admin.page("/people").await, "/join/", "<").to_owned();

    admin.post(&format!("/invites/{token}/revoke"), &[]).await;

    let visitor = Browser::anonymous(&server);
    let response = visitor.get(&format!("/join/{token}")).await;
    assert_eq!(response.status(), StatusCode::GONE);
    assert!(
        response
            .text()
            .await
            .unwrap()
            .contains("expired or was revoked")
    );
}

#[tokio::test]
async fn channels_can_be_created_and_named_safely() {
    let server = start().await;
    let admin = admin(&server).await;

    let created = admin.post("/channels", &[("name", "#Garden Club")]).await;
    assert_eq!(created.status(), StatusCode::SEE_OTHER);
    let page = admin.page(&location(&created)).await;
    assert!(page.contains("This is the start of #garden-club."));

    let duplicate = admin.post("/channels", &[("name", "garden-club")]).await;
    assert_eq!(duplicate.status(), StatusCode::BAD_REQUEST);
    let invalid = admin.post("/channels", &[("name", "no/slashes")]).await;
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn threads_collect_replies_under_one_root() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;

    assert_eq!(
        admin.send(general, "Who's bringing snacks?", None).await,
        StatusCode::NO_CONTENT
    );
    let page = admin.page(&format!("/c/{general}")).await;
    let root: i64 = between(&page, r#"data-message-id=""#, "\"")
        .parse()
        .unwrap();

    assert_eq!(
        admin.send(general, "I will", Some(root)).await,
        StatusCode::NO_CONTENT
    );
    let thread = admin.page(&format!("/c/{general}/t/{root}")).await;
    let reply: i64 = between(
        between(&thread, r#"id="replies""#, "</ol>"),
        r#"data-message-id=""#,
        "\"",
    )
    .parse()
    .unwrap();
    // Replying to a reply stays in the same thread.
    assert_eq!(
        admin.send(general, "Me too", Some(reply)).await,
        StatusCode::NO_CONTENT
    );

    let thread = admin.page(&format!("/c/{general}/t/{root}")).await;
    let replies = between(&thread, r#"id="replies""#, "</ol>");
    assert!(replies.contains("I will") && replies.contains("Me too"));
    assert!(thread.contains("2 replies"));

    let channel = admin.page(&format!("/c/{general}")).await;
    let messages = between(&channel, r#"id="messages""#, "</ol>");
    assert!(messages.contains("2 replies"));
    assert!(
        !messages.contains("Me too"),
        "replies stay out of the channel"
    );

    // Without JavaScript, replying returns to the thread.
    let response = admin
        .post(
            &format!("/c/{general}/messages"),
            &[("body", "no js"), ("parent_id", &root.to_string())],
        )
        .await;
    assert_eq!(location(&response), format!("/c/{general}/t/{root}"));
}

#[tokio::test]
async fn direct_messages_are_private_to_their_members() {
    let server = start().await;
    let admin = admin(&server).await;
    let bea = invite(&server, &admin, "Bea", "bea").await;
    let cat = invite(&server, &admin, "Cat", "cat").await;
    let bea_id = bea.user_id().await;

    let opened = admin.get(&format!("/dm/{bea_id}")).await;
    let dm = location(&opened);
    let dm_id: i64 = dm.trim_start_matches("/c/").parse().unwrap();
    assert_eq!(
        admin.send(dm_id, "Just between us", None).await,
        StatusCode::NO_CONTENT
    );

    // Opening the conversation again reuses it, from either side.
    assert_eq!(location(&admin.get(&format!("/dm/{bea_id}")).await), dm);
    let admin_id = admin.user_id().await;
    assert_eq!(location(&bea.get(&format!("/dm/{admin_id}")).await), dm);

    // The recipient sees the conversation, marked unread, in the sidebar.
    let sidebar = bea.page("/home").await;
    let link = between(&sidebar, &format!(r#"data-channel-link="{dm_id}""#), ">");
    assert!(link.contains("data-unread"));

    assert!(bea.page(&dm).await.contains("Just between us"));
    let sidebar = bea.page("/home").await;
    let link = between(&sidebar, &format!(r#"data-channel-link="{dm_id}""#), ">");
    assert!(!link.contains("data-unread"), "reading clears the marker");

    assert_eq!(cat.get(&dm).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        cat.send(dm_id, "let me in", None).await,
        StatusCode::NOT_FOUND
    );
    assert!(!cat.page("/home").await.contains("Ada Admin"));
}

#[tokio::test]
async fn live_updates_reach_the_right_people() {
    let server = start().await;
    let admin = admin(&server).await;
    let bea = invite(&server, &admin, "Bea", "bea").await;
    let cat = invite(&server, &admin, "Cat", "cat").await;
    let general = home_channel(&admin).await;
    // Bea looks at #general; Cat is on another page.
    let mut bea_live = bea.live_in(general).await;
    let mut cat_live = cat.live().await;

    assert_eq!(
        admin.send(general, "Porch party at 6", None).await,
        StatusCode::NO_CONTENT
    );
    let event = bea_live
        .next_event(Duration::from_secs(5))
        .await
        .expect("event");
    assert_eq!(event["type"], "message");
    assert_eq!(event["channel_id"], general);
    assert!(event["html"].as_str().unwrap().contains("Porch party at 6"));
    // Elsewhere, a short notice marks the channel unread, once.
    let notice = cat_live
        .next_event(Duration::from_secs(5))
        .await
        .expect("notice");
    assert_eq!(notice["type"], "message");
    assert_eq!(notice["channel_id"], general);
    assert!(notice.get("html").is_none());
    admin.send(general, "Bring snacks", None).await;
    assert!(bea_live.next_event(Duration::from_secs(5)).await.is_some());
    assert!(
        cat_live
            .next_event(Duration::from_millis(300))
            .await
            .is_none()
    );
    // Mentions always come through.
    admin.send(general, "@cat you too", None).await;
    let mention = cat_live
        .next_event(Duration::from_secs(5))
        .await
        .expect("mention");
    assert_eq!(mention["activity"][0], cat.user_id().await);
    assert!(bea_live.next_event(Duration::from_secs(5)).await.is_some());

    let bea_id = bea.user_id().await;
    let dm: i64 = location(&admin.get(&format!("/dm/{bea_id}")).await)
        .trim_start_matches("/c/")
        .parse()
        .unwrap();
    let mut bea_live = bea.live_in(dm).await;
    assert_eq!(admin.send(dm, "psst", None).await, StatusCode::NO_CONTENT);
    let event = bea_live
        .next_event(Duration::from_secs(5))
        .await
        .expect("dm event");
    assert!(event["html"].as_str().unwrap().contains("psst"));
    assert!(
        cat_live
            .next_event(Duration::from_millis(300))
            .await
            .is_none()
    );

    // Thread replies carry the parent's new reply count.
    let root = event["id"].as_i64().unwrap();
    assert_eq!(
        bea.send(dm, "tell me more", Some(root)).await,
        StatusCode::NO_CONTENT
    );
    let reply = bea_live
        .next_event(Duration::from_secs(5))
        .await
        .expect("reply event");
    assert_eq!(reply["parent_id"], root);
    assert_eq!(reply["reply_count"], 1);
}

#[tokio::test]
async fn cross_site_form_posts_are_rejected() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;

    let forged = admin
        .client
        .post(admin.url(&format!("/c/{general}/messages")))
        .header("cookie", &admin.cookie)
        .header("origin", "https://evil.example")
        .form(&[("body", "forged")])
        .send()
        .await
        .unwrap();
    assert_eq!(forged.status(), StatusCode::FORBIDDEN);

    let same_site = admin
        .client
        .post(admin.url(&format!("/c/{general}/messages")))
        .header("cookie", &admin.cookie)
        .header("origin", &admin.base)
        .form(&[("body", "legit")])
        .send()
        .await
        .unwrap();
    assert_eq!(same_site.status(), StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn pages_ship_their_assets_and_security_headers() {
    let server = start().await;
    let visitor = Browser::anonymous(&server);

    let login = visitor.get("/login").await;
    let csp = login.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(csp.contains("script-src 'self'"));
    let html = login.text().await.unwrap();
    let css_path = format!("/assets/app.css{}", between(&html, "/assets/app.css", "\""));

    let css = visitor.get(&css_path).await;
    assert_eq!(css.headers()["content-type"], "text/css; charset=utf-8");
    let css = css.text().await.unwrap();
    assert!(css.contains("Atkinson Hyperlegible Next"));
    assert!(css.contains(".bg-floor"));
    for path in [
        "/assets/app.js",
        "/assets/logo.svg",
        "/assets/fonts/normal-latin.woff2",
        "/manifest.webmanifest",
    ] {
        assert_eq!(visitor.get(path).await.status(), StatusCode::OK, "{path}");
    }
}

#[tokio::test]
async fn a_required_setup_link_is_kept_private_and_removed_after_use() {
    let data = tempfile::tempdir().unwrap();
    let app = sideporch::Sideporch::open(sideporch::Config {
        data_dir: data.path().to_owned(),
        public_url: None,
        require_setup_link: true,
        setup_code: None,
        gif_api_base: None,
        allow_insecure_push: true,
        allow_private_link_previews: false,
        model_base_url: None,
        update_check: false,
        update_source: None,
        allow_private_federation: false,
        automation_public_key: None,
        client_ip_header: None,
        cloudflare_access_team: None,
        cloudflare_access_aud: None,
        cloudflare_access_required: false,
        cloudflare_access_certs_url: None,
    })
    .await
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let file = app
        .save_setup_link(&base)
        .unwrap()
        .expect("a fresh server has a setup link");
    let link = std::fs::read_to_string(&file).unwrap();
    assert_eq!(link.trim(), format!("{base}{}", app.setup_path().unwrap()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    let router = app.router();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    // Without the link there is no way in: the setup page asks for it.
    let front = client.get(format!("{base}/")).send().await.unwrap();
    assert_eq!(front.headers()["location"], "/setup");
    let open = client.get(format!("{base}/setup")).send().await.unwrap();
    assert!(open.text().await.unwrap().contains("sideporch setup-link"));
    let guess = client
        .post(format!("{base}/setup"))
        .form(&[
            ("display_name", "Mallory"),
            ("username", "mallory"),
            ("password", "correct horse"),
            ("setup_code", "a-guess"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(guess.status(), StatusCode::FORBIDDEN);
    let response = client
        .post(link.trim())
        .form(&[
            ("display_name", "Ada"),
            ("username", "ada"),
            ("password", "correct horse"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert!(!file.exists(), "a used link is deleted");
    assert!(app.setup_is_secret() || app.setup_path().is_none());
    assert!(app.save_setup_link(&base).unwrap().is_none());
}

#[tokio::test]
async fn a_chosen_setup_code_guards_setup_without_a_link() {
    let code = "porch-light-0123456789";
    let server = common::start_with(|config| {
        config.setup_code = Some(code.to_owned());
        config.client_ip_header = Some("x-forwarded-for".to_owned());
    })
    .await;
    assert!(
        !server.data_dir().join("setup-link").exists(),
        "a chosen code stays wherever the operator keeps it"
    );
    let visitor = Browser::anonymous(&server).at_address("203.0.113.7");
    assert_eq!(location(&visitor.get("/").await), "/setup");
    let page = visitor.page("/setup").await;
    assert!(page.contains("SIDEPORCH_SETUP_CODE"));
    assert!(!page.contains("The first person to open this page becomes the admin"));
    // A chosen code is never a link, so it stays out of browser history.
    assert_eq!(
        visitor.get(&format!("/setup/{code}")).await.status(),
        StatusCode::NOT_FOUND
    );

    let account = |setup_code: &'static str| {
        [
            ("display_name", "Ada Admin"),
            ("username", "ada"),
            ("password", "correct horse"),
            ("setup_code", setup_code),
        ]
    };
    let wrong = visitor.post("/setup", &account("not-the-code")).await;
    assert_eq!(wrong.status(), StatusCode::FORBIDDEN);
    assert!(
        wrong
            .text()
            .await
            .unwrap()
            .contains("That isn't the setup code.")
    );

    // A right code with a bad account keeps the code in the form.
    let short = visitor
        .post(
            "/setup",
            &[
                ("display_name", "Ada Admin"),
                ("username", "ada"),
                ("password", "short"),
                ("setup_code", code),
            ],
        )
        .await;
    assert_eq!(short.status(), StatusCode::BAD_REQUEST);
    assert!(short.text().await.unwrap().contains(code));

    // Guessing from one address stops after a few tries, even with the
    // right code; others can still finish setup.
    for _ in 0..9 {
        visitor.post("/setup", &account("still-wrong")).await;
    }
    let paused = visitor.post("/setup", &account(code)).await;
    assert_eq!(paused.status(), StatusCode::TOO_MANY_REQUESTS);

    let mut owner = Browser::anonymous(&server).at_address("198.51.100.4");
    let claimed = owner.submit("/setup", &account(code)).await;
    assert_eq!(claimed.status(), StatusCode::SEE_OTHER);
    assert!(home_channel(&owner).await > 0, "the owner is signed in");
    assert_eq!(location(&visitor.get("/setup").await), "/login");
    assert_eq!(
        visitor.post("/setup", &account(code)).await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn a_short_setup_code_is_refused_at_start() {
    let data = tempfile::tempdir().unwrap();
    let opened = sideporch::Sideporch::open(sideporch::Config {
        setup_code: Some("password".to_owned()),
        ..common::config(data.path())
    })
    .await;
    let error = opened
        .err()
        .expect("a guessable code is refused")
        .to_string();
    assert!(error.contains("at least 16 characters"), "{error}");
}

#[tokio::test]
async fn messages_are_github_flavored_markdown_with_diagrams() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    let body = "## Plan\n- [x] **ship** it\n- [ ] ~~wait~~\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\n```mermaid\ngraph LR\n  A-->B\n```";
    admin.send(general, body, None).await;
    let page = admin.page(&format!("/c/{general}")).await;
    assert!(page.contains("<h2>Plan</h2>"), "{page}");
    assert!(page.contains("<strong>ship</strong>"));
    assert!(page.contains("<del>wait</del>"));
    assert!(page.contains("<td>2</td>"));
    assert!(page.contains("<pre class=\"mermaid\">graph LR\n  A--&gt;B</pre>"));

    // The diagram library is served compressed, only when a page asks.
    let script = admin.get("/assets/mermaid.js?v=12.0.0").await;
    assert_eq!(script.status(), StatusCode::OK);
    assert_eq!(script.headers()["content-encoding"], "gzip");
}

/// A message list as one line: `[label]` for a day divider, `m` for a
/// message and `m.` for one that shares the header of the message above.
fn outline(list: &str) -> String {
    let mut parts = Vec::new();
    let mut rest = list;
    while let Some(at) = rest.find("<li ") {
        rest = &rest[at..];
        let tag = &rest[..rest.find('>').unwrap()];
        if tag.contains("data-day=") {
            parts.push(format!("[{}]", between(rest, "data-day-label>", "<")));
        } else if tag.contains("data-message-id=") {
            parts.push(
                if tag.contains(" data-compact") {
                    "m."
                } else {
                    "m"
                }
                .to_owned(),
            );
        }
        rest = &rest[tag.len()..];
    }
    parts.join(" ")
}

/// The days the dividers in a message list stand for.
fn divider_days(list: &str) -> Vec<&str> {
    list.split(r#"data-day=""#)
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap())
        .collect()
}

#[tokio::test]
async fn days_are_divided_in_the_viewers_time_zone() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    for body in [
        "last week",
        "late last night",
        "at midnight",
        "a moment later",
    ] {
        assert_eq!(
            admin.send(general, body, None).await,
            StatusCode::NO_CONTENT
        );
    }

    // Kiritimati is 14 hours ahead of UTC, so its midnight is 10:00 UTC:
    // one day for UTC, two for someone there.
    let zone = jiff::tz::TimeZone::get("Pacific/Kiritimati").unwrap();
    let today = jiff::Timestamp::now().to_zoned(zone.clone()).date();
    let midnight = today
        .at(0, 0, 0, 0)
        .to_zoned(zone)
        .unwrap()
        .timestamp()
        .as_millisecond();
    let hour = 3_600_000;
    {
        let conn = rusqlite::Connection::open(server.data_dir().join("sideporch.db")).unwrap();
        let ids: Vec<i64> = conn
            .prepare("SELECT id FROM messages WHERE channel_id = ?1 ORDER BY id")
            .unwrap()
            .query_map([general], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let times = [
            midnight - 6 * 24 * hour - 12 * hour,
            midnight - 60_000,
            midnight,
            midnight + 1,
        ];
        for (id, at) in ids.iter().zip(times) {
            conn.execute(
                "UPDATE messages SET created_at = ?1 WHERE id = ?2",
                [at, *id],
            )
            .unwrap();
        }
    }
    let path = format!("/c/{general}");
    let list = |page: &str| between(page, r#"id="messages""#, "</ol>").to_owned();

    // Until a browser reports its time zone, days are UTC's: the last
    // three messages share a day and a header.
    let page = admin.page(&path).await;
    let utc = outline(&list(&page));
    assert!(utc.ends_with("] m m. m."), "{utc}");
    assert_eq!(divider_days(&list(&page)).len(), 2, "{utc}");
    // app.js copies this when a message arriving live starts a new day.
    assert!(page.contains(r#"<template id="day-divider">"#));

    let mut live = admin.live().await;
    live.send(&serde_json::json!({ "type": "timezone", "name": "Pacific/Kiritimati" }))
        .await;
    let page = admin
        .wait_for(&path, &format!(r#"data-day="{today}""#))
        .await;
    let there = outline(&list(&page));
    // Midnight starts a new day, and a new header, a minute after the
    // same person's last message.
    assert!(there.ends_with(" m [Yesterday] m [Today] m m."), "{there}");
    assert!(!there.starts_with("[Today]") && !there.starts_with("[Yesterday]"));
    let week_ago = today.checked_sub(jiff::Span::new().days(7)).unwrap();
    let yesterday = today.yesterday().unwrap();
    assert_eq!(
        divider_days(&list(&page)),
        [
            week_ago.to_string(),
            yesterday.to_string(),
            today.to_string()
        ]
    );

    // A thread says which day it began, and where its replies reach a new one.
    let root = common::last_message_id(&page) - 2;
    for body in ["a reply today", "and another"] {
        assert_eq!(
            admin.send(general, body, Some(root)).await,
            StatusCode::NO_CONTENT
        );
    }
    let page = admin.page(&format!("/c/{general}/t/{root}")).await;
    let thread = between(&page, r#"aria-label="Thread""#, "</aside>");
    assert_eq!(outline(thread), "[Yesterday] m [Today] m m.");
}

#[tokio::test]
async fn pages_and_scripts_are_compressed_for_browsers_that_ask() {
    let server = start().await;
    let ada = admin(&server).await;
    let channel = home_channel(&ada).await;
    for path in [
        &format!("/c/{channel}"),
        "/assets/app.js",
        "/assets/app.css",
    ] {
        let plain = ada.get(path).await;
        assert!(!plain.headers().contains_key("content-encoding"), "{path}");
        assert_eq!(plain.headers()["vary"], "accept-encoding", "{path}");
        let plain = plain.bytes().await.unwrap();
        let packed = ada
            .request(reqwest::Method::GET, path, &[("accept-encoding", "gzip")])
            .await;
        assert_eq!(packed.headers()["content-encoding"], "gzip", "{path}");
        let packed = packed.bytes().await.unwrap();
        assert!(packed.len() * 2 < plain.len(), "{path}");
        let mut unpacked = Vec::new();
        std::io::Read::read_to_end(
            &mut flate2::read::GzDecoder::new(&packed[..]),
            &mut unpacked,
        )
        .unwrap();
        if path.starts_with("/assets") {
            assert_eq!(unpacked, plain, "{path}");
        }
    }
}
