//! RAM budget primitives for the governor (TRDD-AP4YKG3G, slice 1a).
//!
//! Pure helpers only: the byte cap, its cut into 256 MB tokens, the token count for an
//! estimate, the physical RAM of the host and the live footprint of a process. Nothing here
//! takes a lock, spawns a child or changes how a job runs; the gate and the supervisor will
//! call these in a later slice.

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
}
