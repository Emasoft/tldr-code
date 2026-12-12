//! Duty-cycle supervisor: the front process runs the compute as a child and throttles it.
//!
//! Ported from the step 0 prototype (`scripts_dev/governor-proto`):
//!
//! * the child runs in its own process group (`process_group(0)`): Ctrl-C does not hit it
//!   directly (the supervisor forwards SIGINT), and when the supervisor dies the group is
//!   orphaned, so the kernel sends SIGHUP + SIGCONT to a stopped member (no stopped orphan);
//! * the supervisor itself is never stopped: it alternates SIGSTOP and SIGCONT on the child
//!   with a period of 20 ms and an adjustable duty, so every thread of the child runs at
//!   most `duty` of each period;
//! * stdout is captured in full and handed back; [`Outcome::print_stdout_if_success`] writes
//!   it only on exit 0, so a failed job never leaves partial JSON;
//! * a signal that fails (other than ESRCH, the child is already gone) kills the child and
//!   returns the error: a job never runs unthrottled.
//!
//! The library never calls `process::exit` and never prints; the caller owns both. The
//! child stdin is left to the caller (a child in a background process group that reads the
//! terminal gets SIGTTIN, so callers normally pass `Stdio::null()`).

use std::io::{self, Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use crate::admission::{DUTY_MAX, DUTY_MIN};

/// Duty-cycle period.
pub const PERIOD: Duration = Duration::from_millis(20);
/// How often the tick callback runs (rate refresh and back-off decisions).
pub const TICK: Duration = Duration::from_millis(500);
/// How long the supervisor waits for the end of the stdout pipe after the direct child exited.
pub const STDOUT_GRACE: Duration = Duration::from_millis(200);
/// How long a leftover member of the job process group may take to end on SIGTERM before the
/// supervisor sends SIGKILL.
pub const TERM_GRACE: Duration = Duration::from_secs(1);
/// How long `signal_group` waits for the child to become reapable after an EPERM before it
/// reports the EPERM as an error. 5 s, not 500 ms (TRDD-H5A8IN11): a "supervise error" was seen
/// on a host at load 250-550, and a 500 ms wait ending before the exiting child is reapable is
/// the suspected cause, not yet shown by a run. Only a child that stays alive pays the full wait.
pub const EPERM_EXIT_WAIT: Duration = Duration::from_secs(5);

/// Poll granularity while waiting for the child or an interrupt.
const POLL: Duration = Duration::from_millis(2);

/// Set by the SIGINT handler of [`install_sigint_handler`].
pub static SIGINT_SEEN: AtomicBool = AtomicBool::new(false);

extern "C" fn on_sigint(_: libc::c_int) {
    // Only an atomic store: async-signal-safe.
    SIGINT_SEEN.store(true, Ordering::SeqCst);
}

/// Install a SIGINT handler that sets [`SIGINT_SEEN`] (no `SA_RESTART`, so sleeps wake).
pub fn install_sigint_handler() -> io::Result<()> {
    // SAFETY: sigaction is called with a zeroed struct that is then fully initialised
    // (handler, empty mask, no flags); on_sigint is async-signal-safe.
    let rc = unsafe {
        // ubs:ignore - every field of libc::sigaction is an integer, a sigset or an Option<fn>, so all-zero is a valid value; the handler, mask and flags are set right after.
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = on_sigint as *const () as usize;
        sa.sa_flags = 0;
        libc::sigemptyset(&mut sa.sa_mask);
        libc::sigaction(libc::SIGINT, &sa, std::ptr::null_mut())
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Adjustable duty (fraction of each period the child may run), shared with the tick
/// callback or another thread. Values are clamped to `[DUTY_MIN, 1.0]`; NaN reads as 0.5.
#[derive(Debug)]
pub struct Duty(AtomicU64);

impl Duty {
    pub fn new(duty: f64) -> Self {
        let d = Duty(AtomicU64::new(0));
        d.set(duty);
        d
    }

    pub fn set(&self, duty: f64) {
        let v = if duty.is_finite() {
            duty.clamp(DUTY_MIN, 1.0)
        } else {
            DUTY_MAX
        };
        self.0.store(v.to_bits(), Ordering::SeqCst);
    }

    pub fn get(&self) -> f64 {
        f64::from_bits(self.0.load(Ordering::SeqCst))
    }
}

/// Result of a supervised run.
#[derive(Debug)]
pub struct Outcome {
    /// Exit code, or 128 + signal number when the child died of a signal. (The gate overwrites
    /// it with `gate::EXIT_MEMORY`, 76, when the footprint watchdog killed the job.)
    pub code: i32,
    /// Everything the child wrote to stdout.
    pub stdout: Vec<u8>,
    /// SIGSTOP/SIGCONT cycles performed.
    pub cycles: u64,
    /// True when SIGINT was forwarded to the child.
    pub interrupted: bool,
    /// True when the child was killed by a signal (it did not end by itself).
    pub signaled: bool,
    /// Wall time from spawn to exit.
    pub wall: Duration,
    /// User CPU seconds of the direct child alone (`wait4` rusage, not RUSAGE_CHILDREN).
    pub user_secs: f64,
    /// System CPU seconds of the direct child alone.
    pub sys_secs: f64,
}

impl Outcome {
    pub fn success(&self) -> bool {
        self.code == 0
    }

    /// Write the captured stdout to `out` when the child ended on its own (any exit code;
    /// main-agent decision recorded on TRDD-H5A8IN11, 2026-12-07: `diagnostics` and `bugbot
    /// check` report and then exit non-zero). It prints nothing when a signal ended the child
    /// (the governor killed it, or it crashed).
    pub fn print_stdout_unless_signaled(&self, out: &mut dyn Write) -> io::Result<()> {
        if !self.signaled {
            out.write_all(&self.stdout)?;
            out.flush()?;
        }
        Ok(())
    }
}

/// `kill(2)` on the whole process GROUP of the child (`-pid`: the child is its own group
/// leader, see `process_group(0)` in [`supervise`]), errors checked. A nested `tldr` or any
/// other descendant that stays in the group is stopped and resumed with the child, so it is
/// duty-cycled too. ESRCH (the group is gone) is benign; every other error, EPERM included,
/// is returned (see `Run::signal_group` for the one EPERM case that means "the child exited").
pub(crate) fn signal(pid: i32, sig: libc::c_int) -> io::Result<()> {
    // SAFETY: kill takes two integers and touches no memory of this process.
    let rc = unsafe { libc::kill(-pid, sig) };
    if rc == 0 {
        return Ok(());
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::ESRCH) {
        Ok(())
    } else {
        Err(err)
    }
}

/// True while process group `pgid` has a live member (`kill(-pgid, 0)`; macOS answers EPERM for
/// a group that holds only a zombie, which counts as gone).
fn group_alive(pgid: i32) -> bool {
    // SAFETY: kill with signal 0 only checks that the group exists; it touches no memory.
    unsafe { libc::kill(-pgid, 0) == 0 }
}

/// End what is left in the process group of the exited child: nothing when the group is
/// empty (the normal case, no delay); else SIGTERM (and SIGCONT, a stopped process cannot act
/// on SIGTERM), then SIGKILL once [`TERM_GRACE`] has passed, then a short wait for the kernel
/// to reap the members.
fn end_group(pgid: i32) {
    if !group_alive(pgid) {
        return;
    }
    let _ = signal(pgid, libc::SIGTERM);
    let _ = signal(pgid, libc::SIGCONT);
    let until = Instant::now() + TERM_GRACE;
    while group_alive(pgid) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    if group_alive(pgid) {
        let _ = signal(pgid, libc::SIGKILL);
        let until = Instant::now() + Duration::from_millis(500);
        while group_alive(pgid) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// On drop (a panic unwinding through the supervisor), resume and kill the child so it
/// never keeps running unthrottled or stays stopped.
struct ChildGuard {
    pid: i32,
    armed: bool,
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = signal(self.pid, libc::SIGCONT);
            let _ = signal(self.pid, libc::SIGKILL);
        }
    }
}

struct Run<'a> {
    child: Child,
    pid: i32,
    interrupt: &'a AtomicBool,
    interrupted: bool,
    tick_every: Duration,
    last_tick: Instant,
    on_tick: &'a mut dyn FnMut(u32),
    /// User and system CPU seconds of the child, set when it is reaped.
    cpu: (f64, f64),
}

impl Run<'_> {
    /// Signal the process group of the child. `Ok(Some(status))` when the signal failed with
    /// EPERM AND the direct child has exited: macOS answers EPERM for a group whose only
    /// member is a zombie or is just exiting, which means "gone". `try_reap` is polled for up
    /// to [`EPERM_EXIT_WAIT`] because an exiting child is not reapable at that instant (seen
    /// in practice: a bare `try_reap` right after the EPERM still says "running"). The exit
    /// status is handed back, so a child that exits while it is stopped or about to be
    /// stopped keeps its own exit code. Every other failure, EPERM with a child that stays
    /// alive included, is returned as an error: a job that cannot be signalled cannot be
    /// throttled, so it must fail, not run unthrottled.
    fn signal_group(&mut self, sig: libc::c_int) -> io::Result<Option<ExitStatus>> {
        match signal(self.pid, sig) {
            Ok(()) => Ok(None),
            Err(e) if e.raw_os_error() == Some(libc::EPERM) => {
                let until = Instant::now() + EPERM_EXIT_WAIT;
                loop {
                    if let Some(status) = self.try_reap()? {
                        return Ok(Some(status));
                    }
                    if Instant::now() >= until {
                        return Err(e);
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            Err(e) => Err(e),
        }
    }
    /// Non-blocking reap of the direct child with `wait4`, which also returns the resource usage
    /// of that child alone: `RUSAGE_CHILDREN` adds up every child this process ever reaped, which is
    /// wrong when jobs run one after another or at the same time in one process. `Ok(None)` while
    /// the child runs. std `Child::try_wait` cannot return the usage, so it is not called once the
    /// supervisor runs (a second wait on a reaped pid would fail with ECHILD).
    fn try_reap(&mut self) -> io::Result<Option<ExitStatus>> {
        let mut status: libc::c_int = 0;
        // SAFETY: rusage is plain integers, so all-zero is valid; wait4 writes it.
        // ubs:ignore - libc::rusage is a plain C struct of integers, so all-zero is a valid value; wait4 fills it right after.
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        loop {
            // SAFETY: status and usage are valid writable locations for the call, and pid is the
            // pid of a child of this process that nothing else waits for.
            let rc = unsafe { libc::wait4(self.pid, &mut status, libc::WNOHANG, &mut usage) };
            if rc == self.pid {
                let secs = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
                self.cpu = (secs(usage.ru_utime), secs(usage.ru_stime));
                return Ok(Some(ExitStatus::from_raw(status)));
            }
            if rc == 0 {
                return Ok(None);
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::EINTR) {
                return Err(err);
            }
        }
    }
    /// Wait up to `d`, polling the child, the interrupt flag and the tick timer every
    /// 2 ms at most. `Some(status)` when the child ended.
    fn nap(&mut self, d: Duration) -> io::Result<Option<ExitStatus>> {
        let end = Instant::now() + d;
        loop {
            if !self.interrupted && self.interrupt.load(Ordering::SeqCst) {
                self.interrupted = true;
                if let Some(status) = self.signal_group(libc::SIGCONT)? {
                    return Ok(Some(status));
                }
                if let Some(status) = self.signal_group(libc::SIGINT)? {
                    return Ok(Some(status));
                }
            }
            if let Some(status) = self.try_reap()? {
                return Ok(Some(status));
            }
            let now = Instant::now();
            if now.duration_since(self.last_tick) >= self.tick_every {
                self.last_tick = now;
                (self.on_tick)(self.child.id());
            }
            if now >= end {
                return Ok(None);
            }
            std::thread::sleep((end - now).min(POLL));
        }
    }

    /// The duty loop. Returns the exit status and the number of stop/continue cycles.
    fn drive(&mut self, period: Duration, duty: &Duty) -> io::Result<(ExitStatus, u64)> {
        let mut cycles = 0u64;
        loop {
            let d = duty.get();
            // Resume at the top of every period: the previous period may have ended in
            // SIGSTOP, and the duty may now be 1.0 (no stop this period). Harmless when the
            // child is already running.
            if let Some(status) = self.signal_group(libc::SIGCONT)? {
                return Ok((status, cycles));
            }
            // After SIGINT the child is left running so it can shut down.
            if self.interrupted || d >= 1.0 {
                if let Some(status) = self.nap(period)? {
                    return Ok((status, cycles));
                }
                continue;
            }
            let on = period.mul_f64(d);
            if let Some(status) = self.nap(on)? {
                return Ok((status, cycles));
            }
            if self.interrupted {
                continue;
            }
            if let Some(status) = self.signal_group(libc::SIGSTOP)? {
                return Ok((status, cycles));
            }
            cycles += 1;
            if let Some(status) = self.nap(period - on)? {
                return Ok((status, cycles));
            }
        }
    }
}

/// Run `cmd` as a throttled child and return its outcome.
///
/// * `period` is normally [`PERIOD`]; `duty` is re-read every period, so a tick callback
///   can lower or raise it;
/// * `interrupt` is polled; when it turns true, SIGCONT then SIGINT go to the child (pass
///   [`SIGINT_SEEN`] in production, an own flag in tests);
/// * `on_tick(child_pid)` runs every `tick_every` from the supervisor thread, also while
///   the child is stopped.
///
/// stdout is forced to a pipe and the child to its own process group. Errors: spawn
/// failure, a failing signal, a failing wait or stdout read; after a signalling or wait
/// error the child is killed.
pub fn supervise(
    cmd: &mut Command,
    period: Duration,
    duty: &Duty,
    interrupt: &AtomicBool,
    tick_every: Duration,
    on_tick: &mut dyn FnMut(u32),
) -> io::Result<Outcome> {
    supervise_with_spawn(
        cmd,
        period,
        duty,
        interrupt,
        tick_every,
        on_tick,
        &mut |_| {},
    )
}

/// Like [`supervise`], and `on_spawn(child_pid)` runs right after the spawn and before the
/// first duty period. The child is the leader of its own process group, so its pid is also
/// its group id. A caller that needs the child to wait for something that depends on that pid
/// (the slot record with the group id) makes the child block on an inherited pipe.
pub fn supervise_with_spawn(
    cmd: &mut Command,
    period: Duration,
    duty: &Duty,
    interrupt: &AtomicBool,
    tick_every: Duration,
    on_tick: &mut dyn FnMut(u32),
    on_spawn: &mut dyn FnMut(u32),
) -> io::Result<Outcome> {
    cmd.stdout(Stdio::piped()).process_group(0);
    // The job leader compares its parent with this pid (TRDD-YRBG3NZJ): a front that died
    // before the job watchdog started is noticed, not taken for the parent to wait for.
    cmd.env(
        crate::job::ENV_SUPERVISOR_PID,
        std::process::id().to_string(),
    );
    let started = Instant::now();
    let mut child = cmd.spawn()?;
    let pid =
        i32::try_from(child.id()).map_err(|_| io::Error::other("child pid does not fit in i32"))?;
    let mut guard = ChildGuard { pid, armed: true };
    on_spawn(child.id());
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("child stdout was not piped"))?;
    let shared = Arc::new(Mutex::new(Vec::<u8>::new()));
    let (tx, rx) = mpsc::channel::<io::Result<()>>();
    let reader_buf = Arc::clone(&shared);
    // ubs:ignore - the reader thread is detached on purpose: it ends at EOF of the stdout pipe, and the supervisor bounds the wait with STDOUT_GRACE instead of joining (a descendant holding the pipe would block a join forever).
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        let result = loop {
            match stdout.read(&mut chunk) {
                Ok(0) => break Ok(()),
                Ok(n) => reader_buf
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => break Err(e),
            }
        };
        let _ = tx.send(result);
    });
    let mut run = Run {
        child,
        pid,
        interrupt,
        interrupted: false,
        tick_every,
        last_tick: Instant::now(),
        on_tick,
        cpu: (0.0, 0.0),
    };
    let driven = run.drive(period, duty);
    let (status, cycles) = match driven {
        Ok(v) => v,
        Err(e) => {
            // Never leave the child running unthrottled or stopped: kill and reap it.
            let _ = signal(pid, libc::SIGCONT);
            let _ = signal(pid, libc::SIGKILL);
            let _ = run.child.wait();
            guard.armed = false;
            // (the reader thread is detached: it ends when every writer of the pipe is gone)
            return Err(e);
        }
    };
    guard.armed = false;
    // The direct child ended (exit code known). Final rule for what it leaves behind:
    // 1. resume any group member that the last SIGSTOP left stopped;
    // 2. descendants that kept the stdout pipe would keep the reader waiting for EOF, so the
    //    reader gets a short grace ([`STDOUT_GRACE`]) to drain what is in flight;
    // 3. whatever is still alive in the process group is ended: SIGTERM, then SIGKILL after
    //    [`TERM_GRACE`]. The caller releases the slot only after this returns, so nothing keeps
    //    running unthrottled with no slot counted. A descendant that left the group (setsid)
    //    is outside the grant by its own act: it does not hold the slot (the slot descriptor
    //    is close-on-exec in the job) and it is not signalled.
    let _ = signal(pid, libc::SIGCONT);
    let drained = rx.recv_timeout(STDOUT_GRACE);
    if let Ok(Err(e)) = drained {
        // A read error must not leave group members running after the slot is released.
        end_group(pid);
        return Err(e);
    }
    end_group(pid);
    if drained.is_err() {
        // The pipe closes once the group is gone: collect what arrived since the grace.
        let _ = rx.recv_timeout(Duration::from_millis(100));
    }
    let stdout = std::mem::take(&mut *shared.lock().unwrap_or_else(|e| e.into_inner()));
    let code = match (status.code(), status.signal()) {
        (Some(c), _) => c,
        (None, Some(s)) => 128 + s,
        (None, None) => 1,
    };
    Ok(Outcome {
        code,
        stdout,
        cycles,
        interrupted: run.interrupted,
        signaled: status.code().is_none(),
        wall: started.elapsed(),
        user_secs: run.cpu.0,
        sys_secs: run.cpu.1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_with(cmd: &mut Command, duty: f64, interrupt: &AtomicBool) -> Outcome {
        let _serial = crate::testutil::serial();
        supervise(cmd, PERIOD, &Duty::new(duty), interrupt, TICK, &mut |_| {}).expect("supervise")
    }

    #[test]
    fn duty_is_clamped() {
        assert_eq!(Duty::new(0.5).get(), 0.5);
        assert_eq!(Duty::new(0.0).get(), DUTY_MIN);
        assert_eq!(Duty::new(7.0).get(), 1.0);
        assert_eq!(Duty::new(f64::NAN).get(), DUTY_MAX);
        let d = Duty::new(0.5);
        d.set(0.2);
        assert_eq!(d.get(), 0.2);
    }

    #[test]
    fn signal_to_a_missing_process_is_benign() {
        assert!(signal(i32::MAX, 0).is_ok());
    }

    #[test]
    fn stdout_is_captured_and_printed_unless_the_job_was_signaled() {
        let no = AtomicBool::new(false);
        let mut ok = Command::new("sh");
        ok.args(["-c", "echo hi"]);
        let out = run_with(&mut ok, 0.5, &no);
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, b"hi\n");
        let mut sink = Vec::new();
        out.print_stdout_unless_signaled(&mut sink).unwrap();
        assert_eq!(sink, b"hi\n");

        let mut bad = Command::new("sh");
        bad.args(["-c", "echo partial; exit 3"]);
        let out = run_with(&mut bad, 0.5, &no);
        assert_eq!(out.code, 3);
        assert!(!out.success());
        assert_eq!(out.stdout, b"partial\n");
        let mut sink = Vec::new();
        out.print_stdout_unless_signaled(&mut sink).unwrap();
        // A job that ends on its own keeps its report, also at a non-zero exit.
        assert_eq!(sink, b"partial\n");

        // A job the governor (or anything else) ends by a signal prints nothing.
        let mut killed = Command::new("sh");
        killed.args(["-c", "echo partial; kill -KILL $$"]);
        let out = run_with(&mut killed, 0.5, &no);
        assert!(out.signaled);
        assert_eq!(out.code, 128 + libc::SIGKILL);
        assert_eq!(out.stdout, b"partial\n");
        let mut sink = Vec::new();
        out.print_stdout_unless_signaled(&mut sink).unwrap();
        assert!(sink.is_empty());
    }

    #[test]
    fn leftover_group_members_are_ended_before_the_supervisor_returns() {
        let no = AtomicBool::new(false);
        let mut pgid = 0u32;
        // A background sleep stays in the job group after the shell exits; its stdout is the
        // job pipe, so the reader sees no EOF until the group is ended.
        let mut c = Command::new("sh");
        c.args(["-c", "sleep 30 & echo hi"]);
        let _serial = crate::testutil::serial();
        let t = Instant::now();
        let out = supervise_with_spawn(
            &mut c,
            PERIOD,
            &Duty::new(0.5),
            &no,
            TICK,
            &mut |_| {},
            &mut |pid| pgid = pid,
        )
        .expect("supervise");
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, b"hi\n");
        assert!(
            t.elapsed() < Duration::from_secs(5),
            "took {:?}",
            t.elapsed()
        );
        assert!(!group_alive(pgid as i32), "the group must be gone");
    }

    #[test]
    fn leftover_that_ignores_sigterm_is_killed_after_the_term_grace() {
        let no = AtomicBool::new(false);
        let mut pgid = 0u32;
        let mut c = Command::new("sh");
        c.args([
            "-c",
            "trap \"\" TERM; sleep 30 </dev/null >/dev/null 2>&1 & exit 0",
        ]);
        let _serial = crate::testutil::serial();
        let t = Instant::now();
        let out = supervise_with_spawn(
            &mut c,
            PERIOD,
            &Duty::new(0.5),
            &no,
            TICK,
            &mut |_| {},
            &mut |pid| pgid = pid,
        )
        .expect("supervise");
        assert_eq!(out.code, 0);
        let took = t.elapsed();
        assert!(
            took >= TERM_GRACE,
            "SIGKILL came before the grace: {took:?}"
        );
        assert!(took < Duration::from_secs(5), "took {took:?}");
        assert!(!group_alive(pgid as i32), "the group must be gone");
    }

    #[test]
    fn a_clean_job_pays_no_group_wait() {
        let no = AtomicBool::new(false);
        let mut c = Command::new("sh");
        c.args(["-c", "echo done"]);
        let _serial = crate::testutil::serial();
        let t = Instant::now();
        let out = supervise(&mut c, PERIOD, &Duty::new(0.5), &no, TICK, &mut |_| {}).unwrap();
        assert_eq!(out.stdout, b"done\n");
        assert!(
            t.elapsed() < Duration::from_millis(150),
            "{:?}",
            t.elapsed()
        );
    }

    #[test]
    fn a_child_that_is_a_zombie_when_signalled_keeps_its_exit_code() {
        // The child has exited but is not reaped when the supervisor signals its group: on
        // macOS that is EPERM, which must read as "the child exited" (status 7), never as an
        // error. On Linux the signal simply succeeds and `wait` gives the same status.
        let _serial = crate::testutil::serial();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "exit 7"]).process_group(0);
        let child = cmd.spawn().unwrap();
        let pid = child.id() as i32;
        std::thread::sleep(Duration::from_millis(300));
        let no = AtomicBool::new(false);
        let mut tick = |_: u32| {};
        let mut run = Run {
            child,
            pid,
            interrupt: &no,
            interrupted: false,
            tick_every: TICK,
            last_tick: Instant::now(),
            on_tick: &mut tick,
            cpu: (0.0, 0.0),
        };
        let status = match run
            .signal_group(libc::SIGSTOP)
            .expect("a zombie is not an error")
        {
            Some(status) => status,
            None => run.child.wait().unwrap(),
        };
        assert_eq!(status.code(), Some(7));
    }

    #[test]
    fn a_child_that_exits_while_the_supervisor_throttles_it_keeps_its_exit_code() {
        // Low duty: the child spends most of every period stopped, so its exit lands next to
        // a SIGSTOP or SIGCONT often. Every run must end with the child code, never an error.
        let no = AtomicBool::new(false);
        for _ in 0..15 {
            let mut c = Command::new("sh");
            c.args(["-c", "sleep 0.05; exit 7"]);
            let out = run_with(&mut c, 0.1, &no);
            assert_eq!(out.code, 7);
            assert!(!out.signaled);
        }
    }

    #[test]
    fn death_by_signal_maps_to_128_plus_signal() {
        // (phase 2: a signal death is flagged, an exit code of 130 is not)
        let by_exit = run_with(
            // ubs:ignore - test-only: a fixed literal "exit 130" run through sh to produce an exit code, no input is interpolated.
            Command::new("sh").args(["-c", "exit 130"]),
            1.0,
            &AtomicBool::new(false),
        );
        assert_eq!(by_exit.code, 130);
        assert!(!by_exit.signaled);
        let no = AtomicBool::new(false);
        let mut c = Command::new("sh");
        c.args(["-c", "kill -TERM $$"]);
        let killed = run_with(&mut c, 1.0, &no);
        assert_eq!(killed.code, 128 + libc::SIGTERM);
        assert!(killed.signaled);
    }

    #[test]
    fn large_output_does_not_deadlock() {
        let no = AtomicBool::new(false);
        let mut c = Command::new("head");
        c.args(["-c", "1000000", "/dev/zero"]);
        let out = run_with(&mut c, 0.5, &no);
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout.len(), 1_000_000);
    }

    #[test]
    fn child_is_duty_cycled() {
        let no = AtomicBool::new(false);
        let mut c = Command::new("sleep");
        c.arg("0.3");
        let out = run_with(&mut c, 0.5, &no);
        assert_eq!(out.code, 0);
        assert!(out.cycles >= 1, "cycles = {}", out.cycles);
        assert!(!out.interrupted);
        assert!(out.wall >= Duration::from_millis(250));
    }

    #[test]
    fn full_duty_never_stops_the_child() {
        let no = AtomicBool::new(false);
        let mut c = Command::new("sleep");
        c.arg("0.1");
        assert_eq!(run_with(&mut c, 1.0, &no).cycles, 0);
    }

    #[test]
    fn tick_callback_runs_with_the_child_pid() {
        let _serial = crate::testutil::serial();
        let no = AtomicBool::new(false);
        let mut seen = Vec::new();
        let mut c = Command::new("sleep");
        c.arg("0.3");
        let out = supervise(
            &mut c,
            PERIOD,
            &Duty::new(0.5),
            &no,
            Duration::from_millis(10),
            &mut |pid| seen.push(pid),
        )
        .unwrap();
        assert_eq!(out.code, 0);
        assert!(!seen.is_empty());
        assert!(seen.iter().all(|p| *p > 0));
    }

    #[test]
    fn interrupt_is_forwarded_to_the_child() {
        let yes = AtomicBool::new(true);
        let mut c = Command::new("sleep");
        c.arg("30");
        let out = run_with(&mut c, 0.5, &yes);
        assert!(out.interrupted);
        assert_eq!(out.code, 128 + libc::SIGINT);
        assert!(out.wall < Duration::from_secs(10));
    }

    #[test]
    fn child_runs_in_its_own_process_group() {
        let no = AtomicBool::new(false);
        let mut c = Command::new("sh");
        c.args(["-c", "echo $$; ps -o pgid= -p $$"]);
        let out = run_with(&mut c, 1.0, &no);
        assert_eq!(out.code, 0);
        let text = String::from_utf8(out.stdout).unwrap();
        let mut it = text.split_whitespace();
        let pid: i32 = it.next().unwrap().parse().unwrap();
        let pgid: i32 = it.next().unwrap().parse().unwrap();
        assert_eq!(pid, pgid);
        // SAFETY: getpgrp has no preconditions and returns an integer.
        assert_ne!(pgid, unsafe { libc::getpgrp() });
    }

    #[test]
    fn child_gets_the_pid_of_the_supervisor_in_its_environment() {
        // TRDD-YRBG3NZJ: the job watchdog compares its parent with this pid, so a front that
        // died before the watchdog started is still noticed.
        let no = AtomicBool::new(false);
        let mut c = Command::new("sh");
        c.args(["-c", "echo $TLDR_GOVERNOR_SUPERVISOR_PID"]);
        let out = run_with(&mut c, 1.0, &no);
        assert_eq!(out.code, 0);
        let text = String::from_utf8(out.stdout).unwrap();
        assert_eq!(text.trim(), std::process::id().to_string());
    }

    #[test]
    fn spawn_failure_is_an_error() {
        let _serial = crate::testutil::serial();
        let no = AtomicBool::new(false);
        let mut c = Command::new("/nonexistent/tldr-governor-test-binary");
        let err = supervise(&mut c, PERIOD, &Duty::new(0.5), &no, TICK, &mut |_| {}).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn raising_duty_to_full_mid_run_resumes_a_stopped_child() {
        let _serial = crate::testutil::serial();
        let no = AtomicBool::new(false);
        let duty = Duty::new(0.5);
        let mut c = Command::new("sleep");
        c.arg("0.3");
        let out = supervise(
            &mut c,
            PERIOD,
            &duty,
            &no,
            Duration::from_millis(10),
            &mut |_| duty.set(1.0),
        )
        .unwrap();
        assert_eq!(out.code, 0);
        assert!(out.wall < Duration::from_secs(5));
    }
}
