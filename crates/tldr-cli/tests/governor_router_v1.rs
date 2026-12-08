//! governor-router-cache-only-v1 (TRDD-H5A8IN11 phase 3, step R): a process inside a grant never
//! makes the per-project daemon compute. Each test starts its own foreground daemon with an
//! isolated TMPDIR (the socket lives there), registry dir and governor dir, so no test touches
//! real machine state; every daemon is shut down when its test ends.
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

/// A running foreground daemon for `proj`, with private TMPDIR / registry / governor dirs.
struct Daemon {
    child: Child,
    tmp: TempDir,
    gov: TempDir,
    proj: TempDir,
    sock: PathBuf,
}

/// `files` Python modules of `fns` functions each (same shape as governor_cli_v1.rs).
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
        tldr_in(self.tmp.path(), self.gov.path())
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

fn tldr_in(tmp: &Path, gov: &Path) -> Command {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("tldr"));
    cmd.env("TMPDIR", tmp)
        .env("TLDR_DAEMON_REGISTRY_DIR", tmp)
        .env("TLDR_GOVERNOR_DIR", gov)
        .env_remove("TLDR_MAX_WORKERS")
        .env_remove("TLDR_MAX_THREADS_PER_JOB")
        .env_remove("TLDR_QUEUE_TIMEOUT")
        .env_remove("TLDR_GOVERNOR_TRACE")
        .timeout(Duration::from_secs(120));
    cmd
}

fn is_miss(v: &Value) -> bool {
    v.get("status").and_then(Value::as_str) == Some("miss")
}

// (a) EXPECTED RED on HEAD (runtime): the daemon ignores `cache_only`, computes, and answers
// with a result (or fills the cache), so no request answers status "miss".
// EXPECTED GREEN: every heavy command answers "miss" on a cold cache, and a second pass still
// misses (nothing was inserted by the first).
#[test]
fn a_cache_only_request_on_a_cold_daemon_misses_and_never_fills_the_cache() {
    let d = Daemon::start();
    let p = d.project();
    let f = d.proj.path().join("m0.py").to_str().unwrap().to_string();
    let requests = vec![
        format!(r#"{{"cmd":"structure","path":"{p}","language":"python","cache_only":true}}"#),
        format!(r#"{{"cmd":"tree","path":"{p}","cache_only":true}}"#),
        r#"{"cmd":"search","pattern":"def","max_results":5,"cache_only":true}"#.to_string(),
        format!(
            r#"{{"cmd":"enriched_search","query":"helper","root":"{p}","language":"python","cache_only":true}}"#
        ),
        format!(r#"{{"cmd":"extract","file":"{f}","cache_only":true}}"#),
        r#"{"cmd":"context","entry":"f_0_0","depth":2,"language":"python","cache_only":true}"#
            .to_string(),
        format!(r#"{{"cmd":"cfg","file":"{f}","function":"f_0_0","cache_only":true}}"#),
        format!(r#"{{"cmd":"dfg","file":"{f}","function":"f_0_0","cache_only":true}}"#),
        format!(r#"{{"cmd":"slice","file":"{f}","function":"f_0_0","line":3,"cache_only":true}}"#),
        format!(r#"{{"cmd":"calls","path":"{p}","language":"python","cache_only":true}}"#),
        r#"{"cmd":"impact","func":"f_0_0","depth":2,"language":"python","cache_only":true}"#
            .to_string(),
        format!(r#"{{"cmd":"dead","path":"{p}","language":"python","cache_only":true}}"#),
        format!(r#"{{"cmd":"arch","path":"{p}","language":"python","cache_only":true}}"#),
        format!(r#"{{"cmd":"imports","file":"{f}","cache_only":true}}"#),
        format!(
            r#"{{"cmd":"importers","module":"m0","path":"{p}","language":"python","cache_only":true}}"#
        ),
        format!(
            r#"{{"cmd":"change_impact","files":["{f}"],"language":"python","cache_only":true}}"#
        ),
        r#"{"cmd":"warm","language":"python","cache_only":true}"#.to_string(),
    ];
    for pass in 1..=2 {
        for req in &requests {
            let reply = d.raw(req);
            assert!(
                is_miss(&reply),
                "pass {pass}: cache_only request was not answered with status miss: {req} -> {}",
                reply.to_string().chars().take(200).collect::<String>()
            );
        }
    }
}

// Control, changed by 3b stage 1 (TRDD-H5A8IN11): the daemon this harness serves never computes,
// so a request WITHOUT the flag no longer fills the cache. It answers a miss, the flagged
// request for the same key still misses, and the cache never served a hit. (The old control,
// "a plain request fills what a cache_only request reads", has a stage 2 twin: the front fills
// the cache through `put_entries`. Until then a hit is covered by a unit test in daemon.rs.)
#[test]
fn control_a_request_without_the_flag_no_longer_fills_the_cache() {
    let d = Daemon::start();
    let p = d.project();
    let plain = format!(r#"{{"cmd":"structure","path":"{p}","language":"python"}}"#);
    let flagged =
        format!(r#"{{"cmd":"structure","path":"{p}","language":"python","cache_only":true}}"#);
    let first = d.raw(&plain);
    assert!(
        is_miss(&first),
        "a served daemon must not compute a plain request: {}",
        first.to_string().chars().take(200).collect::<String>()
    );
    let second = d.raw(&flagged);
    assert!(
        is_miss(&second),
        "the plain request must not have filled the slot: {}",
        second.to_string().chars().take(200).collect::<String>()
    );
    let status = d.raw(r#"{"cmd":"status"}"#);
    assert_eq!(
        status["salsa_stats"]["hits"].as_u64(),
        Some(0),
        "the daemon served a cache hit, so something filled it: {status}"
    );
}

// (b) EXPECTED RED on HEAD (runtime): a governed `tldr structure` inside its grant routes to
// the daemon, the daemon computes and caches, so the log has no "daemon cache miss" fallback
// and the cache-only probe afterwards hits. EXPECTED GREEN: the CLI asked cache-only, got a
// miss, logged the fallback, computed in its own grant; the daemon cache is still empty and the
// stdout is byte-identical to a run with no daemon at all.
#[test]
fn a_governed_run_with_a_live_daemon_computes_in_its_own_grant() {
    let d = Daemon::start();
    let p = d.project();
    let no_daemon_tmp = TempDir::new_in("/tmp").unwrap();
    let no_daemon_gov = TempDir::new().unwrap();
    let baseline = tldr_in(no_daemon_tmp.path(), no_daemon_gov.path())
        .args(["structure", &p, "-f", "json"])
        .output()
        .unwrap();
    assert!(baseline.status.success(), "baseline run failed");

    let governed = d
        .tldr()
        .args(["structure", &p, "-f", "json"])
        .output()
        .unwrap();
    assert!(governed.status.success(), "governed run failed");
    assert_eq!(
        governed.stdout, baseline.stdout,
        "stdout differs from a run with no daemon"
    );

    let log = d.log();
    assert!(
        log.contains("daemon cache miss"),
        "the CLI never logged the cache-only miss fallback; daemon log: {log}"
    );
    let probe = d.raw(&format!(
        r#"{{"cmd":"structure","path":"{p}","language":"python","cache_only":true}}"#
    ));
    assert!(
        is_miss(&probe),
        "the daemon cache was filled by a governed run: {}",
        probe.to_string().chars().take(200).collect::<String>()
    );
    let status = d.raw(r#"{"cmd":"status"}"#);
    assert_eq!(
        status["salsa_stats"]["hits"].as_u64(),
        Some(0),
        "the daemon served a cache hit, so something filled it: {status}"
    );
}

// (c) EXPECTED RED on HEAD (runtime): the Status reply has no `cache_only` field.
// EXPECTED GREEN: it is `true`, the capability probe a router inside a grant reads.
#[test]
fn status_declares_the_cache_only_capability() {
    let d = Daemon::start();
    let status = d.raw(r#"{"cmd":"status"}"#);
    assert_eq!(
        status.get("cache_only"),
        Some(&Value::Bool(true)),
        "status does not declare cache_only: {status}"
    );
}
