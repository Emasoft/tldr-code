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
use std::time::{Duration, Instant};

use crate::admission::{DUTY_MAX, DUTY_MIN};

/// Duty-cycle period.
pub const PERIOD: Duration = Duration::from_millis(20);
/// How often the tick callback runs (rate refresh and back-off decisions).
pub const TICK: Duration = Duration::from_millis(500);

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
    /// Exit code, or 128 + signal number when the child died of a signal.
    pub code: i32,
    /// Everything the child wrote to stdout.
    pub stdout: Vec<u8>,
    /// SIGSTOP/SIGCONT cycles performed.
    pub cycles: u64,
    /// True when SIGINT was forwarded to the child.
    pub interrupted: bool,
    /// Wall time from spawn to exit.
    pub wall: Duration,
}

impl Outcome {
    pub fn success(&self) -> bool {
        self.code == 0
    }

    /// Write the captured stdout to `out` only when the child exited 0.
    pub fn print_stdout_if_success(&self, out: &mut dyn Write) -> io::Result<()> {
        if self.success() {
            out.write_all(&self.stdout)?;
            out.flush()?;
        }
        Ok(())
    }
}

/// `kill(2)` with errors checked. ESRCH (the process is gone) is benign.
fn signal(pid: i32, sig: libc::c_int) -> io::Result<()> {
    // SAFETY: kill takes two integers and touches no memory of this process.
    let rc = unsafe { libc::kill(pid, sig) };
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
}

impl Run<'_> {
    /// Wait up to `d`, polling the child, the interrupt flag and the tick timer every
    /// 2 ms at most. `Some(status)` when the child ended.
    fn nap(&mut self, d: Duration) -> io::Result<Option<ExitStatus>> {
        let end = Instant::now() + d;
        loop {
            if !self.interrupted && self.interrupt.load(Ordering::SeqCst) {
                self.interrupted = true;
                signal(self.pid, libc::SIGCONT)?;
                signal(self.pid, libc::SIGINT)?;
            }
            if let Some(status) = self.child.try_wait()? {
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
            signal(self.pid, libc::SIGCONT)?;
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
            signal(self.pid, libc::SIGSTOP)?;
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
    cmd.stdout(Stdio::piped()).process_group(0);
    let started = Instant::now();
    let mut child = cmd.spawn()?;
    let pid =
        i32::try_from(child.id()).map_err(|_| io::Error::other("child pid does not fit in i32"))?;
    let mut guard = ChildGuard { pid, armed: true };
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("child stdout was not piped"))?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        stdout.read_to_end(&mut buf).map(|_| buf)
    });
    let mut run = Run {
        child,
        pid,
        interrupt,
        interrupted: false,
        tick_every,
        last_tick: Instant::now(),
        on_tick,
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
            let _ = reader.join();
            return Err(e);
        }
    };
    guard.armed = false;
    let stdout = reader
        .join()
        .map_err(|_| io::Error::other("stdout reader thread panicked"))??;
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
        wall: started.elapsed(),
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
    fn stdout_is_captured_and_printed_only_on_success() {
        let no = AtomicBool::new(false);
        let mut ok = Command::new("sh");
        ok.args(["-c", "echo hi"]);
        let out = run_with(&mut ok, 0.5, &no);
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, b"hi\n");
        let mut sink = Vec::new();
        out.print_stdout_if_success(&mut sink).unwrap();
        assert_eq!(sink, b"hi\n");

        let mut bad = Command::new("sh");
        bad.args(["-c", "echo partial; exit 3"]);
        let out = run_with(&mut bad, 0.5, &no);
        assert_eq!(out.code, 3);
        assert!(!out.success());
        assert_eq!(out.stdout, b"partial\n");
        let mut sink = Vec::new();
        out.print_stdout_if_success(&mut sink).unwrap();
        assert!(sink.is_empty());
    }

    #[test]
    fn death_by_signal_maps_to_128_plus_signal() {
        let no = AtomicBool::new(false);
        let mut c = Command::new("sh");
        c.args(["-c", "kill -TERM $$"]);
        assert_eq!(run_with(&mut c, 1.0, &no).code, 128 + libc::SIGTERM);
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
