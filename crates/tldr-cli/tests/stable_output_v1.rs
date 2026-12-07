//! TRDD-YOUSV7MR - two runs of one binary on one folder must print the same
//! bytes, apart from elapsed-time fields. `cohesion`, `coupling`, `health` and
//! `temporal` used to print rows (or the fields and examples inside a row) in
//! an order that came from a HashMap or HashSet, so it changed in every
//! process; a cut-off list kept different rows each time.
//!
//! Each test runs the command several times in separate processes (the hash
//! seed differs per process) on a fixture full of ties and compares the output.

use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

const RUNS: usize = 16;

/// Drop the fields that change with the clock, at any depth.
fn strip_time(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|k, _| {
                let k = k.to_ascii_lowercase();
                !(k.contains("elapsed") || k.contains("duration") || k.ends_with("_ms"))
            });
            map.values_mut().for_each(strip_time);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_time),
        _ => {}
    }
}

fn run_once(args: &[&str], dir: &Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_tldr"))
        .args(args)
        .arg(dir)
        .args(["-f", "compact"])
        .output()
        .expect("tldr failed to run");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "{args:?} must exit 0, stdout: {stdout} stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut json: Value = serde_json::from_str(&stdout).expect("compact output is JSON");
    strip_time(&mut json);
    json.to_string()
}

/// Run the command `RUNS` times and require one single output.
fn assert_stable(args: &[&str], dir: &Path) {
    let first = run_once(args, dir);
    assert!(
        first.len() > 100,
        "{args:?} printed almost nothing: {first}"
    );
    let differing = (1..RUNS).filter(|_| run_once(args, dir) != first).count();
    assert_eq!(
        differing,
        0,
        "{args:?}: {differing} of {} later runs printed other bytes than the first",
        RUNS - 1
    );
}

/// The text report, byte for byte (it has no clock field).
fn run_text(args: &[&str], dir: &Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_tldr"))
        .args(args)
        .arg(dir)
        .args(["-f", "text"])
        .output()
        .expect("tldr failed to run");
    assert!(output.status.success(), "{args:?} -f text must exit 0");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn assert_text_stable(args: &[&str], dir: &Path) {
    let first = run_text(args, dir);
    assert!(first.len() > 100, "{args:?} printed almost nothing");
    let differing = (1..RUNS).filter(|_| run_text(args, dir) != first).count();
    assert_eq!(
        differing,
        0,
        "{args:?} -f text: {differing} of {} later runs printed other bytes",
        RUNS - 1
    );
}

/// Rust file with many structs: equal LCOM4, several fields per component.
fn rust_fixture() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    for file in 0..3 {
        let mut src = String::new();
        for s in 0..6 {
            src.push_str(&format!(
                "pub struct S{file}x{s} {{ a: u32, b: u32, c: u32, d: u32, e: u32, f: u32, g: u32, h: u32 }}\n\
                 impl S{file}x{s} {{\n\
                 \x20   pub fn one(&self) -> u32 {{ self.a + self.b + self.c + self.d }}\n\
                 \x20   pub fn two(&self) -> u32 {{ self.d + self.e + self.f }}\n\
                 \x20   pub fn three(&self) -> u32 {{ self.g + self.h }}\n\
                 \x20   pub fn four(&self) -> u32 {{ 7 }}\n\
                 }}\n"
            ));
        }
        fs::write(dir.path().join(format!("m{file}.rs")), src).expect("write");
    }
    dir
}

/// Python modules that call each other the same number of times (tied
/// coupling scores), define classes with many fields, and repeat one call
/// sequence in many functions (tied temporal constraints with many examples).
fn python_fixture() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    let modules = 12;
    for m in 0..modules {
        let mut src = String::new();
        for other in 0..modules {
            if other != m {
                src.push_str(&format!("from m{other} import f{other}\n"));
            }
        }
        src.push_str(&format!(
            "class C{m}:\n    def __init__(self):\n        self.a = 1\n        self.b = 2\n        self.c = 3\n        self.d = 4\n    def one(self):\n        return self.a + self.b + self.c + self.d\n    def two(self):\n        return self.c + self.d\n    def three(self):\n        return 3\n"
        ));
        src.push_str(&format!("def f{m}():\n"));
        for other in 0..modules {
            if other != m {
                src.push_str(&format!("    f{other}()\n"));
            }
        }
        for g in 0..6 {
            src.push_str(&format!(
                "def g{m}_{g}():\n    first_step()\n    second_step()\n    third_step()\n"
            ));
        }
        fs::write(dir.path().join(format!("m{m}.py")), src).expect("write");
    }
    dir
}

/// One small file per language: `patterns` counts files per language in a map.
fn mixed_fixture() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    let files: [(&str, &str); 5] = [
        ("a.py", "import os\n\ndef main():\n    return os.getcwd()\n"),
        ("b.rs", "pub fn run() -> u32 {\n    1\n}\n"),
        ("c.ts", "export function go(): number {\n  return 1;\n}\n"),
        ("d.go", "package main\n\nfunc main() {}\n"),
        (
            "E.java",
            "public class E {\n  public int one() { return 1; }\n}\n",
        ),
    ];
    for (name, body) in files {
        fs::write(dir.path().join(name), body).expect("write");
    }
    dir
}

/// A git repository whose twelve files were all committed once: equal commit
/// counts, so `churn` must break the tie for `summary.most_churned_file`.
fn git_fixture() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    for n in 0..12 {
        fs::write(dir.path().join(format!("f{n}.py")), format!("x = {n}\n")).expect("write");
    }
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .current_dir(dir.path())
            .status()
            .expect("git failed to run");
        assert!(status.success(), "git {args:?} failed");
    };
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "--no-verify", "-m", "c1"]);
    dir
}

/// A Python file that triggers api-check rules of four categories and two
/// severities (summary.by_category and summary.by_severity are maps).
fn api_fixture() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    let src = "import requests\nimport hashlib\n\ndef fetch(url):\n    r = requests.get(url)\n    h = hashlib.md5(url.encode()).hexdigest()\n    try:\n        f = open(\"x.txt\")\n        data = f.read()\n    except:\n        pass\n    return r, h, data\n";
    fs::write(dir.path().join("a.py"), src).expect("write");
    dir
}

#[test]
fn cohesion_prints_the_same_bytes_on_every_run() {
    assert_stable(&["cohesion"], rust_fixture().path());
}

#[test]
fn cohesion_text_report_prints_the_same_bytes_on_every_run() {
    assert_text_stable(&["cohesion"], rust_fixture().path());
}

#[test]
fn coupling_prints_the_same_bytes_on_every_run() {
    assert_stable(&["coupling"], python_fixture().path());
}

#[test]
fn health_prints_the_same_bytes_on_every_run() {
    assert_stable(&["health"], python_fixture().path());
}

#[test]
fn temporal_prints_the_same_bytes_on_every_run() {
    assert_stable(&["temporal"], python_fixture().path());
}

#[test]
fn debt_prints_the_same_bytes_on_every_run() {
    assert_stable(&["debt"], python_fixture().path());
}

#[test]
fn churn_prints_the_same_bytes_on_every_run() {
    assert_stable(&["churn"], git_fixture().path());
}

#[test]
fn deps_prints_the_same_bytes_on_every_run() {
    assert_stable(&["deps"], python_fixture().path());
}

#[test]
fn patterns_prints_the_same_bytes_on_every_run() {
    assert_stable(&["patterns"], mixed_fixture().path());
}

#[test]
fn api_check_prints_the_same_bytes_on_every_run() {
    assert_stable(&["api-check"], api_fixture().path());
}

#[test]
fn verify_prints_the_same_bytes_on_every_run() {
    assert_stable(&["verify"], python_fixture().path());
}

#[test]
fn whatbreaks_prints_the_same_bytes_on_every_run() {
    assert_stable(&["whatbreaks", "m0.py"], python_fixture().path());
}
