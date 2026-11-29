//! The open / close animation of the sheet: the maths and the state machine, with no GTK in it (so it is unit-tested).
//!
//! The sheet is a SCROLL that slides up from under the screen and unfolds. The rolled-up scroll (the top part resting on
//! the bottom part, the content hidden) starts entirely BELOW the bottom edge of the screen, SLIDES UP until its bottom part
//! is at its final place, and the top part rises off the bottom part revealing the middle (the panel interior with the tiles
//! and cards). Parts and middle are only translated and clipped, never scaled. One number drives both, the PROGRESS `p`
//! (0 = hidden below the screen, 1 = the sheet at rest), and two pure functions split it into the two movements:
//! `slide(p)` (the first 80 %) and `unfold(p)` (the last 55 %); they overlap between 45 % and 80 %, so the motion never stops
//! between them.
//!
//! `p` runs LINEARLY with time, and each movement eases on its own (cubic ease-out inside its own window): the slide and
//! the unfold get EQUAL time, so the slide up from under the screen is as unhurried as the unfold (owner, 2026-11-21:
//! with one ease-out over the whole of `p` the slide was squeezed into the first ~82 ms of the opening and the last ~41 ms
//! of the closing). Closing runs `p` back to 0 at twice the speed, so it is the exact reverse (the top part folds down
//! onto the bottom part, then the scroll slides off the screen). A toggle half-way reverses from the current `p`, hence
//! from the current state of both movements. The game-over backdrop's alpha (when the owner asks for it with
//! `backdrop = gameover`) follows `p`.
//!
//! The durations are the base times below multiplied by KDE's animation speed (System Settings > General Behavior >
//! Animation speed; `kde_settings` `animation_factor`): 0 = animations off, the launcher appears and disappears at once.
//! A change of the factor applies from the next show or hide on (a fold in progress finishes at the speed it started).
//!
//! Time comes from the GTK frame clock (`frame_time`, microseconds), handed to `Anim::tick`; the clock of a segment is
//! latched at the FIRST tick after it starts, so the time a map takes (the compositor's configure) is not eaten from the
//! animation.

/// Opening at KDE's normal speed, ms: the slide gets 448 ms (80 % of it) and the unfold 308 ms (the last 55 %).
/// The slide was slowed (owner, 2026-11-21): in ~300 ms with a cubic ease it came out from under the screen edge in a few
/// frames and read as squashed against the border rather than sliding.
pub const OPEN_MS: f64 = 560.0;
/// Closing from a fully open sheet at KDE's normal speed, ms: the same movements backwards, a little quicker than the
/// opening but no longer half of it (the slide down must read as a slide too). A fold that starts part-way takes
/// proportionally less.
pub const CLOSE_MS: f64 = 400.0;
/// The slide covers progress 0 .. `SLIDE_END`, the unfold `UNFOLD_START` .. 1. The unfold starts PART-WAY through the
/// slide (owner, 2026-11-21): at 56 % of the slide's time, when the eased slide has ~19 % of its climb left, so the top
/// part begins to lift while the scroll is still visibly rising.
pub const SLIDE_END: f64 = 0.80;
pub const UNFOLD_START: f64 = 0.45;

/// The slide's progress (0 = below the screen, 1 = the bottom part at its place) at overall progress `p`: eased on its own,
/// with a QUADRATIC ease-out (starts at twice its average speed, not three times like the cubic), so it glides out from
/// under the screen edge instead of jumping out.
pub fn slide(p: f64) -> f64 {
    ease_out_quad((p / SLIDE_END).clamp(0.0, 1.0))
}

/// Quadratic ease-out at `t` (0..1): 0 -> 1, strictly increasing, no overshoot, ending flat; gentler start than `ease_out`.
pub fn ease_out_quad(t: f64) -> f64 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u
}

/// The unfold's progress (0 = rolled up, 1 = the top part at its place) at overall progress `p`: eased on its own.
pub fn unfold(p: f64) -> f64 {
    ease_out(((p - UNFOLD_START) / (1.0 - UNFOLD_START)).clamp(0.0, 1.0))
}
/// A segment that starts closer than this to its end still takes this share of its full time (no instant blink).
const MIN_SHARE: f64 = 0.25;

/// The opening ease at `t` (0..1): cubic ease-out, 0 -> 1, strictly increasing, no overshoot, ending flat.
pub fn ease_out(t: f64) -> f64 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

/// The mirror of `ease_out`: cubic ease-in, 0 -> 1, strictly increasing, no overshoot, starting flat. Unused since the
/// close runs the eased movements backwards (kept, tested, for a future close that eases differently).
#[cfg(test)]
pub fn ease_in(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * t
}

/// A usable animation factor: KDE's value, 1 when it is not a number.
fn sane_factor(f: f64) -> f64 {
    if f.is_finite() { f.max(0.0) } else { 1.0 }
}

/// Where the window is in its life. `Hidden` is the only phase in which the window is unmapped; the sheet is on screen (and
/// the keyboard and pointer are the launcher's) in `Opening` and `Open`; `Closing` already gave both back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Hidden,
    Opening,
    Open,
    Closing,
}

/// What a tick changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tick {
    /// Still moving.
    Running,
    /// Opening finished (now `Open`).
    Opened,
    /// Closing finished (now `Hidden`: the caller unmaps the window).
    Closed,
    /// Nothing is moving.
    Idle,
}

/// The animation state: the phase, the progress it started from, its clock and its length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anim {
    phase: Phase,
    /// The progress the current segment started from (0 for a show from hidden, the current value when a toggle reverses).
    from: f64,
    /// The frame-clock time (us) of the segment's first tick; None until that tick.
    start_us: Option<i64>,
    /// The length of the current segment, ms (fixed when it began, from the factor of that moment).
    duration_ms: f64,
    progress: f64,
    /// KDE's animation speed factor: 1 = normal, 0 = off, 2 = twice as slow.
    factor: f64,
}

impl Default for Anim {
    fn default() -> Self {
        Self::new()
    }
}

impl Anim {
    pub fn new() -> Self {
        Self { phase: Phase::Hidden, from: 0.0, start_us: None, duration_ms: 0.0, progress: 0.0, factor: 1.0 }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The sheet is moving (so ticks are needed and clicks are ignored).
    pub fn moving(&self) -> bool {
        matches!(self.phase, Phase::Opening | Phase::Closing)
    }

    /// The overall progress now: 0 = hidden below the screen, 1 = at rest (the program reads `slide` and `unfold`).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn progress(&self) -> f64 {
        self.progress
    }

    /// How far the slide is now (0 = below the screen, 1 = in place) and how far the unfold is (0 = rolled up, 1 = open).
    pub fn slide(&self) -> f64 {
        slide(self.progress)
    }

    pub fn unfold(&self) -> f64 {
        unfold(self.progress)
    }

    /// The speed factor (1 = KDE's normal speed, 0 = no animations).
    #[cfg_attr(not(test), allow(dead_code))] // the program only sets it; the tests read it back
    pub fn factor(&self) -> f64 {
        self.factor
    }

    /// Takes KDE's animation speed factor; it applies from the next segment on.
    pub fn set_factor(&mut self, factor: f64) {
        self.factor = sane_factor(factor);
    }

    /// The backdrop's opacity factor: the progress (0..1).
    pub fn alpha(&self) -> f64 {
        self.progress.clamp(0.0, 1.0)
    }

    /// Starts opening when hidden (from the rolled-up scroll); when closing, turns around from the current progress. True
    /// when something moves (a tick clock is needed). With the factor 0 a show from hidden is `Open` at once and this is false.
    pub fn show(&mut self) -> bool {
        match self.phase {
            Phase::Hidden => self.begin(Phase::Opening, 0.0),
            Phase::Closing => self.begin(Phase::Opening, self.progress),
            Phase::Opening | Phase::Open => false,
        }
    }

    /// Starts closing from the current progress (from rest, or part-way through an opening). True when something moves;
    /// with the factor 0 the phase is `Hidden` at once and this is false (the caller unmaps).
    pub fn hide(&mut self) -> bool {
        match self.phase {
            Phase::Opening | Phase::Open => self.begin(Phase::Closing, self.progress),
            Phase::Hidden | Phase::Closing => false,
        }
    }

    /// Unmaps at once, with no fold (the window was destroyed or lost). Keeps the factor.
    pub fn reset(&mut self) {
        *self = Self { factor: self.factor, ..Self::new() };
    }

    fn begin(&mut self, phase: Phase, from: f64) -> bool {
        self.start_us = None;
        if self.factor <= 0.0 {
            // animations off: the end state at once
            let open = phase == Phase::Opening;
            self.phase = if open { Phase::Open } else { Phase::Hidden };
            self.from = if open { 1.0 } else { 0.0 };
            self.progress = self.from;
            self.duration_ms = 0.0;
            return false;
        }
        self.phase = phase;
        self.from = from;
        self.progress = from;
        // a segment that starts part-way has only the rest to cover (but never blinks)
        self.duration_ms = match phase {
            Phase::Opening => OPEN_MS * (1.0 - from).clamp(MIN_SHARE, 1.0),
            _ => CLOSE_MS * from.clamp(MIN_SHARE, 1.0),
        } * self.factor;
        true
    }

    /// Moves the animation to the frame time `now_us` (the GTK frame clock's `frame_time`).
    pub fn tick(&mut self, now_us: i64) -> Tick {
        if !self.moving() {
            return Tick::Idle;
        }
        let start = *self.start_us.get_or_insert(now_us);
        let ms = (now_us - start).max(0) as f64 / 1000.0;
        let t = ms / self.duration_ms;
        // linear in time: the easing lives in `slide` and `unfold`, one per movement
        match self.phase {
            Phase::Opening => {
                self.progress = self.from + (1.0 - self.from) * t.min(1.0);
                if t >= 1.0 {
                    self.progress = 1.0;
                    self.phase = Phase::Open;
                    return Tick::Opened;
                }
            }
            _ => {
                self.progress = self.from * (1.0 - t.min(1.0));
                if t >= 1.0 {
                    self.progress = 0.0;
                    self.phase = Phase::Hidden;
                    return Tick::Closed;
                }
            }
        }
        Tick::Running
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Wheel scrolling, as Kickoff does it: Kirigami's WheelHandler (kirigami 6.31 src/wheelhandler.cpp 543-625; Kickoff sets
// `verticalStepSize: 20 * Qt.styleHints.wheelScrollLines`, KickoffGridView.qml / KickoffListView.qml).

/// Kirigami.Units.longDuration at KDE's normal animation speed, ms (libplasma scales it by the animation factor).
pub const KIRIGAMI_LONG_MS: f64 = 200.0;

/// How far one wheel notch (120 units of angle delta) scrolls: 20 px per "wheel scroll line" (KDE's WheelScrollLines).
pub fn wheel_step(scroll_lines: f64) -> f64 {
    20.0 * scroll_lines
}

/// How long Kirigami animates a scroll of `abs_change` logical px (OutCubic): proportional to the change, one notch
/// (`step`) taking longDuration; at least 3 frames of 60 Hz (50 ms) and at most longDuration; none for a change of 2
/// device px or less, nor when it would last 2 frames or less at `refresh_hz`, nor with animations off (`factor` 0).
pub fn wheel_scroll_ms(abs_change: f64, step: f64, factor: f64, refresh_hz: f64, device_scale: f64) -> f64 {
    if factor <= 0.0 || step <= 0.0 || abs_change * device_scale <= 2.0 {
        return 0.0;
    }
    // libplasma: longDuration = round(200 x factor), never under 1 ms
    let long = (KIRIGAMI_LONG_MS * factor).round().max(1.0);
    let three_frames = (1000.0_f64 / 60.0 * 3.0).ceil();
    let duration = three_frames.max((abs_change * long / step).round().min(long));
    let two_frames = (1000.0 / refresh_hz.max(1.0) * 2.0).ceil();
    if duration <= two_frames { 0.0 } else { duration }
}

/// How far a touchpad movement of `dy` surface px scrolls in Kickoff: Qt on Wayland reports a finger-source axis as an
/// angle of 12 x the pixels (qtwayland qwaylandinputdevice.cpp `FrameData::angleDelta`), and Kirigami scrolls angle / 120
/// x its step, so `dy` x step / 10 (6 x with KDE's default 3 lines, step 60).
pub fn touchpad_change(dy: f64, step: f64) -> f64 {
    dy * step / 10.0
}

/// A touch drag only scrolls once the finger has moved this far (logical px): Qt's default startDragDistance, so a tap
/// still launches and a long press still opens the menu.
pub const TOUCH_DRAG_THRESHOLD: f64 = 10.0;
/// A touch flick's coast, as a Qt Quick Flickable (Kickoff's views are Flickables): deceleration (px/s^2) and the fastest
/// flick (px/s), Qt's defaults.
pub const FLICK_DECELERATION: f64 = 1500.0;
pub const FLICK_MAX_VELOCITY: f64 = 2500.0;

/// A touch flick released at `velocity` (px/s, + = down): the list coasts like a Flickable's (constant deceleration,
/// OutQuad), stopping at the ends of the list.
pub fn flick_to(pos: f64, max: f64, velocity: f64) -> Option<(f64, f64)> {
    coast_to(pos, max, velocity.clamp(-FLICK_MAX_VELOCITY, FLICK_MAX_VELOCITY), FLICK_DECELERATION)
}

/// Kirigami's touchpad inertia (wheelhandler.cpp `startInertiaScrolling`): when a touchpad swipe ends, the list coasts on
/// at the swipe's speed x 2.5, decelerating at 4000 x 2.5 px/s^2 (OutQuad), stopping at the ends of the list (the time
/// cut to the part of the coast actually played). From scroll position `pos` (0..=`max`) and the release `velocity`
/// (px/s, + = down): Some((target, ms)), None when there is nothing to coast.
pub fn inertia_to(pos: f64, max: f64, velocity: f64) -> Option<(f64, f64)> {
    const SPEED: f64 = 2.5;
    coast_to(pos, max, velocity * SPEED, 4000.0 * SPEED)
}

/// A coast at constant `deceleration` from `pos` at velocity `v` (px/s): its target (cut at 0 and `max`) and its time in
/// ms (the share of the coast played, on the OutQuad curve it follows). None when nothing would move.
fn coast_to(pos: f64, max: f64, v: f64, deceleration: f64) -> Option<(f64, f64)> {
    let time = (v / deceleration).abs();
    let end = pos + time * v / 2.0;
    let bounded = end.clamp(0.0, max.max(0.0));
    if time <= 0.0 || (bounded - pos).abs() < 0.5 {
        return None;
    }
    // the share of the coast that is played, and its time on the OutQuad curve (inverted: t = 1 - sqrt(1 - share))
    let share = ((bounded - pos) / (end - pos)).clamp(0.0, 1.0);
    Some((bounded, time * (1.0 - (1.0 - share).sqrt()) * 1000.0))
}

/// One full turn of an emblem at normal speed: Kirigami's veryLongDuration (400 ms), times KDE's animation factor.
pub const SPIN_ONCE_MS: u64 = normandy_common::anim::VERY_LONG_MS;
/// One turn while it spins on (the sort menu is open): slower, three times that.
pub const SPIN_TURN_MS: u64 = 3 * normandy_common::anim::VERY_LONG_MS;

/// A bar emblem's spin: at rest, ONE full turn (a click on the left emblem), or turning on and on (while the sort menu of
/// the right one is open) until told to stop, which finishes the turn it is in, so the emblem always comes to rest upright.
/// Times come from the frame clock (`tick`); a duration of 0 (KDE's animations off) never starts anything: the emblem
/// simply stays still, which is what "instant" means for a turn that ends where it began.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Spin {
    #[default]
    Rest,
    /// One turn of `ms`, eased in and out; `start_us` is set by the first tick.
    Once { start_us: Option<i64>, ms: f64 },
    /// A turn every `ms`, steadily; `stop_at` (in turns) is set once a stop was asked for: the next whole turn.
    On { start_us: Option<i64>, ms: f64, stop: bool, stop_at: Option<f64> },
}

impl Spin {
    /// A click: one turn of `ms` (0: none). A spin already going is left as it is (one turn per click from rest). True when
    /// something now moves.
    pub fn once(&mut self, ms: u64) -> bool {
        if *self == Spin::Rest && ms > 0 {
            *self = Spin::Once { start_us: None, ms: ms as f64 };
        }
        self.moving()
    }

    /// Turn on and on, a turn every `ms` (0: not at all). A single turn going on becomes the steady spin. True when
    /// something now moves.
    pub fn spin_on(&mut self, ms: u64) -> bool {
        if ms == 0 {
            return self.moving();
        }
        if !matches!(self, Spin::On { stop: false, .. }) {
            *self = Spin::On { start_us: None, ms: ms as f64, stop: false, stop_at: None };
        }
        true
    }

    /// Stop spinning on: the turn it is in is finished (at rest at once when it never started). A single turn is let run.
    pub fn stop(&mut self) {
        match self {
            Spin::On { start_us: None, .. } => *self = Spin::Rest,
            Spin::On { stop, .. } => *stop = true,
            _ => {}
        }
    }

    pub fn moving(&self) -> bool {
        *self != Spin::Rest
    }

    /// The angle (radians, 0..2 pi) at the frame clock's `now_us`, moving to rest when the turn is over.
    pub fn tick(&mut self, now_us: i64) -> f64 {
        use std::f64::consts::TAU;
        match self {
            Spin::Rest => 0.0,
            Spin::Once { start_us, ms } => {
                let start = *start_us.get_or_insert(now_us);
                let t = ((now_us - start) as f64 / 1000.0 / *ms).clamp(0.0, 1.0);
                if t >= 1.0 {
                    *self = Spin::Rest;
                    return 0.0;
                }
                // ease in and out (InOutCubic): it gathers speed and settles
                let e = if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 };
                TAU * e
            }
            Spin::On { start_us, ms, stop, stop_at } => {
                let start = *start_us.get_or_insert(now_us);
                let turns = (now_us - start) as f64 / 1000.0 / *ms;
                if *stop && stop_at.is_none() {
                    *stop_at = Some(turns.ceil().max(1.0));
                }
                if stop_at.is_some_and(|end| turns >= end) {
                    *self = Spin::Rest;
                    return 0.0;
                }
                TAU * turns.fract()
            }
        }
    }
}

/// How long a pin takes to slide aside while another is dragged at normal speed: Kirigami's longDuration (200 ms), times
/// KDE's animation factor (`normandy_common::anim::ms`).
pub const PIN_SLIDE_MS: u64 = normandy_common::anim::LONG_MS;
/// A mouse drag on a pin starts after the pointer moved this far (logical px), so a click still launches (GTK's own
/// drag threshold, gtk-dnd-drag-threshold, is 8 too).
pub const PIN_DRAG_THRESHOLD: f64 = 8.0;

/// A pin tile sliding to its new cell while another pin is dragged (the gap opens under the pointer): from where it was
/// to `to`, OutCubic, over `ms`. A new target while it moves starts from where it is then, so it never jumps. `ms` 0
/// (animations off) puts it there at once. Times are the frame clock's (`pos`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    from: (f64, f64),
    to: (f64, f64),
    /// Set by the first `pos` after a new target.
    start_us: Option<i64>,
    ms: f64,
    /// Where `pos` last put it (a new target starts from here).
    last: (f64, f64),
}

impl Slide {
    /// At rest at `at`.
    pub fn at(at: (f64, f64)) -> Self {
        Slide { from: at, to: at, start_us: None, ms: 0.0, last: at }
    }

    /// Head for `to` in `ms` (from where it is now); the same target again changes nothing.
    pub fn retarget(&mut self, to: (f64, f64), ms: u64) {
        if to == self.to {
            return;
        }
        self.from = self.last;
        self.to = to;
        self.start_us = None;
        self.ms = ms as f64;
        if ms == 0 {
            self.from = to;
            self.last = to;
        }
    }

    /// Where it is at the frame clock's `now_us`.
    pub fn pos(&mut self, now_us: i64) -> (f64, f64) {
        if self.from == self.to || self.ms <= 0.0 {
            self.from = self.to;
            self.last = self.to;
            return self.to;
        }
        let start = *self.start_us.get_or_insert(now_us);
        let t = ((now_us - start) as f64 / 1000.0 / self.ms).clamp(0.0, 1.0);
        let e = 1.0 - (1.0 - t).powi(3);
        self.last = (self.from.0 + (self.to.0 - self.from.0) * e, self.from.1 + (self.to.1 - self.from.1) * e);
        if t >= 1.0 {
            self.from = self.to;
            self.last = self.to;
        }
        self.last
    }

    /// Still on its way.
    #[cfg_attr(not(test), allow(dead_code))] // the drag's tick runs while the drag lasts; the tests read it
    pub fn moving(&self) -> bool {
        self.from != self.to
    }
}

/// What the draw function cost during one animation (logged when it ends, so the per-frame cost can be read off the log).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    frames: u32,
    sum_ms: f64,
    max_ms: f64,
}

impl Stats {
    /// Adds one frame's draw time.
    pub fn add(&mut self, ms: f64) {
        self.frames += 1;
        self.sum_ms += ms;
        self.max_ms = self.max_ms.max(ms);
    }

    /// "N frames, draw avg X ms, max Y ms", or None when nothing was drawn.
    pub fn summary(&self) -> Option<String> {
        (self.frames > 0).then(|| format!("{} frames, draw avg {:.2} ms, max {:.2} ms", self.frames, self.sum_ms / self.frames as f64, self.max_ms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use normandy_common::anim::ms_with;
    use std::f64::consts::{PI, TAU};

    #[test]
    fn a_click_spins_the_emblem_once_and_it_comes_to_rest_upright() {
        let mut s = Spin::default();
        let ms = ms_with(SPIN_ONCE_MS, 1.0);
        assert_eq!(ms, 400, "about 400 ms at KDE's normal speed");
        assert!(s.once(ms), "it moves");
        assert_eq!(s.tick(1_000_000), 0.0, "the first frame starts the clock");
        assert!((s.tick(1_200_000) - PI).abs() < 1e-9, "half way: half a turn (eased in and out)");
        assert!(s.tick(1_100_000) < PI / 2.0, "slow at the start");
        let before = s;
        s.once(ms);
        assert_eq!(s, before, "one turn per click from rest");
        assert_eq!(s.tick(1_400_000), 0.0, "a full turn later: upright");
        assert_eq!(s, Spin::Rest, "and at rest");
        assert!(s.once(ms), "the next click turns it again");
    }

    #[test]
    fn with_animations_off_nothing_turns() {
        let mut s = Spin::default();
        assert!(!s.once(ms_with(SPIN_ONCE_MS, 0.0)), "factor 0: no turn at all");
        assert!(!s.spin_on(ms_with(SPIN_TURN_MS, 0.0)), "nor a steady spin");
        assert_eq!(s, Spin::Rest);
        assert_eq!(s.tick(5_000_000), 0.0);
        assert_eq!(ms_with(SPIN_ONCE_MS, 2.0), 800, "twice as slow at factor 2");
    }

    #[test]
    fn it_spins_on_while_the_menu_is_open_and_finishes_its_turn_when_it_closes() {
        let mut s = Spin::default();
        let ms = ms_with(SPIN_TURN_MS, 1.0);
        assert!(s.spin_on(ms));
        s.tick(0);
        let quarter = (ms * 1000) as i64 / 4;
        assert!((s.tick(quarter) - TAU / 4.0).abs() < 1e-9, "steady: a quarter turn in a quarter of the time");
        assert!(s.tick(10 * quarter + quarter / 2) > 0.0, "still turning after two and a half turns");
        assert!(s.moving(), "while the menu is open it never stops by itself");
        s.stop();
        assert!(s.tick(11 * quarter) > 0.0, "the menu closed: the turn it is in is finished...");
        assert!(s.moving());
        assert_eq!(s.tick(12 * quarter), 0.0, "...and it rests upright at the next whole turn");
        assert_eq!(s, Spin::Rest);
        // closed before the first frame: at rest at once
        let mut quick = Spin::default();
        quick.spin_on(ms);
        quick.stop();
        assert_eq!(quick, Spin::Rest);
        // a stop with no steady spin changes nothing
        let mut once = Spin::default();
        once.once(400);
        once.stop();
        assert!(matches!(once, Spin::Once { .. }));
    }

    #[test]
    fn the_draw_stats_average_and_keep_the_worst_frame() {
        let mut s = Stats::default();
        assert_eq!(s.summary(), None);
        s.add(1.0);
        s.add(3.0);
        assert_eq!(s.summary().as_deref(), Some("2 frames, draw avg 2.00 ms, max 3.00 ms"));
    }

    #[test]
    fn the_slide_ease_starts_gentler_than_the_cubic() {
        assert_eq!((ease_out_quad(0.0), ease_out_quad(1.0)), (0.0, 1.0));
        let v: Vec<f64> = (0..=1000).map(|i| ease_out_quad(i as f64 / 1000.0)).collect();
        assert!(v.windows(2).all(|w| w[1] > w[0]), "strictly increasing");
        assert!(v.iter().all(|x| (0.0..=1.0).contains(x)), "no overshoot");
        // start speed: twice the average for the quadratic, three times for the cubic
        assert!((ease_out_quad(1e-6) / 1e-6 - 2.0).abs() < 1e-3);
        assert!(ease_out_quad(0.1) < ease_out(0.1), "covers less early on");
    }

    #[test]
    fn the_opening_ease_is_monotonic_from_0_to_1_without_overshoot() {
        assert_eq!(ease_out(0.0), 0.0);
        assert_eq!(ease_out(1.0), 1.0);
        let v: Vec<f64> = (0..=1000).map(|i| ease_out(i as f64 / 1000.0)).collect();
        assert!(v.windows(2).all(|w| w[1] > w[0]), "strictly increasing");
        assert!(v.iter().all(|x| (0.0..=1.0).contains(x)), "no overshoot: never above 1");
        assert!(ease_out(0.5) > 0.5, "ease-OUT: fast at the start");
        assert!((ease_out(0.5) - 0.875).abs() < 1e-12, "cubic");
        // it lands softly: the last 10 % of the time covers under 0.2 % of the travel
        assert!(1.0 - ease_out(0.9) < 2e-3);
        assert_eq!(ease_out(-1.0), 0.0);
        assert_eq!(ease_out(3.0), 1.0);
    }

    #[test]
    fn the_closing_ease_is_monotonic_from_0_to_1_without_overshoot() {
        assert_eq!(ease_in(0.0), 0.0);
        assert_eq!(ease_in(1.0), 1.0);
        let v: Vec<f64> = (0..=1000).map(|i| ease_in(i as f64 / 1000.0)).collect();
        assert!(v.windows(2).all(|w| w[1] > w[0]), "strictly increasing");
        assert!(v.iter().all(|x| (0.0..=1.0).contains(x)), "no overshoot");
        assert!(ease_in(0.5) < 0.5, "ease-IN: slow at the start");
        assert_eq!(ease_in(-1.0), 0.0);
        assert_eq!(ease_in(3.0), 1.0);
    }

    #[test]
    fn the_progress_never_leaves_0_to_1_during_a_whole_opening_and_closing() {
        let mut a = Anim::new();
        a.show();
        a.tick(0);
        let mut last = 0.0;
        for ms in 0..=OPEN_MS as i64 {
            a.tick(ms * 1000);
            assert!(a.progress() >= last && a.progress() <= 1.0, "opening: monotonic, no overshoot ({} after {last})", a.progress());
            last = a.progress();
        }
        assert_eq!(a.progress(), 1.0);
        a.hide();
        a.tick(1_000_000);
        for ms in 0..=CLOSE_MS as i64 {
            a.tick(1_000_000 + ms * 1000);
            assert!(a.progress() <= last && a.progress() >= 0.0, "closing: monotonic, no undershoot");
            last = a.progress();
        }
        assert_eq!(a.progress(), 0.0);
    }

    #[test]
    fn the_slide_and_the_unfold_split_the_progress_and_overlap_without_a_stop() {
        assert_eq!((slide(0.0), unfold(0.0)), (0.0, 0.0), "hidden below the screen, rolled up");
        assert_eq!((slide(1.0), unfold(1.0)), (1.0, 1.0), "in place, open");
        // the slide is done at 55 %, the unfold starts at 40 %
        assert_eq!(slide(SLIDE_END), 1.0);
        assert!(slide(0.54) < 1.0);
        assert_eq!(unfold(UNFOLD_START), 0.0);
        assert!(unfold(UNFOLD_START + 0.01) > 0.0);
        let (slide_ms, unfold_ms) = (SLIDE_END * OPEN_MS, (1.0 - UNFOLD_START) * OPEN_MS);
        assert!(slide_ms >= 400.0, "the slide is unhurried ({slide_ms} ms), it must not read as a squash at the edge");
        assert!((280.0..=340.0).contains(&unfold_ms), "the unfold keeps its matched ~300 ms ({unfold_ms} ms)");
        assert!(CLOSE_MS * SLIDE_END >= 300.0, "the slide down is unhurried too");
        let left = 1.0 - slide(UNFOLD_START);
        assert!(left > 0.15 && left < 0.25, "the unfold starts while the scroll is still rising ({left} of the climb left)");
        // in the overlap both move; at every progress at least one of them does (the motion never pauses)
        for i in 0..1000 {
            let (p, q) = (i as f64 / 1000.0, (i + 1) as f64 / 1000.0);
            assert!(slide(q) > slide(p) || unfold(q) > unfold(p), "stopped at p = {p}");
            assert!(slide(q) >= slide(p) && unfold(q) >= unfold(p), "monotonic");
        }
        assert!(slide(0.5) < 1.0 && unfold(0.5) > 0.0, "both moving at 50 %");
        // the sample points are continuous (no jump at the seams)
        for p in [UNFOLD_START, SLIDE_END] {
            assert!((slide(p + 1e-9) - slide(p)).abs() < 1e-6 && (unfold(p + 1e-9) - unfold(p)).abs() < 1e-6);
        }
    }

    #[test]
    fn a_reversal_half_way_keeps_both_movements_where_they_are() {
        let mut a = Anim::new();
        a.show();
        a.tick(0);
        a.tick(270_000); // p = 0.5: the slide is finishing and the unfold has started
        let (s, u, p) = (a.slide(), a.unfold(), a.progress());
        assert!(s > 0.0 && s < 1.0 && u > 0.0 && u < 1.0, "both movements under way: {s} {u}");
        a.hide();
        a.tick(1_000_000);
        assert_eq!((a.slide(), a.unfold(), a.progress()), (s, u, p), "no jump at the turn");
        a.tick(1_040_000);
        assert!(a.slide() < s, "the slide goes back down");
        // and the close runs the same two movements backwards: unfold ends first, then the slide
        let mut b = Anim::new();
        b.show();
        b.tick(0);
        b.tick(OPEN_MS as i64 * 1000);
        b.hide();
        b.tick(5_000_000);
        let mut unfold_zero_at = None;
        let mut slide_zero_at = None;
        for ms in 0..=CLOSE_MS as i64 {
            b.tick(5_000_000 + ms * 1000);
            if unfold_zero_at.is_none() && b.unfold() == 0.0 {
                unfold_zero_at = Some(ms);
            }
            if slide_zero_at.is_none() && b.slide() == 0.0 {
                slide_zero_at = Some(ms);
            }
        }
        assert!(unfold_zero_at.unwrap() < slide_zero_at.unwrap(), "folded down before it has slid off");
    }

    #[test]
    fn opening_runs_to_rest_and_closing_back_to_hidden() {
        let mut a = Anim::new();
        assert_eq!(a.phase(), Phase::Hidden);
        assert!(a.show());
        assert_eq!((a.phase(), a.progress()), (Phase::Opening, 0.0));
        // the clock starts at the first tick, whatever the time was at the request
        assert_eq!(a.tick(5_000_000), Tick::Running);
        assert_eq!(a.progress(), 0.0);
        assert_eq!(a.tick(5_000_000 + 100_000), Tick::Running);
        assert!((a.progress() - 100.0 / OPEN_MS).abs() < 1e-9, "linear in time (each movement eases itself), {}", a.progress());
        assert_eq!(a.tick(5_000_000 + OPEN_MS as i64 * 1000), Tick::Opened);
        assert_eq!((a.phase(), a.progress(), a.alpha()), (Phase::Open, 1.0, 1.0));
        assert_eq!(a.tick(9_000_000), Tick::Idle);
        assert!(a.hide());
        assert_eq!(a.tick(10_000_000), Tick::Running);
        assert_eq!(a.tick(10_000_000 + 70_000), Tick::Running);
        let mid = a.progress();
        assert!((mid - (1.0 - 70.0 / CLOSE_MS)).abs() < 1e-9, "linear back down, {mid}");
        assert_eq!(a.tick(10_000_000 + CLOSE_MS as i64 * 1000), Tick::Closed);
        assert_eq!((a.phase(), a.progress()), (Phase::Hidden, 0.0));
    }

    #[test]
    fn the_factor_scales_both_durations() {
        for factor in [0.5, 2.0] {
            let mut a = Anim::new();
            a.set_factor(factor);
            assert_eq!(a.factor(), factor);
            a.show();
            a.tick(0);
            assert_eq!(a.tick((OPEN_MS * factor * 1000.0) as i64 - 1000), Tick::Running, "x{factor}: not done a ms early");
            assert_eq!(a.tick((OPEN_MS * factor * 1000.0) as i64), Tick::Opened, "x{factor}: opening takes {}", OPEN_MS * factor);
            a.hide();
            a.tick(10_000_000);
            assert_eq!(a.tick(10_000_000 + (CLOSE_MS * factor * 1000.0) as i64 - 1000), Tick::Running);
            assert_eq!(a.tick(10_000_000 + (CLOSE_MS * factor * 1000.0) as i64), Tick::Closed, "x{factor}: closing takes {}", CLOSE_MS * factor);
        }
    }

    #[test]
    fn a_factor_of_zero_shows_and_hides_at_once_without_a_tick() {
        let mut a = Anim::new();
        a.set_factor(0.0);
        assert!(!a.show(), "nothing moves, no tick clock is needed");
        assert_eq!((a.phase(), a.progress(), a.moving()), (Phase::Open, 1.0, false));
        assert_eq!(a.tick(0), Tick::Idle);
        assert!(!a.hide());
        assert_eq!((a.phase(), a.progress(), a.moving()), (Phase::Hidden, 0.0, false));
        assert!(!a.hide(), "hiding a hidden launcher");
    }

    #[test]
    fn a_bad_factor_is_replaced_and_a_change_applies_to_the_next_segment_only() {
        let mut a = Anim::new();
        a.set_factor(f64::NAN);
        assert_eq!(a.factor(), 1.0);
        a.set_factor(-3.0);
        assert_eq!(a.factor(), 0.0, "negative = off");
        a.set_factor(1.0);
        a.show();
        a.tick(0);
        a.set_factor(0.0); // System Settings changed while the sheet unfolds: this opening finishes at its own speed
        assert!(a.moving());
        assert_eq!(a.tick(OPEN_MS as i64 * 1000), Tick::Opened);
        assert!(!a.hide(), "the next hide is instant");
        assert_eq!(a.phase(), Phase::Hidden);
    }

    #[test]
    fn a_toggle_during_the_opening_folds_back_from_the_current_progress() {
        let mut a = Anim::new();
        a.show();
        a.tick(0);
        a.tick(300_000);
        let before = a.progress();
        assert!(before > 0.4 && before < 1.0, "{before}");
        assert!(a.hide());
        assert_eq!(a.phase(), Phase::Closing);
        assert_eq!(a.progress(), before, "no jump at the turn");
        a.tick(1_000_000);
        assert_eq!(a.progress(), before, "the first tick of the fold latches its clock, it does not move");
        a.tick(1_000_000 + 30_000);
        assert!(a.progress() < before, "it comes down");
        // shorter than a full close: it starts part-way
        assert_eq!(a.tick(1_000_000 + (CLOSE_MS * before.clamp(0.25, 1.0)) as i64 * 1000 + 2000), Tick::Closed);
    }

    #[test]
    fn a_toggle_during_the_close_opens_again_from_the_current_progress() {
        let mut a = Anim::new();
        a.show();
        a.tick(0);
        a.tick(300_000);
        a.hide();
        a.tick(400_000);
        a.tick(450_000);
        let mid = a.progress();
        assert!(mid > 0.0 && mid < 1.0);
        assert!(a.show(), "a show while closing turns around");
        assert_eq!(a.phase(), Phase::Opening);
        assert_eq!(a.progress(), mid, "no jump at the turn");
        a.tick(500_000);
        a.tick(500_000 + 60_000);
        assert!(a.progress() > mid, "it rises again");
        a.tick(500_000 + OPEN_MS as i64 * 1000);
        assert_eq!(a.phase(), Phase::Open);
    }

    #[test]
    fn wheel_scrolling_follows_kirigami() {
        assert_eq!(wheel_step(3.0), 60.0, "KDE's default: 3 lines, 20 px each");
        // one notch at 60 Hz, scale 2: longDuration
        assert_eq!(wheel_scroll_ms(60.0, 60.0, 1.0, 60.0, 2.0), 200.0);
        // two notches stacked: still capped at longDuration
        assert_eq!(wheel_scroll_ms(120.0, 60.0, 1.0, 60.0, 2.0), 200.0);
        // a fine delta (hi-res wheel): proportional, but never under 3 frames of 60 Hz
        assert_eq!(wheel_scroll_ms(6.0, 60.0, 1.0, 60.0, 2.0), 50.0);
        // tiny (<= 2 device px) or animations off: no animation
        assert_eq!(wheel_scroll_ms(1.0, 60.0, 1.0, 60.0, 2.0), 0.0);
        assert_eq!(wheel_scroll_ms(60.0, 60.0, 0.0, 60.0, 2.0), 0.0);
        // KDE's speed factor scales it
        assert_eq!(wheel_scroll_ms(60.0, 60.0, 2.0, 60.0, 2.0), 400.0);
        // on a 180 Hz screen two frames are 12 ms: a 50 ms scroll still animates
        assert_eq!(wheel_scroll_ms(6.0, 60.0, 1.0, 180.0, 2.0), 50.0);
        // on a 20 Hz screen two frames are 100 ms: a 50 ms scroll would be <= 2 frames, so it jumps
        assert_eq!(wheel_scroll_ms(6.0, 60.0, 1.0, 20.0, 2.0), 0.0);
    }

    #[test]
    fn touchpad_and_touch_scroll_like_kickoff() {
        assert_eq!(touchpad_change(5.0, wheel_step(3.0)), 30.0, "Qt x12 / 120 x 60: six times the pixels");
        // a touch flick: v / 1500 s, v^2 / 3000 px; capped at 2500 px/s
        let (to, ms) = flick_to(1000.0, 10_000.0, 1500.0).unwrap();
        assert!((to - 1750.0).abs() < 1e-9 && (ms - 1000.0).abs() < 1e-9, "{to} {ms}");
        assert_eq!(flick_to(0.0, 10_000.0, 9000.0), flick_to(0.0, 10_000.0, FLICK_MAX_VELOCITY), "capped");
        assert_eq!(flick_to(0.0, 10_000.0, -500.0), None, "already at the top");
    }

    #[test]
    fn a_touchpad_swipe_coasts_like_kirigami() {
        // 1000 px/s released in the middle of a long list: v = 2500, t = 0.25 s, distance = 312.5 px
        let (to, ms) = inertia_to(1000.0, 5000.0, 1000.0).unwrap();
        assert!((to - 1312.5).abs() < 1e-9 && (ms - 250.0).abs() < 1e-9, "{to} {ms}");
        // upward
        let (to, _) = inertia_to(1000.0, 5000.0, -1000.0).unwrap();
        assert!((to - 687.5).abs() < 1e-9);
        // stopped by the end of the list: shorter in time, never past it
        let (to, ms) = inertia_to(4900.0, 5000.0, 1000.0).unwrap();
        assert_eq!(to, 5000.0);
        assert!(ms > 0.0 && ms < 250.0, "{ms}");
        // nothing to coast: at the end already, or no speed
        assert_eq!(inertia_to(5000.0, 5000.0, 1000.0), None);
        assert_eq!(inertia_to(100.0, 5000.0, 0.0), None);
    }

    #[test]
    fn show_and_hide_do_nothing_in_the_phases_they_do_not_apply_to() {
        let mut a = Anim::new();
        assert!(!a.hide(), "hiding a hidden launcher");
        a.show();
        assert!(!a.show(), "showing while opening");
        a.hide();
        assert!(!a.hide(), "hiding while closing");
        a.set_factor(2.0);
        a.reset();
        assert_eq!((a.phase(), a.progress(), a.factor()), (Phase::Hidden, 0.0, 2.0), "reset keeps the speed");
    }

    #[test]
    fn a_pin_slides_to_its_new_cell_and_a_new_target_starts_where_it_is() {
        let mut s = Slide::at((0.0, 0.0));
        assert!(!s.moving());
        assert_eq!(s.pos(5), (0.0, 0.0));
        s.retarget((100.0, 0.0), 200);
        assert!(s.moving());
        assert_eq!(s.pos(1_000_000), (0.0, 0.0), "the first frame is the start");
        let half = s.pos(1_100_000);
        assert!((half.0 - 87.5).abs() < 1e-9, "OutCubic: 87.5 % of the way at half the time, got {half:?}");
        // turned back halfway: from where it is, not from its old start
        s.retarget((0.0, 0.0), 200);
        assert_eq!(s.pos(1_200_000), half, "the new slide starts where the old one was");
        assert_eq!(s.pos(1_400_000), (0.0, 0.0), "and arrives");
        assert!(!s.moving());
        s.retarget((0.0, 0.0), 200);
        assert!(!s.moving(), "the same target again: nothing to do");
        // animations off (KDE factor 0): there at once, no tick needed
        s.retarget((50.0, 20.0), 0);
        assert!(!s.moving());
        assert_eq!(s.pos(0), (50.0, 20.0));
    }
}
