//! Job-side pieces shared by the `tldr` front and by every server that runs its compute as a
//! governed child (TRDD-H5A8IN11 phase 3a): the lane names and the trace file, the busy
//! message, the orphan watchdog and the prologue of a job entry point.
//!
//! `TLDR_GOVERNOR_TRACE=<file>` appends one `start` and one `end` line per job; the tests
//! read it.

use std::io::Write;
use std::path::PathBuf;

use crate::gate;
use crate::slots::{self, Lane};

/// Env var the supervisor sets for its job child: the threads the grant allows.
pub const ENV_THREADS: &str = "TLDR_GOVERNED_THREADS";

/// Name of a lane in the trace and in `tldr governor status`.
pub fn lane_name(lane: Lane) -> &'static str {
    match lane {
        Lane::Light => "light",
        Lane::Heavy => "heavy",
    }
}

/// Append one line to the file named by `TLDR_GOVERNOR_TRACE` (single write, O_APPEND, so
/// concurrent fronts do not interleave). Best effort.
pub fn trace(line: &str) {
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

/// The message printed (CLI, stderr) or returned (server reply) when a job waited longer than
/// the queue timeout.
pub fn busy_message(queued: usize) -> String {
    format!("tldr: busy — {queued} jobs queued, retry")
}

/// Job side, supervised case only (`TLDR_GOVERNED_THREADS` set):
///
/// Exit when the supervisor (the parent at start) is gone, so an orphaned job never keeps
/// running unthrottled after its front process was killed. Polls every 250 ms; the job is
/// stopped most of the time, but the kernel resumes an orphaned stopped group anyway.
///
/// The job itself (the leader of the job process group, see `process_group(0)` in the
/// supervisor) ends the WHOLE group, not only itself (governor-kill-v1): when the front dies
/// while the group runs, the kernel signals nobody, so a nested in-grant `tldr` or a linter the
/// job started kept running unthrottled after the job exited, and a nested `tldr` kept the slot
/// locked through its dup of the slot descriptor. SIGKILL, because no front is left to read the
/// output or to wait out a SIGTERM grace. A process that is not the group leader (a hand-run
/// nested `__job` that inherited the env var) only exits itself, as before: ending the group
/// from there would kill a job whose front is still alive. Being the leader is not the whole
/// guard: both callers start the watchdog only inside a grant (`gate::adopt_grant`), which needs
/// this process group to equal the pgid the supervisor recorded in a held slot, so a leader that
/// gets here leads a governor job group (a hand-run `__job` in its own shell job group fails that
/// check and queues instead).
pub fn watch_orphan() {
    // SAFETY: getppid takes no arguments and touches no memory.
    let parent = unsafe { libc::getppid() };
    let _ = std::thread::Builder::new()
        .name("tldr-orphan-watch".into())
        .spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(250));
            // SAFETY: as above.
            if unsafe { libc::getppid() } != parent {
                // SAFETY: getpid and getpgrp take no arguments and touch no memory; kill with
                // pid 0 signals the process group of this process, which (as leader) is the job
                // group the supervisor created, nothing outside it.
                unsafe {
                    if libc::getpid() == libc::getpgrp() {
                        libc::kill(0, libc::SIGKILL);
                    }
                }
                std::process::exit(1);
            }
        });
}

/// The prologue of a job entry point, in this order: wait until the supervisor has recorded the
/// job process group ([`gate::wait_for_supervisor`]), adopt the inherited grant
/// ([`gate::adopt_grant`]: the slot descriptor becomes close-on-exec) and, for a supervised
/// job, start the orphan watchdog. Returns `true` when the process is inside a grant. An entry
/// with no front to fall back to (a server job) must exit without computing when it is `false`.
pub fn child_prologue() -> bool {
    gate::wait_for_supervisor();
    let inside = gate::adopt_grant(&slots::resolve_dir());
    if inside && std::env::var_os(ENV_THREADS).is_some() {
        watch_orphan();
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_message_names_the_queue_length() {
        assert_eq!(busy_message(3), "tldr: busy — 3 jobs queued, retry");
    }

    #[test]
    fn prologue_without_a_grant_returns_false_and_does_not_block() {
        let _serial = crate::testutil::serial();
        std::env::remove_var(gate::ENV_SLOT_FD);
        std::env::remove_var(gate::ENV_BARRIER_FD);
        let t = std::time::Instant::now();
        assert!(!child_prologue());
        assert!(t.elapsed() < std::time::Duration::from_secs(2));
    }
}
