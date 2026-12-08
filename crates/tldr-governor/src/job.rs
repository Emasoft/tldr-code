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

/// Env var the supervisor sets for its job child: its own pid. The job leader compares it with
/// its parent (TRDD-YRBG3NZJ): a front that died before the watchdog started leaves the job
/// with a parent that is not the supervisor, and a baseline recorded at start would take that
/// wrong parent for the right one.
pub const ENV_SUPERVISOR_PID: &str = "TLDR_GOVERNOR_SUPERVISOR_PID";

/// True when the parent of this process is no longer the process that started it.
pub fn parent_gone(expected_ppid: i32, current_ppid: i32) -> bool {
    expected_ppid != current_ppid
}

/// The parent pid the watchdog expects. The group leader of a governor job expects the pid in
/// [`ENV_SUPERVISOR_PID`] (when it parses to a positive pid); anything else expects the parent
/// it had when the watchdog started: a process that is not the leader (a hand-run nested
/// `__job` that inherited the variable) has the job above it as its parent, not the supervisor.
fn expected_parent(leader: bool, start_ppid: i32, supervisor: Option<&str>) -> i32 {
    if !leader {
        return start_ppid;
    }
    supervisor
        .and_then(|v| v.trim().parse::<i32>().ok())
        .filter(|p| *p > 0)
        .unwrap_or(start_ppid)
}

/// Job side, supervised case only (`TLDR_GOVERNED_THREADS` set):
///
/// Exit when the supervisor is gone, so an orphaned job never keeps running unthrottled after
/// its front process was killed. Polls every 250 ms, the first check before the first wait;
/// the job is stopped most of the time, but the kernel resumes an orphaned stopped group anyway.
///
/// The supervisor is the pid it passes in [`ENV_SUPERVISOR_PID`], not the parent seen when this
/// starts (TRDD-YRBG3NZJ): a front killed after the supervisor recorded the job group but
/// before this started would leave a dead parent as the baseline and the watchdog would never
/// fire. Only the leader of the job group uses the variable; any other process keeps the parent
/// it had at start.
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
    let start_ppid = unsafe { libc::getppid() };
    // SAFETY: getpid and getpgrp take no arguments and touch no memory.
    let leader = unsafe { libc::getpid() == libc::getpgrp() };
    let expected = expected_parent(
        leader,
        start_ppid,
        std::env::var(ENV_SUPERVISOR_PID).ok().as_deref(),
    );
    let _ = std::thread::Builder::new()
        .name("tldr-orphan-watch".into())
        .spawn(move || loop {
            // SAFETY: as above.
            if parent_gone(expected, unsafe { libc::getppid() }) {
                // SAFETY: kill with pid 0 signals the process group of this process, which (as
                // leader) is the job group the supervisor created, nothing outside it.
                unsafe {
                    if leader {
                        libc::kill(0, libc::SIGKILL);
                    }
                }
                std::process::exit(1);
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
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

    const SUP_ENV: &str = "TLDR_GOVERNOR_SUPERVISOR_PID";
    const CHILD_MODE: &str = "TLDR_JOB_TEST_WATCH_CHILD";

    /// Child half of the watchdog tests below: does nothing in a normal run; when the parent
    /// test re-executes this test binary with `CHILD_MODE` set, it starts the watchdog and
    /// idles, so the parent can observe whether and how the watchdog ends it.
    #[test]
    fn watch_orphan_child_mode() {
        if std::env::var_os(CHILD_MODE).is_none() {
            return;
        }
        watch_orphan();
        std::thread::sleep(std::time::Duration::from_secs(20));
        std::process::exit(0);
    }

    /// Re-execute this test binary as the watchdog child. `expected` is the value of the
    /// supervisor-pid env var (None: unset); `leader` makes the child its own group leader,
    /// like a governor job.
    fn spawn_watch_child(expected: Option<i32>, leader: bool) -> std::process::Child {
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "job::tests::watch_orphan_child_mode",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_MODE, "1")
        .env_remove(SUP_ENV)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
        if let Some(p) = expected {
            cmd.env(SUP_ENV, p.to_string());
        }
        if leader {
            cmd.process_group(0);
        }
        cmd.spawn().unwrap()
    }

    /// A pid that exists no more and is not the parent of anything here.
    fn dead_pid() -> i32 {
        let mut c = std::process::Command::new("true").spawn().unwrap();
        let pid = i32::try_from(c.id()).unwrap();
        c.wait().unwrap();
        pid
    }

    fn wait_up_to(
        child: &mut std::process::Child,
        limit: std::time::Duration,
    ) -> Option<std::process::ExitStatus> {
        let until = std::time::Instant::now() + limit;
        loop {
            if let Some(s) = child.try_wait().unwrap() {
                return Some(s);
            }
            if std::time::Instant::now() >= until {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn watchdog_kills_the_group_when_the_expected_parent_is_not_the_parent() {
        // TRDD-YRBG3NZJ: the front died before the watchdog started, so the parent of the job
        // is already someone else. The expected pid (the supervisor, from the env var) names a
        // dead process; the leader must notice at the first poll and SIGKILL its group.
        use std::os::unix::process::ExitStatusExt;
        let _serial = crate::testutil::serial();
        let mut child = spawn_watch_child(Some(dead_pid()), true);
        let status = wait_up_to(&mut child, std::time::Duration::from_secs(3));
        if status.is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let status = status.expect("the watchdog did not end the leader within 3 s");
        // SIGKILL to the own group and exit(1) race: either status means the watchdog fired
        // (the child otherwise idles 20 s and exits 0).
        assert!(
            status.signal() == Some(libc::SIGKILL) || status.code() == Some(1),
            "status {status:?}"
        );
    }

    #[test]
    fn watchdog_keeps_a_leader_whose_expected_parent_is_its_parent() {
        // Control: proves the re-executed child really runs the watchdog and stays up.
        let _serial = crate::testutil::serial();
        let mut child = spawn_watch_child(Some(i32::try_from(std::process::id()).unwrap()), true);
        let early = wait_up_to(&mut child, std::time::Duration::from_millis(1200));
        let _ = child.kill();
        let _ = child.wait();
        assert!(early.is_none(), "the leader ended early: {early:?}");
    }

    #[test]
    fn watchdog_of_a_non_leader_ignores_the_supervisor_pid() {
        // A hand-run nested `__job` inherits the variable of the job above it; its parent is
        // that job, not the supervisor, so it must keep its start-time baseline.
        let _serial = crate::testutil::serial();
        let mut child = spawn_watch_child(Some(dead_pid()), false);
        let early = wait_up_to(&mut child, std::time::Duration::from_millis(1200));
        let _ = child.kill();
        let _ = child.wait();
        assert!(early.is_none(), "the non-leader ended early: {early:?}");
    }

    #[test]
    fn parent_gone_compares_the_expected_parent_with_the_current_one() {
        assert!(!parent_gone(100, 100));
        assert!(parent_gone(100, 1));
        assert!(parent_gone(100, 101));
    }

    #[test]
    fn expected_parent_is_the_supervisor_pid_for_a_leader_only() {
        assert_eq!(expected_parent(true, 1, Some("4242")), 4242);
        assert_eq!(expected_parent(true, 1, Some(" 4242\n")), 4242);
        assert_eq!(expected_parent(false, 1, Some("4242")), 1);
        for bad in [None, Some(""), Some("x"), Some("0"), Some("-5")] {
            assert_eq!(expected_parent(true, 77, bad), 77, "{bad:?}");
        }
    }

    #[test]
    fn env_name_is_the_one_the_tests_and_the_supervisor_agree_on() {
        assert_eq!(ENV_SUPERVISOR_PID, SUP_ENV);
    }
}
