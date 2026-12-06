//! search-top-k-notice-v1 (issue #19)
//!
//! `tldr search` cut its answer at `-k` (default 10) without saying so: the
//! header read "10 results from 153 files" while 47 cards matched. The report
//! now carries `total_matches` (cards found before the top-k cut) and
//! `truncated`; a regex/BM25 collection cap makes `total_matches` a lower bound
//! (`total_matches_is_lower_bound`). Text mode prints `showing N of M results`.
//! `-k 0` means no limit. `tldr references` text prints `showing N of M` when
//! `--limit` cut the list. Exit code stays 0 throughout.

use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

fn tldr_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_tldr"))
}

/// (stdout, stderr, exit code); `TLDR_QUIET` is removed so the stderr-note
/// tests do not depend on the caller's environment.
fn run(args: &[&str]) -> (String, String, Option<i32>) {
    let out = Command::new(tldr_bin())
        .args(args)
        .env_remove("TLDR_QUIET")
        .output()
        .expect("failed to execute tldr binary");
    (
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
        out.status.code(),
    )
}

/// `tldr search ARGS... TARGET --no-callgraph -f json`, exit code asserted 0.
fn search_json(args: &[&str], target: &Path) -> serde_json::Value {
    let mut a: Vec<&str> = vec!["search"];
    a.extend_from_slice(args);
    a.push(target.to_str().unwrap());
    a.extend_from_slice(&["--no-callgraph", "-f", "json"]);
    let (stdout, _stderr, code) = run(&a);
    assert_eq!(code, Some(0), "exit code for {a:?}");
    serde_json::from_str(&stdout).expect("stdout must be a JSON report")
}

/// `tldr search ARGS... TARGET --no-callgraph -f text`: (stdout, stderr).
fn search_text(args: &[&str], target: &Path) -> (String, String) {
    let mut a: Vec<&str> = vec!["search"];
    a.extend_from_slice(args);
    a.push(target.to_str().unwrap());
    a.extend_from_slice(&["--no-callgraph", "-f", "text"]);
    let (stdout, stderr, code) = run(&a);
    assert_eq!(code, Some(0), "exit code for {a:?}");
    (stdout, stderr)
}

/// A Python file of `n` functions, 9 lines apart (more than the BM25 window
/// merge gap), each holding `needle` on exactly one line: one card per function.
fn write_funcs(root: &Path, file: &str, n: usize, needle: &str) {
    let mut src = String::new();
    for i in 0..n {
        src.push_str(&format!(
            "def f{i}():\n    \"\"\"Padding line one.\"\"\"\n    # padding two\n    # padding three\n    x = \"{needle}\"\n    # padding five\n    # padding six\n    return x\n\n"
        ));
    }
    std::fs::write(root.join(file), src).unwrap();
}

fn results_len(v: &serde_json::Value) -> usize {
    v["results"].as_array().unwrap().len()
}

/// 15 cards; `-k 5` cuts 10 of them (exact count, no collection cap hit).
fn cut_fixture(needle: &str) -> TempDir {
    let tmp = TempDir::new().unwrap();
    write_funcs(tmp.path(), "a.py", 15, needle);
    tmp
}

#[test]
fn regex_cut_by_top_k_reports_exact_total_and_truncated() {
    let tmp = cut_fixture("CUTNEEDLE");
    let v = search_json(&["--regex", "CUTNEEDLE", "-k", "5"], tmp.path());
    assert_eq!(results_len(&v), 5, "report: {v}");
    assert_eq!(
        v["total_results"], 5,
        "total_results keeps its meaning: {v}"
    );
    assert_eq!(v["total_matches"], 15, "report: {v}");
    assert_eq!(v["truncated"], true, "report: {v}");
    assert!(
        v.get("total_matches_is_lower_bound").is_none(),
        "no collection cap was hit, the total is exact: {v}"
    );
}

#[test]
fn bm25_cut_by_top_k_reports_exact_total_and_truncated() {
    let tmp = cut_fixture("zebraquux");
    let v = search_json(&["zebraquux", "-k", "5"], tmp.path());
    assert_eq!(results_len(&v), 5, "report: {v}");
    assert_eq!(v["total_results"], 5, "report: {v}");
    assert_eq!(v["total_matches"], 15, "report: {v}");
    assert_eq!(v["truncated"], true, "report: {v}");
    assert!(
        v.get("total_matches_is_lower_bound").is_none(),
        "report: {v}"
    );
}

#[test]
fn nothing_cut_has_no_truncated_key_and_no_notice() {
    let tmp = cut_fixture("CUTNEEDLE");
    for args in [
        &["--regex", "CUTNEEDLE", "-k", "100"][..],
        &["CUTNEEDLE", "-k", "100"][..],
    ] {
        let v = search_json(args, tmp.path());
        assert_eq!(results_len(&v), 15, "args {args:?}: {v}");
        assert!(v.get("truncated").is_none(), "args {args:?}: {v}");
        assert!(
            v.get("total_matches_is_lower_bound").is_none(),
            "args {args:?}: {v}"
        );
        assert_eq!(v["total_matches"], 15, "args {args:?}: {v}");
        let (text, _) = search_text(args, tmp.path());
        assert!(
            !text.contains("showing"),
            "args {args:?}: no line when nothing was cut: {text}"
        );
    }
}

#[test]
fn no_match_has_no_truncated_key_and_no_notice() {
    let tmp = cut_fixture("CUTNEEDLE");
    let v = search_json(&["--regex", "ABSENT-TOKEN-19"], tmp.path());
    assert_eq!(results_len(&v), 0, "report: {v}");
    assert!(v.get("truncated").is_none(), "report: {v}");
    assert!(v.get("total_matches").is_none(), "zero is omitted: {v}");
}

#[test]
fn text_mode_prints_showing_n_of_m_when_cut() {
    let tmp = cut_fixture("CUTNEEDLE");
    for args in [
        &["--regex", "CUTNEEDLE", "-k", "5"][..],
        &["CUTNEEDLE", "-k", "5"][..],
    ] {
        let (text, _) = search_text(args, tmp.path());
        assert!(
            text.contains("showing 5 of 15 results (raise -k, or -k 0 for all)"),
            "args {args:?}: {text}"
        );
    }
}

#[test]
fn k_zero_means_no_limit_in_regex_and_bm25() {
    let tmp = cut_fixture("CUTNEEDLE");
    for args in [
        &["--regex", "CUTNEEDLE", "-k", "0"][..],
        &["CUTNEEDLE", "-k", "0"][..],
    ] {
        let v = search_json(args, tmp.path());
        assert_eq!(results_len(&v), 15, "args {args:?}: {v}");
        assert_eq!(v["total_results"], 15, "args {args:?}: {v}");
        assert!(v.get("truncated").is_none(), "args {args:?}: {v}");
    }
}

#[test]
fn k_zero_means_no_limit_in_hybrid_and_literal_fallback() {
    let tmp = cut_fixture("CUTNEEDLE");
    // hybrid: BM25 ranks files, the regex filters; one file, so one fused card
    // group; the point is that `-k 0` does not return nothing.
    let v = search_json(
        &["CUTNEEDLE", "--hybrid", "CUTNEEDLE", "-k", "0"],
        tmp.path(),
    );
    assert!(results_len(&v) >= 1, "hybrid -k 0 must not be empty: {v}");
    // literal fallback: every query token is a stopword, so the query runs as
    // a literal substring (`def ` is in every function).
    let v = search_json(&["def ", "-k", "0"], tmp.path());
    assert_eq!(results_len(&v), 15, "literal fallback -k 0: {v}");
    assert!(v.get("truncated").is_none(), "literal fallback -k 0: {v}");
}

/// 30 files x 10 one-match functions = 300 hits, more than the regex
/// collection cap of max(10 x 1, 200) = 200 at `-k 1`.
fn regex_cap_fixture() -> TempDir {
    let tmp = TempDir::new().unwrap();
    for j in 0..30 {
        write_funcs(tmp.path(), &format!("m{j:02}.py"), 10, "CAPNEEDLE");
    }
    tmp
}

#[test]
fn regex_collection_cap_makes_the_total_a_lower_bound() {
    let tmp = regex_cap_fixture();
    let v = search_json(&["--regex", "CAPNEEDLE", "-k", "1"], tmp.path());
    assert_eq!(results_len(&v), 1, "report: {v}");
    assert_eq!(v["truncated"], true, "report: {v}");
    assert_eq!(v["total_matches_is_lower_bound"], true, "report: {v}");
    assert_eq!(v["total_matches"], 200, "report: {v}");
    let (text, _) = search_text(&["--regex", "CAPNEEDLE", "-k", "1"], tmp.path());
    assert!(
        text.contains("showing 1 of at least 200 results (raise -k, or -k 0 for all)"),
        "{text}"
    );
}

#[test]
fn k_zero_lifts_the_regex_collection_cap() {
    let tmp = regex_cap_fixture();
    let v = search_json(&["--regex", "CAPNEEDLE", "-k", "0"], tmp.path());
    assert_eq!(results_len(&v), 300, "report: {v}");
    assert_eq!(v["total_matches"], 300, "report: {v}");
    assert!(v.get("truncated").is_none(), "report: {v}");
    assert!(
        v.get("total_matches_is_lower_bound").is_none(),
        "report: {v}"
    );
    let warned = v["warnings"]
        .as_array()
        .map(|w| {
            w.iter()
                .any(|s| s.as_str().unwrap_or("").contains("match limit"))
        })
        .unwrap_or(false);
    assert!(!warned, "no match-limit warning without a cap: {v}");
}

#[test]
fn cap_hit_with_nothing_cut_still_says_at_least() {
    // One function with 250 matching lines: the collector stops at 200 hits,
    // all of them in the single card, so top-k cut nothing but the search did
    // not read every line.
    let tmp = TempDir::new().unwrap();
    let mut src = String::from("def big():\n");
    for _ in 0..250 {
        src.push_str("    x = \"ONEFN\"\n");
    }
    std::fs::write(tmp.path().join("big.py"), src).unwrap();
    let v = search_json(&["--regex", "ONEFN", "-k", "1"], tmp.path());
    assert_eq!(results_len(&v), 1, "report: {v}");
    assert_eq!(v["total_matches"], 1, "report: {v}");
    assert_eq!(v["truncated"], true, "report: {v}");
    assert_eq!(v["total_matches_is_lower_bound"], true, "report: {v}");
    let (text, _) = search_text(&["--regex", "ONEFN", "-k", "1"], tmp.path());
    assert!(
        text.contains("showing 1 of at least 1 results (raise -k, or -k 0 for all)"),
        "{text}"
    );
}

#[test]
fn bm25_collection_cap_makes_the_total_a_lower_bound() {
    // 60 windows exceed the BM25 collection cap of max(5 x 1, 50) = 50 at `-k 1`.
    let tmp = TempDir::new().unwrap();
    write_funcs(tmp.path(), "a.py", 60, "zebraquux");
    let v = search_json(&["zebraquux", "-k", "1"], tmp.path());
    assert_eq!(results_len(&v), 1, "report: {v}");
    assert_eq!(v["truncated"], true, "report: {v}");
    assert_eq!(v["total_matches_is_lower_bound"], true, "report: {v}");
    let v = search_json(&["zebraquux", "-k", "0"], tmp.path());
    assert_eq!(results_len(&v), 60, "-k 0 lifts the BM25 cap: {v}");
    assert!(v.get("truncated").is_none(), "report: {v}");
}

/// One function-per-line file with 1100 matching functions, searched with `-k 0`.
fn big_k_zero_fixture() -> TempDir {
    let tmp = TempDir::new().unwrap();
    let mut src = String::new();
    for i in 0..1100 {
        src.push_str(&format!("def g{i}():\n    return \"BIGNEEDLE\"\n"));
    }
    std::fs::write(tmp.path().join("big.py"), src).unwrap();
    tmp
}

#[test]
fn k_zero_over_1000_results_prints_one_stderr_note() {
    let tmp = big_k_zero_fixture();
    let target = tmp.path().to_str().unwrap();
    let (stdout, stderr, code) = run(&[
        "search",
        "--regex",
        "BIGNEEDLE",
        target,
        "--no-callgraph",
        "-f",
        "text",
        "-k",
        "0",
    ]);
    assert_eq!(code, Some(0));
    assert!(stdout.contains("1100 results"), "stdout: {stdout}");
    assert_eq!(
        stderr.matches("returned 1100 results").count(),
        1,
        "stderr: {stderr}"
    );
}

#[test]
fn stderr_note_is_silenced_by_quiet_and_tldr_quiet() {
    let tmp = big_k_zero_fixture();
    let target = tmp.path().to_str().unwrap();
    let args = [
        "search",
        "--regex",
        "BIGNEEDLE",
        target,
        "--no-callgraph",
        "-f",
        "text",
        "-k",
        "0",
    ];
    let (_, stderr, code) = run(&[
        "-q", args[0], args[1], args[2], args[3], args[4], args[5], args[6], args[7], args[8],
    ]);
    assert_eq!(code, Some(0));
    assert!(
        !stderr.contains("returned 1100 results"),
        "--quiet: {stderr}"
    );
    let out = Command::new(tldr_bin())
        .args(args)
        .env("TLDR_QUIET", "1")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(
        !String::from_utf8_lossy(&out.stderr).contains("returned 1100 results"),
        "TLDR_QUIET"
    );
}

#[test]
fn k_zero_under_1000_results_prints_no_stderr_note() {
    let tmp = cut_fixture("CUTNEEDLE");
    let (_, stderr) = search_text(&["--regex", "CUTNEEDLE", "-k", "0"], tmp.path());
    assert!(!stderr.contains("returned"), "stderr: {stderr}");
}

#[test]
fn references_text_says_showing_n_of_m_when_cut() {
    let tmp = TempDir::new().unwrap();
    let mut src = String::from("def target():\n    return 1\n\n");
    for i in 0..25 {
        src.push_str(&format!("def caller{i}():\n    return target()\n\n"));
    }
    std::fs::write(tmp.path().join("m.py"), src).unwrap();
    let dir = tmp.path().to_str().unwrap();
    let (json, _, code) = run(&["references", "target", dir, "-n", "5", "-f", "json"]);
    assert_eq!(code, Some(0));
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let total = v["total_references"].as_u64().unwrap();
    assert!(total > 5, "fixture must exceed the limit: {v}");
    let (text, _, code) = run(&["references", "target", dir, "-n", "5", "-f", "text"]);
    assert_eq!(code, Some(0));
    assert!(
        text.contains(&format!("showing 5 of {total} references")),
        "text: {text}"
    );
    let (text, _, code) = run(&["references", "target", dir, "-n", "500", "-f", "text"]);
    assert_eq!(code, Some(0));
    assert!(!text.contains("showing"), "nothing cut: {text}");
}

#[test]
fn text_mode_shows_the_match_limit_warning_when_no_file_was_skipped() {
    let tmp = regex_cap_fixture();
    let v = search_json(&["--regex", "CAPNEEDLE", "-k", "1"], tmp.path());
    assert!(v.get("files_skipped").is_none(), "no file skipped: {v}");
    let (text, _) = search_text(&["--regex", "CAPNEEDLE", "-k", "1"], tmp.path());
    assert!(
        text.contains("Search stopped at its match limit"),
        "the partial-results warning must be visible in text mode: {text}"
    );
    assert!(
        !text.contains("Files skipped"),
        "a match limit is not a skipped file: {text}"
    );
    // The last file searched is cut at the cap with no file left over: the other
    // warning variant must be visible too.
    let single = TempDir::new().unwrap();
    let mut src = String::from("def big():\n");
    for _ in 0..250 {
        src.push_str("    x = \"ONEFN\"\n");
    }
    std::fs::write(single.path().join("big.py"), src).unwrap();
    let (text, _) = search_text(&["--regex", "ONEFN", "-k", "1"], single.path());
    assert!(text.contains("Search reached its match limit"), "{text}");
    assert!(!text.contains("Files skipped"), "{text}");
}
