//! search-match-lines-v1 (issue #16)
//!
//! `tldr search --regex` cards carry the enclosing function range, so the
//! matching line was lost. Each regex/hybrid card now lists the matching lines
//! (`matches: [{line, text}]`, additive, capped), and the `file` field is the
//! file name (not "") when PATH is a single file.

use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

const SAMPLE: &str = "def run_checks(root):\n    \"\"\"Run checks.\"\"\"\n    x = 1\n    if x:\n        print(\"ERROR: CPV rejects\")\n        return False\n    return True\n\ndef other():\n    return \"CPV rejects too\"\n";

fn tldr_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_tldr"))
}

fn run(args: &[&str]) -> (String, Option<i32>) {
    let out = Command::new(tldr_bin())
        .args(args)
        .output()
        .expect("failed to execute tldr binary");
    (
        String::from_utf8_lossy(&out.stdout).to_string(),
        out.status.code(),
    )
}

fn search_json(args: &[&str], target: &Path) -> serde_json::Value {
    let mut a: Vec<&str> = vec!["search"];
    a.extend_from_slice(args);
    a.push(target.to_str().unwrap());
    a.extend_from_slice(&["-f", "json"]);
    let (stdout, code) = run(&a);
    assert_eq!(code, Some(0), "exit code for {a:?}");
    serde_json::from_str(&stdout).expect("stdout must be a JSON report")
}

fn sample_file() -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let target = tmp.path().join("sample.py");
    std::fs::write(&target, SAMPLE).unwrap();
    (tmp, target)
}

fn card<'a>(v: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    v["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == name)
        .expect("card with the requested name must be in the report")
}

#[test]
fn regex_cards_list_matching_lines() {
    let (_tmp, target) = sample_file();
    let v = search_json(&["--regex", "CPV rejects"], &target);
    let run_checks = card(&v, "run_checks");
    let m = run_checks["matches"].as_array().expect("matches array");
    assert_eq!(m.len(), 1, "run_checks matches: {run_checks}");
    assert_eq!(m[0]["line"], 5);
    assert!(m[0]["text"]
        .as_str()
        .unwrap()
        .contains("ERROR: CPV rejects"));
    let other = card(&v, "other");
    let m = other["matches"].as_array().expect("matches array");
    assert_eq!(m.len(), 1);
    assert_eq!(m[0]["line"], 10);
    assert!(m[0]["text"].as_str().unwrap().contains("CPV rejects too"));
    assert_eq!(v["total_results"], v["results"].as_array().unwrap().len());
}

#[test]
fn single_file_root_fills_file_field() {
    let (_tmp, target) = sample_file();
    let v = search_json(&["--regex", "CPV rejects"], &target);
    for r in v["results"].as_array().unwrap() {
        assert_eq!(r["file"], "sample.py", "card: {r}");
    }
}

#[test]
fn single_file_module_card_has_name_and_file() {
    // No enclosing function: a module-level card must not have an empty name.
    let tmp = TempDir::new().unwrap();
    let target = tmp.path().join("notes.txt");
    std::fs::write(&target, "alpha\nthe NEEDLE is here\nomega\n").unwrap();
    let v = search_json(&["--regex", "NEEDLE"], &target);
    let r = &v["results"][0];
    assert_eq!(r["file"], "notes.txt", "card: {r}");
    assert_ne!(r["name"], "", "card: {r}");
    assert_eq!(r["matches"][0]["line"], 2, "card: {r}");
}

#[test]
fn matches_are_capped_per_card() {
    let tmp = TempDir::new().unwrap();
    let target = tmp.path().join("big.py");
    let mut src = String::from("def big():\n");
    for _ in 0..50 {
        src.push_str("    x = 'HIT'\n");
    }
    std::fs::write(&target, src).unwrap();
    let v = search_json(&["--regex", "HIT"], &target);
    let big = card(&v, "big");
    let m = big["matches"].as_array().unwrap().clone();
    assert_eq!(m.len(), 20, "cap");
    assert_eq!(m[0]["line"], 2);
    assert_eq!(m[19]["line"], 21);
    // the cap is never silent: the uncapped total is reported
    assert_eq!(big["match_count"], 50, "match_count: {big}");
}

#[test]
fn hybrid_cards_list_matching_lines() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("proj");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("a.py"), SAMPLE).unwrap();
    let v = search_json(&["run_checks", "--hybrid", "CPV rejects"], &dir);
    let r = card(&v, "run_checks");
    assert_eq!(r["matches"][0]["line"], 5, "card: {r}");
}

#[test]
fn directory_root_keeps_relative_file_and_matches() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("proj");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("a.py"), SAMPLE).unwrap();
    let v = search_json(&["--regex", "CPV rejects"], &dir);
    let r = card(&v, "run_checks");
    assert_eq!(r["file"], "a.py");
    assert_eq!(r["matches"][0]["line"], 5);
}

#[test]
fn bm25_cards_omit_matches_key() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("proj");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("a.py"), SAMPLE).unwrap();
    let v = search_json(&["run_checks"], &dir);
    for r in v["results"].as_array().unwrap() {
        assert!(
            r.get("matches").is_none(),
            "BM25 card must not carry matches: {r}"
        );
    }
}

#[test]
fn text_output_shows_matching_lines() {
    let (_tmp, target) = sample_file();
    let (stdout, code) = run(&[
        "search",
        "--regex",
        "CPV rejects",
        target.to_str().unwrap(),
        "-f",
        "text",
    ]);
    assert_eq!(code, Some(0));
    assert!(
        stdout.contains("L5:") && stdout.contains("ERROR: CPV rejects"),
        "text: {stdout}"
    );
    assert!(stdout.contains("L10:"), "text: {stdout}");
}
