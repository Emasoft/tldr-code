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

/// Run `tldr search` in `mode` (`bm25`, `regex` or `hybrid`) on `target` and
/// return the JSON report and exit code. `--no-callgraph` keeps the run to the
/// search itself.
fn search_mode_json(mode: &str, target: &Path, extra: &[&str]) -> (serde_json::Value, Option<i32>) {
    let mut args = vec!["search"];
    match mode {
        "regex" => args.extend_from_slice(&["--regex", "NEEDLE"]),
        "hybrid" => args.extend_from_slice(&["NEEDLE", "--hybrid", "NEEDLE"]),
        _ => args.push("NEEDLE"),
    }
    args.push(target.to_str().unwrap());
    args.extend_from_slice(extra);
    args.extend_from_slice(&["--no-callgraph", "-f", "json"]);
    let out = Command::new(tldr_bin())
        .args(&args)
        .output()
        .expect("failed to execute tldr binary");
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let v: serde_json::Value = serde_json::from_str(&stdout)
        .expect("tldr stdout must be a JSON report (see args/stdout in the test context)");
    (v, out.status.code())
}

/// Names and kinds of the result cards, as `name:kind`.
fn card_names(v: &serde_json::Value) -> Vec<String> {
    v["results"]
        .as_array()
        .expect("results array")
        .iter()
        .map(|r| {
            format!(
                "{}:{}",
                r["name"].as_str().unwrap_or(""),
                r["kind"].as_str().unwrap_or("")
            )
        })
        .collect()
}

const PY_SCRIPT: &[u8] =
    b"#!/usr/bin/env python3\n\ndef NEEDLE_helper(x):\n    return x + 1\n\ndef other():\n    return 2\n";

/// TRDD-J67Z5SR9: BM25 and `--hybrid` search a named file whose extension is
/// unmapped, as `--regex` does. Before the fix both returned 0 results, exit 0.
fn assert_named_file_found_in_mode(mode: &str, name: &str, extra: &[&str]) {
    let (_tmp, target) = fixture(name, b"first line\nthe NEEDLE is here\nlast line\n");
    let (v, code) = search_mode_json(mode, &target, extra);
    assert_eq!(code, Some(0), "{mode} {name} {extra:?}: exit code");
    assert_eq!(
        v["total_files_searched"].as_u64(),
        Some(1),
        "{mode} {name} {extra:?}: named file must count as 1 searched; report: {v}"
    );
    // BM25 cards carry the matched term (lower-cased) and the window's line
    // range, not always the matching line, so compare case-insensitively.
    assert!(
        v["total_results"].as_u64().unwrap_or(0) >= 1
            && v["results"].to_string().to_lowercase().contains("needle"),
        "{mode} {name} {extra:?}: NEEDLE hit expected; report: {v}"
    );
}

#[test]
fn bm25_named_out_file() {
    assert_named_file_found_in_mode("bm25", "t.out", &[]);
}

#[test]
fn bm25_named_out_file_lang_text() {
    assert_named_file_found_in_mode("bm25", "t.out", &["--lang", "text"]);
}

#[test]
fn bm25_named_jsonl_file() {
    assert_named_file_found_in_mode("bm25", "t.jsonl", &[]);
}

#[test]
fn bm25_named_extensionless_file() {
    assert_named_file_found_in_mode("bm25", "noext", &[]);
}

#[test]
fn hybrid_named_out_file() {
    assert_named_file_found_in_mode("hybrid", "t.out", &[]);
}

#[test]
fn hybrid_named_extensionless_file() {
    assert_named_file_found_in_mode("hybrid", "noext", &[]);
}

/// A named binary file is not searched in BM25 and hybrid either, and the skip
/// is reported (as `--regex` does): `warnings` names the file with its reason,
/// `files_skipped` is 1, exit 0.
#[test]
fn bm25_and_hybrid_report_a_named_binary_file_as_skipped() {
    for mode in ["bm25", "hybrid", "regex"] {
        let (_tmp, target) = fixture("bin.out", b"\x00\x01NEEDLE\x00");
        let (v, code) = search_mode_json(mode, &target, &[]);
        assert_eq!(code, Some(0), "{mode}: exit code");
        assert_eq!(v["total_results"].as_u64(), Some(0), "{mode}: report: {v}");
        assert_eq!(v["files_skipped"].as_u64(), Some(1), "{mode}: report: {v}");
        let warnings = v["warnings"].as_array().expect("warnings array; report");
        assert!(
            warnings.iter().any(|w| w
                .as_str()
                .is_some_and(|s| s.contains("bin.out") && s.contains("binary file"))),
            "{mode}: binary skip must be named with its reason; report: {v}"
        );
    }
}

/// A DIRECTORY root keeps honoring extensions in BM25 too.
#[test]
fn bm25_directory_root_still_respects_extensions() {
    let (tmp, _target) = fixture("t.out", b"the NEEDLE is here\n");
    let (v, code) = search_mode_json("bm25", tmp.path(), &["--lang", "python"]);
    assert_eq!(code, Some(0));
    assert_eq!(
        v["total_files_searched"].as_u64(),
        Some(1),
        "only a.py is indexed under --lang python; report: {v}"
    );
    assert!(
        !v["results"].to_string().contains("NEEDLE"),
        "t.out must not be indexed from a directory root; report: {v}"
    );
}

/// An extensionless script named on the command line is classified by its
/// content: a Python shebang gives function cards in every mode, the same cards
/// as the same text named `tool.py`.
#[test]
fn extensionless_python_script_gets_function_cards() {
    for mode in ["regex", "bm25", "hybrid"] {
        let tmp = TempDir::new().unwrap();
        let bare = tmp.path().join("tool");
        let with_ext = tmp.path().join("tool.py");
        std::fs::write(&bare, PY_SCRIPT).unwrap();
        std::fs::write(&with_ext, PY_SCRIPT).unwrap();
        let (v_bare, code) = search_mode_json(mode, &bare, &[]);
        assert_eq!(code, Some(0), "{mode}: exit code");
        let (v_ext, _) = search_mode_json(mode, &with_ext, &[]);
        let names = card_names(&v_bare);
        assert!(
            names.iter().any(|n| n == "NEEDLE_helper:function"),
            "{mode}: function card expected for the shebang script; got {names:?}; report: {v_bare}"
        );
        assert_eq!(
            names,
            card_names(&v_ext),
            "{mode}: `tool` and `tool.py` must give the same cards"
        );
    }
}

/// Same for a Bash shebang, compared with the same text named `tool.sh`
/// (whatever cards Bash gives with an extension, it gives without one).
#[test]
fn extensionless_bash_script_matches_the_sh_cards() {
    let script = b"#!/bin/bash\nNEEDLE_fn() {\n  echo NEEDLE\n}\nNEEDLE_fn\n";
    for mode in ["regex", "bm25", "hybrid"] {
        let tmp = TempDir::new().unwrap();
        let bare = tmp.path().join("tool");
        let with_ext = tmp.path().join("tool.sh");
        std::fs::write(&bare, script).unwrap();
        std::fs::write(&with_ext, script).unwrap();
        let (v_bare, code) = search_mode_json(mode, &bare, &[]);
        assert_eq!(code, Some(0), "{mode}: exit code");
        let (v_ext, _) = search_mode_json(mode, &with_ext, &[]);
        let strip = |v: &serde_json::Value| -> Vec<String> {
            card_names(v)
                .into_iter()
                .map(|n| n.replace("tool.sh", "tool"))
                .collect()
        };
        assert!(
            strip(&v_ext).iter().any(|n| n.ends_with(":function")),
            "{mode}: baseline `tool.sh` must give a function card; report: {v_ext}"
        );
        assert_eq!(
            strip(&v_bare),
            strip(&v_ext),
            "{mode}: `tool` and `tool.sh` must give the same cards"
        );
    }
}

/// Content that names no supported language stays text: a plain file and an
/// unsupported shebang (perl) give a module card, never an error.
#[test]
fn unknown_content_stays_text() {
    for (name, content) in [
        ("plain", b"first\nthe NEEDLE is here\n".as_slice()),
        (
            "perlscript",
            b"#!/usr/bin/perl\nprint \"NEEDLE\\n\";\n".as_slice(),
        ),
    ] {
        for mode in ["regex", "bm25", "hybrid"] {
            let (_tmp, target) = fixture(name, content);
            let (v, code) = search_mode_json(mode, &target, &[]);
            assert_eq!(code, Some(0), "{name} {mode}: exit code");
            let names = card_names(&v);
            assert!(
                !names.is_empty() && names.iter().all(|n| n.ends_with(":module")),
                "{name} {mode}: module card(s) expected; got {names:?}; report: {v}"
            );
        }
    }
}

/// search-shebang-walk-v1 (issue 36): a DIRECTORY search takes a file with no
/// extension when its `#!` line names a searched language.
#[test]
fn directory_search_picks_up_a_python_shebang_script() {
    let (tmp, _target) = fixture("tool", PY_SCRIPT);
    for mode in ["regex", "bm25", "hybrid"] {
        let (v, code) = search_mode_json(mode, tmp.path(), &["--lang", "python"]);
        assert_eq!(code, Some(0), "{mode}: exit code");
        assert_eq!(
            v["total_files_searched"].as_u64(),
            Some(2),
            "{mode}: a.py and tool are searched; report: {v}"
        );
        assert!(
            card_names(&v).iter().any(|n| n == "NEEDLE_helper:function"),
            "{mode}: the script must get a function card; report: {v}"
        );
    }
}

/// Bash scripts with and without an extension, a Python script, a file with no
/// shebang, a binary file and (on unix) a FIFO.
fn shebang_dir() -> TempDir {
    let tmp = TempDir::new().unwrap();
    let write = |name: &str, content: &[u8]| {
        std::fs::write(tmp.path().join(name), content).unwrap();
    };
    write("run", b"#!/bin/bash\nNEEDLE_run() {\n  echo NEEDLE\n}\n");
    write(
        "copy.sh",
        b"#!/bin/bash\nNEEDLE_copy() {\n  echo NEEDLE\n}\n",
    );
    write("tool", PY_SCRIPT);
    write("LICENSE", b"NEEDLE licence text\n");
    write("blob", b"#!/bin/bash\n\0NEEDLE\0\n");
    // A FIFO with no writer blocks whoever opens it: the walk must not.
    #[cfg(unix)]
    assert!(Command::new("mkfifo")
        .arg(tmp.path().join("pipe"))
        .status()
        .unwrap()
        .success());
    tmp
}

/// Sorted, de-duplicated file names of the result cards.
fn result_files(v: &serde_json::Value) -> Vec<String> {
    let mut files: Vec<String> = v["results"]
        .as_array()
        .expect("results array")
        .iter()
        .map(|r| {
            Path::new(r["file"].as_str().expect("file"))
                .file_name()
                .expect("file name")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    files.sort();
    files.dedup();
    files
}

#[test]
fn directory_search_picks_up_a_bash_shebang_script() {
    let tmp = shebang_dir();
    for mode in ["regex", "bm25", "hybrid"] {
        let (v, code) = search_mode_json(mode, tmp.path(), &["--lang", "bash"]);
        assert_eq!(code, Some(0), "{mode}: exit code");
        assert_eq!(result_files(&v), ["copy.sh", "run"], "{mode}: report: {v}");
        assert_eq!(
            v["total_files_searched"].as_u64(),
            Some(2),
            "{mode}: report: {v}"
        );
        assert!(
            card_names(&v).iter().any(|n| n == "NEEDLE_run:function"),
            "{mode}: the script must get a function card; report: {v}"
        );
    }
}

#[test]
fn all_languages_regex_search_takes_shebang_scripts_only() {
    let tmp = shebang_dir();
    let (v, code) = search_json(tmp.path(), &["--no-callgraph"]);
    assert_eq!(code, Some(0), "exit code");
    assert_eq!(
        result_files(&v),
        ["LICENSE", "copy.sh", "run", "tool"],
        "report: {v}"
    );
    assert_eq!(v["total_files_searched"].as_u64(), Some(4), "report: {v}");
    assert_eq!(
        v["languages_searched"],
        serde_json::json!(["bash", "python"]),
        "report: {v}"
    );
}

/// An unreadable named file is reported in BM25 and hybrid with the reason
/// `--regex` gives (`permission denied`), not dropped. Skipped when the process
/// can read it anyway (root).
#[cfg(unix)]
#[test]
fn bm25_and_hybrid_report_an_unreadable_named_file() {
    use std::os::unix::fs::PermissionsExt;
    for mode in ["bm25", "hybrid", "regex"] {
        let (_tmp, target) = fixture("locked.out", b"the NEEDLE is here\n");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o000))
            .expect("chmod 000");
        if std::fs::File::open(&target).is_ok() {
            return;
        }
        let (v, code) = search_mode_json(mode, &target, &[]);
        assert_eq!(code, Some(0), "{mode}: exit code");
        assert_eq!(v["total_results"].as_u64(), Some(0), "{mode}: report: {v}");
        let warnings = v["warnings"].as_array().expect("warnings array; report");
        assert!(
            warnings.iter().any(|w| w
                .as_str()
                .is_some_and(|s| s.contains("locked.out") && s.contains("permission denied"))),
            "{mode}: permission skip must be named; report: {v}"
        );
    }
}
