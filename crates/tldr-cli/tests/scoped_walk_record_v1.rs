//! TRDD-3RTDMPCX - the folders a walk could not open are recorded per request.
//!
//! The one-shot command line keeps them in a process-wide list; a daemon or an
//! MCP server serves many requests, so each request needs its own list. These
//! tests pin: two requests never mix (threads, and one task that changes thread
//! across awaits), the walks that were silent now record (call graph scan,
//! function count, enriched-search file count), the daemon puts a request's
//! folders into THAT request's answer (also after a repeat, after `warm` and
//! after `notify`), the envelope is an ordinary `DaemonResponse::Result`, and an
//! incomplete answer is not cached.
//!
//! Each test that needs an unreadable folder uses chmod 000 (skipped by the
//! fixture check when the tests run as root).

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};

use serde_json::{json, Value};
use tempfile::TempDir;

use tldr_cli::commands::daemon::scoped::{attach_walk_issues, take_walk_issues, ScopedFuture};
use tldr_cli::commands::daemon::{
    DaemonCommand, DaemonConfig, DaemonResponse, QueryCache, QueryKey, TLDRDaemon,
};
use tldr_core::walker::{
    record_walk_issue, take_recorded_walk_issues, walk_project, WalkIssue, WalkScope,
};
use tldr_core::{EnrichedSearchOptions, Language, SearchMode};

const GOOD_PY: &str = "def helper():\n    return 1\n\n\ndef main():\n    helper()\n";
const HIDDEN_PY: &str = "def hidden_func():\n    return 2\n";

/// A project with a readable `good/` and an unreadable `locked/`; the guard
/// restores the mode on drop so the temp folder can always be deleted.
struct LockedProject {
    dir: TempDir,
    locked: PathBuf,
}

impl LockedProject {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("scoped-walk-")
            .tempdir()
            .expect("tempdir");
        let good = dir.path().join("good");
        let locked = dir.path().join("locked");
        fs::create_dir(&good).expect("mkdir good");
        fs::create_dir(&locked).expect("mkdir locked");
        fs::write(good.join("mod.py"), GOOD_PY).expect("write");
        fs::write(locked.join("hidden.py"), HIDDEN_PY).expect("write");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod 000");
        let project = LockedProject { dir, locked };
        assert!(
            fs::read_dir(&project.locked).is_err(),
            "the fixture folder must really be unreadable (running as root?)"
        );
        project
    }

    fn path(&self) -> PathBuf {
        self.dir.path().canonicalize().expect("canonical project")
    }
}

impl Drop for LockedProject {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.locked, fs::Permissions::from_mode(0o755));
    }
}

/// A clean project: the control.
fn clean_project() -> TempDir {
    let dir = tempfile::Builder::new()
        .prefix("scoped-walk-clean-")
        .tempdir()
        .expect("tempdir");
    fs::write(dir.path().join("mod.py"), GOOD_PY).expect("write");
    dir
}

fn names_locked(issues: &[WalkIssue]) -> bool {
    issues.iter().any(|i| {
        i.path
            .as_ref()
            .is_some_and(|p| p.to_string_lossy().ends_with("locked"))
    })
}

fn fake(path: &str) -> WalkIssue {
    WalkIssue::new(Some(PathBuf::from(path)), "denied")
}

// ---------------------------------------------------------------------------
// The record itself: no mixing
// ---------------------------------------------------------------------------

#[test]
fn two_scopes_on_two_threads_do_not_mix() {
    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for id in 0..2 {
        let barrier = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            let scope = WalkScope::new();
            let _guard = scope.enter();
            record_walk_issue(fake(&format!("/nonexistent-scoped-walk/{id}/first")));
            // Both threads hold their scope at the same time.
            barrier.wait();
            record_walk_issue(fake(&format!("/nonexistent-scoped-walk/{id}/second")));
            drop(_guard);
            scope.take()
        }));
    }
    for (id, handle) in handles.into_iter().enumerate() {
        let issues = handle.join().expect("thread");
        assert_eq!(issues.len(), 2, "scope {id} keeps exactly its own two");
        for issue in &issues {
            let path = issue.path.as_ref().unwrap().to_string_lossy().into_owned();
            assert!(
                path.contains(&format!("/{id}/")),
                "scope {id} holds a foreign issue: {path}"
            );
        }
    }
}

#[test]
fn a_record_on_a_thread_that_did_not_enter_the_scope_goes_nowhere() {
    let scope = WalkScope::new();
    let _guard = scope.enter();
    // A worker thread (a rayon worker is one) does not inherit the scope: its
    // record must vanish, never land in the scope of the thread that spawned it.
    std::thread::spawn(|| record_walk_issue(fake("/nonexistent-scoped-walk/worker")))
        .join()
        .expect("thread");
    assert!(
        scope.is_empty(),
        "a worker without the scope must not record into it"
    );
    // A worker that captured the scope and entered it records into it.
    let captured = WalkScope::current().expect("current scope");
    std::thread::spawn(move || {
        let _guard = captured.enter();
        record_walk_issue(fake("/nonexistent-scoped-walk/entered"));
    })
    .join()
    .expect("thread");
    assert_eq!(scope.take().len(), 1);
}

#[test]
fn nested_scopes_restore_the_previous_one() {
    let outer = WalkScope::new();
    let inner = WalkScope::new();
    let outer_guard = outer.enter();
    record_walk_issue(fake("/nonexistent-scoped-walk/outer-1"));
    {
        let _inner_guard = inner.enter();
        record_walk_issue(fake("/nonexistent-scoped-walk/inner"));
    }
    record_walk_issue(fake("/nonexistent-scoped-walk/outer-2"));
    drop(outer_guard);
    assert!(
        WalkScope::current().is_none(),
        "no scope current after both guards"
    );
    assert_eq!(outer.take().len(), 2);
    assert_eq!(inner.take().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scoped_futures_do_not_mix_across_awaits_and_threads() {
    let mut tasks = Vec::new();
    for id in 0..24 {
        tasks.push(tokio::spawn(async move {
            let scope = WalkScope::new();
            let work = async {
                for step in 0..6 {
                    record_walk_issue(fake(&format!("/nonexistent-scoped-walk/{id}/{step}")));
                    // Each await is a point where the task may move to another thread.
                    tokio::task::yield_now().await;
                }
            };
            ScopedFuture::new(scope.clone(), work).await;
            (id, scope.take())
        }));
    }
    for task in tasks {
        let (id, issues) = task.await.expect("task");
        assert_eq!(issues.len(), 6, "request {id} keeps its six");
        assert!(
            issues.iter().all(|i| i
                .path
                .as_ref()
                .unwrap()
                .to_string_lossy()
                .contains(&format!("/{id}/"))),
            "request {id} holds a foreign issue"
        );
    }
}

// ---------------------------------------------------------------------------
// The walks: recorded in a scope, nothing outside one (the process-wide list
// is off in a test process, which is what the daemon and MCP have)
// ---------------------------------------------------------------------------

#[test]
fn walk_project_records_in_a_scope_and_nowhere_else() {
    let project = LockedProject::new();
    let root = project.path();
    assert_eq!(
        walk_project(&root).filter(|e| e.path().is_file()).count(),
        1
    );
    assert!(
        take_recorded_walk_issues().is_empty(),
        "no scope, no record"
    );

    let scope = WalkScope::new();
    let guard = scope.enter();
    let _ = walk_project(&root).count();
    drop(guard);
    assert!(names_locked(&scope.take()));
}

#[test]
fn the_call_graph_scan_names_an_unreadable_folder() {
    let project = LockedProject::new();
    let root = project.path();
    // Control: without a scope nothing is kept (the behaviour before this change).
    let _ = tldr_core::build_project_call_graph(&root, Language::Python, None, true);
    assert!(take_recorded_walk_issues().is_empty());

    let scope = WalkScope::new();
    let guard = scope.enter();
    let _ = tldr_core::build_project_call_graph(&root, Language::Python, None, true);
    drop(guard);
    assert!(
        names_locked(&scope.take()),
        "callgraph/scanner.rs dropped the folder without --verbose"
    );
}

#[test]
fn the_function_count_names_an_unreadable_folder() {
    let project = LockedProject::new();
    let root = project.path();
    let scope = WalkScope::new();
    let guard = scope.enter();
    let count = tldr_core::ast::count_functions_canonical(&root, Language::Python);
    drop(guard);
    assert_eq!(count, 2, "only the readable file is counted");
    assert!(names_locked(&scope.take()));
}

#[test]
fn the_enriched_search_file_count_names_an_unreadable_folder() {
    let project = LockedProject::new();
    let root = project.path();
    let options = EnrichedSearchOptions {
        top_k: 5,
        include_callgraph: false,
        search_mode: SearchMode::Regex("def ".to_string()),
    };
    let scope = WalkScope::new();
    let guard = scope.enter();
    let _ = tldr_core::enriched_search("def ", &root, Language::Python, options);
    drop(guard);
    assert!(names_locked(&scope.take()));
}

// ---------------------------------------------------------------------------
// The envelope
// ---------------------------------------------------------------------------

#[test]
fn the_envelope_is_a_result_variant_and_unwraps_to_the_original_answer() {
    for answer in [
        json!({"nodes": [1, 2]}),
        json!([{"file": "a.py"}, {"file": "b.py"}]),
    ] {
        let issues = vec![fake("/x/locked")];
        let (response, attached) =
            attach_walk_issues(DaemonResponse::Result(answer.clone()), &issues);
        assert!(attached);
        // The wire form, parsed back the way a client parses it.
        let wire = serde_json::to_string(&response).expect("serialize");
        let parsed: DaemonResponse = serde_json::from_str(&wire).expect("deserialize");
        let DaemonResponse::Result(mut value) = parsed else {
            panic!("the envelope must parse as the Result variant, got {wire}");
        };
        let taken = take_walk_issues(&mut value);
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].path.as_deref(), Some(Path::new("/x/locked")));
        assert_eq!(
            value.get("result"),
            Some(&answer),
            "the original answer is untouched"
        );
    }
    // No issue: the response is returned as it is.
    let (same, _) = attach_walk_issues(DaemonResponse::Result(json!([1])), &[]);
    assert!(matches!(same, DaemonResponse::Result(v) if v == json!([1])));
    // An ordinary answer that merely has a `walk_issues` field is left alone.
    let mut ordinary = json!({"walk_issues": [1, 2]});
    assert!(take_walk_issues(&mut ordinary).is_empty());
    assert_eq!(ordinary, json!({"walk_issues": [1, 2]}));
    // A response with no room for the field is reported as not attached.
    let (_, attached) = attach_walk_issues(
        DaemonResponse::Status {
            status: "ok".into(),
            message: None,
        },
        &[fake("/x/locked")],
    );
    assert!(!attached);
}

#[test]
fn an_answer_computed_with_an_unopened_folder_is_not_cached() {
    let cache = QueryCache::with_defaults();
    let key = QueryKey::new("scoped_walk_probe", 1, Language::Python);
    let scope = WalkScope::new();
    let guard = scope.enter();
    cache.insert(key.clone(), &json!({"a": 1}), vec![]);
    assert!(
        cache.get::<Value>(&key).is_some(),
        "a clean answer is cached"
    );
    record_walk_issue(fake("/nonexistent-scoped-walk/x"));
    let key2 = QueryKey::new("scoped_walk_probe", 2, Language::Python);
    cache.insert(key2.clone(), &json!({"a": 2}), vec![]);
    drop(guard);
    assert!(
        cache.get::<Value>(&key2).is_none(),
        "an incomplete answer is not cached"
    );
}

// ---------------------------------------------------------------------------
// The daemon: each answer names the folder, whatever was cached or warmed
// ---------------------------------------------------------------------------

fn envelope_names_locked(response: &DaemonResponse) -> bool {
    let DaemonResponse::Result(value) = response else {
        return false;
    };
    value
        .get("walk_issues")
        .and_then(Value::as_array)
        .is_some_and(|list| {
            list.iter().any(|item| {
                item.get("path")
                    .and_then(Value::as_str)
                    .is_some_and(|p| p.ends_with("locked"))
            })
        })
        && value.get("result").is_some()
}

#[tokio::test]
async fn the_daemon_names_the_folder_in_every_answer_also_after_warm_and_notify() {
    let project = LockedProject::new();
    let root = project.path();
    let daemon = TLDRDaemon::new(root.clone(), DaemonConfig::default());
    let tree = || DaemonCommand::Tree { path: None };
    let calls = || DaemonCommand::Calls {
        path: None,
        language: Some(Language::Python),
        max_items: None,
    };
    let structure = || DaemonCommand::Structure {
        path: root.clone(),
        lang: Some("python".to_string()),
        max_depth: None,
    };

    for round in 0..2 {
        for (name, command) in [
            ("tree", tree()),
            ("calls", calls()),
            ("structure", structure()),
        ] {
            let response = daemon.handle_command(command).await;
            assert!(
                envelope_names_locked(&response),
                "{name} round {round} must name the folder, got {response:?}"
            );
        }
    }
    // Warm, then ask again: nothing the warm step built may hide the folder.
    let _ = daemon
        .handle_command(DaemonCommand::Warm { language: None })
        .await;
    for (name, command) in [
        ("tree", tree()),
        ("calls", calls()),
        ("structure", structure()),
    ] {
        let response = daemon.handle_command(command).await;
        assert!(
            envelope_names_locked(&response),
            "{name} after warm must name the folder, got {response:?}"
        );
    }
    // A change notification, then ask again.
    let _ = daemon
        .handle_command(DaemonCommand::Notify {
            file: root.join("good").join("mod.py"),
        })
        .await;
    for (name, command) in [
        ("tree", tree()),
        ("calls", calls()),
        ("structure", structure()),
    ] {
        let response = daemon.handle_command(command).await;
        assert!(
            envelope_names_locked(&response),
            "{name} after notify must name the folder, got {response:?}"
        );
    }
}

#[tokio::test]
async fn a_clean_tree_is_answered_without_an_envelope() {
    let dir = clean_project();
    let root = dir.path().canonicalize().expect("canonical");
    let daemon = TLDRDaemon::new(root, DaemonConfig::default());
    let response = daemon
        .handle_command(DaemonCommand::Tree { path: None })
        .await;
    let DaemonResponse::Result(value) = response else {
        panic!("tree must answer with a result");
    };
    assert!(value.get("walk_issues").is_none(), "no issue, no envelope");
    assert!(
        value.get("name").is_some(),
        "the bare FileTree object is returned"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_concurrent_daemon_requests_do_not_share_a_list() {
    let locked = LockedProject::new();
    let clean = clean_project();
    let locked_root = locked.path();
    let clean_root = clean.path().canonicalize().expect("canonical");
    let locked_daemon = Arc::new(TLDRDaemon::new(locked_root, DaemonConfig::default()));
    let clean_daemon = Arc::new(TLDRDaemon::new(clean_root, DaemonConfig::default()));
    let mut tasks = Vec::new();
    for i in 0..12 {
        let daemon = if i % 2 == 0 {
            Arc::clone(&locked_daemon)
        } else {
            Arc::clone(&clean_daemon)
        };
        tasks.push(tokio::spawn(async move {
            let response = daemon
                .handle_command(DaemonCommand::Tree { path: None })
                .await;
            (i % 2 == 0, response)
        }));
    }
    for task in tasks {
        let (is_locked, response) = task.await.expect("task");
        if is_locked {
            assert!(
                envelope_names_locked(&response),
                "locked request lost its folder"
            );
        } else {
            let DaemonResponse::Result(value) = response else {
                panic!("result expected")
            };
            assert!(
                value.get("walk_issues").is_none(),
                "a clean request got a folder from another request: {value}"
            );
        }
    }
}

#[test]
fn the_bm25_index_walk_names_an_unreadable_folder() {
    let project = LockedProject::new();
    let root = project.path();
    // Control: without a scope nothing is kept (the behaviour before this change).
    let _ = tldr_core::Bm25Index::from_project_with_skips(&root, Language::Python);
    assert!(take_recorded_walk_issues().is_empty());

    let scope = WalkScope::new();
    let guard = scope.enter();
    let (index, _) =
        tldr_core::Bm25Index::from_project_with_skips(&root, Language::Python).expect("index");
    drop(guard);
    assert_eq!(
        index.document_count(),
        1,
        "only the readable file is indexed"
    );
    assert!(
        names_locked(&scope.take()),
        "search/bm25.rs dropped the folder without a word"
    );
}

#[test]
fn insert_says_whether_the_answer_was_stored() {
    let cache = QueryCache::with_defaults();
    let clean_key = QueryKey::new("scoped_walk_insert", 1, Language::Python);
    assert!(
        cache.insert(clean_key, &json!({"a": 1}), vec![]),
        "no scope: stored"
    );
    let scope = WalkScope::new();
    let guard = scope.enter();
    record_walk_issue(fake("/nonexistent-scoped-walk/insert"));
    let key = QueryKey::new("scoped_walk_insert", 2, Language::Python);
    let stored = cache.insert(key, &json!({"a": 2}), vec![]);
    drop(guard);
    assert!(!stored, "an incomplete answer is reported as not stored");
}

#[tokio::test]
async fn warm_counts_only_what_it_cached_and_still_caches_file_scoped_slots() {
    let project = LockedProject::new();
    let root = project.path();
    let daemon = TLDRDaemon::new(root.clone(), DaemonConfig::default());
    let response = daemon
        .handle_command(DaemonCommand::Warm {
            language: Some("python".to_string()),
        })
        .await;
    let DaemonResponse::Status { message, .. } = response else {
        panic!("warm answers with a status, got {response:?}");
    };
    let message = message.expect("warm message");
    // The project-wide slots are not cached while a folder cannot be opened,
    // and the message says so instead of claiming they were precomputed.
    assert!(
        message.contains("call_graph (not cached"),
        "the call graph must be reported as not cached: {message}"
    );
    assert!(!message.contains("; 0 query cache entries") || message.contains("file-scoped"));
    // A file-scoped slot depends on no folder: it is cached, so this is a hit.
    let hits_before = daemon.cache_stats().hits;
    let response = daemon
        .handle_command(DaemonCommand::Extract {
            file: root.join("good").join("mod.py"),
            session: None,
        })
        .await;
    assert!(
        matches!(response, DaemonResponse::Result(_)),
        "extract answers: {response:?}"
    );
    assert_eq!(
        daemon.cache_stats().hits,
        hits_before + 1,
        "the warm step must have cached the file-scoped slot"
    );
}
