//! The media widget's pop-up: it comes in over whatever is on screen and stays up while it receives input (scrolling
//! for the volume, a click, Left / Right to switch the media stream), then slides out, and then slides in again at
//! its resting place under the windows, so on an empty desktop it looks as if it never left. It never takes the
//! keyboard focus away from the page you are in: the arrow keys reach it as global shortcuts that `main.rs` holds only
//! while it is up (mediakeys.rs), and the pointer works without any focus. This file has no windows in it: it holds the
//! animation maths and the state machine, which `main.rs` applies to the media windows once per frame. That keeps it
//! testable.
//!
//! Two animations, kept apart so they can be compared (`Style`):
//! * `Sddm`: the login theme's menu slide. The Mass Effect menu's rows move over 8 frames at 30 fps, each frame at
//!   the game's own eased step (0.23, 0.44, 0.61, 0.75, 0.86, 0.94, 0.98, 1); the widget comes in on those steps
//!   from the display edge (one whole width out, opaque), and goes out over 6 frames with the menu's slide and fade,
//!   scaled to the widget: the rows slide 46.5 of their 414 units, so the widget slides that share of its own width
//!   (numbers: SDDM/app/MECHANICS.md, "Fade-in").
//! * `Panel`: Plasma's panel show / hide, KWin's sliding-popups effect, scaled the same way: a panel slides its whole
//!   thickness (fully off screen, opaque) in a fixed 200 ms, so the widget slides its whole width in 200 ms.
//! * `Kde`: KDE Plasma's notification slide. KWin's "Sliding notifications" effect moves a top-right popup in from
//!   the right edge with a critically damped spring (no overshoot) while its opacity follows a second, stiffer
//!   spring, and plays the same thing in reverse on the way out (src/plugins/slidingnotifications in KWin; the
//!   spring constants 900 and 2000 and the slide distance rule are from its source, not measured here). The maths
//!   lives in `normandy_common::spring`, shared with the notification cards; this file only runs it, with factor 1
//!   because `Tuning` and `Popup::at` already stretch the time.

use normandy_common::spring;

/// Frames per second of the games' menu movies, which the SDDM animation counts in.
const FPS: f64 = 30.0;
/// How far the SDDM menu rows slide, in pixels (used for the slide-OUT; the slide-in comes from the display edge).
/// The same slide as a share of what moves: the menu rows are 414 units wide (their text box, SDDM/app/MECHANICS.md) and
/// slide 46.5 of them, so the widget slides 46.5/414 of its own width (about 34 px for 306), not 46.5 px.
const SDDM_SLIDE_FRACTION: f64 = SDDM_SLIDE_PX / SDDM_ROW_W;
const SDDM_SLIDE_PX: f64 = 46.5;
const SDDM_ROW_W: f64 = 414.0;
/// The game's eased progress at frame 0..=8 of the 8-frame fade-in.
const SDDM_EASE: [f64; 9] = [0.0, 0.23, 0.44, 0.61, 0.75, 0.86, 0.94, 0.98, 1.0];
const SDDM_IN_FRAMES: f64 = 8.0;
const SDDM_OUT_FRAMES: f64 = 6.0;
/// How long the glide back to the resting place takes when a key press interrupts the slide-out or the slide back under
/// the windows (see `Phase::Return`), before the stretch of the slide-ins is applied.
const RETURN_SECS: f64 = 0.2;

/// The animation time `Popup::at` reports when the slides are switched off (stretch 0): far past every animation's
/// end, so each one shows its end state and counts as done.
const INSTANT_SECS: f64 = 1.0e6;

/// How long the widget stays up after the last input, in seconds, before tuning.
pub const HOLD_SECS: f64 = 1.0;

/// The numbers that can be tuned without rebuilding: how much slower than the original timings the slide-in and
/// the slide-out run (separately), and how long the widget stays up after the last key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    /// slide-in stretch, for both slide-ins (over the windows, and the second one at the resting place).
    /// 1.0 = the original timing (SDDM: 8 frames at 30 fps; KDE: ~0.27 s); 2.0 = twice as long
    pub slow_in: f64,
    /// slide-out stretch, same scale
    pub slow_out: f64,
    /// seconds up after the last key press
    pub hold: f64,
}

impl Tuning {
    /// The original numbers, used by the unit tests.
    #[cfg(test)]
    pub const ORIGINAL: Tuning = Tuning { slow_in: 1.0, slow_out: 1.0, hold: HOLD_SECS };
    /// What the HUD uses unless the config file says otherwise, all chosen by eye. The slide-in is the original
    /// timing (1.0, SDDM: about 0.27 s): once it started from the display edge instead of 46 px from home it
    /// was judged perfect, and the earlier slow-downs had only been fighting the short, mid-screen start. The
    /// slide-out stays at 1.6 (about 0.32 s) and the hold at 2 s, which were judged right.
    pub const DEFAULT: Tuning = Tuning { slow_in: 1.0, slow_out: 1.6, hold: 2.0 };

    /// Reads `slow_in=`, `slow_out=`, `slow=` (sets both slides unless `slow_in` / `slow_out` is also given) and
    /// `hold=` lines (`#` starts a comment). Missing or unreadable values keep the default; values are clamped so
    /// a typo cannot freeze the widget (slow 0.25..10, hold 0.2..30).
    pub fn parse(text: &str) -> Tuning {
        let mut t = Tuning::DEFAULT;
        let (mut both, mut slow_in, mut slow_out) = (None, None, None);
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let Some((key, value)) = line.split_once('=') else { continue };
            let Ok(v) = value.trim().parse::<f64>() else { continue };
            if !v.is_finite() {
                continue;
            }
            match key.trim() {
                "slow" => both = Some(v.clamp(0.25, 10.0)),
                "slow_in" => slow_in = Some(v.clamp(0.25, 10.0)),
                "slow_out" => slow_out = Some(v.clamp(0.25, 10.0)),
                "hold" => t.hold = v.clamp(0.2, 30.0),
                _ => {}
            }
        }
        t.slow_in = slow_in.or(both).unwrap_or(t.slow_in);
        t.slow_out = slow_out.or(both).unwrap_or(t.slow_out);
        t
    }

    /// These numbers under KDE's global animation speed (`factor`, see `normandy_common::anim`): both slides take
    /// `factor` times as long, so 0 makes them instant (`Popup` then skips the motion entirely). The hold is how long
    /// the widget stays readable, not an animation, so it is left as it is.
    pub fn scaled(self, factor: f64) -> Tuning {
        let factor = if factor.is_finite() { factor.max(0.0) } else { 1.0 };
        Tuning { slow_in: self.slow_in * factor, slow_out: self.slow_out * factor, hold: self.hold }
    }

    /// `~/.config/normandy-shell/popup.conf` (or `$XDG_CONFIG_HOME/...`), read at every pop-up so edits apply
    /// at once. No file, no change.
    pub fn load() -> Tuning {
        let path = glib::user_config_dir().join("normandy-shell").join("popup.conf");
        std::fs::read_to_string(path).map(|text| Tuning::parse(&text)).unwrap_or(Tuning::DEFAULT)
    }
}

/// Which KDE global shortcut counts as "the pause button". KDE's `mediacontrol` component announces every media-key
/// press as a `globalShortcutPressed(component, shortcut, timestamp)` signal on the session bus; the Pause key is
/// the shortcut `pausemedia` and the combined Play/Pause key is `playpausemedia`. (Not `playmedia`, `stopmedia`,
/// `nextmedia` ...: a resumed track or a skip does not pop the widget up.)
pub fn is_pause_shortcut(component: &str, shortcut: &str) -> bool {
    component == "mediacontrol" && matches!(shortcut, "pausemedia" | "playpausemedia")
}

/// After a Pause / Play-Pause key press, how long a drop in the number of playing playbacks still counts as "that
/// key paused something".
const PAUSE_WINDOW_SECS: f64 = 1.5;
/// A drop that happened up to this long BEFORE the key signal reached us still counts: the player's reply can
/// overtake the key signal on the bus.
const EARLY_DROP_SECS: f64 = 0.3;

/// Tells a PAUSE from a resume. The media key's signal (see `is_pause_shortcut`) does not say which way playback
/// went, so this watches how many playbacks are playing: a key press followed by FEWER playing playbacks is a
/// pause (pop up), followed by MORE is a resume (do nothing). Times are seconds on any steady clock.
pub struct PauseWatch {
    /// when the last key press arrived, while still waiting for the player to answer
    armed_at: Option<f64>,
    /// how many playbacks were playing at the last report
    playing: usize,
    /// when the count last dropped (kept for a key press that arrives just after the drop)
    last_drop_at: Option<f64>,
}

impl PauseWatch {
    pub fn new() -> Self {
        PauseWatch { armed_at: None, playing: 0, last_drop_at: None }
    }

    /// A pause / play-pause key press arrived at `now`. True if a pause was already seen a moment ago (the
    /// player answered before the signal reached us); otherwise it waits for `playing_changed`.
    pub fn key_pressed(&mut self, now: f64) -> bool {
        if self.last_drop_at.is_some_and(|t| now - t <= EARLY_DROP_SECS) {
            self.last_drop_at = None;
            self.armed_at = None;
            return true;
        }
        self.armed_at = Some(now);
        false
    }

    /// The number of playing playbacks is now `playing`. True when this is the pause the last key caused.
    pub fn playing_changed(&mut self, now: f64, playing: usize) -> bool {
        let before = self.playing;
        self.playing = playing;
        if playing < before {
            self.last_drop_at = Some(now);
        }
        let Some(armed) = self.armed_at else { return false };
        if now - armed > PAUSE_WINDOW_SECS {
            self.armed_at = None; // no answer in time: that key did nothing we can see
            return false;
        }
        if playing < before {
            self.armed_at = None;
            self.last_drop_at = None;
            true
        } else if playing > before {
            self.armed_at = None; // it resumed something: no pop-up
            false
        } else {
            false
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Sddm,
    Kde,
    /// Plasma's panel show / hide (read 2026-11-29 in KDE's sources): plasmashell marks its panels with
    /// `KWindowEffects::slideWindow(edge)`, hands auto-hide to KWin (`kde_auto_hide_screen_edge_v1`), KWin hides and shows
    /// the window (`setHidden`), and its sliding-popups effect plays each hide and show.
    Panel,
}

/// KWin's sliding-popups duration, in and out alike, whatever the window's size (its fallback when slideInTime /
/// slideOutTime are unset: 200 ms, "kept in sync with Kirigami.Units.longDuration"); KDE's animation speed is applied
/// by `Tuning::scaled`.
const PANEL_SECS: f64 = 0.2;

/// Qt's QEasingCurve::OutCubic.
fn out_cubic(x: f64) -> f64 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
}

/// The panel slide's frame for the timeline value `v` (0 = slid away, 1 = at rest), for a widget `width` px wide.
/// KWin moves a window `min(size, 8 font lines)` and fades it only when that falls short of its size; a panel is always
/// shorter than 8 lines, so a panel slides its whole thickness, fully off screen, opaque. The widget does the same at its
/// own size: its whole width, opaque (the 8-line cap is not taken over: it would cut a wide widget's slide short and
/// fade it, which a panel never does). The part past the screen edge is cut off by the screen, as KWin clips it.
fn panel_frame(v: f64, width: f64) -> (f64, f64) {
    (width * (1.0 - v), 1.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// sliding in over the windows, taking input
    In,
    /// fully up, taking input, counting down to the slide-out
    Hold,
    /// sliding out to the right, over the windows, no longer taking input
    Out,
    /// sliding in again at the resting place, under the windows
    Back,
    /// a key press interrupted `Out` or `Back`: gliding back from where it was to the resting place, over the
    /// windows, taking input again; then `Hold`
    Return,
}

/// What to show right now. `offset` is how far the widget sits to the right of its resting place, in pixels
/// (0 = at rest); `alpha` is its opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub offset: f64,
    pub alpha: f64,
    /// true while it must be above the windows (the overlay layer), false at rest (under them)
    pub overlay: bool,
    /// true while the pop-up is up and takes input (the slide-in and the hold). `main.rs` holds the arrow-key
    /// shortcuts exactly while this is true.
    pub up: bool,
}

impl Frame {
    const REST: Frame = Frame { offset: 0.0, alpha: 1.0, overlay: false, up: false };
}

// ---- the two animations ---------------------------------------------------------------------------------

/// SDDM slide-in progress (0 = just started, 1 = settled) after `t` seconds, interpolating the game's per-frame
/// steps so it is smooth at any refresh rate.
fn sddm_in_progress(t: f64) -> f64 {
    let f = (t * FPS).clamp(0.0, SDDM_IN_FRAMES);
    let i = f.floor() as usize;
    if i >= 8 {
        1.0
    } else {
        SDDM_EASE[i] + (SDDM_EASE[i + 1] - SDDM_EASE[i]) * (f - i as f64)
    }
}

/// SDDM slide-out progress (1 = still up, 0 = gone): the fade-in played backwards, squeezed into 6 frames.
fn sddm_out_progress(t: f64) -> f64 {
    let remaining = 1.0 - (t * FPS / SDDM_OUT_FRAMES).clamp(0.0, 1.0);
    sddm_in_progress(remaining * SDDM_IN_FRAMES / FPS)
}

impl Style {
    /// The slide-in, `t` seconds after it started, for a widget `width` pixels wide.
    fn in_frame(self, t: f64, width: f64) -> (f64, f64) {
        match self {
            // from the display edge: the widget starts one whole width out (fully off screen) and travels home on
            // the game's eased steps, opaque all the way. (The first version slid only 46.5 px, the menu rows'
            // distance, while fading in, so most of the widget appeared in the middle of the screen at once.)
            Style::Sddm => (width * (1.0 - sddm_in_progress(t)), 1.0),
            Style::Kde => spring::entry(t, width, 1.0),
            // the timeline runs forward through OutCubic
            Style::Panel => panel_frame(out_cubic(t / PANEL_SECS), width),
        }
    }

    /// The slide-out, `t` seconds after it started.
    fn out_frame(self, t: f64, width: f64) -> (f64, f64) {
        match self {
            Style::Sddm => {
                let p = sddm_out_progress(t);
                (width * SDDM_SLIDE_FRACTION * (1.0 - p), p)
            }
            // the same springs, run the other way: it moves away and fades out
            Style::Kde => spring::exit(t, width, 1.0),
            // KWin runs the same timeline backward with the same OutCubic curve ("effectively InCubic")
            Style::Panel => panel_frame(out_cubic(1.0 - t / PANEL_SECS), width),
        }
    }

    fn in_done(self, t: f64, width: f64) -> bool {
        match self {
            Style::Sddm => t * FPS >= SDDM_IN_FRAMES,
            Style::Kde => spring::entry_done(t, width, 1.0),
            Style::Panel => t >= PANEL_SECS,
        }
    }

    fn out_done(self, t: f64, width: f64) -> bool {
        match self {
            Style::Sddm => t * FPS >= SDDM_OUT_FRAMES,
            Style::Kde => spring::exit_done(t, width, 1.0),
            Style::Panel => t >= PANEL_SECS,
        }
    }
}

// ---- the state machine ----------------------------------------------------------------------------------

pub struct Popup {
    style: Style,
    phase: Option<Phase>,
    /// real seconds since the current phase began
    t: f64,
    /// seconds left in the hold
    hold_left: f64,
    /// the widget's width in pixels (the KDE slide moves it by one width)
    width: f64,
    /// the tuning this pop-up started with: time stretch for the slide-ins and the slide-out, seconds of hold
    slow_in: f64,
    slow_out: f64,
    hold: f64,
    /// (offset, alpha) the widget had when `Return` began
    ret_from: (f64, f64),
}

impl Popup {
    pub fn new() -> Self {
        Popup {
            style: Style::Sddm,
            phase: None,
            t: 0.0,
            hold_left: 0.0,
            width: 300.0,
            slow_in: 1.0,
            slow_out: 1.0,
            hold: HOLD_SECS,
            ret_from: (0.0, 1.0),
        }
    }

    pub fn is_active(&self) -> bool {
        self.phase.is_some()
    }

    /// The current phase's time in the animations' own (unstretched) seconds: the slide-out has its own stretch,
    /// both slide-ins (In and Back) share theirs.
    fn at(&self) -> f64 {
        let slow = if self.phase == Some(Phase::Out) { self.slow_out } else { self.slow_in };
        if slow <= 0.0 {
            INSTANT_SECS // animations off: the end of the animation, whatever the time
        } else {
            self.t / slow
        }
    }

    /// Starts the pop-up with `style` for a widget `width` px wide, with `tuning`. While one is already up,
    /// another start only keeps it up longer (as a key press does). While one is going out, or coming back under the
    /// windows, the press is not lost: the widget glides from where it is back to its resting place over the windows
    /// (`Phase::Return`) and stays up for a full hold again, instead of making you press the key a second time.
    pub fn start(&mut self, style: Style, width: f64, tuning: Tuning) {
        match self.phase {
            None => {
                self.style = style;
                self.width = width;
                self.slow_in = tuning.slow_in.max(0.0); // 0 = animations off (instant), see `Tuning::scaled`
                self.slow_out = tuning.slow_out.max(0.0);
                self.hold = tuning.hold;
                self.phase = Some(Phase::In);
                self.t = 0.0;
                self.hold_left = self.hold;
            }
            Some(Phase::In) | Some(Phase::Hold) | Some(Phase::Return) => self.hold_left = self.hold,
            Some(Phase::Out) | Some(Phase::Back) => {
                let now = self.frame();
                self.ret_from = (now.offset, now.alpha);
                self.phase = Some(Phase::Return);
                self.t = 0.0;
                self.hold_left = self.hold;
            }
        }
    }

    /// True while the pop-up is up and taking input (sliding in, held, or gliding back after an interruption).
    pub fn is_up(&self) -> bool {
        matches!(self.phase, Some(Phase::In) | Some(Phase::Hold) | Some(Phase::Return))
    }

    /// Some input reached the widget while it is up (scrolling for the volume, a click, an arrow key): the hold
    /// starts over, so it stays up as long as input keeps coming. Ignored while it is going out or coming back.
    pub fn input(&mut self) {
        if self.is_up() {
            self.hold_left = self.hold;
        }
    }

    /// An arrow key was pressed (a global shortcut, see mediakeys.rs; `step` is -1 for Left, +1 for Right). While
    /// the pop-up is up this counts as input and returns the step to switch the media target by; otherwise None
    /// (the key was already released, so a late press changes nothing).
    pub fn arrow(&mut self, step: i32) -> Option<i32> {
        if self.is_up() {
            self.hold_left = self.hold;
            Some(step)
        } else {
            None
        }
    }

    /// Advances by `dt` seconds and returns what to show.
    pub fn tick(&mut self, dt: f64) -> Frame {
        match self.phase {
            None => {}
            Some(Phase::In) => {
                self.t += dt;
                if self.style.in_done(self.at(), self.width) {
                    self.phase = Some(Phase::Hold);
                    self.t = 0.0;
                }
            }
            Some(Phase::Hold) => {
                self.hold_left -= dt;
                if self.hold_left <= 0.0 {
                    self.phase = Some(Phase::Out);
                    self.t = 0.0;
                    if self.slow_out <= 0.0 {
                        self.finish_out(); // animations off: no slide-out to show
                    }
                }
            }
            Some(Phase::Out) => {
                self.t += dt;
                if self.style.out_done(self.at(), self.width) {
                    self.finish_out();
                }
            }
            Some(Phase::Back) => {
                self.t += dt;
                if self.style.in_done(self.at(), self.width) {
                    self.phase = None;
                    self.t = 0.0;
                }
            }
            Some(Phase::Return) => {
                self.t += dt;
                if self.slow_in <= 0.0 || self.t >= RETURN_SECS * self.slow_in {
                    self.phase = Some(Phase::Hold);
                    self.t = 0.0;
                }
            }
        }
        self.frame()
    }

    /// The slide-out is over (or skipped): slide back in under the windows, or, when that slide is off too, sit at rest
    /// at once, so no frame of "gone" is ever shown in between.
    fn finish_out(&mut self) {
        self.t = 0.0;
        self.phase = if self.slow_in <= 0.0 { None } else { Some(Phase::Back) };
    }

    /// What to show now, without advancing.
    pub fn frame(&self) -> Frame {
        match self.phase {
            None => Frame::REST,
            Some(Phase::In) => {
                let (offset, alpha) = self.style.in_frame(self.at(), self.width);
                Frame { offset, alpha, overlay: true, up: true }
            }
            Some(Phase::Hold) => Frame { offset: 0.0, alpha: 1.0, overlay: true, up: true },
            Some(Phase::Out) => {
                let (offset, alpha) = self.style.out_frame(self.at(), self.width);
                Frame { offset, alpha, overlay: true, up: false }
            }
            Some(Phase::Back) => {
                let (offset, alpha) = self.style.in_frame(self.at(), self.width);
                Frame { offset, alpha, overlay: false, up: false }
            }
            Some(Phase::Return) => {
                // an ease-out glide from where it was interrupted to rest, fully opaque, over the windows
                let x = if self.slow_in <= 0.0 { 1.0 } else { (self.t / (RETURN_SECS * self.slow_in)).clamp(0.0, 1.0) };
                let ease = 1.0 - (1.0 - x).powi(3);
                let (from_offset, from_alpha) = self.ret_from;
                Frame { offset: from_offset * (1.0 - ease), alpha: from_alpha + (1.0 - from_alpha) * ease, overlay: true, up: true }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // the spring's own names under the ones these tests used before it moved to common (S2b)
    use normandy_common::spring::{spring_remaining, EPS_FADE as KDE_EPS_FADE, EPS_PX as KDE_EPS_PX, FADE_OMEGA as KDE_FADE_OMEGA, SLIDE_OMEGA as KDE_SLIDE_OMEGA};

    const W: f64 = 300.0;

    #[test]
    fn the_panel_slide_in_is_the_whole_width_in_kwins_200_ms_out_cubic_opaque() {
        let s = Style::Panel;
        assert_eq!(s.in_frame(0.0, W), (W, 1.0), "it starts one whole width out, fully off screen, opaque (as a panel)");
        // half way in time, OutCubic is 1 - 0.5^3 = 0.875 of the way
        let (o, a) = s.in_frame(0.1, W);
        assert!((o - W * 0.125).abs() < 1e-9 && a == 1.0, "{o} {a}");
        assert_eq!(s.in_frame(0.2, W), (0.0, 1.0));
        assert!(!s.in_done(0.199, W) && s.in_done(0.2, W));
    }

    #[test]
    fn the_panel_slide_out_runs_the_same_curve_backward() {
        let s = Style::Panel;
        assert_eq!(s.out_frame(0.0, W), (0.0, 1.0));
        // half way: the backward timeline is at 0.5, OutCubic(0.5) = 0.875, so only 12.5 % has gone (slow start, as InCubic)
        let (o, a) = s.out_frame(0.1, W);
        assert!((o - W * 0.125).abs() < 1e-9 && a == 1.0, "{o} {a}");
        assert_eq!(s.out_frame(0.2, W), (W, 1.0), "fully off screen at the end; nothing left to fade");
        assert!(!s.out_done(0.199, W) && s.out_done(0.2, W));
    }

    #[test]
    fn the_panel_slide_scales_with_the_width_and_keeps_its_time() {
        // Plasma's rule: a fixed 200 ms whatever the size, the distance is the window's own size
        for width in [52.0, W, 3.0 * W] {
            let (o, _) = Style::Panel.in_frame(0.1, width);
            assert!((o / width - 0.125).abs() < 1e-9, "{width}: the same share of the width at the same moment");
            assert!(Style::Panel.in_done(0.2, width));
        }
    }

    #[test]
    fn the_popup_runs_the_panel_slide_in_and_holds() {
        let mut p = Popup::new();
        p.start(Style::Panel, W, Tuning::ORIGINAL);
        let f = p.tick(0.1);
        assert!(f.up && f.overlay && f.offset > 0.0 && f.alpha == 1.0, "{f:?}");
        let f = p.tick(0.11);
        assert_eq!((f.offset, f.alpha, f.up), (0.0, 1.0, true), "in after 200 ms, held");
    }

    #[test]
    fn the_sddm_slide_follows_the_games_eased_frame_steps() {
        for (frame, want) in SDDM_EASE.iter().enumerate() {
            let p = sddm_in_progress(frame as f64 / FPS);
            assert!((p - want).abs() < 1e-9, "frame {frame}: {p} != {want}");
        }
        // half way between frames 1 and 2 is half way between 0.23 and 0.44
        assert!((sddm_in_progress(1.5 / FPS) - 0.335).abs() < 1e-9);
        let (offset, alpha) = Style::Sddm.in_frame(0.0, W);
        assert_eq!((offset, alpha), (W, 1.0), "it starts one whole width out, i.e. fully off the display edge, opaque");
        // frame 1 of 8: the game's 0.23 of the way, so 77 % of the width is still to go
        let (offset, alpha) = Style::Sddm.in_frame(1.0 / FPS, W);
        assert!((offset - W * (1.0 - 0.23)).abs() < 1e-9 && alpha == 1.0);
        let (offset, alpha) = Style::Sddm.in_frame(8.0 / FPS + 1e-9, W);
        assert!(offset.abs() < 1e-6 && (alpha - 1.0).abs() < 1e-6, "after 8 frames it is home and opaque");
        // it only ever moves toward home
        let mut last = W;
        for i in 0..=100 {
            let (offset, _) = Style::Sddm.in_frame(i as f64 / 300.0, W);
            assert!(offset <= last + 1e-9 && offset >= -1e-9);
            last = offset;
        }
    }

    #[test]
    fn only_the_pause_and_play_pause_keys_of_the_media_controller_count() {
        assert!(is_pause_shortcut("mediacontrol", "pausemedia"));
        assert!(is_pause_shortcut("mediacontrol", "playpausemedia"));
        for other in ["playmedia", "stopmedia", "nextmedia", "previousmedia", "mediavolumeup", "seekforwardmedia"] {
            assert!(!is_pause_shortcut("mediacontrol", other), "{other} must not pop the widget up");
        }
        assert!(!is_pause_shortcut("kmix", "pausemedia"), "only the media controller component counts");
        assert!(!is_pause_shortcut("", ""));
    }

    #[test]
    fn a_pause_after_the_key_pops_up_but_a_resume_does_not() {
        // pause: one playing, key, then none playing
        let mut w = PauseWatch::new();
        assert!(!w.playing_changed(0.0, 1));
        assert!(!w.key_pressed(10.0));
        assert!(w.playing_changed(10.1, 0), "playing -> not playing right after the key is a pause");
        assert!(!w.playing_changed(11.0, 0), "and it only fires once");

        // resume: none playing, key, then one playing
        let mut w = PauseWatch::new();
        assert!(!w.playing_changed(0.0, 0));
        assert!(!w.key_pressed(10.0));
        assert!(!w.playing_changed(10.1, 1), "not playing -> playing is a resume: no pop-up");
        assert!(!w.playing_changed(10.5, 0), "and the key is used up: a later drop without a key does nothing");
    }

    #[test]
    fn a_drop_without_a_key_or_too_long_after_it_does_not_pop_up() {
        let mut w = PauseWatch::new();
        w.playing_changed(0.0, 1);
        assert!(!w.playing_changed(1.0, 0), "paused from the player's own button: no pop-up");
        let mut w = PauseWatch::new();
        w.playing_changed(0.0, 1);
        w.key_pressed(5.0);
        assert!(!w.playing_changed(5.0 + PAUSE_WINDOW_SECS + 0.1, 0), "an answer after the window is not this key's");
    }

    #[test]
    fn a_pause_that_overtakes_the_key_signal_still_counts_if_it_was_a_moment_ago() {
        let mut w = PauseWatch::new();
        w.playing_changed(0.0, 1);
        w.playing_changed(10.0, 0); // the player paused first
        assert!(w.key_pressed(10.1), "the key signal arrived 0.1 s later: still that pause");
        let mut w = PauseWatch::new();
        w.playing_changed(0.0, 1);
        w.playing_changed(10.0, 0);
        assert!(!w.key_pressed(10.0 + EARLY_DROP_SECS + 0.2), "a pause much earlier is not this key's");
    }

    #[test]
    fn pausing_one_of_two_players_counts() {
        let mut w = PauseWatch::new();
        w.playing_changed(0.0, 2);
        w.key_pressed(3.0);
        assert!(w.playing_changed(3.1, 1), "two playing -> one playing: something was paused");
    }

    #[test]
    fn any_input_restarts_the_hold_so_it_stays_up_while_input_keeps_coming() {
        let mut p = Popup::new();
        p.input(); // nothing is showing: no effect, no panic
        assert!(!p.is_active() && !p.is_up());
        p.start(Style::Sddm, W, Tuning::ORIGINAL);
        assert!(p.is_up(), "it is up from the moment it starts (sliding in)");
        for _ in 0..(16 + 30) {
            p.tick(1.0 / 60.0); // the slide-in, then half a second of the 1 s hold
        }
        p.input(); // a scroll or a click: the full second starts over
        for _ in 0..55 {
            p.tick(1.0 / 60.0); // 0.92 s later: without the input it would have been gone 0.4 s ago
        }
        assert!(p.frame().up, "the input restarted the hold");
        for _ in 0..10 {
            p.tick(1.0 / 60.0);
        }
        assert!(!p.frame().up && !p.is_up(), "and with no more input it goes out");

        // a steady stream of input (every half second for 5 s) keeps it up the whole time
        let mut p = Popup::new();
        p.start(Style::Kde, W, Tuning::ORIGINAL);
        for tick in 0..(60 * 5) {
            if tick % 30 == 0 {
                p.input();
            }
            p.tick(1.0 / 60.0);
            assert!(p.frame().up, "still up at {:.1} s while input keeps coming", tick as f64 / 60.0);
        }
        let before = {
            for _ in 0..80 {
                p.tick(1.0 / 60.0); // input stops: out
            }
            p.frame()
        };
        p.input();
        assert_eq!(p.frame(), before, "input while it is going out or coming back changes nothing");
    }

    #[test]
    fn both_slide_ins_start_fully_off_the_display_edge() {
        // the widget is flush with the right edge, so being one width to the right of home means not a pixel shows
        for style in [Style::Sddm, Style::Kde] {
            let (offset, _) = style.in_frame(0.0, W);
            assert!(offset >= W, "{style:?} starts {offset} px out, less than the widget's {W} px width");
        }
    }

    #[test]
    fn the_sddm_slide_out_takes_6_frames_and_ends_gone() {
        let (offset, alpha) = Style::Sddm.out_frame(0.0, W);
        assert_eq!((offset, alpha), (0.0, 1.0));
        let (offset, alpha) = Style::Sddm.out_frame(6.0 / FPS + 1e-9, W);
        assert!(
            (offset - W * 46.5 / 414.0).abs() < 1e-6 && alpha.abs() < 1e-6,
            "after 6 frames it is the menu row's share of its width out (46.5 of 414), and invisible"
        );
        // proportional: a widget twice as wide slides twice as far, in the same 6 frames
        let (double, _) = Style::Sddm.out_frame(6.0 / FPS + 1e-9, 2.0 * W);
        assert!((double - 2.0 * offset).abs() < 1e-9);
        assert!(!Style::Sddm.out_done(5.0 / FPS, W) && Style::Sddm.out_done(6.0 / FPS + 1e-9, W));
        let mut last = 1.0;
        for i in 0..=60 {
            let p = sddm_out_progress(i as f64 / 300.0);
            assert!(p <= last + 1e-12, "the slide-out never goes back");
            last = p;
        }
    }

    #[test]
    fn the_kde_slide_is_a_spring_that_never_overshoots() {
        let (offset, alpha) = Style::Kde.in_frame(0.0, W);
        assert_eq!((offset, alpha), (W, 0.0), "it starts one width out, invisible");
        let (mut last_offset, mut last_alpha) = (W, 0.0);
        for i in 1..=500 {
            let (offset, alpha) = Style::Kde.in_frame(i as f64 / 1000.0, W);
            assert!(offset >= 0.0 && offset <= last_offset + 1e-9, "the slide only ever moves toward home, never past it");
            assert!(alpha <= 1.0 && alpha >= last_alpha - 1e-9, "the fade only ever rises, never overshoots 1");
            last_offset = offset;
            last_alpha = alpha;
        }
        // x(t) = d (1 + wt) e^(-wt): at t = 1/30 s (wt = 1) it has 2/e = 73.6 % of the way still to go
        let (offset, _) = Style::Kde.in_frame(1.0 / 30.0, W);
        assert!((offset - W * 2.0 / std::f64::consts::E).abs() < 1e-9);
    }

    #[test]
    fn the_kde_fade_settles_before_the_slide_and_both_take_a_quarter_second() {
        let mut fade_done = None;
        let mut slide_done = None;
        for i in 0..2000 {
            let t = i as f64 / 1000.0;
            if fade_done.is_none() && spring_remaining(KDE_FADE_OMEGA, t) < KDE_EPS_FADE {
                fade_done = Some(t);
            }
            if slide_done.is_none() && W * spring_remaining(KDE_SLIDE_OMEGA, t) < KDE_EPS_PX {
                slide_done = Some(t);
            }
        }
        let (fade, slide) = (fade_done.unwrap(), slide_done.unwrap());
        assert!(fade < slide, "the stiffer fade spring settles first ({fade} vs {slide})");
        assert!(slide > 0.2 && slide < 0.35, "the slide takes about a quarter second, got {slide}");
        assert!(Style::Kde.in_done(slide + 0.002, W) && !Style::Kde.in_done(fade, W));
    }

    #[test]
    fn the_kde_slide_out_is_the_slide_in_run_the_other_way() {
        for i in 0..40 {
            let t = i as f64 / 100.0;
            let (in_offset, in_alpha) = Style::Kde.in_frame(t, W);
            let (out_offset, out_alpha) = Style::Kde.out_frame(t, W);
            assert!((in_offset + out_offset - W).abs() < 1e-9, "going out covers the distance coming in left");
            assert!((in_alpha + out_alpha - 1.0).abs() < 1e-9);
        }
    }

    /// Runs the whole pop-up at 60 Hz and records the order of the phases and how long it is up.
    fn run(style: Style) -> (Vec<(f64, Frame)>, f64) {
        let mut p = Popup::new();
        p.start(style, W, Tuning::ORIGINAL);
        let mut frames = Vec::new();
        let mut t = 0.0;
        while p.is_active() && t < 10.0 {
            t += 1.0 / 60.0;
            frames.push((t, p.tick(1.0 / 60.0)));
        }
        let keyboard: f64 = frames.iter().filter(|(_, f)| f.up).count() as f64 / 60.0;
        (frames, keyboard)
    }

    #[test]
    fn the_whole_popup_comes_in_holds_a_second_goes_out_and_returns_under_the_windows() {
        for style in [Style::Sddm, Style::Kde] {
            let (frames, keyboard) = run(style);
            // over the windows and up, then over without taking input, then under: in that order, no going back
            let stage = |f: &Frame| if f.up { 0 } else if f.overlay { 1 } else { 2 };
            let mut last = 0;
            for (_, f) in &frames {
                assert!(stage(f) >= last, "{style:?}: the phases never go backwards");
                last = stage(f);
            }
            assert!(frames.iter().any(|(_, f)| stage(f) == 1) && frames.iter().any(|(_, f)| stage(f) == 2));
            // it is up for the slide-in plus the one second hold
            assert!(keyboard >= HOLD_SECS && keyboard < HOLD_SECS + 0.5, "{style:?}: up for {keyboard} s");
            let (_, end) = frames.last().unwrap();
            assert_eq!(*end, Frame::REST, "{style:?}: it ends at rest, opaque, under the windows, not up");
        }
    }

    #[test]
    fn left_and_right_switch_the_target_and_each_press_restarts_the_hold() {
        let mut p = Popup::new();
        assert_eq!(p.arrow(-1), None, "no pop-up, nothing to switch");
        p.start(Style::Sddm, W, Tuning::ORIGINAL);
        for _ in 0..30 {
            p.tick(1.0 / 60.0); // through the slide-in
        }
        assert_eq!(p.arrow(-1), Some(-1), "Left asks for the previous target");
        assert_eq!(p.arrow(1), Some(1), "Right asks for the next one");
        // 0.9 s later a press buys another full hold: still up 1.8 s after the first
        for _ in 0..54 {
            p.tick(1.0 / 60.0);
        }
        assert_eq!(p.arrow(1), Some(1));
        for _ in 0..54 {
            p.tick(1.0 / 60.0);
        }
        assert!(p.frame().up, "still up after 1.8 s because an arrow press came in between");
        for _ in 0..30 {
            p.tick(1.0 / 60.0);
        }
        assert!(!p.frame().up, "and gone once a hold passes with no input");
        assert_eq!(p.arrow(-1), None, "a late press after it has closed switches nothing");
    }

    #[test]
    fn starting_again_only_extends_it_and_is_ignored_while_leaving() {
        let mut p = Popup::new();
        p.start(Style::Sddm, W, Tuning::ORIGINAL);
        for _ in 0..66 {
            p.tick(1.0 / 60.0); // 16 ticks of slide-in, then 50 of the 60-tick hold: a sixth of a second is left
        }
        p.start(Style::Kde, W, Tuning::ORIGINAL); // a second request while up: keeps it up, does NOT change the animation
        for _ in 0..30 {
            p.tick(1.0 / 60.0);
        }
        assert!(p.frame().up, "the second start gave it another second");
        for _ in 0..40 {
            p.tick(1.0 / 60.0); // 70 ticks after the extension is more than the 60 it bought
        }
        assert!(p.is_active() && !p.frame().up, "now it is on its way out");
        p.start(Style::Sddm, W, Tuning::ORIGINAL);
        assert!(p.frame().up, "a start during the slide-out brings it back (see the Return tests below)");
    }

    /// Runs a pop-up until it is `ticks` ticks into the slide-out (or the slide back under the windows).
    fn popup_leaving(style: Style, leaving_ticks: usize) -> Popup {
        let mut p = Popup::new();
        p.start(style, W, Tuning::ORIGINAL);
        let mut left = None;
        for _ in 0..10_000 {
            let f = p.tick(1.0 / 60.0);
            if !f.up {
                let n = left.get_or_insert(0usize);
                if *n == leaving_ticks {
                    return p;
                }
                *n += 1;
            }
        }
        panic!("it never started leaving");
    }

    #[test]
    fn a_key_during_the_slide_out_brings_it_back_smoothly_and_it_stays_up() {
        for style in [Style::Sddm, Style::Kde] {
            let mut p = popup_leaving(style, 2);
            let before = p.frame();
            assert!(!before.up, "it is leaving");
            p.start(style, W, Tuning::ORIGINAL);
            let at_press = p.frame();
            assert!((at_press.offset - before.offset).abs() < 1e-9 && (at_press.alpha - before.alpha).abs() < 1e-9, "{style:?}: no jump at the press");
            assert!(at_press.up && at_press.overlay, "{style:?}: it is up and above the windows again at once");
            // it only moves toward rest and toward opaque, and ends settled
            let (mut last_offset, mut last_alpha) = (at_press.offset, at_press.alpha);
            for _ in 0..30 {
                let f = p.tick(1.0 / 60.0);
                assert!(f.offset <= last_offset + 1e-9 && f.alpha >= last_alpha - 1e-9, "{style:?}: moves only toward rest");
                assert!(f.up && f.overlay, "{style:?}: stays up while it returns");
                (last_offset, last_alpha) = (f.offset, f.alpha);
            }
            assert!(last_offset.abs() < 1e-9 && (last_alpha - 1.0).abs() < 1e-9, "{style:?}: back at its resting place, opaque");
            // then it holds for a full hold and leaves again as usual
            for _ in 0..30 {
                p.tick(1.0 / 60.0); // the return took 12 ticks, so this is ~18 ticks into a 60-tick hold
            }
            assert!(p.frame().up, "{style:?}: still held after the return");
            for _ in 0..200 {
                p.tick(1.0 / 60.0);
            }
            assert!(!p.is_active(), "{style:?}: and it finally closes by itself");
        }
    }

    #[test]
    fn a_key_while_it_slides_back_in_under_the_windows_raises_it_and_holds_it() {
        let mut p = Popup::new();
        p.start(Style::Sddm, W, Tuning::ORIGINAL);
        let mut back = false;
        for _ in 0..10_000 {
            let f = p.tick(1.0 / 60.0);
            if !f.up && !f.overlay && f.offset > 1.0 {
                back = true; // sliding in under the windows
                break;
            }
        }
        assert!(back, "reached the slide back under the windows");
        let before = p.frame();
        p.start(Style::Sddm, W, Tuning::ORIGINAL);
        let f = p.frame();
        assert!((f.offset - before.offset).abs() < 1e-9, "no jump");
        assert!(f.overlay && f.up, "raised above the windows and taking input");
        for _ in 0..30 {
            p.tick(1.0 / 60.0);
        }
        assert!(p.frame().offset.abs() < 1e-9 && p.frame().up, "home, held");
    }

    #[test]
    fn pressing_again_while_it_is_already_returning_just_extends_the_hold() {
        let mut p = popup_leaving(Style::Sddm, 1);
        p.start(Style::Sddm, W, Tuning::ORIGINAL);
        p.tick(1.0 / 60.0);
        p.start(Style::Sddm, W, Tuning::ORIGINAL); // again, mid-return
        for _ in 0..30 {
            p.tick(1.0 / 60.0);
        }
        assert!(p.frame().up && p.frame().offset.abs() < 1e-9);
    }

    /// (slide-in seconds, slide-out seconds) of a pop-up with `tuning`, measured by running it at 1 ms steps: the
    /// slide-in ends at the first fully-up frame, the slide-out runs from the first frame that is no longer up to
    /// the first frame under the windows again.
    fn slide_seconds(style: Style, tuning: Tuning) -> (f64, f64) {
        let mut p = Popup::new();
        p.start(style, W, tuning);
        let (mut t, mut in_end, mut out_start, mut out_end) = (0.0, None, None, None);
        while p.is_active() && t < 60.0 {
            t += 0.001;
            let f = p.tick(0.001);
            if in_end.is_none() && f.up && f.offset == 0.0 && f.alpha == 1.0 {
                in_end = Some(t);
            }
            if in_end.is_some() && out_start.is_none() && !f.up {
                out_start = Some(t);
            }
            if out_start.is_some() && out_end.is_none() && !f.overlay {
                out_end = Some(t);
            }
        }
        (in_end.unwrap(), out_end.unwrap() - out_start.unwrap())
    }

    #[test]
    fn the_slide_in_and_the_slide_out_are_slowed_down_separately() {
        for style in [Style::Sddm, Style::Kde] {
            let (in0, out0) = slide_seconds(style, Tuning::ORIGINAL);
            let (in1, out1) = slide_seconds(style, Tuning { slow_in: 2.5, slow_out: 1.0, hold: 1.0 });
            assert!((in1 / in0 - 2.5).abs() < 0.03 && (out1 / out0 - 1.0).abs() < 0.03, "{style:?}: only the slide-in is 2.5 times longer");
            let (in2, out2) = slide_seconds(style, Tuning { slow_in: 1.0, slow_out: 2.0, hold: 1.0 });
            assert!((in2 / in0 - 1.0).abs() < 0.03 && (out2 / out0 - 2.0).abs() < 0.03, "{style:?}: only the slide-out is twice as long");
        }
    }

    #[test]
    fn the_hold_follows_the_tuning() {
        let mut p = Popup::new();
        p.start(Style::Sddm, W, Tuning { slow_in: 1.0, slow_out: 1.0, hold: 3.0 });
        for _ in 0..(60 * 3) {
            p.tick(1.0 / 60.0); // the slide-in (16 ticks) plus 2.7 s of the 3 s hold
        }
        assert!(p.frame().up, "still up after 3 s because the hold is 3 s long (the slide-in was extra)");
        for _ in 0..30 {
            p.tick(1.0 / 60.0);
        }
        assert!(!p.frame().up, "gone after 3.5 s");
    }

    #[test]
    fn kdes_animation_speed_scales_both_slides_but_not_the_hold() {
        let base = Tuning { slow_in: 1.0, slow_out: 1.6, hold: 2.0 };
        assert_eq!(base.scaled(1.0), base);
        assert_eq!(base.scaled(0.5), Tuning { slow_in: 0.5, slow_out: 0.8, hold: 2.0 });
        assert_eq!(base.scaled(2.0), Tuning { slow_in: 2.0, slow_out: 3.2, hold: 2.0 });
        assert_eq!(base.scaled(0.0), Tuning { slow_in: 0.0, slow_out: 0.0, hold: 2.0 });
        assert_eq!(base.scaled(-1.0).slow_in, 0.0, "a negative speed is off");
        assert_eq!(base.scaled(f64::NAN), base, "an unreadable speed is the normal speed");
        // and the slides really take that much longer or shorter
        for style in [Style::Sddm, Style::Kde] {
            let (in1, out1) = slide_seconds(style, Tuning::ORIGINAL);
            let (in2, out2) = slide_seconds(style, Tuning::ORIGINAL.scaled(2.0));
            let (inh, outh) = slide_seconds(style, Tuning::ORIGINAL.scaled(0.5));
            assert!((in2 / in1 - 2.0).abs() < 0.03 && (out2 / out1 - 2.0).abs() < 0.03, "{style:?}: twice as slow");
            assert!((inh / in1 - 0.5).abs() < 0.03 && (outh / out1 - 0.5).abs() < 0.03, "{style:?}: twice as fast");
        }
    }

    #[test]
    fn with_animations_off_the_popup_appears_and_vanishes_without_any_motion() {
        for style in [Style::Sddm, Style::Kde] {
            let mut p = Popup::new();
            p.start(style, W, Tuning::ORIGINAL.scaled(0.0));
            let first = p.frame();
            assert_eq!((first.offset, first.alpha, first.overlay, first.up), (0.0, 1.0, true, true), "{style:?}: there at once");
            let mut t = 0.0;
            while p.is_active() && t < 10.0 {
                t += 1.0 / 60.0;
                let f = p.tick(1.0 / 60.0);
                if f.up {
                    assert!(f.offset == 0.0 && f.alpha == 1.0, "{style:?}: up means fully in, no slide at {t:.2} s");
                } else {
                    assert_eq!(f, Frame::REST, "{style:?}: gone means straight back at rest, no slide-out frame");
                }
            }
            assert!(!p.is_active(), "{style:?}: it still ends");
            assert!((t - HOLD_SECS).abs() < 0.05, "{style:?}: it stays readable for the hold, {t:.2} s");
        }
    }

    #[test]
    fn the_config_file_overrides_the_defaults_and_bad_lines_are_ignored() {
        assert_eq!(Tuning::parse(""), Tuning::DEFAULT);
        // `slow` sets both slides
        assert_eq!(Tuning::parse("slow=3\nhold = 4.5\n"), Tuning { slow_in: 3.0, slow_out: 3.0, hold: 4.5 });
        // the two slides separately; an explicit one wins over `slow` whatever the order
        assert_eq!(Tuning::parse("slow_in=4\nslow_out=1.2"), Tuning { slow_in: 4.0, slow_out: 1.2, hold: Tuning::DEFAULT.hold });
        assert_eq!(Tuning::parse("slow_in=4\nslow=2"), Tuning { slow_in: 4.0, slow_out: 2.0, hold: Tuning::DEFAULT.hold });
        assert_eq!(Tuning::parse("slow=2\nslow_out=0.5"), Tuning { slow_in: 2.0, slow_out: 0.5, hold: Tuning::DEFAULT.hold });
        assert_eq!(Tuning::parse("slow_out=0.5"), Tuning { slow_in: Tuning::DEFAULT.slow_in, slow_out: 0.5, hold: Tuning::DEFAULT.hold });
        assert_eq!(
            Tuning::parse("# comment\nslow=1.5 # trailing\nnonsense\nhold=abc\n"),
            Tuning { slow_in: 1.5, slow_out: 1.5, hold: Tuning::DEFAULT.hold }
        );
        // typos cannot freeze it or make it instant
        assert_eq!(Tuning::parse("slow=0\nhold=0"), Tuning { slow_in: 0.25, slow_out: 0.25, hold: 0.2 });
        assert_eq!(Tuning::parse("slow=1000\nhold=1000"), Tuning { slow_in: 10.0, slow_out: 10.0, hold: 30.0 });
        assert_eq!(Tuning::parse("slow=NaN\nhold=inf"), Tuning::DEFAULT);
    }
}
