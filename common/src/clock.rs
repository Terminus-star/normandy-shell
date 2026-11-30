//! One clock tick for every clock a process draws (plan-panels-tray.md, step A0).
//!
//! A `ClockTick` is ONE glib timer per process (`ClockTick::shared`, a thread-local: all GTK code runs on the main
//! thread, so in normandy-host the HUD and panel modules get the same one). It is armed for the next **wall-clock
//! boundary**, the next whole second while any subscriber shows seconds, else the next whole minute, plus `SLACK_MS`,
//! and armed again after each fire. So it never drifts and never fires in between. (A fixed 1 s interval drifts
//! against the wall clock and wakes 60 times a minute for a clock that changes once.)
//!
//! Subscribers say what they show (`ClockFace`) and are called only when THEIR shown text changes (`face_key`).
//! What they draw is up to them; the tick only decides when.
//!
//! Re-checks outside the schedule:
//!   * resume from sleep: logind's `PrepareForSleep(false)` on the system bus. glib timeouts count CLOCK_MONOTONIC,
//!     which stops while the machine sleeps, so without this a minute clock could show the time from before the sleep
//!     for up to a minute after waking;
//!   * a timezone change: a file monitor on /etc/localtime (what timedatectl set-timezone replaces). Every subscriber
//!     is then called, whatever its key says, because glib's local timezone may be cached for the process;
//!   * a 12/24 h (or seconds) change is the subscriber's own setting: it calls `ClockSubscription::set_face`, which
//!     re-arms at once and says whether the shown text changed.
//! Each fire also reads the real time again and arms from it, so a clock set by NTP or by hand is right by the next
//! boundary at the latest.
//!
//! Time comes from glib (`glib::DateTime::now_local`), so this module needs no extra crate.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::gio::{self, prelude::*};
use gtk::glib;

/// How long after the boundary the timer fires: enough that a timer which wakes a hair early (the monotonic and the
/// real-time clock are not the same clock) still reads the new second or minute. 5 ms is far below what anyone sees.
pub const SLACK_MS: i64 = 5;

/// What one clock shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClockFace {
    pub shows_seconds: bool,
    pub use_24h: bool,
    /// The date's format (strftime-like, as the subscriber draws it), or empty for no date. Every date format changes
    /// at most once a day, so the key carries the calendar date whenever this is non-empty, not the formatted text.
    pub date_format: String,
}

/// The wall-clock fields a clock's text is made of (local time).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fields {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
}

impl Fields {
    pub fn of(now: &glib::DateTime) -> Self {
        Self {
            year: now.year(),
            month: now.month(),
            day: now.day_of_month(),
            hour: now.hour(),
            minute: now.minute(),
            second: now.second(),
        }
    }
}

/// A string that changes exactly when the text `face` shows for `now` changes. The hour is kept 0-23 in both
/// formats (12 h with AM/PM shows the same information), and the format itself is part of the key, so switching
/// 12/24 h, seconds or the date on or off changes the key too.
pub fn face_key(now: &Fields, face: &ClockFace) -> String {
    let mut key = format!("{} {:02}:{:02}", if face.use_24h { "24h" } else { "12h" }, now.hour, now.minute);
    if face.shows_seconds {
        key.push_str(&format!(":{:02}", now.second));
    }
    if !face.date_format.is_empty() {
        key.push_str(&format!(" {}-{}-{} {}", now.year, now.month, now.day, face.date_format));
    }
    key
}

/// The next wall-clock boundary strictly after `now_unix_ms` (milliseconds since the Unix epoch): the next whole
/// second, or with `shows_seconds` false the next whole minute. Computed on the epoch, not on local time: every UTC
/// offset in use today is a whole number of minutes (Nepal's +05:45 included), so a local minute starts on a UTC
/// minute, and a DST or timezone change moves the shown text, never the boundary.
pub fn next_boundary(now_unix_ms: i64, shows_seconds: bool) -> i64 {
    let step = if shows_seconds { 1_000 } else { 60_000 };
    (now_unix_ms.div_euclid(step) + 1) * step
}

/// How long to wait from `now_unix_ms` for the next fire: to the boundary plus `SLACK_MS`, never less than 1 ms.
pub fn fire_delay_ms(now_unix_ms: i64, shows_seconds: bool) -> u64 {
    (next_boundary(now_unix_ms, shows_seconds) - now_unix_ms + SLACK_MS).max(1) as u64
}

// ---- the pure part: who is subscribed and who must be told ----

struct Sub {
    id: u64,
    face: ClockFace,
    key: String,
    notify: Rc<dyn Fn()>,
}

/// The subscribers and their last keys. No glib here, so it is tested without a main loop.
#[derive(Default)]
struct Subscribers {
    subs: Vec<Sub>,
    next_id: u64,
}

impl Subscribers {
    fn add(&mut self, face: ClockFace, notify: Rc<dyn Fn()>, now: &Fields) -> u64 {
        self.next_id += 1;
        let key = face_key(now, &face);
        self.subs.push(Sub { id: self.next_id, face, key, notify });
        self.next_id
    }

    fn remove(&mut self, id: u64) {
        self.subs.retain(|s| s.id != id);
    }

    /// Changes one subscriber's face; true when that changes its shown text now.
    fn set_face(&mut self, id: u64, face: ClockFace, now: &Fields) -> bool {
        let Some(sub) = self.subs.iter_mut().find(|s| s.id == id) else { return false };
        let key = face_key(now, &face);
        sub.face = face;
        let changed = key != sub.key;
        sub.key = key;
        changed
    }

    /// None with nobody subscribed (no timer at all), else whether anyone shows seconds.
    fn needs_seconds(&self) -> Option<bool> {
        (!self.subs.is_empty()).then(|| self.subs.iter().any(|s| s.face.shows_seconds))
    }

    /// Stores every subscriber's key for `now` and returns the callbacks of those whose key changed (`force`: all).
    fn changed(&mut self, now: &Fields, force: bool) -> Vec<Rc<dyn Fn()>> {
        let mut out = Vec::new();
        for sub in &mut self.subs {
            let key = face_key(now, &sub.face);
            if force || key != sub.key {
                sub.key = key;
                out.push(Rc::clone(&sub.notify));
            }
        }
        out
    }
}

// ---- the glib part: the one timer ----

struct Inner {
    subs: RefCell<Subscribers>,
    /// The armed timer, and whether it is armed for seconds.
    timer: RefCell<Option<glib::SourceId>>,
    armed_for: Cell<Option<bool>>,
    /// How many times a timer was armed (tests and debugging).
    arms: Cell<u64>,
    _sleep: RefCell<Option<gio::SignalSubscription>>,
    _tz_monitor: RefCell<Option<gio::FileMonitor>>,
}

fn now() -> (i64, Fields) {
    match glib::DateTime::now_local() {
        Ok(dt) => (dt.to_unix() * 1_000 + (dt.microsecond() / 1_000) as i64, Fields::of(&dt)),
        Err(_) => {
            // only if glib cannot read the time at all; fall back to the epoch time in UTC fields
            let ms = glib::real_time() / 1_000;
            let fields = glib::DateTime::from_unix_utc(ms / 1_000).map(|d| Fields::of(&d)).unwrap_or(Fields {
                year: 1970,
                month: 1,
                day: 1,
                hour: 0,
                minute: 0,
                second: 0,
            });
            (ms, fields)
        }
    }
}

impl Inner {
    /// Arms (or cancels) the timer for what the subscribers need now. `refire` re-arms even if the need is unchanged.
    fn arm(self: &Rc<Self>, refire: bool) {
        let need = self.subs.borrow().needs_seconds();
        if !refire && need == self.armed_for.get() && self.timer.borrow().is_some() == need.is_some() {
            return;
        }
        if let Some(id) = self.timer.borrow_mut().take() {
            id.remove();
        }
        self.armed_for.set(need);
        let Some(seconds) = need else { return };
        let (now_ms, _) = now();
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(Duration::from_millis(fire_delay_ms(now_ms, seconds)), move || {
            let Some(inner) = weak.upgrade() else { return };
            // this source is finished (a once-timeout); forget its id instead of removing it
            inner.timer.borrow_mut().take();
            inner.check(false);
        });
        *self.timer.borrow_mut() = Some(id);
        self.arms.set(self.arms.get() + 1);
    }

    /// Reads the time, re-arms, then calls whoever's text changed (`force`: everyone). The callbacks run after every
    /// borrow is released, so one may drop or change its subscription.
    fn check(self: &Rc<Self>, force: bool) {
        let (_, fields) = now();
        let notify = self.subs.borrow_mut().changed(&fields, force);
        self.arm(true);
        for f in notify {
            f();
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(id) = self.timer.get_mut().take() {
            id.remove();
        }
    }
}

thread_local! {
    static SHARED: RefCell<Weak<Inner>> = const { RefCell::new(Weak::new()) };
}

/// A handle on the process's clock tick. Cheap to clone; the tick lives while any handle or subscription does.
#[derive(Clone)]
pub struct ClockTick(Rc<Inner>);

impl ClockTick {
    /// The one tick of this thread (created on first use). Everything that draws a clock calls this.
    pub fn shared() -> Self {
        SHARED.with(|shared| {
            if let Some(inner) = shared.borrow().upgrade() {
                return ClockTick(inner);
            }
            let inner = Rc::new(Inner {
                subs: RefCell::new(Subscribers::default()),
                timer: RefCell::new(None),
                armed_for: Cell::new(None),
                arms: Cell::new(0),
                _sleep: RefCell::new(None),
                _tz_monitor: RefCell::new(None),
            });
            watch_outside_changes(&inner);
            *shared.borrow_mut() = Rc::downgrade(&inner);
            ClockTick(inner)
        })
    }

    /// Calls `notify` whenever the text `face` shows changes (not at subscribe: draw the first frame yourself).
    /// Dropping the returned subscription unsubscribes.
    pub fn subscribe(&self, face: ClockFace, notify: impl Fn() + 'static) -> ClockSubscription {
        let (_, fields) = now();
        let id = self.0.subs.borrow_mut().add(face, Rc::new(notify), &fields);
        self.0.arm(false);
        ClockSubscription { inner: Rc::clone(&self.0), id }
    }

    /// Whether two handles are the same tick (one timer).
    pub fn same_as(&self, other: &ClockTick) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// 1 while anyone is subscribed, else 0: there is never more than one timer per tick.
    pub fn live_timers(&self) -> usize {
        usize::from(self.0.timer.borrow().is_some())
    }

    /// How often a timer was armed so far (each fire re-arms; a subscriber needing seconds re-arms once).
    pub fn arms(&self) -> u64 {
        self.0.arms.get()
    }
}

/// One clock's subscription; dropping it unsubscribes (and the last one stops the timer).
pub struct ClockSubscription {
    inner: Rc<Inner>,
    id: u64,
}

impl ClockSubscription {
    /// Changes what this clock shows (seconds on/off, 12/24 h, date). The timer is re-armed at once for the new need.
    /// Returns true when the shown text is different now, so the caller redraws.
    pub fn set_face(&self, face: ClockFace) -> bool {
        let (_, fields) = now();
        let changed = self.inner.subs.borrow_mut().set_face(self.id, face, &fields);
        self.inner.arm(false);
        changed
    }

    pub fn tick(&self) -> ClockTick {
        ClockTick(Rc::clone(&self.inner))
    }
}

impl Drop for ClockSubscription {
    fn drop(&mut self) {
        if let Ok(mut subs) = self.inner.subs.try_borrow_mut() {
            subs.remove(self.id);
        }
        self.inner.arm(false);
    }
}

/// Resume from sleep (logind) and a timezone change (/etc/localtime) trigger a check outside the schedule.
fn watch_outside_changes(inner: &Rc<Inner>) {
    if let Ok(system) = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE) {
        let weak = Rc::downgrade(inner);
        let sub = system.subscribe_to_signal(
            Some("org.freedesktop.login1"),
            Some("org.freedesktop.login1.Manager"),
            Some("PrepareForSleep"),
            Some("/org/freedesktop/login1"),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                // PrepareForSleep(true) before sleeping, (false) after waking up
                let Some((going_to_sleep,)) = signal.parameters.get::<(bool,)>() else { return };
                if let (false, Some(inner)) = (going_to_sleep, weak.upgrade()) {
                    inner.check(false);
                }
            },
        );
        *inner._sleep.borrow_mut() = Some(sub);
    }
    // /etc/localtime is a symlink that timedated replaces; glib watches the directory entry, so a new link is seen.
    if let Ok(monitor) =
        gio::File::for_path("/etc/localtime").monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
    {
        let weak = Rc::downgrade(inner);
        monitor.connect_changed(move |_m, _file, _other, event| {
            if matches!(
                event,
                gio::FileMonitorEvent::ChangesDoneHint
                    | gio::FileMonitorEvent::Created
                    | gio::FileMonitorEvent::MovedIn
                    | gio::FileMonitorEvent::Renamed
            ) {
                if let Some(inner) = weak.upgrade() {
                    inner.check(true);
                }
            }
        });
        *inner._tz_monitor.borrow_mut() = Some(monitor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;

    fn face(shows_seconds: bool) -> ClockFace {
        ClockFace { shows_seconds, use_24h: true, date_format: "%d/%m/%y".into() }
    }

    /// The local fields of `unix_ms` in `zone` (an IANA name, from the system's tzdata, or "+05:45" style).
    fn fields_in(unix_ms: i64, zone: &str) -> Fields {
        // TimeZone::new falls back to UTC for an unknown name; make sure the zone really loaded
        let tz = glib::TimeZone::new(Some(zone));
        assert!(zone == "UTC" || tz.identifier() != "UTC", "timezone {zone} is not installed");
        let dt = glib::DateTime::from_unix_utc(unix_ms.div_euclid(1_000)).unwrap().to_timezone(&tz).unwrap();
        Fields::of(&dt)
    }

    /// 2026-11-22 10:15:00 UTC, a whole minute.
    const T0: i64 = 1_795_342_500_000;

    #[test]
    fn the_next_boundary_is_the_next_whole_second_or_minute() {
        assert_eq!(T0 % MIN, 0);
        assert_eq!(next_boundary(T0 + 59_999, false), T0 + MIN, "59.999 s: the next minute");
        assert_eq!(next_boundary(T0 + 59_999, true), T0 + MIN, "59.999 s: also the next second");
        assert_eq!(next_boundary(T0, false), T0 + MIN, "exactly on a boundary: the following one");
        assert_eq!(next_boundary(T0 + 1, true), T0 + 1_000);
        assert_eq!(next_boundary(T0 + 30_500, true), T0 + 31_000);
        assert_eq!(next_boundary(-1, false), 0, "before 1970 rounds the right way too");
        assert_eq!(fire_delay_ms(T0 + 59_999, false), 1 + SLACK_MS as u64);
        assert_eq!(fire_delay_ms(T0 + 3, true), 997 + SLACK_MS as u64);
        assert_eq!(fire_delay_ms(T0, false), (MIN + SLACK_MS) as u64, "a fire right on time waits a full minute");
    }

    #[test]
    fn boundaries_are_local_whole_minutes_in_any_zone() {
        for zone in ["UTC", "Europe/Berlin", "America/New_York", "Asia/Kathmandu", "Asia/Kolkata", "+05:45"] {
            for now in [T0 + 12_345, T0 + 59_999, T0 + 7 * MIN + 1] {
                let b = next_boundary(now, false);
                let f = fields_in(b, zone);
                assert_eq!(f.second, 0, "{zone}: the boundary is a local whole minute");
                assert!(b > now && b - now <= MIN);
            }
        }
    }

    #[test]
    fn a_dst_jump_changes_the_text_not_the_boundary() {
        // 2026-03-08 in New York: 01:59:59.999 EST, then 03:00 EDT (07:00 UTC).
        let jump = 1_772_953_200_000;
        let before = jump - 1;
        assert_eq!(next_boundary(before, false), jump, "the boundary is the jump itself");
        let (a, b) = (fields_in(before, "America/New_York"), fields_in(jump + SLACK_MS, "America/New_York"));
        assert_eq!((a.hour, a.minute), (1, 59));
        assert_eq!((b.hour, b.minute), (3, 0), "the hour 02 never happens");
        let mut subs = Subscribers::default();
        let hits = Rc::new(Cell::new(0));
        let h = Rc::clone(&hits);
        subs.add(face(false), Rc::new(move || h.set(h.get() + 1)), &a);
        assert_eq!(subs.changed(&b, false).len(), 1);
        // the autumn jump back repeats 01:00-01:59; each minute still changes once
        let back = 1_793_512_800_000; // 2026-11-01 06:00 UTC = 01:00 EST again
        let (c, d) = (fields_in(back - 1, "America/New_York"), fields_in(back + SLACK_MS, "America/New_York"));
        assert_eq!((c.hour, c.minute, d.hour, d.minute), (1, 59, 1, 0));
        assert_ne!(face_key(&c, &face(false)), face_key(&d, &face(false)));
    }

    #[test]
    fn a_timezone_change_between_fires_is_a_text_change() {
        let mut subs = Subscribers::default();
        subs.add(face(false), Rc::new(|| {}), &fields_in(T0, "Europe/Berlin"));
        assert_eq!(subs.changed(&fields_in(T0 + 5, "Europe/Berlin"), false).len(), 0);
        assert_eq!(subs.changed(&fields_in(T0 + 5, "Asia/Kathmandu"), false).len(), 1, "moved to +05:45");
        assert_eq!(subs.changed(&fields_in(T0 + 5, "Asia/Kathmandu"), true).len(), 1, "forced: called anyway");
    }

    #[test]
    fn subscribers_are_called_only_when_their_text_changes() {
        let mut subs = Subscribers::default();
        let (secs, mins) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (s, m) = (Rc::clone(&secs), Rc::clone(&mins));
        let start = fields_in(T0, "UTC");
        subs.add(face(true), Rc::new(move || s.set(s.get() + 1)), &start);
        let minute_id = subs.add(face(false), Rc::new(move || m.set(m.get() + 1)), &start);
        assert_eq!(subs.needs_seconds(), Some(true));
        // a minute of second boundaries: the seconds clock 59 times, the minute clock never, then both at :00
        for i in 1..60 {
            for f in subs.changed(&fields_in(T0 + i * 1_000 + SLACK_MS, "UTC"), false) {
                f();
            }
        }
        assert_eq!((secs.get(), mins.get()), (59, 0));
        for f in subs.changed(&fields_in(T0 + MIN + SLACK_MS, "UTC"), false) {
            f();
        }
        assert_eq!((secs.get(), mins.get()), (60, 1));
        // the same time again (an early or repeated fire) calls nobody
        assert!(subs.changed(&fields_in(T0 + MIN + 500, "UTC"), false).is_empty());
        // a face change is reported to the caller, not through the callback
        let now = fields_in(T0 + MIN, "UTC");
        assert!(subs.set_face(minute_id, ClockFace { use_24h: false, ..face(false) }, &now));
        assert!(!subs.set_face(minute_id, ClockFace { use_24h: false, ..face(false) }, &now), "same face: no change");
        subs.remove(1);
        assert_eq!(subs.needs_seconds(), Some(false), "only the minute clock is left");
        subs.remove(minute_id);
        assert_eq!(subs.needs_seconds(), None, "nobody: no timer");
    }

    #[test]
    fn the_key_follows_the_face() {
        let f = fields_in(T0 + 22 * 3_600_000, "UTC");
        let k = |shows_seconds, use_24h, date: &str| face_key(&f, &ClockFace { shows_seconds, use_24h, date_format: date.into() });
        assert_ne!(k(false, true, ""), k(false, false, ""), "12/24 h");
        assert_ne!(k(false, true, ""), k(true, true, ""), "seconds");
        assert_ne!(k(false, true, ""), k(false, true, "%d/%m/%y"), "date");
        let am = fields_in(T0, "UTC");
        assert_ne!(face_key(&am, &face(false)), face_key(&fields_in(T0 + 12 * 3_600_000, "UTC"), &face(false)), "AM/PM");
    }

    /// The only test that touches glib's main context (so parallel tests never fight over it): two subscribers on the
    /// shared tick are one timer, it really fires at the next second, and the last drop stops it.
    #[test]
    fn two_subscribers_share_one_timer() {
        let context = glib::MainContext::default();
        let _owner = context.acquire().expect("the default main context");
        let (a, b) = (ClockTick::shared(), ClockTick::shared());
        assert!(a.same_as(&b), "one tick per thread");
        assert_eq!(a.live_timers(), 0, "nobody subscribed: no timer");
        let hits = Rc::new(Cell::new(0));
        let h = Rc::clone(&hits);
        let minute = a.subscribe(face(false), || {});
        assert_eq!((a.live_timers(), a.arms()), (1, 1));
        let seconds = b.subscribe(face(true), move || h.set(h.get() + 1));
        assert_eq!((a.live_timers(), a.arms()), (1, 2), "re-armed for seconds, still one timer");
        let again = b.subscribe(face(true), || {});
        assert_eq!((a.live_timers(), a.arms()), (1, 2), "a third clock with the same need changes nothing");
        assert!(minute.tick().same_as(&seconds.tick()));
        // wait (at most 1.5 s) for the next second boundary
        let deadline = std::time::Instant::now() + Duration::from_millis(1_500);
        while hits.get() == 0 && std::time::Instant::now() < deadline {
            context.iteration(true);
        }
        assert_eq!(hits.get(), 1, "the seconds clock was called once at the next second");
        assert_eq!(a.live_timers(), 1, "and the timer is armed again, once");
        drop(seconds);
        drop(again);
        assert_eq!(a.live_timers(), 1, "the minute clock keeps it");
        drop(minute);
        assert_eq!(a.live_timers(), 0, "the last drop stops the timer");
    }
}
