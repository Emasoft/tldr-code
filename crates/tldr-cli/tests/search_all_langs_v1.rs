//! search-all-langs-v1 (issue #18)
//!
//! `tldr search --regex PAT DIR` without `--lang` used to auto-detect ONE
//! language for DIR and search only its files, so a string present in a
//! Markdown/YAML/JSON file next to Python code was reported as absent (exit 0,
//! no warning). It now searches every supported language/format present, and
//! the report names them in `languages_searched`. With `--lang X`, a named
//! single file, `--hybrid` and BM25 nothing changes.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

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

/// `tldr search ARGS... TARGET -k 100 --no-callgraph -f json`
fn search_json(args: &[&str], target: &Path) -> serde_json::Value {
    let mut a: Vec<&str> = vec!["search"];
    a.extend_from_slice(args);
    a.push(target.to_str().unwrap());
    a.extend_from_slice(&["-k", "100", "--no-callgraph", "-f", "json"]);
    let (stdout, code) = run(&a);
    assert_eq!(code, Some(0), "exit code for {a:?}");
    serde_json::from_str(&stdout).expect("stdout must be a JSON report")
}

/// Mixed fixture: the same needle in a .ts, .py, .md, .yaml, .json and .jsonl
/// file. The Python file is the only source file besides the TypeScript one,
/// so directory auto-detection can never pick Markdown/YAML/JSON.
fn mixed_fixture() -> TempDir {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    std::fs::write(
        root.join("a.ts"),
        "export function greet(): string {\n  return \"NEEDLE-18 ts\";\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("b.py"),
        "def greet():\n    return \"NEEDLE-18 py\"\n",
    )
    .unwrap();
    std::fs::write(root.join("c.md"), "# Title\n\nNEEDLE-18 in markdown\n").unwrap();
    std::fs::write(root.join("d.yaml"), "key: NEEDLE-18 in yaml\n").unwrap();
    std::fs::write(root.join("e.json"), "{\"k\": \"NEEDLE-18 in json\"}\n").unwrap();
    std::fs::write(root.join("f.jsonl"), "{\"k\": \"NEEDLE-18 in jsonl\"}\n").unwrap();
    tmp
}

fn files_of(v: &serde_json::Value) -> BTreeSet<String> {
    v["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["file"].as_str().unwrap().to_string())
        .collect()
}

fn strings(v: &serde_json::Value) -> Vec<String> {
    v.as_array()
        .expect("array")
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn regex_without_lang_finds_matches_in_every_language() {
    let tmp = mixed_fixture();
    let v = search_json(&["--regex", "NEEDLE-18"], tmp.path());
    let files = files_of(&v);
    for expected in ["a.ts", "b.py", "c.md", "d.yaml", "e.json", "f.jsonl"] {
        assert!(files.contains(expected), "{expected} missing: {files:?}");
    }
    assert_eq!(v["total_results"], v["results"].as_array().unwrap().len());
    assert_eq!(v["total_files_searched"], 6, "report: {v}");
}

#[test]
fn issue_reproducer_python_plus_markdown() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("a.py"), "x = 1\n").unwrap();
    std::fs::write(tmp.path().join("b.md"), "# T\n\nNEEDLE-42 here\n").unwrap();
    let v = search_json(&["--regex", "NEEDLE-42"], tmp.path());
    assert_eq!(files_of(&v), BTreeSet::from(["b.md".to_string()]));
}

#[test]
fn report_names_the_languages_searched_sorted() {
    let tmp = mixed_fixture();
    let v = search_json(&["--regex", "NEEDLE-18"], tmp.path());
    assert_eq!(
        strings(&v["languages_searched"]),
        ["json", "markdown", "python", "typescript", "yaml"]
    );
}

#[test]
fn zero_match_report_still_names_the_languages_searched() {
    // The issue's exact case: an empty answer must say what was searched.
    let tmp = mixed_fixture();
    let v = search_json(&["--regex", "ABSENT-STRING-18"], tmp.path());
    assert_eq!(v["results"].as_array().unwrap().len(), 0);
    assert_eq!(v["total_results"], 0);
    assert_eq!(v["total_files_searched"], 6, "report: {v}");
    assert_eq!(
        strings(&v["languages_searched"]),
        ["json", "markdown", "python", "typescript", "yaml"]
    );

    let (stdout, code) = run(&[
        "search",
        "--regex",
        "ABSENT-STRING-18",
        tmp.path().to_str().unwrap(),
        "--no-callgraph",
        "-f",
        "text",
    ]);
    assert_eq!(code, Some(0));
    assert!(stdout.contains("No results found."), "text: {stdout}");
    assert!(
        stdout.contains("languages searched: json, markdown, python, typescript, yaml"),
        "text: {stdout}"
    );
}

#[test]
fn explicit_lang_keeps_the_single_language_behaviour() {
    let tmp = mixed_fixture();
    let v = search_json(&["--regex", "NEEDLE-18", "--lang", "python"], tmp.path());
    assert_eq!(files_of(&v), BTreeSet::from(["b.py".to_string()]));
    assert_eq!(v["total_files_searched"], 1, "report: {v}");
    assert!(
        v.get("languages_searched").is_none(),
        "--lang run must not carry languages_searched: {v}"
    );

    let v = search_json(&["--regex", "NEEDLE-18", "-l", "markdown"], tmp.path());
    assert_eq!(files_of(&v), BTreeSet::from(["c.md".to_string()]));
}

#[test]
fn named_single_file_root_is_unchanged() {
    let tmp = TempDir::new().unwrap();
    let target = tmp.path().join("notes.out");
    std::fs::write(&target, "alpha\nthe NEEDLE-18 is here\nomega\n").unwrap();
    std::fs::write(tmp.path().join("other.md"), "NEEDLE-18 elsewhere\n").unwrap();
    let v = search_json(&["--regex", "NEEDLE-18"], &target);
    assert_eq!(files_of(&v), BTreeSet::from(["notes.out".to_string()]));
    assert_eq!(v["total_files_searched"], 1, "report: {v}");
    assert!(v.get("languages_searched").is_none(), "report: {v}");
}

#[test]
fn bm25_without_regex_is_not_widened() {
    // Only `--regex` changed: BM25 still indexes the detected language only.
    let tmp = mixed_fixture();
    let v = search_json(&["greet"], tmp.path());
    assert!(
        v.get("languages_searched").is_none(),
        "BM25 run must not carry languages_searched: {v}"
    );
    assert!(!files_of(&v).contains("c.md"), "report: {v}");
}

#[test]
fn output_is_deterministic() {
    let tmp = mixed_fixture();
    let a = search_json(&["--regex", "NEEDLE-18"], tmp.path());
    let b = search_json(&["--regex", "NEEDLE-18"], tmp.path());
    assert_eq!(a, b);
}

#[test]
fn skipped_directories_and_binary_files_stay_out() {
    let tmp = mixed_fixture();
    std::fs::create_dir(tmp.path().join("node_modules")).unwrap();
    std::fs::write(tmp.path().join("node_modules/dep.md"), "NEEDLE-18 dep\n").unwrap();
    std::fs::write(
        tmp.path().join("image.png"),
        [0x89, b'P', b'N', b'G', 0xff, 0xfe],
    )
    .unwrap();
    let v = search_json(&["--regex", "NEEDLE-18"], tmp.path());
    let files = files_of(&v);
    assert!(
        !files.iter().any(|f| f.contains("node_modules")),
        "{files:?}"
    );
    assert_eq!(v["total_files_searched"], 6, "report: {v}");
    assert!(
        v.get("warnings").is_none(),
        "no skip warnings expected: {v}"
    );
}

/// Walk order is lexicographic: a.md holds 250 matching lines (more than the
/// regex collector's cap of `max(top_k * 10, 200)` = 200 at `-k 5`), so the
/// collector stops inside it and never reaches b.py, y.md and z.yaml.
fn cap_fixture() -> TempDir {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    let many: String = (0..250).map(|i| format!("NEEDLE-CAP line {i}\n")).collect();
    std::fs::write(root.join("a.md"), many).unwrap();
    std::fs::write(root.join("b.py"), "x = \"NEEDLE-CAP py\"\n").unwrap();
    std::fs::write(root.join("y.md"), "NEEDLE-CAP md\n").unwrap();
    std::fs::write(root.join("z.yaml"), "k: NEEDLE-CAP RARE-LAST\n").unwrap();
    tmp
}

fn search_json_k(args: &[&str], target: &Path, k: &str) -> serde_json::Value {
    let mut a: Vec<&str> = vec!["search"];
    a.extend_from_slice(args);
    a.push(target.to_str().unwrap());
    a.extend_from_slice(&["-k", k, "--no-callgraph", "-f", "json"]);
    let (stdout, code) = run(&a);
    assert_eq!(code, Some(0), "exit code for {a:?}");
    serde_json::from_str(&stdout).expect("stdout must be a JSON report")
}

#[test]
fn match_cap_does_not_claim_files_it_never_reached() {
    // The collector stopped inside a.md: b.py, y.md and z.yaml were not searched,
    // so the report must not count them, name their languages, or look complete.
    let tmp = cap_fixture();
    let v = search_json_k(&["--regex", "NEEDLE-CAP"], tmp.path(), "5");
    assert_eq!(v["total_files_searched"], 1, "report: {v}");
    assert_eq!(
        strings(&v["languages_searched"]),
        ["markdown"],
        "report: {v}"
    );
    let warnings = strings(&v["warnings"]);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("match limit") && w.contains("3 more file(s) were not searched")),
        "a truncation warning is required: {warnings:?}"
    );
    assert!(
        v.get("files_skipped").is_none(),
        "nothing was unreadable: {v}"
    );
}

#[test]
fn raised_cap_reaches_every_file_with_full_coverage() {
    // `-k 300` lifts the cap to 3000 matches and holds every card (253 matches):
    // the rare last match is found and the coverage claims are complete, with no
    // truncation warning.
    let tmp = cap_fixture();
    let v = search_json_k(&["--regex", "NEEDLE-CAP"], tmp.path(), "300");
    assert!(files_of(&v).contains("z.yaml"), "report: {v}");
    assert_eq!(v["total_files_searched"], 4, "report: {v}");
    assert_eq!(
        strings(&v["languages_searched"]),
        ["markdown", "python", "yaml"]
    );
    assert!(v.get("warnings").is_none(), "report: {v}");
}

#[test]
fn match_cap_is_honest_with_an_explicit_lang_too() {
    let tmp = cap_fixture();
    let v = search_json_k(
        &["--regex", "NEEDLE-CAP", "--lang", "markdown"],
        tmp.path(),
        "5",
    );
    assert_eq!(v["total_files_searched"], 1, "report: {v}");
    assert!(
        strings(&v["warnings"])
            .iter()
            .any(|w| w.contains("1 more file(s) were not searched")),
        "report: {v}"
    );
    assert!(v.get("languages_searched").is_none(), "report: {v}");
}
