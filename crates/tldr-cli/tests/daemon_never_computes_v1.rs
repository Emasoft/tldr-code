//! 3b stage 1 (TRDD-H5A8IN11, spec H5A8IN11-3b-never-computing.md): the served daemon never
//! computes. `tldr daemon start` builds the daemon with `ComputeMode::Never`, so every request,
//! flagged `cache_only` or not, is answered from the cache or with status `miss`; semantic
//! search is refused; and a request with no language never walks the tree to find one. Each
//! test starts its own foreground daemon with private TMPDIR / registry / governor dirs.
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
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

/// `files` Python modules of `fns` functions each (same shape as governor_router_v1.rs).
fn write_fixture(dir: &Path, files: usize, fns: usize) {
    fs::create_dir_all(dir).unwrap();
    for i in 0..files {
        let mut src = String::new();
        for j in 0..fns {
            src.push_str(&format!(
                "def f_{i}_{j}(a, b):\n    x = a + b\n    if x > {j}:\n        return helper_{j}(x)\n    return x\n\n"
            ));
        }
        fs::write(dir.join(format!("m{i}.py")), src).unwrap();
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
    fn start() -> Self {
        // /tmp, not the default TMPDIR: a unix socket path is limited to about 100 bytes.
        let tmp = TempDir::new_in("/tmp").unwrap();
        let gov = TempDir::new().unwrap();
        let proj = TempDir::new().unwrap();
        write_fixture(proj.path(), 3, 5);
        Self::start_with(tmp, gov, proj)
    }

    fn start_with(tmp: TempDir, gov: TempDir, proj: TempDir) -> Self {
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

    /// A `tldr` invocation that sees this daemon (same TMPDIR) and this governor dir.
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

    fn raw(&self, json: &str) -> Value {
        raw(&self.sock, json)
    }

    fn log(&self) -> String {
        fs::read_to_string(self.proj.path().join(".tldr/cache/daemon.log")).unwrap_or_default()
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

fn is_miss(v: &Value) -> bool {
    v.get("status").and_then(Value::as_str) == Some("miss")
}

fn short(v: &Value) -> String {
    v.to_string().chars().take(200).collect()
}

// 4.1. EXPECTED RED on HEAD (runtime): a request WITHOUT `cache_only` is computed by the served
// daemon. EXPECTED GREEN: every heavy command answers `miss` (the reworded text), a second
// pass still misses, and the cache never served a hit (nothing was inserted).
#[test]
fn served_raw_requests_without_the_flag_miss_and_store_nothing() {
    let d = Daemon::start();
    let p = d.project();
    let f = d.proj.path().join("m0.py").to_str().unwrap().to_string();
    let requests = vec![
        format!(r#"{{"cmd":"structure","path":"{p}","language":"python"}}"#),
        format!(r#"{{"cmd":"tree","path":"{p}"}}"#),
        r#"{"cmd":"search","pattern":"def","max_results":5}"#.to_string(),
        format!(r#"{{"cmd":"enriched_search","query":"helper","root":"{p}","language":"python"}}"#),
        format!(r#"{{"cmd":"extract","file":"{f}"}}"#),
        r#"{"cmd":"context","entry":"f_0_0","depth":2,"language":"python"}"#.to_string(),
        format!(r#"{{"cmd":"cfg","file":"{f}","function":"f_0_0"}}"#),
        format!(r#"{{"cmd":"dfg","file":"{f}","function":"f_0_0"}}"#),
        format!(r#"{{"cmd":"slice","file":"{f}","function":"f_0_0","line":3}}"#),
        format!(r#"{{"cmd":"calls","path":"{p}","language":"python"}}"#),
        r#"{"cmd":"impact","func":"f_0_0","depth":2,"language":"python"}"#.to_string(),
        format!(r#"{{"cmd":"dead","path":"{p}","language":"python"}}"#),
        format!(r#"{{"cmd":"arch","path":"{p}","language":"python"}}"#),
        format!(r#"{{"cmd":"imports","file":"{f}"}}"#),
        format!(r#"{{"cmd":"importers","module":"m0","path":"{p}","language":"python"}}"#),
        format!(r#"{{"cmd":"change_impact","files":["{f}"],"language":"python"}}"#),
        r#"{"cmd":"warm","language":"python"}"#.to_string(),
    ];
    for pass in 1..=2 {
        for req in &requests {
            let reply = d.raw(req);
            assert!(
                is_miss(&reply),
                "pass {pass}: an unflagged request was not answered with status miss: {req} -> {}",
                short(&reply)
            );
            let text = reply["error"].as_str().unwrap_or_default();
            assert!(
                text.contains("never computes"),
                "the miss text does not name the never-computing daemon: {text}"
            );
        }
    }
    let status = d.raw(r#"{"cmd":"status"}"#);
    assert_eq!(
        status["salsa_stats"]["hits"].as_u64(),
        Some(0),
        "the daemon served a cache hit, so something filled it: {status}"
    );
}

// 4.4. EXPECTED RED on HEAD (runtime): with the flag the answer is `miss`, without it the daemon
// builds (or, without the `semantic` feature, reports a missing feature). EXPECTED GREEN: an
// explicit refusal in both forms, whatever the cargo features.
#[test]
fn semantic_is_refused_explicitly() {
    let d = Daemon::start();
    for req in [
        r#"{"cmd":"semantic","query":"x"}"#,
        r#"{"cmd":"semantic","query":"x","cache_only":true}"#,
    ] {
        let reply = d.raw(req);
        assert_eq!(
            reply["status"].as_str(),
            Some("error"),
            "{req} -> {}",
            short(&reply)
        );
        let text = reply["error"].as_str().unwrap_or_default();
        assert!(
            text.contains("never-computing daemon"),
            "{req}: the refusal does not name the never-computing daemon: {text}"
        );
    }
}

/// Puts the permissions of a folder back when dropped, so the TempDir can be removed.
struct RestoreMode(PathBuf);
impl Drop for RestoreMode {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
    }
}

// 4.8. A request with no language must not walk the tree to find one. The fixture has a folder
// the walk cannot open. EXPECTED RED on HEAD: the plain request is computed (a result, not a
// miss). EXPECTED GREEN: it misses and the log has no "could not be opened" warn
// (`served_language` answers `None` under Never, before any walk).
#[test]
fn a_served_plain_request_without_language_does_not_walk() {
    assert_no_walk(|p| {
        vec![
            format!(r#"{{"cmd":"calls","path":"{p}"}}"#),
            format!(r#"{{"cmd":"enriched_search","query":"helper","root":"{p}"}}"#),
        ]
    });
}

// Same fixture, `cache_only` form. EXPECTED RED on HEAD: it answers a miss only AFTER
// `Language::from_directory` walked the tree, so the log carries the "could not be opened" warn
// (this is the form that separates `served_language` from the bare `cache_only ||= Never` line).
#[test]
fn a_served_cache_only_request_without_language_does_not_walk() {
    assert_no_walk(|p| {
        vec![
            format!(r#"{{"cmd":"calls","path":"{p}","cache_only":true}}"#),
            format!(
                r#"{{"cmd":"enriched_search","query":"helper","root":"{p}","cache_only":true}}"#
            ),
        ]
    });
}

fn assert_no_walk(requests: impl Fn(&str) -> Vec<String>) {
    let tmp = TempDir::new_in("/tmp").unwrap();
    let gov = TempDir::new().unwrap();
    let proj = TempDir::new().unwrap();
    write_fixture(proj.path(), 3, 5);
    let locked = proj.path().join("locked");
    fs::create_dir_all(&locked).unwrap();
    fs::write(locked.join("x.py"), "def hidden():\n    return 1\n").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let _restore_early = RestoreMode(locked.clone());
    if fs::read_dir(&locked).is_ok() {
        // Running as a user the mode does not bind (root): the fixture cannot make a walk fail.
        return;
    }
    let d = Daemon::start_with(tmp, gov, proj);
    // Declared after `d`, so it drops first: the folder is readable again when `d` removes it.
    let _restore = RestoreMode(locked.clone());
    let p = d.project();
    for req in requests(&p) {
        let reply = d.raw(&req);
        assert!(is_miss(&reply), "{req} was not a miss: {}", short(&reply));
    }
    let log = d.log();
    assert!(
        !log.contains("could not be opened"),
        "a language-less request on the served daemon walked the tree: {log}"
    );
}

// Stopgap of 2.5. EXPECTED RED on HEAD: `tldr warm` on a live daemon prints success and exits 0
// whatever the daemon answered. EXPECTED GREEN: the daemon answers `miss` to warm, so `tldr
// warm` (text, json, and `-b`) exits non-zero, says why on stderr, and prints no success text.
#[test]
fn tldr_warm_reports_the_daemon_miss_and_exits_non_zero() {
    let d = Daemon::start();
    let p = d.project();
    let runs: Vec<Vec<&str>> = vec![
        vec!["warm", p.as_str()],
        vec!["warm", p.as_str(), "-f", "json"],
        vec!["warm", p.as_str(), "-b"],
        vec!["warm", p.as_str(), "-b", "-f", "json"],
    ];
    for args in runs {
        let out = d.tldr().args(&args).output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        assert!(
            !out.status.success(),
            "{args:?} exited 0 although the daemon refused to warm; stdout: {stdout}"
        );
        assert!(
            stderr.contains("never computes"),
            "{args:?}: stderr does not carry the daemon miss text: {stderr}"
        );
        assert!(
            !stdout.contains("Warm command sent")
                && !stdout.contains("Warming daemon query caches")
                && !stdout.contains("\"status\": \"ok\"")
                && !stdout.contains("\"status\":\"ok\""),
            "{args:?}: success text on stdout: {stdout}"
        );
    }
}
