//! slice-reaching-order-v1 (TRDD-H7JTXRIL) - `slice` and `reaching-defs` must
//! print the same bytes on every run. The DFG edges reach `get_slice_rich` in
//! `HashMap` order, and the reaching-defs report filled `def_use_chains`, the
//! block GEN sets and the block IN/OUT sets from hash maps and sets, so the
//! printed arrays (and the first-wins `dep_label` of a slice line) changed with
//! the per-process hash seed.
//!
//! Each test runs the built binary `RUNS` times as separate processes on the
//! `process(data, flag)` fixture of `stable_callgraph_output_v1.rs`: several
//! variables, branches and lines with two or more incoming data edges.

use std::fs;
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

const RUNS: usize = 12;

fn dataflow_fixture() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    let src = "import os\n\n\ndef process(data, flag):\n    total = 0\n    items = []\n    for i in range(10):\n        x = i * 2\n        if flag and x > 5:\n            y = x + total\n            items.append(y)\n        elif x > 2:\n            y = x - 1\n            total = total + y\n        else:\n            y = 0\n        total += y\n    z = total + len(items)\n    cmd = os.environ.get(\"X\") + str(z)\n    os.system(cmd)\n    return z\n";
    fs::write(dir.path().join("df.py"), src).expect("write");
    dir
}

/// One run of the binary; returns the raw compact stdout.
fn run_once(args: &[&str]) -> String {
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
    stdout
}

/// Run the command `RUNS` times and require one single output. On failure the
/// message carries the first output and the first one that differs.
fn assert_stable(args: &[&str]) -> Value {
    let first = run_once(args);
    assert!(
        first.len() > 100,
        "{args:?} printed almost nothing: {first}"
    );
    let mut differing = Vec::new();
    for _ in 1..RUNS {
        let next = run_once(args);
        if next != first {
            differing.push(next);
        }
    }
    assert!(
        differing.is_empty(),
        "{args:?}: {} of {} later runs printed other bytes than the first\nFIRST: {first}\nOTHER: {}",
        differing.len(),
        RUNS - 1,
        differing[0]
    );
    serde_json::from_str(&first).expect("compact output is JSON")
}

fn assert_slice_stable(line: &str) {
    let dir = dataflow_fixture();
    let file = dir.path().join("df.py");
    let json = assert_stable(&["slice", file.to_str().expect("utf-8 path"), "process", line]);
    // Guard against a vacuous pass: the slice must carry edges and labels.
    let edges = json["edges"].as_array().map_or(0, Vec::len);
    assert!(
        edges > 1,
        "slice from line {line} has {edges} edges: {json}"
    );
    let labelled = json["slice_lines"].as_array().map_or(0, |l| {
        l.iter().filter(|n| n.get("dep_label").is_some()).count()
    });
    assert!(
        labelled > 0,
        "slice from line {line} has no dep_label: {json}"
    );
}

#[test]
fn slice_from_line_18_prints_the_same_bytes_on_every_run() {
    assert_slice_stable("18");
}

#[test]
fn slice_from_line_21_prints_the_same_bytes_on_every_run() {
    assert_slice_stable("21");
}

#[test]
fn slice_from_line_14_prints_the_same_bytes_on_every_run() {
    assert_slice_stable("14");
}

#[test]
fn reaching_defs_prints_the_same_bytes_on_every_run() {
    let dir = dataflow_fixture();
    let file = dir.path().join("df.py");
    let json = assert_stable(&[
        "reaching-defs",
        file.to_str().expect("utf-8 path"),
        "process",
    ]);
    let chains = json["def_use_chains"].as_array().map_or(0, Vec::len);
    assert!(
        chains > 1,
        "reaching-defs has {chains} def-use chains: {json}"
    );
}
