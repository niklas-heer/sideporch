//! Putting a backup back. Everything is unpacked and checked beside the
//! current data first, so a damaged archive changes nothing.

use std::{
    fs::File,
    io::{Read, Write as _},
    path::{Path, PathBuf},
};

use flate2::read::GzDecoder;
use sha2::{Digest as _, Sha256};

use super::{DATABASE, KEY_FILE, referenced_files, valid_hash};
use crate::{blobs::hex, data_dir, db};

/// Where a replaced database and key wait, in the data directory.
const REPLACED: &str = "replaced";
/// What `SQLite` keeps beside a database while it is in use.
const COMPANIONS: [&str; 2] = ["-wal", "-shm"];

/// What [`restore`] did.
#[derive(Debug)]
pub struct Restored {
    /// How many files came out of the backup, the database included.
    pub files: usize,
    /// Where the database that was there before is now.
    pub replaced: Option<PathBuf>,
    /// Uploads the restored messages refer to that are nowhere to be found.
    pub missing: usize,
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// A directory that disappears with everything in it.
struct Staging(PathBuf);

impl Staging {
    fn create(data_dir: &Path) -> Result<Self, String> {
        let suffix = super::random_suffix().map_err(text)?;
        let path = data_dir.join(format!(".restore-{suffix}"));
        data_dir::create(&path).map_err(text)?;
        Ok(Self(path))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// Where an archive entry may go: the database, the key, or a stored file.
fn restorable(path: &Path) -> bool {
    let parts: Vec<String> = path
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    match parts.as_slice() {
        [name] => name == DATABASE || name == KEY_FILE,
        [files, prefix, name] => {
            files == "files"
                && valid_hash(name)
                && prefix.len() == 2
                && name.get(..2) == Some(prefix.as_str())
        }
        _ => false,
    }
}

/// Unpacks a backup into `data_dir`, which must not hold a database yet
/// unless `force` is set. The database that was there moves to `replaced/`.
///
/// # Errors
///
/// Fails, and leaves everything as it was, if a server is using the data
/// directory, the archive is damaged or holds no database this version can
/// read, or the data directory has a database and `force` is not set.
pub fn restore(archive: &Path, data_dir: &Path, force: bool) -> Result<Restored, String> {
    if data_dir.join(DATABASE).exists() && !force {
        return Err(format!(
            "{} already holds a database. Restore into an empty directory, or pass --force to replace it.",
            data_dir.display()
        ));
    }
    let _lock = data_dir::lock_data_dir(data_dir)?;
    let staging = Staging::create(data_dir)?;
    let files = if archive
        .extension()
        .is_some_and(|extension| extension == "db")
    {
        // A lone database, such as the copy kept before an upgrade.
        std::fs::copy(archive, staging.0.join(DATABASE))
            .map_err(|error| format!("{}: {error}", archive.display()))?;
        1
    } else {
        unpack(archive, &staging.0)?
    };
    let database = staging.0.join(DATABASE);
    if !database.is_file() {
        return Err("the archive holds no sideporch.db; is it a Sideporch backup?".to_owned());
    }
    let conn = db::open_for_restore(&database).map_err(text)?;
    let referenced = referenced_files(&conn).map_err(text)?;
    drop(conn);
    // Uploads are named by their contents, so adding them changes nothing
    // for the database that is still in place.
    place_uploads(&staging.0, data_dir)?;
    let replaced = swap(&staging.0, data_dir)?;
    let missing = referenced
        .iter()
        .filter(|hash| !upload_path(data_dir, hash).is_file())
        .count();
    Ok(Restored {
        files,
        replaced,
        missing,
    })
}

fn upload_path(root: &Path, hash: &str) -> PathBuf {
    root.join("files")
        .join(hash.get(..2).unwrap_or("00"))
        .join(hash)
}

/// Unpacks the whole archive into `staging`, checking each upload against
/// its name. Returns how many files it held.
fn unpack(archive: &Path, staging: &Path) -> Result<usize, String> {
    let file = File::open(archive).map_err(|error| format!("{}: {error}", archive.display()))?;
    let damaged = |error: std::io::Error| format!("the archive is damaged or cut short: {error}");
    let mut decoder = GzDecoder::new(file);
    let mut unpacked = tar::Archive::new(&mut decoder);
    let mut count = 0_usize;
    for entry in unpacked.entries().map_err(damaged)? {
        let mut entry = entry.map_err(damaged)?;
        let path = entry.path().map_err(damaged)?.into_owned();
        if !restorable(&path) {
            continue;
        }
        let target = staging.join(&path);
        if let Some(parent) = target.parent() {
            data_dir::create(parent).map_err(text)?;
        }
        let mut out = data_dir::create_private_file(&target).map_err(text)?;
        let mut digest = Sha256::new();
        let mut buffer = vec![0_u8; 64 * 1024];
        loop {
            let read = entry.read(&mut buffer).map_err(damaged)?;
            let Some(chunk) = buffer.get(..read).filter(|chunk| !chunk.is_empty()) else {
                break;
            };
            digest.update(chunk);
            out.write_all(chunk).map_err(text)?;
        }
        out.sync_all().map_err(text)?;
        let name = path.file_name().map(|name| name.to_string_lossy());
        if let Some(name) = name.filter(|name| valid_hash(name))
            && *name != hex(&digest.finalize())
        {
            return Err(format!(
                "the archive is damaged: the upload {name} doesn't match its name"
            ));
        }
        count = count.saturating_add(1);
    }
    // The compressed data ends with a checksum, which only reading to the
    // very end verifies.
    std::io::copy(&mut decoder, &mut std::io::sink()).map_err(damaged)?;
    Ok(count)
}

/// Moves the unpacked uploads to where the server looks for them.
fn place_uploads(staging: &Path, data_dir: &Path) -> Result<(), String> {
    let Ok(prefixes) = std::fs::read_dir(staging.join("files")) else {
        return Ok(());
    };
    for prefix in prefixes {
        for entry in std::fs::read_dir(prefix.map_err(text)?.path()).map_err(text)? {
            let entry = entry.map_err(text)?;
            let target = upload_path(data_dir, &entry.file_name().to_string_lossy());
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(text)?;
            }
            // Replaces a damaged copy too: this one matches its name.
            std::fs::rename(entry.path(), target).map_err(text)?;
        }
    }
    Ok(())
}

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Puts the new database, and the new key if there is one, in place of the
/// old ones, which move to `replaced/`. If a step fails, the steps before
/// it are undone.
fn swap(staging: &Path, data_dir: &Path) -> Result<Option<PathBuf>, String> {
    let kept = data_dir.join(REPLACED);
    let stamp = jiff::Timestamp::now().strftime("%Y%m%d-%H%M%S").to_string();
    let database = data_dir.join(DATABASE);
    let old_database = kept.join(format!("sideporch-{stamp}.db"));
    let key = data_dir.join(KEY_FILE);
    let new_key = staging.join(KEY_FILE);

    let mut moves = Vec::new();
    if database.exists() {
        moves.push((database.clone(), old_database.clone()));
    }
    // The journal belongs to the old database, so it moves with it.
    for companion in COMPANIONS {
        let from = beside(&database, companion);
        if from.exists() {
            moves.push((from, beside(&old_database, companion)));
        }
    }
    if new_key.is_file() {
        if key.exists() {
            moves.push((key.clone(), kept.join(format!("secret-{stamp}.key"))));
        }
        moves.push((new_key, key));
    }
    moves.push((staging.join(DATABASE), database.clone()));

    let replaced = database.exists().then_some(old_database);
    if replaced.is_some() || moves.iter().any(|(_, to)| to.starts_with(&kept)) {
        data_dir::create(&kept).map_err(text)?;
    }
    let mut done: Vec<&(PathBuf, PathBuf)> = Vec::new();
    for step in &moves {
        if let Err(error) = std::fs::rename(&step.0, &step.1) {
            for (from, to) in done.into_iter().rev() {
                drop(std::fs::rename(to, from));
            }
            return Err(format!("could not put the backup in place: {error}"));
        }
        done.push(step);
    }
    Ok(replaced)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_files_are_unpacked() {
        assert!(restorable(Path::new("sideporch.db")));
        let hash = "ab".repeat(32);
        assert!(restorable(&Path::new("files").join("ab").join(&hash)));
        assert!(!restorable(&Path::new("files").join("cd").join(&hash)));
        assert!(!restorable(Path::new("../sideporch.db")));
        assert!(!restorable(Path::new("/etc/passwd")));
    }

    /// If the last step fails, the old database and key are back in place.
    #[test]
    fn a_failed_swap_is_undone() {
        let dir = tempfile::tempdir().unwrap();
        let staging = dir.path().join(".restore-x");
        std::fs::create_dir(&staging).unwrap();
        std::fs::write(staging.join(KEY_FILE), "new key").unwrap();
        std::fs::write(dir.path().join(DATABASE), "old").unwrap();
        std::fs::write(dir.path().join("sideporch.db-wal"), "old journal").unwrap();
        std::fs::write(dir.path().join(KEY_FILE), "old key").unwrap();
        // No database is staged, so moving it fails.
        assert!(swap(&staging, dir.path()).is_err());
        let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
        assert_eq!(read(DATABASE), "old");
        assert_eq!(read("sideporch.db-wal"), "old journal");
        assert_eq!(read(KEY_FILE), "old key");
    }
}
