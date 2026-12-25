//! What an admin should look at: settings that quietly break something
//! while they are missing, a failed backup, a disk that fills up.

use rusqlite::Connection;

use crate::{AppState, backup, error::AppResult, system::Snapshot};

/// Free space below which Sideporch warns: room for a backup and for the
/// database to grow for a while.
const LOW_DISK: u64 = 1024 * 1024 * 1024;

const SERVER_OPTIONS: &str =
    "https://sideporch.app/docs/get-started/run-on-a-server/#put-it-behind-https";

/// One thing to look at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub title: &'static str,
    pub detail: String,
    /// Where to change it: a page here, or the docs.
    pub link: (&'static str, &'static str),
}

/// Everything worth a look right now, the most pressing first.
pub async fn findings(state: &AppState, snapshot: &Snapshot) -> AppResult<Vec<Finding>> {
    let (scheduled, status) = state
        .db
        .call(|conn| {
            Ok((
                backup::Settings::load(conn)?.every_hours > 0,
                backup::Status::load(conn)?,
            ))
        })
        .await?;
    let mut findings = Vec::new();
    if let Some(error) = status.error {
        findings.push(Finding {
            title: "The last backup failed",
            detail: error,
            link: ("/admin/backups", "Backups"),
        });
    } else if !scheduled {
        findings.push(Finding {
            title: "Nothing is backed up",
            detail: "If this machine breaks, every message and file is gone.".to_owned(),
            link: ("/admin/backups", "Turn on backups"),
        });
    }
    if let Some(free) = snapshot.disk_free.filter(|free| *free < LOW_DISK) {
        findings.push(Finding {
            title: "The disk is almost full",
            detail: format!(
                "{} left. Once it is full, nobody can send messages.",
                crate::system::bytes(free)
            ),
            link: ("/admin/backups", "See the stored backups"),
        });
    }
    if state.access.unnamed_proxy() {
        findings.push(Finding {
            title: "Everyone seems to come from one address",
            detail: "Sideporch runs behind a proxy, but doesn't know which header holds visitors' addresses. Limits on wrong passwords and bans can't tell people apart. Set --client-ip-header.".to_owned(),
            link: (SERVER_OPTIONS, "How to set it"),
        });
    }
    if state.public_url.is_none() {
        findings.push(Finding {
            title: "Sideporch doesn't know its public address",
            detail: "Links in emails and connections with other servers need it. Set --public-url."
                .to_owned(),
            link: (SERVER_OPTIONS, "How to set it"),
        });
    }
    Ok(findings)
}

/// Whether the last backup failed, for the note in every admin's sidebar.
pub fn backup_failed(conn: &Connection) -> AppResult<bool> {
    Ok(backup::Status::load(conn)?.error.is_some())
}
