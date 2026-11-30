//! ME1's notification motion (decision M1), as pure functions of the time since the motion started and KDE's
//! animation factor. The numbers are the ones measured from the game's HUD movie in
//! docs/research-me-notifications.md section 1.4 (frame counts at 30 fps; frame 1 = time 0). Each curve is a table of
//! those measured points joined by straight lines, so it is monotonic and hits its ends exactly by construction.
//!
//! * `entry`: the slide in from the right edge (1.13 s, a long ease-out), the fade-in from a blue tint, the text's
//!   own later fade, and the one hairline glint.
//! * `exit`: the fade in place (about 3 s, slow start), drifting back to blue. No slide.
//! * `push`: how far the older rows have risen when a new one arrives (38.4 stage px over 0.3 s).
//!
//! The animation factor (System Settings > Animation speed, `common::anim`) stretches every duration: 2 = twice as
//! slow, 0 = no motion (each function returns its end state at once). It is a parameter, not read here, so the tests
//! never touch the shared global.
//!
//! Status (S2b): M1's FINAL motion is KWin's spring (`kde_*` at the end, re-exported from `normandy_common::spring`).
//! The ME1 `entry` / `exit` stay only for the ME1 previews (preview.rs motion sheets, card.rs's `Glint`); `push`,
//! `scaled` and `PUSH_S` are used by nothing but their own tests (dead, kept until the owner decides).

/// The entry lasts 34 frames (frame 1 .. frame 35, research 1.4).
pub const ENTRY_S: f64 = 34.0 / 30.0;
/// The fade-out runs frames 36 .. 126: 91 frames (research 1.4).
pub const EXIT_S: f64 = 91.0 / 30.0;
/// The rise of the older rows: 9 frames (research 1.4, "several at once").
pub const PUSH_S: f64 = 9.0 / 30.0;
/// The text's own fade: 24 frames (sprite 18).
pub const TEXT_FADE_S: f64 = 24.0 / 30.0;
/// The hairline glint: 28 frames (sprite 22).
pub const GLINT_S: f64 = 28.0 / 30.0;

/// How far right of its rest place the row starts, in stage px (1280 x 720), and its visible width at rest: the slide
/// covers 229.55 / 205.5 = 1.117 visible widths, so any shape starts just past the screen edge.
pub const ENTRY_DISTANCE_STAGE: f64 = 229.55;
pub const STRIP_VISIBLE_STAGE: f64 = 205.5;
/// How far each older row rises when a new one arrives, in stage px (the 32 px band plus a 6.4 px gap).
pub const PUSH_DISTANCE_STAGE: f64 = 38.4;

/// The slide's remaining offset in stage px by frame (research 1.4: 230, 187, 147, 119, 99, 84 ... 47 at frame 10 ...
/// 11.5 at frame 20 ... 1 at frame 30 ... 0 at rest, frame 35). Divided by the first value for a fraction.
const ENTRY_OFFSET: [(f64, f64); 10] = [
    (1.0, 230.0), (2.0, 187.0), (3.0, 147.0), (4.0, 119.0), (5.0, 99.0), (6.0, 84.0),
    (10.0, 47.0), (20.0, 11.5), (30.0, 1.0), (35.0, 0.0),
];
/// The row's alpha by frame (research 1.4: 0.19 at frame 2, 0.57 at 5, 0.79 at 10, 0.95 at 20, 1 at rest).
const ENTRY_ALPHA: [(f64, f64); 6] = [(1.0, 0.0), (2.0, 0.19), (5.0, 0.57), (10.0, 0.79), (20.0, 0.95), (35.0, 1.0)];
/// The fade-out's alpha by seconds after it starts (research 1.4: 0.95 at +0.5 s, 0.72 at +1.1, 0.38 at +1.8, 0.09
/// at +2.5, 0 at +2.9; the clip removes itself at frame 126, +3.03 s).
const EXIT_ALPHA: [(f64, f64); 7] = [(0.0, 1.0), (0.5, 0.95), (1.1, 0.72), (1.8, 0.38), (2.5, 0.09), (2.9, 0.0), (EXIT_S, 0.0)];

/// The glint's travel: 890 stage px right to left along the 420 px hairlines (research 1.4), i.e. 2.12 line lengths.
/// Where it starts is not measured; centring the sweep on the line's middle (from 1.56 to -0.56 line lengths) is our
/// guess.
const GLINT_FROM: f64 = 0.5 + 890.0 / 420.0 / 2.0;
const GLINT_TRAVEL: f64 = 890.0 / 420.0;

/// Linear interpolation in a table of (x, y) points sorted by x; clamped to the first and last y outside it.
fn table(points: &[(f64, f64)], x: f64) -> f64 {
    let (first, last) = (points[0], points[points.len() - 1]);
    if x <= first.0 {
        return first.1;
    }
    if x >= last.0 {
        return last.1;
    }
    for pair in points.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        if x <= x1 {
            return y0 + (y1 - y0) * (x - x0) / (x1 - x0);
        }
    }
    last.1
}

/// The motion's own time for wall time `t` at animation `factor`, or None when the factor switches motion off. A NaN
/// factor counts as 1 and a negative one as 0, as in `common::anim`.
fn local_time(t: f64, factor: f64) -> Option<f64> {
    let factor = if factor.is_nan() { 1.0 } else { factor.max(0.0) };
    (factor > 0.0).then(|| t.max(0.0) / factor)
}

/// The one-shot glint on the two hairlines while the row slides in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glint {
    /// Centre of the bright spot along the top hairline, in line lengths from its left end (moves linearly).
    pub top: f64,
    /// The same for the bottom hairline (moves eased).
    pub bottom: f64,
    /// The spot's opacity: it fades to transparent as it travels.
    pub alpha: f64,
}

/// One frame of the entry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    /// What is left of the slide, 1 (just past the screen edge) .. 0 (at rest). Multiply by the shape's travel.
    pub offset: f64,
    /// The whole row's opacity.
    pub alpha: f64,
    /// The text's opacity (on top of `alpha`): its own ease-in over 0.8 s.
    pub text_alpha: f64,
    /// How blue the row still is, 1 (ME1's pure blue colour transform) .. 0 (neutral). Not measured per frame; it
    /// follows the alpha (our guess: the transform and the alpha were keyed together).
    pub tint: f64,
    /// The glint, while it runs.
    pub glint: Option<Glint>,
}

impl Entry {
    /// The row at rest.
    pub const DONE: Entry = Entry { offset: 0.0, alpha: 1.0, text_alpha: 1.0, tint: 0.0, glint: None };
}

/// The entry `t` seconds after it started.
pub fn entry(t: f64, factor: f64) -> Entry {
    let Some(t) = local_time(t, factor) else { return Entry::DONE };
    if t >= ENTRY_S {
        return Entry::DONE;
    }
    let frame = 1.0 + t * 30.0;
    let alpha = table(&ENTRY_ALPHA, frame);
    let text = (t / TEXT_FADE_S).min(1.0);
    let glint = (t < GLINT_S).then(|| {
        let p = t / GLINT_S;
        let eased = 1.0 - (1.0 - p) * (1.0 - p);
        Glint { top: GLINT_FROM - GLINT_TRAVEL * p, bottom: GLINT_FROM - GLINT_TRAVEL * eased, alpha: 1.0 - p }
    });
    Entry {
        offset: table(&ENTRY_OFFSET, frame) / ENTRY_OFFSET[0].1,
        alpha,
        // research 1.4 says "an ease-in"; the curve is not measured, a square is our guess
        text_alpha: text * text,
        tint: 1.0 - alpha,
        glint,
    }
}

/// One frame of the exit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Exit {
    pub alpha: f64,
    /// Back toward blue as it fades (our guess, as for the entry: it follows the alpha).
    pub tint: f64,
    /// True once the row is gone (the window can close).
    pub done: bool,
}

/// The exit `t` seconds after the fade started.
pub fn exit(t: f64, factor: f64) -> Exit {
    let Some(t) = local_time(t, factor) else { return Exit { alpha: 0.0, tint: 1.0, done: true } };
    let alpha = table(&EXIT_ALPHA, t);
    Exit { alpha, tint: 1.0 - alpha, done: t >= EXIT_S }
}

/// How far the older rows have risen `t` seconds after a new row arrived, 0 .. 1 (multiply by the row pitch). ME1
/// gives each row an upward speed of 12 px per frame with friction 0.7 per frame: after k frames it has moved
/// 12 (1 - 0.7^k) / 0.3, which is 38.4 px at frame 9, where it stops.
pub fn push(t: f64, factor: f64) -> f64 {
    let Some(t) = local_time(t, factor) else { return 1.0 };
    let k = (t * 30.0).min(9.0);
    (1.0 - 0.7_f64.powf(k)) / (1.0 - 0.7_f64.powi(9))
}

/// A duration (one of the `*_S` constants) at animation `factor`: 0 when motion is off.
pub fn scaled(duration_s: f64, factor: f64) -> f64 {
    local_time(duration_s, factor).map_or(0.0, |_| duration_s * if factor.is_nan() { 1.0 } else { factor })
}

// ---- KWin's "Sliding notifications" (the original plan's motion, the HUD's popup::Style::Kde) ----
//
// The cards' final motion (M1). Since step S2b it is ONE copy in `normandy_common::spring`, shared with the HUD's
// media pop-up; these names only re-export it under the `kde_` prefix the previews and S3 use. Its tests live there.

pub use normandy_common::spring::{
    entry as kde_entry, entry_done as kde_entry_done, exit as kde_exit, exit_done as kde_exit_done, push as kde_push,
    PUSH_S as KDE_PUSH_S,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(end: f64) -> impl Iterator<Item = f64> {
        (0..=400).map(move |i| end * i as f64 / 400.0)
    }

    #[test]
    fn entry_ends_exact() {
        let start = entry(0.0, 1.0);
        assert_eq!(start.offset, 1.0);
        assert_eq!(start.alpha, 0.0);
        assert_eq!(start.text_alpha, 0.0);
        assert_eq!(start.tint, 1.0);
        assert!(start.glint.is_some());
        assert_eq!(entry(ENTRY_S, 1.0), Entry::DONE);
        assert_eq!(entry(10.0, 1.0), Entry::DONE);
    }

    #[test]
    fn entry_is_monotonic() {
        let mut last = entry(0.0, 1.0);
        for t in steps(ENTRY_S + 0.1) {
            let e = entry(t, 1.0);
            assert!(e.offset <= last.offset, "offset rises at {t}");
            assert!(e.alpha >= last.alpha, "alpha falls at {t}");
            assert!(e.text_alpha >= last.text_alpha, "text alpha falls at {t}");
            assert!(e.tint <= last.tint, "tint rises at {t}");
            if let (Some(g), Some(h)) = (e.glint, last.glint) {
                assert!(g.top <= h.top && g.bottom <= h.bottom && g.alpha <= h.alpha, "glint goes back at {t}");
            }
            last = e;
        }
    }

    #[test]
    fn entry_hits_the_measured_frames() {
        // frame 10 (t = 9/30 s): 47 px left of 230; frame 5: alpha 0.57
        assert!((entry(9.0 / 30.0, 1.0).offset - 47.0 / 230.0).abs() < 1e-9);
        assert!((entry(4.0 / 30.0, 1.0).alpha - 0.57).abs() < 1e-9);
        // about 57 % of the way after 0.13 s
        assert!((1.0 - entry(4.0 / 30.0, 1.0).offset - 0.57).abs() < 0.01);
    }

    #[test]
    fn exit_ends_exact_and_falls() {
        assert_eq!(exit(0.0, 1.0), Exit { alpha: 1.0, tint: 0.0, done: false });
        assert_eq!(exit(2.9, 1.0).alpha, 0.0);
        assert!(!exit(2.9, 1.0).done);
        assert!(exit(EXIT_S, 1.0).done);
        let mut last = 1.0;
        for t in steps(EXIT_S + 0.1) {
            let a = exit(t, 1.0).alpha;
            assert!(a <= last, "alpha rises at {t}");
            last = a;
        }
        assert!((exit(1.8, 1.0).alpha - 0.38).abs() < 1e-9);
    }

    #[test]
    fn push_rises_to_one_in_nine_frames() {
        assert_eq!(push(0.0, 1.0), 0.0);
        assert!((push(PUSH_S, 1.0) - 1.0).abs() < 1e-12);
        assert_eq!(push(5.0, 1.0), push(PUSH_S, 1.0));
        // the first frame moves 12 of the 38.4 px
        assert!((push(1.0 / 30.0, 1.0) * PUSH_DISTANCE_STAGE - 12.0).abs() < 0.05);
        let mut last = 0.0;
        for t in steps(0.5) {
            let p = push(t, 1.0);
            assert!(p >= last);
            last = p;
        }
    }

    #[test]
    fn the_factor_stretches_time() {
        for t in steps(ENTRY_S) {
            assert_eq!(entry(t * 2.0, 2.0), entry(t, 1.0));
            assert_eq!(entry(t * 0.5, 0.5), entry(t, 1.0));
        }
        for t in steps(EXIT_S) {
            assert_eq!(exit(t * 2.0, 2.0), exit(t, 1.0));
        }
        assert_eq!(push(PUSH_S, 2.0), push(PUSH_S / 2.0, 1.0));
        assert!((scaled(ENTRY_S, 2.0) - 2.0 * ENTRY_S).abs() < 1e-12);
    }

    #[test]
    fn factor_zero_is_instant() {
        assert_eq!(entry(0.0, 0.0), Entry::DONE);
        assert!(exit(0.0, 0.0).done);
        assert_eq!(exit(0.0, 0.0).alpha, 0.0);
        assert_eq!(push(0.0, 0.0), 1.0);
        assert_eq!(scaled(EXIT_S, 0.0), 0.0);
        // negative counts as off, NaN as normal speed
        assert_eq!(entry(0.0, -1.0), Entry::DONE);
        assert_eq!(entry(0.1, f64::NAN), entry(0.1, 1.0));
    }
}
