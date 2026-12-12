//! Phase 2: the queue and admission loop, the child CPU-rate reader, the supervised job run
//! and the status snapshot. The CLI front process is a thin caller of this module.
//!
//! Heavy lane: poll the heavy turnstile (a blocking flock could not honour the deadline);
//! the turnstile holder measures the load, reads `T` and `R` from the slot files and takes
//! one slot by the admission rules, then up to `TLDR_MAX_THREADS_PER_JOB - 1` more while the
//! same rules keep admitting (each extra thread counts in `T`). Light lane: own turnstile,
//! reserved slots, no load check.
//!
//! Waiters register a flocked `wait-<pid>-<n>.lock` file only once they actually have to wait,
//! so a timeout can name the queue length without a coordinator (a dead waiter drops its
//! flock with the process, and the next count removes the file).

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::admission;
use crate::load;
use crate::ram::{self, TokenGuard};
use crate::slots::{self, Holder, Lane, SlotGuard};
use crate::supervisor::{self, Duty, Outcome};

/// Default `TLDR_QUEUE_TIMEOUT` in seconds (fits inside a 2-minute agent timeout).
pub const DEFAULT_QUEUE_TIMEOUT_SECS: u64 = 90;
/// Default `TLDR_MAX_THREADS_PER_JOB`.
pub const DEFAULT_MAX_THREADS_PER_JOB: usize = 4;
/// Exit code of a job the footprint watchdog killed: it stayed over its RAM reservation for
/// the whole grace (TRDD-AP4YKG3G). Only a grant with RAM tokens can get it. [`run_cancellable`]
/// reports it as `outcome.code` of such a job, so every reader (the CLI front, MCP, the trace)
/// sees 76 and not the 137 of the SIGKILL.
pub const EXIT_MEMORY: i32 = 76;
/// Pause between admission checks of the turnstile holder (the sampler tick).
const ADMISSION_TICK: Duration = Duration::from_millis(250);

/// Governor settings, read once from the environment.
#[derive(Debug, Clone)]
pub struct Config {
    pub dir: PathBuf,
    pub ncpu: usize,
    pub max_threads_per_job: usize,
    pub queue_timeout: Duration,
    /// RAM tokens a job reserves on admission (TRDD-AP4YKG3G). 0 (the default) reserves
    /// nothing and touches no token file, so the gate behaves as before the RAM budget.
    pub ram_tokens_per_job: usize,
    /// Tokens the RAM cap is cut into (`ram::token_count` of `ram::cap_bytes`); only read
    /// when `ram_tokens_per_job > 0`.
    pub ram_total_tokens: usize,
}

fn env_number(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.trim().parse::<u64>().ok()
}

/// Logical CPUs of the machine (at least 1).
pub fn logical_cpus() -> usize {
    // SAFETY: sysconf takes an integer name and touches no memory of this process.
    let n = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
    usize::try_from(n).ok().filter(|n| *n > 0).unwrap_or(1)
}

impl Config {
    /// Read `TLDR_GOVERNOR_DIR`, `TLDR_MAX_WORKERS` (applied to the ceiling at once),
    /// `TLDR_MAX_THREADS_PER_JOB`, `TLDR_QUEUE_TIMEOUT` and `TLDR_RAM_CAP` (for the token
    /// total only: the per-job reservation stays 0, so no job reserves RAM yet).
    pub fn from_env() -> Config {
        let max_workers = env_number("TLDR_MAX_WORKERS").unwrap_or(0);
        admission::set_max_workers(usize::try_from(max_workers).unwrap_or(0));
        let ram_cap = std::env::var("TLDR_RAM_CAP").ok();
        Config {
            dir: slots::resolve_dir(),
            ncpu: logical_cpus(),
            max_threads_per_job: env_number("TLDR_MAX_THREADS_PER_JOB")
                .filter(|n| *n > 0)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(DEFAULT_MAX_THREADS_PER_JOB),
            queue_timeout: Duration::from_secs(
                env_number("TLDR_QUEUE_TIMEOUT").unwrap_or(DEFAULT_QUEUE_TIMEOUT_SECS),
            ),
            // Opt-in (TRDD-AP4YKG3G M1 slice 1): off until a caller sets it.
            ram_tokens_per_job: 0,
            ram_total_tokens: ram::cap_bytes(ram_cap.as_deref(), ram::physical_ram_bytes())
                .map(ram::token_count)
                .unwrap_or(0),
        }
    }
}

/// Why a slot was not granted.
#[derive(Debug)]
pub enum AcquireError {
    /// The queue timeout passed; `queued` jobs were waiting (this one included).
    Timeout {
        queued: usize,
    },
    Io(io::Error),
}

impl From<io::Error> for AcquireError {
    fn from(e: io::Error) -> Self {
        AcquireError::Io(e)
    }
}

/// The slots a job holds, and its RAM tokens when the config reserves any. Both are released
/// when the grant is dropped (fields drop in declaration order: the slots, then the tokens).
#[derive(Debug)]
pub struct Grant {
    slots: Vec<SlotGuard>,
    pub lane: Lane,
    tokens: Option<TokenGuard>,
}

impl Grant {
    /// Threads the job may run (one per slot).
    pub fn threads(&self) -> usize {
        self.slots.len()
    }

    pub fn slots(&self) -> &[SlotGuard] {
        &self.slots
    }

    /// RAM tokens the job holds (0 when the config reserves none).
    pub fn ram_tokens(&self) -> usize {
        self.tokens.as_ref().map_or(0, TokenGuard::count)
    }
}

/// Turn the admitted `slots` into a grant, reserving `cfg.ram_tokens_per_job` RAM tokens all
/// or nothing (TRDD-AP4YKG3G). The caller still holds its turnstile, so no other job of the
/// lane can slip in between the slot and the token decision. `Ok(None)` when the tokens are
/// not free: `slots` was consumed and is dropped here, so the caller waits holding nothing and
/// a queue timeout cannot leak a slot. With `ram_tokens_per_job == 0` no token file is touched
/// (not even the dir), so the gate behaves exactly as before the RAM budget. A reservation
/// larger than the whole budget can never be met, so it is an `InvalidInput` error at once
/// instead of a wait that would always run out the queue timeout and look like a busy machine.
fn finish_grant(cfg: &Config, slots: Vec<SlotGuard>, lane: Lane) -> io::Result<Option<Grant>> {
    let tokens = if cfg.ram_tokens_per_job == 0 {
        None
    } else {
        if cfg.ram_tokens_per_job > cfg.ram_total_tokens {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "a job reserves {} RAM tokens but the budget has only {}",
                    cfg.ram_tokens_per_job, cfg.ram_total_tokens
                ),
            ));
        }
        match ram::try_acquire_tokens(&cfg.dir, cfg.ram_total_tokens, cfg.ram_tokens_per_job)? {
            Some(guard) => Some(guard),
            None => return Ok(None),
        }
    };
    Ok(Some(Grant {
        slots,
        lane,
        tokens,
    }))
}

/// Sequence number that keeps the waiter files of one process apart.
static WAIT_SEQ: AtomicU64 = AtomicU64::new(0);

/// A registered waiter: a flocked `wait-<pid>-<n>.lock` file, removed on drop.
struct Waiter {
    path: PathBuf,
    _file: File,
}

impl Drop for Waiter {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn register_waiter(dir: &Path) -> io::Result<Waiter> {
    std::fs::create_dir_all(dir)?;
    // One file per wait, not per process: a multi-request server waits on several threads at
    // once, and a shared name would be counted once and removed by the first waiter to finish.
    let n = WAIT_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!("wait-{}-{n}.lock", std::process::id()));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)?;
    slots::try_flock(&file)?;
    Ok(Waiter { path, _file: file })
}

/// Jobs waiting for a slot: live `wait-*.lock` files (a probe lock that succeeds means the
/// waiter is dead; its file is removed).
pub fn queued(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut live = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with("wait-") && name.ends_with(".lock")) {
            continue;
        }
        let Ok(file) = OpenOptions::new().read(true).write(true).open(entry.path()) else {
            continue;
        };
        match slots::try_flock(&file) {
            Ok(true) => {
                let _ = std::fs::remove_file(entry.path());
            }
            Ok(false) => live += 1,
            Err(_) => {}
        }
    }
    live
}

/// Waiting state shared by both lanes: the deadline, the lazy waiter registration and the
/// poll backoff.
struct Wait {
    dir: PathBuf,
    deadline: Instant,
    waiter: Option<Waiter>,
    attempt: u32,
}

impl Wait {
    fn new(cfg: &Config) -> Self {
        Wait {
            dir: cfg.dir.clone(),
            deadline: Instant::now() + cfg.queue_timeout,
            waiter: None,
            attempt: 0,
        }
    }

    /// Register as a waiter, then sleep one backoff step (or `pause` when given) but never
    /// past the deadline. `Err(Timeout)` when the deadline has passed.
    fn pause(&mut self, pause: Option<Duration>) -> Result<(), AcquireError> {
        if self.waiter.is_none() {
            self.waiter = register_waiter(&self.dir).ok();
        }
        let now = Instant::now();
        if now >= self.deadline {
            return Err(AcquireError::Timeout {
                queued: queued(&self.dir).max(1),
            });
        }
        let step = pause.unwrap_or_else(|| slots::backoff_delay(self.attempt));
        std::thread::sleep(step.min(self.deadline - now));
        self.attempt = self.attempt.saturating_add(1);
        Ok(())
    }
}

/// Take a slot for a job of `lane`, waiting at most the queue timeout. A light request on
/// a machine with no light slot falls back to the heavy lane.
pub fn acquire(cfg: &Config, lane: Lane) -> Result<Grant, AcquireError> {
    let lane = if lane == Lane::Light && admission::light_slots(cfg.ncpu) == 0 {
        Lane::Heavy
    } else {
        lane
    };
    match lane {
        Lane::Light => acquire_light(cfg),
        Lane::Heavy => acquire_heavy(cfg),
    }
}

fn acquire_light(cfg: &Config) -> Result<Grant, AcquireError> {
    let range = slots::slot_range(cfg.ncpu, Lane::Light);
    let mut wait = Wait::new(cfg);
    loop {
        if let Some(turnstile) = slots::try_turnstile(&cfg.dir, Lane::Light)? {
            loop {
                if let Some(slot) = slots::try_acquire_in(&cfg.dir, range.clone())? {
                    // RAM tokens not free: the slot was released in `finish_grant`; wait on.
                    if let Some(grant) = finish_grant(cfg, vec![slot], Lane::Light)? {
                        drop(turnstile);
                        return Ok(grant);
                    }
                }
                wait.pause(None)?;
            }
        }
        wait.pause(None)?;
    }
}

/// Kernel 1-minute load average (runnable tasks, a coarse stand-in for busy cores), `None`
/// when the platform does not report it. Never waits.
fn loadavg1() -> Option<f64> {
    let mut avg = [0.0_f64; 3];
    // SAFETY: `avg` is a valid, writable buffer of 3 doubles and we pass 1 as the count, so
    // getloadavg writes at most one element and touches no other memory of this process.
    // ubs:ignore - FFI call to getloadavg with a valid buffer and count 1; no safe wrapper exists in libc.
    let n = unsafe { libc::getloadavg(avg.as_mut_ptr(), 1) };
    let first = avg.first().copied()?;
    (n >= 1 && first.is_finite()).then_some(first)
}

fn acquire_heavy(cfg: &Config) -> Result<Grant, AcquireError> {
    let range = slots::slot_range(cfg.ncpu, Lane::Heavy);
    let mut wait = Wait::new(cfg);
    loop {
        let Some(turnstile) = slots::try_turnstile(&cfg.dir, Lane::Heavy)? else {
            wait.pause(None)?;
            continue;
        };
        // Turnstile holder: admit one thread per decision, re-measuring every tick.
        loop {
            let totals = slots::read_totals(&cfg.dir, cfg.ncpu)?;
            if totals.held.total == 0 {
                // (A light job may take a slot between this read and the acquire below: the
                // progress rule has already admitted one job, the heavy slot partition and the
                // ceiling still bound the heavy lane, and the slow path has the same gap
                // between `admit_heavy` and `try_acquire_in`.)
                // Nothing is held (T = 0): the progress rule of `admission::admit_heavy` admits
                // one job whatever the load, so the load reading cannot change the decision.
                // WHY no synchronous sample here: `load::measure(.., true)` sleeps 252 ms to
                // take a second sample when no stored one is 250 ms-5 s old, and every isolated
                // agent command (no tldr command in the last 5 s) paid that for nothing (E17,
                // TRDD-H5A8IN11). Take the slot at once and only leave a fresh sample behind
                // (`measure(.., false)` never waits) so the next caller and the job's back-off
                // ticks have a baseline.
                if let Some(first) = slots::try_acquire_in(&cfg.dir, range.clone())? {
                    let load = load::measure(&cfg.dir, false)?;
                    let mut taken = vec![first];
                    // Extra slots of the grant still need a load reading. With a baseline use
                    // it (aggregate and per-core rules, as in the slow path). With none, do
                    // not sleep for one: estimate the busy cores from the kernel 1-minute load
                    // average instead (E = max(0, loadavg1 - R) in the same `admit_heavy`
                    // checks), so an isolated command is not forced to a single thread. That
                    // fallback has no 1 s window, so the per-core free-core check is skipped
                    // (`per_core = None`, only the aggregate rule decides).
                    let (busy, per_core) = match load.busy_cores {
                        Some(busy) => (Some(busy), load.per_core.as_deref()),
                        None => (loadavg1(), None),
                    };
                    if let Some(busy) = busy {
                        let e = admission::external_load(busy, totals.rate);
                        let held = admission::Held { total: 1, heavy: 1 };
                        take_extras(cfg, &range, &mut taken, held, e, per_core)?;
                    }
                    if let Some(grant) = finish_grant(cfg, taken, Lane::Heavy)? {
                        drop(turnstile);
                        return Ok(grant);
                    }
                    // RAM tokens not free: the slots were released in `finish_grant`. Wait one
                    // tick inside the queue deadline (still holding the turnstile) and decide
                    // again from a fresh read of the slot totals.
                    wait.pause(Some(ADMISSION_TICK))?;
                    continue;
                }
            }
            let load = load::measure(&cfg.dir, true)?;
            // Read again: the 252 ms sample wait may have changed who holds slots.
            let totals = slots::read_totals(&cfg.dir, cfg.ncpu)?;
            let e = admission::external_load(load.busy_cores.unwrap_or(0.0), totals.rate);
            let per_core = load.per_core.as_deref();
            let held = totals.held;
            if admission::admit_heavy(cfg.ncpu, e, held, per_core).is_admit() {
                if let Some(first) = slots::try_acquire_in(&cfg.dir, range.clone())? {
                    let mut taken = vec![first];
                    let held = admission::Held {
                        total: held.total + 1,
                        heavy: held.heavy + 1,
                    };
                    take_extras(cfg, &range, &mut taken, held, e, per_core)?;
                    // RAM tokens not free: the slots were released in `finish_grant`; the
                    // pause below is the wait inside the same queue deadline.
                    if let Some(grant) = finish_grant(cfg, taken, Lane::Heavy)? {
                        drop(turnstile);
                        return Ok(grant);
                    }
                }
            }
            wait.pause(Some(ADMISSION_TICK))?;
        }
    }
}

/// Take up to `max_threads_per_job - 1` more heavy slots while the admission rules keep
/// admitting; `held` already counts the slots in `taken`.
fn take_extras(
    cfg: &Config,
    range: &std::ops::Range<usize>,
    taken: &mut Vec<SlotGuard>,
    mut held: admission::Held,
    e: f64,
    per_core: Option<&[f64]>,
) -> Result<(), AcquireError> {
    while taken.len() < cfg.max_threads_per_job
        && admission::admit_heavy(cfg.ncpu, e, held, per_core).is_admit()
    {
        match slots::try_acquire_in(&cfg.dir, range.clone())? {
            Some(more) => {
                taken.push(more);
                held.total += 1;
                held.heavy += 1;
            }
            None => break,
        }
    }
    Ok(())
}

/// CPU time (user + system, seconds) used so far by process `pid`, `None` when unknown.
#[cfg(target_os = "macos")]
// libc marks the mach timebase API deprecated in favour of the mach2 crate; a new crate for
// one call is not worth it (no new dependency), so the deprecation is allowed here.
#[allow(deprecated)]
pub fn child_cpu_secs(pid: u32) -> Option<f64> {
    use std::sync::OnceLock;
    static TIMEBASE: OnceLock<(u64, u64)> = OnceLock::new();
    let (numer, denom) = *TIMEBASE.get_or_init(|| {
        let mut tb = libc::mach_timebase_info_data_t { numer: 0, denom: 0 };
        // SAFETY: tb is a valid, writable mach_timebase_info_data_t for the call.
        let rc = unsafe { libc::mach_timebase_info(&mut tb) };
        if rc == 0 && tb.denom != 0 {
            (u64::from(tb.numer), u64::from(tb.denom))
        } else {
            (1, 1)
        }
    });
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
    // SAFETY: info is a zeroed buffer of the size RUSAGE_INFO_V2 expects; proc_pid_rusage
    // writes at most that many bytes and reads nothing from it.
    let rc = unsafe {
        libc::proc_pid_rusage(
            i32::try_from(pid).ok()?,
            libc::RUSAGE_INFO_V2,
            info.as_mut_ptr() as *mut libc::rusage_info_t,
        )
    };
    if rc != 0 {
        return None;
    }
    // SAFETY: proc_pid_rusage returned 0, so it filled the struct (and zeroed is valid).
    // ubs:ignore - the MaybeUninit was created zeroed (all-zero is valid for the integer-only rusage_info_v2) and proc_pid_rusage returned 0, so every byte is initialised.
    let info = unsafe { info.assume_init() };
    let ticks = info.ri_user_time.saturating_add(info.ri_system_time);
    Some(ticks as f64 * numer as f64 / denom as f64 / 1e9)
}

/// CPU time (user + system, seconds) used so far by process `pid`, `None` when unknown.
#[cfg(target_os = "linux")]
pub fn child_cpu_secs(pid: u32) -> Option<f64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name may hold spaces and parentheses: fields start after the last paren.
    let rest = &stat[stat.rfind(")")? + 1..];
    let mut fields = rest.split_whitespace();
    let utime: u64 = fields.nth(11)?.parse().ok()?;
    let stime: u64 = fields.next()?.parse().ok()?;
    // SAFETY: sysconf takes an integer name and touches no memory of this process.
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if hz <= 0 {
        return None;
    }
    Some((utime + stime) as f64 / hz as f64)
}

/// CPU time of a process: not available on this platform.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn child_cpu_secs(_pid: u32) -> Option<f64> {
    None
}

/// Env var that carries the number of the inherited slot descriptor to the job.
pub const ENV_SLOT_FD: &str = "TLDR_GOVERNOR_SLOT_FD";

/// Dup the locked descriptor of the first slot of `grant` (close-on-exec, opened in the job only by
/// `inherit_in_child`; the job and its descendants inherit it, locked) and name it in [`ENV_SLOT_FD`]. The returned fd is
/// this process own copy: drop it when the run ends. The flock lives as long as any copy is open.
fn pass_slot_fd(grant: &Grant, cmd: &mut Command) -> io::Result<OwnedFd> {
    // F_DUPFD_CLOEXEC: the copy is close-on-exec from the moment it exists. A plain dup would
    // be inheritable until the spawn, so a child that ANOTHER thread of this process spawns in
    // that window would inherit it and keep this slot locked after this job ended (concurrent
    // runs in one server). `inherit_in_child` clears the flag in the one child that must have
    // it. The minimum 3 keeps the number above the standard streams, as the job side requires.
    // SAFETY: fcntl F_DUPFD_CLOEXEC reads no memory; the descriptor belongs to a slot guard
    // that outlives the call.
    let fd = unsafe { libc::fcntl(grant.slots()[0].raw_fd(), libc::F_DUPFD_CLOEXEC, 3) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is a fresh descriptor that nothing else owns.
    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
    cmd.env(ENV_SLOT_FD, fd.to_string());
    Ok(owned)
}

/// Clear close-on-exec on `fds` in the forked child only, right before it execs. The numbers
/// stay valid in the child, so the env vars that name them need no change.
fn inherit_in_child(cmd: &mut Command, fds: [i32; 2]) {
    // SAFETY: the closure runs in the child between fork and exec, where only async-signal-safe
    // calls are allowed: it makes fcntl calls on integers captured by value, allocates nothing
    // (`last_os_error` wraps errno without a heap allocation) and touches no lock.
    unsafe {
        cmd.pre_exec(move || {
            for fd in fds {
                let flags = libc::fcntl(fd, libc::F_GETFD);
                if flags < 0 || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
}

/// Env var that carries the number of the barrier pipe (read end) to the job.
pub const ENV_BARRIER_FD: &str = "TLDR_GOVERNOR_BARRIER_FD";

/// Create the barrier pipe: the read end is inherited by the job (named in [`ENV_BARRIER_FD`]),
/// the write end stays here with close-on-exec set. Returns `(read, write)`.
fn make_barrier(cmd: &mut Command) -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0i32; 2];
    // SAFETY: pipe writes two descriptors into the array, which has room for two.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both descriptors are fresh and owned by nothing else.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    // Both ends close-on-exec: `inherit_in_child` opens the read end in the one job that needs
    // it. (macOS has no pipe2, so a child spawned by another thread between pipe and fcntl can
    // still copy an end; that is harmless: the byte is written before the write end closes.)
    slots::set_cloexec(fds[0], true)?;
    slots::set_cloexec(fds[1], true)?;
    cmd.env(ENV_BARRIER_FD, fds[0].to_string());
    Ok((read, write))
}

/// Job side of the barrier: block until the supervisor has written the process group into the
/// slot records (one byte, or EOF), then close the pipe and drop the env var so that no
/// descendant sees a stale descriptor number. A no-op when the env var is absent.
pub fn wait_for_supervisor() {
    let Some(fd) = std::env::var(ENV_BARRIER_FD)
        .ok()
        .and_then(|v| v.trim().parse::<i32>().ok())
    else {
        return;
    };
    std::env::remove_var(ENV_BARRIER_FD);
    // A hand-set variable must never make tldr read from or close stdin or an unrelated
    // descriptor: only a pipe above the standard streams is the barrier.
    // SAFETY: stat is plain integers, so all-zero is valid; fstat writes it and a bad
    // descriptor makes the call fail.
    // ubs:ignore - libc::stat is a plain C struct of integers, so all-zero is a valid value; fstat fills it right after.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: st is a valid, writable stat for the call.
    let ok = fd >= 3
        && unsafe { libc::fstat(fd, &mut st) } == 0
        && (st.st_mode & libc::S_IFMT) == libc::S_IFIFO;
    if !ok {
        return;
    }
    let mut byte = [0u8; 1];
    loop {
        // SAFETY: read writes at most one byte into `byte`; a bad descriptor makes it fail.
        let n = unsafe { libc::read(fd, byte.as_mut_ptr().cast(), 1) };
        if n >= 0 || io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            break;
        }
    }
    // SAFETY: `fd` was just checked to be an open pipe above the standard streams.
    unsafe { libc::close(fd) };
}

/// Slot descriptor named by [`ENV_SLOT_FD`], when it parses.
fn env_slot_fd() -> Option<i32> {
    std::env::var(ENV_SLOT_FD).ok()?.trim().parse::<i32>().ok()
}

/// Nested spawn: give a `tldr` child that THIS process starts itself the grant it inherited.
/// `adopt_grant` set close-on-exec on the slot descriptor so that no other program reaches it;
/// here a dup of it (dup clears the flag) is passed to the one nested `tldr` and named in
/// [`ENV_SLOT_FD`] of `cmd`. Returns the dup, which the caller drops right after the spawn
/// (`None` when this process is not inside a grant). Without this a nested `tldr` would queue
/// for a slot that its own parent holds.
pub fn pass_inherited_grant(cmd: &mut Command) -> io::Result<Option<OwnedFd>> {
    let Some(fd) = env_slot_fd() else {
        return Ok(None);
    };
    // SAFETY: dup reads no memory; a bad descriptor makes it return -1.
    let dup = unsafe { libc::dup(fd) };
    if dup < 0 {
        return Ok(None);
    }
    // SAFETY: `dup` is a fresh descriptor that nothing else owns.
    let owned = unsafe { OwnedFd::from_raw_fd(dup) };
    cmd.env(ENV_SLOT_FD, dup.to_string());
    Ok(Some(owned))
}

/// The grant rule. A process counts as INSIDE a grant (it is the `__job` child of a supervisor,
/// or a `tldr` that descends from it) only if ALL of these hold, checked in this order:
///
/// 1. [`ENV_SLOT_FD`] names a descriptor that is open here and is the same file (device and
///    inode) as one of the slot files of `dir`;
/// 2. the process group id recorded in that slot file (read through the descriptor, nothing
///    locked) equals `getpgrp()`: the supervisor writes the group id of its job into the slot
///    records before it releases the job (the barrier), so only a member of that group matches;
/// 3. `flock(LOCK_EX|LOCK_NB)` on that very descriptor succeeds: on the open file description
///    that the supervisor passed down the lock is already held, so the call changes nothing.
///
/// The lock is taken only after step 2 and is never released here (LOCK_UN on an inherited
/// descriptor would free the supervisor slot while its job still runs). When any step fails the
/// descriptor is ignored and the caller goes through the normal supervised front: a hand-run
/// process, a hand-made descriptor (even on a free slot), a descendant that left the process
/// group, and a process that closed the descriptor all queue like any caller.
pub fn in_grant(dir: &Path) -> bool {
    let Some(fd) = env_slot_fd() else {
        return false;
    };
    if !slots::fd_is_slot_file(dir, fd) {
        return false;
    }
    // SAFETY: getpgrp takes no arguments and touches no memory.
    let pgrp = unsafe { libc::getpgrp() };
    let recorded = slots::read_pgid_from_fd(fd);
    recorded != 0 && i64::from(recorded) == i64::from(pgrp) && slots::try_flock_fd(fd)
}

/// [`in_grant`], and when it holds, set close-on-exec on the slot descriptor at once so that
/// no program this process starts (a linter, `git`, a shell) inherits the slot and keeps it
/// locked after the job ends. A nested `tldr` gets its own dup through
/// [`pass_inherited_grant`].
pub fn adopt_grant(dir: &Path) -> bool {
    if !in_grant(dir) {
        return false;
    }
    if let Some(fd) = env_slot_fd() {
        let _ = slots::set_cloexec(fd, true);
    }
    true
}

/// What a supervised job did.
#[derive(Debug)]
pub struct RunReport {
    pub outcome: Outcome,
    pub lane: Lane,
    pub threads: usize,
    /// User and system CPU seconds of this job alone (the `wait4` usage of its direct child).
    pub user_secs: f64,
    pub sys_secs: f64,
    /// Duty at the end of the run.
    pub final_duty: f64,
    /// Set when the footprint watchdog killed the job (it stayed over its RAM reservation for
    /// `ram::WATCH_GRACE`); always `None` for a grant without RAM tokens. When set,
    /// `outcome.code` is [`EXIT_MEMORY`] (76), not the 137 of the SIGKILL.
    pub memory_kill: Option<MemoryKill>,
}

/// Figures of a job the footprint watchdog killed, for the exit-76 message (TRDD-AP4YKG3G).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryKill {
    /// Footprint of the job at its last sample before the kill.
    pub used_bytes: u64,
    /// Bytes the grant reserved (its RAM tokens times `ram::TOKEN_BYTES`).
    pub reserved_bytes: u64,
    /// The RAM cap the tokens are cut from (`Config::ram_total_tokens` times the token size).
    pub cap_bytes: u64,
}

/// Run `cmd` as the duty-cycled child of this process while `grant` is held. Every 500 ms
/// the supervisor publishes the child CPU rate and duty in the slot files and, in the
/// heavy lane, re-measures the load and adjusts the duty by the back-off rules. The light
/// lane keeps its duty fixed at 0.5 and leaves a load sample behind when it finishes.
/// Installs the process-wide SIGINT handler (a Ctrl-C is forwarded to the job); a caller that
/// must not touch signal dispositions uses [`run_cancellable`].
pub fn run(cfg: &Config, grant: &Grant, cmd: &mut Command) -> io::Result<RunReport> {
    supervisor::install_sigint_handler()?;
    run_cancellable(cfg, grant, cmd, &supervisor::SIGINT_SEEN)
}

/// [`run`] without the process-wide SIGINT handler: the job is interrupted (SIGINT forwarded
/// to its process group, as Ctrl-C does for `run`) when `cancel` turns true. For a server that
/// owns its signal handling and runs several jobs at once, one flag per request. Pass a fresh
/// `Command` per call: the `pre_exec` closure it adds stays on the `Command`, with this run
/// bakes in this run descriptor numbers and a second run would reuse them.
pub fn run_cancellable(
    cfg: &Config,
    grant: &Grant,
    cmd: &mut Command,
    cancel: &AtomicBool,
) -> io::Result<RunReport> {
    let duty = Duty::new(admission::DUTY_MAX);
    let publish = |rate: f64, duty: f64| {
        for (i, slot) in grant.slots().iter().enumerate() {
            let _ = slot.set_state(if i == 0 { rate } else { 0.0 }, duty);
        }
    };
    // The job inherits a dup of the locked slot descriptor: holding it is its proof of being
    // inside this grant (see `in_grant`). Closed in this process when the run ends.
    let slot_fd = pass_slot_fd(grant, cmd)?;
    publish(0.0, duty.get());
    let heavy = grant.lane == Lane::Heavy;
    let mut prev = (0.0f64, Instant::now());
    // Footprint watchdog (TRDD-AP4YKG3G M1 slice 2b): on only when the grant holds RAM tokens,
    // which no production config does yet (`ram_tokens_per_job` stays 0); off, the tick
    // interval and the tick body are exactly as before. On, the supervisor ticks every
    // `ram::WATCH_INTERVAL` (100 ms) for the watchdog, while the CPU-rate publish and the
    // back-off below still run only every `supervisor::TICK` (they measure the load, which costs).
    let mut mem = ram::MemWatch::new(grant.ram_tokens());
    let tick_every = if mem.is_some() {
        ram::WATCH_INTERVAL
    } else {
        supervisor::TICK
    };
    let mut last_cpu_tick = Instant::now();
    let mut on_tick = |pid: u32| {
        let now = Instant::now();
        if let Some(w) = mem.as_mut() {
            let _ = w.sample(pid, now);
            if now.duration_since(last_cpu_tick) < supervisor::TICK {
                return;
            }
            last_cpu_tick = now;
        }
        let mut rate = None;
        if let Some(cpu) = child_cpu_secs(pid) {
            let dt = now.duration_since(prev.1).as_secs_f64();
            if dt > 0.0 {
                rate = Some(((cpu - prev.0) / dt).max(0.0));
            }
            prev = (cpu, now);
        }
        publish(rate.unwrap_or(0.0), duty.get());
        if heavy {
            adjust(cfg, &duty);
        }
    };
    // Barrier: the job (a tldr in `__job` mode) blocks on the read end of this pipe until the
    // slot records carry its process group id, which is only known after the spawn. The write
    // end is closed after the one byte, so an error cannot leave the job blocked.
    let (barrier_read, barrier_write) = make_barrier(cmd)?;
    // Both descriptors are close-on-exec here; only the job this call spawns gets them open.
    inherit_in_child(cmd, [slot_fd.as_raw_fd(), barrier_read.as_raw_fd()]);
    let _keep_barrier_read = barrier_read;
    // Test-only hook: lets a test stop this thread between the creation of the descriptors the
    // job inherits and the spawn (see overlapping_runs_do_not_leak_slot_fds).
    #[cfg(test)]
    tests::before_spawn();
    let mut barrier_write = Some(barrier_write);
    let mut on_spawn = |pid: u32| {
        for slot in grant.slots() {
            slot.set_pgid(pid);
        }
        publish(0.0, duty.get());
        if let Some(w) = barrier_write.take() {
            let _ = std::fs::File::from(w).write_all(&[1]);
        }
    };
    let mut outcome = supervisor::supervise_with_spawn(
        cmd,
        supervisor::PERIOD,
        &duty,
        cancel,
        tick_every,
        &mut on_tick,
        &mut on_spawn,
    )?;
    if !heavy {
        let _ = load::record_sample(&cfg.dir);
    }
    // A watchdog kill (TRDD-AP4YKG3G): the job died of SIGKILL, so the supervisor reported
    // 137; the outcome carries EXIT_MEMORY (76) instead, so every reader of `outcome.code`
    // (CLI front, MCP, both `end` trace lines) shows the memory exit. Also when the job ended
    // by itself as the kill landed (code 0): its output is not trusted either. `signaled` is
    // left as the supervisor reported it.
    let memory_kill = mem
        .filter(|w| w.killed.load(Ordering::SeqCst))
        .map(|w| MemoryKill {
            used_bytes: w.used_bytes,
            reserved_bytes: w.reserved_bytes,
            cap_bytes: u64::try_from(cfg.ram_total_tokens)
                .unwrap_or(u64::MAX)
                .saturating_mul(ram::TOKEN_BYTES),
        });
    if memory_kill.is_some() {
        outcome.code = EXIT_MEMORY;
    }
    Ok(RunReport {
        user_secs: outcome.user_secs,
        sys_secs: outcome.sys_secs,
        outcome,
        lane: grant.lane,
        threads: grant.threads(),
        final_duty: duty.get(),
        memory_kill,
    })
}

/// One back-off decision: re-measure, then apply `adjust_duty` with `E` and `R`.
fn adjust(cfg: &Config, duty: &Duty) {
    let Ok(load) = load::measure(&cfg.dir, false) else {
        return;
    };
    let Some(busy) = load.busy_cores else {
        return;
    };
    let Ok(totals) = slots::read_totals(&cfg.dir, cfg.ncpu) else {
        return;
    };
    let e = admission::external_load(busy, totals.rate);
    duty.set(admission::adjust_duty(cfg.ncpu, e, totals.rate, duty.get()));
}

/// One slot holder in a [`Status`].
#[derive(Debug, Clone)]
pub struct HolderStatus {
    pub lane: Lane,
    pub holder: Holder,
}

/// Snapshot printed by `tldr governor status`.
#[derive(Debug, Clone)]
pub struct Status {
    pub ncpu: usize,
    pub ceiling: usize,
    pub light_slots: usize,
    pub heavy_slots: usize,
    pub holders: Vec<HolderStatus>,
    pub queued: usize,
    /// Threads held by tldr jobs (`T`).
    pub threads_held: usize,
    /// tldr CPU rate in cores (`R`).
    pub tldr_load: f64,
    /// Aggregate busy cores over the window, `None` without a baseline.
    pub busy_cores: Option<f64>,
    /// External load in cores (`E`), `None` without a baseline.
    pub external_load: Option<f64>,
    /// Cores below 45% busy over 1 s, `None` without a 1 s window.
    pub free_cores: Option<usize>,
}

/// Read the machine and the slot files (takes one synchronous load sample when none is
/// stored, so it can wait about 250 ms).
pub fn status(cfg: &Config) -> io::Result<Status> {
    let totals = slots::read_totals(&cfg.dir, cfg.ncpu)?;
    let load = load::measure(&cfg.dir, true)?;
    let light = admission::light_slots(cfg.ncpu);
    Ok(Status {
        ncpu: cfg.ncpu,
        ceiling: admission::ceiling(cfg.ncpu),
        light_slots: light,
        heavy_slots: admission::heavy_ceiling(cfg.ncpu),
        holders: totals
            .holders
            .iter()
            .map(|h| HolderStatus {
                lane: if h.index < light {
                    Lane::Light
                } else {
                    Lane::Heavy
                },
                holder: h.clone(),
            })
            .collect(),
        queued: queued(&cfg.dir),
        threads_held: totals.held.total,
        tldr_load: totals.rate,
        busy_cores: load.busy_cores,
        external_load: load
            .busy_cores
            .map(|b| admission::external_load(b, totals.rate)),
        free_cores: load
            .per_core
            .as_deref()
            .map(|pc| admission::free_cores(pc, admission::FREE_CORE_BUSY_BELOW)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{serial, temp_dir};

    const NCPU: usize = 14;

    fn config(dir: &Path, timeout_ms: u64, threads: usize) -> Config {
        Config {
            dir: dir.to_path_buf(),
            ncpu: NCPU,
            max_threads_per_job: threads,
            queue_timeout: Duration::from_millis(timeout_ms),
            ram_tokens_per_job: 0,
            ram_total_tokens: 0,
        }
    }

    #[test]
    fn waiters_are_counted_and_dead_ones_removed() {
        // (temp_dir below holds the serial lock)
        let dir = temp_dir("gate-waiters");
        assert_eq!(queued(&dir), 0);
        let w = register_waiter(&dir).unwrap();
        assert_eq!(queued(&dir), 1);
        drop(w);
        assert_eq!(queued(&dir), 0);
        // A file left by a dead waiter has no flock: it is not counted and is removed.
        let stale = dir.join("wait-99999.lock");
        std::fs::write(&stale, "").unwrap();
        assert_eq!(queued(&dir), 0);
        assert!(!stale.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn light_lane_grants_two_slots_then_times_out_with_the_queue_length() {
        // (temp_dir below holds the serial lock)
        let dir = temp_dir("gate-light");
        let cfg = config(&dir, 300, 4);
        let a = acquire(&cfg, Lane::Light).unwrap();
        let b = acquire(&cfg, Lane::Light).unwrap();
        assert_eq!((a.threads(), b.threads()), (1, 1));
        assert_eq!((a.lane, b.lane), (Lane::Light, Lane::Light));
        let mut idx = vec![a.slots()[0].index(), b.slots()[0].index()];
        idx.sort_unstable();
        assert_eq!(idx, vec![0, 1]);
        let started = Instant::now();
        match acquire(&cfg, Lane::Light) {
            Err(AcquireError::Timeout { queued }) => assert_eq!(queued, 1),
            other => panic!("expected a timeout, got {other:?}"),
        }
        assert!(started.elapsed() >= Duration::from_millis(300));
        // The timed-out waiter deregistered itself.
        assert_eq!(queued(&dir), 0);
        drop((a, b));
        assert!(acquire(&cfg, Lane::Light).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn heavy_lane_takes_heavy_slots_and_frees_them_on_drop() {
        // (temp_dir below holds the serial lock)
        let dir = temp_dir("gate-heavy");
        let cfg = config(&dir, 5000, 1);
        let g = acquire(&cfg, Lane::Heavy).unwrap();
        assert_eq!(g.threads(), 1);
        assert!(g.slots()[0].index() >= admission::light_slots(NCPU));
        let totals = slots::read_totals(&dir, NCPU).unwrap();
        assert_eq!(totals.held.total, 1);
        assert_eq!(totals.held.heavy, 1);
        drop(g);
        assert_eq!(slots::read_totals(&dir, NCPU).unwrap().held.total, 0);
        // More threads per job: never more than asked, never more than the heavy slots.
        let wide = acquire(&config(&dir, 5000, 4), Lane::Heavy).unwrap();
        assert!(wide.threads() >= 1 && wide.threads() <= 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn heavy_lane_times_out_when_every_heavy_slot_is_held() {
        // (temp_dir below holds the serial lock)
        let dir = temp_dir("gate-heavy-full");
        let held: Vec<_> = slots::slot_range(NCPU, Lane::Heavy)
            .map(|i| slots::try_acquire_slot(&dir, i).unwrap().unwrap())
            .collect();
        let cfg = config(&dir, 400, 1);
        assert!(matches!(
            acquire(&cfg, Lane::Heavy),
            Err(AcquireError::Timeout { .. })
        ));
        // The light lane is independent of a full heavy lane.
        assert!(acquire(&cfg, Lane::Light).is_ok());
        drop(held);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// TRDD-AP4YKG3G M1 slice 1: a job reserves its RAM tokens with its slots, all or nothing;
    /// a job that finds them taken waits holding no slot and times out with the busy error.
    #[test]
    fn ram_tokens_are_reserved_with_the_slots_and_block_a_second_job() {
        // (temp_dir below holds the serial lock)
        let dir = temp_dir("gate-ram-tokens");
        let cfg = Config {
            ram_total_tokens: 2,
            ram_tokens_per_job: 2,
            ..config(&dir, 400, 1)
        };
        // Light lane: 2 light slots and no load check, so the second job always finds a free
        // slot and only the RAM tokens can make it wait.
        let first = acquire(&cfg, Lane::Light).unwrap();
        assert_eq!(ram::tokens_held(&dir, 2).unwrap(), 2);
        let started = Instant::now();
        match acquire(&cfg, Lane::Light) {
            Err(AcquireError::Timeout { .. }) => {}
            other => panic!("expected a timeout, got {other:?}"),
        }
        assert!(started.elapsed() >= Duration::from_millis(400));
        // The failed attempt released its slot and its waiter file.
        assert_eq!(slots::read_totals(&dir, NCPU).unwrap().held.total, 1);
        assert_eq!(queued(&dir), 0);
        drop(first);
        assert_eq!(ram::tokens_held(&dir, 2).unwrap(), 0);
        let second = acquire(&cfg, Lane::Light).unwrap();
        assert_eq!(ram::tokens_held(&dir, 2).unwrap(), 2);
        drop(second);
        // Heavy lane, nothing held (T = 0 path): tokens taken outside any grant make it time
        // out without keeping a slot, and it succeeds once they are free.
        let outside = ram::try_acquire_tokens(&dir, 2, 2).unwrap().unwrap();
        assert!(matches!(
            acquire(&cfg, Lane::Heavy),
            Err(AcquireError::Timeout { .. })
        ));
        assert_eq!(slots::read_totals(&dir, NCPU).unwrap().held.total, 0);
        drop(outside);
        let heavy = acquire(&cfg, Lane::Heavy).unwrap();
        assert_eq!(heavy.ram_tokens(), 2);
        assert_eq!(ram::tokens_held(&dir, 2).unwrap(), 2);
        drop(heavy);
        assert_eq!(ram::tokens_held(&dir, 2).unwrap(), 0);
        // A reservation larger than the whole budget fails at once, holding no slot, instead
        // of waiting out the queue timeout.
        let oversized = Config {
            ram_total_tokens: 1,
            ..cfg.clone()
        };
        let started = Instant::now();
        assert!(matches!(
            acquire(&oversized, Lane::Light),
            Err(AcquireError::Io(ref e)) if e.kind() == io::ErrorKind::InvalidInput
        ));
        assert!(started.elapsed() < Duration::from_millis(400));
        assert_eq!(slots::read_totals(&dir, NCPU).unwrap().held.total, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With `ram_tokens_per_job == 0` (the default) the gate grants as before and never
    /// touches a RAM token file.
    #[test]
    fn ram_tokens_off_by_default_reserve_nothing() {
        // (temp_dir below holds the serial lock)
        let dir = temp_dir("gate-ram-off");
        let cfg = config(&dir, 5000, 1);
        assert_eq!(cfg.ram_tokens_per_job, 0);
        // Heavy first, with nothing held (T = 0, no load check), then light (no load check).
        let heavy = acquire(&cfg, Lane::Heavy).unwrap();
        let light = acquire(&cfg, Lane::Light).unwrap();
        assert_eq!(heavy.threads(), 1);
        assert_eq!(light.threads(), 1);
        assert_eq!(ram::tokens_held(&dir, 64).unwrap(), 0);
        let token_files = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("ram-"))
            .count();
        assert_eq!(token_files, 0);
        drop((heavy, light));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// E17 / TRDD-H5A8IN11: with nothing held the progress rule admits whatever the load, so
    /// admission must not sleep 252 ms for a synchronous load sample.
    #[test]
    fn isolated_heavy_acquire_does_not_wait_for_a_load_sample() {
        // (temp_dir below holds the serial lock)
        let dir = temp_dir("gate-isolated-fast");
        // threads = 4 and no baseline yet: the extras come from the load average, not a wait.
        let cfg = config(&dir, 5000, 4);
        let started = Instant::now();
        let grant = acquire(&cfg, Lane::Heavy).unwrap();
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_millis(100),
            "isolated heavy acquire took {elapsed:?}"
        );
        // How many extras depends on the machine load; the count is not asserted exactly.
        assert!(grant.threads() >= 1 && grant.threads() <= 4);
        drop(grant);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// No baseline and nothing held: extra slots are decided from the kernel load average
    /// (no 252 ms wait), so the grant is not forced to a single thread. The count depends on
    /// the machine load, so only the bounds and the absence of a wait are asserted; the
    /// load average itself must be readable on a supported platform.
    #[test]
    fn isolated_acquire_without_baseline_uses_the_load_average_for_extras() {
        // (temp_dir below holds the serial lock)
        let la = loadavg1().expect("getloadavg is available on macOS and Linux");
        assert!(la >= 0.0);
        let dir = temp_dir("gate-isolated-loadavg");
        assert!(load::read_snap(&dir).is_empty());
        let cfg = config(&dir, 5000, 4);
        let started = Instant::now();
        let grant = acquire(&cfg, Lane::Heavy).unwrap();
        assert!(started.elapsed() < Duration::from_millis(100));
        assert!(grant.threads() >= 1 && grant.threads() <= 4);
        assert_eq!(
            slots::read_totals(&dir, NCPU).unwrap().held.total,
            grant.threads()
        );
        drop(grant);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With a slot held (T > 0) and no baseline the synchronous sample still runs. Evidence:
    /// the stored ring then holds two samples taken at least 250 ms apart (the fresh one and
    /// the one after the settling wait); the T = 0 fast path stores one only. Holds whether
    /// the acquire is admitted or times out, and does not depend on machine load.
    #[test]
    fn heavy_acquire_with_a_slot_held_still_measures() {
        // (temp_dir below holds the serial lock)
        let dir = temp_dir("gate-held-measures");
        let first = slots::try_acquire_in(&dir, slots::slot_range(NCPU, Lane::Heavy))
            .unwrap()
            .unwrap();
        assert!(load::read_snap(&dir).is_empty());
        let cfg = config(&dir, 700, 1);
        let _ = acquire(&cfg, Lane::Heavy);
        let ring = load::read_snap(&dir);
        assert!(
            ring.len() >= 2,
            "no synchronous sample: {} stored",
            ring.len()
        );
        // Order-independent: newest minus oldest stored sample (no indexing, no underflow).
        let newest = ring.iter().map(|s| s.t_ns).max().unwrap_or(0);
        let oldest = ring.iter().map(|s| s.t_ns).min().unwrap_or(0);
        assert!(
            newest.saturating_sub(oldest) >= 250_000_000,
            "samples closer than the 250 ms settling time"
        );
        drop(first);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The fast path still leaves a sample for the next caller and the job's back-off ticks.
    #[test]
    fn isolated_acquire_leaves_a_sample() {
        // (temp_dir below holds the serial lock)
        let dir = temp_dir("gate-isolated-sample");
        assert!(load::read_snap(&dir).is_empty());
        let grant = acquire(&config(&dir, 5000, 1), Lane::Heavy).unwrap();
        assert!(!load::read_snap(&dir).is_empty());
        drop(grant);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Pins the extras policy of the T = 0 fast path: with the estimated external load at 0
    /// `take_extras` grants up to `max_threads_per_job`; with a saturated machine it adds none.
    #[test]
    fn extras_follow_the_estimated_load() {
        // (temp_dir below holds the serial lock)
        let dir = temp_dir("gate-extras");
        let cfg = config(&dir, 5000, 4);
        let range = slots::slot_range(NCPU, Lane::Heavy);
        let held = admission::Held { total: 1, heavy: 1 };
        for (e, want) in [(0.0, 4), (100.0, 1)] {
            let mut taken = vec![slots::try_acquire_in(&dir, range.clone()).unwrap().unwrap()];
            take_extras(&cfg, &range, &mut taken, held, e, None).unwrap();
            assert_eq!(taken.len(), want, "e = {e}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_returns_stdout_publishes_state_and_reports_cpu() {
        // (temp_dir below holds the serial lock)
        let dir = temp_dir("gate-run");
        let cfg = config(&dir, 5000, 1);
        let grant = acquire(&cfg, Lane::Light).unwrap();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "echo hi; sleep 0.7; echo done"]);
        let report = run(&cfg, &grant, &mut cmd).unwrap();
        assert_eq!(report.outcome.code, 0);
        assert!(!report.outcome.signaled);
        assert_eq!(report.outcome.stdout, b"hi\ndone\n");
        assert_eq!((report.lane, report.threads), (Lane::Light, 1));
        assert!((report.final_duty - admission::DUTY_MAX).abs() < 1e-9);
        // The slot record carries the duty the supervisor published.
        let totals = slots::read_totals(&dir, NCPU).unwrap();
        assert_eq!(totals.holders.len(), 1);
        assert!((totals.holders[0].duty - 0.5).abs() < 1e-9);
        // A light job leaves a load sample behind for the next caller.
        assert!(!load::read_snap(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn child_cpu_time_of_a_busy_process_grows() {
        let _s = serial();
        let me = std::process::id();
        let before = child_cpu_secs(me).expect("cpu time of self");
        // Spin until the CPU time itself has grown, not for a fixed wall time: on a loaded host
        // a 150 ms wall loop can get under 50 ms of CPU (this test failed that way in a full
        // parallel run at load 130 to 190). The wall bound only stops a clock that never moves.
        let t = Instant::now();
        let mut x = 0u64;
        let mut after = before;
        while after - before <= 0.05 && t.elapsed() < Duration::from_secs(30) {
            for _ in 0..1_000_000 {
                x = x.wrapping_add(std::hint::black_box(1));
            }
            after = child_cpu_secs(me).expect("cpu time of self");
        }
        assert!(x > 0);
        assert!(after - before > 0.05, "{before} -> {after}");
    }

    #[test]
    fn barrier_ignores_a_descriptor_that_is_not_a_pipe() {
        let _s = serial();
        use std::os::unix::io::AsRawFd;
        let path = std::env::temp_dir().join(format!("tldr-gate-barrier-{}", std::process::id()));
        let file = File::create(&path).unwrap();
        let fd = file.as_raw_fd();
        std::env::set_var(ENV_BARRIER_FD, fd.to_string());
        let t = Instant::now();
        wait_for_supervisor();
        assert!(t.elapsed() < Duration::from_secs(2));
        assert!(std::env::var(ENV_BARRIER_FD).is_err());
        // SAFETY: fcntl F_GETFD reads the descriptor flags and touches no memory.
        assert!(
            unsafe { libc::fcntl(fd, libc::F_GETFD) } >= 0,
            "fd was closed"
        );
        drop(file);
        let _ = std::fs::remove_file(&path);
    }

    thread_local! {
        static BEFORE_SPAWN: std::cell::RefCell<Option<Box<dyn Fn()>>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Called by `run` just before the spawn: runs the hook set by THIS thread, if any.
    pub(super) fn before_spawn() {
        BEFORE_SPAWN.with(|h| {
            if let Some(f) = h.borrow().as_ref() {
                f();
            }
        });
    }

    fn run_job(cfg: &Config, grant: &Grant, cmd: &mut Command) -> io::Result<RunReport> {
        run_cancellable(cfg, grant, cmd, &AtomicBool::new(false))
    }

    fn cpu_secs(r: &RunReport) -> f64 {
        r.user_secs + r.sys_secs
    }

    /// Two waits in one process each get their own waiter file, so both are counted.
    #[test]
    fn concurrent_waiters_in_one_process_are_all_counted() {
        let dir = temp_dir("gate-waiters-two");
        let barrier = std::sync::Barrier::new(3);
        let mut counted = 0;
        std::thread::scope(|s| {
            let handles: Vec<_> = (0..2)
                .map(|_| {
                    s.spawn(|| {
                        let w = register_waiter(&dir).unwrap();
                        barrier.wait();
                        barrier.wait();
                        drop(w);
                    })
                })
                .collect();
            barrier.wait();
            counted = queued(&dir);
            barrier.wait();
            for h in handles {
                h.join().unwrap();
            }
        });
        assert_eq!(counted, 2);
        assert_eq!(queued(&dir), 0);
    }

    /// The CPU of a report is that job alone: RUSAGE_CHILDREN would add the earlier job to it.
    #[test]
    fn per_job_cpu_is_not_cumulative() {
        let dir = temp_dir("gate-cpu");
        let cfg = config(&dir, 5000, 1);
        let grant = acquire(&cfg, Lane::Light).unwrap();
        let mut busy = Command::new("sh");
        busy.args(["-c", "i=0; while [ $i -lt 60000 ]; do i=$((i+1)); done"]);
        let first = cpu_secs(&run_job(&cfg, &grant, &mut busy).unwrap());
        let mut idle = Command::new("sh");
        idle.args(["-c", "exit 0"]);
        let second = cpu_secs(&run_job(&cfg, &grant, &mut idle).unwrap());
        assert!(first > 0.05, "busy job reported {first} s of CPU");
        assert!(
            second < first,
            "second job reported {second} s, first {first} s: the report is cumulative"
        );
    }

    /// Deterministic window: thread B stops after it created the descriptors its job inherits
    /// and before it spawns; meanwhile job A is spawned. A plain dup would let A inherit the slot
    /// descriptor and the barrier pipe of B, and B slot would stay locked while A runs.
    #[test]
    fn overlapping_runs_do_not_leak_slot_fds() {
        let dir = temp_dir("gate-leak");
        let cfg = config(&dir, 5000, 1);
        let grant_a = acquire(&cfg, Lane::Light).unwrap();
        let grant_b = acquire(&cfg, Lane::Light).unwrap();
        let index_b = grant_b.slots()[0].index();
        let marker = dir.join("a-started");
        let (window_tx, window_rx) = std::sync::mpsc::channel::<()>();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let (b_free, a_still_running) = std::thread::scope(|s| {
            let cfg_b = cfg.clone();
            let b = s.spawn(move || {
                BEFORE_SPAWN.with(|h| {
                    *h.borrow_mut() = Some(Box::new(move || {
                        let _ = window_tx.send(());
                        let _ = go_rx.recv_timeout(Duration::from_secs(10));
                    }));
                });
                let mut cmd = Command::new("true");
                let _ = run_job(&cfg_b, &grant_b, &mut cmd);
                drop(grant_b);
            });
            window_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("B reached its spawn window");
            let cfg_a = cfg.clone();
            let marker_a = marker.clone();
            let a = s.spawn(move || {
                let mut cmd = Command::new("sh");
                cmd.args(["-c", "touch \"$0\"; sleep 2"]).arg(&marker_a);
                let _ = run_job(&cfg_a, &grant_a, &mut cmd);
            });
            let until = Instant::now() + Duration::from_secs(5);
            while !marker.exists() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = go_tx.send(());
            b.join().unwrap();
            let free = slots::try_acquire_slot(&dir, index_b).unwrap().is_some();
            (free, !a.is_finished())
        });
        assert!(
            a_still_running,
            "job A ended before the check: the test proves nothing"
        );
        assert!(
            b_free,
            "slot of B is still locked by a descriptor that job A inherited"
        );
    }

    fn sigint_action() -> usize {
        // SAFETY: libc::sigaction is integers, a sigset and an Option<fn>, so all-zero is valid.
        // ubs:ignore - libc::sigaction is integers, a sigset and an Option<fn>, so all-zero is a valid value; sigaction fills it right after.
        let mut old: libc::sigaction = unsafe { std::mem::zeroed() };
        // SAFETY: a null new action only reads the current disposition into `old`.
        unsafe { libc::sigaction(libc::SIGINT, std::ptr::null(), &mut old) };
        old.sa_sigaction
    }

    /// `run` installs the process-wide SIGINT handler, `run_cancellable` must not. Starts from
    /// SIG_DFL so that an earlier test that left the handler installed cannot hide a change.
    #[test]
    fn run_cancellable_does_not_touch_sigint() {
        let dir = temp_dir("gate-sigint");
        let cfg = config(&dir, 5000, 1);
        let grant = acquire(&cfg, Lane::Light).unwrap();
        // SAFETY: signal takes an integer signal and a handler constant and touches no memory.
        let saved = unsafe { libc::signal(libc::SIGINT, libc::SIG_DFL) };
        let before = sigint_action();
        let mut cmd = Command::new("true");
        let ran = run_job(&cfg, &grant, &mut cmd);
        let after = sigint_action();
        // SAFETY: restores the handler that was installed before this test.
        unsafe { libc::signal(libc::SIGINT, saved) };
        assert!(ran.is_ok());
        assert_eq!(before, libc::SIG_DFL);
        assert_eq!(after, before, "the run replaced the SIGINT handler");
    }

    /// Raising the cancel flag ends a running job the way Ctrl-C does (SIGINT to its group).
    #[test]
    fn run_cancellable_stops_the_job_on_cancel() {
        let dir = temp_dir("gate-cancel");
        let cfg = config(&dir, 5000, 1);
        let grant = acquire(&cfg, Lane::Light).unwrap();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let started = Instant::now();
        let report = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(400));
                cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            });
            let mut cmd = Command::new("sleep");
            cmd.arg("30");
            run_cancellable(&cfg, &grant, &mut cmd, &cancel).unwrap()
        });
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(report.outcome.interrupted);
        assert!(report.outcome.signaled);
        assert_eq!(report.outcome.code, 128 + libc::SIGINT);
    }

    /// Env var naming the dir the memory-hog child writes its pid file to.
    const ALLOC_CHILD_DIR: &str = "TLDR_GATE_TEST_ALLOC_DIR";
    /// Bytes the memory-hog child touches: over the 256 MiB of one RAM token.
    const ALLOC_CHILD_BYTES: usize = 320 * 1024 * 1024;

    /// Child half of `run_cancellable_kills_a_job_over_its_ram_reservation_with_code_76`: does
    /// nothing in a normal run; when the parent test re-executes this test binary with
    /// `ALLOC_CHILD_DIR` set, it writes its pid there, touches 320 MiB and idles 60 s.
    #[test]
    fn memory_hog_child_mode() {
        let Some(dir) = std::env::var_os(ALLOC_CHILD_DIR) else {
            return;
        };
        std::fs::write(
            PathBuf::from(dir).join("pid"),
            std::process::id().to_string(),
        )
        .unwrap();
        // Non-zero bytes, so every page is written and none stays a shared zero page. A memset
        // (fast even unoptimized and niced under load: a per-byte loop took most of the 25 s
        // safety window at load 60+), then one varying byte per 4 KiB page.
        let mut block = vec![1u8; ALLOC_CHILD_BYTES];
        for (i, page) in block.chunks_mut(4096).enumerate() {
            page[0] = (i % 251) as u8 + 1;
        }
        let block = std::hint::black_box(block);
        std::thread::sleep(Duration::from_secs(60));
        // Read after the sleep, so the block stays alive for the whole run.
        assert_ne!(std::hint::black_box(&block)[ALLOC_CHILD_BYTES - 1], 0);
        std::process::exit(0);
    }

    /// TRDD-AP4YKG3G M1 slice 2c, end to end: a job over its RAM reservation for the whole
    /// grace is killed by the footprint watchdog, and the run reports outcome code 76
    /// (`EXIT_MEMORY`), not the 137 of the SIGKILL. Takes at least the 5 s grace. The cancel
    /// flag is only a safety stop at 25 s, so a missing kill fails the test instead of hanging.
    #[test]
    fn run_cancellable_kills_a_job_over_its_ram_reservation_with_code_76() {
        let dir = temp_dir("gate-mem-kill");
        let cfg = Config {
            ram_tokens_per_job: 1,
            ram_total_tokens: 2,
            ..config(&dir, 5000, 1)
        };
        let grant = acquire(&cfg, Lane::Light).unwrap();
        assert_eq!(grant.ram_tokens(), 1);
        // The pid file goes to a subdir, apart from the slot, waiter and RAM-token files.
        let child_dir = dir.join("child");
        std::fs::create_dir_all(&child_dir).unwrap();
        // ubs:ignore - current_exe is this very test binary, re-run in its child mode.
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "gate::tests::memory_hog_child_mode",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(ALLOC_CHILD_DIR, &child_dir)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
        let cancel = AtomicBool::new(false);
        let done = AtomicBool::new(false);
        let started = Instant::now();
        let report = std::thread::scope(|s| {
            s.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    if started.elapsed() >= Duration::from_secs(25) {
                        cancel.store(true, Ordering::SeqCst);
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            });
            let report = run_cancellable(&cfg, &grant, &mut cmd, &cancel);
            done.store(true, Ordering::SeqCst);
            report
        });
        let elapsed = started.elapsed();
        let report = report.unwrap();
        let pid: i32 = std::fs::read_to_string(child_dir.join("pid"))
            .expect("the child wrote no pid file (wrong child test name?)")
            .trim()
            .parse()
            .unwrap();
        // SAFETY: kill with signal 0 sends nothing; it only checks that the process exists.
        let rc = unsafe { libc::kill(pid, 0) };
        let errno = io::Error::last_os_error().raw_os_error();
        assert!(
            rc == -1 && errno == Some(libc::ESRCH),
            "child {pid} still exists after the run (rc {rc}, errno {errno:?})"
        );
        let kill = report
            .memory_kill
            .expect("the footprint watchdog did not kill the job");
        assert!(
            !report.outcome.interrupted,
            "the 25 s safety stop ended the job, not the watchdog"
        );
        assert_eq!(report.outcome.code, EXIT_MEMORY);
        assert!(report.outcome.signaled);
        assert_eq!(kill.reserved_bytes, ram::TOKEN_BYTES);
        assert_eq!(kill.cap_bytes, 2 * ram::TOKEN_BYTES);
        assert!(
            kill.used_bytes > kill.reserved_bytes,
            "used {} not over reserved {}",
            kill.used_bytes,
            kill.reserved_bytes
        );
        assert!(
            elapsed >= ram::WATCH_GRACE,
            "killed before the grace: {elapsed:?}"
        );
        assert!(elapsed < Duration::from_secs(30), "took {elapsed:?}");
        drop(grant);
        let _ = std::fs::remove_dir_all(&*dir);
    }
}
