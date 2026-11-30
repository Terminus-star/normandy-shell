// SPDX-License-Identifier: Apache-2.0
// Tests of the bell's pure rules (../contents/ui/bell.js), the same file the package ships.
// Run from the project root: /usr/lib/qt6/bin/qmltestrunner -input \
//     plasmoid/io.github.terminus_star.normandy.notifications/tests/tst_bell.qml
import QtQuick
import QtTest
import "../contents/ui/bell.js" as Bell

TestCase {
    name: "NormandyNotificationBell"

    function unixTime(year, month, day, hour, minute) {
        return Math.floor(new Date(year, month, day, hour, minute, 0, 0).getTime() / 1000);
    }

    function labels(choices) {
        return choices.map(choice => choice.label);
    }

    function test_state_priority() {
        compare(Bell.bellState(false, 0, false, 0), "normal", "no service: normal");
        compare(Bell.bellState(false, 3, true, 9), "normal", "no service wins over jobs, DND and unread");
        compare(Bell.bellState(true, 0, false, 0), "normal");
        compare(Bell.bellState(true, 0, false, 3), "unread");
        compare(Bell.bellState(true, 0, true, 3), "dnd", "DND wins over unread");
        compare(Bell.bellState(true, 1, false, 0), "jobs");
        compare(Bell.bellState(true, 1, true, 3), "jobs", "jobs win over DND and unread");
    }

    function test_icon_names_follow_plasma() {
        compare(Bell.bellIcon("normal"), "notification-inactive-symbolic");
        compare(Bell.bellIcon("unread"), "notification-active-symbolic", "ringing bell");
        compare(Bell.bellIcon("jobs"), "notification-progress-inactive");
        compare(Bell.bellIcon("dnd"), "notification-inactive-symbolic",
                "the bell under the DND overlay is the plain one");
    }

    function test_swing_only_from_normal_to_unread() {
        compare(Bell.bellSwings("normal", "unread"), true, "first unread notification");
        compare(Bell.bellSwings("normal", "dnd"), false);
        compare(Bell.bellSwings("unread", "unread"), false);
        compare(Bell.bellSwings("jobs", "unread"), false, "a job ending does not swing");
        compare(Bell.bellSwings("dnd", "unread"), false);
    }

    function test_toggle_arguments() {
        const on = Bell.dndToggleArguments(false);
        compare(on.on, true, "middle click turns DND on");
        compare(on.untilUnix, 0, "until manually disabled");
        const off = Bell.dndToggleArguments(true);
        compare(off.on, false, "middle click turns DND off");
        compare(off.untilUnix, 0, "Plasma's switch-off");
    }

    function test_badge_is_the_unread_count_only() {
        compare(Bell.badgeText(false, false, 5), "", "no service: no badge");
        compare(Bell.badgeText(true, false, 0), "");
        compare(Bell.badgeText(true, false, 7), "7");
        compare(Bell.badgeText(true, false, 100), "99+");
        compare(Bell.badgeText(true, true, 7), "", "DND hides the unread count");
    }

    function test_job_ring_fraction() {
        compare(Bell.jobFraction(0, 50), 0, "no job: ring hidden");
        compare(Bell.jobFraction(1, 0), 0);
        compare(Bell.jobFraction(1, 42), 0.42);
        compare(Bell.jobFraction(2, 100), 1);
        compare(Bell.jobFraction(1, 140), 1, "clamped");
        compare(Bell.jobFraction(1, -5), 0, "clamped");
        compare(Bell.jobFraction(1, NaN), 0);
        compare(Bell.jobFraction(1, "33"), 0.33);
    }

    function test_tuesday_afternoon_choices() {
        // Tuesday 24 November 2026, 12:30:45 local time.
        const now = new Date(2026, 10, 24, 12, 30, 45);
        const choices = Bell.dndChoices(now);
        compare(labels(choices), ["For 1 hour", "For 4 hours", "Until this evening",
                                  "Until tomorrow morning", "Until manually disabled"]);
        compare(choices[0].untilUnix, unixTime(2026, 10, 24, 13, 30), "the whole minute plus 1 hour");
        compare(choices[1].untilUnix, unixTime(2026, 10, 24, 16, 30), "the whole minute plus 4 hours");
        compare(choices[2].untilUnix, unixTime(2026, 10, 24, 20, 0), "today at 20:00");
        compare(choices[3].untilUnix, unixTime(2026, 10, 25, 6, 0), "tomorrow at 06:00");
        compare(choices[4].untilUnix, 0, "until manually disabled");
    }

    function test_time_of_day_edges() {
        compare(labels(Bell.dndChoices(new Date(2026, 10, 24, 5, 0, 0))).includes("Until this evening"), true);
        compare(labels(Bell.dndChoices(new Date(2026, 10, 24, 5, 0, 0))).includes("Until tomorrow morning"), false,
                "05:00 is not after 06:00");
        compare(labels(Bell.dndChoices(new Date(2026, 10, 24, 6, 0, 0))).includes("Until tomorrow morning"), false,
                "06:00 exactly is not after 06:00");
        compare(labels(Bell.dndChoices(new Date(2026, 10, 24, 19, 59, 0))).includes("Until this evening"), true);
        compare(labels(Bell.dndChoices(new Date(2026, 10, 24, 20, 0, 0))).includes("Until this evening"), false,
                "20:00 exactly is not before 20:00");
        compare(labels(Bell.dndChoices(new Date(2026, 10, 24, 20, 0, 0))).includes("Until tomorrow morning"), true);
    }

    function test_monday_only_on_a_friday_or_a_saturday() {
        const friday = Bell.dndChoices(new Date(2026, 10, 27, 12, 0, 0)); // Friday 27 November 2026
        compare(labels(friday).includes("Until Monday"), true);
        compare(Bell.dndChoice(new Date(2026, 10, 27, 12, 0, 0), "monday").untilUnix,
                unixTime(2026, 10, 30, 6, 0), "three days later at 06:00");

        const saturday = Bell.dndChoices(new Date(2026, 10, 28, 12, 0, 0)); // Saturday 28 November 2026
        compare(labels(saturday).includes("Until Monday"), true);
        compare(Bell.dndChoice(new Date(2026, 10, 28, 12, 0, 0), "monday").untilUnix,
                unixTime(2026, 10, 30, 6, 0), "two days later at 06:00");

        compare(Bell.dndChoice(new Date(2026, 10, 24, 12, 0, 0), "monday"), null, "not on a Tuesday");
    }

    function test_choice_lookup_and_month_rollover() {
        // Tuesday 31 March 2026, 22:00: tomorrow morning crosses into April.
        const late = new Date(2026, 2, 31, 22, 0, 0);
        compare(Bell.dndChoice(late, "evening"), null);
        compare(Bell.dndChoice(late, "morning").untilUnix, unixTime(2026, 3, 1, 6, 0));
        compare(Bell.dndChoice(late, "hour1").untilUnix, unixTime(2026, 2, 31, 23, 0));
        compare(Bell.dndChoice(late, "manual").untilUnix, 0);
        compare(Bell.dndChoice(late, "nope"), null);
    }
}
