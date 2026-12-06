//! search-named-file-v1 (issues #25, #27, skip half of #33)
//!
//! `tldr search --regex PAT <FILE>` where FILE is named explicitly must search
//! that file even when its extension is unmapped (`.out`, `.diff`, none) or
//! mapped to a language whose extension list omits it (`.jsonl` -> Json, whose
//! extensions are only `.json`). Before the fix the extension filter was applied
//! to the depth-0 root file too: 0 files searched, exit 0. A named binary file
//! is still not searched, and a DIRECTORY root keeps honoring extensions.

use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

fn tldr_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_tldr"))
}

/// Temp dir holding `a.py` plus `name` with `content`; returns (dir, target).
fn fixture(name: &str, content: &[u8]) -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("a.py"), "def a():\n    return 1\n").unwrap();
    let target = tmp.path().join(name);
    std::fs::write(&target, content).unwrap();
    (tmp, target)
}

fn search_json(target: &Path, extra: &[&str]) -> (serde_json::Value, Option<i32>) {
    let mut args = vec!["search", "--regex", "NEEDLE", target.to_str().unwrap()];
    args.extend_from_slice(extra);
    args.extend_from_slice(&["-f", "json"]);
    let out = Command::new(tldr_bin())
        .args(&args)
        .output()
        .expect("failed to execute tldr binary");
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let v: serde_json::Value = serde_json::from_str(&stdout)
        .expect("tldr stdout must be a JSON report (see args/stdout in the test context)");
    (v, out.status.code())
}

fn assert_named_file_found(name: &str, extra: &[&str]) {
    let (_tmp, target) = fixture(name, b"first line\nthe NEEDLE is here\nlast line\n");
    let (v, code) = search_json(&target, extra);
    assert_eq!(code, Some(0), "{name} {extra:?}: exit code");
    assert_eq!(
        v["total_files_searched"].as_u64(),
        Some(1),
        "{name} {extra:?}: named file must count as 1 searched; report: {v}"
    );
    assert!(
        v["total_results"].as_u64().unwrap_or(0) >= 1
            && v["results"].to_string().contains("NEEDLE"),
        "{name} {extra:?}: NEEDLE hit expected; report: {v}"
    );
}

#[test]
fn issue25_out_file_default_lang() {
    assert_named_file_found("t.out", &[]);
}

#[test]
fn issue25_out_file_lang_text() {
    assert_named_file_found("t.out", &["--lang", "text"]);
}

#[test]
fn issue27_jsonl_file_default_lang() {
    assert_named_file_found("t.jsonl", &[]);
}

#[test]
fn issue27_jsonl_file_lang_json() {
    assert_named_file_found("t.jsonl", &["--lang", "json"]);
}

#[test]
fn issue25_extensionless_file() {
    assert_named_file_found("noext", &[]);
}

#[test]
fn issue25_diff_file() {
    assert_named_file_found("t.diff", &[]);
}

#[test]
fn named_binary_file_is_not_reported() {
    let (_tmp, target) = fixture("bin.out", b"\x00\x01NEEDLE\x00");
    let (v, code) = search_json(&target, &[]);
    assert_eq!(code, Some(0));
    assert!(
        !v["results"].to_string().contains("NEEDLE"),
        "a named binary file must not be searched; report: {v}"
    );
    assert_eq!(v["total_results"].as_u64(), Some(0), "report: {v}");
}

/// A multibyte char straddling the 64 KiB sniff cut must not make a large text
/// file look binary (invalid-UTF-8 rule applied to a truncated prefix).
#[test]
fn large_utf8_file_with_char_at_sniff_boundary_is_searched() {
    let mut content = vec![b'a'; 65535];
    content.extend_from_slice("€".as_bytes()); // 3 bytes: straddles byte 65536
    content.extend_from_slice(b"\nthe NEEDLE is here\n");
    let (_tmp, target) = fixture("big.out", &content);
    let (v, code) = search_json(&target, &[]);
    assert_eq!(code, Some(0));
    assert_eq!(v["total_files_searched"].as_u64(), Some(1), "report: {v}");
    assert!(
        v["results"].to_string().contains("NEEDLE"),
        "large text file must be searched; report: {v}"
    );
}

#[test]
fn directory_root_still_respects_extensions() {
    let (tmp, _target) = fixture("t.out", b"the NEEDLE is here\n");
    let (v, code) = search_json(tmp.path(), &["--lang", "python"]);
    assert_eq!(code, Some(0));
    assert_eq!(
        v["total_files_searched"].as_u64(),
        Some(1),
        "only a.py is searched under --lang python; report: {v}"
    );
    assert!(
        !v["results"].to_string().contains("NEEDLE"),
        "t.out must not be searched from a directory root; report: {v}"
    );
}

/// issue 28: a dangling symlink in the walked tree is skipped, and the skip is
/// VISIBLE: named in `warnings`, counted in `files_skipped`, not in
/// `total_files_searched`.
#[cfg(unix)]
#[test]
fn issue28_dangling_link_is_listed_in_warnings() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("a.py"), "x = 'NEEDLE'\n").unwrap();
    std::os::unix::fs::symlink(tmp.path().join("gone.py"), tmp.path().join("broken.py")).unwrap();
    let (v, code) = search_json(tmp.path(), &["--lang", "python"]);
    assert_eq!(code, Some(0));
    assert!(v["results"].to_string().contains("NEEDLE"), "report: {v}");
    let warnings = v["warnings"].as_array().expect("warnings array; report");
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().is_some_and(|s| s.contains("broken.py"))),
        "dangling link must be named in warnings; report: {v}"
    );
    assert_eq!(v["files_skipped"].as_u64(), Some(1), "report: {v}");
    assert_eq!(v["total_files_searched"].as_u64(), Some(1), "report: {v}");
}
