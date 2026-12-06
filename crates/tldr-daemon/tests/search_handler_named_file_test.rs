//! search-named-file-parity-v1 (TRDD-90PAM0Z3): the tldr-daemon `search` handler
//! answers for a FILE as the served project as the CLI `--regex` does.
//!
//! The handler searches `state.project()` (it takes no path). The CLI reports a
//! named file it could not search (binary, unreadable) in `warnings` /
//! `files_skipped`; the handler called `tldr_core::search`, which drops that
//! line, so the answer was an empty match list with no reason. The fix is
//! additive: the two fields are present only when something was skipped.
//!
//! Assertions run against the SERIALIZED response, the wire a consumer reads.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::{extract::State, Json};
use serde_json::Value;
use tempfile::TempDir;

use tldr_daemon::handlers::search::{search, SearchRequest};
use tldr_daemon::server::compute_socket_path;
use tldr_daemon::state::DaemonState;

fn make_state(project_root: PathBuf) -> Arc<DaemonState> {
    let socket = compute_socket_path(&project_root, "1.0");
    Arc::new(DaemonState::new(project_root, socket))
}

/// Run the `search` handler for `NEEDLE` with `project` as the served root and
/// return the serialized response body.
async fn run_search(project: &Path) -> Value {
    let state = make_state(project.to_path_buf());
    let response = search(
        State(state),
        Json(SearchRequest {
            pattern: "NEEDLE".to_string(),
            extensions: None,
            context_lines: None,
            max_results: 100,
            max_files: 50,
        }),
    )
    .await;
    // `HandlerError` has no `Debug`, so `Result::expect` does not compile; `.ok()`
    // drops the error type.
    let response = response.ok().expect("search handler returned an error");
    serde_json::to_value(&response.0).expect("response serializes")
}

fn fixture(name: &str, content: &[u8]) -> (TempDir, PathBuf) {
    let tmp = TempDir::new().expect("tempdir");
    let target = tmp.path().join(name);
    std::fs::write(&target, content).expect("write target");
    (tmp, target)
}

/// A named `.out` or extensionless file is searched; no skip fields.
#[tokio::test]
async fn named_file_is_searched_and_carries_no_skip_fields() {
    for name in ["t.out", "noext"] {
        let (_tmp, target) = fixture(name, b"first\nthe NEEDLE is here\nlast\n");
        let body = run_search(&target).await;
        let report = &body["result"];
        assert_eq!(report["total_matches"], 1, "{name}: payload: {body}");
        assert!(
            report.get("warnings").is_none() && report.get("files_skipped").is_none(),
            "{name}: a searched file must carry no skip fields; payload: {body}"
        );
    }
}

/// A named binary file is not searched; the skip is reported with its reason.
#[tokio::test]
async fn named_binary_file_is_reported_as_skipped() {
    let (_tmp, target) = fixture("bin.out", b"\x00\x01NEEDLE\x00");
    let body = run_search(&target).await;
    let report = &body["result"];
    assert_eq!(report["total_matches"], 0, "payload: {body}");
    assert_eq!(report["files_skipped"], 1, "payload: {body}");
    let warnings = report["warnings"]
        .as_array()
        .expect("warnings must serialize as an array");
    assert!(
        warnings.iter().any(|w| w
            .as_str()
            .is_some_and(|s| s.contains("bin.out") && s.contains("binary file"))),
        "binary skip must be named with its reason; payload: {body}"
    );
}

/// Control: a clean directory project carries no skip fields, so the assertions
/// above cannot be met by constants.
#[tokio::test]
async fn clean_directory_project_carries_no_skip_fields() {
    let (tmp, _target) = fixture("a.py", b"x = 1  # NEEDLE\n");
    let body = run_search(tmp.path()).await;
    let report = &body["result"];
    assert_eq!(report["total_matches"], 1, "payload: {body}");
    assert!(
        report.get("warnings").is_none() && report.get("files_skipped").is_none(),
        "payload: {body}"
    );
}
