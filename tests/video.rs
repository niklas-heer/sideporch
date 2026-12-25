//! Videos in messages: which files count as one, how they are served to
//! players, and what happens to those from before Sideporch knew videos.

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

use common::{Browser, admin, between, home_channel, invite, start, start_in};
use reqwest::{Method, StatusCode};

const MP4: &[u8] = include_bytes!("fixtures/video/tiny.mp4");
const MOV: &[u8] = include_bytes!("fixtures/video/tiny.mov");
const WEBM: &[u8] = include_bytes!("fixtures/video/tiny.webm");

/// The part of the page that plays the video called `name`.
fn player<'a>(page: &'a str, name: &str) -> &'a str {
    page.split("<figure data-video")
        .skip(1)
        .map(|rest| rest.split("</figure>").next().unwrap())
        .find(|figure| figure.contains(&format!(r#"aria-label="{name}""#)))
        .unwrap_or_else(|| panic!("no player for {name}"))
}

fn address(player: &str) -> String {
    between(player, r#"<video src=""#, "#t=").to_owned()
}

fn header<'a>(response: &'a reqwest::Response, name: &str) -> &'a str {
    response
        .headers()
        .get(name)
        .map_or("", |value| value.to_str().unwrap())
}

#[tokio::test]
async fn videos_play_in_the_conversation() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    admin
        .upload(
            general,
            "From the garden",
            &[
                // Phones and browsers name and label files as they like.
                ("clip.bin", MP4),
                ("phone.mov", MOV),
                ("screen.webm", WEBM),
                ("fake.mp4", b"<script>alert(1)</script>"),
            ],
        )
        .await;

    let page = admin.page(&format!("/c/{general}")).await;
    assert_eq!(page.matches("<figure data-video").count(), 3);
    for (name, mime, data) in [
        ("clip.bin", "video/mp4", MP4),
        ("phone.mov", "video/quicktime", MOV),
        ("screen.webm", "video/webm", WEBM),
    ] {
        let player = player(&page, name);
        assert!(player.contains(r#"controls preload="metadata" playsinline"#));
        assert!(!player.contains("autoplay"));
        assert!(player.contains("aspect-ratio: 64 / 48"), "{player}");
        assert!(player.contains(&format!(r#"download="{name}""#)));

        let response = admin.get(&address(player)).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(header(&response, "content-type"), mime);
        assert_eq!(header(&response, "accept-ranges"), "bytes");
        assert_eq!(header(&response, "content-length"), data.len().to_string());
        assert!(header(&response, "content-disposition").starts_with("inline"));
        assert!(header(&response, "content-security-policy").starts_with("sandbox"));
        assert_eq!(response.bytes().await.unwrap().as_ref(), data);
    }

    let fake = between(&page, r#"download="fake.mp4""#, "</a>");
    assert!(fake.contains("fake.mp4"));
    let id: i64 = address(player(&page, "screen.webm"))
        .rsplit('/')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let fake = admin.get(&format!("/files/{}", id + 1)).await;
    assert_eq!(header(&fake, "content-type"), "application/octet-stream");
    assert!(header(&fake, "content-disposition").starts_with("attachment"));

    // A thread shows them too.
    let message = common::last_message_id(&page);
    let thread = admin.page(&format!("/c/{general}/t/{message}")).await;
    assert!(thread.contains("<figure data-video"));
    assert!(admin.page("/search?q=has:video").await.contains("From the"));
    assert!(!admin.page("/search?q=has:image").await.contains("From the"));
}

#[tokio::test]
async fn players_get_the_part_they_ask_for() {
    let server = start().await;
    let admin = admin(&server).await;
    let bea = invite(&server, &admin, "Bea", "bea").await;
    let bea_id = bea.user_id().await;
    let direct: i64 = common::location(&admin.get(&format!("/dm/{bea_id}")).await)
        .trim_start_matches("/c/")
        .parse()
        .unwrap();
    admin.upload(direct, "", &[("clip.mp4", MP4)]).await;
    let page = bea.page(&format!("/c/{direct}")).await;
    let path = address(player(&page, "clip.mp4"));
    let size = MP4.len();
    let part = async |headers: &[(&'static str, &str)]| {
        let response = bea.request(Method::GET, &path, headers).await;
        (
            response.status().as_u16(),
            header(&response, "content-range").to_owned(),
            header(&response, "content-length").to_owned(),
            response.bytes().await.unwrap(),
        )
    };

    // Safari starts with the first two bytes.
    let (status, range, length, data) = part(&[("range", "bytes=0-1")]).await;
    assert_eq!((status, length.as_str()), (206, "2"));
    assert_eq!(range, format!("bytes 0-1/{size}"));
    assert_eq!(data.as_ref(), &MP4[..2]);
    let (status, range, _, data) = part(&[("range", "bytes=1000-")]).await;
    assert_eq!(status, 206);
    assert_eq!(range, format!("bytes 1000-{}/{size}", size - 1));
    assert_eq!(data.as_ref(), &MP4[1000..]);
    let (status, _, _, data) = part(&[("range", "bytes=-10")]).await;
    assert_eq!(status, 206);
    assert_eq!(data.as_ref(), &MP4[size - 10..]);
    let (status, range, _, data) = part(&[("range", "bytes=999999-")]).await;
    assert_eq!((status, data.len()), (416, 0));
    assert_eq!(range, format!("bytes */{size}"));

    // A part only continues the same file.
    let whole = bea.request(Method::HEAD, &path, &[]).await;
    assert_eq!(whole.status(), StatusCode::OK);
    assert_eq!(header(&whole, "content-length"), size.to_string());
    assert_eq!(header(&whole, "accept-ranges"), "bytes");
    let etag = header(&whole, "etag").to_owned();
    assert!(whole.bytes().await.unwrap().is_empty());
    let (status, ..) = part(&[("range", "bytes=0-1"), ("if-range", &etag)]).await;
    assert_eq!(status, 206);
    let (status, _, _, data) = part(&[("range", "bytes=0-1"), ("if-range", "\"other\"")]).await;
    assert_eq!((status, data.len()), (200, size));
    let (status, _, _, data) = part(&[("if-none-match", &etag)]).await;
    assert_eq!((status, data.len()), (304, 0));

    // Only people in the conversation get any of it.
    let cat = invite(&server, &admin, "Cat", "cat").await;
    for client in [&cat, &Browser::anonymous(&server)] {
        for method in [Method::GET, Method::HEAD] {
            let response = client
                .request(method, &path, &[("range", "bytes=0-1")])
                .await;
            assert_ne!(response.status(), StatusCode::PARTIAL_CONTENT);
            assert_ne!(response.status(), StatusCode::OK);
        }
    }
}

/// Before videos were recognised, uploads were stored as unknown files, and
/// files from connected servers with whatever type those claimed.
#[tokio::test]
async fn older_videos_start_playing() {
    let server = start().await;
    let admin = admin(&server).await;
    let general = home_channel(&admin).await;
    admin
        .upload(
            general,
            "Old ones",
            &[
                ("old.webm", WEBM),
                ("claimed.mp4", b"not a video"),
                ("notes.txt", b"beans"),
            ],
        )
        .await;
    let old = tempfile::tempdir().unwrap();
    let copy = rusqlite::Connection::open(server.data_dir().join("sideporch.db")).unwrap();
    copy.execute(
        "VACUUM INTO ?1",
        [old.path().join("sideporch.db").to_str().unwrap()],
    )
    .unwrap();
    copy_folder(&server.data_dir().join("files"), &old.path().join("files"));
    std::fs::copy(
        server.data_dir().join("secret.key"),
        old.path().join("secret.key"),
    )
    .unwrap();
    let conn = rusqlite::Connection::open(old.path().join("sideporch.db")).unwrap();
    conn.execute_batch(
        "UPDATE files SET mime = 'application/octet-stream', width = NULL, height = NULL;
         UPDATE files SET mime = 'video/mp4' WHERE name = 'claimed.mp4';
         DELETE FROM settings WHERE key = 'files.video_scan';",
    )
    .unwrap();
    drop(conn);

    let old = start_in(old, |_| {}).await;
    let same_admin = Browser {
        base: old.base.clone(),
        ..admin
    };
    let page = same_admin
        .wait_for(&format!("/c/{general}"), "aspect-ratio: 64 / 48")
        .await;
    assert_eq!(page.matches("<figure data-video").count(), 1);
    let response = same_admin.get(&address(player(&page, "old.webm"))).await;
    assert_eq!(header(&response, "content-type"), "video/webm");
}

fn copy_folder(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}
