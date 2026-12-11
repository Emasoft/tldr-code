//! Pure admission and duty formulas of the adaptive governor (spec G1 revision 2026-12-07).
//!
//! No clock, no file, no syscall: every function takes its inputs as arguments, so the
//! tests pin the formulas exactly.
//!
//! Notation: `ncpu` logical cores, `E` external load in cores (aggregate busy cores minus
//! the tldr CPU rate `R`), `T` threads held by tldr jobs (light slots included).

use std::sync::atomic::{AtomicUsize, Ordering};

/// Light-lane slots reserved inside the hard ceiling (never more than the ceiling itself).
pub const LIGHT_SLOT_TARGET: usize = 2;
/// Busy fraction below which a core counts as free for heavy admission.
pub const FREE_CORE_BUSY_BELOW: f64 = 0.45;
/// Highest duty (fraction of each period a job may run) and the cap of the restore step.
pub const DUTY_MAX: f64 = 0.5;
/// Lowest duty the back-off may reach.
pub const DUTY_MIN: f64 = 0.1;
/// Multiplier applied to the duty on back-off.
pub const BACKOFF_FACTOR: f64 = 0.8;
/// Amount added to the duty on restore.
pub const RESTORE_STEP: f64 = 0.05;

/// Tolerance for the float comparisons against the thresholds.
const EPS: f64 = 1e-9;

/// Process-wide ceiling override (0 = none), see [`set_max_workers`].
static MAX_WORKERS: AtomicUsize = AtomicUsize::new(0);

/// Lower the ceiling for this process (`TLDR_MAX_WORKERS`); 0 clears it. The override can
/// only LOWER the ceiling: there is no off switch and the 50%-of-machine ceiling cannot be
/// raised (see [`ceiling`]). Only the ceiling changes: the load formula keeps the real `ncpu`.
pub fn set_max_workers(n: usize) {
    MAX_WORKERS.store(n, Ordering::Relaxed);
}

/// Hard ceiling on tldr threads, light slots included: floor(ncpu / 2), never below 1 so a
/// heavy job always has a slot file to take (phase 2: phase 1 left no heavy slot at ceiling
/// 0 or 1). The `TLDR_MAX_WORKERS` override ([`set_max_workers`]) may only lower it, never
/// raise it above that value.
pub fn ceiling(ncpu: usize) -> usize {
    ceiling_with(ncpu, MAX_WORKERS.load(Ordering::Relaxed))
}

/// [`ceiling`] for an explicit override (0 = none); pure, so tests need not touch the global.
fn ceiling_with(ncpu: usize, max_workers: usize) -> usize {
    let machine = (ncpu / 2).max(1);
    match max_workers {
        0 => machine,
        n => n.min(machine),
    }
}

/// Slots reserved for the light lane: 2, but always leaving one heavy slot (phase 2: at
/// ceiling 2 the reserved 2 would have emptied the heavy partition).
pub fn light_slots(ncpu: usize) -> usize {
    LIGHT_SLOT_TARGET.min(ceiling(ncpu).saturating_sub(1))
}

/// Ceiling on heavy threads: the hard ceiling minus the reserved light slots.
/// Saturates at 0 on tiny machines; the progress rule still admits one heavy job there.
pub fn heavy_ceiling(ncpu: usize) -> usize {
    ceiling(ncpu).saturating_sub(light_slots(ncpu))
}

/// `E`: aggregate busy cores minus the tldr rate `R`, clamped at 0.
pub fn external_load(aggregate_busy_cores: f64, tldr_rate: f64) -> f64 {
    (aggregate_busy_cores - tldr_rate).max(0.0)
}

/// `free(x)`: number of cores whose busy fraction is below `x`.
pub fn free_cores(per_core_busy: &[f64], x: f64) -> usize {
    per_core_busy.iter().filter(|b| **b < x).count()
}

/// Threads currently held by tldr jobs, read from the slot files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Held {
    /// `T`: all held threads, light and heavy.
    pub total: usize,
    /// The heavy part of `T` (slots outside the light partition).
    pub heavy: usize,
}

/// Why a job was not admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denial {
    /// `T + 1` would pass the hard ceiling floor(ncpu / 2).
    Ceiling,
    /// `heavy + 1` would pass the heavy share of the ceiling.
    HeavyCeiling,
    /// `E + 0.5 * (T + 1) > 0.5 * ncpu - 0.5`.
    Load,
    /// `free(0.45) < 1`.
    NoFreeCore,
    /// The light lane has no free reserved slot.
    LightFull,
}

/// Outcome of an admission check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Admit,
    Deny(Denial),
}

impl Decision {
    pub fn is_admit(self) -> bool {
        self == Decision::Admit
    }
}

/// Heavy admission for one new thread (the turnstile holder admits at most one per tick).
///
/// * progress rule: with `T = 0` one heavy job is admitted whatever the load;
/// * progress rule, light jobs: with no heavy job held (heavy = 0) one heavy job is admitted whatever the load, after the two ceilings;
/// * hard ceiling: deny when `T + 1 > floor(ncpu / 2)`, whatever the load;
/// * heavy share: deny when `heavy + 1` passes `heavy_ceiling` (the slot partition keeps
///   the light slots free);
/// * load: admit while `E + 0.5 * (T + 1) <= 0.5 * ncpu - 0.5`;
/// * `per_core_busy` is `None` while no 1 s window exists: the `free(0.45) >= 1` check is
///   skipped and only the aggregate rule decides.
pub fn admit_heavy(ncpu: usize, e: f64, held: Held, per_core_busy: Option<&[f64]>) -> Decision {
    if held.total == 0 {
        return Decision::Admit;
    }
    if held.total + 1 > ceiling(ncpu) {
        return Decision::Deny(Denial::Ceiling);
    }
    if held.heavy + 1 > heavy_ceiling(ncpu) {
        return Decision::Deny(Denial::HeavyCeiling);
    }
    // why (TRDD-H5A8IN11): a light job holds a reserved light slot, so it must not stop the
    // progress guarantee. With light jobs running and no heavy job held, one heavy job is
    // admitted whatever the load, as with nothing held. The ceilings above still apply.
    if held.heavy == 0 {
        return Decision::Admit;
    }
    let lhs = e + 0.5 * (held.total as f64 + 1.0);
    let rhs = 0.5 * ncpu as f64 - 0.5;
    if lhs > rhs + EPS {
        return Decision::Deny(Denial::Load);
    }
    if let Some(busy) = per_core_busy {
        if free_cores(busy, FREE_CORE_BUSY_BELOW) < 1 {
            return Decision::Deny(Denial::NoFreeCore);
        }
    }
    Decision::Admit
}

/// Light-lane admission: the reserved slots are free by construction of the partition,
/// so only the reserved count limits it. It never looks at the load.
pub fn admit_light(ncpu: usize, light_held: usize) -> Decision {
    if light_held < light_slots(ncpu) {
        Decision::Admit
    } else {
        Decision::Deny(Denial::LightFull)
    }
}

/// New duty of a heavy supervisor after a 500 ms re-sample.
///
/// * `E + R > 0.5 * ncpu`: multiply by 0.8, floor 0.1;
/// * `E + R <= 0.5 * ncpu - 1`: add 0.05, cap 0.5;
/// * in between: hold.
///
/// The light lane never calls this: its duty stays fixed at 0.5.
pub fn adjust_duty(ncpu: usize, e: f64, r: f64, duty: f64) -> f64 {
    let load = e + r;
    let half = 0.5 * ncpu as f64;
    if load > half + EPS {
        (duty * BACKOFF_FACTOR).max(DUTY_MIN)
    } else if load <= half - 1.0 + EPS {
        (duty + RESTORE_STEP).min(DUTY_MAX)
    } else {
        duty
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NCPU: usize = 14;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn ceiling_and_partition() {
        assert_eq!(ceiling(14), 7);
        assert_eq!(ceiling(15), 7);
        assert_eq!(light_slots(14), 2);
        assert_eq!(heavy_ceiling(14), 5);
        assert_eq!(ceiling(2), 1);
        assert_eq!(light_slots(2), 0);
        assert_eq!(heavy_ceiling(2), 1);
        assert_eq!(ceiling(1), 1);
        assert_eq!(light_slots(1), 0);
        assert_eq!(heavy_ceiling(1), 1);
        assert_eq!(light_slots(4), 1);
        assert_eq!(heavy_ceiling(4), 1);
    }

    #[test]
    fn override_can_only_lower_the_ceiling() {
        assert_eq!(ceiling_with(14, 100), 7);
        assert_eq!(ceiling_with(14, 4), 4);
        assert_eq!(ceiling_with(14, 0), 7);
        assert_eq!(ceiling_with(2, 100), 1);
    }

    #[test]
    fn external_load_clamps_at_zero() {
        assert!(close(external_load(3.0, 1.0), 2.0));
        assert!(close(external_load(0.5, 1.0), 0.0));
    }

    #[test]
    fn free_core_count() {
        assert_eq!(free_cores(&[0.1, 0.44, 0.45, 1.0], 0.45), 2);
        assert_eq!(free_cores(&[], 0.45), 0);
    }

    // Spec worked example 1: ncpu = 14, one core pegged by another program (E = 1.0).
    // At T = 6, 1.0 + 0.5 * 7 = 4.5 <= 6.5: a seventh thread is admitted.
    #[test]
    fn worked_example_seventh_thread_admitted_at_t6() {
        let held = Held { total: 6, heavy: 4 };
        let mut busy = vec![0.3; NCPU];
        busy[0] = 1.0;
        assert_eq!(admit_heavy(NCPU, 1.0, held, Some(&busy)), Decision::Admit);
    }

    // Spec worked example 1, second half: at T = 7 the hard ceiling blocks whatever the load.
    #[test]
    fn worked_example_ceiling_blocks_at_t7_any_load() {
        let held = Held { total: 7, heavy: 5 };
        let idle = vec![0.0; NCPU];
        assert_eq!(
            admit_heavy(NCPU, 0.0, held, Some(&idle)),
            Decision::Deny(Denial::Ceiling)
        );
        assert_eq!(
            admit_heavy(NCPU, 0.0, held, None),
            Decision::Deny(Denial::Ceiling)
        );
    }

    #[test]
    fn heavy_share_blocks_even_below_hard_ceiling() {
        // 1 light + 5 heavy = 6 threads: T + 1 = 7 is allowed, heavy + 1 = 6 is not.
        let held = Held { total: 6, heavy: 5 };
        assert_eq!(
            admit_heavy(NCPU, 0.0, held, None),
            Decision::Deny(Denial::HeavyCeiling)
        );
    }

    #[test]
    fn progress_rule_admits_at_zero_regardless_of_load() {
        let held = Held::default();
        let busy = vec![1.0; NCPU];
        assert_eq!(admit_heavy(NCPU, 14.0, held, Some(&busy)), Decision::Admit);
        assert_eq!(admit_heavy(1, 5.0, held, Some(&[1.0])), Decision::Admit);
        assert_eq!(admit_heavy(2, 5.0, held, None), Decision::Admit);
    }

    #[test]
    fn load_rule_boundary() {
        // rhs = 6.5. E = 4, T = 4: 4 + 2.5 = 6.5 admitted (equal); T = 5: 7.0 denied.
        let a = Held { total: 4, heavy: 2 };
        assert_eq!(admit_heavy(NCPU, 4.0, a, None), Decision::Admit);
        let b = Held { total: 5, heavy: 3 };
        assert_eq!(
            admit_heavy(NCPU, 4.0, b, None),
            Decision::Deny(Denial::Load)
        );
    }

    #[test]
    fn no_free_core_denies_only_when_window_exists() {
        let held = Held { total: 2, heavy: 1 };
        let all_busy = vec![0.9; NCPU];
        assert_eq!(
            admit_heavy(NCPU, 0.0, held, Some(&all_busy)),
            Decision::Deny(Denial::NoFreeCore)
        );
        // No 1 s window yet: the aggregate rule alone decides.
        assert_eq!(admit_heavy(NCPU, 0.0, held, None), Decision::Admit);
        // A core at 0.44 is free.
        let mut one_free = vec![0.9; NCPU];
        one_free[3] = 0.44;
        assert_eq!(
            admit_heavy(NCPU, 0.0, held, Some(&one_free)),
            Decision::Admit
        );
        // A core at exactly 0.45 is not.
        one_free[3] = 0.45;
        assert_eq!(
            admit_heavy(NCPU, 0.0, held, Some(&one_free)),
            Decision::Deny(Denial::NoFreeCore)
        );
    }

    #[test]
    fn tiny_machine_saturates_without_panic() {
        // ncpu = 2: ceiling 1, heavy ceiling 0. T = 1 already at ceiling.
        let held = Held { total: 1, heavy: 1 };
        assert_eq!(
            admit_heavy(2, 0.0, held, None),
            Decision::Deny(Denial::Ceiling)
        );
        // ncpu = 1: ceiling 0, any T >= 1 is denied.
        assert_eq!(
            admit_heavy(1, 0.0, Held { total: 1, heavy: 0 }, None),
            Decision::Deny(Denial::Ceiling)
        );
    }

    #[test]
    fn light_lane_limited_only_by_reserved_slots() {
        assert_eq!(admit_light(NCPU, 0), Decision::Admit);
        assert_eq!(admit_light(NCPU, 1), Decision::Admit);
        assert_eq!(admit_light(NCPU, 2), Decision::Deny(Denial::LightFull));
        assert_eq!(admit_light(2, 1), Decision::Deny(Denial::LightFull));
        assert_eq!(admit_light(1, 0), Decision::Deny(Denial::LightFull));
    }

    #[test]
    fn backoff_multiplies_by_point_eight_with_floor() {
        // E + R = 7.5 > 7.
        assert!(close(adjust_duty(NCPU, 4.0, 3.5, 0.5), 0.4));
        assert!(close(adjust_duty(NCPU, 4.0, 3.5, 0.4), 0.32));
        assert!(close(adjust_duty(NCPU, 10.0, 3.5, 0.11), 0.1));
        assert!(close(adjust_duty(NCPU, 10.0, 3.5, 0.1), 0.1));
    }

    #[test]
    fn restore_adds_point_oh_five_with_cap() {
        // E + R = 5.0 <= 6.
        assert!(close(adjust_duty(NCPU, 1.5, 3.5, 0.3), 0.35));
        assert!(close(adjust_duty(NCPU, 1.5, 3.5, 0.48), 0.5));
        assert!(close(adjust_duty(NCPU, 1.5, 3.5, 0.5), 0.5));
    }

    #[test]
    fn hold_between_the_thresholds() {
        // 6 < E + R <= 7.
        assert!(close(adjust_duty(NCPU, 3.0, 3.5, 0.4), 0.4));
        assert!(close(adjust_duty(NCPU, 3.5, 3.5, 0.4), 0.4));
    }

    #[test]
    fn threshold_values_are_inclusive_where_the_spec_says() {
        // E + R == 7.0 is not "> 7": no back-off. E + R == 6.0 is "<= 6": restore.
        assert!(close(adjust_duty(NCPU, 3.5, 3.5, 0.4), 0.4));
        assert!(close(adjust_duty(NCPU, 2.5, 3.5, 0.4), 0.45));
    }

    // Spec worked example 2: at the ceiling, T = 7 threads at duty 0.5 give R = 3.5, and one
    // externally pegged core gives E = 1.0: E + R = 4.5 <= 7, so no back-off.
    #[test]
    fn worked_example_one_pegged_core_at_t7_no_backoff() {
        let r = 7.0 * 0.5;
        let e = 1.0;
        let duty = adjust_duty(NCPU, e, r, 0.5);
        assert!(close(duty, 0.5));
        // And a lower duty is restored, never reduced, in the same situation.
        assert!(adjust_duty(NCPU, e, r, 0.3) > 0.3);
    }

    #[test]
    fn heavy_progress_rule_ignores_light_jobs() {
        let held = Held { total: 2, heavy: 0 };
        let busy = vec![0.95; NCPU];
        assert_eq!(admit_heavy(NCPU, 13.0, held, Some(&busy)), Decision::Admit);
    }

    #[test]
    fn heavy_progress_rule_still_obeys_the_ceiling() {
        assert_eq!(
            admit_heavy(2, 0.0, Held { total: 1, heavy: 0 }, None),
            Decision::Deny(Denial::Ceiling)
        );
        assert_eq!(
            admit_heavy(NCPU, 0.0, Held { total: 7, heavy: 0 }, None),
            Decision::Deny(Denial::Ceiling)
        );
    }

    #[test]
    fn heavy_progress_rule_needs_no_heavy_held() {
        assert_eq!(
            admit_heavy(NCPU, 13.0, Held { total: 3, heavy: 1 }, None),
            Decision::Deny(Denial::Load)
        );
    }
}
