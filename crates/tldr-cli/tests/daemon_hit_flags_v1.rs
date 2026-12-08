//! TRDD-85SG1M1M: a daemon cache hit prints what a cold run (no daemon reachable) prints for the
//! SAME command line, flags included. The served daemon stores one result per slot, computed with
//! the default flags (`tldr warm`), and the flags below are neither sent nor part of the cache
//! key: `structure --max-results`, `tree --ext` / `-H`, `extract --lang` and the `.h` sibling
//! widening, `imports --lang`. Each test proves three things: the default command line still hits
//! (so the comparison is not two cold runs), the flagged command line prints the cold bytes, and it
//! no longer reads the daemon cache (the client routes only when the flag is at its default).
//! Also: the `Skipped <path>` warnings of a structure hit are spelled as a cold run spells them.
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

/// A Python project: two modules (one with imports and a class), one non-Python file and a
/// hidden folder holding a Python module.
fn python_fixture(dir: &Path) {
    fs::write(
        dir.join("m0.py"),
        "import os\nfrom sys import path\n\nclass A:\n    def m(self):\n        return helper(1)\n\ndef helper(x):\n    return x\n",
    )
    .unwrap();
    fs::write(
        dir.join("m1.py"),
        "import m0\n\ndef other(z):\n    return m0.helper(z)\n",
    )
    .unwrap();
    fs::write(dir.join("m2.py"), "def third():\n    return 3\n").unwrap();
    fs::write(dir.join("notes.txt"), "hello\n").unwrap();
    fs::create_dir_all(dir.join(".hid")).unwrap();
    fs::write(dir.join(".hid/h.py"), "def h():\n    pass\n").unwrap();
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

    /// The flagged command line prints what a cold run prints, and it does not read the cache.
    fn assert_flag_parity(&self, command: &str, default_args: &[&str], flagged_args: &[&str]) {
        self.assert_hits(command, default_args);
        let cold = self.run(flagged_args, false);
        let hits_before = self.hits();
        let hit = self.run(flagged_args, true);
        assert_eq!(
            hit, cold,
            "tldr {flagged_args:?}: the daemon route printed something else than the cold run"
        );
        assert_eq!(
            self.hits(),
            hits_before,
            "tldr {flagged_args:?} read the daemon cache, whose slot ignores the flag"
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

// EXPECTED RED before the fix: the hit prints all three files (warm computed with 0 = unlimited).
#[test]
fn structure_max_results_is_not_served_from_the_unlimited_slot() {
    let d = Daemon::start(python_fixture);
    let p = d.project();
    d.assert_flag_parity(
        "structure",
        &["structure", p.as_str(), "-f", "json"],
        &["structure", p.as_str(), "-f", "json", "--max-results", "1"],
    );
}

// EXPECTED RED before the fix: the hit prints the unfiltered tree (notes.txt included).
#[test]
fn tree_ext_is_not_served_from_the_unfiltered_slot() {
    let d = Daemon::start(python_fixture);
    let p = d.project();
    d.assert_flag_parity(
        "tree",
        &["tree", p.as_str(), "-f", "json"],
        &["tree", p.as_str(), "-f", "json", "--ext", ".py"],
    );
}

// EXPECTED RED before the fix: the hit prints the hidden-excluded tree (no `.hid`).
#[test]
fn tree_hidden_is_not_served_from_the_hidden_excluded_slot() {
    let d = Daemon::start(python_fixture);
    let p = d.project();
    d.assert_flag_parity(
        "tree",
        &["tree", p.as_str(), "-f", "json"],
        &["tree", p.as_str(), "-f", "json", "-H"],
    );
}

// EXPECTED RED before the fix: the hit prints the Python parse (two imports); a cold run parses
// the file with the TypeScript grammar the user asked for.
#[test]
fn extract_lang_is_not_served_from_the_extension_parse() {
    let d = Daemon::start(python_fixture);
    let f = format!("{}/m0.py", d.project());
    d.assert_flag_parity(
        "extract",
        &["extract", f.as_str(), "-f", "json"],
        &["extract", f.as_str(), "-f", "json", "--lang", "typescript"],
    );
}

// EXPECTED RED before the fix: same as extract, for imports (the envelope even labels the
// Python imports `typescript`).
#[test]
fn imports_lang_is_not_served_from_the_extension_parse() {
    let d = Daemon::start(python_fixture);
    let f = format!("{}/m0.py", d.project());
    d.assert_flag_parity(
        "imports",
        &["imports", f.as_str(), "-f", "json"],
        &["imports", f.as_str(), "-f", "json", "--lang", "typescript"],
    );
}

/// A C++ project whose header has a C++ sibling: `tldr extract <dir>/b.h` widens it to C++.
fn cpp_fixture(dir: &Path) {
    fs::write(
        dir.join("a.cpp"),
        "#include \"b.h\"\nint main() { Foo f; return f.get(); }\n",
    )
    .unwrap();
    fs::write(
        dir.join("b.h"),
        "#include <vector>\nclass Foo {\npublic:\n  int get() { return 1; }\n};\nint free_fn(int x) { return x; }\n",
    )
    .unwrap();
}

// EXPECTED RED before the fix: warm and the daemon key and parse `b.h` by its extension (C), so
// the hit prints `class Foo` as a function with return type `class`; a cold run widens the
// header to C++ (a `.cpp` sibling) and prints the class.
#[test]
fn extract_header_widened_to_cpp_is_not_served_from_the_c_parse() {
    let d = Daemon::start(cpp_fixture);
    let cpp = format!("{}/a.cpp", d.project());
    let header = format!("{}/b.h", d.project());
    d.assert_flag_parity(
        "extract",
        &["extract", cpp.as_str(), "-f", "json"],
        &["extract", header.as_str(), "-f", "json"],
    );
}

/// The Python fixture plus a UTF-16 file the structure walk skips with a `Skipped <path>` warning.
fn skipped_fixture(dir: &Path) {
    python_fixture(dir);
    fs::write(dir.join("bad.py"), b"\xff\xfed\x00e\x00f\x00").unwrap();
}

// EXPECTED RED before the fix: the hit carries the warning under the canonical path the warm
// walked (`/private/var/.../bad.py` on macOS, the absolute path for a `.` run); a cold run spells
// it under the path as typed (`/var/.../bad.py`, `./bad.py`).
#[test]
fn structure_skipped_warnings_are_spelled_as_a_cold_run_spells_them() {
    let d = Daemon::start(skipped_fixture);
    let p = d.project();
    for args in [
        vec!["structure", p.as_str(), "-f", "json"],
        vec!["structure", ".", "-f", "json"],
    ] {
        let cold = d.run(&args, false);
        assert!(
            cold.contains("Skipped "),
            "the fixture produced no Skipped warning: {cold}"
        );
        let hit = d.assert_hits("structure", &args);
        assert_eq!(
            hit, cold,
            "tldr {args:?}: the hit spells the Skipped warning differently from the cold run"
        );
    }
}
