//! search-named-file-parity-v1 (TRDD-90PAM0Z3): a file NAMED as the search root
//! gives the same answer from the cold CLI and from a running daemon.
//!
//! The CLI computes the language of a named file itself (extension, else the
//! shebang through `resolve_target_language`, else Text) and sends it to the
//! daemon. A served daemon never computes: a client that omits `language` (an
//! older CLI, a raw `daemon query`) gets a miss answer, never a language guessed
//! by the daemon (which once parsed a bash script as Python).
//!
//! These tests spawn a REAL daemon (30-minute idle timeout): the stop guard
//! below is mandatory and runs on failure too. The fixture lives in a temp
//! folder; the cold run happens BEFORE the daemon starts, so a "daemon" run that
//! silently fell back to direct compute cannot pass unnoticed: the daemon log must
//! show the request.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const PY_SCRIPT: &[u8] =
    b"#!/usr/bin/env python3\n\ndef NEEDLE_helper(x):\n    return x + 1\n\ndef other():\n    return 2\n";
const SH_SCRIPT: &[u8] = b"#!/bin/bash\nNEEDLE_fn() {\n  echo NEEDLE\n}\nNEEDLE_fn\n";

/// (file name, content): a binary `.out`, a text `.out`, an extensionless Python
/// script and an extensionless Bash script.
const FILES: [(&str, &[u8]); 4] = [
    ("bin.out", b"\x00\x01NEEDLE\x00"),
    ("t.out", b"first\nthe NEEDLE is here\nlast\n"),
    ("pytool", PY_SCRIPT),
    ("shtool", SH_SCRIPT),
];

/// Stops the daemon of `project` on drop, so it never outlives the test.
struct DaemonStopGuard {
    project: PathBuf,
    registry_dir: PathBuf,
    governor_dir: PathBuf,
}

impl Drop for DaemonStopGuard {
    fn drop(&mut self) {
        let _ = Command::new(env!("CARGO_BIN_EXE_tldr"))
            .args(["daemon", "stop", "--project"])
            .arg(&self.project)
            .env("TLDR_DAEMON_REGISTRY_DIR", &self.registry_dir)
            .env("TLDR_GOVERNOR_DIR", &self.governor_dir)
            .output();
    }
}

fn wait_for_daemon_running(
    project: &Path,
    timeout: Duration,
    registry_dir: &Path,
    governor_dir: &Path,
) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        let out = Command::new(env!("CARGO_BIN_EXE_tldr"))
            .args(["daemon", "status", "--project"])
            .arg(project)
            .env("TLDR_DAEMON_REGISTRY_DIR", registry_dir)
            .env("TLDR_GOVERNOR_DIR", governor_dir)
            .output();
        if let Ok(out) = out {
            let stdout = String::from_utf8_lossy(&out.stdout);
            if stdout.contains("\"status\": \"running\"")
                || stdout.contains("\"status\":\"running\"")
            {
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// Run `tldr` with `args` under `registry_dir` and the private governor slot
/// dir `governor_dir`; return (stdout, exit code).
fn run_tldr(args: &[&str], registry_dir: &Path, governor_dir: &Path) -> (String, Option<i32>) {
    let out = Command::new(env!("CARGO_BIN_EXE_tldr"))
        .args(args)
        .env("TLDR_DAEMON_REGISTRY_DIR", registry_dir)
        .env("TLDR_GOVERNOR_DIR", governor_dir)
        .output()
        .expect("spawn tldr");
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        out.status.code(),
    )
}

/// `tldr search` in `mode` on `file`; the parsed JSON report.
fn search_json(
    mode: &str,
    file: &Path,
    registry_dir: &Path,
    governor_dir: &Path,
) -> serde_json::Value {
    let file = file.to_str().expect("utf-8 path");
    let mut args = vec!["search"];
    match mode {
        "regex" => args.extend_from_slice(&["--regex", "NEEDLE"]),
        "hybrid" => args.extend_from_slice(&["NEEDLE", "--hybrid", "NEEDLE"]),
        _ => args.push("NEEDLE"),
    }
    args.extend_from_slice(&[file, "--no-callgraph", "-f", "json"]);
    let (stdout, code) = run_tldr(&args, registry_dir, governor_dir);
    assert_eq!(code, Some(0), "{mode} {file}: exit code; stdout: {stdout}");
    serde_json::from_str(&stdout).expect("search stdout is a JSON report")
}

struct Fixture {
    _tmp: tempfile::TempDir,
    project: PathBuf,
    cold_registry: tempfile::TempDir,
    daemon_registry: tempfile::TempDir,
    /// Private governor slot dir (`TLDR_GOVERNOR_DIR`) for every tldr this test
    /// spawns: in the shared default pool, jobs of other sessions can hold the
    /// slots, and the cold search then exits 75 ("busy — jobs queued, retry").
    governor: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let tmp = tempfile::Builder::new()
        .prefix("search-named-daemon-")
        .tempdir()
        .expect("fixture tempdir");
    let project = tmp.path().canonicalize().expect("canonicalize fixture");
    std::fs::write(project.join("a.py"), "def a():\n    return 1\n").expect("write a.py");
    for (name, content) in FILES {
        std::fs::write(project.join(name), content).expect("write fixture file");
    }
    Fixture {
        _tmp: tmp,
        project,
        cold_registry: tempfile::Builder::new()
            .prefix("search-named-cold-")
            .tempdir()
            .expect("cold registry"),
        daemon_registry: tempfile::Builder::new()
            .prefix("search-named-daemon-reg-")
            .tempdir()
            .expect("daemon registry"),
        governor: tempfile::Builder::new()
            .prefix("search-named-governor-")
            .tempdir()
            .expect("governor dir"),
    }
}

/// Start the daemon of `fx.project`; the returned guard stops it.
fn start_daemon(fx: &Fixture) -> DaemonStopGuard {
    let registry = fx.daemon_registry.path().to_path_buf();
    let governor = fx.governor.path().to_path_buf();
    // The guard exists BEFORE the start is checked, so a failed start or a failed
    // wait still stops whatever came up.
    let guard = DaemonStopGuard {
        project: fx.project.clone(),
        registry_dir: registry.clone(),
        governor_dir: governor.clone(),
    };
    let (stdout, code) = run_tldr(
        &[
            "daemon",
            "start",
            "--project",
            fx.project.to_str().expect("utf-8"),
        ],
        &registry,
        &governor,
    );
    assert_eq!(code, Some(0), "daemon start failed: {stdout}");
    assert!(
        wait_for_daemon_running(&fx.project, Duration::from_secs(10), &registry, &governor),
        "daemon never became reachable within 10 s"
    );
    guard
}

/// Names and kinds of the result cards, as `name:kind`.
fn card_names(v: &serde_json::Value) -> Vec<String> {
    v["results"]
        .as_array()
        .expect("results array")
        .iter()
        .map(|r| {
            format!(
                "{}:{}",
                r["name"].as_str().unwrap_or(""),
                r["kind"].as_str().unwrap_or("")
            )
        })
        .collect()
}

/// The CLI routed through the daemon returns the cold CLI report, byte for byte
/// as JSON, for a named binary file, `.out` file and extensionless scripts in
/// every mode; the daemon log proves the daemon answered.
#[test]
fn daemon_routed_search_matches_the_cold_cli_for_a_named_file() {
    let fx = fixture();
    let modes = ["bm25", "regex", "hybrid"];

    // Cold first: no daemon exists for this registry.
    let mut cold = Vec::new();
    for (name, _) in FILES {
        for mode in modes {
            cold.push(search_json(
                mode,
                &fx.project.join(name),
                fx.cold_registry.path(),
                fx.governor.path(),
            ));
        }
    }

    let _guard = start_daemon(&fx);
    let registry = fx.daemon_registry.path();

    let mut i = 0;
    for (name, _) in FILES {
        for mode in modes {
            let warm = search_json(mode, &fx.project.join(name), registry, fx.governor.path());
            assert_eq!(warm, cold[i], "{mode} {name}: daemon vs cold CLI report");
            i += 1;
        }
    }

    // The cold reports must carry the content the test is about (a pair of equal
    // empty reports would pass the comparison above).
    let py = &cold[2 * 3];
    assert!(
        card_names(py).iter().any(|n| n == "NEEDLE_helper:function"),
        "python shebang script must give a function card; report: {py}"
    );
    let bin = &cold[0];
    assert_eq!(bin["files_skipped"].as_u64(), Some(1), "report: {bin}");

    // The daemon answered: its request log names every enriched_search call.
    let (log, code) = run_tldr(
        &[
            "daemon",
            "log",
            "--project",
            fx.project.to_str().expect("utf-8"),
            "--command",
            "enriched_search",
            "--format",
            "text",
        ],
        registry,
        fx.governor.path(),
    );
    assert_eq!(code, Some(0), "daemon log: {log}");
    assert!(
        log.matches("enriched_search").count() >= FILES.len() * modes.len(),
        "the daemon log must show one enriched_search per routed call; log: {log}"
    );
}

/// A client that sends no `language` (an older CLI, a raw `daemon query`) gets a
/// miss answer, not cards. Since 3b stage 1 the daemon is served
/// (ComputeMode::Never): it never computes, and `served_language` has no answer
/// for a language-less request, so spec H5A8IN11-3b section 8 Q2 (final: strict
/// miss) makes the daemon reply `status: "miss"` instead of guessing a language.
/// The CLI path always sends the language it detected, so routed searches still
/// equal the cold CLI; the test above checks that.
#[test]
fn raw_daemon_query_without_language_is_answered_with_a_miss() {
    let fx = fixture();
    let _guard = start_daemon(&fx);
    for (name, _) in FILES {
        let params = serde_json::json!({
            "query": "NEEDLE",
            "root": fx.project.join(name),
            "top_k": 10,
            "include_callgraph": false,
            "search_mode": "bm25",
        })
        .to_string();
        let (stdout, code) = run_tldr(
            &[
                "daemon",
                "query",
                "enriched_search",
                "--project",
                fx.project.to_str().expect("utf-8"),
                "--json",
                &params,
                "-f",
                "json",
            ],
            fx.daemon_registry.path(),
            fx.governor.path(),
        );
        assert_eq!(code, Some(0), "{name}: daemon query; stdout: {stdout}");
        let raw: serde_json::Value = serde_json::from_str(&stdout).expect("daemon query JSON");
        // The daemon wraps the report in a `result` envelope on some versions.
        let report = raw.get("result").unwrap_or(&raw);
        assert_eq!(
            report["status"].as_str(),
            Some("miss"),
            "{name}: a language-less raw query must get a miss; daemon: {report}"
        );
        assert!(
            report.get("results").is_none(),
            "{name}: a miss carries no result cards; daemon: {report}"
        );
    }
}
