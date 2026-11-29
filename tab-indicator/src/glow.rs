//! The tab bar's active background, as pure state: whether the shell's tutorial-band background is shown, and how
//! far it has faded in or out.
//!
//! Two sources ask for it: the KWin switcher's `SetSwitching(output, on)` while a switcher is open on that output
//! (dbus/io.github.terminus_star.NormandyTabbar.xml), and normandy-menu's `ModifierChanged("alt", pressed)` while Alt is held
//! (menu/dbus/io.github.terminus_star.NormandyKeys.xml). The rule that combines them with the bar's window count lives in lib.rs
//! (`active_background_wanted`); this module is the part that can be tested without GTK: `ActiveBackground::set`
//! starts a fade, `tick` moves it, and `expired` is the safety timeout that clears state whose closing call never
//! arrived (a switcher, or the Alt watcher, that died). The drawing (flat bar cross-fading into the tutorial-band
//! gradient) is in lib.rs (`draw_tab_bar`); the timing follows KDE's animation speed through `normandy_common::anim`.

use normandy_common::anim;

/// The fade at KDE's normal speed: Kirigami's `longDuration`, the same base the switcher's own animations use.
pub const FADE_MS: u64 = anim::LONG_MS;

#[derive(Clone, Copy, Debug)]
struct Fade {
    from: f64,
    to: f64,
    since: u64,
    ms: u64,
}

/// One bar's active background: `on` is what the last update asked for, `level` is what to draw (0 = today's flat
/// bar, 1 = the full tutorial-band gradient).
#[derive(Clone, Debug)]
pub struct ActiveBackground {
    on: bool,
    level: f64,
    fade: Option<Fade>,
    last_call: u64,
}

impl Default for ActiveBackground {
    fn default() -> Self {
        Self::new()
    }
}

impl ActiveBackground {
    pub fn new() -> Self {
        Self { on: false, level: 0.0, fade: None, last_call: 0 }
    }

    /// The state was asked for (`on`) or no longer is at `now_ms`: fade from the level drawn now to 1 (on) or 0 (off).
    /// `fade_ms` is `anim::ms(FADE_MS)`; 0 (KDE animations off) jumps straight to the end state. A repeated call is
    /// harmless: it restarts the fade from wherever it is, and restarts the safety timeout.
    pub fn set(&mut self, on: bool, now_ms: u64, fade_ms: u64) {
        self.on = on;
        self.last_call = now_ms;
        let to = if on { 1.0 } else { 0.0 };
        if fade_ms == 0 {
            self.level = to;
            self.fade = None;
        } else {
            self.fade = Some(Fade { from: self.level, to, since: now_ms, ms: fade_ms });
        }
    }

    /// Advances the fade to `now_ms` and returns the level to draw.
    pub fn tick(&mut self, now_ms: u64) -> f64 {
        if let Some(fade) = self.fade {
            let done = now_ms.saturating_sub(fade.since) as f64 / fade.ms as f64;
            let t = done.clamp(0.0, 1.0);
            self.level = fade.from + (fade.to - fade.from) * t;
            if t >= 1.0 {
                self.fade = None;
            }
        }
        self.level
    }

    /// True once `timeout_ms` passed since the last call while the background is on: the closing call never came.
    pub fn expired(&self, now_ms: u64, timeout_ms: u64) -> bool {
        self.on && timeout_ms > 0 && now_ms.saturating_sub(self.last_call) >= timeout_ms
    }

    pub fn level(&self) -> f64 {
        self.level
    }

    /// True while the background is meant to be shown (so the timeout can fire) or a fade is not yet at 0.
    pub fn wants_frames(&self) -> bool {
        self.on || self.level > 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_background_fades_in_at_kdes_speed() {
        let mut g = ActiveBackground::new();
        g.set(true, 0, 200);
        assert_eq!(g.level(), 0.0, "starts from the flat bar");
        assert_eq!(g.tick(100), 0.5, "half way to the gradient");
        assert_eq!(g.tick(150), 0.75);
        assert_eq!(g.tick(200), 1.0);
        assert_eq!(g.tick(500), 1.0, "stays on after the fade");
    }

    #[test]
    fn the_background_fades_out_from_where_it_was() {
        let mut g = ActiveBackground::new();
        g.set(true, 0, 0); // instant on
        assert_eq!(g.level(), 1.0);
        g.set(false, 1000, 200);
        assert_eq!(g.tick(1100), 0.5);
        assert_eq!(g.tick(1200), 0.0);
        assert!(!g.wants_frames(), "the ticker can stop");
    }

    #[test]
    fn factor_zero_jumps_straight_to_the_end_state() {
        let mut g = ActiveBackground::new();
        g.set(true, 0, 0);
        assert_eq!(g.level(), 1.0, "no fade in");
        g.set(false, 1, 0);
        assert_eq!(g.level(), 0.0, "no fade out");
        assert!(!g.wants_frames());
    }

    #[test]
    fn a_missing_off_call_is_cleared_by_the_safety_timeout() {
        let mut g = ActiveBackground::new();
        g.set(true, 1000, 0);
        assert!(!g.expired(30_999, 30_000));
        assert!(g.expired(31_000, 30_000));
        g.set(false, 31_000, 0);
        assert!(!g.expired(99_999, 30_000), "off does not expire");
    }

    #[test]
    fn a_second_on_call_restarts_the_timeout() {
        let mut g = ActiveBackground::new();
        g.set(true, 0, 0);
        g.set(true, 20_000, 0);
        assert!(!g.expired(31_000, 30_000));
        assert!(g.expired(50_000, 30_000));
    }

    #[test]
    fn a_zero_timeout_never_expires() {
        let mut g = ActiveBackground::new();
        g.set(true, 0, 0);
        assert!(!g.expired(u64::MAX, 0));
    }
}
