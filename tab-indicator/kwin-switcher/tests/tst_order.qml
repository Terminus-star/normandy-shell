// SPDX-License-Identifier: Apache-2.0
// Tests of the switcher's order rules (../io.github.terminus_star.normandy.tabbar/contents/ui/order.js), the same
// file the package ships. Run: bash scripts/test-tabbar-switcher.sh
import QtQuick
import QtTest
import "../io.github.terminus_star.normandy.tabbar/contents/ui/order.js" as Order

TestCase {
    name: "SwitcherOrder"

    // KWin's model rows (recency order): row 0 is the active window.
    readonly property var model: ["{c}", "{a}", "{d}", "{b}"]
    // The tab bar, left to right: a b c (d is on another screen, so not in the order).
    readonly property var bar: ["{a}", "{b}", "{c}"]

    function test_ids_meet_in_one_form() {
        compare(Order.normalizeId("{0B6F1C1E-2A3B-4C5D-8E9F-0123456789AB}"), "{0b6f1c1e-2a3b-4c5d-8e9f-0123456789ab}");
        compare(Order.normalizeId("0b6f1c1e-2a3b-4c5d-8e9f-0123456789ab"), "{0b6f1c1e-2a3b-4c5d-8e9f-0123456789ab}");
        compare(Order.normalizeId("w:{abc}"), "{abc}");
        compare(Order.normalizeId(undefined), "");
    }

    function test_rows_follow_the_bar_and_skip_what_it_does_not_show() {
        compare(Order.rowsInOrder(model, bar), [1, 3, 0]);
        compare(Order.rowsInOrder(model, ["{x}", "{b}"]), [3], "an id KWin does not list is skipped");
    }

    function test_steps_walk_the_bar_from_the_active_tab_with_wrap() {
        // active = c (rightmost tab): one Tab wraps to a, two to b
        compare(Order.targetRow(model, bar, "{c}", 1), 1);
        compare(Order.targetRow(model, bar, "{c}", 2), 3);
        compare(Order.targetRow(model, bar, "{c}", 3), 0, "all the way round");
        compare(Order.targetRow(model, bar, "{c}", -1), 3, "Shift+Tab: the tab to the left");
        compare(Order.targetRow(model, bar, "{c}", -4), 3, "backwards past the start wraps too");
    }

    function test_an_active_window_off_the_bar_starts_at_an_end() {
        compare(Order.targetRow(model, bar, "{d}", 1), 1, "forward: the leftmost tab");
        compare(Order.targetRow(model, bar, "{d}", -1), 0, "backward: the rightmost tab");
    }

    function test_fewer_than_two_tabs_leave_kwins_order() {
        compare(Order.targetRow(model, [], "{c}", 1), -1, "no tab bar order");
        compare(Order.targetRow(model, ["{a}"], "{c}", 1), -1, "one tab (the bar is hidden)");
        compare(Order.targetRow([], bar, "{c}", 1), -1, "KWin lists nothing");
    }

    function test_the_first_steps_are_read_from_where_kwin_already_is() {
        compare(Order.initialSteps(1, 0, 4), 1, "Alt+Tab: one row down");
        compare(Order.initialSteps(3, 0, 4), -1, "Alt+Shift+Tab: the last row");
        compare(Order.initialSteps(2, 0, 5), 2, "Tab pressed again during KWin's show delay");
        compare(Order.initialSteps(0, 0, 4), 0);
        compare(Order.initialSteps(1, -1, 4), 0, "no active window in KWin's list");
        compare(Order.initialSteps(0, 0, 1), 0, "one window");
    }

    function test_each_kwin_move_is_one_step() {
        compare(Order.kwinStep(1, 2, 4), 1);
        compare(Order.kwinStep(3, 0, 4), 1, "wraps forward");
        compare(Order.kwinStep(0, 3, 4), -1, "wraps backward");
        compare(Order.kwinStep(2, 1, 4), -1);
        compare(Order.kwinStep(0, 2, 4), 0, "a jump is not a step");
        compare(Order.kwinStep(0, 1, 2), 1, "two rows: either way is the other row");
        compare(Order.kwinStep(-1, 1, 4), 0);
    }

    function test_showing_and_hiding_the_switcher_names_the_output_and_a_bool() {
        var on = Order.switchingCall(true, "eDP-1");
        compare(on.member, "SetSwitching");
        compare(on.args, ["eDP-1", true]);
        compare(on.signature, "(sb)", "explicit: without it the D-Bus helper sends empty arguments");
        var off = Order.switchingCall(false, "HDMI-A-1");
        compare(off.args, ["HDMI-A-1", false]);
        compare(Order.switchingCall(true, ""), null, "no output: nothing to call");
        compare(Order.switchingCall(true, undefined), null);
    }

    function test_a_whole_alt_tab_tab_tab() {
        // KWin: Alt+Tab puts it on row 1 (a); we steer from active c: +1 -> a (row 1).
        var steps = Order.initialSteps(1, 0, model.length);
        var row = Order.targetRow(model, bar, "{c}", steps);
        compare(row, 1);
        // Tab: KWin moves from our row 1 to 2 -> +1 -> b (row 3)
        steps += Order.kwinStep(row, 2, model.length);
        row = Order.targetRow(model, bar, "{c}", steps);
        compare(row, 3);
        // Tab: KWin from 3 to 0 -> +1 -> c (row 0), the active one again
        steps += Order.kwinStep(row, 0, model.length);
        compare(Order.targetRow(model, bar, "{c}", steps), 0);
    }
}
