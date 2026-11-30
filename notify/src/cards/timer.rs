//! The card's own timer (docs/plan-notifications.md section 4; research 4.3), as a pure state machine given "now" in
//! milliseconds. It is the visible timeout: the top line is `level`.
//!
//! * A card that **waits** (beyond the shown cards) has a timer that is not started: no time passes (the waiting-card
//!   rule; the store's safety timer is the backstop meanwhile).
//! * `show` starts it from full. It counts down only while shown and not held.
//! * `hold` (the pointer is over the card) **pauses** it: the time left is kept and the line stays frozen at its level;
//!   `release` continues from there (owner override M13; KDE restarts from full and hides the line).
//! * `refill` (a replace that changed the notification's `updated` stamp) starts it from full again, with the new
//!   length; a hold in force stays in force.
//! * No length (timeout 0, or critical, research 2.2 / 4.3): never fires, no line.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardTimer {
    /// The full length in ms; None = no timer.
    total: Option<u64>,
    /// Time left at `mark` (or now, when not running).
    left_at_mark: u64,
    /// Some(t) while counting down since t.
    mark: Option<u64>,
    shown: bool,
    held: bool,
}

impl CardTimer {
    /// The timer of a card that is not shown yet: nothing counts.
    pub fn waiting(total_ms: Option<u32>) -> Self {
        let total = total_ms.map(u64::from);
        Self { total, left_at_mark: total.unwrap_or(0), mark: None, shown: false, held: false }
    }

    /// The card is shown: the timer starts (from what is left, which is the full length the first time).
    pub fn show(&mut self, now: u64) {
        self.shown = true;
        if !self.held && self.total.is_some() {
            self.mark = Some(now);
        }
    }

    /// The ms left, or None without a timer.
    pub fn left(&self, now: u64) -> Option<u64> {
        self.total?;
        Some(match self.mark {
            Some(t) => self.left_at_mark.saturating_sub(now.saturating_sub(t)),
            None => self.left_at_mark,
        })
    }

    /// The line: left / total, 1 .. 0; None without a timer.
    pub fn level(&self, now: u64) -> Option<f64> {
        let total = self.total?;
        Some(if total == 0 { 0.0 } else { self.left(now)? as f64 / total as f64 })
    }

    /// The pointer is over the card (or, later, a menu or the reply field holds it): pause.
    pub fn hold(&mut self, now: u64) {
        if let Some(left) = self.left(now) {
            self.left_at_mark = left;
        }
        self.mark = None;
        self.held = true;
    }

    /// The pointer left: continue from what was left.
    pub fn release(&mut self, now: u64) {
        self.held = false;
        if self.shown && self.total.is_some() {
            self.mark = Some(now);
        }
    }

    /// A replace: full again (with the notification's new length).
    pub fn refill(&mut self, now: u64, total_ms: Option<u32>) {
        self.total = total_ms.map(u64::from);
        self.left_at_mark = self.total.unwrap_or(0);
        self.mark = (self.shown && !self.held && self.total.is_some()).then_some(now);
    }

    /// True once the time is up (never without a timer, while waiting, or while held).
    pub fn fired(&self, now: u64) -> bool {
        self.mark.is_some() && self.left(now) == Some(0)
    }

    /// When it will fire if nothing changes: None while it does not run.
    pub fn deadline(&self) -> Option<u64> {
        self.mark.map(|t| t + self.left_at_mark)
    }

    pub fn held(&self) -> bool {
        self.held
    }

    pub fn running(&self) -> bool {
        self.mark.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_down_only_once_shown() {
        // the waiting-card rule (plan section 6): no time passes until the card shows
        let mut t = CardTimer::waiting(Some(5000));
        assert_eq!(t.left(100_000), Some(5000));
        assert!(!t.fired(1_000_000) && !t.running());
        t.show(1000);
        assert_eq!(t.left(3000), Some(3000));
        assert_eq!(t.level(3500), Some(0.5));
        assert_eq!(t.deadline(), Some(6000));
        assert!(!t.fired(5999));
        assert!(t.fired(6000));
        assert_eq!(t.left(9000), Some(0), "never below 0");
    }

    #[test]
    fn hover_pauses_and_leave_continues() {
        // owner override M13: paused, the line frozen at its level, continues from there
        let mut t = CardTimer::waiting(Some(4000));
        t.show(0);
        t.hold(1000);
        assert!(t.held() && !t.running());
        assert_eq!(t.level(1000), Some(0.75));
        assert_eq!(t.level(60_000), Some(0.75), "frozen while held");
        assert!(!t.fired(60_000));
        assert_eq!(t.deadline(), None);
        t.release(60_000);
        assert_eq!(t.left(61_000), Some(2000), "3000 were left, 1000 passed since");
        assert!(t.fired(63_000));
        // not refilled by the hover (KDE would restart from full here)
        let mut u = CardTimer::waiting(Some(4000));
        u.show(0);
        u.hold(3999);
        u.release(5000);
        assert_eq!(u.left(5000), Some(1));
    }

    #[test]
    fn a_replace_refills_to_full_with_the_new_length() {
        let mut t = CardTimer::waiting(Some(5000));
        t.show(0);
        t.refill(4000, Some(3000));
        assert_eq!(t.left(4000), Some(3000));
        assert_eq!(t.level(5500), Some(0.5));
        assert!(t.fired(7000));
        // a refill while held stays held, at full
        let mut h = CardTimer::waiting(Some(5000));
        h.show(0);
        h.hold(2000);
        h.refill(2500, Some(5000));
        assert_eq!(h.level(9000), Some(1.0));
        assert!(h.held() && !h.running());
        h.release(10_000);
        assert!(h.fired(15_000) && !h.fired(14_999));
        // a refill of a waiting card does not start it
        let mut w = CardTimer::waiting(Some(5000));
        w.refill(100, Some(2000));
        assert!(!w.running() && w.left(99_999) == Some(2000));
    }

    #[test]
    fn critical_and_timeout_zero_have_no_timer() {
        // research 2.2, 4.3: no timer, no line, never fires
        let mut t = CardTimer::waiting(None);
        t.show(0);
        assert_eq!((t.left(10), t.level(10)), (None, None));
        assert!(!t.fired(u64::MAX / 2) && !t.running());
        t.hold(5);
        t.release(6);
        assert!(!t.running() && t.deadline().is_none());
        // a replace can give it one (a critical notification replaced by a normal one)
        t.refill(10, Some(1000));
        assert!(t.running() && t.fired(1010));
    }
}
