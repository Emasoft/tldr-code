//! Governed tool calls (TRDD-H5A8IN11 phase 3c).
//!
//! The stdio server never computes a tool itself. A `tools/call` that misses the L1 cache takes
//! a slot through the machine-wide queue (`tldr_governor::gate::acquire`, heavy lane), then runs
//! the tool in a supervised child of this very binary, `tldr-mcp __job <spec file>`, under the
//! duty cycle (`gate::run_cancellable`), and parses the `ToolsCallResult` the child prints. A
//! queue timeout answers a tool error with the busy message instead of computing. Cache hits and
//! unknown tool names are answered by the server, with no slot.
//!
//! The job entry ([`run_if_job`]) refuses to run without a grant: a server job has no front to
//! fall back to (the `tldr` front re-executes a hand-run `__job` through the queue), so a
//! hand-run entry would otherwise compute ungoverned.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use serde_json::{json, Value};
use tldr_governor::gate::{self, AcquireError, Config};
use tldr_governor::job::{busy_message, child_prologue, lane_name, trace, ENV_THREADS};
use tldr_governor::slots::Lane;

use crate::protocol::ToolsCallResult;
use crate::tools::ToolRegistry;

/// First argument of the job entry.
pub const JOB_ARG: &str = "__job";
/// The stderr line of a job entry run without a grant.
pub const NEEDS_GRANT: &str = "tldr: server job entry needs a grant";

/// Job side. `None` when this process is not a job (the caller runs the server). Otherwise the
/// exit code of the job: the prologue runs first and a process outside a grant exits non-zero
/// with [`NEEDS_GRANT`] on stderr and nothing on stdout, before the spec is even read. Inside a
/// grant it runs the one tool call of the spec in-process and prints its `ToolsCallResult` as
/// one JSON line.
pub fn run_if_job() -> Option<ExitCode> {
    let args: Vec<OsString> = std::env::args_os().collect();
    if args.get(1).is_none_or(|a| a != JOB_ARG) {
        return None;
    }
    if !child_prologue() {
        eprintln!("{NEEDS_GRANT}");
        return Some(ExitCode::FAILURE);
    }
    let Some(spec_path) = args.get(2) else {
        eprintln!("tldr: server job entry needs a spec file");
        return Some(ExitCode::FAILURE);
    };
    let spec: Value = match std::fs::read(spec_path)
        .map_err(|e| e.to_string())
        .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
    {
        Ok(v) => v,
        Err(e) => {
            eprintln!("tldr: cannot read the job spec: {e}");
            return Some(ExitCode::FAILURE);
        }
    };
    let Some(name) = spec.get("name").and_then(Value::as_str) else {
        eprintln!("tldr: the job spec names no tool");
        return Some(ExitCode::FAILURE);
    };
    let arguments = spec.get("arguments").cloned().unwrap_or(Value::Null);
    let result = ToolRegistry::new().call_tool_uncached(name, arguments);
    let text = match serde_json::to_string(&result) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("tldr: cannot serialize the tool result: {e}");
            return Some(ExitCode::FAILURE);
        }
    };
    let mut out = std::io::stdout().lock();
    if out
        .write_all(text.as_bytes())
        .and_then(|_| out.write_all(b"\n"))
        .and_then(|_| out.flush())
        .is_err()
    {
        return Some(ExitCode::FAILURE);
    }
    Some(ExitCode::SUCCESS)
}

/// Sequence number that keeps the spec files of one server apart.
static SPEC_SEQ: AtomicU64 = AtomicU64::new(0);

/// The spec of one job: `{name, arguments}` in a 0600 file of the temp dir, removed on drop. A
/// file and not an argument: the arguments of a call have no size bound, and a per-argument
/// limit (128 KiB on Linux) would make a big call fail to spawn. Not stdin: the job stdin is
/// `/dev/null`, the server stdin is the JSON-RPC stream.
struct SpecFile {
    path: PathBuf,
}

impl SpecFile {
    fn write(name: &str, arguments: &Value) -> std::io::Result<SpecFile> {
        let body = json!({"name": name, "arguments": arguments}).to_string();
        let mut last = None;
        for _ in 0..16 {
            let n = SPEC_SEQ.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("tldr-mcp-job-{}-{n}.json", std::process::id()));
            // create_new: never follow or reuse a file someone else put there.
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
            {
                Ok(mut f) => {
                    let spec = SpecFile { path };
                    f.write_all(body.as_bytes())?;
                    return Ok(spec);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap_or_else(|| std::io::Error::other("no free spec file name")))
    }
}

impl Drop for SpecFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Server side: the governor settings, read once at server start, and the job executable.
pub struct Governor {
    cfg: Config,
    exe: Result<PathBuf, String>,
    /// Never set: the server owns no signal handling ([`gate::run`] would install a process-wide
    /// SIGINT handler); a killed server ends its job through the job orphan watchdog.
    cancel: AtomicBool,
}

impl Governor {
    /// Read the governor environment (`TLDR_GOVERNOR_DIR`, `TLDR_MAX_WORKERS`,
    /// `TLDR_MAX_THREADS_PER_JOB`, `TLDR_QUEUE_TIMEOUT`) once, and locate this executable, which
    /// owns the job entry.
    pub fn from_env() -> Governor {
        Governor {
            cfg: Config::from_env(),
            exe: std::env::current_exe().map_err(|e| e.to_string()),
            cancel: AtomicBool::new(false),
        }
    }

    /// Run one tool call as a governed job and return its result. Every failure of the governor
    /// (no state dir, no executable, a job that failed or printed no result) is a tool error:
    /// the call is never computed in this process instead.
    pub fn call(&self, name: &str, arguments: &Value) -> ToolsCallResult {
        let exe = match &self.exe {
            Ok(p) => p,
            Err(e) => {
                return ToolsCallResult::error(format!("tldr: cannot locate own executable: {e}"))
            }
        };
        let grant = match gate::acquire(&self.cfg, Lane::Heavy) {
            Ok(g) => g,
            Err(AcquireError::Timeout { queued }) => {
                return ToolsCallResult::error(busy_message(queued))
            }
            Err(AcquireError::Io(e)) => {
                return ToolsCallResult::error(format!("tldr: governor unavailable: {e}"))
            }
        };
        let spec = match SpecFile::write(name, arguments) {
            Ok(s) => s,
            Err(e) => {
                return ToolsCallResult::error(format!("tldr: cannot write the job spec: {e}"))
            }
        };
        let threads = grant.threads().to_string();
        // ubs:ignore - exe is std::env::current_exe(), this very binary re-run as its job entry; no external or user-supplied executable.
        let mut cmd = Command::new(exe);
        cmd.arg(JOB_ARG)
            .arg(&spec.path)
            .env(ENV_THREADS, &threads)
            // The job sizes rayon to its grant through the variable rayon reads when it builds
            // its global pool (tldr-mcp has no rayon dependency of its own).
            .env("RAYON_NUM_THREADS", &threads)
            .stdin(Stdio::null());
        let pid = std::process::id();
        trace(&format!(
            "start pid={pid} lane={} threads={}",
            lane_name(grant.lane),
            grant.threads()
        ));
        let started = Instant::now();
        let report = match gate::run_cancellable(&self.cfg, &grant, &mut cmd, &self.cancel) {
            Ok(r) => r,
            Err(e) => {
                trace(&format!("end pid={pid} error"));
                return ToolsCallResult::error(format!(
                    "tldr: governor failed to supervise the job: {e}"
                ));
            }
        };
        drop(grant);
        let outcome = &report.outcome;
        trace(&format!(
            "end pid={pid} lane={} threads={} code={} cycles={} wall_ms={:.1} total_ms={:.1} user_ms={:.1} sys_ms={:.1} duty={:.3}",
            lane_name(report.lane),
            report.threads,
            outcome.code,
            outcome.cycles,
            outcome.wall.as_secs_f64() * 1000.0,
            started.elapsed().as_secs_f64() * 1000.0,
            report.user_secs * 1000.0,
            report.sys_secs * 1000.0,
            report.final_duty,
        ));
        if outcome.signaled || outcome.code != 0 {
            return ToolsCallResult::error(format!(
                "tldr: the tool job failed (exit code {})",
                outcome.code
            ));
        }
        match serde_json::from_slice::<ToolsCallResult>(&outcome.stdout) {
            Ok(result) => result,
            Err(e) => ToolsCallResult::error(format!("tldr: the tool job printed no result: {e}")),
        }
    }
}
