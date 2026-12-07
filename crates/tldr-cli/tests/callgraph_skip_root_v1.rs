//! callgraph-skip-root-v1: the call-graph file walks (`calls`, `dead`, ...)
//! skip well-known non-source folders (`build`, `dist`, `target`, ...) only
//! BELOW the root the user passed. Before this, a root whose own folder name
//! was in the skip list was pruned too, so the graph came back empty.

use assert_cmd::Command as AssertCommand;
use std::fs;
use std::path::Path;
use std::process::Output;
use std::time::Duration;
use tempfile::TempDir;

fn tldr_cmd() -> AssertCommand {
    assert_cmd::cargo::cargo_bin_cmd!("tldr")
}

/// a.py calls b.py; `<nested>/n.py` also calls b.py (an edge that exists only if
/// `<nested>` is walked, so a skipped nested dir is detectable).
fn write_project(root: &Path, nested: &str) {
    fs::create_dir_all(root.join(nested)).unwrap();
    fs::write(
        root.join("a.py"),
        "from b import helper_b\n\ndef caller_a():\n    helper_b()\n",
    )
    .unwrap();
    fs::write(root.join("b.py"), "def helper_b():\n    return 1\n").unwrap();
    fs::write(
        root.join(nested).join("n.py"),
        "from b import helper_b\n\ndef nested_skipped():\n    helper_b()\n",
    )
    .unwrap();
}

fn run(cmd: &str, root: &Path) -> Output {
    tldr_cmd()
        .timeout(Duration::from_secs(120))
        .args([
            cmd,
            root.to_str().unwrap(),
            "--lang",
            "python",
            "-f",
            "json",
        ])
        .output()
        .expect("tldr ran")
}

fn assert_calls_edge(name: &str, root: &Path, nested_present: bool) {
    let out = run("calls", root);
    assert!(
        out.status.success(),
        "root named {name}: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid JSON");
    let edges = json["edges"].as_array().expect("edges array");
    let has_edge = |src_func: &str| {
        edges
            .iter()
            .any(|e| e["src_func"] == src_func && e["dst_func"] == "helper_b")
    };
    assert!(
        has_edge("caller_a"),
        "root named {name}: missing a->b edge: {text}"
    );
    // n.py (below the root) also calls helper_b: its edge exists only if that folder was walked.
    assert_eq!(
        has_edge("nested_skipped"),
        nested_present,
        "root named {name}: nested folder walk state wrong: {text}"
    );
}

fn assert_dead_ok(name: &str, root: &Path) {
    let out = run("dead", root);
    assert!(
        out.status.success(),
        "root named {name}: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid JSON");
    for key in ["dead_functions", "possibly_dead"] {
        let list = json[key].as_array().expect("list");
        assert!(
            !list.iter().any(|f| f["name"] == "helper_b"),
            "root named {name}: helper_b reported in {key}: {text}"
        );
    }
    assert!(
        json["functions_analyzed"].as_u64().unwrap_or(0) >= 2,
        "root named {name}: functions of the root were not analyzed: {text}"
    );
    assert!(
        !text.contains("nested_skipped"),
        "root named {name}: nested skipped dir was analyzed: {text}"
    );
}

#[test]
fn test_calls_root_named_like_a_skipped_dir_is_walked() {
    // build/dist/out/bin/obj hit the per-language rule, target/build/dist the name list.
    for name in ["build", "dist", "target", "out", "bin", "obj"] {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join(name);
        write_project(&root, name);
        assert_calls_edge(name, &root, false);
    }
}

#[test]
fn test_dead_root_named_like_a_skipped_dir_is_walked() {
    for name in ["build", "dist", "target"] {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join(name);
        write_project(&root, name);
        assert_dead_ok(name, &root);
    }
}

#[test]
fn test_control_normal_root_calls_and_dead() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("proj");
    write_project(&root, "target");
    assert_calls_edge("proj", &root, false);
    assert_dead_ok("proj", &root);
}

/// Control for the nested-exclusion assertion: a NON-skipped subfolder is walked,
/// so its n.py -> b.py edge appears (proves the assertion above can fail).
#[test]
fn test_control_unskipped_nested_dir_is_walked() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("build");
    write_project(&root, "sub");
    assert_calls_edge("build/sub", &root, true);
}
