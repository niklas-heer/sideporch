//! What's new: who is pointed to it, and what it shows to whom.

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

use common::{admin, invite, start};

const POINTER: &str = "New in Sideporch";

#[tokio::test]
async fn whats_new_points_people_there_once() {
    let server = start().await;
    let ada = admin(&server).await;
    let bea = invite(&server, &ada, "Bea", "bea").await;

    // Someone new has nothing to catch up on.
    assert!(!bea.page("/home").await.contains(POINTER));

    // Someone who was here before the release has.
    let conn = rusqlite::Connection::open(server.data_dir().join("sideporch.db")).unwrap();
    conn.execute("UPDATE users SET created_at = 1", []).unwrap();
    assert!(bea.page("/home").await.contains(POINTER));
    let page = bea.page("/whats-new").await;
    assert!(page.contains("Sideporch 0.8.0"), "{page}");
    assert!(page.contains("<strong>Reply with a quote.</strong>"));
    assert!(!page.contains(POINTER), "looking at it is enough");
    assert!(!bea.page("/home").await.contains(POINTER));
    assert!(
        ada.page("/home").await.contains(POINTER),
        "each person has their own"
    );

    // What concerns the server is for its admins.
    for heading in ["For admins", "Before you upgrade", "Security</h3>"] {
        assert!(!page.contains(heading), "{heading}");
        assert!(ada.page("/whats-new").await.contains(heading), "{heading}");
    }
}

#[tokio::test]
async fn whats_new_needs_a_sign_in() {
    let server = start().await;
    let ada = admin(&server).await;
    let answer = ada.client.get(ada.url("/whats-new")).send().await.unwrap();
    assert!(answer.status().is_redirection());
}
