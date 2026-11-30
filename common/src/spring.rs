//! KWin's "Sliding notifications" motion, shared by the HUD's media pop-up (`popup::Style::Kde`) and the
//! notification cards (decision M1 in docs/plan-notifications.md). One copy, so both move exactly alike.
//!
//! KWin's effect (src/plugins/slidingnotifications in KWin) slides a popup in from the screen edge with a
//! critically damped spring (no overshoot) while its opacity follows a second, stiffer spring, and plays the same
//! thing backwards on the way out. The spring constants 900 and 2000 and the slide-distance rule are from its source,
//! not measured here. Older cards glide to their new slot on the slide's spring (`push`).
//!
//! Everything is a pure function of the time since the motion started, the slide distance and KDE's animation factor
//! (System Settings > Animation speed, `crate::anim`): 2 = twice as slow, 0 = no motion (each function returns its end
//! state at once). The factor is a parameter, not read here, so the tests never touch the shared global; a caller
//! that does its own time stretching (the HUD's `Tuning`) passes 1.

/// KWin's slide spring: constant 900, mass 1, so omega = sqrt(900) = 30 rad/s (critical damping, no overshoot).
pub const SLIDE_OMEGA: f64 = 30.0;
/// KWin's fade spring: constant 2000, so omega = sqrt(2000) rad/s, stiffer so the fade settles first.
pub const FADE_OMEGA: f64 = 44.721_359_549_995_79;
/// A slide counts as finished within this many pixels and a fade within this much.
pub const EPS_PX: f64 = 0.5;
pub const EPS_FADE: f64 = 0.01;
/// How long the older cards take to move up (or down) one slot, in the original plan: 0.3 s. The slide's spring has
/// 0.1 % left at that time.
pub const PUSH_S: f64 = 0.3;

/// A critically damped spring that starts at 1 and settles to 0: (1 + wt) e^(-wt). No overshoot.
pub fn spring_remaining(omega: f64, t: f64) -> f64 {
    let x = omega * t.max(0.0);
    (1.0 + x) * (-x).exp()
}

/// The motion's own time for wall time `t` at animation `factor`, or None when the factor switches motion off. A NaN
/// factor counts as 1 and a negative one as 0, as in `crate::anim`.
fn local_time(t: f64, factor: f64) -> Option<f64> {
    let factor = if factor.is_nan() { 1.0 } else { factor.max(0.0) };
    (factor > 0.0).then(|| t.max(0.0) / factor)
}

/// The slide-in `t` seconds after it started, at animation `factor`, over `width` px (the distance to the screen
/// edge): `(offset_px, alpha)`, the offset to the right of the resting place. Factor 0 = at rest at once.
pub fn entry(t: f64, width: f64, factor: f64) -> (f64, f64) {
    let Some(t) = local_time(t, factor) else { return (0.0, 1.0) };
    (width * spring_remaining(SLIDE_OMEGA, t), 1.0 - spring_remaining(FADE_OMEGA, t))
}

/// The slide-out: the same springs the other way (it moves away to the right and fades). Factor 0 = gone at once.
pub fn exit(t: f64, width: f64, factor: f64) -> (f64, f64) {
    let Some(t) = local_time(t, factor) else { return (width, 0.0) };
    (width * (1.0 - spring_remaining(SLIDE_OMEGA, t)), spring_remaining(FADE_OMEGA, t))
}

/// True once the slide-in has settled (slide within `EPS_PX` and fade within `EPS_FADE`).
pub fn entry_done(t: f64, width: f64, factor: f64) -> bool {
    let Some(t) = local_time(t, factor) else { return true };
    width * spring_remaining(SLIDE_OMEGA, t) < EPS_PX && spring_remaining(FADE_OMEGA, t) < EPS_FADE
}

/// True once the slide-out has finished (the same test; the window can close or go back under the windows).
pub fn exit_done(t: f64, width: f64, factor: f64) -> bool {
    entry_done(t, width, factor)
}

/// How far a card has moved to its new slot `t` seconds after the move began, 0 .. 1 (multiply by the pitch): the
/// slide's spring, so the older cards glide up when a new one arrives and drop when one leaves. Factor 0 = at once.
pub fn push(t: f64, factor: f64) -> f64 {
    let Some(t) = local_time(t, factor) else { return 1.0 };
    1.0 - spring_remaining(SLIDE_OMEGA, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f64 = 306.0;

    fn steps(end: f64) -> impl Iterator<Item = f64> {
        (0..=400).map(move |i| end * i as f64 / 400.0)
    }

    #[test]
    fn entry_is_monotonic_without_overshoot() {
        assert_eq!(entry(0.0, W, 1.0), (W, 0.0));
        let (mut last_off, mut last_alpha) = (W, 0.0);
        for t in steps(1.0) {
            let (off, alpha) = entry(t, W, 1.0);
            assert!(off <= last_off, "offset rises at {t}");
            assert!(off >= 0.0, "overshoot at {t}");
            assert!(alpha >= last_alpha, "alpha falls at {t}");
            assert!(alpha <= 1.0, "alpha overshoots at {t}");
            (last_off, last_alpha) = (off, alpha);
        }
        assert!(last_off < 1e-6 && last_alpha > 1.0 - 1e-6);
    }

    #[test]
    fn settles_in_about_a_quarter_second() {
        // the first instant the slide is within 0.5 px and the fade within 0.01: about 0.29 s at this width
        let t = (0..1000).map(|i| i as f64 / 1000.0).find(|&t| entry_done(t, W, 1.0)).unwrap();
        assert!((0.25..0.32).contains(&t), "settles at {t}");
        // the fade settles first
        assert!(spring_remaining(FADE_OMEGA, 0.15) < EPS_FADE);
        assert!(!entry_done(0.1, W, 1.0));
    }

    #[test]
    fn exit_is_the_entry_reversed() {
        assert_eq!(exit(0.0, W, 1.0), (0.0, 1.0));
        for t in steps(0.5) {
            let (eo, ea) = entry(t, W, 1.0);
            let (xo, xa) = exit(t, W, 1.0);
            assert!((eo + xo - W).abs() < 1e-9, "offsets are not mirrored at {t}");
            assert!((ea + xa - 1.0).abs() < 1e-9, "alphas are not mirrored at {t}");
            assert_eq!(entry_done(t, W, 1.0), exit_done(t, W, 1.0));
        }
        assert!(exit_done(0.4, W, 1.0));
    }

    #[test]
    fn push_glides_to_one_by_0_3_s() {
        assert_eq!(push(0.0, 1.0), 0.0);
        assert!(push(PUSH_S, 1.0) > 0.998);
        let mut last = 0.0;
        for t in steps(0.5) {
            let p = push(t, 1.0);
            assert!(p >= last && p <= 1.0);
            last = p;
        }
    }

    #[test]
    fn factor_scales_and_zero_is_instant() {
        for t in steps(0.4) {
            assert_eq!(entry(t * 2.0, W, 2.0), entry(t, W, 1.0));
            assert_eq!(exit(t * 0.5, W, 0.5), exit(t, W, 1.0));
            assert_eq!(push(t * 2.0, 2.0), push(t, 1.0));
        }
        assert!(!entry_done(0.29, W, 2.0));
        assert_eq!(entry(0.0, W, 0.0), (0.0, 1.0));
        assert!(entry_done(0.0, W, 0.0));
        assert_eq!(exit(0.0, W, 0.0), (W, 0.0));
        assert!(exit_done(0.0, W, 0.0));
        assert_eq!(push(0.0, 0.0), 1.0);
        // NaN counts as normal speed, a negative factor as off
        assert_eq!(entry(0.1, W, f64::NAN), entry(0.1, W, 1.0));
        assert_eq!(entry(0.1, W, -1.0), (0.0, 1.0));
        assert_eq!(exit(0.1, W, -1.0), (W, 0.0));
        assert_eq!(push(0.1, -1.0), 1.0);
    }
}
