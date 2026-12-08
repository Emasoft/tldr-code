//! TRDD-WHGNOJ7M: the `Skipped <path>: <reason>` warnings of a `tldr calls` daemon cache hit are
//! spelled as a cold run (no daemon reachable) spells them. The slot is filled by `tldr warm`,
//! whose walk joins the canonical project root (`/private/var/...` on macOS); a cold run joins the
//! path as typed (`/var/...`, `./bad.py`). Same cause as the structure warnings of TRDD-85SG1M1M.
//! The test starts its own foreground daemon with private TMPDIR / registry / governor dirs.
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

struct Daemon {
    child: Child,
    tmp: TempDir,
    gov: TempDir,
    proj: TempDir,
    sock: PathBuf,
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

/// Two Python modules with a cross-file call, plus a UTF-16 `bad.py` the call-graph builder
/// cannot read and drops with a `Skipped <path>` warning.
fn skipped_fixture(dir: &Path) {
    fs::write(
        dir.join("m0.py"),
        "def helper(x):\n    return x\n\ndef local():\n    return helper(1)\n",
    )
    .unwrap();
    fs::write(
        dir.join("m1.py"),
        "from m0 import helper\n\ndef other(z):\n    return helper(z)\n",
    )
    .unwrap();
    fs::write(dir.join("bad.py"), b"\xff\xfed\x00e\x00f\x00").unwrap();
}

impl Daemon {
    fn start(fixture: fn(&Path)) -> Self {
        // /tmp, not the default TMPDIR: a unix socket path is limited to about 100 bytes.
        let tmp = TempDir::new_in("/tmp").unwrap();
        let gov = TempDir::new().unwrap();
        let proj = TempDir::new().unwrap();
        fixture(proj.path());
        let child = std::process::Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
            .args(["daemon", "start", "--foreground", "--project"])
            .arg(proj.path())
            .env("TMPDIR", tmp.path())
            .env("TLDR_DAEMON_REGISTRY_DIR", tmp.path())
            .env("TLDR_GOVERNOR_DIR", gov.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("daemon failed to start");
        let mut daemon = Daemon {
            child,
            tmp,
            gov,
            proj,
            sock: PathBuf::new(),
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if let Some(sock) = daemon.find_socket() {
                if UnixStream::connect(&sock).is_ok() {
                    daemon.sock = sock;
                    daemon.warm();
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

    /// The project path as the TempDir spells it (on macOS `/var/...`, a symlink of the
    /// canonical `/private/var/...` the served daemon and `tldr warm` key on).
    fn project(&self) -> String {
        self.proj.path().to_str().unwrap().to_string()
    }

    fn env(&self, cmd: &mut Command, dir: &Path) {
        cmd.env("TMPDIR", dir)
            .env("TLDR_DAEMON_REGISTRY_DIR", dir)
            .env("TLDR_GOVERNOR_DIR", self.gov.path())
            .env_remove("TLDR_MAX_WORKERS")
            .env_remove("TLDR_MAX_THREADS_PER_JOB")
            .env_remove("TLDR_QUEUE_TIMEOUT")
            .env_remove("TLDR_GOVERNOR_TRACE")
            .current_dir(self.proj.path())
            .timeout(Duration::from_secs(120));
    }

    /// Runs `args` against this daemon (`hit`) or where no daemon lives (cold); returns stdout.
    fn run(&self, args: &[&str], hit: bool) -> String {
        let nowhere = TempDir::new_in("/tmp").unwrap();
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("tldr"));
        if hit {
            self.env(&mut cmd, self.tmp.path());
        } else {
            self.env(&mut cmd, nowhere.path());
        }
        let out = cmd.args(args).output().unwrap();
        assert!(
            out.status.success(),
            "tldr {args:?} (hit route: {hit}) failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    }

    fn warm(&self) {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("tldr"));
        self.env(&mut cmd, self.tmp.path());
        let out = cmd
            .args(["warm", self.project().as_str()])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "tldr warm failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn hits(&self) -> u64 {
        raw(&self.sock, r#"{"cmd":"status"}"#)["salsa_stats"]["hits"]
            .as_u64()
            .unwrap_or(0)
    }

    /// Client-side `fallback` lines the CLI wrote to the daemon log for `command`.
    fn fallbacks(&self, command: &str) -> usize {
        fs::read_to_string(self.proj.path().join(".tldr/cache/daemon.log"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["event"] == "fallback" && v["command"] == command)
            .count()
    }

    /// `args` is served from the warmed cache: hits rose and no new `fallback` line.
    fn assert_hits(&self, command: &str, args: &[&str]) -> String {
        let hits_before = self.hits();
        let fallbacks_before = self.fallbacks(command);
        let stdout = self.run(args, true);
        assert_eq!(
            self.fallbacks(command),
            fallbacks_before,
            "tldr {args:?} fell back to computing"
        );
        assert!(
            self.hits() > hits_before,
            "tldr {args:?} did not hit the warmed cache, so the comparison would prove nothing"
        );
        stdout
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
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

// EXPECTED RED before the fix: the hit carries the warning under the canonical path the warm
// walked (`/private/var/.../bad.py` on macOS, the absolute path for a `.` run); a cold run spells
// it under the path as typed (`/var/.../bad.py`, `./bad.py`).
#[test]
fn calls_skipped_warnings_are_spelled_as_a_cold_run_spells_them() {
    let d = Daemon::start(skipped_fixture);
    let p = d.project();
    for args in [
        vec!["calls", p.as_str(), "-f", "json"],
        vec!["calls", ".", "-f", "json"],
        vec!["calls", p.as_str(), "-f", "text"],
        vec!["calls", ".", "-f", "text"],
    ] {
        let cold = d.run(&args, false);
        assert!(
            cold.contains("Skipped "),
            "the fixture produced no Skipped warning: {cold}"
        );
        let hit = d.assert_hits("calls", &args);
        assert_eq!(
            hit, cold,
            "tldr {args:?}: the hit spells the Skipped warning differently from the cold run"
        );
    }
}
