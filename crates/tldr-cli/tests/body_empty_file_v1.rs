//! body-empty-file-v1 (issues #24 and #31, duplicates)
//!
//! `tldr body <empty file> --from 1 --to 0` exited 1 with
//! "--from must be <= --to ... got 1..0". That is exactly what the
//! whole-file recipe `--to "$(grep -ac '' <file>)"` produces on an empty
//! file (0 lines). Contract: on a 0-line file, `--from 1 --to 0` prints
//! nothing and exits 0; on a non-empty file a reversed range stays an error.

use std::path::PathBuf;
use std::process::Command;

use tempfile::TempDir;

fn tldr_bin() -> PathBuf {
    // why: env!("CARGO_BIN_EXE_tldr") is the binary cargo built for THIS test
    // profile, so it cannot go stale like a hand-resolved target/debug path.
    PathBuf::from(env!("CARGO_BIN_EXE_tldr"))
}

fn run(args: &[&str]) -> (Vec<u8>, Vec<u8>, Option<i32>) {
    let out = Command::new(tldr_bin())
        .args(args)
        .output()
        .expect("failed to execute tldr binary");
    (out.stdout, out.stderr, out.status.code())
}

fn empty_file(dir: &TempDir) -> PathBuf {
    let p = dir.path().join("empty.txt");
    std::fs::write(&p, b"").expect("write empty file");
    p
}

#[test]
fn issue24_empty_file_text_prints_nothing_and_exits_zero() {
    let dir = TempDir::new().unwrap();
    let file = empty_file(&dir);
    let (stdout, stderr, code) = run(&[
        "body",
        file.to_str().unwrap(),
        "--from",
        "1",
        "--to",
        "0",
        "-f",
        "text",
    ]);
    assert_eq!(
        code,
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&stderr)
    );
    assert!(
        stdout.is_empty(),
        "stdout must be empty, got {:?}",
        String::from_utf8_lossy(&stdout)
    );
}

#[test]
fn issue24_empty_file_json_has_empty_body_and_zero_line_count() {
    let dir = TempDir::new().unwrap();
    let file = empty_file(&dir);
    let (stdout, stderr, code) = run(&[
        "body",
        file.to_str().unwrap(),
        "--from",
        "1",
        "--to",
        "0",
        "-f",
        "json",
    ]);
    assert_eq!(
        code,
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&stdout).expect("stdout must be JSON");
    assert_eq!(v["body"], "");
    assert_eq!(v["line_count"], 0);
    assert_eq!(v["byte_count"], 0);
}

#[test]
fn issue24_reversed_range_on_nonempty_file_still_errors() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("three.txt");
    std::fs::write(&file, "a\nb\nc\n").unwrap();
    let (_stdout, stderr, code) = run(&[
        "body",
        file.to_str().unwrap(),
        "--from",
        "3",
        "--to",
        "1",
        "-f",
        "text",
    ]);
    assert_ne!(code, Some(0), "reversed range must fail");
    let err = String::from_utf8_lossy(&stderr);
    assert!(err.contains("--from must be <= --to"), "stderr: {err}");
}

#[test]
fn issue24_one_to_zero_on_nonempty_file_still_errors() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("three.txt");
    std::fs::write(&file, "a\nb\nc\n").unwrap();
    let (_stdout, stderr, code) = run(&[
        "body",
        file.to_str().unwrap(),
        "--from",
        "1",
        "--to",
        "0",
        "-f",
        "text",
    ]);
    assert_ne!(code, Some(0), "1..0 on a non-empty file must fail");
    assert!(String::from_utf8_lossy(&stderr).contains("--from must be <= --to"));
}

#[test]
fn issue24_other_ranges_on_empty_file_still_error() {
    let dir = TempDir::new().unwrap();
    let file = empty_file(&dir);
    for (from, to) in [("2", "0"), ("1", "1")] {
        let (_stdout, stderr, code) = run(&[
            "body",
            file.to_str().unwrap(),
            "--from",
            from,
            "--to",
            to,
            "-f",
            "text",
        ]);
        assert_ne!(
            code,
            Some(0),
            "{from}..{to} on an empty file must still fail"
        );
        assert!(!stderr.is_empty());
    }
}
