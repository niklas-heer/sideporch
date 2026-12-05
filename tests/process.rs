//! Runs the `sideporch` command itself, for what only a real process shows:
//! file permissions, signals and several servers at once.

#![cfg(unix)]
// Tests fail by panicking, so their helpers may unwrap, index and slice.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::string_slice,
    clippy::arithmetic_side_effects
)]

use std::{
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::TcpStream,
    os::unix::fs::{PermissionsExt as _, symlink},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

fn sideporch(data: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_sideporch"));
    command
        .env_clear()
        .env("NO_COLOR", "1")
        .args([
            "--listen",
            "127.0.0.1:0",
            "--update-check",
            "false",
            "--data",
        ])
        .arg(data);
    command
}

/// A running server, killed when dropped.
struct Running {
    child: Child,
    /// The address it listens on, such as `127.0.0.1:40000`.
    address: String,
}

impl Running {
    fn start(data: &Path) -> Self {
        let mut child = sideporch(data).stdout(Stdio::piped()).spawn().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (found, address) = mpsc::channel();
        // Keeps reading, so the server never blocks writing its log.
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some((_, rest)) = line.split_once("listening on http://") {
                    let address = rest.split_whitespace().next().unwrap_or_default();
                    drop(found.send(address.to_owned()));
                }
            }
        });
        let mut running = Self {
            child,
            address: String::new(),
        };
        running.address = address
            .recv_timeout(Duration::from_mins(1))
            .expect("the server to start");
        running
    }
}

impl Running {
    fn signal(&self, name: &str) {
        let sent = Command::new("kill")
            .args(["-s", name, &self.child.id().to_string()])
            .status()
            .unwrap();
        assert!(sent.success());
    }

    fn exit_within(&mut self, limit: Duration) -> Option<ExitStatus> {
        let deadline = Instant::now() + limit;
        loop {
            let status = self.child.try_wait().unwrap();
            if status.is_some() || Instant::now() > deadline {
                return status;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Starts sending a form and stops partway, leaving the server waiting.
    fn stalled_upload(&self) -> TcpStream {
        let mut stream = TcpStream::connect(&self.address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        write!(
            stream,
            "POST /login HTTP/1.1\r\nHost: {}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 1000\r\nExpect: 100-continue\r\n\r\n",
            self.address
        )
        .unwrap();
        // The server says to go on once it waits for the body.
        let mut answer = [0_u8; 25];
        stream.read_exact(&mut answer).unwrap();
        assert!(answer.starts_with(b"HTTP/1.1 100 Continue"));
        stream.write_all(b"username=ada").unwrap();
        stream
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        drop(self.child.kill());
        drop(self.child.wait());
    }
}

fn set(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// Writes a file the way earlier versions left them: readable by everyone.
fn open_file(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "").unwrap();
    set(path, 0o644);
}

#[test]
fn other_users_cannot_read_the_data_directory() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let backup = data.join("backups/sideporch-20260101-000000.tar.gz");
    let upgrade = data.join("upgrade-backups/sideporch-schema1-20260101-000000.db");
    let snapshot = data.join(".backup-left.db");
    let notes = data.join("backups/notes.txt");
    for path in [
        &data.join("sideporch.db"),
        &backup,
        &upgrade,
        &snapshot,
        &notes,
    ] {
        open_file(path);
    }
    for dir in [&data, &data.join("backups"), &data.join("upgrade-backups")] {
        set(dir, 0o755);
    }
    let theirs = root.path().join("theirs");
    open_file(&theirs);
    symlink(&theirs, data.join(".import-link.zip")).unwrap();

    let _server = Running::start(&data);
    for dir in ["", "backups", "upgrade-backups", "files"] {
        assert_eq!(mode(&data.join(dir)), 0o700, "{dir}");
    }
    // The old files, and those this run created.
    for file in [
        &data.join("sideporch.db"),
        &data.join("sideporch.db-wal"),
        &data.join("sideporch.db-shm"),
        &data.join("secret.key"),
        &backup,
        &upgrade,
        &snapshot,
    ] {
        assert_eq!(mode(file), 0o600, "{}", file.display());
    }
    // Files that aren't Sideporch's stay as they were.
    assert_eq!(mode(&notes), 0o644);
    assert_eq!(mode(&theirs), 0o644);
}

#[test]
fn a_stalled_upload_cannot_keep_the_server_running() {
    let root = tempfile::tempdir().unwrap();
    let mut server = Running::start(root.path());
    let _upload = server.stalled_upload();
    server.signal("TERM");
    // Requests in progress get a moment to finish.
    assert!(server.exit_within(Duration::from_secs(2)).is_none());
    let status = server.exit_within(Duration::from_secs(30)).unwrap();
    assert!(status.success(), "{status}");
}

#[test]
fn a_second_signal_stops_at_once() {
    let root = tempfile::tempdir().unwrap();
    let mut server = Running::start(root.path());
    let _upload = server.stalled_upload();
    server.signal("INT");
    assert!(server.exit_within(Duration::from_secs(1)).is_none());
    let asked_again = Instant::now();
    server.signal("TERM");
    let status = server.exit_within(Duration::from_secs(5)).unwrap();
    assert_eq!(status.code(), Some(143), "{status}");
    assert!(asked_again.elapsed() < Duration::from_secs(5));
}

#[test]
fn only_one_server_uses_a_data_directory() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let mut first = Running::start(&data);

    let second = sideporch(&data).output().unwrap();
    assert!(!second.status.success());
    let log = String::from_utf8_lossy(&second.stdout);
    assert!(log.contains("another Sideporch server"), "{log}");
    assert!(log.contains(&data.display().to_string()), "{log}");
    assert!(!log.contains("listening on"), "{log}");

    // Other commands work beside the server.
    let link = sideporch(&data).arg("setup-link").output().unwrap();
    assert!(link.status.success());
    assert!(String::from_utf8_lossy(&link.stdout).contains("/setup"));

    // The directory is free again once the server has stopped, however
    // it stopped.
    first.child.kill().unwrap();
    first.child.wait().unwrap();
    let _next = Running::start(&data);
}
