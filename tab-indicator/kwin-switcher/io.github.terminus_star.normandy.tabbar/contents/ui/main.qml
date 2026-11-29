// SPDX-License-Identifier: Apache-2.0
// Normandy Tab Bar: a KWin task switcher (Alt+Tab) with NO window of its own.
//
// KWin still runs the switcher (keyboard grab, Tab / Shift+Tab move its selection, releasing Alt
// activates the selected window); this file only steers the selection: each step goes to the next
// or previous tab of the screen in use, in the order the running tab bar gives
// (io.github.terminus_star.NormandyTabbarService, GetOrder / OrderChanged in
// tab-indicator/dbus/io.github.terminus_star.NormandyTabbar.xml), tells the bar which tab is pending
// (SetPending), which it highlights in place, and tells it when the switcher is open or closed
// (SetSwitching), which makes that output's bar glow while Alt+Tab is held. The rules are in order.js.
//
// Nothing is drawn: the root's `item` is left empty, so KWin finds no window to show, and nothing
// takes keyboard focus. Without the tab bar (service not on the bus), or with fewer than two tabs to
// follow, KWin's own order is left as it is: Alt+Tab keeps working, still invisible.
// Every D-Bus call is asynchronous (KWin must never wait on us); a failure is a console.warn.
pragma ComponentBehavior: Bound

import QtQuick
import QtQml.Models
import org.kde.kwin as KWin
import org.kde.plasma.workspace.dbus as DBus
import "order.js" as Order

KWin.TabBoxSwitcher {
    id: tabBox

    readonly property string service: "io.github.terminus_star.NormandyTabbarService"
    readonly property string objectPath: "/io/github/terminus_star/NormandyTabbar"
    readonly property string iface: "io.github.terminus_star.NormandyTabbar"

    // Orders the bar has sent, by output connector name. Kept between Alt+Tabs (KWin keeps this
    // object alive once created), so a quick Alt+Tab does not wait for a reply.
    property var orders: ({})
    // The session in progress (one Alt+Tab, from show to hide).
    property bool steering: false
    property bool settingIndex: false
    property int lastRow: -1
    property int steps: 0
    property string activeId: ""
    property string output: ""

    // KWin's model rows as window ids, read through delegates by role name ("windowId": KWin's
    // ClientModel WIdRole, the window's internalId uuid), so no role number is hard-coded.
    property Instantiator rows: Instantiator {
        model: tabBox.model
        delegate: QtObject {
            required property var windowId
        }
    }

    property DBus.DBusServiceWatcher watcher: DBus.DBusServiceWatcher {
        busType: DBus.BusType.Session
        watchedService: tabBox.service
        onRegisteredChanged: {
            if (registered)
                tabBox.fetchOrder(tabBox.currentOutput());
            else
                tabBox.orders = {};
        }
    }

    // The bar's OrderChanged(output, window_ids): keep a copy per output.
    property DBus.SignalWatcher orderSignal: DBus.SignalWatcher {
        busType: DBus.BusType.Session
        service: tabBox.service
        path: tabBox.objectPath
        iface: tabBox.iface

        function dbusOrderChanged(output, ids) {
            tabBox.storeOrder(String(output), ids);
        }
        // The watcher hears every signal of the interface and warns about any it has no handler for.
        function dbusVisibilityChanged(visible) {
        }
    }

    function call(member, args, signature, done) {
        if (!watcher.registered)
            return;
        DBus.SessionBus.asyncCall({
            "service": service,
            "path": objectPath,
            "iface": iface,
            "member": member,
            "arguments": args,
            "signature": signature
        }, function (reply) {
            if (done)
                done(reply.value);
        }, function (reply) {
            console.warn("normandy-tabbar switcher:", member, "failed:", reply.error ? reply.error.message : reply);
        });
    }

    function storeOrder(name, ids) {
        var list = [];
        for (var i = 0; ids && i < ids.length; i++)
            list.push(String(ids[i]));
        var copy = Object.assign({}, orders);
        copy[name] = list;
        orders = copy;
    }

    // The screen KWin shows the switcher on (its ShowOnActiveScreen default): the active output.
    function currentOutput() {
        var screen = KWin.Workspace.activeScreen;
        return screen ? String(screen.name) : "";
    }

    function fetchOrder(name) {
        if (name === "")
            return;
        call("GetOrder", [name], "(s)", function (ids) {
            storeOrder(name, ids);
            // A reply that comes in while Alt is still held: steer with it from here on.
            if (visible && name === output && !steering)
                begin();
        });
    }

    function modelIds() {
        var ids = [];
        for (var i = 0; i < rows.count; i++) {
            var row = rows.objectAt(i);
            ids.push(row ? Order.normalizeId(row.windowId) : "");
        }
        return ids;
    }

    function select(row, ids) {
        lastRow = row;
        if (currentIndex !== row) {
            settingIndex = true;
            currentIndex = row;
            settingIndex = false;
        }
        call("SetPending", [ids[row]], "(s)");
    }

    // Start steering, from the active window plus the steps KWin has taken so far.
    function begin() {
        var ids = modelIds();
        var order = orders[output] || [];
        var activeRow = ids.indexOf(activeId);
        steps = Order.initialSteps(currentIndex, activeRow, ids.length);
        var row = Order.targetRow(ids, order, activeId, steps);
        if (row < 0)
            return; // nothing to follow: KWin's own order, invisibly
        steering = true;
        select(row, ids);
    }

    function end() {
        if (steering)
            call("SetPending", [""], "(s)");
        steering = false;
        lastRow = -1;
        steps = 0;
    }

    onVisibleChanged: {
        if (visible) {
            var active = KWin.Workspace.activeWindow;
            activeId = active ? Order.normalizeId(active.internalId) : "";
            output = currentOutput();
            var glowOn = Order.switchingCall(true, output);
            if (glowOn)
                call(glowOn.member, glowOn.args, glowOn.signature);
            begin();
            fetchOrder(output); // refresh the copy; a late reply still steers (fetchOrder)
        } else {
            end();
            var glowOff = Order.switchingCall(false, output);
            if (glowOff)
                call(glowOff.member, glowOff.args, glowOff.signature);
        }
    }

    onCurrentIndexChanged: {
        if (!visible || !steering || settingIndex)
            return;
        var ids = modelIds();
        var step = Order.kwinStep(lastRow, currentIndex, ids.length);
        if (step === 0) {
            // KWin moved on its own (a window closed, the list was rebuilt): leave it to KWin.
            end();
            return;
        }
        steps += step;
        var row = Order.targetRow(ids, orders[output] || [], activeId, steps);
        if (row < 0) {
            end();
            return;
        }
        select(row, ids);
    }
}
