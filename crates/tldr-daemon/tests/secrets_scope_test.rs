//! TRDD-9LWUVMOU: the tldr-daemon `secrets` route reports the files its scan
//! could not read.
//!
//! The handler serializes `tldr_core::SecretsReport`, whose additive
//! `files_skipped` and `warnings` fields are absent when nothing was skipped.
//! Assertions run against the SERIALIZED response, the wire a consumer reads.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::{extract::State, Json};
use serde_json::Value;
use tempfile::TempDir;

use tldr_daemon::handlers::security::{secrets, SecretsRequest};
use tldr_daemon::server::compute_socket_path;
use tldr_daemon::state::DaemonState;

fn make_state(project_root: PathBuf) -> Arc<DaemonState> {
    let socket = compute_socket_path(&project_root, "1.0");
    Arc::new(DaemonState::new(project_root, socket))
}

async fn run_secrets(project: &Path) -> Value {
    let state = make_state(project.to_path_buf());
    let response = secrets(
        State(state),
        Json(SecretsRequest {
            path: Some(project.to_str().expect("utf-8 path").to_string()),
            entropy_threshold: 4.5,
            include_test: false,
            severity_filter: None,
        }),
    )
    .await;
    assert!(response.is_ok(), "the handler answered an error");
    let Ok(response) = response else {
        return Value::Null;
    };
    serde_json::to_value(&response.0).expect("response serializes")
}

#[tokio::test]
async fn a_file_the_scan_could_not_read_is_reported() {
    let tmp = TempDir::new().expect("tempdir");
    std::fs::write(tmp.path().join("ok.py"), "x = 1\n").expect("write");
    // Text that is not UTF-8 (latin-1): scanned type, cannot be scanned.
    std::fs::write(tmp.path().join("latin1.json"), b"{\"name\": \"caf\xe9\"}\n").expect("write");

    let body = run_secrets(tmp.path()).await;
    let data = &body["result"];
    assert_eq!(data["files_scanned"], 1, "{body}");
    assert_eq!(data["files_skipped"], 1, "{body}");
    assert!(
        data["warnings"][0]
            .as_str()
            .is_some_and(|w| w.contains("latin1.json")),
        "{body}"
    );
}

#[tokio::test]
async fn a_complete_scan_has_no_skip_keys() {
    let tmp = TempDir::new().expect("tempdir");
    std::fs::write(tmp.path().join("ok.py"), "x = 1\n").expect("write");
    let body = run_secrets(tmp.path()).await;
    let data = &body["result"];
    assert!(data.get("files_skipped").is_none(), "{body}");
    assert!(data.get("warnings").is_none(), "{body}");
}
