//! TRDD-YOUSV7MR (call-graph readers) - two runs of one binary on one folder
//! must print the same bytes, apart from elapsed-time fields. The call graph
//! keeps its edges in a `HashSet`, so every command that builds a list or a
//! tree from `edges()` printed it in a different order on each run, and
//! `hubs` added floats in hash order.
//!
//! The fixture is full of ties: eight modules in a circulant call pattern
//! (every function calls three others, all scores equal) and one function,
//! `hub`, called from every module. Each test runs one command many times in
//! separate processes (the hash seed differs per process).

use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

const RUNS: usize = 16;
const MODULES: usize = 8;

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

/// `hub.py` defines `hub`; `m0.py` .. `m7.py` each define `f<i>` and call
/// `hub` and the functions of three other modules (a circulant graph).
fn ring_fixture() -> TempDir {
    ring_fixture_with(MODULES)
}

/// The same circulant graph with `modules` modules. `hubs` needs many nodes:
/// betweenness adds fractions of path counts, and the last digit of the sum
/// depends on the order of the additions.
fn ring_fixture_with(modules: usize) -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    fs::write(dir.path().join("hub.py"), "def hub():\n    return 1\n").expect("write");
    for m in 0..modules {
        let others = [(m + 1) % modules, (m + 2) % modules, (m + 5) % modules];
        let mut src = String::from("from hub import hub\n");
        for o in others {
            src.push_str(&format!("from m{o} import f{o}\n"));
        }
        src.push_str(&format!("def f{m}():\n    hub()\n"));
        for o in others {
            src.push_str(&format!("    f{o}()\n"));
        }
        fs::write(dir.path().join(format!("m{m}.py")), src).expect("write");
    }
    dir
}

/// Ten files, each with one private function nobody calls: `dead` groups the
/// dead functions by file in a map.
fn dead_fixture() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    for n in 0..10 {
        let src = format!("def _unused_{n}():\n    return {n}\n\ndef main_{n}():\n    return 1\n");
        fs::write(dir.path().join(format!("d{n}.py")), src).expect("write");
    }
    dir
}

/// One file whose functions call each other: `extract` lists the intra-file
/// calls in two maps.
fn extract_fixture() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    let mut src = String::new();
    for n in 0..8 {
        src.push_str(&format!(
            "def g{n}():\n    g{}()\n    g{}()\n    return {n}\n\n",
            (n + 1) % 8,
            (n + 3) % 8
        ));
    }
    fs::write(dir.path().join("calls.py"), src).expect("write");
    dir
}
/// Like `assert_stable`, but `args` is the whole command line (a command that
/// takes `<file> <function>` or two paths cannot take the folder last).
fn assert_stable_full(args: &[&str]) {
    let run = || {
        let output = Command::new(env!("CARGO_BIN_EXE_tldr"))
            .args(args)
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
    };
    let first = run();
    assert!(
        first.len() > 100,
        "{args:?} printed almost nothing: {first}"
    );
    let differing = (1..RUNS).filter(|_| run() != first).count();
    assert_eq!(
        differing,
        0,
        "{args:?}: {differing} of {} later runs printed other bytes than the first",
        RUNS - 1
    );
}

/// `df.py`: one function with branches and several variables (many blocks,
/// many tainted names, many expressions that share a text) and `test_df.py`
/// whose asserts give `invariants` several kinds to count.
fn dataflow_fixture() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    let src = "import os\n\n\ndef process(data, flag):\n    total = 0\n    items = []\n    for i in range(10):\n        x = i * 2\n        if flag and x > 5:\n            y = x + total\n            items.append(y)\n        elif x > 2:\n            y = x - 1\n            total = total + y\n        else:\n            y = 0\n        total += y\n    z = total + len(items)\n    cmd = os.environ.get(\"X\") + str(z)\n    os.system(cmd)\n    return z\n\n\ndef helper(a, b):\n    c = a + b\n    d = c * 2\n    e = d + a\n    return e\n";
    fs::write(dir.path().join("df.py"), src).expect("write");
    let tests = "from df import helper, process\n\n\ndef test_helper():\n    assert helper(1, 2) == 7\n    assert helper(0, 0) == 0\n    assert helper(2, 2) > 0\n\n\ndef test_process():\n    assert process([], True) >= 0\n    assert isinstance(process([], False), int)\n";
    fs::write(dir.path().join("test_df.py"), tests).expect("write");
    dir
}

/// The ring in a git repository with one uncommitted change to `hub.py`.
fn ring_git_fixture() -> TempDir {
    let dir = ring_fixture();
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
    fs::write(dir.path().join("hub.py"), "def hub():\n    return 2\n").expect("write");
    dir
}

#[test]
fn impact_prints_the_same_bytes_on_every_run() {
    assert_stable(&["impact", "hub"], ring_fixture().path());
}

#[test]
fn context_prints_the_same_bytes_on_every_run() {
    assert_stable(&["context", "f0"], ring_fixture().path());
}

#[test]
fn whatbreaks_function_prints_the_same_bytes_on_every_run() {
    assert_stable(&["whatbreaks", "hub"], ring_fixture().path());
}

#[test]
fn change_impact_prints_the_same_bytes_on_every_run() {
    assert_stable(&["change-impact"], ring_git_fixture().path());
}

#[test]
fn hubs_prints_the_same_bytes_on_every_run() {
    assert_stable(&["hubs"], ring_fixture_with(24).path());
}

#[test]
fn hubs_betweenness_prints_the_same_bytes_on_every_run() {
    assert_stable(
        &["hubs", "--algorithm", "betweenness"],
        ring_fixture_with(24).path(),
    );
}

#[test]
fn hubs_pagerank_prints_the_same_bytes_on_every_run() {
    assert_stable(
        &["hubs", "--algorithm", "pagerank"],
        ring_fixture_with(24).path(),
    );
}

#[test]
fn hubs_indegree_prints_the_same_bytes_on_every_run() {
    assert_stable(
        &["hubs", "--algorithm", "indegree"],
        ring_fixture_with(24).path(),
    );
}

#[test]
fn hubs_outdegree_prints_the_same_bytes_on_every_run() {
    assert_stable(
        &["hubs", "--algorithm", "outdegree"],
        ring_fixture_with(24).path(),
    );
}

#[test]
fn dead_call_graph_prints_the_same_bytes_on_every_run() {
    assert_stable(&["dead", "--call-graph"], dead_fixture().path());
}

#[test]
fn extract_prints_the_same_bytes_on_every_run() {
    let dir = extract_fixture();
    assert_stable(&["extract"], &dir.path().join("calls.py"));
}

#[test]
fn taint_prints_the_same_bytes_on_every_run() {
    let dir = dataflow_fixture();
    let file = dir.path().join("df.py");
    assert_stable_full(&["taint", file.to_str().expect("utf-8 path"), "process"]);
}

#[test]
fn available_prints_the_same_bytes_on_every_run() {
    let dir = dataflow_fixture();
    let file = dir.path().join("df.py");
    assert_stable_full(&["available", file.to_str().expect("utf-8 path"), "process"]);
}

#[test]
fn invariants_prints_the_same_bytes_on_every_run() {
    let dir = dataflow_fixture();
    let file = dir.path().join("df.py");
    let tests = dir.path().join("test_df.py");
    assert_stable_full(&[
        "invariants",
        "--from-tests",
        tests.to_str().expect("utf-8 path"),
        file.to_str().expect("utf-8 path"),
    ]);
}
