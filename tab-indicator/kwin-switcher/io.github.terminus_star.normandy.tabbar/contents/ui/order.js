// SPDX-License-Identifier: Apache-2.0
// The order rules of the Normandy Tab Bar task switcher, as pure functions (no QML, no KWin), so
// tests/tst_order.qml can run them with qmltestrunner. main.qml only feeds them KWin's state.
//
// Words: "rows" are KWin's switcher model rows (its own recency order); "order" is the list of
// window ids the tab bar gave for the screen (GetOrder / OrderChanged), leftmost first; "steps"
// is how far the user has walked since Alt+Tab opened (+1 per Tab, -1 per Shift+Tab).
.pragma library

// KWin's window uuid in one spelling, braced and lower case (the bar answers in that form).
function normalizeId(value) {
    var s = String(value === undefined || value === null ? "" : value).trim().toLowerCase();
    if (s.indexOf("w:") === 0)
        s = s.substring(2);
    if (s.length === 36 && s.charAt(0) !== "{")
        s = "{" + s + "}";
    return s;
}

// The model rows of the windows in `order`, in that order; ids KWin's list does not have (or has
// twice) are skipped, and so are KWin's rows the order does not name (other screens, desktops,
// minimized windows the bar leaves out).
function rowsInOrder(modelIds, order) {
    var rows = [];
    for (var i = 0; i < order.length; i++) {
        var row = modelIds.indexOf(normalizeId(order[i]));
        if (row >= 0 && rows.indexOf(row) < 0)
            rows.push(row);
    }
    return rows;
}

// The model row to select after `steps` steps from the active window, walking `order` with
// wrap-around. -1 = nothing to follow (fewer than two of the order's windows are in KWin's list):
// the caller then leaves KWin's own choice alone. If the active window is not in the order, the
// first step forward lands on the leftmost tab and the first step back on the rightmost.
function targetRow(modelIds, order, activeId, steps) {
    var rows = rowsInOrder(modelIds, order);
    var n = rows.length;
    if (n < 2)
        return -1;
    var activeRow = modelIds.indexOf(normalizeId(activeId));
    var start = rows.indexOf(activeRow);
    if (start < 0)
        start = steps > 0 ? -1 : 0;
    var pos = ((start + steps) % n + n) % n;
    return rows[pos];
}

// KWin has already taken its first step(s) before the switcher is shown (it starts at the active
// window and moves on Tab presses made during its show delay). How many, and which way, from where
// it now is: k rows down its list is k steps forward when that is the shorter way round, else
// backward. 0 when it still sits on the active window or the active window is not in its list.
function initialSteps(currentRow, activeRow, count) {
    if (count < 2 || activeRow < 0 || currentRow < 0)
        return 0;
    var k = ((currentRow - activeRow) % count + count) % count;
    if (k === 0)
        return 0;
    return k <= count / 2 ? k : k - count;
}

// The SetSwitching call for a switcher show/hide: the bar's Alt+Tab glow (dbus/io.github.terminus_star.NormandyTabbar.xml,
// "SetSwitching"). null when there is no output to name, the same guard GetOrder has. The signature is passed
// explicitly: the D-Bus helper does not infer it, and a call without one arrives with empty arguments.
function switchingCall(visible, output) {
    if (!output)
        return null;
    return {
        member: "SetSwitching",
        args: [String(output), visible === true],
        signature: "(sb)"
    };
}

// One KWin move from the row we last set: +1 (Tab: KWin's next row, wrapping), -1 (Shift+Tab), or
// 0 when it is neither (KWin moved by itself, e.g. the selected window closed): then stop steering.
// With two rows both directions are the same row; that is taken as +1 (any step toggles anyway).
function kwinStep(previousRow, newRow, count) {
    if (count < 2 || previousRow < 0)
        return 0;
    if (newRow === (previousRow + 1) % count)
        return 1;
    if (newRow === (previousRow - 1 + count) % count)
        return -1;
    return 0;
}
