//! governor-mcp-v1 (TRDD-H5A8IN11 phase 3c): every `tools/call` of `tldr-mcp` that misses the
//! L1 cache runs as a governed job child of the server (machine-wide queue, slot, duty cycle);
//! a cache hit and an unknown tool take no slot, and the job entry refuses to run without a
//! grant. Each test has its own `TLDR_GOVERNOR_DIR`, so no test sees the real machine state,
//! and every server run has a timeout.
#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use assert_cmd::Command;
use serde_json::{json, Value};
use tempfile::TempDir;
use tldr_governor::{admission, gate, slots};

/// The stderr line of a job entry run without a grant (spec test 9).
const NEEDS_GRANT: &str = "tldr: server job entry needs a grant";

fn mcp(gov: &Path) -> Command {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("tldr-mcp"));
    cmd.env("TLDR_GOVERNOR_DIR", gov)
        .env_remove("TLDR_MAX_WORKERS")
        .env_remove("TLDR_MAX_THREADS_PER_JOB")
        .env_remove("TLDR_QUEUE_TIMEOUT")
        .env_remove("TLDR_GOVERNOR_TRACE")
        .env_remove("TLDR_GOVERNOR_SLOT_FD")
        .env_remove("TLDR_GOVERNOR_BARRIER_FD")
        .timeout(Duration::from_secs(120));
    cmd
}

/// `files` Python modules of `fns` functions each: enough work for `tldr_structure`.
fn write_fixture(dir: &Path, files: usize, fns: usize) {
    fs::create_dir_all(dir).unwrap();
    for i in 0..files {
        let mut src = String::new();
        for j in 0..fns {
            src.push_str(&format!(
                "def f_{i}_{j}(a, b):\n    x = a + b\n    if x > {j}:\n        return helper_{j}(x)\n    return x\n\n"
            ));
        }
        fs::write(dir.join(format!("m{i}.py")), src).unwrap();
    }
}

/// One trace line as `key=value` pairs, plus its kind (`start` or `end`).
fn parse_trace(path: &Path) -> Vec<(String, Vec<(String, String)>)> {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let mut parts = line.split_whitespace();
            let kind = parts.next().unwrap().to_string();
            let pairs = parts
                .filter_map(|p| p.split_once("="))
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            (kind, pairs)
        })
        .collect()
}

fn kinds(trace: &Path) -> Vec<String> {
    parse_trace(trace).into_iter().map(|(k, _)| k).collect()
}

fn field(pairs: &[(String, String)], key: &str) -> String {
    pairs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.clone())
        // ubs:ignore - test helper: a missing trace key must fail the test.
        .unwrap_or_else(|| panic!("trace line has no {key}"))
}

fn hold_every_slot(gov: &Path) -> Vec<slots::SlotGuard> {
    admission::set_max_workers(2);
    let ncpu = gate::logical_cpus();
    (0..admission::ceiling(ncpu))
        .map(|i| {
            slots::try_acquire_slot(gov, i)
                .unwrap()
                .expect("slot is free in a fresh dir")
        })
        .collect()
}

fn init_frames() -> Vec<String> {
    vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}).to_string(),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string(),
    ]
}

fn call_frame(id: u64, tool: &str, arguments: Value) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {"name": tool, "arguments": arguments}
    })
    .to_string()
}

fn structure_args(dir: &Path) -> Value {
    json!({"path": dir.to_str().unwrap(), "language": "python"})
}

/// One server session: every frame on stdin, then EOF (the serial loop answers each frame in
/// order and exits at EOF). Returns the stdout lines.
fn session(cmd: &mut Command, frames: &[String]) -> Vec<String> {
    let input = frames.join("\n") + "\n";
    let out = cmd.write_stdin(input).output().unwrap();
    assert!(
        out.status.success(),
        "tldr-mcp failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

/// The raw response line for request `id`; every stdout line must be a JSON-RPC frame.
fn response_line(lines: &[String], id: u64) -> String {
    for line in lines {
        let v: Value = serde_json::from_str(line)
            // ubs:ignore - test helper: a stdout line that is not JSON-RPC must fail the test.
            .unwrap_or_else(|e| panic!("stdout line is not JSON ({e}): {line}"));
        if v["id"] == json!(id) {
            return line.clone();
        }
    }
    // ubs:ignore - test helper: a missing response must fail the test.
    panic!("no response for id {id}: {lines:?}");
}

fn response(lines: &[String], id: u64) -> Value {
    serde_json::from_str(&response_line(lines, id)).unwrap()
}

fn is_error(resp: &Value) -> bool {
    resp["result"]["isError"] == json!(true)
}

// Spec test 6: a cache miss of `tools/call` runs as one traced heavy job, and the child CPU
// share stays under the duty (upper bound only, as in governor_cli_v1).
#[test]
fn mcp_call_is_traced_and_bounded() {
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    write_fixture(fx.path(), 80, 40);
    let trace = gov.path().join("trace.log");
    let mut frames = init_frames();
    frames.push(call_frame(2, "tldr_structure", structure_args(fx.path())));
    let lines = session(
        mcp(gov.path())
            .env("TLDR_MAX_WORKERS", "2")
            .env("TLDR_MAX_THREADS_PER_JOB", "1")
            .env("TLDR_GOVERNOR_TRACE", &trace),
        &frames,
    );
    let resp = response(&lines, 2);
    assert!(!is_error(&resp), "tool call failed: {resp}");
    let parsed = parse_trace(&trace);
    let kinds: Vec<&str> = parsed.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(kinds, vec!["start", "end"], "one governed job expected");
    let end = &parsed[1].1;
    assert_eq!(field(end, "lane"), "heavy");
    assert_eq!(field(end, "code"), "0");
    let num = |k: &str| field(end, k).parse::<f64>().unwrap();
    let (wall, user, sys, threads) = (
        num("wall_ms"),
        num("user_ms"),
        num("sys_ms"),
        num("threads"),
    );
    assert_eq!(threads, 1.0);
    assert!(wall >= 400.0, "job too short to measure: {wall} ms");
    assert!(num("cycles") > 0.0, "the child was never stopped");
    let share = (user + sys) / (wall * threads);
    assert!(
        share <= 0.55,
        "cpu share {share:.3} (user {user} ms, sys {sys} ms, wall {wall} ms)"
    );
}

// Spec test 7: every slot held by another process: the call waits TLDR_QUEUE_TIMEOUT, then
// answers a tool error with the busy message instead of computing; the server keeps serving
// valid JSON-RPC (`tools/list` after it).
#[test]
fn mcp_busy_when_every_slot_is_held() {
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    write_fixture(fx.path(), 1, 3);
    let trace = gov.path().join("trace.log");
    let held = hold_every_slot(gov.path());
    assert_eq!(held.len(), 2);
    let mut frames = init_frames();
    frames.push(call_frame(2, "tldr_structure", structure_args(fx.path())));
    frames.push(json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}).to_string());
    let started = Instant::now();
    let lines = session(
        mcp(gov.path())
            .env("TLDR_MAX_WORKERS", "2")
            .env("TLDR_QUEUE_TIMEOUT", "2")
            .env("TLDR_GOVERNOR_TRACE", &trace),
        &frames,
    );
    let waited = started.elapsed();
    let resp = response(&lines, 2);
    assert!(is_error(&resp), "the call computed: {resp}");
    let text = resp["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        text.contains("tldr: busy — ") && text.contains(" jobs queued, retry"),
        "text: {text}"
    );
    let list = response(&lines, 3);
    assert!(list["result"]["tools"]
        .as_array()
        .is_some_and(|t| !t.is_empty()));
    assert!(waited >= Duration::from_secs(2), "gave up after {waited:?}");
    assert!(waited < Duration::from_secs(60), "waited {waited:?}");
    assert!(
        kinds(&trace).is_empty(),
        "a job ran: {:?}",
        parse_trace(&trace)
    );
    drop(held);
}

fn write_spec(dir: &Path, fx: &Path) -> std::path::PathBuf {
    let spec = dir.join("spec.json");
    fs::write(
        &spec,
        json!({"name": "tldr_structure", "arguments": structure_args(fx)}).to_string(),
    )
    .unwrap();
    spec
}

fn assert_refused(out: &std::process::Output) {
    assert!(!out.status.success(), "the job entry ran without a grant");
    assert!(
        out.stdout.is_empty(),
        "stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.lines().any(|l| l == NEEDS_GRANT),
        "stderr has no refusal line: {stderr}"
    );
}

// Spec test 9 (tldr-mcp entry): the job entry run by hand has no inherited slot descriptor. It
// must not compute and must not queue: with every slot held and a long queue timeout it still
// returns at once, takes no slot, writes nothing on stdout and prints the refusal line.
#[test]
fn hand_run_mcp_job_entry_refuses() {
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    write_fixture(fx.path(), 1, 3);
    let spec = write_spec(gov.path(), fx.path());
    let trace = gov.path().join("trace.log");
    let held = hold_every_slot(gov.path());
    let started = Instant::now();
    let out = mcp(gov.path())
        .env("TLDR_MAX_WORKERS", "2")
        .env("TLDR_QUEUE_TIMEOUT", "60")
        .env("TLDR_GOVERNOR_TRACE", &trace)
        .arg("__job")
        .arg(&spec)
        .output()
        .unwrap();
    let took = started.elapsed();
    assert_refused(&out);
    assert!(took < Duration::from_secs(10), "the entry queued: {took:?}");
    assert!(
        kinds(&trace).is_empty(),
        "a job ran: {:?}",
        parse_trace(&trace)
    );
    drop(held);
}

// Dup of a hand-made READ-ONLY open of slot file `index`; the child inherits it (dup clears
// close-on-exec).
fn hand_opened_slot_fd(gov: &Path, index: usize) -> (std::fs::File, i32) {
    use std::os::unix::io::AsRawFd;
    let file = std::fs::File::open(slots::slot_path(gov, index)).unwrap();
    // SAFETY: dup takes a valid descriptor owned by `file`, which outlives the call.
    let dup = unsafe { libc::dup(file.as_raw_fd()) };
    assert!(dup >= 3);
    (file, dup)
}

// Spec test 9, hand-opened variant: a descriptor on a FREE slot plus a hand-set env var is not
// a grant (the slot record names no process group of ours). The entry refuses and leaves every
// slot free.
#[test]
fn hand_opened_slot_fd_is_not_a_grant_for_the_mcp_job_entry() {
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    write_fixture(fx.path(), 1, 3);
    let spec = write_spec(gov.path(), fx.path());
    drop(
        slots::try_acquire_slot(gov.path(), 1)
            .unwrap()
            .expect("free slot"),
    );
    let (_file, fd) = hand_opened_slot_fd(gov.path(), 1);
    let out = mcp(gov.path())
        .env("TLDR_MAX_WORKERS", "2")
        .env("TLDR_GOVERNOR_SLOT_FD", fd.to_string())
        .arg("__job")
        .arg(&spec)
        .output()
        .unwrap();
    // SAFETY: closes the dup made above; nothing else uses it.
    unsafe { libc::close(fd) };
    assert_refused(&out);
    admission::set_max_workers(2);
    for i in 0..admission::ceiling(gate::logical_cpus()) {
        assert!(
            slots::try_acquire_slot(gov.path(), i).unwrap().is_some(),
            "slot {i} is still held"
        );
    }
}

// Guard: the governed answer is byte-identical to the answer computed in-process by the same
// registry (the job adds nothing to the result), and it did come from one governed job.
#[test]
fn governed_answer_equals_the_in_process_answer() {
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    write_fixture(fx.path(), 3, 5);
    let trace = gov.path().join("trace.log");
    let call = call_frame(2, "tldr_structure", structure_args(fx.path()));
    let mut frames = init_frames();
    frames.push(call.clone());
    let lines = session(mcp(gov.path()).env("TLDR_GOVERNOR_TRACE", &trace), &frames);
    let governed = response_line(&lines, 2);
    let registry = tldr_mcp::tools::ToolRegistry::new();
    let in_process = tldr_mcp::server::process_request(&call, &registry).unwrap();
    assert_eq!(governed, in_process, "governed answer differs");
    assert!(!is_error(&response(&lines, 2)));
    assert_eq!(kinds(&trace), vec!["start", "end"], "not one governed job");
}

// A repeated identical call inside the 15 s L1 TTL is served by the server from its cache: one
// job for two calls, same answer. An unknown tool is answered by the server too, no job.
#[test]
fn cache_hit_and_unknown_tool_take_no_slot() {
    let gov = TempDir::new().unwrap();
    let fx = TempDir::new().unwrap();
    write_fixture(fx.path(), 2, 3);
    let trace = gov.path().join("trace.log");
    let mut frames = init_frames();
    frames.push(call_frame(2, "tldr_structure", structure_args(fx.path())));
    frames.push(call_frame(3, "tldr_structure", structure_args(fx.path())));
    frames.push(call_frame(4, "tldr_no_such_tool", json!({})));
    let lines = session(mcp(gov.path()).env("TLDR_GOVERNOR_TRACE", &trace), &frames);
    let (first, second) = (response(&lines, 2), response(&lines, 3));
    assert!(!is_error(&first), "first call failed: {first}");
    assert_eq!(first["result"], second["result"], "the hit differs");
    let unknown = response(&lines, 4);
    assert!(is_error(&unknown));
    assert!(unknown["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("Unknown tool"));
    assert_eq!(
        kinds(&trace),
        vec!["start", "end"],
        "expected one job for two calls"
    );
}
