//! TRDD-BZCC3PSD - a reader that closes the pipe must never crash a command.
//!
//! `tldr diff a b | head -0` made a dozen commands end with a Rust panic and
//! exit code 101: they print with `println!`, which panics when stdout is a
//! pipe whose reader has gone, and `main` only knew the error that
//! `OutputWriter` returns. A closed pipe is the reader's decision (issue 12),
//! so every command must end with exit 0 and nothing on stderr.
//!
//! Each command runs twice per format: once with an open pipe (it must print
//! something, or the closed run would prove nothing), once with the read end
//! dropped before the child writes.

use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use tempfile::TempDir;

const A_PY: &str = r#"import os
import subprocess
from b import helper


class Box:
    def __init__(self):
        self.items = []
        self.count = 0

    def add(self, x):
        self.items.append(x)
        self.count += 1
        return helper(x)

    def size(self):
        return self.count


def run(cmd):
    f = open(cmd)
    data = f.read()
    return subprocess.call(data, shell=True)


def main(user):
    b = Box()
    b.add(user)
    x = os.system("echo " + user)
    return run(user) + x
"#;

const A2_PY: &str = r#"import os


class Box:
    def __init__(self):
        self.items = []

    def add(self, x):
        self.items.append(x)
        return x


def run(cmd):
    return os.system(cmd)
"#;

const B_PY: &str = r#"def helper(v):
    if v is None:
        raise ValueError("none")
    assert isinstance(v, str)
    return v.strip()
"#;

const TEST_A_PY: &str = r#"from a import Box


def test_add():
    b = Box()
    assert b.add("x") == "x"
"#;

const ERR_TXT: &str = "Traceback (most recent call last):\n  File \"a.py\", line 3, in <module>\n    from b import nothing\nImportError: cannot import name nothing\n";

const LCOV: &str = "TN:\nSF:a.py\nDA:1,1\nDA:2,1\nDA:3,0\nend_of_record\n";

/// Every command that prints a report. `{P}` is the fixture folder.
const COMMANDS: &[&str] = &[
    "tree {P}",
    "structure {P}",
    "logs {P}/err.txt",
    "calls {P}",
    "impact helper {P}",
    "dead {P}",
    "reaching-defs {P}/a.py run",
    "taint {P}/a.py main",
    "available {P}/a.py main",
    "slice {P}/a.py main 28",
    "search helper {P}",
    "context main {P}",
    "smells {P}",
    "extract {P}/a.py",
    "imports {P}/a.py",
    "importers b {P}",
    "complexity {P}/a.py main",
    "churn {P}",
    "debt {P}",
    "health {P}",
    "hubs {P}",
    "whatbreaks helper {P}",
    "patterns {P}",
    "inheritance {P}",
    "change-impact {P}",
    "deps {P}",
    "diagnostics {P}",
    "doctor",
    "references helper {P}",
    "clones {P}",
    "dice {P}/a.py {P}/a2.py",
    "loc {P}",
    "cognitive {P}",
    "halstead {P}",
    "hotspots {P}",
    "warm {P}",
    "stats",
    "surface {P}",
    "contracts {P}/b.py helper",
    "dead-stores {P}/a.py main",
    "chop {P}/a.py main 27 29",
    "body {P}/a.py main",
    "order {P}/a.py",
    "invariants --from-tests {P}/test_a.py {P}/a.py",
    "specs --from-tests {P}/test_a.py",
    "verify {P}",
    "cohesion {P}",
    "temporal {P}",
    "resources {P}/a.py",
    "coupling {P}/a.py {P}/b.py",
    "interface {P}",
    "explain {P}/a.py main",
    "todo {P}",
    "secure {P}",
    "definition {P}/a.py 27 8",
    "diff {P}/a.py {P}/a2.py",
    "api-check {P}",
    "vuln {P}",
    "fix diagnose --source {P}/a.py --error-file {P}/err.txt",
    "fix apply --source {P}/a.py --error-file {P}/err.txt",
    "fix check --file {P}/a.py --test-cmd true",
    "coverage {P}/lcov.info",
    "bugbot check {P}",
    "daemon status --project {P}",
    "daemon list",
    "daemon stop --project {P}",
    "daemon query ping --project {P}",
    "daemon notify {P}/a.py --project {P}",
    "daemon log --project {P}",
    "cache stats --project {P}",
    "cache clear --project {P}",
];

struct Fixture {
    /// Project folder holding the Python files (a git repo with one
    /// uncommitted change, for `bugbot`).
    proj: TempDir,
    /// HOME, cache and registry folder, so no command touches the real ones.
    home: TempDir,
}

fn git(dir: &Path, args: &[&str]) {
    // Hooks are off on purpose: a user's global pre-commit hook must not decide whether this
    // throwaway fixture repository gets its commit.
    // ubs:ignore - `-c` is git's config option, not a shell; argv is fixed literals plus the test's own args.
    let status = Command::new("git")
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("git failed to run");
    assert!(status.success(), "git {args:?} failed");
}

fn fixture() -> Fixture {
    let proj = TempDir::new().expect("temp dir");
    let home = TempDir::new().expect("temp dir");
    let dir = proj.path();
    for (name, text) in [
        ("a.py", A_PY),
        ("a2.py", A2_PY),
        ("b.py", B_PY),
        ("test_a.py", TEST_A_PY),
        ("err.txt", ERR_TXT),
        ("lcov.info", LCOV),
    ] {
        fs::write(dir.join(name), text).expect("write fixture");
    }
    git(dir, &["init", "-q"]);
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "--no-verify", "-m", "init"]);
    // An uncommitted change for `bugbot check`.
    let changed = format!("{A_PY}\n\ndef extra(z):\n    return z + 1\n");
    fs::write(dir.join("a.py"), changed).expect("write change");
    Fixture { proj, home }
}

fn tldr(fx: &Fixture) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_tldr"));
    cmd.env("HOME", fx.home.path())
        .env("XDG_CACHE_HOME", fx.home.path())
        .env("TLDR_DAEMON_REGISTRY_DIR", fx.home.path())
        .env_remove("RUST_BACKTRACE")
        .current_dir(fx.proj.path());
    cmd
}

fn split(template: &str, fx: &Fixture) -> Vec<String> {
    let dir = fx.proj.path().to_string_lossy().into_owned();
    template
        .split_whitespace()
        .map(|word| word.replace("{P}", &dir))
        .collect()
}

/// Run with stdout piped and read to the end: the command's normal answer.
fn run_open(fx: &Fixture, format: &str, args: &[String]) -> Output {
    tldr(fx)
        .args(["-f", format])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("tldr failed to run")
}

/// Run with stdout wired to a pipe whose read end is already closed, so the
/// first write fails with EPIPE whatever the timing (`std::io::pipe`,
/// Rust 1.87 and later).
fn run_closed(fx: &Fixture, format: &str, args: &[String]) -> Output {
    let (reader, writer) = std::io::pipe().expect("pipe");
    drop(reader);
    tldr(fx)
        .args(["-f", format])
        .args(args)
        .stdin(Stdio::null())
        .stdout(writer)
        .stderr(Stdio::piped())
        .output()
        .expect("tldr failed to run")
}

/// Every report-printing command ends with exit 0 and no panic when the
/// reader of stdout has gone, in JSON and in text.
#[test]
fn every_command_survives_a_closed_stdout() {
    let fx = fixture();
    let mut failures: Vec<String> = Vec::new();
    let mut checked = 0usize;
    for template in COMMANDS {
        let args = split(template, &fx);
        let mut printed_json = false;
        for format in ["json", "text"] {
            let open = run_open(&fx, format, &args);
            if open.stdout.is_empty() {
                // Nothing to lose by a closed pipe in this format (the
                // answer goes to stderr); JSON must still print, below.
                continue;
            }
            if format == "json" {
                printed_json = true;
            }
            checked += 1;
            let closed = run_closed(&fx, format, &args);
            let stderr = String::from_utf8_lossy(&closed.stderr);
            if closed.status.code() != Some(0) || stderr.contains("panicked") {
                failures.push(format!(
                    "{format} {template}: exit {:?}, stderr: {}",
                    closed.status.code(),
                    stderr.trim()
                ));
            }
        }
        assert!(
            printed_json,
            "{template}: the open-pipe JSON run printed nothing, so the closed run proves nothing"
        );
    }
    assert!(
        checked >= COMMANDS.len() * 3 / 2,
        "only {checked} closed runs were checked"
    );
    assert!(
        failures.is_empty(),
        "{} of {checked} closed-stdout runs failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// `daemon start --foreground` prints one startup line. A closed stdout must
/// not stop the daemon: it serves requests as before.
#[test]
fn foreground_daemon_keeps_running_with_a_closed_stdout() {
    let fx = fixture();
    let project = fx.proj.path().to_string_lossy().into_owned();
    let (reader, writer) = std::io::pipe().expect("pipe");
    drop(reader);
    let mut child = tldr(&fx)
        .args(["daemon", "start", "--foreground", "--project", &project])
        .stdin(Stdio::null())
        .stdout(writer)
        .stderr(Stdio::piped())
        .spawn()
        .expect("daemon failed to start");

    // The daemon answers `status` while it runs.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut running = false;
    while Instant::now() < deadline {
        if child.try_wait().expect("try_wait").is_some() {
            break;
        }
        let status = run_open(&fx, "json", &split("daemon status --project {P}", &fx));
        if String::from_utf8_lossy(&status.stdout).contains("\"running\"") {
            running = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    // Hold a moment longer: the startup line is printed before the loop.
    std::thread::sleep(Duration::from_millis(500));
    let still_alive = child.try_wait().expect("try_wait").is_none();

    // Stop it the way a user does, then reap the process this test started.
    let _ = run_open(&fx, "json", &split("daemon stop --project {P}", &fx));
    if still_alive {
        std::thread::sleep(Duration::from_millis(500));
        let _ = child.kill();
    }
    let output = child.wait_with_output().expect("daemon failed to finish");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        running && still_alive,
        "the daemon stopped because its stdout was closed (running={running}, alive={still_alive}), stderr: {stderr}"
    );
    assert!(!stderr.contains("panicked"), "daemon panicked: {stderr}");
}
