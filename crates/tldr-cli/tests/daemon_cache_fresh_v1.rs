//! TRDD-I2VCYD3T (daemon-cache-fresh-v1): a restarted served daemon must not answer from the
//! `query_cache.bin` its previous session persisted. The cache keys hash the path, not the
//! content, and a file edited while no daemon ran sends no notify, so a reloaded entry for it
//! would be served stale. Each test starts its own foreground daemon (the served one,
//! `ComputeMode::Never`) with private TMPDIR / registry / governor dirs, stops it, edits a file
//! and starts a second daemon on the same project.
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use assert_cmd::Command;
use serde_json::Value;
use tempfile::TempDir;

/// The private dirs one test shares between its two daemon sessions.
struct Env {
    tmp: TempDir,
    gov: TempDir,
    proj: TempDir,
}

/// A running foreground daemon this test started.
struct Daemon {
    child: Child,
    sock: PathBuf,
}

impl Env {
    fn new() -> Self {
        // /tmp, not the default TMPDIR: a unix socket path is limited to about 100 bytes.
        let env = Env {
            tmp: TempDir::new_in("/tmp").unwrap(),
            gov: TempDir::new().unwrap(),
            proj: TempDir::new().unwrap(),
        };
        fs::write(
            env.proj.path().join("m0.py"),
            "def old_name(a, b):\n    return a + b\n",
        )
        .unwrap();
        fs::write(
            env.proj.path().join("m1.py"),
            "def other(x):\n    return x\n",
        )
        .unwrap();
        env
    }

    fn start(&self) -> Daemon {
        let child = std::process::Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
            .args(["daemon", "start", "--foreground", "--project"])
            .arg(self.proj.path())
            .env("TMPDIR", self.tmp.path())
            .env("TLDR_DAEMON_REGISTRY_DIR", self.tmp.path())
            .env("TLDR_GOVERNOR_DIR", self.gov.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("daemon failed to start");
        let mut daemon = Daemon {
            child,
            sock: PathBuf::new(),
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if let Some(sock) = self.find_socket() {
                if UnixStream::connect(&sock).is_ok() {
                    daemon.sock = sock;
                    return daemon;
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // ubs:ignore - integration-test failure path: the daemon never came up, so the test must abort with a message; this file is test-only.
        panic!("the daemon never opened its socket");
    }

    fn find_socket(&self) -> Option<PathBuf> {
        fs::read_dir(self.tmp.path())
            .ok()?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .find(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("tldr-") && n.ends_with(".sock"))
            })
    }

    /// A `tldr` invocation that sees the daemon (same TMPDIR) and this governor dir.
    fn tldr(&self) -> Command {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("tldr"));
        cmd.env("TMPDIR", self.tmp.path())
            .env("TLDR_DAEMON_REGISTRY_DIR", self.tmp.path())
            .env("TLDR_GOVERNOR_DIR", self.gov.path())
            .env_remove("TLDR_MAX_WORKERS")
            .env_remove("TLDR_MAX_THREADS_PER_JOB")
            .env_remove("TLDR_QUEUE_TIMEOUT")
            .env_remove("TLDR_GOVERNOR_TRACE")
            .timeout(Duration::from_secs(120));
        cmd
    }

    fn log(&self) -> String {
        fs::read_to_string(self.proj.path().join(".tldr/cache/daemon.log")).unwrap_or_default()
    }

    /// Client-side `fallback` lines the CLI wrote to the daemon log for `command`.
    fn fallbacks(&self, command: &str) -> usize {
        self.log()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["event"] == "fallback" && v["command"] == command)
            .count()
    }
}

fn raw(sock: &Path, json: &str) -> Value {
    let mut stream = UnixStream::connect(sock).expect("connect to the daemon socket");
    stream
        .set_read_timeout(Some(Duration::from_secs(90)))
        .unwrap();
    stream.write_all(json.as_bytes()).unwrap();
    stream.write_all(b"\n").unwrap();
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).unwrap();
    // ubs:ignore - integration-test failure path: an unparsable reply must fail the test with the raw line; this file is test-only.
    serde_json::from_str(line.trim()).unwrap_or_else(|e| panic!("bad reply {line:?}: {e}"))
}

impl Daemon {
    fn raw(&self, json: &str) -> Value {
        raw(&self.sock, json)
    }

    fn hits(&self) -> u64 {
        self.raw(r#"{"cmd":"status"}"#)["salsa_stats"]["hits"]
            .as_u64()
            .unwrap_or(0)
    }

    /// Graceful stop: `shutdown`, then wait for the child to exit. Returns `false` when the
    /// child had to be killed (a killed daemon never runs `persist_stats`).
    fn stop(mut self) -> bool {
        let _ = UnixStream::connect(&self.sock).and_then(|mut s| {
            s.write_all(b"{\"cmd\":\"shutdown\"}\n")?;
            s.flush()
        });
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                self.sock = PathBuf::new();
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        if !self.sock.as_os_str().is_empty() {
            let _ = UnixStream::connect(&self.sock).and_then(|mut s| {
                s.write_all(b"{\"cmd\":\"shutdown\"}\n")?;
                s.flush()
            });
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // The child is the process this test started.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn is_miss(v: &Value) -> bool {
    v.get("status").and_then(Value::as_str) == Some("miss")
}

fn short(v: &Value) -> String {
    v.to_string().chars().take(300).collect()
}

/// EXPECTED RED before the fix: the second daemon reloads `query_cache.bin`, so the raw
/// request for the edited file is a hit that still names `old_name`, and `tldr extract`
/// prints the old function.
#[test]
fn a_file_edited_while_the_daemon_was_down_is_not_served_from_the_persisted_cache() {
    let env = Env::new();
    let proj = env.proj.path().to_str().unwrap().to_string();
    let file = format!("{proj}/m0.py");
    let canonical = env.proj.path().canonicalize().unwrap().join("m0.py");
    let canonical = canonical.to_str().unwrap().to_string();
    let extract_req = format!(r#"{{"cmd":"extract","file":"{canonical}"}}"#);

    // Session 1: warm, then prove the edited slot is a real hit before the stop.
    let first = env.start();
    let out = env.tldr().args(["warm", proj.as_str()]).output().unwrap();
    assert!(
        out.status.success(),
        "tldr warm failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let hits_before = first.hits();
    let fallbacks_before = env.fallbacks("extract");
    let out = env
        .tldr()
        .args(["extract", file.as_str(), "-f", "json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "tldr extract (session 1) failed");
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(stdout.contains("old_name"), "session 1 extract: {stdout}");
    assert_eq!(
        env.fallbacks("extract"),
        fallbacks_before,
        "session 1 extract fell back to computing: {}",
        env.log()
    );
    assert!(
        first.hits() > hits_before,
        "session 1 extract did not hit the served daemon"
    );
    // The raw request of session 2 must use a key that hits: prove it here, or a miss there
    // could come from a key mismatch instead of the fix.
    let reply = first.raw(&extract_req);
    assert!(
        !is_miss(&reply) && reply.get("error").is_none(),
        "session 1 raw extract missed the warmed entry: {}",
        short(&reply)
    );
    assert!(first.stop(), "the first daemon did not stop gracefully");
    assert!(
        env.proj.path().join(".tldr/cache/query_cache.bin").exists(),
        "the first daemon did not persist query_cache.bin on shutdown"
    );

    // While no daemon runs: edit the file. No notify can reach anyone.
    fs::write(
        env.proj.path().join("m0.py"),
        "def new_name(a, b):\n    return a - b\n",
    )
    .unwrap();

    // Session 2: the slot of the edited file must be a miss, not the old entry.
    let second = env.start();
    let reply = second.raw(&extract_req);
    assert!(
        is_miss(&reply),
        "the restarted daemon served a persisted entry for a file edited while it was down: {}",
        short(&reply)
    );
    let out = env
        .tldr()
        .args(["extract", file.as_str(), "-f", "json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "tldr extract (session 2) failed");
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(
        stdout.contains("new_name") && !stdout.contains("old_name"),
        "tldr extract after the restart printed stale content: {stdout}"
    );
    assert!(second.stop(), "the second daemon did not stop gracefully");
}
