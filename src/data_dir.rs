//! The data directory holds every message, the stored files, backups and
//! `secret.key`, so only the user Sideporch runs as may read it.

use std::{
    fs::{DirBuilder, File, OpenOptions, TryLockError},
    io::ErrorKind,
    path::{Path, PathBuf},
};

/// The file a running server keeps locked.
const LOCK_FILE: &str = "server.lock";

/// Keeps every file and directory this process creates from other users.
/// For the `sideporch` command, which calls it before doing anything else.
pub fn restrict_new_files() {
    #[cfg(unix)]
    rustix::process::umask(rustix::fs::Mode::RWXG | rustix::fs::Mode::RWXO);
}

/// Creates `dir` if it is missing, open to its owner only. Missing parents
/// get the usual permissions, and an existing directory keeps its own.
pub fn create(dir: &Path) -> std::io::Result<()> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    match builder.create(dir) {
        Err(error) if !(error.kind() == ErrorKind::AlreadyExists && dir.is_dir()) => Err(error),
        _ => Ok(()),
    }
}

/// Creates a new file only its owner can read, replacing a leftover one.
/// Never writes through a symbolic link.
pub fn create_private_file(path: &Path) -> std::io::Result<File> {
    if let Err(error) = std::fs::remove_file(path)
        && error.kind() != ErrorKind::NotFound
    {
        return Err(error);
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Creates the data directory, and takes other users' access away from it
/// and from what Sideporch keeps in it, as earlier versions left it open.
///
/// Call this before opening the database: closing a second handle to an
/// open `SQLite` database drops the locks `SQLite` holds on it.
pub fn prepare(data_dir: &Path) -> std::io::Result<()> {
    // Without a trailing slash, which would follow a symbolic link.
    let data_dir: PathBuf = data_dir.components().collect();
    create(&data_dir)?;
    #[cfg(unix)]
    {
        use crate::db::UPGRADE_DIR;

        permissions::directory(&data_dir);
        for name in [
            "sideporch.db",
            "sideporch.db-wal",
            "sideporch.db-shm",
            "sideporch.db-journal",
            "secret.key",
            "setup-link",
        ] {
            permissions::file(&data_dir.join(name));
        }
        // Snapshots, downloads and imports a stopped server left behind.
        permissions::files(&data_dir, |name| {
            [".backup-", ".download-", ".import-"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
        });
        // What is inside these directories is out of reach once they are.
        for name in ["files", UPGRADE_DIR, "backups"] {
            permissions::directory(&data_dir.join(name));
        }
        permissions::files(&data_dir.join(UPGRADE_DIR), |name| {
            name.starts_with("sideporch-schema")
        });
    }
    Ok(())
}

/// Held by the one server using a data directory, until dropped.
#[derive(Debug)]
pub struct DataDirLock {
    _file: Option<File>,
}

/// Claims `data_dir` for a server, creating it if needed. Two servers on one
/// directory would each run its schedules and miss each other's messages.
/// Other commands, such as `setup-link`, don't claim it.
///
/// # Errors
///
/// Fails if another server holds the directory, or the lock file can't be
/// opened.
pub fn lock_data_dir(data_dir: &Path) -> Result<DataDirLock, String> {
    let failed = |error: std::io::Error| {
        format!(
            "could not lock the data directory {}: {error}",
            data_dir.display()
        )
    };
    create(data_dir).map_err(failed)?;
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed());
    }
    let file = options.open(data_dir.join(LOCK_FILE)).map_err(failed)?;
    match file.try_lock() {
        Ok(()) => Ok(DataDirLock { _file: Some(file) }),
        Err(TryLockError::WouldBlock) => Err(format!(
            "another Sideporch server is already using the data directory {}. Stop it first, or give this server a --data directory of its own.",
            data_dir.display()
        )),
        // Some network file systems can't lock; they worked before.
        Err(TryLockError::Error(error)) => {
            tracing::warn!(
                %error,
                data = %data_dir.display(),
                "this file system can't lock files; make sure only one server uses the data directory"
            );
            Ok(DataDirLock { _file: None })
        }
    }
}

/// Takes other users' access away from the backups in `dir`, which may be
/// a directory the admin chose, so only Sideporch's own files change.
pub fn tighten_backups(dir: &Path) {
    #[cfg(unix)]
    permissions::files(dir, |name| {
        crate::backup::is_backup_name(name)
            || (name.starts_with("sideporch-") && name.ends_with(".tar.partial"))
    });
    #[cfg(not(unix))]
    let _ = dir;
}

#[cfg(unix)]
mod permissions {
    use std::{os::unix::fs::PermissionsExt as _, path::Path};

    use rustix::{
        fs::{FileType, Mode, OFlags},
        io::Errno,
    };

    pub fn directory(path: &Path) {
        tighten(path, FileType::Directory, OFlags::DIRECTORY);
    }

    pub fn file(path: &Path) {
        // Without waiting, should something odd like a pipe have the name.
        tighten(
            path,
            FileType::RegularFile,
            OFlags::NONBLOCK | OFlags::NOCTTY,
        );
    }

    /// Tightens the files in `dir` whose names `ours` accepts.
    pub fn files(dir: &Path, ours: impl Fn(&str) -> bool) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_str().is_some_and(&ours) {
                file(&entry.path());
            }
        }
    }

    /// Takes group and other access away from `path`, if it is a `kind`
    /// that belongs to this user. Symbolic links are never followed.
    fn tighten(path: &Path, kind: FileType, flags: OFlags) {
        let others = Mode::RWXG | Mode::RWXO;
        if path.is_symlink() {
            let open = std::fs::metadata(path)
                .is_ok_and(|target| target.permissions().mode() & others.bits() != 0);
            if open {
                tracing::warn!(
                    path = %path.display(),
                    "other users can reach this through a symbolic link; Sideporch leaves its permissions alone"
                );
            }
            return;
        }
        let result = (|| {
            let flags = flags | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let handle = rustix::fs::open(path, flags, Mode::empty())?;
            let stat = rustix::fs::fstat(&handle)?;
            let mode = Mode::from_raw_mode(stat.st_mode);
            if FileType::from_raw_mode(stat.st_mode) != kind || !mode.intersects(others) {
                return Ok(());
            }
            if stat.st_uid != rustix::process::geteuid().as_raw() {
                tracing::warn!(
                    path = %path.display(),
                    "other users can reach this, and it belongs to another user, so Sideporch leaves its permissions alone"
                );
                return Ok(());
            }
            rustix::fs::fchmod(&handle, mode.difference(others))
        })();
        if let Err(error) = result
            && error != Errno::NOENT
        {
            tracing::warn!(path = %path.display(), %error, "could not keep other users out");
        }
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    use super::*;

    fn set(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn new_directories_and_files_are_private() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("nested").join("data");
        prepare(&data).unwrap();
        assert_eq!(mode(&data), 0o700);

        let file = data.join("backup");
        std::fs::write(&file, "old").unwrap();
        set(&file, 0o666);
        drop(create_private_file(&file).unwrap());
        assert_eq!(mode(&file), 0o600);
    }

    #[test]
    fn symbolic_links_are_not_followed() {
        let root = tempfile::tempdir().unwrap();
        let shared = root.path().join("shared");
        std::fs::create_dir(&shared).unwrap();
        set(&shared, 0o755);
        let theirs = root.path().join("theirs");
        std::fs::write(&theirs, "not Sideporch's").unwrap();
        set(&theirs, 0o644);

        // A linked data directory keeps its mode; the files in it don't.
        let linked = root.path().join("data");
        symlink(&shared, &linked).unwrap();
        std::fs::write(shared.join("sideporch.db"), "").unwrap();
        set(&shared.join("sideporch.db"), 0o644);
        symlink(&theirs, shared.join("secret.key")).unwrap();
        prepare(&root.path().join("data/")).unwrap();
        assert_eq!(mode(&shared), 0o755);
        assert_eq!(mode(&shared.join("sideporch.db")), 0o600);
        assert_eq!(mode(&theirs), 0o644);

        // Nor is a leftover link written through.
        let partial = shared.join("sideporch-20260101-000000.tar.partial");
        symlink(&theirs, &partial).unwrap();
        drop(create_private_file(&partial).unwrap());
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "not Sideporch's");
    }
}
