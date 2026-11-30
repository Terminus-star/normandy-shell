//! Pure visibility state machine for generic panels (plan A5, Option A — KWin auto-hide protocol).
//!
//! No GTK, no glib, no I/O. Inputs arrive as `Event`s; every transition returns an `Actions`
//! snapshot that the GTK/Wayland glue (`panel.rs` / `edge.rs` in A5c) applies:
//! - `hide_surface`: whether KWin should hide the surface (`kde_auto_hide_screen_edge_v1::activate()`
//!   when `true`, `deactivate()` when `false`).
//! - `layer`: `Top` for real (`On`) panels so fullscreen windows can cover them; `Overlay` for `Compare`.
//! - `exclusive_zone`: `window_thickness.round() as i32` only for `On` + `Normal`, else `-1`.
//! - `watch_overlap`: whether a dodge `TaskView` should be open (`On` + `Dodge`).
//! - `timer`: generation-tagged one-shot hide delay request (`Keep` / `Cancel` / `Arm`).
//!
//! KWin contract (settled by the A5a spike): KWin unhides the surface when the pointer hits the
//! screen edge and never re-hides it on its own; the client must call `activate()` again after
//! the hide delay once the pointer leaves. KWin sends no event for the un-hide, so the machine learns of it from PointerEnter.

use std::time::Duration;

use crate::defs::{Enabled, Visibility};
use crate::strip;

/// Plasma's hide debounce delay after the pointer leaves (or an edge bump without pointer entry).
/// Not scaled by KDE's animation factor: it is a human debounce delay, not an animation duration.
pub const DEFAULT_HIDE_DELAY: Duration = Duration::from_millis(500);

/// Configurable timings for the visibility state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timings {
    pub hide_delay: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self { hide_delay: DEFAULT_HIDE_DELAY }
    }
}

/// Which layer-shell layer the panel window should occupy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelLayer {
    Top,
    Overlay,
}

/// Internal visibility state (Option A only: KWin owns edge activation and slide animation).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Shown,
    /// Waiting for `hide_delay` to elapse before asking KWin to hide the surface.
    HidePending,
    /// Hidden via KWin's `kde_auto_hide_screen_edge_v1::activate()`.
    Hidden,
}

/// Inputs to the visibility state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Pointer entered the panel window.
    PointerEnter,
    /// Pointer left the panel window.
    PointerLeave,
    /// Dodge task view reports whether any window currently overlaps the panel's region.
    OverlapChanged(bool),
    /// A popup, menu, or urgent state holds the panel open (`true`) or releases it (`false`).
    HoldChanged(bool),
    /// Config reload or Pin toggle changed enabled status or effective visibility.
    ModeChanged { enabled: Enabled, mode: Visibility },
    /// One-shot hide timer fired with its generation token; stale tokens are ignored.
    TimerFired(u64),
}

/// Instruction for the glue's single-shot hide-delay timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerAction {
    /// Leave any currently armed timer untouched.
    Keep,
    /// Cancel the currently armed timer.
    Cancel,
    /// Arm (replacing any prior timer) a one-shot timer for `delay` carrying `token`.
    Arm { token: u64, delay: Duration },
}

/// Outputs produced on initialisation and after every event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Actions {
    /// `true` -> call KWin `activate()` (hide); `false` -> `deactivate()` (keep shown).
    pub hide_surface: bool,
    pub layer: PanelLayer,
    pub exclusive_zone: i32,
    pub watch_overlap: bool,
    pub timer: TimerAction,
}

/// Effective visibility after applying Pin state.
pub fn effective_visibility(
    base: Visibility,
    pinned_visibility: Option<Visibility>,
    pinned: bool,
) -> Visibility {
    if pinned {
        pinned_visibility.unwrap_or(base)
    } else {
        base
    }
}

/// Pure visibility controller for one panel instance.
#[derive(Clone, Debug, PartialEq)]
pub struct VisibilityMachine {
    enabled: Enabled,
    mode: Visibility,
    window_thickness: f64,
    timings: Timings,
    state: State,
    hovered: bool,
    overlapping: bool,
    held: bool,
    next_token: u64,
    active_timer: Option<u64>,
}

impl VisibilityMachine {
    /// Creates a new state machine. `On` + `AutoHide` starts `Hidden` so there is no login flash;
    /// every other mode starts `Shown`. Call `actions()` to obtain the initial outputs to apply.
    pub fn new(
        enabled: Enabled,
        mode: Visibility,
        window_thickness: f64,
        timings: Timings,
    ) -> Self {
        let state = if enabled == Enabled::On && mode == Visibility::AutoHide {
            State::Hidden
        } else {
            State::Shown
        };
        Self {
            enabled,
            mode,
            window_thickness,
            timings,
            state,
            hovered: false,
            overlapping: false,
            held: false,
            next_token: 1,
            active_timer: None,
        }
    }

    #[cfg(test)]
    pub fn state(&self) -> State {
        self.state
    }

    /// Steady-state outputs for the current state (with `TimerAction::Keep`).
    pub fn actions(&self) -> Actions {
        self.actions_with(TimerAction::Keep)
    }

    /// Processes one event and returns the resulting `Actions` for the glue to apply.
    pub fn handle(&mut self, event: Event) -> Actions {
        let timer = match event {
            Event::PointerEnter => {
                self.hovered = true;
                self.reconcile()
            }
            Event::PointerLeave => {
                self.hovered = false;
                self.reconcile()
            }
            Event::OverlapChanged(overlaps) => {
                // Ignore stale overlap notifications when not actively watching dodge overlap.
                if self.watch_overlap() {
                    self.overlapping = overlaps;
                    self.reconcile()
                } else {
                    TimerAction::Keep
                }
            }
            Event::HoldChanged(held) => {
                self.held = held;
                self.reconcile()
            }
            Event::ModeChanged { enabled, mode } => {
                self.enabled = enabled;
                self.mode = mode;
                if !self.watch_overlap() {
                    // Drop stale overlap state when the dodge TaskView is closed.
                    self.overlapping = false;
                }
                self.reconcile()
            }
            Event::TimerFired(token) => {
                if self.state == State::HidePending && self.active_timer == Some(token) {
                    self.active_timer = None;
                    self.state = if self.should_hide() {
                        State::Hidden
                    } else {
                        State::Shown
                    };
                }
                TimerAction::Keep
            }
        };
        self.actions_with(timer)
    }

    fn watch_overlap(&self) -> bool {
        self.enabled == Enabled::On && self.mode == Visibility::Dodge
    }

    fn layer(&self) -> PanelLayer {
        match self.enabled {
            Enabled::On => PanelLayer::Top,
            Enabled::Compare | Enabled::Off => PanelLayer::Overlay,
        }
    }

    fn exclusive_zone(&self) -> i32 {
        strip::exclusive_zone_for(self.enabled, self.mode, self.window_thickness)
    }

    fn should_hide(&self) -> bool {
        if self.enabled != Enabled::On || self.hovered || self.held {
            return false;
        }
        match self.mode {
            Visibility::Normal | Visibility::Below => false,
            Visibility::AutoHide => true,
            Visibility::Dodge => self.overlapping,
        }
    }

    fn arm_hide(&mut self) -> TimerAction {
        let token = self.next_token;
        self.next_token = self.next_token.wrapping_add(1).max(1);
        self.state = State::HidePending;
        self.active_timer = Some(token);
        TimerAction::Arm { token, delay: self.timings.hide_delay }
    }

    fn cancel_timer(&mut self) -> TimerAction {
        if self.active_timer.take().is_some() {
            TimerAction::Cancel
        } else {
            TimerAction::Keep
        }
    }

    fn reconcile(&mut self) -> TimerAction {
        if self.should_hide() {
            match self.state {
                State::Shown => self.arm_hide(),
                State::HidePending | State::Hidden => TimerAction::Keep,
            }
        } else {
            self.state = State::Shown;
            self.cancel_timer()
        }
    }

    fn actions_with(&self, timer: TimerAction) -> Actions {
        Actions {
            hide_surface: self.state == State::Hidden,
            layer: self.layer(),
            exclusive_zone: self.exclusive_zone(),
            watch_overlap: self.watch_overlap(),
            timer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(enabled: Enabled, mode: Visibility) -> VisibilityMachine {
        VisibilityMachine::new(enabled, mode, 40.0, Timings::default())
    }

    #[test]
    fn initial_mode_table_matches_plan() {
        let cases = [
            (Enabled::On, Visibility::Normal, State::Shown, false, PanelLayer::Top, 40, false),
            (Enabled::On, Visibility::Below, State::Shown, false, PanelLayer::Top, -1, false),
            (Enabled::On, Visibility::AutoHide, State::Hidden, true, PanelLayer::Top, -1, false),
            (Enabled::On, Visibility::Dodge, State::Shown, false, PanelLayer::Top, -1, true),
            (Enabled::Compare, Visibility::Normal, State::Shown, false, PanelLayer::Overlay, -1, false),
            (Enabled::Compare, Visibility::AutoHide, State::Shown, false, PanelLayer::Overlay, -1, false),
            (Enabled::Compare, Visibility::Dodge, State::Shown, false, PanelLayer::Overlay, -1, false),
            (Enabled::Off, Visibility::Normal, State::Shown, false, PanelLayer::Overlay, -1, false),
        ];

        for (enabled, mode, state, hide, layer, zone, watch) in cases {
            let m = machine(enabled, mode);
            assert_eq!(m.state(), state, "{enabled:?} {mode:?}");
            assert_eq!(
                m.actions(),
                Actions {
                    hide_surface: hide,
                    layer,
                    exclusive_zone: zone,
                    watch_overlap: watch,
                    timer: TimerAction::Keep,
                },
                "{enabled:?} {mode:?}"
            );
        }
    }

    #[test]
    fn normal_below_and_compare_never_hide() {
        for (enabled, mode) in [
            (Enabled::On, Visibility::Normal),
            (Enabled::On, Visibility::Below),
            (Enabled::Compare, Visibility::AutoHide),
            (Enabled::Compare, Visibility::Dodge),
        ] {
            let mut m = machine(enabled, mode);
            for ev in [
                Event::OverlapChanged(true),
                Event::PointerEnter,
                Event::PointerLeave,
                Event::HoldChanged(true),
                Event::HoldChanged(false),
            ] {
                let a = m.handle(ev);
                assert_eq!(m.state(), State::Shown, "{enabled:?} {mode:?} after {ev:?}");
                assert!(!a.hide_surface);
                assert_eq!(a.timer, TimerAction::Keep);
            }
        }
    }

    #[test]
    fn autohide_starts_hidden_and_a_visit_rearms_hide() {
        // KWin sends no "un-hidden" event (A5c), so there is no edge event: the panel slides in under the pointer, GTK sees
        // PointerEnter, and PointerLeave arms the hide again.
        let mut m = machine(Enabled::On, Visibility::AutoHide);
        assert_eq!(m.state(), State::Hidden);
        assert!(m.actions().hide_surface);

        m.handle(Event::PointerEnter);
        let a = m.handle(Event::PointerLeave);
        assert_eq!(m.state(), State::HidePending);
        assert!(!a.hide_surface);
        let TimerAction::Arm { token, delay } = a.timer else {
            panic!("expected Arm, got {:?}", a.timer);
        };
        assert_eq!(delay, DEFAULT_HIDE_DELAY);

        let a = m.handle(Event::TimerFired(token));
        assert_eq!(m.state(), State::Hidden);
        assert!(a.hide_surface);
        assert_eq!(a.timer, TimerAction::Keep);
    }

    #[test]
    fn autohide_hide_delay_is_cancelled_by_pointer_enter_or_hold() {
        let mut m = machine(Enabled::On, Visibility::AutoHide);

        // Hidden -> PointerEnter (shown) -> PointerLeave -> HidePending -> cancelled by PointerEnter.
        m.handle(Event::PointerEnter);
        let a = m.handle(Event::PointerLeave);
        let TimerAction::Arm { token: t1, .. } = a.timer else { panic!("expected Arm") };
        let a = m.handle(Event::PointerEnter);
        assert_eq!(m.state(), State::Shown);
        assert!(!a.hide_surface);
        assert_eq!(a.timer, TimerAction::Cancel);

        // PointerLeave re-arms with a fresh token; HoldChanged(true) cancels it.
        let a = m.handle(Event::PointerLeave);
        assert_eq!(m.state(), State::HidePending);
        let TimerAction::Arm { token: t2, .. } = a.timer else { panic!("expected Arm") };
        assert_ne!(t1, t2);
        let a = m.handle(Event::HoldChanged(true));
        assert_eq!(m.state(), State::Shown);
        assert_eq!(a.timer, TimerAction::Cancel);

        // Releasing hold re-arms and firing hides.
        let a = m.handle(Event::HoldChanged(false));
        let TimerAction::Arm { token: t3, .. } = a.timer else { panic!("expected Arm") };
        let a = m.handle(Event::TimerFired(t3));
        assert_eq!(m.state(), State::Hidden);
        assert!(a.hide_surface);
    }

    #[test]
    fn autohide_pointer_enter_directly_from_hidden_shows_then_hides_on_leave() {
        // KWin's protocol has no unhide event; GTK often learns of unhide via PointerEnter.
        let mut m = machine(Enabled::On, Visibility::AutoHide);
        assert_eq!(m.state(), State::Hidden);

        let a = m.handle(Event::PointerEnter);
        assert_eq!(m.state(), State::Shown);
        assert!(!a.hide_surface);
        assert_eq!(a.timer, TimerAction::Keep);

        let a = m.handle(Event::PointerLeave);
        assert_eq!(m.state(), State::HidePending);
        let TimerAction::Arm { token, delay } = a.timer else { panic!("expected Arm") };
        assert_eq!(delay, DEFAULT_HIDE_DELAY);

        let a = m.handle(Event::TimerFired(token));
        assert_eq!(m.state(), State::Hidden);
        assert!(a.hide_surface);
    }

    #[test]
    fn hold_shows_a_hidden_panel_immediately() {
        let mut m = machine(Enabled::On, Visibility::AutoHide);
        assert_eq!(m.state(), State::Hidden);

        let a = m.handle(Event::HoldChanged(true));
        assert_eq!(m.state(), State::Shown);
        assert!(!a.hide_surface);
        assert_eq!(a.timer, TimerAction::Keep);
    }

    #[test]
    fn dodge_hides_only_when_overlapping_and_unhovered_and_shows_immediately_when_clear() {
        let mut m = machine(Enabled::On, Visibility::Dodge);
        assert_eq!(m.state(), State::Shown);
        assert!(m.actions().watch_overlap);

        // Hover prevents hiding while overlapping.
        m.handle(Event::PointerEnter);
        let a = m.handle(Event::OverlapChanged(true));
        assert_eq!(m.state(), State::Shown);
        assert_eq!(a.timer, TimerAction::Keep);

        // Leaving while still overlapping starts the hide timer.
        let a = m.handle(Event::PointerLeave);
        assert_eq!(m.state(), State::HidePending);
        let TimerAction::Arm { token: t1, .. } = a.timer else { panic!("expected Arm") };

        // Overlap clearing during HidePending cancels the timer.
        let a = m.handle(Event::OverlapChanged(false));
        assert_eq!(m.state(), State::Shown);
        assert_eq!(a.timer, TimerAction::Cancel);

        // Overlap returning hides after delay.
        let a = m.handle(Event::OverlapChanged(true));
        let TimerAction::Arm { token: t2, .. } = a.timer else { panic!("expected Arm") };
        assert_ne!(t1, t2);
        let a = m.handle(Event::TimerFired(t2));
        assert_eq!(m.state(), State::Hidden);
        assert!(a.hide_surface);

        // Overlap clearing while Hidden shows immediately.
        let a = m.handle(Event::OverlapChanged(false));
        assert_eq!(m.state(), State::Shown);
        assert!(!a.hide_surface);
        assert_eq!(a.timer, TimerAction::Keep);
    }

    #[test]
    fn stale_timer_tokens_are_ignored() {
        let mut m = machine(Enabled::On, Visibility::Dodge);

        let TimerAction::Arm { token: t1, .. } = m.handle(Event::OverlapChanged(true)).timer else {
            panic!("expected Arm");
        };
        assert_eq!(m.handle(Event::PointerEnter).timer, TimerAction::Cancel);

        // Stale t1 while Shown does nothing.
        assert_eq!(m.handle(Event::TimerFired(t1)).timer, TimerAction::Keep);
        assert_eq!(m.state(), State::Shown);

        // Re-arm -> t2; stale t1 must not hide the panel prematurely.
        let TimerAction::Arm { token: t2, .. } = m.handle(Event::PointerLeave).timer else {
            panic!("expected Arm");
        };
        assert_ne!(t1, t2);
        m.handle(Event::TimerFired(t1));
        assert_eq!(m.state(), State::HidePending);

        // Matching t2 hides.
        let a = m.handle(Event::TimerFired(t2));
        assert_eq!(m.state(), State::Hidden);
        assert!(a.hide_surface);
    }

    #[test]
    fn mode_changes_update_zone_layer_overlap_watch_and_clear_stale_overlap() {
        let mut m = VisibilityMachine::new(Enabled::On, Visibility::Dodge, 52.0, Timings::default());

        // Hide via overlap.
        let TimerAction::Arm { token, .. } = m.handle(Event::OverlapChanged(true)).timer else {
            panic!("expected Arm");
        };
        m.handle(Event::TimerFired(token));
        assert_eq!(m.state(), State::Hidden);

        // Pin Dodge -> Normal: immediately shown, reserves 52 px, stops watching overlap.
        let a = m.handle(Event::ModeChanged { enabled: Enabled::On, mode: Visibility::Normal });
        assert_eq!(m.state(), State::Shown);
        assert!(!a.hide_surface);
        assert_eq!(a.exclusive_zone, 52);
        assert!(!a.watch_overlap);
        assert_eq!(a.layer, PanelLayer::Top);

        // Stale OverlapChanged(true) while not in Dodge is ignored.
        m.handle(Event::OverlapChanged(true));
        assert_eq!(m.state(), State::Shown);

        // Unpin back to Dodge: drops exclusive zone, resumes watching, stays Shown (overlap reset).
        let a = m.handle(Event::ModeChanged { enabled: Enabled::On, mode: Visibility::Dodge });
        assert_eq!(m.state(), State::Shown);
        assert_eq!(a.exclusive_zone, -1);
        assert!(a.watch_overlap);
        assert_eq!(a.timer, TimerAction::Keep);

        // Entering Compare during HidePending cancels timer and moves to Overlay.
        m.handle(Event::OverlapChanged(true));
        assert_eq!(m.state(), State::HidePending);
        let a = m.handle(Event::ModeChanged { enabled: Enabled::Compare, mode: Visibility::Dodge });
        assert_eq!(m.state(), State::Shown);
        assert_eq!(a.layer, PanelLayer::Overlay);
        assert_eq!(a.exclusive_zone, -1);
        assert!(!a.watch_overlap);
        assert_eq!(a.timer, TimerAction::Cancel);
    }

    #[test]
    fn custom_timings_and_effective_visibility_helper() {
        let timings = Timings { hide_delay: Duration::from_millis(750) };
        let mut m = VisibilityMachine::new(Enabled::On, Visibility::AutoHide, 36.0, timings);
        m.handle(Event::PointerEnter);
        let a = m.handle(Event::PointerLeave);
        assert_eq!(a.timer, TimerAction::Arm { token: 1, delay: Duration::from_millis(750) });

        assert_eq!(effective_visibility(Visibility::Dodge, Some(Visibility::Below), false), Visibility::Dodge);
        assert_eq!(effective_visibility(Visibility::Dodge, Some(Visibility::Below), true), Visibility::Below);
        assert_eq!(effective_visibility(Visibility::Dodge, None, true), Visibility::Dodge);
    }
}
