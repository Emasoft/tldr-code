//! TRDD-3RTDMPCX - an MCP tool answer names the folders its walk could not
//! open, and two calls never share a list. Before this change the MCP server
//! never turned the walk record on, so a tool answer looked complete.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use serde_json::{json, Value};
use tempfile::TempDir;

use tldr_core::walker::{WalkIssue, WalkScope};
use tldr_mcp::protocol::ToolsCallResult;
use tldr_mcp::tools::ToolRegistry;

struct LockedProject {
    dir: TempDir,
    locked: PathBuf,
}

impl LockedProject {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("scoped-mcp-")
            .tempdir()
            .expect("tempdir");
        let good = dir.path().join("good");
        let locked = dir.path().join("locked");
        fs::create_dir(&good).expect("mkdir good");
        fs::create_dir(&locked).expect("mkdir locked");
        fs::write(good.join("mod.py"), "def helper():\n    return 1\n").expect("write");
        fs::write(locked.join("hidden.py"), "def hidden():\n    return 2\n").expect("write");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod 000");
        let project = LockedProject { dir, locked };
        assert!(
            fs::read_dir(&project.locked).is_err(),
            "the fixture folder must really be unreadable (running as root?)"
        );
        project
    }
}

impl Drop for LockedProject {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.locked, fs::Permissions::from_mode(0o755));
    }
}

fn first_text(result: &ToolsCallResult) -> String {
    serde_json::to_value(result).expect("serialize")["content"][0]["text"]
        .as_str()
        .expect("text")
        .to_string()
}

#[test]
fn a_tool_answer_names_the_unreadable_folder_and_a_clean_call_does_not() {
    let project = LockedProject::new();
    let clean = tempfile::tempdir().expect("clean dir");
    fs::write(clean.path().join("mod.py"), "def helper():\n    return 1\n").expect("write");
    let registry = ToolRegistry::new();

    let locked_result = registry.call_tool(
        "tldr_tree",
        json!({"path": project.dir.path().to_string_lossy()}),
    );
    let answer: Value = serde_json::from_str(&first_text(&locked_result)).expect("json answer");
    let warnings = answer["warnings"].as_array().expect("warnings list");
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().is_some_and(|w| w.contains("locked"))),
        "the answer must name the folder: {answer}"
    );
    assert_eq!(answer["files_skipped"], json!(1));

    // The next call, another folder, shares nothing with the first.
    let clean_result =
        registry.call_tool("tldr_tree", json!({"path": clean.path().to_string_lossy()}));
    let clean_answer: Value = serde_json::from_str(&first_text(&clean_result)).expect("json");
    assert!(
        clean_answer.get("warnings").is_none() && clean_answer.get("files_skipped").is_none(),
        "a clean call must not get a folder of an earlier call: {clean_answer}"
    );
}

#[test]
fn a_repeat_of_the_same_call_names_the_folder_again() {
    let project = LockedProject::new();
    let registry = ToolRegistry::new();
    let args = json!({"path": project.dir.path().to_string_lossy()});
    // `tldr_tree` is cached by the L1 cache: the replay carries the same warnings.
    for round in 0..3 {
        let result = registry.call_tool("tldr_tree", args.clone());
        assert!(
            first_text(&result).contains("locked"),
            "round {round} must name the folder"
        );
    }
}

#[test]
fn a_walk_tool_with_its_own_warnings_names_the_folder_once() {
    let project = LockedProject::new();
    let registry = ToolRegistry::new();
    let result = registry.call_tool(
        "tldr_calls",
        json!({"path": project.dir.path().to_string_lossy(), "language": "python"}),
    );
    let text = first_text(&result);
    assert!(
        text.contains("locked"),
        "tldr_calls must name the folder: {text}"
    );
}

#[test]
fn an_answer_that_is_not_a_json_object_gets_a_text_block() {
    let issues = vec![WalkIssue::new(
        Some(PathBuf::from("/x/locked")),
        "Permission denied",
    )];
    for mut result in [
        ToolsCallResult::text("[1, 2, 3]"),
        ToolsCallResult::text("plain text answer"),
        ToolsCallResult::error("Error: something failed"),
    ] {
        let before = result.content.len();
        result.push_walk_issues(&issues);
        let value = serde_json::to_value(&result).expect("serialize");
        assert_eq!(value["content"].as_array().unwrap().len(), before + 1);
        let block = value["content"][before]["text"].as_str().unwrap();
        assert!(block.starts_with("Files skipped: 1"), "block: {block}");
        assert!(block.contains("/x/locked"));
    }
    // Nothing recorded, nothing added.
    let mut untouched = ToolsCallResult::text("[1]");
    untouched.push_walk_issues(&[]);
    assert_eq!(untouched.content.len(), 1);
}

#[test]
fn the_call_scope_is_gone_when_the_call_returns() {
    let project = LockedProject::new();
    let registry = ToolRegistry::new();
    let _ = registry.call_tool(
        "tldr_tree",
        json!({"path": project.dir.path().to_string_lossy()}),
    );
    assert!(
        WalkScope::current().is_none(),
        "call_tool must leave no scope current on the server thread"
    );
}
