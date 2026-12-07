//! Governor state dir, crash-safe flock slots, turnstiles, and the T/R totals.
//!
//! Every slot is a nonblocking `flock(LOCK_EX|LOCK_NB)` on one file (the pattern of
//! `tldr-cli/src/commands/daemon/pid.rs`). The kernel drops the lock when the holder dies,
//! so nothing goes stale and there is no coordinator.
//!
//! Slot partition: indexes `0..light_slots` are the light lane, `light_slots..ceiling` the
//! heavy lane. The partition enforces the "at most ncpu/2 - 2 heavy threads" share without
//! a counter.
//!
//! A slot file holds a fixed-width record `<pid:10> <rate:12.4>\n` (24 bytes) that the
//! holder rewrites in place, so a reader never sees an empty file. A job holding several
//! slots writes its CPU rate into ONE of them (the others keep 0), so `R` is not counted
//! twice. A dead holder leaves its record behind: readers count a slot only when a probe
//! lock on it fails.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io;
use std::ops::Range;
use std::os::unix::fs::FileExt;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::admission::{self, Held};

/// Environment variable that overrides the governor dir (tests use a temp dir).
pub const ENV_DIR: &str = "TLDR_GOVERNOR_DIR";

/// Length in bytes of a slot record.
pub const RECORD_LEN: usize = 24;

/// Which lane a slot or turnstile belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Light,
    Heavy,
}

/// Governor dir: `TLDR_GOVERNOR_DIR` when set and non-empty, else
/// `<cache_dir>/tldr/governor` (system temp dir when no cache dir exists).
pub fn resolve_dir() -> PathBuf {
    resolve_dir_from(std::env::var_os(ENV_DIR), dirs::cache_dir())
}

fn resolve_dir_from(env: Option<OsString>, cache: Option<PathBuf>) -> PathBuf {
    if let Some(v) = env {
        if !v.is_empty() {
            return PathBuf::from(v);
        }
    }
    cache
        .unwrap_or_else(std::env::temp_dir)
        .join("tldr")
        .join("governor")
}

/// Slot index range of a lane for a machine with `ncpu` logical cores.
pub fn slot_range(ncpu: usize, lane: Lane) -> Range<usize> {
    let light = admission::light_slots(ncpu);
    match lane {
        Lane::Light => 0..light,
        Lane::Heavy => light..admission::ceiling(ncpu),
    }
}

/// Path of slot file `index`.
pub fn slot_path(dir: &Path, index: usize) -> PathBuf {
    dir.join(format!("slot-{index}.lock"))
}

/// Path of the turnstile file of a lane.
pub fn turnstile_path(dir: &Path, lane: Lane) -> PathBuf {
    match lane {
        Lane::Heavy => dir.join("turnstile.lock"),
        Lane::Light => dir.join("light-turnstile.lock"),
    }
}

/// Nonblocking exclusive flock. `Ok(true)` locked, `Ok(false)` held elsewhere.
pub fn try_flock(file: &File) -> io::Result<bool> {
    let fd = file.as_raw_fd();
    loop {
        // SAFETY: fd is a valid open descriptor owned by `file`, which outlives the call;
        // flock reads no memory.
        let rc = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
        if rc == 0 {
            return Ok(true);
        }
        let err = io::Error::last_os_error();
        match err.raw_os_error() {
            Some(code) if code == libc::EWOULDBLOCK => return Ok(false),
            Some(code) if code == libc::EINTR => continue,
            _ => return Err(err),
        }
    }
}

/// Release a lock taken with [`try_flock`] without closing the file.
pub fn unlock(file: &File) -> io::Result<()> {
    let fd = file.as_raw_fd();
    // SAFETY: fd is a valid open descriptor owned by `file`; flock reads no memory.
    let rc = unsafe { libc::flock(fd, libc::LOCK_UN) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn format_record(pid: u32, rate: f64) -> String {
    let rate = if rate.is_finite() {
        rate.clamp(0.0, 1_000_000.0)
    } else {
        0.0
    };
    format!("{pid:010} {rate:012.4}\n")
}

/// Parse the first two fields of a slot record: `(pid, rate)`.
pub fn parse_record(text: &str) -> Option<(u32, f64)> {
    let mut parts = text.split_whitespace();
    let pid: u32 = parts.next()?.parse().ok()?;
    let rate: f64 = parts.next()?.parse().ok()?;
    if rate.is_finite() && rate >= 0.0 {
        Some((pid, rate))
    } else {
        None
    }
}

/// A held slot. The flock is released when the guard is dropped (the file is closed) or
/// when the process dies.
#[derive(Debug)]
pub struct SlotGuard {
    file: File,
    index: usize,
}

impl SlotGuard {
    pub fn index(&self) -> usize {
        self.index
    }

    /// Rewrite the CPU rate (in cores) of this holder in place. A job that holds several
    /// slots calls this on one of them only.
    pub fn set_rate(&self, rate: f64) -> io::Result<()> {
        self.file
            .write_all_at(format_record(std::process::id(), rate).as_bytes(), 0)
    }
}

/// Try to take slot `index`. `Ok(None)` when another process holds it.
pub fn try_acquire_slot(dir: &Path, index: usize) -> io::Result<Option<SlotGuard>> {
    std::fs::create_dir_all(dir)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(slot_path(dir, index))?;
    if !try_flock(&file)? {
        return Ok(None);
    }
    file.write_all_at(format_record(std::process::id(), 0.0).as_bytes(), 0)?;
    Ok(Some(SlotGuard { file, index }))
}

/// Try each slot of `range` in order and return the first free one.
pub fn try_acquire_in(dir: &Path, range: Range<usize>) -> io::Result<Option<SlotGuard>> {
    for index in range {
        if let Some(guard) = try_acquire_slot(dir, index)? {
            return Ok(Some(guard));
        }
    }
    Ok(None)
}

/// One held slot as seen by a reader.
#[derive(Debug, Clone, PartialEq)]
pub struct Holder {
    pub index: usize,
    pub pid: u32,
    pub rate: f64,
}

/// `T` and `R` read from the slot files.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Totals {
    /// `T` (total and heavy part).
    pub held: Held,
    /// `R`: sum of the CPU rates written by the holders, in cores.
    pub rate: f64,
    pub holders: Vec<Holder>,
}

/// Count held slots and sum their rates. A slot counts only when a probe lock on it
/// fails; the probe is released at once (it can make a concurrent acquirer retry once).
pub fn read_totals(dir: &Path, ncpu: usize) -> io::Result<Totals> {
    let light = admission::light_slots(ncpu);
    let mut totals = Totals::default();
    for index in 0..admission::ceiling(ncpu) {
        let file = match File::open(slot_path(dir, index)) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if try_flock(&file)? {
            unlock(&file)?;
            continue;
        }
        let mut buf = [0u8; RECORD_LEN];
        let n = file.read_at(&mut buf, 0)?;
        let (pid, rate) = std::str::from_utf8(&buf[..n])
            .ok()
            .and_then(parse_record)
            .unwrap_or((0, 0.0));
        totals.held.total += 1;
        if index >= light {
            totals.held.heavy += 1;
        }
        totals.rate += rate;
        totals.holders.push(Holder { index, pid, rate });
    }
    Ok(totals)
}

/// A held turnstile (queue head). Released on drop.
#[derive(Debug)]
pub struct TurnstileGuard {
    _file: File,
}

/// Try to take the turnstile of a lane. `Ok(None)` when another waiter holds it.
pub fn try_turnstile(dir: &Path, lane: Lane) -> io::Result<Option<TurnstileGuard>> {
    std::fs::create_dir_all(dir)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(turnstile_path(dir, lane))?;
    if try_flock(&file)? {
        Ok(Some(TurnstileGuard { _file: file }))
    } else {
        Ok(None)
    }
}

/// Poll delay after `attempt` failed tries: 2 ms doubling, capped at 100 ms.
pub fn backoff_delay(attempt: u32) -> Duration {
    Duration::from_millis((2u64 << attempt.min(6)).min(100))
}

/// Poll the turnstile with backoff until `timeout`. `Ok(None)` on timeout (a blocking
/// flock could not honour the deadline).
pub fn acquire_turnstile(
    dir: &Path,
    lane: Lane,
    timeout: Duration,
) -> io::Result<Option<TurnstileGuard>> {
    let deadline = Instant::now() + timeout;
    let mut attempt = 0u32;
    loop {
        if let Some(guard) = try_turnstile(dir, lane)? {
            return Ok(Some(guard));
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(None);
        }
        std::thread::sleep(backoff_delay(attempt).min(deadline - now));
        attempt = attempt.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::temp_dir;

    const NCPU: usize = 14;

    #[test]
    fn dir_resolution_prefers_env_then_cache() {
        let env = Some(OsString::from("/x/y"));
        assert_eq!(
            resolve_dir_from(env, Some(PathBuf::from("/c"))),
            PathBuf::from("/x/y")
        );
        assert_eq!(
            resolve_dir_from(Some(OsString::new()), Some(PathBuf::from("/c"))),
            PathBuf::from("/c/tldr/governor")
        );
        assert_eq!(
            resolve_dir_from(None, Some(PathBuf::from("/c"))),
            PathBuf::from("/c/tldr/governor")
        );
        assert_eq!(
            resolve_dir_from(None, None),
            std::env::temp_dir().join("tldr").join("governor")
        );
    }

    #[test]
    fn lane_ranges_partition_the_ceiling() {
        assert_eq!(slot_range(NCPU, Lane::Light), 0..2);
        assert_eq!(slot_range(NCPU, Lane::Heavy), 2..7);
        assert_eq!(slot_range(2, Lane::Light), 0..1);
        assert_eq!(slot_range(2, Lane::Heavy), 1..1);
        assert_eq!(slot_range(1, Lane::Light), 0..0);
        assert_eq!(slot_range(1, Lane::Heavy), 0..0);
    }

    #[test]
    fn record_format_is_fixed_width_and_parses() {
        let a = format_record(7, 0.0);
        let b = format_record(4_000_000_000, 3.5);
        let c = format_record(1, f64::NAN);
        assert_eq!(a.len(), RECORD_LEN);
        assert_eq!(b.len(), RECORD_LEN);
        assert_eq!(c.len(), RECORD_LEN);
        assert_eq!(parse_record(&a), Some((7, 0.0)));
        assert_eq!(parse_record(&b), Some((4_000_000_000, 3.5)));
        assert_eq!(parse_record(&c), Some((1, 0.0)));
        assert_eq!(parse_record(""), None);
        assert_eq!(parse_record("abc def"), None);
        assert_eq!(parse_record("0000000001 -1.0"), None);
    }

    #[test]
    fn slot_is_exclusive_and_released_on_drop() {
        let dir = temp_dir("slot-excl");
        let first = try_acquire_slot(&dir, 0).unwrap().expect("free slot");
        assert_eq!(first.index(), 0);
        assert!(try_acquire_slot(&dir, 0).unwrap().is_none());
        drop(first);
        assert!(try_acquire_slot(&dir, 0).unwrap().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lanes_hand_out_disjoint_slots() {
        let dir = temp_dir("lanes");
        let l0 = try_acquire_in(&dir, slot_range(NCPU, Lane::Light))
            .unwrap()
            .unwrap();
        let l1 = try_acquire_in(&dir, slot_range(NCPU, Lane::Light))
            .unwrap()
            .unwrap();
        assert_eq!((l0.index(), l1.index()), (0, 1));
        assert!(try_acquire_in(&dir, slot_range(NCPU, Lane::Light))
            .unwrap()
            .is_none());
        let mut heavy = Vec::new();
        while let Some(g) = try_acquire_in(&dir, slot_range(NCPU, Lane::Heavy)).unwrap() {
            heavy.push(g);
        }
        let idx: Vec<usize> = heavy.iter().map(|g| g.index()).collect();
        assert_eq!(idx, vec![2, 3, 4, 5, 6]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn totals_count_held_slots_and_sum_rates() {
        let dir = temp_dir("totals");
        assert_eq!(read_totals(&dir, NCPU).unwrap(), Totals::default());
        let light = try_acquire_slot(&dir, 0).unwrap().unwrap();
        let heavy_a = try_acquire_slot(&dir, 2).unwrap().unwrap();
        let heavy_b = try_acquire_slot(&dir, 3).unwrap().unwrap();
        light.set_rate(0.5).unwrap();
        heavy_a.set_rate(1.25).unwrap();
        let t = read_totals(&dir, NCPU).unwrap();
        assert_eq!(t.held, Held { total: 3, heavy: 2 });
        assert!((t.rate - 1.75).abs() < 1e-9);
        assert_eq!(t.holders.len(), 3);
        assert_eq!(t.holders[0].pid, std::process::id());
        assert_eq!(t.holders[1].index, 2);
        // Dropping a guard frees the slot at once.
        drop(heavy_a);
        let t = read_totals(&dir, NCPU).unwrap();
        assert_eq!(t.held, Held { total: 2, heavy: 1 });
        assert!((t.rate - 0.5).abs() < 1e-9);
        drop((light, heavy_b));
        assert_eq!(read_totals(&dir, NCPU).unwrap().held, Held::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_record_of_a_dead_holder_is_not_counted() {
        let dir = temp_dir("stale");
        std::fs::write(slot_path(&dir, 4), format_record(99999, 3.0)).unwrap();
        let t = read_totals(&dir, NCPU).unwrap();
        assert_eq!(t.held, Held::default());
        assert_eq!(t.rate, 0.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn record_length_stays_fixed_when_the_rate_is_rewritten() {
        let dir = temp_dir("fixed");
        let g = try_acquire_slot(&dir, 1).unwrap().unwrap();
        for rate in [0.0, 12.3456, 0.001, 999.9999] {
            g.set_rate(rate).unwrap();
            let len = std::fs::metadata(slot_path(&dir, 1)).unwrap().len();
            assert_eq!(len as usize, RECORD_LEN);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn turnstile_is_exclusive_per_lane() {
        let dir = temp_dir("turn");
        let heavy = try_turnstile(&dir, Lane::Heavy).unwrap().unwrap();
        assert!(try_turnstile(&dir, Lane::Heavy).unwrap().is_none());
        // The light lane has its own turnstile.
        let light = try_turnstile(&dir, Lane::Light).unwrap().unwrap();
        drop(heavy);
        assert!(try_turnstile(&dir, Lane::Heavy).unwrap().is_some());
        drop(light);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn acquire_turnstile_times_out_and_then_succeeds() {
        let dir = temp_dir("turn-timeout");
        let held = try_turnstile(&dir, Lane::Heavy).unwrap().unwrap();
        let started = Instant::now();
        let got = acquire_turnstile(&dir, Lane::Heavy, Duration::from_millis(40)).unwrap();
        assert!(got.is_none());
        assert!(started.elapsed() >= Duration::from_millis(40));
        drop(held);
        let got = acquire_turnstile(&dir, Lane::Heavy, Duration::from_millis(40)).unwrap();
        assert!(got.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backoff_doubles_and_caps() {
        let ms: Vec<u128> = (0..9).map(|a| backoff_delay(a).as_millis()).collect();
        assert_eq!(ms, vec![2, 4, 8, 16, 32, 64, 100, 100, 100]);
        assert_eq!(backoff_delay(u32::MAX).as_millis(), 100);
    }
}
