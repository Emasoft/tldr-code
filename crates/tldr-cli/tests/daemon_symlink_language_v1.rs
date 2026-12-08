//! TRDD-FV5W0QNB: `tldr extract` and `tldr imports` on a symlink whose name and target disagree
//! on language print what a cold run (no daemon reachable) prints. The client sends the file in
//! its canonical spelling, so the served daemon detected the language from the TARGET (`real.py`,
//! Python) while a cold run detects it from the LINK as typed (`txtlink.txt` is text, `noext` is
//! unsupported for extract). The client now routes only when the typed path and its canonical
//! target resolve to the same language; a same-extension link (`link.py`) still hits.
//! Each test starts its own foreground daemon with private TMPDIR / registry / governor dirs.
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::symlink;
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

/// One Python module and three relative symlinks to it: a text name, no extension, and a
/// same-language name (the control that must keep hitting).
fn link_fixture(dir: &Path) {
    fs::write(
        dir.join("real.py"),
        "import os\nfrom sys import path as syspath\n\nclass A:\n    def m(self):\n        return helper(1)\n\ndef helper(x):\n    return x\n",
    )
    .unwrap();
    symlink("real.py", dir.join("txtlink.txt")).unwrap();
    symlink("real.py", dir.join("noext")).unwrap();
    symlink("real.py", dir.join("link.py")).unwrap();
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

    /// Runs `args` against this daemon (`hit`) or where no daemon lives (cold); returns the exit
    /// code and stdout (a cold `extract noext` exits non-zero, so success is not asserted here).
    fn run_full(&self, args: &[&str], hit: bool) -> (Option<i32>, String) {
        let nowhere = TempDir::new_in("/tmp").unwrap();
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("tldr"));
        if hit {
            self.env(&mut cmd, self.tmp.path());
        } else {
            self.env(&mut cmd, nowhere.path());
        }
        let out = cmd.args(args).output().unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).to_string(),
        )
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

    /// The daemon route prints the exit code and stdout of the cold run, and does not read the
    /// cache (whose entry is the parse of the symlink target, not of the link).
    fn assert_cold_parity(&self, args: &[&str]) {
        let cold = self.run_full(args, false);
        let hits_before = self.hits();
        let hit = self.run_full(args, true);
        let hits_after = self.hits();
        assert_eq!(
            hit, cold,
            "tldr {args:?}: the daemon route printed something else than the cold run (daemon hits {hits_before} -> {hits_after})"
        );
        assert_eq!(
            hits_after, hits_before,
            "tldr {args:?} read the daemon cache, whose entry parses the symlink target"
        );
    }

    /// `args` is served from the warmed cache (hits rose, no new `fallback` line) and prints
    /// what the cold run prints.
    fn assert_hits_like_cold(&self, command: &str, args: &[&str]) {
        let cold = self.run_full(args, false);
        let hits_before = self.hits();
        let fallbacks_before = self.fallbacks(command);
        let hit = self.run_full(args, true);
        assert_eq!(
            self.fallbacks(command),
            fallbacks_before,
            "tldr {args:?} fell back to computing"
        );
        assert!(
            self.hits() > hits_before,
            "tldr {args:?} did not hit the warmed cache"
        );
        assert_eq!(
            hit, cold,
            "tldr {args:?}: the hit differs from the cold run"
        );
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

// EXPECTED RED before the fix: the hit prints the Python parse of real.py; a cold run parses
// `txtlink.txt` as text (no imports, functions or classes), and cold `extract noext` exits 11
// (unsupported language) while the hit exits 0.
#[test]
fn extract_through_a_different_language_symlink_prints_the_cold_parse() {
    let d = Daemon::start(link_fixture);
    for name in ["txtlink.txt", "noext"] {
        let f = format!("{}/{name}", d.project());
        d.assert_cold_parity(&["extract", f.as_str(), "-f", "json"]);
    }
}

// EXPECTED RED before the fix: the hit prints the two Python imports labelled with the language
// of the link name; a cold run prints no imports.
#[test]
fn imports_through_a_different_language_symlink_prints_the_cold_parse() {
    let d = Daemon::start(link_fixture);
    for name in ["txtlink.txt", "noext"] {
        let f = format!("{}/{name}", d.project());
        d.assert_cold_parity(&["imports", f.as_str(), "-f", "json"]);
    }
}

// Control, green before and after: a link whose name has the language of its target still hits.
#[test]
fn same_language_symlink_still_hits() {
    let d = Daemon::start(link_fixture);
    let f = format!("{}/link.py", d.project());
    d.assert_hits_like_cold("extract", &["extract", f.as_str(), "-f", "json"]);
    d.assert_hits_like_cold("imports", &["imports", f.as_str(), "-f", "json"]);
}
