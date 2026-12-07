//! Per-core CPU tick sampler and the `load.snap` ring (spec G1 revision 2026-12-07).
//!
//! `load.snap` holds the last 5 samples `(t_ns, ticks[ncpu][4])`. `t_ns` comes from
//! `CLOCK_MONOTONIC`, which is system-wide and does not jump with NTP. A reader takes a
//! fresh sample and diffs it against the newest stored sample that is at least 250 ms old
//! (aggregate load) and the newest at least 1 s old (per-core load); it never sleeps when
//! such samples exist. The window rules are pure functions over `(ring, now)`, so the tests
//! drive them with synthetic clocks.
//!
//! Tick order is canonical `[user, system, nice, idle]` on every platform, mapped by name:
//!
//! * macOS: `host_processor_info(PROCESSOR_CPU_LOAD_INFO)`, mapped with `CPU_STATE_*`;
//! * Linux: the `cpuN` lines of `/proc/stat`; user = user, system = system + irq + softirq
//!   + steal, nice = nice, idle = idle + iowait (a core waiting on I/O is not burning CPU).
//!
//! Counters are 32 bit and wrap; every difference is a `wrapping_sub`.

use std::fs::OpenOptions;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::slots::try_flock;

/// Samples kept in `load.snap`.
pub const RING_LEN: usize = 5;
/// Minimum age of the baseline for the aggregate load, and spacing of stored samples.
pub const AGG_WINDOW_NS: u64 = 250_000_000;
/// Minimum age of the baseline for the per-core load (1% resolution at 100 ticks/s).
pub const CORE_WINDOW_NS: u64 = 1_000_000_000;
/// Oldest baseline that still counts (phase 2 decision 5): a stored sample older than 5 s
/// is treated as missing, so a load reading never averages over a long idle gap.
pub const MAX_BASELINE_AGE_NS: u64 = 5_000_000_000;

const MAGIC: [u8; 4] = *b"TLS1";
const MAX_CPUS: usize = 4096;
const HEADER_LEN: usize = 12;

/// Ticks of one core: `[user, system, nice, idle]`.
pub type Ticks = [u32; 4];
pub const USER: usize = 0;
pub const SYSTEM: usize = 1;
pub const NICE: usize = 2;
pub const IDLE: usize = 3;

/// One reading of every core, stamped with the monotonic clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    pub t_ns: u64,
    pub ticks: Vec<Ticks>,
}

/// Load over a window, as far as the stored samples allow.
#[derive(Debug, Clone, PartialEq)]
pub struct Load {
    pub ncpu: usize,
    /// Aggregate busy cores over a window of at least 250 ms; `None` without a baseline.
    pub busy_cores: Option<f64>,
    /// Busy fraction (0..1) of each core over at least 1 s; `None` without a baseline.
    pub per_core: Option<Vec<f64>>,
}

// ---------------------------------------------------------------------------
// Pure window logic
// ---------------------------------------------------------------------------

fn delta(old: &Ticks, new: &Ticks) -> [u64; 4] {
    let mut d = [0u64; 4];
    for (i, slot) in d.iter_mut().enumerate() {
        *slot = u64::from(new[i].wrapping_sub(old[i]));
    }
    d
}

/// `(busy, total)` tick counts of one core over a window; busy = user + system + nice.
fn busy_total(old: &Ticks, new: &Ticks) -> (u64, u64) {
    let d = delta(old, new);
    let busy = d[USER] + d[SYSTEM] + d[NICE];
    (busy, busy + d[IDLE])
}

/// Busy fraction of one core between two readings; `None` when no tick elapsed.
pub fn core_busy_fraction(old: &Ticks, new: &Ticks) -> Option<f64> {
    let (busy, total) = busy_total(old, new);
    if total == 0 {
        None
    } else {
        Some(busy as f64 / total as f64)
    }
}

/// Newest stored sample that is at least `min_age_ns` and at most [`MAX_BASELINE_AGE_NS`]
/// older than `now_ns`, has the same
/// core count, and is not in the future (a reboot resets the monotonic clock).
pub fn select_baseline(
    ring: &[Sample],
    now_ns: u64,
    min_age_ns: u64,
    ncpu: usize,
) -> Option<&Sample> {
    ring.iter()
        .filter(|s| {
            s.ticks.len() == ncpu
                && s.t_ns <= now_ns
                && now_ns - s.t_ns >= min_age_ns
                && now_ns - s.t_ns <= MAX_BASELINE_AGE_NS
        })
        .max_by_key(|s| s.t_ns)
}

/// Aggregate busy cores between two samples: busy ticks over total ticks, times ncpu.
pub fn aggregate_busy_cores(old: &Sample, new: &Sample) -> Option<f64> {
    if old.ticks.len() != new.ticks.len() || new.ticks.is_empty() {
        return None;
    }
    let (mut busy, mut total) = (0u64, 0u64);
    for (o, n) in old.ticks.iter().zip(&new.ticks) {
        let (b, t) = busy_total(o, n);
        busy += b;
        total += t;
    }
    if total == 0 {
        None
    } else {
        Some(busy as f64 / total as f64 * new.ticks.len() as f64)
    }
}

/// Busy fraction of every core between two samples; `None` when any core saw no tick.
pub fn per_core_busy(old: &Sample, new: &Sample) -> Option<Vec<f64>> {
    if old.ticks.len() != new.ticks.len() || new.ticks.is_empty() {
        return None;
    }
    old.ticks
        .iter()
        .zip(&new.ticks)
        .map(|(o, n)| core_busy_fraction(o, n))
        .collect()
}

/// Load of `now` against the stored ring: aggregate from the 250 ms baseline, per-core from
/// the 1 s baseline. A missing baseline leaves the matching field `None`.
pub fn compute_load(ring: &[Sample], now: &Sample) -> Load {
    let ncpu = now.ticks.len();
    let busy_cores = select_baseline(ring, now.t_ns, AGG_WINDOW_NS, ncpu)
        .and_then(|base| aggregate_busy_cores(base, now));
    let per_core = select_baseline(ring, now.t_ns, CORE_WINDOW_NS, ncpu)
        .and_then(|base| per_core_busy(base, now));
    Load {
        ncpu,
        busy_cores,
        per_core,
    }
}

/// True when a sample taken at `now_ns` should be stored: nothing stored yet, or the newest
/// stored (not in the future) is at least 250 ms old.
pub fn should_append(ring: &[Sample], now_ns: u64) -> bool {
    match ring
        .iter()
        .filter(|s| s.t_ns <= now_ns)
        .map(|s| s.t_ns)
        .max()
    {
        None => true,
        Some(newest) => now_ns - newest >= AGG_WINDOW_NS,
    }
}

/// The ring after storing `sample`: entries from the future or with another core count are
/// dropped, then only the newest [`RING_LEN`] stay.
pub fn push_sample(ring: &[Sample], sample: Sample) -> Vec<Sample> {
    let mut out: Vec<Sample> = ring
        .iter()
        .filter(|s| s.t_ns <= sample.t_ns && s.ticks.len() == sample.ticks.len())
        .cloned()
        .collect();
    out.push(sample);
    if out.len() > RING_LEN {
        out.drain(..out.len() - RING_LEN);
    }
    out
}

// ---------------------------------------------------------------------------
// load.snap encoding
// ---------------------------------------------------------------------------

/// Serialize a ring: magic, ncpu, count, then per sample `t_ns` and the ticks, little endian.
pub fn encode(ring: &[Sample]) -> Vec<u8> {
    let ncpu = ring.first().map_or(0, |s| s.ticks.len());
    let mut out = Vec::with_capacity(HEADER_LEN + ring.len() * (8 + 16 * ncpu));
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&(ncpu as u32).to_le_bytes());
    out.extend_from_slice(&(ring.len() as u32).to_le_bytes());
    for s in ring {
        out.extend_from_slice(&s.t_ns.to_le_bytes());
        for row in &s.ticks {
            for v in row {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    out
}

fn le_u32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn le_u64(b: &[u8]) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[..8]);
    u64::from_le_bytes(a)
}

/// Parse a ring. Short, garbled, oversized or inconsistent data gives `None`.
pub fn decode(bytes: &[u8]) -> Option<Vec<Sample>> {
    if bytes.len() < HEADER_LEN || bytes[..4] != MAGIC {
        return None;
    }
    let ncpu = le_u32(&bytes[4..8]) as usize;
    let count = le_u32(&bytes[8..12]) as usize;
    if count > RING_LEN || ncpu > MAX_CPUS || (count > 0 && ncpu == 0) {
        return None;
    }
    let sample_len = 8 + 16 * ncpu;
    if bytes.len() != HEADER_LEN + count * sample_len {
        return None;
    }
    let mut ring = Vec::with_capacity(count);
    let mut pos = HEADER_LEN;
    for _ in 0..count {
        let t_ns = le_u64(&bytes[pos..]);
        pos += 8;
        let mut ticks = Vec::with_capacity(ncpu);
        for _ in 0..ncpu {
            let mut row = [0u32; 4];
            for v in row.iter_mut() {
                *v = le_u32(&bytes[pos..]);
                pos += 4;
            }
            ticks.push(row);
        }
        ring.push(Sample { t_ns, ticks });
    }
    if ring.windows(2).any(|w| w[0].t_ns > w[1].t_ns) {
        return None;
    }
    Some(ring)
}

// ---------------------------------------------------------------------------
// Platform samplers
// ---------------------------------------------------------------------------

/// Parse the `cpuN` lines of `/proc/stat` into canonical ticks (see the module docs for the
/// field mapping). The aggregate `cpu` line is skipped. `None` when no core line exists.
pub fn parse_proc_stat(text: &str) -> Option<Vec<Ticks>> {
    let mut out = Vec::new();
    for line in text.lines() {
        let rest = match line.strip_prefix("cpu") {
            Some(r) if r.starts_with(|c: char| c.is_ascii_digit()) => r,
            _ => continue,
        };
        let mut f = [0u64; 8];
        let mut n = 0;
        for tok in rest.split_whitespace().skip(1).take(8) {
            f[n] = tok.parse().ok()?;
            n += 1;
        }
        if n < 4 {
            return None;
        }
        let [user, nice, system, idle, iowait, irq, softirq, steal] = f;
        let sys = system
            .wrapping_add(irq)
            .wrapping_add(softirq)
            .wrapping_add(steal);
        let mut row = [0u32; 4];
        row[USER] = user as u32;
        row[SYSTEM] = sys as u32;
        row[NICE] = nice as u32;
        row[IDLE] = idle.wrapping_add(iowait) as u32;
        out.push(row);
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

#[cfg(target_os = "linux")]
fn sample_ticks() -> io::Result<Vec<Ticks>> {
    let text = std::fs::read_to_string("/proc/stat")?;
    parse_proc_stat(&text)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no cpuN lines in /proc/stat"))
}

#[cfg(target_os = "macos")]
fn sample_ticks() -> io::Result<Vec<Ticks>> {
    let mut ncpu: libc::natural_t = 0;
    let mut info: libc::processor_info_array_t = std::ptr::null_mut();
    let mut count: libc::mach_msg_type_number_t = 0;
    // SAFETY: mach_host_self has no preconditions; host_processor_info writes the three
    // out-params only on success, and the buffer it allocates is released below.
    let kr = unsafe {
        #[allow(deprecated)]
        let host = libc::mach_host_self();
        libc::host_processor_info(
            host,
            libc::PROCESSOR_CPU_LOAD_INFO,
            &mut ncpu,
            &mut info,
            &mut count,
        )
    };
    if kr != 0 || info.is_null() {
        return Err(io::Error::other(format!(
            "host_processor_info failed: kern_return {kr}"
        )));
    }
    let mut out = Vec::with_capacity(ncpu as usize);
    for core in 0..ncpu as usize {
        let mut row = [0u32; 4];
        for (canonical, state) in [
            (USER, libc::CPU_STATE_USER),
            (SYSTEM, libc::CPU_STATE_SYSTEM),
            (NICE, libc::CPU_STATE_NICE),
            (IDLE, libc::CPU_STATE_IDLE),
        ] {
            // SAFETY: info holds ncpu * CPU_STATE_MAX (4) integers, and core < ncpu and
            // state < 4, so the offset stays inside the buffer.
            row[canonical] = unsafe { *info.add(core * 4 + state as usize) } as u32;
        }
        out.push(row);
    }
    // SAFETY: info and count came from the successful host_processor_info call above, for
    // this task; the buffer is not used afterwards.
    unsafe {
        #[allow(deprecated)]
        libc::vm_deallocate(
            libc::mach_task_self(),
            info as libc::vm_address_t,
            (count as usize * std::mem::size_of::<libc::integer_t>()) as libc::vm_size_t,
        );
    }
    Ok(out)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn sample_ticks() -> io::Result<Vec<Ticks>> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "per-core CPU ticks are implemented for macOS and Linux only",
    ))
}

/// `CLOCK_MONOTONIC` in nanoseconds (system-wide, immune to NTP jumps).
pub fn monotonic_ns() -> io::Result<u64> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: ts is a valid, writable timespec for the whole call.
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64)
}

/// Take a fresh reading of every core.
pub fn take_sample() -> io::Result<Sample> {
    let ticks = sample_ticks()?;
    let t_ns = monotonic_ns()?;
    Ok(Sample { t_ns, ticks })
}

// ---------------------------------------------------------------------------
// load.snap file
// ---------------------------------------------------------------------------

pub fn snap_path(dir: &Path) -> PathBuf {
    dir.join("load.snap")
}

pub fn lock_path(dir: &Path) -> PathBuf {
    dir.join("load.lock")
}

/// Read the ring; a missing, short or garbled file reads as empty.
pub fn read_snap(dir: &Path) -> Vec<Sample> {
    std::fs::read(snap_path(dir))
        .ok()
        .and_then(|b| decode(&b))
        .unwrap_or_default()
}

/// Atomic write: per-pid temp file in the same dir, then `rename`.
pub fn write_snap(dir: &Path, ring: &[Sample]) -> io::Result<()> {
    let tmp = dir.join(format!("load.snap.{}.tmp", std::process::id()));
    std::fs::write(&tmp, encode(ring))?;
    if let Err(e) = std::fs::rename(&tmp, snap_path(dir)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// Store `sample` when the newest stored one is at least 250 ms old and `load.lock` can be
/// taken without blocking. `Ok(false)`: nothing written (too recent, or lock busy).
pub fn try_append(dir: &Path, sample: Sample) -> io::Result<bool> {
    std::fs::create_dir_all(dir)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path(dir))?;
    if !try_flock(&lock)? {
        return Ok(false);
    }
    let ring = read_snap(dir);
    if !should_append(&ring, sample.t_ns) {
        return Ok(false);
    }
    write_snap(dir, &push_sample(&ring, sample))?;
    Ok(true)
}

/// Settling time of the synchronous sample: 250 ms plus 2 ms so the monotonic delta never
/// lands just under the 250 ms window.
const SYNC_WAIT: Duration = Duration::from_millis(252);

/// Measure the load, with the sampler and the wait injected (tests pass a fake clock).
///
/// Flow: read the ring, take a fresh sample, diff it. With `sync_wait` and no 250 ms
/// baseline, wait once and diff a second sample against the first (the heavy-job rule); a
/// light job passes `false` and gets `busy_cores = None` instead of waiting. Storing the
/// samples is best effort: a read-only dir or a busy `load.lock` never fails the reading.
pub fn measure_with(
    dir: &Path,
    sync_wait: bool,
    take: &mut dyn FnMut() -> io::Result<Sample>,
    wait: &mut dyn FnMut(Duration),
) -> io::Result<Load> {
    let ring = read_snap(dir);
    let fresh = take()?;
    let load = compute_load(&ring, &fresh);
    if load.busy_cores.is_some() || !sync_wait {
        if should_append(&ring, fresh.t_ns) {
            let _ = try_append(dir, fresh);
        }
        return Ok(load);
    }
    let ring_with_fresh = push_sample(&ring, fresh.clone());
    if should_append(&ring, fresh.t_ns) {
        let _ = try_append(dir, fresh);
    }
    wait(SYNC_WAIT);
    let second = take()?;
    let load = compute_load(&ring_with_fresh, &second);
    let _ = try_append(dir, second);
    Ok(load)
}

/// [`measure_with`] with the real sampler and `thread::sleep`.
pub fn measure(dir: &Path, sync_wait: bool) -> io::Result<Load> {
    measure_with(dir, sync_wait, &mut take_sample, &mut std::thread::sleep)
}

/// Take a sample and store it when due. A light job calls this when it finishes, so the
/// next caller has a baseline. Returns whether a sample was stored.
pub fn record_sample(dir: &Path) -> io::Result<bool> {
    try_append(dir, take_sample()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::temp_dir;

    const MS: u64 = 1_000_000;

    fn sample(t_ms: u64, rows: Vec<Ticks>) -> Sample {
        Sample {
            t_ns: t_ms * MS,
            ticks: rows,
        }
    }

    fn uniform(t_ms: u64, ncpu: usize, v: u32) -> Sample {
        sample(t_ms, vec![[v, 0, 0, v]; ncpu])
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn busy_fraction_counts_user_system_nice() {
        let old = [0, 0, 0, 0];
        assert_eq!(core_busy_fraction(&old, &[30, 10, 10, 50]), Some(0.5));
        assert_eq!(core_busy_fraction(&old, &[0, 0, 0, 0]), None);
        assert_eq!(core_busy_fraction(&old, &[0, 0, 0, 7]), Some(0.0));
    }

    #[test]
    fn deltas_survive_counter_wrap() {
        let old = [u32::MAX - 9, 0, 0, u32::MAX - 9];
        let new = [10, 0, 0, 10];
        // 20 busy and 20 idle ticks elapsed across the wrap.
        assert_eq!(core_busy_fraction(&old, &new), Some(0.5));
    }

    #[test]
    fn baseline_is_newest_at_least_min_age() {
        let ring = vec![
            uniform(100, 2, 1),
            uniform(500, 2, 2),
            uniform(900, 2, 3),
            uniform(1200, 2, 4),
        ];
        let now = 1300 * MS;
        assert_eq!(
            select_baseline(&ring, now, AGG_WINDOW_NS, 2).unwrap().t_ns,
            900 * MS
        );
        assert_eq!(
            select_baseline(&ring, now, CORE_WINDOW_NS, 2).unwrap().t_ns,
            100 * MS
        );
        // Exactly 250 ms old is old enough.
        assert_eq!(
            select_baseline(&ring, 1450 * MS, AGG_WINDOW_NS, 2)
                .unwrap()
                .t_ns,
            1200 * MS
        );
    }

    #[test]
    fn baseline_skips_future_and_foreign_core_counts() {
        // A baseline older than 5 s counts as missing (exactly 5 s still counts).
        let stale = vec![uniform(0, 2, 1)];
        assert!(select_baseline(&stale, 5000 * MS, AGG_WINDOW_NS, 2).is_some());
        assert!(select_baseline(&stale, 5001 * MS, AGG_WINDOW_NS, 2).is_none());
        assert!(select_baseline(&stale, 5001 * MS, CORE_WINDOW_NS, 2).is_none());
        let ring = vec![uniform(5000, 2, 1), uniform(100, 3, 1)];
        assert!(select_baseline(&ring, 1000 * MS, AGG_WINDOW_NS, 2).is_none());
        assert!(select_baseline(&[], 1000 * MS, AGG_WINDOW_NS, 2).is_none());
        let young = vec![uniform(900, 2, 1)];
        assert!(select_baseline(&young, 1000 * MS, AGG_WINDOW_NS, 2).is_none());
    }

    #[test]
    fn aggregate_is_busy_cores() {
        // Core 0 fully busy, core 1 idle over 100 ticks: 1.0 busy core out of 2.
        let a = sample(0, vec![[0, 0, 0, 0], [0, 0, 0, 0]]);
        let b = sample(1000, vec![[100, 0, 0, 0], [0, 0, 0, 100]]);
        assert!(close(aggregate_busy_cores(&a, &b).unwrap(), 1.0));
        assert_eq!(per_core_busy(&a, &b).unwrap(), vec![1.0, 0.0]);
        assert!(aggregate_busy_cores(&a, &a).is_none());
        assert!(per_core_busy(&a, &a).is_none());
        let c = sample(1000, vec![[1, 0, 0, 1]]);
        assert!(aggregate_busy_cores(&a, &c).is_none());
        assert!(per_core_busy(&a, &c).is_none());
    }

    #[test]
    fn load_follows_the_window_rules() {
        let now = sample(2000, vec![[60, 0, 0, 40]; 2]);
        // Empty ring: nothing can be read.
        let l = compute_load(&[], &now);
        assert_eq!(
            (l.ncpu, l.busy_cores.is_none(), l.per_core.is_none()),
            (2, true, true)
        );
        // Newest baseline only 100 ms old: still nothing.
        let young = vec![sample(1900, vec![[0, 0, 0, 0]; 2])];
        let l = compute_load(&young, &now);
        assert!(l.busy_cores.is_none() && l.per_core.is_none());
        // A 300 ms baseline gives the aggregate but skips the per-core check.
        let mid = vec![sample(1700, vec![[0, 0, 0, 0]; 2])];
        let l = compute_load(&mid, &now);
        assert!(close(l.busy_cores.unwrap(), 1.2));
        assert!(l.per_core.is_none());
        // A 1 s baseline gives both.
        let old = vec![
            sample(900, vec![[0, 0, 0, 0]; 2]),
            sample(1700, vec![[40, 0, 0, 40]; 2]),
        ];
        let l = compute_load(&old, &now);
        // 1700 ms baseline: 20 busy ticks of 20 on both cores = 2.0 busy cores.
        assert!(close(l.busy_cores.unwrap(), 2.0));
        assert_eq!(l.per_core.unwrap(), vec![0.6, 0.6]);
    }

    #[test]
    fn append_spacing_and_ring_cap() {
        let mut ring = Vec::new();
        assert!(should_append(&ring, 0));
        ring = push_sample(&ring, uniform(1000, 2, 1));
        assert!(!should_append(&ring, 1100 * MS));
        assert!(!should_append(&ring, 1249 * MS));
        assert!(should_append(&ring, 1250 * MS));
        for i in 0..8u64 {
            ring = push_sample(&ring, uniform(2000 + i * 300, 2, 2));
        }
        assert_eq!(ring.len(), RING_LEN);
        assert_eq!(ring.last().unwrap().t_ns, (2000 + 7 * 300) * MS);
        assert_eq!(ring.first().unwrap().t_ns, (2000 + 3 * 300) * MS);
    }

    #[test]
    fn push_drops_future_and_foreign_entries() {
        // After a reboot the stored t_ns exceeds the new clock.
        let stale = vec![uniform(900_000, 2, 1), uniform(100, 3, 1)];
        assert!(should_append(&stale, 1000 * MS));
        let ring = push_sample(&stale, uniform(1000, 2, 9));
        assert_eq!(ring.len(), 1);
        assert_eq!(ring[0].t_ns, 1000 * MS);
    }

    #[test]
    fn encode_decode_round_trip() {
        let ring = vec![
            sample(10, vec![[1, 2, 3, 4], [5, 6, 7, 8]]),
            sample(300, vec![[9, 10, 11, 12], [u32::MAX, 0, 1, 2]]),
        ];
        assert_eq!(decode(&encode(&ring)), Some(ring));
        assert_eq!(decode(&encode(&[])), Some(Vec::new()));
    }

    #[test]
    fn decode_rejects_bad_data() {
        let good = encode(&[uniform(10, 2, 1), uniform(300, 2, 2)]);
        assert!(decode(&good).is_some());
        assert!(decode(&[]).is_none());
        assert!(decode(&good[..good.len() - 1]).is_none());
        let mut longer = good.clone();
        longer.push(0);
        assert!(decode(&longer).is_none());
        let mut bad_magic = good.clone();
        bad_magic[0] = b'X';
        assert!(decode(&bad_magic).is_none());
        // Count above the ring length.
        let mut big = good.clone();
        big[8] = 9;
        assert!(decode(&big).is_none());
        // Timestamps going backwards.
        let back = encode(&[uniform(300, 2, 1), uniform(10, 2, 2)]);
        assert!(decode(&back).is_none());
        // Absurd core count.
        let mut huge = good;
        huge[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode(&huge).is_none());
    }

    #[test]
    fn proc_stat_fixture_maps_fields_by_name() {
        let text = "cpu  100 10 50 1000 20 3 2 1 0 0\n\
                    cpu0 40 5 20 400 10 1 1 0 0 0\n\
                    cpu1 60 5 30 600 10 2 1 1 0 0\n\
                    intr 12345 1 2 3\n\
                    ctxt 999\n";
        let rows = parse_proc_stat(text).unwrap();
        assert_eq!(rows.len(), 2);
        // user, system = 20 + 1 + 1 + 0, nice, idle = 400 + 10.
        assert_eq!(rows[0], [40, 22, 5, 410]);
        assert_eq!(rows[1], [60, 34, 5, 610]);
        // Old kernels print only four fields.
        assert_eq!(
            parse_proc_stat("cpu0 1 2 3 4\n").unwrap(),
            vec![[1, 3, 2, 4]]
        );
        assert!(parse_proc_stat("cpu  1 2 3 4\nintr 1\n").is_none());
        assert!(parse_proc_stat("").is_none());
        assert!(parse_proc_stat("cpu0 1 2 x 4\n").is_none());
    }

    #[test]
    fn snap_file_round_trip_and_garbage() {
        let dir = temp_dir("snap");
        assert!(read_snap(&dir).is_empty());
        let ring = vec![uniform(10, 2, 1)];
        write_snap(&dir, &ring).unwrap();
        assert_eq!(read_snap(&dir), ring);
        std::fs::write(snap_path(&dir), b"garbage").unwrap();
        assert!(read_snap(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn try_append_follows_spacing_and_lock() {
        let dir = temp_dir("append");
        assert!(try_append(&dir, uniform(1000, 2, 1)).unwrap());
        // 100 ms later: too recent.
        assert!(!try_append(&dir, uniform(1100, 2, 2)).unwrap());
        assert_eq!(read_snap(&dir).len(), 1);
        // load.lock held elsewhere: nothing is written, nothing blocks.
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .open(lock_path(&dir))
            .unwrap();
        assert!(try_flock(&lock).unwrap());
        assert!(!try_append(&dir, uniform(1500, 2, 3)).unwrap());
        assert_eq!(read_snap(&dir).len(), 1);
        drop(lock);
        assert!(try_append(&dir, uniform(1500, 2, 3)).unwrap());
        assert_eq!(read_snap(&dir).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn measure_uses_stored_baseline_without_waiting() {
        let dir = temp_dir("measure-fast");
        write_snap(&dir, &[sample(1000, vec![[0, 0, 0, 0]; 2])]).unwrap();
        let mut waited = false;
        let load = measure_with(
            &dir,
            true,
            &mut || Ok(sample(1400, vec![[10, 0, 0, 30]; 2])),
            &mut |_| waited = true,
        )
        .unwrap();
        assert!(!waited);
        assert!(close(load.busy_cores.unwrap(), 0.5));
        // 400 ms after the stored sample: the fresh one was stored too.
        assert_eq!(read_snap(&dir).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn measure_light_never_waits_and_leaves_a_baseline() {
        let dir = temp_dir("measure-light");
        let mut waited = false;
        let load = measure_with(
            &dir,
            false,
            &mut || Ok(sample(1000, vec![[1, 0, 0, 1]; 2])),
            &mut |_| waited = true,
        )
        .unwrap();
        assert!(!waited);
        assert!(load.busy_cores.is_none() && load.per_core.is_none());
        assert_eq!(read_snap(&dir).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn measure_heavy_takes_one_synchronous_sample() {
        let dir = temp_dir("measure-sync");
        let mut calls = 0u32;
        let mut waits = Vec::new();
        let load = measure_with(
            &dir,
            true,
            &mut || {
                let n = calls;
                calls += 1;
                // 252 ms apart; 10 busy and 10 idle ticks per core per call.
                Ok(sample(
                    1000 + u64::from(n) * 252,
                    vec![[10 * n, 0, 0, 10 * n]; 2],
                ))
            },
            &mut |d| waits.push(d),
        )
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(waits, vec![Duration::from_millis(252)]);
        assert!(close(load.busy_cores.unwrap(), 1.0));
        // No 1 s window yet: the per-core check is skipped.
        assert!(load.per_core.is_none());
        assert_eq!(read_snap(&dir).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn real_sampler_reads_every_core() {
        let a = take_sample().unwrap();
        assert!(!a.ticks.is_empty());
        let t0 = monotonic_ns().unwrap();
        let t1 = monotonic_ns().unwrap();
        assert!(t1 >= t0 && t0 > 0);
        let b = take_sample().unwrap();
        assert_eq!(a.ticks.len(), b.ticks.len());
        assert!(b.t_ns >= a.t_ns);
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn real_measure_heavy_reports_busy_cores_within_bounds() {
        let dir = temp_dir("measure-real");
        let load = measure(&dir, true).unwrap();
        let busy = load
            .busy_cores
            .expect("synchronous sample gives the aggregate");
        assert!(busy >= 0.0 && busy <= load.ncpu as f64 + 1e-9);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
