//! Tests for TLDR Daemon
//!
//! Tests the daemon socket path computation, state management, and handler logic.
//! The daemon implementation is in crates/tldr-daemon.

// =============================================================================
// Socket protocol tests
// =============================================================================

mod socket_tests {
    use std::path::PathBuf;
    // why: the previous version of this test re-implemented the MD5 hashing
    // logic inline instead of calling the daemon's own function, so it could
    // never catch a regression in `compute_socket_path`/`compute_tcp_port`
    // itself (a fake/conceptual test — see tldr rule on tests that don't
    // exercise the code they claim to test).
    use tldr_daemon::server::{compute_socket_path, compute_tcp_port};

    #[test]
    fn daemon_socket_path_uses_hash() {
        // The socket path should contain an 8-hex-char hash of the project path.
        // Format: <tmp>/tldr-{hash}-v{version}.sock
        let project_path = PathBuf::from("/tmp/test-project");

        let socket_path = compute_socket_path(&project_path, "1.0");
        let file_name = socket_path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("socket path must have a file name");

        assert!(
            file_name.starts_with("tldr-") && file_name.ends_with("-v1.0.sock"),
            "unexpected socket file name: {}",
            file_name
        );
        let hash_prefix = &file_name["tldr-".len()..file_name.len() - "-v1.0.sock".len()];
        assert_eq!(hash_prefix.len(), 8);
        assert!(hash_prefix.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn daemon_tcp_port_in_valid_range() {
        // TCP port should be in range [49152, 59152)
        let project_path = PathBuf::from("/tmp/test-project");

        let port = compute_tcp_port(&project_path);

        assert!(port >= 49152);
        assert!(port < 59152);
    }
}

// =============================================================================
// Message format tests
// =============================================================================

mod message_tests {
    //! Wire-format tests: each one POSTs a real request body to the real route of
    //! `build_router` (the axum stack: JSON extraction, serde binding, handler,
    //! `DaemonResponse` envelope; no socket) over a small Python project and
    //! asserts on the handler output. They replace twelve tests (TRDD-MSBFEJLD)
    //! that parsed a JSON literal they had just written and never touched any
    //! daemon code. A renamed or retyped request field, a dropped parameter or a
    //! changed envelope makes them fail.
    //!
    //! `response_ok_format` was deleted, not replaced: `server::tests::
    //! test_daemon_response_ok` (src/server.rs) serializes a real `DaemonResponse`
    //! and the ping test below covers the envelope on the wire.

    use std::sync::Arc;

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::{json, Value};
    use tempfile::TempDir;
    use tldr_daemon::server::build_router;
    use tldr_daemon::state::DaemonState;
    use tower::ServiceExt; // `.oneshot`

    /// Line numbers matter: `helper` is lines 1-3, `process_data` 6-8, `main` 11-12.
    const MAIN_PY: &str = "def helper(x):\n    y = x + 1\n    return y\n\n\ndef process_data(a):\n    b = helper(a)\n    return b\n\n\ndef main():\n    process_data(1)\n";

    /// A project with `main.py`; the socket path is never bound (oneshot).
    fn project() -> (TempDir, Arc<DaemonState>) {
        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("main.py"), MAIN_PY).expect("write main.py");
        std::fs::write(dir.path().join("notes.txt"), "not python\n").expect("write notes.txt");
        let state = Arc::new(DaemonState::new(
            dir.path().to_path_buf(),
            dir.path().join("unused-test.sock"),
        ));
        (dir, state)
    }

    /// POST `body` to `route`; return the HTTP status and the JSON body.
    async fn post(state: &Arc<DaemonState>, route: &str, body: Value) -> (StatusCode, Value) {
        let response = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(route)
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .expect("request builds"),
            )
            .await
            .expect("oneshot serves the request");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body reads");
        let text = String::from_utf8_lossy(&bytes).to_string();
        // A rejected extraction (422) answers with plain text, not JSON.
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::String(text));
        (status, value)
    }

    /// POST and require 200 with an `ok` envelope that has a `result` and no `error`.
    async fn post_ok(state: &Arc<DaemonState>, route: &str, body: Value) -> Value {
        let (status, envelope) = post(state, route, body).await;
        assert_eq!(status, StatusCode::OK, "{route}: envelope: {envelope}");
        assert_eq!(envelope["status"], "ok", "{route}: envelope: {envelope}");
        assert!(envelope.get("error").is_none(), "{route}: {envelope}");
        envelope
            .get("result")
            .cloned()
            .unwrap_or_else(|| Value::String(format!("{route}: no result in {envelope}")))
    }

    #[tokio::test]
    async fn ping_request_format() {
        let (_dir, state) = project();
        let result = post_ok(&state, "/ping", json!({})).await;
        assert_eq!(result, "pong");
    }

    #[tokio::test]
    async fn tree_request_format() {
        let (_dir, state) = project();
        let py = post_ok(&state, "/tree", json!({"extensions": [".py"]})).await;
        let text = py.to_string();
        assert!(text.contains("main.py"), "tree: {text}");
        assert!(!text.contains("notes.txt"), "the filter must apply: {text}");
        // Control: another extension must not list main.py.
        let rs = post_ok(&state, "/tree", json!({"extensions": [".rs"]})).await;
        assert!(!rs.to_string().contains("main.py"), "tree: {rs}");
    }

    #[tokio::test]
    async fn structure_request_format() {
        let (_dir, state) = project();
        let result = post_ok(
            &state,
            "/structure",
            json!({"language": "python", "max_results": 100}),
        )
        .await;
        let text = result.to_string();
        for name in ["helper", "process_data", "main"] {
            assert!(text.contains(name), "structure lacks {name}: {text}");
        }
        // `language` is required, and the old literal key `cmd` is not the wire format.
        let (status, body) = post(&state, "/structure", json!({"cmd": "structure"})).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {body}");
    }

    #[tokio::test]
    async fn extract_request_format() {
        let (_dir, state) = project();
        let result = post_ok(&state, "/extract", json!({"file": "main.py"})).await;
        let text = result.to_string();
        for name in ["helper", "process_data", "main"] {
            assert!(text.contains(name), "extract lacks {name}: {text}");
        }
    }

    #[tokio::test]
    async fn calls_request_format() {
        let (_dir, state) = project();
        let result = post_ok(&state, "/calls", json!({"language": "python"})).await;
        let edges = result.to_string();
        assert!(
            result["edge_count"].as_u64().unwrap_or(0) >= 2,
            "main->process_data and process_data->helper expected: {edges}"
        );
        assert!(
            edges.contains("helper") && edges.contains("process_data"),
            "{edges}"
        );
    }

    #[tokio::test]
    async fn impact_request_format() {
        let (_dir, state) = project();
        let result = post_ok(
            &state,
            "/impact",
            json!({"func": "helper", "depth": 3, "language": "python"}),
        )
        .await;
        let text = result.to_string();
        assert!(
            text.contains("process_data"),
            "a caller of helper expected: {text}"
        );
        // `language` is required: the literal the old test wrote (no `language`)
        // is not a valid impact request.
        let (status, body) = post(&state, "/impact", json!({"func": "helper", "depth": 3})).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {body}");
    }

    #[tokio::test]
    async fn cfg_request_format() {
        let (_dir, state) = project();
        let result = post_ok(
            &state,
            "/cfg",
            json!({"file": "main.py", "function": "process_data"}),
        )
        .await;
        assert!(result.to_string().contains("process_data"), "cfg: {result}");
    }

    #[tokio::test]
    async fn slice_request_format() {
        let (_dir, state) = project();
        let result = post_ok(
            &state,
            "/slice",
            json!({"file": "main.py", "function": "helper", "line": 3, "direction": "backward"}),
        )
        .await;
        assert_eq!(result["direction"], "backward", "slice: {result}");
        let lines: Vec<u64> = result["lines"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_u64).collect())
            .unwrap_or_default();
        assert!(lines.contains(&2) && lines.contains(&3), "slice: {result}");
        assert_eq!(result["line_count"].as_u64(), Some(lines.len() as u64));
        // An unknown direction is refused, so `direction` is really parsed.
        let (status, body) = post(
            &state,
            "/slice",
            json!({"file": "main.py", "function": "helper", "line": 3, "direction": "sideways"}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
    }

    #[tokio::test]
    async fn search_request_format() {
        let (_dir, state) = project();
        let all = post_ok(
            &state,
            "/search",
            json!({"pattern": "def \\w+", "max_results": 50}),
        )
        .await;
        assert_eq!(all["total_matches"], 3, "search: {all}");
        // `max_results` caps the matches.
        let capped = post_ok(
            &state,
            "/search",
            json!({"pattern": "def \\w+", "max_results": 2}),
        )
        .await;
        assert_eq!(capped["total_matches"], 2, "search: {capped}");
    }

    #[tokio::test]
    async fn context_request_format() {
        let (_dir, state) = project();
        let result = post_ok(
            &state,
            "/context",
            json!({"entry": "process_data", "depth": 2, "language": "python"}),
        )
        .await;
        assert_eq!(result["entry_point"], "process_data", "context: {result}");
        assert!(
            result["function_count"].as_u64().unwrap_or(0) >= 2,
            "process_data and its callee helper expected: {result}"
        );
    }

    /// The error envelope of a handler error (`HandlerError`): HTTP status plus
    /// `{"status": "error", "error": <message>}` with no `result`.
    #[tokio::test]
    async fn response_error_format() {
        let (_dir, state) = project();
        let (status, body) = post(&state, "/structure", json!({"language": "nosuchlang"})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
        assert_eq!(body["status"], "error", "body: {body}");
        assert!(
            body["error"].as_str().is_some_and(|m| !m.is_empty()),
            "body: {body}"
        );
        assert!(body.get("result").is_none(), "body: {body}");
    }
}

// why: the old `state_tests` module held 3 tests whose bodies were only
// `let _ = ();` — they could never fail and the comments themselves said
// "these are tested in the daemon crate's unit tests" (confirmed true:
// see crates/tldr-daemon/src/state.rs's own `#[cfg(test)]` module, e.g.
// `test_get_or_build_call_graph_caches_per_language`). Per the no-conceptual-
// tests rule, a placeholder duplicating real coverage elsewhere is deleted,
// not kept as dead weight.

// =============================================================================
// Performance tests
// =============================================================================

mod daemon_performance_tests {

    #[test]
    #[ignore] // Performance test
    fn daemon_handles_concurrent_requests() {
        // This would require starting an actual daemon
        // and sending concurrent requests
        // For now, marked as ignored
    }

    #[test]
    #[ignore] // Performance test
    fn daemon_memory_under_100mb_idle() {
        // Would require starting daemon and measuring memory
        // For now, marked as ignored
    }
}
