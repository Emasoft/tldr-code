//! logs-gh-run-v1 — regression suite for issue #15 (TRDD-2X0BI3CT).
//!
//! `gh run view <id> --log` writes `<job>\t<step>\t<ISO timestamp> <text>`
//! on every line, so no line STARTS with a timestamp and the whole file used
//! to collapse into ONE entry: `tldr logs FILE --grep X` then returned every
//! line. These tests pin the fix (a line with exactly two TAB-separated
//! fields followed by an ISO-8601 `T` timestamp starts an entry) and the
//! cases that must NOT change (plain logs, stack traces, tab-separated
//! non-logs, byte/line spans with CRLF and non-UTF-8 bytes).

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn tldr_cmd() -> Command {
    Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
}

/// The reproducer from the issue: four `gh run view --log` lines.
const GH_RUN: &str = "\
build\tUnit tests\t2026-11-27T01:42:36.6962342Z RUN vitest
build\tUnit tests\t2026-11-27T01:42:37.1000000Z  ok src/a.test.ts
build\tUnit tests\t2026-11-27T01:42:38.2000000Z  FAIL src/b.test.ts > case
build\tUnit tests\t2026-11-27T01:42:39.3000000Z  ok src/c.test.ts
";

fn write_log(dir: &TempDir, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, bytes).expect("write log fixture");
    path
}

fn run_logs(file: &Path, format: &str, extra: &[&str]) -> Vec<u8> {
    let output = tldr_cmd()
        .args([
            "logs",
            file.to_str().expect("utf-8 path"),
            "--format",
            format,
        ])
        .args(extra)
        .output()
        .expect("run tldr logs");
    assert!(
        output.status.success(),
        "tldr logs {:?} failed: stderr = {}",
        extra,
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn logs_json(file: &Path, extra: &[&str]) -> Value {
    serde_json::from_slice(&run_logs(file, "json", extra)).expect("parse logs JSON")
}

/// The issue's reproducer, text mode: only the FAIL line comes back.
#[test]
fn reproducer_text_returns_only_the_fail_line() {
    let dir = TempDir::new().expect("tempdir");
    let file = write_log(&dir, "gh-run.log", GH_RUN.as_bytes());
    let out = String::from_utf8(run_logs(&file, "text", &["--grep", "FAIL"])).expect("utf-8");
    assert_eq!(
        out,
        "build\tUnit tests\t2026-11-27T01:42:38.2000000Z  FAIL src/b.test.ts > case\n"
    );
}

/// The reproducer in JSON: 4 entries, 1 matched, exact line and byte spans,
/// timestamp is the ISO text alone.
#[test]
fn reproducer_json_has_one_entry_per_line_with_exact_spans() {
    let dir = TempDir::new().expect("tempdir");
    let file = write_log(&dir, "gh-run.log", GH_RUN.as_bytes());

    let all = logs_json(&file, &[]);
    assert_eq!(all["total_entries"], 4);
    assert_eq!(all["matched"], 4);

    let doc = logs_json(&file, &["--grep", "FAIL"]);
    assert_eq!(doc["total_entries"], 4);
    assert_eq!(doc["matched"], 1);
    let e = &doc["entries"][0];
    assert_eq!(e["line_start"], 3);
    assert_eq!(e["line_end"], 3);
    assert_eq!(e["timestamp"], "2026-11-27T01:42:38.2000000Z");
    let (bs, be) = (
        e["byte_start"].as_u64().expect("byte_start") as usize,
        e["byte_end"].as_u64().expect("byte_end") as usize,
    );
    assert_eq!(
        &GH_RUN[bs..be],
        "build\tUnit tests\t2026-11-27T01:42:38.2000000Z  FAIL src/b.test.ts > case"
    );
}

/// A U+FEFF byte-order mark on a step's first line does not hide the
/// boundary and is not part of the timestamp.
#[test]
fn bom_on_first_line_of_a_step_still_starts_an_entry() {
    let dir = TempDir::new().expect("tempdir");
    // Real gh logs carry the mark right before the timestamp; a mark at the
    // start of the file must not hide the boundary either.
    let content = "\u{feff}build\tUnit tests\t2026-11-27T01:42:36.5Z first\nbuild\tUnit tests\t2026-11-27T01:42:37.5Z second\nbuild\tLint\t\u{feff}2026-11-27T01:42:38.5Z ##[error]third\n";
    let file = write_log(&dir, "bom.log", content.as_bytes());
    let doc = logs_json(&file, &[]);
    assert_eq!(doc["total_entries"], 3);
    assert_eq!(doc["entries"][0]["timestamp"], "2026-11-27T01:42:36.5Z");
    assert_eq!(doc["entries"][0]["byte_start"], 0);
    assert_eq!(doc["entries"][1]["line_start"], 2);
    assert_eq!(doc["entries"][2]["timestamp"], "2026-11-27T01:42:38.5Z");
    assert_eq!(doc["entries"][2]["level"], "error");
}

/// `--from`/`--to` work on the ISO text of a gh-run line.
#[test]
fn from_to_window_uses_the_iso_timestamp() {
    let dir = TempDir::new().expect("tempdir");
    let file = write_log(&dir, "gh-run.log", GH_RUN.as_bytes());
    let doc = logs_json(
        &file,
        &[
            "--from",
            "2026-11-27T01:42:37.5Z",
            "--to",
            "2026-11-27T01:42:38.5Z",
        ],
    );
    assert_eq!(doc["matched"], 1);
    assert_eq!(doc["unfilterable"], 0);
    assert_eq!(doc["entries"][0]["line_start"], 3);
}

/// The level comes only from the text AFTER the timestamp: a job or step
/// called "error check" must not set it; `##[error]` / `##[warning]` do.
#[test]
fn level_is_looked_up_after_the_timestamp_only() {
    let dir = TempDir::new().expect("tempdir");
    let content = "\
error check\tfatal step\t2026-11-27T01:00:00Z plain text
build\ttest\t2026-11-27T01:00:01Z ##[error]boom
build\ttest\t2026-11-27T01:00:02Z ##[warning]careful
build\ttest\t2026-11-27T01:00:03Z all good
";
    let file = write_log(&dir, "levels.log", content.as_bytes());
    let doc = logs_json(&file, &[]);
    assert_eq!(doc["total_entries"], 4);
    assert!(
        doc["entries"][0]["level"].is_null(),
        "job/step must not set level"
    );
    assert_eq!(doc["entries"][1]["level"], "error");
    assert_eq!(doc["entries"][2]["level"], "warn");
    assert!(doc["entries"][3]["level"].is_null());
    assert_eq!(logs_json(&file, &["--level", "error"])["matched"], 1);
    assert_eq!(logs_json(&file, &["--level", "warn"])["matched"], 1);
}

/// Job/step may contain spaces, be empty, or be `UNKNOWN STEP`; the empty
/// job field must not be lost.
#[test]
fn job_and_step_may_be_empty_or_contain_spaces() {
    let dir = TempDir::new().expect("tempdir");
    let content = "\
Run all the tests\tUNKNOWN STEP\t2026-11-27T01:00:00Z a
\t\t2026-11-27T01:00:01Z b
job\t\t2026-11-27T01:00:02Z c
\tstep\t2026-11-27T01:00:03Z d
";
    let file = write_log(&dir, "fields.log", content.as_bytes());
    let doc = logs_json(&file, &[]);
    assert_eq!(doc["total_entries"], 4);
}

/// A non-timestamped line inside a gh log (stack frame, wrapped text) is a
/// continuation of the previous entry, so `--grep` finds the entry by it.
#[test]
fn continuation_inside_a_gh_log_attaches_to_its_entry() {
    let dir = TempDir::new().expect("tempdir");
    let content = "\
build\ttest\t2026-11-27T01:00:00Z start
build\ttest\t2026-11-27T01:00:01Z Error: boom
    at Object.run (file.js:1:1)
a\tb\tnot a timestamp
build\ttest\t2026-11-27T01:00:02Z done
";
    let file = write_log(&dir, "cont.log", content.as_bytes());
    let doc = logs_json(&file, &[]);
    assert_eq!(doc["total_entries"], 3);
    assert_eq!(doc["entries"][1]["line_start"], 2);
    assert_eq!(doc["entries"][1]["line_end"], 4);
    let hit = logs_json(&file, &["--grep", "file.js"]);
    assert_eq!(hit["matched"], 1);
    assert_eq!(hit["entries"][0]["line_start"], 2);
}

/// CRLF line endings: spans exclude the trailing `\r\n` and stay exact; a
/// non-UTF-8 byte in the text does not shift the offsets.
#[test]
fn crlf_and_non_utf8_keep_spans_exact() {
    let dir = TempDir::new().expect("tempdir");
    let mut bytes: Vec<u8> = Vec::new();
    bytes.extend_from_slice(b"build\tstep\t2026-11-27T01:00:00Z one\r\n");
    bytes.extend_from_slice(b"build\tstep\t2026-11-27T01:00:01Z bad \xff\xfe byte\r\n");
    bytes.extend_from_slice(b"build\tstep\t2026-11-27T01:00:02Z three\r\n");
    let file = write_log(&dir, "crlf.log", &bytes);
    let doc = logs_json(&file, &[]);
    assert_eq!(doc["total_entries"], 3);
    let rows = doc["entries"].as_array().expect("entries array");
    let spans: Vec<(usize, usize)> = rows
        .iter()
        .map(|e| {
            (
                e["byte_start"].as_u64().expect("byte_start") as usize,
                e["byte_end"].as_u64().expect("byte_end") as usize,
            )
        })
        .collect();
    assert_eq!(
        &bytes[spans[0].0..spans[0].1],
        b"build\tstep\t2026-11-27T01:00:00Z one"
    );
    assert_eq!(
        &bytes[spans[1].0..spans[1].1],
        b"build\tstep\t2026-11-27T01:00:01Z bad \xff\xfe byte"
    );
    assert_eq!(
        &bytes[spans[2].0..spans[2].1],
        b"build\tstep\t2026-11-27T01:00:02Z three"
    );
    assert_eq!(rows[1]["line_start"], 2);
    assert_eq!(rows[1]["line_end"], 2);
}

/// A plain log with a stack trace behaves exactly as before.
#[test]
fn plain_log_with_stack_trace_is_unchanged() {
    let dir = TempDir::new().expect("tempdir");
    let content = "\
2026-09-14T08:00:00Z INFO start
2026-09-14T08:00:01Z ERROR query failed
Traceback (most recent call last):
  File \"db.py\", line 42, in query
2026-09-14T08:00:02Z INFO done
";
    let file = write_log(&dir, "plain.log", content.as_bytes());
    let doc = logs_json(&file, &[]);
    assert_eq!(doc["total_entries"], 3);
    assert_eq!(doc["entries"][1]["line_start"], 2);
    assert_eq!(doc["entries"][1]["line_end"], 4);
    assert_eq!(doc["entries"][1]["level"], "error");
    assert_eq!(doc["entries"][1]["timestamp"], "2026-09-14T08:00:01Z");
}

/// Tab-separated lines that are not a gh log stay one entry: no ISO
/// timestamp in third place, a space-separated datetime, or a timestamp in
/// the FOURTH field are all continuations.
#[test]
fn tab_separated_non_log_stays_one_entry() {
    let dir = TempDir::new().expect("tempdir");
    let content = "\
a\tb\tc
d\te\tf
build\tstep\t2026-11-27 01:42:36Z space separated
build\tstep\tx\t2026-11-27T01:42:36Z fourth field
";
    let file = write_log(&dir, "tsv.log", content.as_bytes());
    let doc = logs_json(&file, &[]);
    assert_eq!(doc["total_entries"], 1);
    assert_eq!(doc["entries"][0]["line_start"], 1);
    assert_eq!(doc["entries"][0]["line_end"], 4);
    assert!(doc["entries"][0]["timestamp"].is_null());
}
