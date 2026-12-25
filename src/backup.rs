//! Backups: the database, the stored files and, if wanted, the secret key,
//! in one `.tar.gz` archive.
//!
//! The database is copied with `VACUUM INTO`, which gives a consistent
//! snapshot without stopping the server. Admins download archives from the
//! browser or let Sideporch write them to a directory on a schedule, keeping
//! the newest few. `sideporch restore` unpacks one into a data directory.

pub mod restore;

use std::{
    collections::BTreeSet,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

use flate2::{Compression, write::GzEncoder};
use rusqlite::Connection;

pub use self::restore::{Restored, restore};
use sha2::{Digest as _, Sha256};

use crate::{
    AppState,
    blobs::hex,
    data_dir, db,
    error::{AppError, AppResult},
    now_ms, store,
};

const DATABASE: &str = "sideporch.db";
const KEY_FILE: &str = "secret.key";
const PREFIX: &str = "sideporch-";
const SUFFIX: &str = ".tar.gz";
/// How often the schedule is checked.
const CHECK: Duration = Duration::from_mins(10);
const HOUR_MS: i64 = 60 * 60 * 1000;

/// How often scheduled backups run: off, or every so many hours.
pub const INTERVALS: &[(u32, &str)] = &[
    (0, "Off"),
    (6, "Every 6 hours"),
    (12, "Every 12 hours"),
    (24, "Daily"),
    (168, "Weekly"),
];

#[derive(Debug, Clone)]
pub struct Settings {
    pub every_hours: u32,
    pub keep: u32,
    /// Where scheduled backups go; relative paths are in the data directory.
    pub dir: String,
    pub include_key: bool,
}

#[derive(Debug, Clone, Default)]
/// The last scheduled or manual run.
pub struct Status {
    pub at: Option<i64>,
    pub file: Option<String>,
    pub error: Option<String>,
}

fn number(conn: &Connection, key: &str, default: u32) -> AppResult<u32> {
    Ok(store::setting(conn, key)?
        .and_then(|value| value.parse().ok())
        .unwrap_or(default))
}

impl Settings {
    pub fn load(conn: &Connection) -> AppResult<Self> {
        Ok(Self {
            every_hours: number(conn, "backup.every_hours", 0)?,
            keep: number(conn, "backup.keep", 7)?,
            dir: store::setting(conn, "backup.dir")?.unwrap_or_else(|| "backups".to_owned()),
            include_key: store::setting(conn, "backup.include_key")?.as_deref() != Some("false"),
        })
    }

    pub fn save(&self, conn: &Connection) -> AppResult<()> {
        if !INTERVALS
            .iter()
            .any(|(hours, _)| *hours == self.every_hours)
        {
            return Err(AppError::bad_request("Pick how often to back up."));
        }
        if !(1..=100).contains(&self.keep) {
            return Err(AppError::bad_request("Keep between 1 and 100 backups."));
        }
        if self.dir.trim().is_empty() || self.dir.contains('\0') {
            return Err(AppError::bad_request("Enter a directory for backups."));
        }
        store::set_setting(conn, "backup.every_hours", &self.every_hours.to_string())?;
        store::set_setting(conn, "backup.keep", &self.keep.to_string())?;
        store::set_setting(conn, "backup.dir", self.dir.trim())?;
        store::set_setting(
            conn,
            "backup.include_key",
            if self.include_key { "true" } else { "false" },
        )
    }

    pub fn directory(&self, data_dir: &Path) -> PathBuf {
        data_dir.join(self.dir.trim())
    }
}

impl Status {
    pub fn load(conn: &Connection) -> AppResult<Self> {
        Ok(Self {
            at: store::setting(conn, "backup.last_at")?.and_then(|at| at.parse().ok()),
            file: store::setting(conn, "backup.last_file")?,
            error: store::setting(conn, "backup.last_error")?,
        })
    }
}

/// A file name for a backup made at `now`.
pub fn file_name(now: i64) -> String {
    let when = jiff::Timestamp::from_millisecond(now).unwrap_or_default();
    format!("{PREFIX}{}{SUFFIX}", when.strftime("%Y%m%d-%H%M%S"))
}

/// Whether `name` is a backup this module wrote.
pub fn is_backup_name(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .and_then(|rest| rest.strip_suffix(SUFFIX))
        .is_some_and(|stamp| {
            stamp.len() == 15 && stamp.chars().all(|c| c.is_ascii_digit() || c == '-')
        })
}

fn random_suffix() -> AppResult<String> {
    crate::auth::random_token().map(|token| token.chars().take(12).collect())
}

/// Copies the database into a new file in the data directory. It reads
/// through a connection of its own, so a large database doesn't hold up
/// the chat while it is copied. Blocks.
fn snapshot(data_dir: &Path) -> AppResult<PathBuf> {
    let path = data_dir.join(format!(".backup-{}.db", random_suffix()?));
    let target = path
        .to_str()
        .ok_or_else(|| AppError::internal("the data directory path is not UTF-8"))?;
    let conn = db::connect_reader(&data_dir.join(DATABASE))?;
    let copied = conn.execute("VACUUM INTO ?1", [target]);
    if copied.is_err() {
        drop(std::fs::remove_file(&path));
    }
    copied?;
    Ok(path)
}

fn valid_hash(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// The uploads the database refers to, by hash.
fn referenced_files(conn: &Connection) -> AppResult<BTreeSet<String>> {
    // Databases from before files moved to disk have no such column.
    if !conn.column_exists(None, "files", "sha256")? {
        return Ok(BTreeSet::new());
    }
    let mut statement =
        conn.prepare("SELECT DISTINCT sha256 FROM files WHERE sha256 IS NOT NULL")?;
    let rows = statement.query_map([], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Packs a database snapshot, every upload it refers to and optionally the
/// key into `out`. Returns the uploads that aren't on disk, or whose
/// contents changed there, which aren't packed. Blocks.
fn pack(
    snapshot: &Path,
    data_dir: &Path,
    include_key: bool,
    out: impl Write,
) -> AppResult<Vec<String>> {
    let referenced = {
        let conn = db::connect_reader(snapshot)?;
        referenced_files(&conn)?
    };
    let mut missing = Vec::new();
    let mut archive = tar::Builder::new(GzEncoder::new(out, Compression::default()));
    archive
        .append_path_with_name(snapshot, DATABASE)
        .map_err(AppError::internal)?;
    for hash in referenced {
        let name = Path::new("files")
            .join(hash.get(..2).unwrap_or("00"))
            .join(&hash);
        // Uploads are small enough to hold, and checking the very bytes
        // that are packed leaves no gap.
        let bytes = match std::fs::read(data_dir.join(&name)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                missing.push(hash);
                continue;
            }
            Err(error) => return Err(AppError::internal(error)),
        };
        if hex(&Sha256::digest(&bytes)) != hash {
            missing.push(hash);
            continue;
        }
        let mut header = tar::Header::new_gnu();
        header.set_size(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        header.set_mode(0o600);
        archive
            .append_data(&mut header, &name, bytes.as_slice())
            .map_err(AppError::internal)?;
    }
    let key = data_dir.join(KEY_FILE);
    if include_key && key.is_file() {
        archive
            .append_path_with_name(&key, KEY_FILE)
            .map_err(AppError::internal)?;
    }
    archive
        .into_inner()
        .and_then(GzEncoder::finish)
        .and_then(|mut out| out.flush())
        .map_err(AppError::internal)?;
    Ok(missing)
}

/// Makes a complete archive at `path`. Returns how many uploads are lost:
/// messages refer to them, but they are gone from the disk or damaged.
pub async fn write_to(state: &AppState, path: PathBuf, include_key: bool) -> AppResult<usize> {
    let data_dir = state.data_dir.clone();
    let missing = tokio::task::spawn_blocking(move || {
        let partial = path.with_extension("partial");
        let snapshot = snapshot(&data_dir)?;
        let result = (|| {
            // It may hold the secret key, so it is private from the start.
            let file = data_dir::create_private_file(&partial).map_err(AppError::internal)?;
            let mut out = std::io::BufWriter::new(file);
            let missing = pack(&snapshot, &data_dir, include_key, &mut out)?;
            out.into_inner()
                .map_err(AppError::internal)?
                .sync_all()
                .map_err(AppError::internal)?;
            std::fs::rename(&partial, &path).map_err(AppError::internal)?;
            AppResult::Ok(missing)
        })();
        drop(std::fs::remove_file(snapshot));
        if result.is_err() {
            drop(std::fs::remove_file(partial));
        }
        result
    })
    .await
    .map_err(AppError::internal)??;
    if missing.is_empty() {
        return Ok(0);
    }
    // One that was deleted while the archive was written isn't lost.
    let still = state.db.read(referenced_files).await?;
    Ok(missing.iter().filter(|hash| still.contains(*hash)).count())
}

/// A backup in the backup directory.
pub struct Stored {
    pub name: String,
    pub bytes: u64,
}

/// The backups in `dir`, newest first.
pub fn list(dir: &Path) -> Vec<Stored> {
    let mut stored: Vec<Stored> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let bytes = entry.metadata().ok()?.len();
                    is_backup_name(&name).then_some(Stored { name, bytes })
                })
                .collect()
        })
        .unwrap_or_default();
    stored.sort_by(|a, b| b.name.cmp(&a.name));
    stored
}

/// Writes a scheduled backup and removes the oldest beyond `keep`.
pub async fn run_scheduled(state: &AppState) -> AppResult<()> {
    let settings = state.db.call(|conn| Settings::load(conn)).await?;
    let dir = settings.directory(&state.data_dir);
    let now = now_ms();
    let name = file_name(now);
    let result = async {
        data_dir::create(&dir).map_err(AppError::internal)?;
        let missing = write_to(state, dir.join(&name), settings.include_key).await?;
        if missing > 0 {
            // Earlier backups may still hold them.
            return Err(AppError::bad_request(format!(
                "The backup {name} was written, but {missing} uploaded {} missing from the data directory or damaged. Earlier backups may still have what is missing, so none were removed.",
                if missing == 1 { "file is" } else { "files are" }
            )));
        }
        let keep = usize::try_from(settings.keep).unwrap_or(7);
        for old in list(&dir).into_iter().skip(keep) {
            drop(std::fs::remove_file(dir.join(old.name)));
        }
        AppResult::Ok(())
    }
    .await;
    let error = result.as_ref().err().map(ToString::to_string);
    state
        .db
        .call(move |conn| {
            store::set_setting(conn, "backup.last_at", &now.to_string())?;
            if let Some(error) = error {
                store::set_setting(conn, "backup.last_error", &error)
            } else {
                store::set_setting(conn, "backup.last_file", &name)?;
                store::delete_setting(conn, "backup.last_error")
            }
        })
        .await?;
    result
}

/// Runs scheduled backups when they are due.
pub fn start(state: AppState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(CHECK);
        loop {
            ticker.tick().await;
            let due = state
                .db
                .call(|conn| {
                    let settings = Settings::load(conn)?;
                    let status = Status::load(conn)?;
                    let every = i64::from(settings.every_hours).saturating_mul(HOUR_MS);
                    Ok(settings.every_hours > 0
                        && status
                            .at
                            .is_none_or(|last| now_ms().saturating_sub(last) >= every))
                })
                .await
                .unwrap_or(false);
            if due && let Err(error) = run_scheduled(&state).await {
                tracing::warn!(?error, "scheduled backup failed");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_its_own_names() {
        assert_eq!(file_name(0), "sideporch-19700101-000000.tar.gz");
        assert!(is_backup_name("sideporch-20260928-101500.tar.gz"));
        assert!(!is_backup_name("sideporch-../../etc.tar.gz"));
    }
}
