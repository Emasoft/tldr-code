//! TRDD-ZBAZ6LMM: `tldr structure -f text` is served from the daemon again (the JSON default was),
//! and a hit prints byte for byte what a cold run (no daemon reachable) prints. The text listing
//! reads `FileStructure.functions`, which is `#[serde(skip_serializing)]` in tldr-core (the JSON
//! output never carries it), so the cached structure value carries `functions` and `methods` as
//! extra per-file keys and the CLI serves a text hit only when every file has them.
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

/// Shapes the text renderer treats differently: one class (methods listed under it), two classes
/// (methods listed flat), nested functions, the same function name in two files, the same method
/// name in two classes, async and decorated functions, a file with functions only.
fn fixture(dir: &Path) {
    fs::write(
        dir.join("one.py"),
        "import os\n\nclass A:\n    def m(self, x):\n        return helper(x)\n\n    def n(self):\n        def inner_m():\n            return 1\n        return inner_m()\n\ndef helper(x):\n    def inner(y):\n        return y\n    return inner(x)\n",
    )
    .unwrap();
    fs::write(
        dir.join("two.py"),
        "from one import helper\n\nclass B:\n    def run(self):\n        return 1\n\nclass C:\n    def run(self):\n        return 2\n\n    def stop(self):\n        pass\n\ndef helper(z):\n    return z\n",
    )
    .unwrap();
    fs::write(
        dir.join("funcs.py"),
        "import functools\n\n@functools.lru_cache(maxsize=None)\ndef cached(a):\n    return a\n\nasync def fetch(url):\n    return url\n\ndef plain():\n    pass\n",
    )
    .unwrap();
}

/// A second language (TypeScript, a project of its own so the directory language is not mixed):
/// a class with an instance and a static method, a top-level function, an arrow function bound to
/// a const, and a second file with two classes sharing a method name.
fn fixture_ts(dir: &Path) {
    fs::write(
        dir.join("greeter.ts"),
        "import { readFileSync } from \"fs\";\n\nexport class Greeter {\n  greet(name: string): string {\n    return helper(name);\n  }\n\n  static make(): Greeter {\n    return new Greeter();\n  }\n}\n\nexport function helper(x: string): string {\n  return x;\n}\n\nexport const arrow = (y: number): number => y + 1;\n",
    )
    .unwrap();
    fs::write(
        dir.join("shapes.ts"),
        "export class Circle {\n  area(): number {\n    return 3;\n  }\n}\n\nexport class Square {\n  area(): number {\n    return 4;\n  }\n\n  side(): number {\n    return 2;\n  }\n}\n\nfunction unused(): void {}\n",
    )
    .unwrap();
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

    fn hits(&self) -> u64 {
        raw(&self.sock, r#"{"cmd":"status"}"#)["salsa_stats"]["hits"]
            .as_u64()
            .unwrap_or(0)
    }

    fn fallbacks(&self) -> usize {
        fs::read_to_string(self.proj.path().join(".tldr/cache/daemon.log"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["event"] == "fallback" && v["command"] == "structure")
            .count()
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

/// Warms the project, then checks every run of `runs` is a hit (hits rose, no new `fallback`
/// line) that prints the bytes of its cold run (`cold`, same order).
fn assert_hits_print_cold(d: &Daemon, runs: &[Vec<&str>], cold: &[String]) {
    let p = d.project();
    let mut warm = Command::new(assert_cmd::cargo::cargo_bin!("tldr"));
    d.env(&mut warm, d.tmp.path());
    let out = warm.args(["warm", p.as_str()]).output().unwrap();
    assert!(
        out.status.success(),
        "tldr warm failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    for (args, cold_stdout) in runs.iter().zip(cold) {
        let hits_before = d.hits();
        let fallbacks_before = d.fallbacks();
        let hit_stdout = d.run(args, true);
        assert_eq!(
            d.fallbacks(),
            fallbacks_before,
            "tldr {args:?} fell back to computing"
        );
        assert!(
            d.hits() > hits_before,
            "tldr {args:?} was not served from the warmed cache"
        );
        assert_eq!(
            hit_stdout, *cold_stdout,
            "tldr {args:?}: the text hit printed something else than the cold run"
        );
    }
}

// EXPECTED RED before the fix: `structure -f text` is never routed (structure.rs), so the hit
// count does not rise. EXPECTED GREEN: every text run hits (hits rose, no new `fallback` line)
// and prints the cold bytes; the cold run lists every function, so the comparison would catch a
// text hit that lost them. The `--max-depth` run covers the daemon branch that re-serializes the
// cached value per request.
#[test]
fn a_warm_text_hit_prints_what_a_cold_run_prints() {
    let d = Daemon::start(fixture);
    let p = d.project();
    let runs: Vec<Vec<&str>> = vec![
        vec!["structure", p.as_str(), "-f", "text"],
        vec!["structure", ".", "-f", "text"],
        vec!["structure", "."],
        vec!["structure", p.as_str(), "-f", "text", "--max-depth", "1"],
    ];
    let cold: Vec<String> = runs.iter().map(|args| d.run(args, false)).collect();
    assert!(
        cold[0].contains("Functions:") && cold[0].contains("inner"),
        "the cold text listing has no functions, so the fixture proves nothing: {}",
        cold[0]
    );
    assert_hits_print_cold(&d, &runs, &cold);
}

// The same check on a second language (TypeScript). The JSON run goes first as a control: if it
// also failed to hit, the warm or the fixture is at fault, not the text route. EXPECTED RED
// before the fix: the JSON run hits, the first text run is not served.
#[test]
fn a_warm_typescript_text_hit_prints_what_a_cold_run_prints() {
    let d = Daemon::start(fixture_ts);
    let p = d.project();
    let runs: Vec<Vec<&str>> = vec![
        vec!["structure", p.as_str(), "-f", "json"],
        vec!["structure", p.as_str(), "-f", "text"],
        vec!["structure", ".", "-f", "text"],
    ];
    let cold: Vec<String> = runs.iter().map(|args| d.run(args, false)).collect();
    assert!(
        cold[1].contains("Functions:")
            && cold[1].contains("helper")
            && cold[1].contains("greet")
            && cold[1].contains("side"),
        "the cold text listing lacks the fixture functions or methods, so it proves nothing: {}",
        cold[1]
    );
    assert_hits_print_cold(&d, &runs, &cold);
}
