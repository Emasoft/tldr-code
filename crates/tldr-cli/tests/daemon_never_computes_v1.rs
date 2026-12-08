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

// 4.2 (3b stage 2). `tldr warm` on a live served daemon is ONE heavy front job: it computes in
// its own grant (a compute-only daemon instance in the front process) and hands the entries to
// the served daemon with `put_entries`. EXPECTED RED on HEAD (stage 1): the daemon answers the
// Warm with `miss`, `tldr warm` exits non-zero, and the status has no `cache_guard`. The trace
// line count (one heavy start, one end) is the same on HEAD and does not discriminate; the
// discriminating assertions are the exit code, `cache_guard.entries > 0`, a structure hit, and a
// daemon log that names `put_entries` and has no `warm` request (the daemon computed nothing).
#[test]
fn tldr_warm_is_one_heavy_front_job_and_fills_the_daemon() {
    let d = Daemon::start();
    let p = d.project();
    let trace = d.gov.path().join("warm-trace.log");
    let out = d
        .tldr()
        .args(["warm", p.as_str(), "-f", "json"])
        .env("TLDR_GOVERNOR_TRACE", &trace)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        out.status.success(),
        "tldr warm failed; stdout: {stdout}; stderr: {stderr}"
    );
    let report: Value = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
    assert!(
        report["entries_stored"].as_u64().unwrap_or(0) > 0,
        "tldr warm stored nothing: {stdout}"
    );
    let lines = fs::read_to_string(&trace).unwrap_or_default();
    let starts: Vec<&str> = lines.lines().filter(|l| l.starts_with("start ")).collect();
    let ends: Vec<&str> = lines.lines().filter(|l| l.starts_with("end ")).collect();
    assert_eq!(starts.len(), 1, "expected one front job: {lines}");
    assert!(starts[0].contains("lane=heavy"), "not a heavy job: {lines}");
    assert_eq!(ends.len(), 1, "expected one job end: {lines}");

    let status = d.raw(r#"{"cmd":"status"}"#);
    assert!(
        status["cache_guard"]["entries"].as_u64().unwrap_or(0) > 0,
        "the served daemon holds no warmed entry: {status}"
    );
    let log = d.log();
    assert!(
        log.contains("put_entries"),
        "no put_entries in the daemon log: {log}"
    );
    assert!(
        !log.contains(r#""command":"warm""#),
        "the served daemon was sent a warm request: {log}"
    );
}

// Key agreement (3b stage 2, TRDD-CUGF3G0B): after `tldr warm`, a request of the CLI shape
// (`params_with_path_lang`: `path` + the detected `language`) that names the project by the
// CANONICAL path the served daemon uses (start.rs canonicalizes it; the warm keys use it) HITS the
// warmed entries, and so do the plain `tldr structure`, `tldr extract` and `tldr calls` commands
// given the path AS TYPED (the client router canonicalizes `path` / `file` before routing; on
// macOS the TempDir sits under `/var/...`, a symlink of the canonical `/private/var/...`).
// A hit is proven per command by two things: `salsa_stats.hits` rose, and the CLI wrote no new
// `fallback` line for that command (a hit the CLI cannot decode still counts as a daemon hit,
// then falls back: that is the old `calls` slot). EXPECTED RED before CUGF3G0B: the raw spelling
// misses (the keys hash the path string) and `calls` misses on every spelling (the warmed slot
// held the compat `ProjectCallGraph` and was not sent).
#[test]
fn warmed_entries_hit_a_canonical_path_request() {
    let d = Daemon::start();
    let p = d.project();
    let out = d.tldr().args(["warm", p.as_str()]).output().unwrap();
    assert!(
        out.status.success(),
        "tldr warm failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let canonical = d.proj.path().canonicalize().unwrap();
    let cp = canonical.to_str().unwrap();
    let f = canonical.join("m0.py");
    let f = f.to_str().unwrap();
    for req in [
        format!(r#"{{"cmd":"structure","path":"{cp}","language":"python"}}"#),
        format!(r#"{{"cmd":"structure","path":"{f}","language":"python"}}"#),
        format!(r#"{{"cmd":"extract","file":"{f}"}}"#),
        format!(r#"{{"cmd":"imports","file":"{f}"}}"#),
    ] {
        let reply = d.raw(&req);
        assert!(
            !is_miss(&reply) && reply.get("error").is_none(),
            "a CLI-shaped request missed the warmed entry: {req} -> {}",
            short(&reply)
        );
    }
    // The warmed calls slot holds the shape the Calls handler serves and the CLI decodes.
    let calls = d.raw(&format!(
        r#"{{"cmd":"calls","path":"{cp}","language":"python"}}"#
    ));
    assert!(
        !is_miss(&calls) && calls.get("error").is_none(),
        "the warmed calls slot missed: {}",
        short(&calls)
    );
    let payload = calls.get("result").unwrap_or(&calls);
    for field in ["root", "nodes", "edges", "total_edges", "shown_edges"] {
        assert!(
            payload.get(field).is_some(),
            "the warmed calls slot is not a CallGraphOutput (no {field}): {}",
            short(&calls)
        );
    }

    // The plain CLI commands, path typed raw.
    let raw = d.project();
    if cfg!(target_os = "macos") {
        assert_ne!(
            raw, cp,
            "the fixture path is already canonical: the raw-spelling case is not exercised"
        );
    }
    let raw_file = format!("{raw}/m0.py");
    for (command, args) in [
        ("structure", vec!["structure", raw.as_str()]),
        ("extract", vec!["extract", raw_file.as_str()]),
        ("calls", vec!["calls", raw.as_str()]),
    ] {
        let hits_before = hits(&d);
        let fallbacks_before = fallbacks(&d, command);
        let out = d.tldr().args(&args).output().unwrap();
        assert!(
            out.status.success(),
            "tldr {command} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let fallbacks_after = fallbacks(&d, command);
        assert_eq!(
            fallbacks_after,
            fallbacks_before,
            "tldr {command} {raw} fell back to computing: {}",
            d.log()
        );
        assert!(
            hits(&d) > hits_before,
            "tldr {command} {raw} did not hit the served daemon cache"
        );
    }
}

/// Cache hits the served daemon counted so far.
fn hits(d: &Daemon) -> u64 {
    d.raw(r#"{"cmd":"status"}"#)["salsa_stats"]["hits"]
        .as_u64()
        .unwrap_or(0)
}

/// Client-side `fallback` lines the CLI wrote to the daemon log for `command`.
fn fallbacks(d: &Daemon, command: &str) -> usize {
    d.log()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["event"] == "fallback" && v["command"] == command)
        .count()
}

// TRDD-CUGF3G0B (coordinator order): a cache hit prints byte for byte what a cold run (no daemon
// reachable) prints for the same command line, in JSON and in text, with the path typed raw
// two ways: absolute through a symlink (`/var/...` on macOS, the TempDir spelling) and RELATIVE
// (`.` / `m0.py`, cwd = the project). Each hit is checked to be a hit (hits rose, no new
// `fallback` line), so the comparison is not two cold runs. EXPECTED RED before the client fix:
// the hit carries the canonical root (`/private/var/...`) the warm keyed on; `structure -f text`
// also lost every function (now never served); a bare `tldr extract m0.py` never reached the
// daemon (empty parent).
#[test]
fn a_warm_hit_prints_what_a_cold_run_prints() {
    let d = Daemon::start();
    let raw = d.project();
    let raw_file = format!("{raw}/m0.py");
    // (command, args, run in the project folder)
    let mut runs: Vec<(&str, Vec<&str>, bool)> = Vec::new();
    for fmt in ["json", "text"] {
        runs.push((
            "structure",
            vec!["structure", raw.as_str(), "-f", fmt],
            false,
        ));
        runs.push((
            "extract",
            vec!["extract", raw_file.as_str(), "-f", fmt],
            false,
        ));
        runs.push(("calls", vec!["calls", raw.as_str(), "-f", fmt], false));
        runs.push(("structure", vec!["structure", ".", "-f", fmt], true));
        runs.push(("extract", vec!["extract", "m0.py", "-f", fmt], true));
        runs.push(("calls", vec!["calls", ".", "-f", fmt], true));
    }

    // Cold: a TMPDIR / registry where no daemon lives, so every command computes itself.
    let nowhere = TempDir::new_in("/tmp").unwrap();
    let mut cold = Vec::new();
    for (command, args, in_project) in &runs {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("tldr"));
        cmd.env("TMPDIR", nowhere.path())
            .env("TLDR_DAEMON_REGISTRY_DIR", nowhere.path())
            .env("TLDR_GOVERNOR_DIR", d.gov.path())
            .env_remove("TLDR_MAX_WORKERS")
            .env_remove("TLDR_MAX_THREADS_PER_JOB")
            .env_remove("TLDR_QUEUE_TIMEOUT")
            .env_remove("TLDR_GOVERNOR_TRACE")
            .timeout(Duration::from_secs(120))
            .args(args);
        if *in_project {
            cmd.current_dir(d.proj.path());
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "cold tldr {command} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        cold.push(String::from_utf8_lossy(&out.stdout).to_string());
    }

    let out = d.tldr().args(["warm", raw.as_str()]).output().unwrap();
    assert!(
        out.status.success(),
        "tldr warm failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    for ((command, args, in_project), cold_stdout) in runs.iter().zip(&cold) {
        let hits_before = hits(&d);
        let fallbacks_before = fallbacks(&d, command);
        let mut cmd = d.tldr();
        cmd.args(args);
        if *in_project {
            cmd.current_dir(d.proj.path());
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "hit tldr {command} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        // `structure -f text` is never served from the daemon (structure.rs: the JSON payload
        // cannot carry `functions` / `methods`), so it must not touch the cache at all.
        let served = !(*command == "structure" && args.contains(&"text"));
        if served {
            assert_eq!(
                fallbacks(&d, command),
                fallbacks_before,
                "tldr {args:?} (in project: {in_project}) did not hit"
            );
            assert!(
                hits(&d) > hits_before,
                "tldr {args:?} (in project: {in_project}) did not hit"
            );
        } else {
            assert_eq!(hits(&d), hits_before, "tldr {args:?} was served");
        }
        let hit_stdout = String::from_utf8_lossy(&out.stdout).to_string();
        assert_eq!(
            hit_stdout, *cold_stdout,
            "tldr {args:?} (in project: {in_project}): the cache hit printed something else than the cold run"
        );
    }
}

/// The `cache_guard` of the served daemon (3b stage 2): its identity and current revision.
fn guard(d: &Daemon) -> Value {
    let status = d.raw(r#"{"cmd":"status"}"#);
    let g = status["cache_guard"].clone();
    assert!(g.is_object(), "the status carries no cache_guard: {status}");
    g
}

fn put(d: &Daemon, g: &Value, revision: u64, args_hash: u64) -> Value {
    let req = serde_json::json!({
        "cmd": "put_entries",
        "daemon_id": g["daemon_id"],
        "build_id": g["build_id"],
        "schema_version": g["schema_version"],
        "expected_revision": revision,
        "entries": [{
            "key": {"query_name": "structure", "args_hash": args_hash, "language": "python"},
            "value": {"root": "x", "files": []},
            "input_hashes": [7]
        }]
    });
    d.raw(&req.to_string())
}

// 4.3. A Notify between the front read of the revision and its put drops the put: the entries
// were computed from files that may have changed. EXPECTED RED on HEAD: no `cache_guard`, no
// `put_entries` command. EXPECTED GREEN: stale + 0 stored; control with the fresh revision
// stores 1.
#[test]
fn put_after_notify_stores_zero_entries() {
    let d = Daemon::start();
    let g = guard(&d);
    let r = g["revision"].as_u64().unwrap();
    let f = d.proj.path().join("m0.py");
    let notify = serde_json::json!({"cmd": "notify", "file": f});
    d.raw(&notify.to_string());
    let reply = put(&d, &g, r, 1);
    assert_eq!(reply["status"].as_str(), Some("stale"), "{}", short(&reply));
    assert_eq!(reply["stored"].as_u64(), Some(0), "{}", short(&reply));
    assert_eq!(guard(&d)["entries"].as_u64(), Some(0));

    // Control: the revision read after the Notify is accepted.
    let fresh = guard(&d);
    let reply = put(&d, &fresh, fresh["revision"].as_u64().unwrap(), 1);
    assert_eq!(reply["status"].as_str(), Some("ok"), "{}", short(&reply));
    assert_eq!(reply["stored"].as_u64(), Some(1), "{}", short(&reply));
    assert_eq!(guard(&d)["entries"].as_u64(), Some(1));
}

// 4.6. A put whose identity does not match the served daemon (another daemon, another build,
// another cache schema) is refused whole. EXPECTED RED on HEAD: no `cache_guard`, no command.
#[test]
fn put_entries_with_wrong_identity_is_refused() {
    let d = Daemon::start();
    let g = guard(&d);
    let r = g["revision"].as_u64().unwrap();
    let id = g["daemon_id"].as_u64().unwrap();
    let schema = g["schema_version"].as_u64().unwrap();
    for (field, value) in [
        ("daemon_id", serde_json::json!(id.wrapping_add(1))),
        ("build_id", serde_json::json!("another-build")),
        ("schema_version", serde_json::json!(schema + 1)),
    ] {
        let mut wrong = g.clone();
        wrong[field] = value;
        let reply = put(&d, &wrong, r, 2);
        assert_eq!(
            reply["status"].as_str(),
            Some("stale"),
            "wrong {field} accepted: {}",
            short(&reply)
        );
        assert_eq!(reply["stored"].as_u64(), Some(0), "{}", short(&reply));
    }
    assert_eq!(guard(&d)["entries"].as_u64(), Some(0));
}
