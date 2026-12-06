//! search-named-file-parity-v1 (TRDD-90PAM0Z3): the MCP search tools answer for a
//! FILE named as the search root as the CLI does (commit c54d3630).
//!
//! The CLI searches a named file whatever its extension, and a binary or
//! unreadable named file is reported in `warnings` / `files_skipped` instead of a
//! bare empty answer. `tldr_bm25`, `tldr_search` and `tldr_semantic` called
//! `Bm25Index::from_project` / `tldr_core::search` / `hybrid_search`, which drop
//! the skip line, so a binary named file gave `total_results: 0` with no reason.
//!
//! The MCP list is the uncapped skip list (a named root yields at most one skip).

use std::path::PathBuf;

use serde_json::{json, Value};
use tempfile::TempDir;
use tldr_mcp::protocol::ToolsCallResult;
use tldr_mcp::tools::search::{handle_bm25, handle_search, handle_semantic};

const PY_SCRIPT: &[u8] =
    b"#!/usr/bin/env python3\n\ndef NEEDLE_helper(x):\n    return x + 1\n\ndef other():\n    return 2\n";

/// Temp dir holding `a.py` plus `name` with `content`; returns (dir, target).
fn fixture(name: &str, content: &[u8]) -> (TempDir, PathBuf) {
    let tmp = TempDir::new().expect("tempdir");
    std::fs::write(tmp.path().join("a.py"), "def a():\n    return 1\n").expect("write a.py");
    let target = tmp.path().join(name);
    std::fs::write(&target, content).expect("write target");
    (tmp, target)
}

fn report_of(result: &ToolsCallResult) -> Value {
    assert_ne!(
        result.is_error,
        Some(true),
        "tool returned an error: {}",
        result.content[0].text
    );
    serde_json::from_str(&result.content[0].text).expect("tool output is JSON")
}

/// Run one of the three search tools on `target` (no `language` argument).
fn run_tool(tool: &str, target: &std::path::Path) -> Value {
    let path = target.to_str().expect("utf-8 path");
    let result = match tool {
        "bm25" => handle_bm25(json!({"query": "NEEDLE", "path": path})),
        "regex" => handle_search(json!({"pattern": "NEEDLE", "path": path})),
        "semantic" => handle_semantic(json!({"query": "NEEDLE", "path": path})),
        other => unreachable!("unknown tool {other}"),
    };
    report_of(&result)
}

/// Like `run_tool`, with an explicit `language` argument (`tldr_bm25` and
/// `tldr_semantic` take one; `tldr_search` has none and ignores it).
fn run_tool_with_language(tool: &str, target: &std::path::Path, language: &str) -> Value {
    let path = target.to_str().expect("utf-8 path");
    let result = match tool {
        "bm25" => handle_bm25(json!({"query": "NEEDLE", "path": path, "language": language})),
        "regex" => handle_search(json!({"pattern": "NEEDLE", "path": path, "language": language})),
        "semantic" => {
            handle_semantic(json!({"query": "NEEDLE", "path": path, "language": language}))
        }
        other => unreachable!("unknown tool {other}"),
    };
    report_of(&result)
}

/// Number of hits in the report: `total_results` (bm25), `total_matches` (regex),
/// `results.len()` (semantic).
fn hit_count(tool: &str, v: &Value) -> usize {
    match tool {
        "regex" => v["total_matches"].as_u64().unwrap_or(0) as usize,
        "bm25" => v["total_results"].as_u64().unwrap_or(0) as usize,
        _ => v["results"].as_array().map_or(0, Vec::len),
    }
}

const TOOLS: [&str; 3] = ["bm25", "regex", "semantic"];

fn warnings_of(v: &Value) -> Vec<String> {
    v["warnings"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|w| w.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// A named file with an unmapped extension, or none, is searched by every tool,
/// with no `language` argument; the report carries no skip fields.
#[test]
fn named_out_and_extensionless_files_are_searched() {
    for (name, content) in [
        ("t.out", &b"first\nthe NEEDLE is here\nlast\n"[..]),
        ("noext", &b"first\nthe NEEDLE is here\nlast\n"[..]),
        ("tool", PY_SCRIPT),
    ] {
        for tool in TOOLS {
            let (_tmp, target) = fixture(name, content);
            let v = run_tool(tool, &target);
            assert!(
                hit_count(tool, &v) >= 1,
                "{tool} {name}: NEEDLE hit expected; report: {v}"
            );
            assert!(
                v.get("warnings").is_none() && v.get("files_skipped").is_none(),
                "{tool} {name}: a searched file must carry no skip fields; report: {v}"
            );
        }
    }
}

/// A named binary file is not searched and the skip is reported with its reason,
/// as the CLI does: `warnings` names the file, `files_skipped` is 1.
#[test]
fn named_binary_file_is_reported_as_skipped() {
    for tool in TOOLS {
        let (_tmp, target) = fixture("bin.out", b"\x00\x01NEEDLE\x00");
        let v = run_tool(tool, &target);
        assert_eq!(hit_count(tool, &v), 0, "{tool}: report: {v}");
        assert_eq!(v["files_skipped"].as_u64(), Some(1), "{tool}: report: {v}");
        let warnings = warnings_of(&v);
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("bin.out") && w.contains("binary file")),
            "{tool}: binary skip must be named with its reason; report: {v}"
        );
    }
}

/// A binary file inside a DIRECTORY root is not reported as skipped, as in the CLI.
#[test]
fn directory_root_adds_no_skip_fields() {
    let (tmp, _target) = fixture("bin.out", b"\x00\x01NEEDLE\x00");
    for tool in TOOLS {
        let v = run_tool(tool, tmp.path());
        assert!(
            v.get("warnings").is_none() && v.get("files_skipped").is_none(),
            "{tool}: a directory root must carry no skip fields; report: {v}"
        );
    }
}

/// TRDD-QLCVHO8W: the language of a named Bash shebang script does not affect the
/// MCP output. The tools never parse the file: `tldr_bm25` and `tldr_semantic`
/// build a BM25 index in which a named file is indexed whatever its extension (the
/// language only filters the files of a DIRECTORY), and `tldr_search` has no
/// language at all. So the report is the same with no `language` and with a right
/// (`bash`), wrong (`python`) or text language, and the script is found. A change
/// that lets the language decide a named file (an extension filter applied to the
/// root, a parse that needs the grammar) makes the reports differ and fails this.
#[test]
fn named_bash_script_output_does_not_depend_on_language() {
    let script = b"#!/bin/bash\nNEEDLE_fn() {\n  echo NEEDLE\n}\nNEEDLE_fn\n";
    for tool in TOOLS {
        let (_tmp, target) = fixture("tool", script);
        let default = run_tool(tool, &target);
        assert!(
            hit_count(tool, &default) >= 1,
            "{tool}: NEEDLE hit expected with no language; report: {default}"
        );
        for language in ["bash", "python", "text"] {
            assert_eq!(
                run_tool_with_language(tool, &target, language),
                default,
                "{tool}: language {language} must not change the report of a named file"
            );
        }
    }
}

/// An unreadable named file is reported with the reason the CLI gives
/// (`permission denied`). Skipped when the process can read it anyway (root).
#[cfg(unix)]
#[test]
fn named_unreadable_file_is_reported_as_skipped() {
    use std::os::unix::fs::PermissionsExt;
    for tool in TOOLS {
        let (_tmp, target) = fixture("locked.out", b"the NEEDLE is here\n");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o000))
            .expect("chmod 000");
        if std::fs::File::open(&target).is_ok() {
            return;
        }
        let v = run_tool(tool, &target);
        assert_eq!(hit_count(tool, &v), 0, "{tool}: report: {v}");
        assert_eq!(v["files_skipped"].as_u64(), Some(1), "{tool}: report: {v}");
        assert!(
            warnings_of(&v)
                .iter()
                .any(|w| w.contains("locked.out") && w.contains("permission denied")),
            "{tool}: permission skip must be named; report: {v}"
        );
    }
}
