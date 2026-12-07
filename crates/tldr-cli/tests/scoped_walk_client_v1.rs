//! TRDD-3RTDMPCX - the command line, run through a daemon, names the same
//! unreadable folders as the command line run directly.
//!
//! A daemon (in-process here, on a real socket) walks the folder; the client
//! reads the daemon's `walk_issues` back out of the envelope and names them in
//! its own report. The routed run must report exactly what a direct run does,
//! and the daemon log must show that the command really went through the daemon
//! (a run that silently fell back to direct compute proves nothing).

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use tempfile::TempDir;

use tldr_cli::commands::daemon::{check_socket_alive, DaemonConfig, IpcListener, TLDRDaemon};

const GOOD_PY: &str = "def helper():\n    return 1\n\n\ndef main():\n    helper()\n";
const HIDDEN_PY: &str = "def hidden_func():\n    return 2\n";

struct LockedProject {
    dir: TempDir,
    locked: PathBuf,
}

impl LockedProject {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("scoped-client-")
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

async fn start_in_process_daemon(project: &Path) -> tokio::task::JoinHandle<()> {
    let daemon = TLDRDaemon::new(project.to_path_buf(), DaemonConfig::default());
    let listener = IpcListener::bind(project).await.expect("bind");
    let handle = tokio::spawn(async move {
        let _ = Arc::new(daemon).run(listener).await;
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !check_socket_alive(project).await {
        assert!(
            Instant::now() < deadline,
            "daemon socket never became connectable"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    handle
}

/// Run `tldr <args> -f json` away from the test runtime so the daemon keeps serving.
async fn run_tldr(args: Vec<String>, registry: PathBuf) -> (Value, String) {
    tokio::task::spawn_blocking(move || {
        let output = Command::new(env!("CARGO_BIN_EXE_tldr"))
            .args(&args)
            .args(["-f", "json"])
            .env("TLDR_DAEMON_REGISTRY_DIR", &registry)
            .output()
            .expect("tldr failed to run");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(
            output.status.success(),
            "{args:?} must exit 0: {stdout} {stderr}"
        );
        let value: Value = serde_json::from_str(&stdout)
            // ubs:ignore - integration-test helper under tests/, never library code; a panic is the test failure.
            .unwrap_or_else(|e| panic!("{args:?} stdout must be JSON ({e}): {stdout}"));
        (value, stderr)
    })
    .await
    .expect("join")
}

fn locked_warnings(value: &Value) -> Vec<String> {
    value
        .get("warnings")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .filter(|w| w.contains("locked"))
                .map(|w| {
                    w.rsplit_once("locked")
                        .map(|(_, tail)| tail)
                        .unwrap_or("")
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default()
}

fn daemon_log(project: &Path) -> String {
    fs::read_to_string(project.join(".tldr").join("cache").join("daemon.log")).unwrap_or_default()
}

/// One command family: the routed run and the direct run name the same folders.
async fn check_family(name: &str, args: &[&str], log_command: &str) {
    let routed_project = LockedProject::new();
    let direct_project = LockedProject::new();
    let routed_root = routed_project.path();
    let direct_root = direct_project.path();
    let registry = tempfile::Builder::new()
        .prefix("scoped-client-reg-")
        .tempdir()
        .expect("reg");

    let daemon = start_in_process_daemon(&routed_root).await;
    let to_args = |root: &Path| -> Vec<String> {
        args.iter()
            .map(|a| a.replace("{DIR}", &root.to_string_lossy()))
            .collect()
    };
    let (routed, routed_err) = run_tldr(to_args(&routed_root), registry.path().to_path_buf()).await;
    let (direct, _) = run_tldr(to_args(&direct_root), registry.path().to_path_buf()).await;
    daemon.abort();

    assert!(
        daemon_log(&routed_root).contains(&format!("\"command\":\"{log_command}\"")),
        "{name}: the routed run must really go through the daemon (no request line for {log_command}); log: {}",
        daemon_log(&routed_root)
    );
    let routed_names = locked_warnings(&routed);
    let direct_names = locked_warnings(&direct);
    assert!(
        !direct_names.is_empty(),
        "{name}: the direct run must name the folder: {direct}"
    );
    assert_eq!(
        routed_names, direct_names,
        "{name}: the run through the daemon must name what the direct run names (stderr: {routed_err})"
    );
    assert_eq!(
        routed.get("files_skipped"),
        direct.get("files_skipped"),
        "{name}: files_skipped differs between the routed and the direct run"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn calls_through_the_daemon_names_the_unreadable_folder() {
    check_family("calls", &["calls", "{DIR}", "--lang", "python"], "calls").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tree_through_the_daemon_names_the_unreadable_folder() {
    check_family("tree", &["tree", "{DIR}"], "tree").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn structure_through_the_daemon_names_the_unreadable_folder() {
    check_family(
        "structure",
        &["structure", "{DIR}", "--lang", "python"],
        "structure",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn search_through_the_daemon_names_the_unreadable_folder() {
    check_family(
        "search",
        &[
            "search",
            "def ",
            "{DIR}",
            "--lang",
            "python",
            "--regex",
            "--no-callgraph",
        ],
        "enriched_search",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn default_bm25_search_through_the_daemon_names_the_unreadable_folder() {
    // The default search mode (BM25 index walk), not `--regex`: before this
    // change neither the direct run nor the routed run named the folder.
    check_family(
        "bm25 search",
        &[
            "search",
            "helper",
            "{DIR}",
            "--lang",
            "python",
            "--no-callgraph",
        ],
        "enriched_search",
    )
    .await;
}

/// `tldr daemon query` prints the daemon response as it is, so a raw reader of
/// the wire sees the envelope (and nothing else changes for a clean tree).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn daemon_query_shows_the_envelope_of_an_incomplete_answer() {
    let project = LockedProject::new();
    let root = project.path();
    let registry = tempfile::Builder::new()
        .prefix("scoped-client-reg-")
        .tempdir()
        .expect("reg");
    let daemon = start_in_process_daemon(&root).await;
    let args = vec![
        "daemon".to_string(),
        "query".to_string(),
        "tree".to_string(),
        "--project".to_string(),
        root.to_string_lossy().into_owned(),
    ];
    let (value, _) = run_tldr(args, registry.path().to_path_buf()).await;
    daemon.abort();
    assert!(
        value.get("result").is_some(),
        "the answer is under `result`: {value}"
    );
    let issues = value
        .get("walk_issues")
        .and_then(Value::as_array)
        .expect("walk_issues list");
    assert!(
        issues
            .iter()
            .any(|i| i["path"].as_str().is_some_and(|p| p.ends_with("locked"))),
        "the envelope names the folder: {value}"
    );
}
