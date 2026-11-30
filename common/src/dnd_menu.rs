//! Plasma's "Do not disturb" durations (docs/plan-notifications.md S5), shared by the two frontends that offer them:
//! the history panel's switch (notify/src/panel.rs) and the panel bell's right-click menu (panel/src/menus.rs).
//!
//! The rule is the notifications applet's own (plasma-workspace 6.8.3, `FullRepresentation.qml`, the `dndMenu` model,
//! read from the installed plugin's embedded QML): every entry starts from the moment the menu opened,
//!
//! * "For 1 hour" / "For 4 hours": that time plus 1 or 4 hours, seconds set to 0;
//! * "Until this evening": today at 20:00, only before 20:00 (`dndEveningHour`);
//! * "Until tomorrow morning": tomorrow at 06:00, only after 06:59 (`hours > dndMorningHour`, 6);
//! * "Until Monday": next Monday at 06:00, only on a Friday or a Saturday ("Sunday is 0 but for that you can use
//!   until tomorrow morning");
//! * "Until manually disabled": Plasma writes one year ahead ("so we don't need yet another property"). Here it is
//!   `until_unix` 0, which `SetDnd` of io.github.terminus_star.NormandyNotify turns into that same year.
//!
//! Plasma hard-codes the two hours with a "TODO these should be configurable"; so do we, in these constants.

/// `dndMorningHour` and `dndEveningHour` of FullRepresentation.qml.
pub const MORNING_HOUR: i32 = 6;
pub const EVENING_HOUR: i32 = 20;

/// One entry of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// Plasma's English label (its i18n source string).
    pub label: &'static str,
    /// When do-not-disturb ends, Unix seconds; 0 = "Until manually disabled".
    pub until_unix: i64,
}

/// `now` at the given hour of the day `days` later, minutes and seconds 0, in `now`'s time zone.
fn at_hour(now: &glib::DateTime, days: i32, hour: i32) -> Option<i64> {
    let day = now.add_days(days).ok()?;
    let d = glib::DateTime::new(&now.timezone(), day.year(), day.month(), day.day_of_month(), hour, 0, 0.0).ok()?;
    Some(d.to_unix())
}

/// The entries Plasma offers when its menu opens at `now` (local time; tests pass a fixed time zone), in its order.
pub fn choices(now: &glib::DateTime) -> Vec<Choice> {
    let mut out = Vec::new();
    // seconds (and the fraction) set to 0, as `d.setSeconds(0)`
    let whole_minute = glib::DateTime::new(&now.timezone(), now.year(), now.month(), now.day_of_month(), now.hour(), now.minute(), 0.0).ok();
    for (hours, label) in [(1, "For 1 hour"), (4, "For 4 hours")] {
        if let Some(t) = whole_minute.as_ref().and_then(|d| d.add_hours(hours).ok()) {
            out.push(Choice { label, until_unix: t.to_unix() });
        }
    }
    if now.hour() < EVENING_HOUR {
        if let Some(t) = at_hour(now, 0, EVENING_HOUR) {
            out.push(Choice { label: "Until this evening", until_unix: t });
        }
    }
    if now.hour() > MORNING_HOUR {
        if let Some(t) = at_hour(now, 1, MORNING_HOUR) {
            out.push(Choice { label: "Until tomorrow morning", until_unix: t });
        }
    }
    // JS getDay() >= 5 is Friday or Saturday; glib counts Monday 1 .. Sunday 7. Days to Monday: 7 - getDay() + 1.
    let dow = now.day_of_week();
    if dow == 5 || dow == 6 {
        if let Some(t) = at_hour(now, 8 - dow, MORNING_HOUR) {
            out.push(Choice { label: "Until Monday", until_unix: t });
        }
    }
    out.push(Choice { label: "Until manually disabled", until_unix: 0 });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i32, mo: i32, d: i32, h: i32, mi: i32, s: f64) -> glib::DateTime {
        glib::DateTime::new(&glib::TimeZone::utc(), y, mo, d, h, mi, s).unwrap()
    }

    fn unix(y: i32, mo: i32, d: i32, h: i32, mi: i32) -> i64 {
        at(y, mo, d, h, mi, 0.0).to_unix()
    }

    fn labels(c: &[Choice]) -> Vec<&str> {
        c.iter().map(|c| c.label).collect()
    }

    #[test]
    fn a_weekday_afternoon() {
        // Tuesday 2026-11-24, 15:42:31.5
        let c = choices(&at(2026, 11, 24, 15, 42, 31.5));
        assert_eq!(labels(&c), ["For 1 hour", "For 4 hours", "Until this evening", "Until tomorrow morning", "Until manually disabled"]);
        assert_eq!(c[0].until_unix, unix(2026, 11, 24, 16, 42), "seconds set to 0");
        assert_eq!(c[1].until_unix, unix(2026, 11, 24, 19, 42));
        assert_eq!(c[2].until_unix, unix(2026, 11, 24, 20, 0));
        assert_eq!(c[3].until_unix, unix(2026, 11, 25, 6, 0));
        assert_eq!(c[4].until_unix, 0);
    }

    #[test]
    fn early_morning_and_late_evening() {
        // 05:10: no "tomorrow morning" (hours > 6 is false); "this evening" yes
        let c = choices(&at(2026, 11, 24, 5, 10, 0.0));
        assert_eq!(labels(&c), ["For 1 hour", "For 4 hours", "Until this evening", "Until manually disabled"]);
        // 06:30 is still not after the morning hour (6 > 6 is false)
        assert!(!labels(&choices(&at(2026, 11, 24, 6, 30, 0.0))).contains(&"Until tomorrow morning"));
        // 21:00: no "this evening"; tomorrow 06:00; "For 4 hours" crosses midnight
        let c = choices(&at(2026, 11, 24, 21, 0, 0.0));
        assert_eq!(labels(&c), ["For 1 hour", "For 4 hours", "Until tomorrow morning", "Until manually disabled"]);
        assert_eq!(c[1].until_unix, unix(2026, 11, 25, 1, 0));
    }

    #[test]
    fn until_monday_on_friday_and_saturday_only() {
        // Friday 2026-11-27 and Saturday 2026-11-28 -> Monday 2026-11-30 06:00
        for d in [27, 28] {
            let c = choices(&at(2026, 11, d, 10, 0, 0.0));
            let monday = c.iter().find(|c| c.label == "Until Monday").expect("Monday on Friday/Saturday");
            assert_eq!(monday.until_unix, unix(2026, 11, 30, 6, 0));
        }
        // Sunday and Thursday: none
        for d in [29, 26] {
            assert!(!labels(&choices(&at(2026, 11, d, 10, 0, 0.0))).contains(&"Until Monday"));
        }
    }
}
