//! TRDD-Q1HG3OTG: `tldr smells` and `tldr complexity` do not send a request to the served daemon.
//! `DaemonCommand` has no variant for either command, so the daemon could not parse the request,
//! closed the socket without a reply, and the client logged a `fallback` line with the misleading
//! reason "daemon connection refused" while the daemon was up. The clients now compute directly,
//! as the cold route always did: no `fallback` line, the same stdout as a cold run.
//! Each test starts its own foreground daemon with private TMPDIR / registry / governor dirs.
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

/// A small Python project: one module with imports and a class, two more modules.
fn python_fixture(dir: &Path) {
    fs::write(
        dir.join("m0.py"),
        "import os\nfrom sys import path\n\nclass A:\n    def m(self):\n        return helper(1)\n\ndef helper(x):\n    if x:\n        return x\n    return 0\n",
    )
    .unwrap();
    fs::write(
        dir.join("m1.py"),
        "import m0\n\ndef other(z):\n    return m0.helper(z)\n",
    )
    .unwrap();
    fs::write(dir.join("m2.py"), "def third():\n    return 3\n").unwrap();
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

    fn log_path(&self) -> PathBuf {
        self.proj.path().join(".tldr/cache/daemon.log")
    }

    /// Client-side `fallback` lines the CLI wrote to the daemon log for `command`.
    fn fallbacks(&self, command: &str) -> usize {
        fs::read_to_string(self.log_path())
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["event"] == "fallback" && v["command"] == command)
            .count()
    }

    /// Positive control: the daemon log exists and a routed command (structure) still hits, so
    /// a zero fallback delta below is not a log that nobody can write.
    fn assert_daemon_serves(&self) {
        let p = self.project();
        let hits_before = self.hits();
        self.run(&["structure", p.as_str(), "-f", "json"], true);
        assert!(
            self.hits() > hits_before,
            "control: structure did not hit the warmed cache"
        );
        assert!(
            self.log_path().is_file(),
            "control: the daemon log {} does not exist",
            self.log_path().display()
        );
    }

    /// `args` writes no `fallback` line for `command` and prints what a cold run prints.
    fn assert_not_routed(&self, command: &str, args: &[&str]) {
        self.assert_daemon_serves();
        let cold = self.run(args, false);
        let fallbacks_before = self.fallbacks(command);
        let hit = self.run(args, true);
        assert_eq!(
            self.fallbacks(command),
            fallbacks_before,
            "tldr {args:?} sent a request the daemon cannot parse and logged a fallback"
        );
        assert_eq!(
            hit, cold,
            "tldr {args:?}: the daemon route differs from the cold run"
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

// EXPECTED RED before the fix: the client sends `{"cmd":"smells",..}`, the daemon fails to parse
// it (`unknown variant smells`) and the client logs `fallback smells`.
#[test]
fn smells_sends_no_request_the_daemon_cannot_parse() {
    let d = Daemon::start(python_fixture);
    let p = d.project();
    d.assert_not_routed("smells", &["smells", p.as_str(), "-f", "json"]);
}

// EXPECTED RED before the fix: same as smells, for `{"cmd":"complexity",..}`.
#[test]
fn complexity_sends_no_request_the_daemon_cannot_parse() {
    let d = Daemon::start(python_fixture);
    let f = format!("{}/m0.py", d.project());
    d.assert_not_routed(
        "complexity",
        &["complexity", f.as_str(), "helper", "-f", "json"],
    );
}
