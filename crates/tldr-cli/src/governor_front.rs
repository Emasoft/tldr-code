//! Governor front process and job-side thread sizing (TRDD-H5A8IN11, phase 2).
//!
//! Every governed `tldr` invocation runs as a front process: it takes a slot through the
//! machine-wide queue (`tldr_governor::gate`), then re-executes itself as
//! `tldr __job <original args>` under the duty-cycle supervisor, buffers the child stdout,
//! prints it when the child ended by itself, forwards stderr and exits with the child code.
//! The `__job` side runs the command directly with rayon sized to the granted threads.
//!
//! `TLDR_GOVERNOR_TRACE=<file>` appends one `start` and one `end` line per job (pid, lane,
//! threads, cycles, wall and CPU milliseconds, duty); the tests read it.

use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::time::Instant;

use serde_json::json;
use tldr_governor::gate::{self, AcquireError, Config};
use tldr_governor::slots::Lane;

/// Exit code of a job that waited longer than `TLDR_QUEUE_TIMEOUT` (EX_TEMPFAIL).
pub const EXIT_BUSY: u8 = 75;
/// Env var the supervisor sets for its `__job` child: the threads the grant allows.
pub const ENV_THREADS: &str = "TLDR_GOVERNED_THREADS";

fn lane_name(lane: Lane) -> &'static str {
    match lane {
        Lane::Light => "light",
        Lane::Heavy => "heavy",
    }
}

/// Append one line to the file named by `TLDR_GOVERNOR_TRACE` (single write, O_APPEND, so
/// concurrent fronts do not interleave). Best effort.
fn trace(line: &str) {
    let Some(path) = std::env::var_os("TLDR_GOVERNOR_TRACE").map(PathBuf::from) else {
        return;
    };
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}

/// Job side, supervised case only (`TLDR_GOVERNED_THREADS` set):
///
/// Exit when the supervisor (the parent at start) is gone, so an orphaned job never keeps
/// running unthrottled after its front process was killed. Polls every 250 ms; the job is
/// stopped most of the time, but the kernel resumes an orphaned stopped group anyway.
fn exit_when_orphaned() {
    // SAFETY: getppid takes no arguments and touches no memory.
    let parent = unsafe { libc::getppid() };
    let _ = std::thread::Builder::new()
        .name("tldr-orphan-watch".into())
        .spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(250));
            // SAFETY: as above.
            if unsafe { libc::getppid() } != parent {
                std::process::exit(1);
            }
        });
}

/// True when this process is INSIDE a grant (the `__job` child of a supervisor, or a `tldr` that
/// descends from it) and therefore takes no slot of its own. The rule is `gate::in_grant`: the
/// inherited slot descriptor (`TLDR_GOVERNOR_SLOT_FD`) is a slot file, the process group
/// recorded in it equals `getpgrp()`, and its lock succeeds. Otherwise (hand-run, hand-made
/// descriptor, a descendant in another process group) the process queues like any caller.
/// On success the descriptor is made close-on-exec.
pub fn inside_a_grant() -> bool {
    gate::adopt_grant(&tldr_governor::slots::resolve_dir())
}

/// Nested side: a `tldr` that passed [`inside_a_grant`] without being the `__job` child runs
/// in-process on a 1-thread rayon pool, so it never exceeds the grant of its parent.
pub fn size_nested_pool() {
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build_global();
}

/// Job side: size the global rayon pool to the threads the supervisor granted and start the
/// orphan watchdog. Without the env var (a direct `__job` call) rayon keeps its default and
/// no watchdog runs.
pub fn size_job_pool() {
    if std::env::var_os(ENV_THREADS).is_some() {
        exit_when_orphaned();
    }
    let threads = std::env::var(ENV_THREADS)
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| *n > 0);
    if let Some(n) = threads {
        // Err only when a pool already exists; the grant then cannot be applied, which
        // nothing before this call can cause.
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build_global();
    }
}

/// Front side: queue, run the command as a supervised `__job` child, relay its result.
pub fn run_front(lane: Lane, args: &[std::ffi::OsString]) -> ExitCode {
    let cfg = Config::from_env();
    let grant = match gate::acquire(&cfg, lane) {
        Ok(g) => g,
        Err(AcquireError::Timeout { queued }) => {
            eprintln!("tldr: busy — {queued} jobs queued, retry");
            return ExitCode::from(EXIT_BUSY);
        }
        Err(AcquireError::Io(e)) => {
            // A job never runs unthrottled: without the governor state it does not run.
            eprintln!("tldr: governor unavailable: {e}");
            return ExitCode::FAILURE;
        }
    };
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("tldr: cannot locate own executable: {e}");
            return ExitCode::FAILURE;
        }
    };
    // ubs:ignore - exe is std::env::current_exe(), this very binary re-run as __job; no external or user-supplied executable.
    let mut cmd = Command::new(exe);
    cmd.arg("__job")
        .args(args)
        .env(ENV_THREADS, grant.threads().to_string());
    // The child runs in its own process group: a terminal stdin would stop it with SIGTTIN.
    // A pipe or file stdin (`tldr fix --stdin`) is inherited.
    if std::io::stdin().is_terminal() {
        cmd.stdin(Stdio::null());
    }
    let pid = std::process::id();
    trace(&format!(
        "start pid={pid} lane={} threads={}",
        lane_name(grant.lane),
        grant.threads()
    ));
    let started = Instant::now();
    let report = match gate::run(&cfg, &grant, &mut cmd) {
        Ok(r) => r,
        Err(e) => {
            trace(&format!("end pid={pid} error"));
            eprintln!("tldr: governor failed to supervise the job: {e}");
            return ExitCode::FAILURE;
        }
    };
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
    // A job killed by a signal leaves no partial output; a job that ended by itself keeps
    // the output it chose to print, also on a non-zero exit (commands that report findings
    // by exit code, as before the governor).
    if !outcome.signaled {
        let mut out = std::io::stdout().lock();
        if let Err(e) = out.write_all(&outcome.stdout).and_then(|_| out.flush()) {
            if e.kind() != std::io::ErrorKind::BrokenPipe {
                eprintln!("Error: {e}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        }
    }
    ExitCode::from(u8::try_from(outcome.code.clamp(0, 255)).unwrap_or(1))
}

/// `tldr governor status`: slots, queue, load, duty values.
pub fn status_json() -> std::io::Result<serde_json::Value> {
    let cfg = Config::from_env();
    let s = gate::status(&cfg)?;
    let holders: Vec<_> = s
        .holders
        .iter()
        .map(|h| {
            json!({
                "slot": h.holder.index,
                "lane": lane_name(h.lane),
                "pid": h.holder.pid,
                "cpu_rate_cores": h.holder.rate,
                "duty": h.holder.duty,
            })
        })
        .collect();
    Ok(json!({
        "ncpu": s.ncpu,
        "ceiling": s.ceiling,
        "light_slots": s.light_slots,
        "heavy_slots": s.heavy_slots,
        "slots_held": holders,
        "threads_held": s.threads_held,
        "queued": s.queued,
        "tldr_load_cores": s.tldr_load,
        "busy_cores": s.busy_cores,
        "external_load_cores": s.external_load,
        "free_cores": s.free_cores,
        "governor_dir": cfg.dir,
    }))
}
