//! KDE's global animation speed, for every animation in the Normandy programs.
//!
//! System Settings > Animation speed (General Behavior) writes `[KDE] AnimationDurationFactor` to kdeglobals:
//! 1.0 = normal, 0.5 = twice as fast, 2.0 = twice as slow, 0 = animations off. `kde_settings` already parses it;
//! this module keeps ONE cached copy of the factor so any code can ask "how long is this animation now?" without
//! reading files, and keeps it current when the file changes (`watch`).
//!
//! The rule for callers: an animation's duration is `ms(base)`, and when that is 0 (`is_off`) there is NO animation:
//! do not start a timer or tick, go straight to the end state. (Plasma itself rounds Kirigami's durations to at
//! least 1 ms because QML animators with 0 do not fire reliably; a hand-driven timer has no such problem, and
//! a 0 ms timer would still cost a wake-up and a frame, so 0 means "skip".)
//!
//! Plasma's own scaling (libplasma, src/declarativeimports/kirigamiplasmastyle/units.cpp at v6.8.2, lines 35-50):
//! longDuration = round(200 * factor), shortDuration = longDuration / 2, veryLongDuration = longDuration * 2.
//! The base values below are Kirigami's (kirigami v6.31.0, src/platform/units.cpp lines 40-43), i.e. at factor 1.

use std::sync::atomic::{AtomicU64, Ordering};

use gtk::gio;

use crate::kde_settings;

/// Kirigami.Units.veryLongDuration at normal speed (units.cpp:40).
pub const VERY_LONG_MS: u64 = 400;
/// Kirigami.Units.longDuration at normal speed (units.cpp:41).
pub const LONG_MS: u64 = 200;
/// Kirigami.Units.shortDuration at normal speed (units.cpp:42).
pub const SHORT_MS: u64 = 100;

/// The cached factor as `f64::to_bits`; `UNSET` (a NaN pattern `sanitize` never produces) until first use.
static FACTOR_BITS: AtomicU64 = AtomicU64::new(UNSET);
const UNSET: u64 = u64::MAX;

/// A factor that can be used: NaN becomes the default 1.0, negatives become 0 (off).
fn sanitize(factor: f64) -> f64 {
    if factor.is_nan() {
        1.0
    } else {
        factor.max(0.0)
    }
}

/// `base_ms` scaled by `factor`, rounded to whole milliseconds. 0 means "no animation".
pub fn ms_with(base_ms: u64, factor: f64) -> u64 {
    (base_ms as f64 * sanitize(factor)).round() as u64
}

/// The current factor: read from kdeglobals on first use, then kept by `refresh` / `set_factor` / `watch`.
pub fn factor() -> f64 {
    let bits = FACTOR_BITS.load(Ordering::Relaxed);
    if bits == UNSET {
        refresh()
    } else {
        f64::from_bits(bits)
    }
}

/// Overrides the cached factor (the tests use it; `watch` and `refresh` go through it too).
pub fn set_factor(factor: f64) {
    FACTOR_BITS.store(sanitize(factor).to_bits(), Ordering::Relaxed);
}

/// Re-reads the factor from kdeglobals and returns it.
pub fn refresh() -> f64 {
    let factor = sanitize(kde_settings::load().animation_factor);
    set_factor(factor);
    factor
}

/// `base_ms` at the current speed. 0 = animations are off (or the result rounds to nothing): skip the animation.
pub fn ms(base_ms: u64) -> u64 {
    ms_with(base_ms, factor())
}

/// True when animations are off (factor 0): every `ms` is 0.
pub fn is_off() -> bool {
    factor() <= 0.0
}

/// Keeps the cached factor current: re-reads it whenever kdeglobals changes (System Settings saves by renaming a
/// new file over it, which `kde_settings::watch` sees). Keep the returned monitors alive for as long as it should
/// follow. An animation already running keeps the duration it started with; the next one uses the new speed.
pub fn watch() -> Vec<gio::FileMonitor> {
    kde_settings::watch(|| {
        refresh();
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_speed_keeps_the_base_duration() {
        assert_eq!(ms_with(500, 1.0), 500);
        assert_eq!(ms_with(LONG_MS, 1.0), 200);
    }

    #[test]
    fn half_the_factor_is_twice_as_fast_and_double_is_twice_as_slow() {
        assert_eq!(ms_with(500, 0.5), 250);
        assert_eq!(ms_with(500, 2.0), 1000);
        assert_eq!(ms_with(SHORT_MS, 0.5), 50);
        assert_eq!(ms_with(VERY_LONG_MS, 2.0), 800);
    }

    #[test]
    fn factor_zero_means_no_animation_at_all() {
        assert_eq!(ms_with(500, 0.0), 0);
        assert_eq!(ms_with(VERY_LONG_MS, 0.0), 0);
    }

    #[test]
    fn durations_round_to_whole_milliseconds_and_tiny_factors_round_to_off() {
        assert_eq!(ms_with(100, 0.333), 33);
        assert_eq!(ms_with(100, 0.005), 1);
        assert_eq!(ms_with(100, 0.004), 0, "less than half a millisecond is off, not a 0 ms timer");
    }

    #[test]
    fn nonsense_factors_are_made_safe() {
        assert_eq!(ms_with(200, -1.0), 0, "a negative factor is off");
        assert_eq!(ms_with(200, f64::NAN), 200, "an unreadable factor is the default speed");
    }

    #[test]
    fn the_cached_factor_is_what_ms_and_is_off_use() {
        // one test owns the global, so parallel tests cannot disturb each other
        set_factor(2.0);
        assert_eq!(factor(), 2.0);
        assert_eq!(ms(LONG_MS), 400);
        assert!(!is_off());
        set_factor(0.0);
        assert_eq!(ms(LONG_MS), 0);
        assert!(is_off());
        set_factor(1.0);
        assert_eq!(ms(LONG_MS), 200);
    }
}
