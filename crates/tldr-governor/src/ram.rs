//! RAM budget primitives for the governor (TRDD-AP4YKG3G, slices 1a and 1c).
//!
//! Slice 1a: the byte cap, its cut into 256 MB tokens, the token count for an estimate, the
//! physical RAM of the host and the live footprint of a process. Slice 1c: the token files
//! (one flock file per token, taken all or nothing, counted without creating anything). Only the
//! gate calls it, and only when `Config::ram_tokens_per_job > 0` (off by default, so no job
//! changes behaviour yet); the supervisor does not use it. A holder killed with SIGKILL frees its
//! tokens (kernel flock release), proved by a cross-process test on a local temp dir only.
//! Slice 2b: [`MemWatch`], the footprint watchdog the gate runs during a job that holds tokens.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Size of one RAM token. One flock file per token means the cap is divided into units small
/// enough that a small job reserves little, yet few enough (about 40 on a 64 GB host) that the
/// token files stay cheap to create and to list.
pub const TOKEN_BYTES: u64 = 256 * 1024 * 1024;

/// Share of physical RAM that all tldr processes together may use, in percent. This is the
/// owner cap: the machine must stay usable for everything else while tldr jobs queue.
pub const DEFAULT_CAP_PERCENT: u64 = 15;

/// Parses a size such as `64M`, `2GB`, `512k` or `4096` into bytes. Units are K, M, G, KB, MB,
/// GB (case-insensitive, powers of 1024); no unit means bytes. It returns `None` for an empty
/// string, a missing number, an unknown unit or a value that overflows `u64`, so a mistyped
/// `TLDR_RAM_CAP` is ignored by the caller instead of becoming a wrong cap (a cap that is too
/// large defeats the budget, one that wrapped to a tiny value would block every job).
pub fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let split = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let (digits, unit) = text.split_at(split);
    if digits.is_empty() {
        return None;
    }
    // `parse` fails on a value above u64::MAX, which is the overflow case we want as None.
    let value: u64 = digits.parse().ok()?;
    let shift: u32 = match unit.to_ascii_uppercase().as_str() {
        "" => 0,
        "K" | "KB" => 10,
        "M" | "MB" => 20,
        "G" | "GB" => 30,
        _ => return None,
    };
    value.checked_mul(1u64 << shift)
}

/// Physical RAM of the host in bytes: `hw.memsize` through `sysctlbyname` on macOS, `MemTotal`
/// of `/proc/meminfo` on Linux, `None` elsewhere or on any error. The cap is a percentage of
/// this number, so a failed read must be visible (`None`) and not a guessed size.
pub fn physical_ram_bytes() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let name = b"hw.memsize\0";
        let mut value: u64 = 0;
        let mut len: libc::size_t = std::mem::size_of::<u64>();
        // SAFETY: `name` is a NUL-terminated byte string that outlives the call; `value` is a
        // valid, writable u64 and `len` holds its exact size, so the kernel writes at most 8
        // bytes into it; the new-value pointer is null with length 0, so nothing is set.
        let rc = unsafe {
            libc::sysctlbyname(
                name.as_ptr().cast::<libc::c_char>(),
                (&mut value as *mut u64).cast::<libc::c_void>(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc == 0 && len == std::mem::size_of::<u64>() {
            Some(value)
        } else {
            None
        }
    }
    #[cfg(target_os = "linux")]
    {
        parse_meminfo_total(&std::fs::read_to_string("/proc/meminfo").ok()?)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

/// Reads the `MemTotal: N kB` line of `/proc/meminfo` text and returns bytes. Split out of
/// [`physical_ram_bytes`] so the parsing is tested on every host, not only on Linux.
#[cfg(any(target_os = "linux", test))]
fn parse_meminfo_total(text: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kib: u64 = line
        .trim_start_matches("MemTotal:")
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse()
        .ok()?;
    kib.checked_mul(1024)
}

/// The byte cap for all tldr processes together. A parseable `env` value (the content of
/// `TLDR_RAM_CAP`) wins so the owner can override the default; an unparseable one is ignored
/// and falls through to the default instead of failing every job; otherwise the cap is 15
/// percent of `physical`. `None` when neither is known, so the caller can decide to run
/// ungoverned on RAM rather than invent a number. The percentage is computed in u128 so a huge
/// `physical` cannot overflow the multiplication.
pub fn cap_bytes(env: Option<&str>, physical: Option<u64>) -> Option<u64> {
    if let Some(value) = env.and_then(parse_size) {
        return Some(value);
    }
    let physical = physical?;
    let cap = u128::from(physical) * u128::from(DEFAULT_CAP_PERCENT) / 100;
    Some(u64::try_from(cap).unwrap_or(u64::MAX))
}

/// Number of tokens a cap is cut into: `cap / TOKEN_BYTES`, never below 1, because a budget of
/// zero tokens would make every job impossible to admit and a job needs at least one token.
pub fn token_count(cap: u64) -> usize {
    usize::try_from(cap / TOKEN_BYTES)
        .unwrap_or(usize::MAX)
        .max(1)
}

/// Tokens a job reserves for an estimate of `bytes`: `ceil(bytes / TOKEN_BYTES)`, never
/// below one token. Rounding up keeps the reservation at or above the estimate; the floor of
/// one is the reservation for an unknown (zero) estimate. It saturates and never panics,
/// whatever the input.
pub fn tokens_for_estimate(bytes: u64) -> usize {
    usize::try_from(bytes.div_ceil(TOKEN_BYTES))
        .unwrap_or(usize::MAX)
        .max(1)
}

/// Path of the flock file of RAM token `index`: `ram-<index>.lock` in the governor dir. One
/// file per token, named like the CPU slot files, so the kernel's flock is the whole
/// bookkeeping and a crashed holder leaves nothing stale.
pub fn token_path(dir: &Path, index: usize) -> PathBuf {
    dir.join(format!("ram-{index}.lock"))
}

/// A set of RAM tokens held together. Each token is a flocked file kept open here, so
/// dropping the guard closes the files and the kernel releases the locks (as does the death
/// of the process); no `Drop` impl is needed and nothing can be left held by mistake.
#[derive(Debug)]
pub struct TokenGuard {
    files: Vec<std::fs::File>,
    indices: Vec<usize>,
}

impl TokenGuard {
    /// Number of tokens held, which is what a job reports as its reservation.
    pub fn count(&self) -> usize {
        self.files.len()
    }

    /// Indices of the held tokens, in ascending order, so a holder can say which files it owns.
    pub fn indices(&self) -> &[usize] {
        &self.indices
    }
}

/// Takes `count` of the `total` tokens, all or nothing. It walks the indices in order and keeps
/// every flock it wins until it holds `count`; if the walk ends short it drops everything taken
/// (the locks go with the descriptors) and returns `Ok(None)`, so a job never holds a token it
/// will not be given the rest of (a partial hold would block other jobs for nothing, and two
/// jobs each holding half could deadlock). `count == 0` is an empty guard; `count > total` can
/// never succeed, so it returns `Ok(None)` without touching a file.
pub fn try_acquire_tokens(
    dir: &Path,
    total: usize,
    count: usize,
) -> std::io::Result<Option<TokenGuard>> {
    if count > total {
        return Ok(None);
    }
    std::fs::create_dir_all(dir)?;
    let mut files = Vec::with_capacity(count);
    let mut indices = Vec::with_capacity(count);
    for index in 0..total {
        if files.len() == count {
            break;
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(token_path(dir, index))?;
        if crate::slots::try_flock(&file)? {
            files.push(file);
            indices.push(index);
        }
    }
    if files.len() < count {
        return Ok(None);
    }
    Ok(Some(TokenGuard { files, indices }))
}

/// Number of tokens in `0..total` locked by anyone right now. A token counts only when a probe
/// lock on its file fails, the same way `slots::read_totals` counts CPU slots: a probe that
/// succeeds means the token is free and is released at once (it can make a concurrent acquirer
/// skip that token for one round). A missing file is a free token and is not created, so
/// reading the state never writes. A token held by THIS process through another descriptor
/// also fails the probe (flock locks belong to the open file description, not the process),
/// so it counts as held, which is the answer wanted.
pub fn tokens_held(dir: &Path, total: usize) -> std::io::Result<usize> {
    let mut held = 0;
    for index in 0..total {
        let file = match std::fs::File::open(token_path(dir, index)) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if crate::slots::try_flock(&file)? {
            crate::slots::unlock(&file)?;
        } else {
            held += 1;
        }
    }
    Ok(held)
}

/// Memory footprint of process `pid` in bytes, or `None` on any error (process gone, no
/// permission, unsupported OS). macOS reads `ri_phys_footprint` from `proc_pid_rusage`
/// (flavour `RUSAGE_INFO_V2`; every flavour from V0 on carries it): it is the figure the kernel
/// itself uses for memory pressure and it includes compressed pages, which resident size does
/// not. Linux reads the resident pages of `/proc/<pid>/statm` times the page size. The
/// watchdog polls this every 100 ms, so it allocates nothing on macOS and never panics.
pub fn footprint_bytes(pid: u32) -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let pid = libc::c_int::try_from(pid).ok()?;
        // SAFETY: `rusage_info_v2` is a plain `repr(C)` struct of integers and a byte array,
        // for which the all-zero bit pattern is a valid value.
        // ubs:ignore - rusage_info_v2 is a plain C struct of integers, so all-zero is a valid value; proc_pid_rusage fills it right after.
        let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
        // SAFETY: `info` is a valid, writable `rusage_info_v2` that lives across the call.
        // libc declares the buffer as `*mut rusage_info_t` (a pointer to `c_void`) but the
        // kernel treats it as a pointer to the struct of the flavour asked for, here
        // `RUSAGE_INFO_V2`, which is exactly `rusage_info_v2`; it writes at most that many
        // bytes. A failure returns a non-zero code and we read nothing.
        let rc = unsafe {
            libc::proc_pid_rusage(
                pid,
                libc::RUSAGE_INFO_V2,
                (&mut info as *mut libc::rusage_info_v2).cast::<libc::rusage_info_t>(),
            )
        };
        if rc == 0 {
            Some(info.ri_phys_footprint)
        } else {
            None
        }
    }
    #[cfg(target_os = "linux")]
    {
        let text = std::fs::read_to_string(format!("/proc/{pid}/statm")).ok()?;
        // SAFETY: `sysconf` reads a system constant and has no pointer arguments.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        let page = u64::try_from(page).ok().filter(|p| *p > 0)?;
        parse_statm_resident(&text)?.checked_mul(page)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = pid;
        None
    }
}

/// Second field of `/proc/<pid>/statm` text: resident pages. Split out of [`footprint_bytes`]
/// so the parsing is tested on every host, not only on Linux.
#[cfg(any(target_os = "linux", test))]
fn parse_statm_resident(text: &str) -> Option<u64> {
    text.split_whitespace().nth(1)?.parse().ok()
}

/// Time a job's footprint may stay above its reservation before the watchdog kills it: long
/// enough to ride out a short allocation spike, short enough that a runaway job cannot hold
/// the spare RAM of the host for long. PROVISIONAL: a guess, not measured on a large tree.
pub const WATCH_GRACE: Duration = Duration::from_secs(5);

/// How often the watchdog samples the footprint of a job (see [`footprint_bytes`]).
pub const WATCH_INTERVAL: Duration = Duration::from_millis(100);

/// What the watchdog does about a job after one footprint sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchVerdict {
    /// The footprint is at or under the reservation, or the reservation is off.
    Within,
    /// Over the reservation for less than the grace period: warn, and try to take more tokens.
    OverWarn,
    /// Over the reservation for the whole grace period or longer: kill the job.
    OverKill,
}

/// Decides what to do about a job whose footprint is `footprint_bytes` and whose reservation
/// is `reserved_bytes`. Pure: it reads no clock and no process. The caller tracks when the
/// footprint first exceeded the reservation and passes the time since then as `over_for`
/// (`None` on the first over sample); it may try to take more tokens before acting on
/// [`WatchVerdict::OverKill`] ([`MemWatch`] does not yet). The caller passes `grace` (normally
/// [`WATCH_GRACE`], 5 s); a zero `grace` kills only once `over_for` is known, never on the
/// first over sample. A kill maps to exit code 76 (see [`MemWatch`]). `reserved_bytes == 0`
/// means the reservation is off, so the answer is always [`WatchVerdict::Within`].
pub fn watch_verdict(
    footprint_bytes: u64,
    reserved_bytes: u64,
    over_for: Option<Duration>,
    grace: Duration,
) -> WatchVerdict {
    if reserved_bytes == 0 || footprint_bytes <= reserved_bytes {
        return WatchVerdict::Within;
    }
    match over_for {
        Some(over) if over >= grace => WatchVerdict::OverKill,
        _ => WatchVerdict::OverWarn,
    }
}

/// `bytes` as whole MiB for a message (`300 MiB`).
pub fn mib(bytes: u64) -> String {
    format!("{} MiB", bytes / (1024 * 1024))
}

/// SIGKILL to the process group of job `pid` (the job leads its own group, see the
/// supervisor). Refused for a pid that does not fit an `i32` and for 0 and 1: `kill(-0)` would
/// hit the group of this process and `kill(-1)` every process of the user. Errors are ignored:
/// a job already gone is the wanted end, and the supervisor reaps the killed job.
fn kill_job_group(pid: u32) {
    if let Some(pgid) = i32::try_from(pid).ok().filter(|p| *p > 1) {
        let _ = crate::supervisor::signal(pgid, libc::SIGKILL);
    }
}

/// Footprint watchdog of one governed job (TRDD-AP4YKG3G M1 slice 2b). The gate samples it
/// every [`WATCH_INTERVAL`] while the job runs, and only when the grant holds RAM tokens:
/// [`MemWatch::new`] returns `None` for 0 tokens, so a job without a reservation is never
/// sampled or killed. Over the reservation it writes one warning to stderr per job; over it
/// for [`WATCH_GRACE`] it kills the process group of the job and sets `killed`, which the CLI
/// front maps to exit code 76. It does not try to take more tokens before the kill (not built
/// yet), and it measures the direct child only, not its descendants.
#[derive(Debug)]
pub struct MemWatch {
    /// Bytes the grant reserved: its RAM tokens times [`TOKEN_BYTES`].
    pub reserved_bytes: u64,
    /// When the footprint first went over the reservation; `None` while within.
    over_since: Option<Instant>,
    /// Set once the watchdog killed the job.
    pub killed: Arc<AtomicBool>,
    /// Warning lines written (0 or 1: the warning is never repeated within a job).
    warnings: u32,
    /// Footprint of the last successful sample, in bytes (the "used" figure of the messages).
    pub used_bytes: u64,
    /// Footprint source: [`footprint_bytes`], replaced in tests so no real process is read.
    footprint: fn(u32) -> Option<u64>,
    /// Kill action on the job pid: [`kill_job_group`], replaced in tests so nothing is signalled.
    kill: fn(u32),
}

impl MemWatch {
    /// The watchdog of a grant that holds `ram_tokens` RAM tokens; `None` when it holds none.
    pub fn new(ram_tokens: usize) -> Option<MemWatch> {
        MemWatch::with_probes(ram_tokens, footprint_bytes, kill_job_group)
    }

    /// [`MemWatch::new`] with the footprint source and the kill action given (tests).
    fn with_probes(
        ram_tokens: usize,
        footprint: fn(u32) -> Option<u64>,
        kill: fn(u32),
    ) -> Option<MemWatch> {
        let reserved_bytes = u64::try_from(ram_tokens)
            .unwrap_or(u64::MAX)
            .saturating_mul(TOKEN_BYTES);
        if reserved_bytes == 0 {
            return None;
        }
        Some(MemWatch {
            reserved_bytes,
            over_since: None,
            killed: Arc::new(AtomicBool::new(false)),
            warnings: 0,
            used_bytes: 0,
            footprint,
            kill,
        })
    }

    /// One footprint sample of job `pid` at `now`, acted on: within resets the over clock,
    /// over warns once, over for [`WATCH_GRACE`] kills. `None` when the footprint could not be
    /// read (job gone, no permission): the state is kept. Once the job is killed it is neither
    /// sampled nor signalled again, and the answer stays [`WatchVerdict::OverKill`].
    pub fn sample(&mut self, pid: u32, now: Instant) -> Option<WatchVerdict> {
        if self.killed.load(Ordering::SeqCst) {
            return Some(WatchVerdict::OverKill);
        }
        let used = (self.footprint)(pid)?;
        self.used_bytes = used;
        let over_for = self.over_since.map(|t| now.saturating_duration_since(t));
        let verdict = watch_verdict(used, self.reserved_bytes, over_for, WATCH_GRACE);
        match verdict {
            WatchVerdict::Within => self.over_since = None,
            WatchVerdict::OverWarn => {
                self.over_since.get_or_insert(now);
                if self.warnings == 0 {
                    self.warnings = 1;
                    let line = format!(
                        "tldr: memory over reservation, used {}, reserved {}\n",
                        mib(used),
                        mib(self.reserved_bytes)
                    );
                    // A failed stderr write must not stop the watchdog.
                    let _ = std::io::stderr().write_all(line.as_bytes());
                }
            }
            WatchVerdict::OverKill => {
                self.killed.store(true, Ordering::SeqCst);
                (self.kill)(pid);
            }
        }
        Some(verdict)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn parse_size_table() {
        assert_eq!(parse_size("4096"), Some(4096));
        assert_eq!(parse_size("0"), Some(0));
        assert_eq!(parse_size("1K"), Some(1024));
        assert_eq!(parse_size("64M"), Some(64 * 1024 * 1024));
        assert_eq!(parse_size("2G"), Some(2 * GIB));
        assert_eq!(parse_size("1KB"), Some(1024));
        assert_eq!(parse_size("64MB"), Some(64 * 1024 * 1024));
        assert_eq!(parse_size("2GB"), Some(2 * GIB));
        assert_eq!(parse_size("64m"), Some(64 * 1024 * 1024));
        assert_eq!(parse_size("2gb"), Some(2 * GIB));
        assert_eq!(parse_size(" 64M "), Some(64 * 1024 * 1024));
        assert_eq!(parse_size("64X"), None);
        assert_eq!(parse_size(""), None);
        assert_eq!(parse_size("   "), None);
        assert_eq!(parse_size("M"), None);
        assert_eq!(parse_size("-5M"), None);
        assert_eq!(parse_size("64 M"), None);
        assert_eq!(parse_size("99999999999999999999G"), None);
        assert_eq!(parse_size("99999999999999999999"), None);
    }

    #[test]
    fn parse_size_checked_mul_boundary() {
        // 2^34 GiB is exactly 2^64 bytes: one too many; one less still fits.
        assert_eq!(parse_size("17179869184G"), None);
        assert_eq!(parse_size("17179869183G"), Some(17179869183 * GIB));
    }

    #[test]
    fn cap_bytes_rules() {
        let phys = Some(64 * GIB);
        assert_eq!(cap_bytes(Some("64M"), phys), Some(64 * 1024 * 1024));
        assert_eq!(cap_bytes(Some("bogus"), phys), Some(10_307_921_510));
        assert_eq!(cap_bytes(None, phys), Some(10_307_921_510));
        assert_eq!(cap_bytes(Some("bogus"), None), None);
        assert_eq!(cap_bytes(None, None), None);
        assert_eq!(cap_bytes(Some("1G"), None), Some(GIB));
        assert_eq!(
            cap_bytes(None, Some(u64::MAX)),
            Some(2_767_011_611_056_432_742)
        );
    }

    #[test]
    fn token_count_rules() {
        assert_eq!(token_count(0), 1);
        assert_eq!(token_count(64 * 1024 * 1024), 1);
        assert_eq!(token_count(TOKEN_BYTES), 1);
        assert_eq!(token_count(10 * GIB), 40);
    }

    #[test]
    fn tokens_for_estimate_rules() {
        assert_eq!(tokens_for_estimate(0), 1);
        assert_eq!(tokens_for_estimate(1), 1);
        assert_eq!(tokens_for_estimate(TOKEN_BYTES), 1);
        assert_eq!(tokens_for_estimate(TOKEN_BYTES + 1), 2);
        assert_eq!(tokens_for_estimate(2 * TOKEN_BYTES), 2);
        assert!(tokens_for_estimate(u64::MAX) >= 1);
    }

    #[test]
    fn meminfo_and_statm_parsers() {
        let meminfo = "MemTotal:       16384000 kB\nMemFree:         1000 kB\n";
        assert_eq!(parse_meminfo_total(meminfo), Some(16_384_000 * 1024));
        assert_eq!(parse_meminfo_total("MemFree: 1 kB\n"), None);
        assert_eq!(parse_meminfo_total("MemTotal: abc kB\n"), None);
        assert_eq!(parse_statm_resident("100 25 10 1 0 5 0\n"), Some(25));
        assert_eq!(parse_statm_resident("100"), None);
        assert_eq!(parse_statm_resident(""), None);
    }

    #[test]
    fn physical_ram_is_known_and_plausible() {
        let phys = physical_ram_bytes().expect("physical RAM readable on this host");
        assert!(phys >= GIB, "physical RAM {phys} below 1 GiB");
    }

    #[test]
    fn footprint_of_this_process_is_plausible() {
        let own = footprint_bytes(std::process::id()).expect("own footprint readable");
        let phys = physical_ram_bytes().expect("physical RAM readable");
        assert!(own > 1024 * 1024, "footprint {own} not above 1 MiB");
        assert!(own < phys, "footprint {own} not below physical RAM {phys}");
    }

    #[test]
    fn footprint_of_impossible_pid_is_none() {
        assert_eq!(footprint_bytes(u32::MAX), None);
    }

    #[test]
    fn token_path_names_the_file() {
        assert_eq!(
            token_path(Path::new("/x/gov"), 7),
            Path::new("/x/gov/ram-7.lock")
        );
    }

    /// Two guards of one process must never share a token: the second walk has to skip the
    /// tokens the first still holds, even though both descriptors belong to this process.
    #[test]
    fn guards_never_share_an_index() {
        let dir = crate::testutil::temp_dir("ram-disjoint");
        let a = try_acquire_tokens(&dir, 4, 2).unwrap().expect("first two");
        let b = try_acquire_tokens(&dir, 4, 2).unwrap().expect("second two");
        assert_eq!(a.count(), 2);
        assert_eq!(b.count(), 2);
        assert_eq!(a.indices(), &[0, 1]);
        assert_eq!(b.indices(), &[2, 3]);
        assert_eq!(tokens_held(&dir, 4).unwrap(), 4);
        assert!(try_acquire_tokens(&dir, 4, 1).unwrap().is_none());
    }

    /// All or nothing: a failed request must not leave a token locked behind it.
    #[test]
    fn short_request_leaks_nothing() {
        let dir = crate::testutil::temp_dir("ram-rollback");
        let held = try_acquire_tokens(&dir, 4, 3)
            .unwrap()
            .expect("three of four");
        assert_eq!(held.indices(), &[0, 1, 2]);
        assert!(try_acquire_tokens(&dir, 4, 2).unwrap().is_none());
        assert_eq!(tokens_held(&dir, 4).unwrap(), 3);
        let last = try_acquire_tokens(&dir, 4, 1)
            .unwrap()
            .expect("the free token is still acquirable");
        assert_eq!(last.indices(), &[3]);
    }

    #[test]
    fn dropping_the_guard_frees_the_tokens() {
        let dir = crate::testutil::temp_dir("ram-drop");
        let guard = try_acquire_tokens(&dir, 4, 2).unwrap().expect("two tokens");
        assert_eq!(tokens_held(&dir, 4).unwrap(), 2);
        drop(guard);
        assert_eq!(tokens_held(&dir, 4).unwrap(), 0);
        assert!(try_acquire_tokens(&dir, 4, 4).unwrap().is_some());
    }

    const HOLDER_CHILD_DIR: &str = "TLDR_RAM_TEST_HOLDER_DIR";

    /// Child half of `token_files_are_released_when_the_holder_process_is_killed`: does nothing in
    /// a normal run; when the parent test re-executes this test binary with `HOLDER_CHILD_DIR`
    /// set, it takes both tokens of that dir and idles until it is killed. It retries, because
    /// a probe of the parent (`tokens_held`) can hold a token for an instant.
    #[cfg(unix)]
    #[test]
    fn token_holder_child_mode() {
        let Some(dir) = std::env::var_os(HOLDER_CHILD_DIR) else {
            return;
        };
        let dir = PathBuf::from(dir);
        let until = std::time::Instant::now() + Duration::from_secs(10);
        let _held = loop {
            if let Some(guard) = try_acquire_tokens(&dir, 2, 2).unwrap() {
                break guard;
            }
            if std::time::Instant::now() >= until {
                std::process::exit(2);
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        std::thread::sleep(Duration::from_secs(60));
        std::process::exit(0);
    }

    /// Ends the re-executed child on every exit path, a panic included, so no process leaks.
    #[cfg(unix)]
    struct KillOnDrop(std::process::Child);

    #[cfg(unix)]
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// The crash-safety claim of the token files: a holder that dies without running any
    /// destructor (SIGKILL) frees its tokens, because the kernel drops its flocks with its
    /// descriptors. Cross-process: this test binary is re-executed as the holder.
    #[cfg(unix)]
    #[test]
    fn token_files_are_released_when_the_holder_process_is_killed() {
        use std::process::{Command, Stdio};
        use std::time::Instant;
        let dir = crate::testutil::temp_dir("ram-kill");
        let mut child = KillOnDrop(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "ram::tests::token_holder_child_mode",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(HOLDER_CHILD_DIR, &*dir)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let poll = |want: usize| {
            let until = Instant::now() + Duration::from_secs(10);
            loop {
                if tokens_held(&dir, 2).unwrap() == want {
                    return true;
                }
                if Instant::now() >= until {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        assert!(poll(2), "the child did not take both tokens within 10 s");
        assert_eq!(tokens_held(&dir, 2).unwrap(), 2);
        assert!(try_acquire_tokens(&dir, 2, 1).unwrap().is_none());
        child.0.kill().unwrap();
        child.0.wait().unwrap();
        assert!(poll(0), "the tokens were still held 10 s after the kill");
        let again = try_acquire_tokens(&dir, 2, 2)
            .unwrap()
            .expect("both tokens free after the holder was killed");
        assert_eq!(again.indices(), &[0, 1]);
    }

    /// Reading the state must not write: no directory content appears from a count.
    #[test]
    fn tokens_held_of_an_empty_dir_is_zero_and_creates_nothing() {
        let dir = crate::testutil::temp_dir("ram-empty");
        assert_eq!(tokens_held(&dir, 5).unwrap(), 0);
        assert_eq!(std::fs::read_dir(&*dir).unwrap().count(), 0);
        let missing = dir.join("not-created");
        assert_eq!(tokens_held(&missing, 5).unwrap(), 0);
        assert!(!missing.exists());
    }

    #[test]
    fn zero_and_oversized_requests() {
        let dir = crate::testutil::temp_dir("ram-edges");
        let empty = try_acquire_tokens(&dir, 4, 0)
            .unwrap()
            .expect("empty guard");
        assert_eq!(empty.count(), 0);
        assert!(empty.indices().is_empty());
        assert_eq!(tokens_held(&dir, 4).unwrap(), 0);
        // One test owns one temp dir (it holds the serial lock), so use a fresh subdir that
        // an oversized request must leave uncreated.
        let fresh = dir.join("fresh");
        assert!(try_acquire_tokens(&fresh, 4, 5).unwrap().is_none());
        assert!(try_acquire_tokens(&fresh, 0, 1).unwrap().is_none());
        assert!(!fresh.exists());
    }

    /// A range check can pass on a wrong struct field, so compare against a known allocation:
    /// touching 200 MB of varied bytes must raise the footprint by well over 100 MB. Host
    /// dependent (macOS may compress idle pages under memory pressure), hence the wide margin.
    #[cfg(target_os = "macos")]
    #[test]
    fn footprint_grows_with_a_known_allocation() {
        let before = footprint_bytes(std::process::id()).expect("footprint before");
        let mut block = vec![0u8; 200 * 1024 * 1024];
        for (i, byte) in block.iter_mut().enumerate() {
            *byte = (i % 251) as u8;
        }
        let after = footprint_bytes(std::process::id()).expect("footprint after");
        std::hint::black_box(&block);
        assert!(
            after >= before + 100 * 1024 * 1024,
            "footprint {before} -> {after} did not grow by 100 MiB for a touched 200 MiB block"
        );
    }

    #[test]
    fn watch_within_at_equal() {
        assert_eq!(
            watch_verdict(GIB, GIB, Some(Duration::from_secs(60)), WATCH_GRACE),
            WatchVerdict::Within
        );
        assert_eq!(
            watch_verdict(GIB - 1, GIB, None, WATCH_GRACE),
            WatchVerdict::Within
        );
    }

    #[test]
    fn watch_warn_when_over_with_none() {
        assert_eq!(
            watch_verdict(GIB + 1, GIB, None, WATCH_GRACE),
            WatchVerdict::OverWarn
        );
    }

    #[test]
    fn watch_warn_when_over_for_4_9_s() {
        assert_eq!(
            watch_verdict(GIB + 1, GIB, Some(Duration::from_millis(4900)), WATCH_GRACE),
            WatchVerdict::OverWarn
        );
    }

    #[test]
    fn watch_kill_at_exactly_grace() {
        assert_eq!(WATCH_GRACE, Duration::from_secs(5));
        assert_eq!(
            watch_verdict(GIB + 1, GIB, Some(Duration::from_secs(5)), WATCH_GRACE),
            WatchVerdict::OverKill
        );
    }

    #[test]
    fn watch_kill_beyond_grace() {
        assert_eq!(
            watch_verdict(2 * GIB, GIB, Some(Duration::from_secs(3600)), WATCH_GRACE),
            WatchVerdict::OverKill
        );
    }

    #[test]
    fn watch_zero_reservation_never_kills() {
        assert_eq!(
            watch_verdict(u64::MAX, 0, Some(Duration::MAX), WATCH_GRACE),
            WatchVerdict::Within
        );
        assert_eq!(
            watch_verdict(GIB, 0, None, WATCH_GRACE),
            WatchVerdict::Within
        );
    }

    #[test]
    fn watch_max_footprint_does_not_overflow() {
        assert_eq!(
            watch_verdict(u64::MAX, u64::MAX, Some(Duration::MAX), WATCH_GRACE),
            WatchVerdict::Within
        );
        assert_eq!(
            watch_verdict(u64::MAX, u64::MAX - 1, None, WATCH_GRACE),
            WatchVerdict::OverWarn
        );
        assert_eq!(
            watch_verdict(u64::MAX, 1, Some(Duration::MAX), WATCH_GRACE),
            WatchVerdict::OverKill
        );
    }

    /// Fake footprint source for the [`MemWatch`] test: the "pid" is the footprint in MiB, and
    /// pid 0 reads as a failed sample. No real process is read.
    fn fake_footprint(pid: u32) -> Option<u64> {
        (pid > 0).then(|| u64::from(pid) * 1024 * 1024)
    }

    /// Kills recorded by [`fake_kill`] (only the `MemWatch` test uses it).
    static FAKE_KILLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    /// Fake kill action for the [`MemWatch`] test: records the call, signals nothing.
    fn fake_kill(_pid: u32) {
        FAKE_KILLS.fetch_add(1, Ordering::SeqCst);
    }

    #[test]
    fn mem_watch_warns_once_then_kills_after_the_grace() {
        // No tokens: no watchdog at all, so a job without a reservation is never sampled.
        assert!(MemWatch::new(0).is_none());
        let mut w = MemWatch::with_probes(1, fake_footprint, fake_kill).expect("1 token");
        assert_eq!(w.reserved_bytes, TOKEN_BYTES);
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        // Within (100 MiB of a 256 MiB reservation): no warning, no kill.
        assert_eq!(w.sample(100, at(0)), Some(WatchVerdict::Within));
        assert_eq!(w.warnings, 0);
        // Over (300 MiB) for less than the grace: one warning only, no kill.
        assert_eq!(w.sample(300, at(0)), Some(WatchVerdict::OverWarn));
        assert_eq!(w.sample(300, at(4900)), Some(WatchVerdict::OverWarn));
        assert_eq!(w.warnings, 1);
        assert_eq!(w.used_bytes, 300 * 1024 * 1024);
        // A failed sample keeps the state.
        assert_eq!(w.sample(0, at(4950)), None);
        // Back within resets the over clock: over again at 6 s is a new grace window.
        assert_eq!(w.sample(200, at(4990)), Some(WatchVerdict::Within));
        assert_eq!(w.sample(300, at(6000)), Some(WatchVerdict::OverWarn));
        assert_eq!(w.warnings, 1);
        assert!(!w.killed.load(Ordering::SeqCst));
        assert_eq!(FAKE_KILLS.load(Ordering::SeqCst), 0);
        // Over for the whole grace (6 s + 5 s): killed, once.
        assert_eq!(w.sample(300, at(11_000)), Some(WatchVerdict::OverKill));
        assert!(w.killed.load(Ordering::SeqCst));
        assert_eq!(FAKE_KILLS.load(Ordering::SeqCst), 1);
        // A killed job is not sampled or signalled again.
        assert_eq!(w.sample(300, at(12_000)), Some(WatchVerdict::OverKill));
        assert_eq!(FAKE_KILLS.load(Ordering::SeqCst), 1);
    }
}
