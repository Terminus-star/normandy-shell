/*
    SPDX-FileCopyrightText: 2026 Seifelden Abdelmonem
    SPDX-License-Identifier: Apache-2.0

    Normandy Launcher: a panel button in Kickoff's place that opens our own launcher (normandy-launcher) over D-Bus
    instead of a popup. A click or tap and the Meta key (Plasma emits `activated` on the first applet whose metadata
    provides "org.kde.plasma.launchermenu") both call ToggleFrom(x, y, output) on the launcher's Control interface; the
    launcher only uses the output name (the connector, e.g. "eDP-1") to pick the screen.

    When the launcher is not running, a click starts it through D-Bus activation (the service file the install script
    copies to ~/.local/share/dbus-1/services/) and shows it once it is ready: the program takes its app name
    (io.github.terminus_star.NormandyLauncher) BEFORE its Control object exists and builds its window only after it owns the guard
    name (io.github.terminus_star.NormandyLauncherService), so a call sent at once would be lost. The widget waits for both names.
*/
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.plasma.core as PlasmaCore
import org.kde.plasma.plasmoid
import org.kde.plasma.workspace.dbus as DBus

PlasmoidItem {
    id: root

    // The launcher's D-Bus names and its Control interface (launcher/src/lib.rs CONTROL_XML).
    readonly property string launcherName: "io.github.terminus_star.NormandyLauncher"
    readonly property string guardName: "io.github.terminus_star.NormandyLauncherService"
    readonly property string controlPath: "/io/github/terminus_star/NormandyLauncher/Control"
    readonly property string controlIface: "io.github.terminus_star.NormandyLauncher.Control"

    readonly property bool inPanel: [PlasmaCore.Types.TopEdge, PlasmaCore.Types.RightEdge, PlasmaCore.Types.BottomEdge, PlasmaCore.Types.LeftEdge].includes(Plasmoid.location)
    readonly property bool vertical: Plasmoid.formFactor === PlasmaCore.Types.Vertical
    // the launcher runs and its window is built (both names are owned)
    readonly property bool ready: launcherWatcher.registered && guardWatcher.registered
    // a show asked for while the launcher was not running: {x, y, output}, null when none
    property var pendingShow: null

    // In a panel the button fills the panel's thickness (square, at most a huge icon), like Kickoff's.
    readonly property int buttonSize: inPanel ? Math.min(vertical ? width : height, Kirigami.Units.iconSizes.huge) : Kirigami.Units.iconSizes.large

    // No popup: the button itself is what the panel shows (the full representation is this item).
    preferredRepresentation: fullRepresentation
    Plasmoid.icon: Plasmoid.configuration.icon
    Plasmoid.title: i18nc("@title", "Normandy Launcher")
    Plasmoid.backgroundHints: PlasmaCore.Types.NoBackground
    // In a vertical panel, take the whole width like the task manager does: without CanFillArea the panel adds its
    // style's margins on the thickness side (plasma-desktop containments/panel/main.qml:250-256), which made this icon
    // (and Kickoff's) smaller than the task icons in the side dock. Horizontal panels keep the margins: there the icon
    // already matches the bar.
    Plasmoid.constraintHints: vertical ? Plasmoid.CanFillArea : Plasmoid.NoHint
    Plasmoid.onActivated: root.toggle()

    Layout.minimumWidth: inPanel && vertical ? 0 : buttonSize
    Layout.minimumHeight: inPanel && !vertical ? 0 : buttonSize
    Layout.preferredWidth: Layout.minimumWidth
    Layout.preferredHeight: Layout.minimumHeight

    /// Where the button is: its centre in global coordinates and the connector name of its screen. The launcher ignores
    /// x and y (kept in the D-Bus signature for compatibility).
    function place(): var {
        const centre = button.mapToGlobal(button.width / 2, button.height / 2);
        return { x: Math.round(centre.x), y: Math.round(centre.y), output: button.Screen.name };
    }

    /// Calls `member` (ToggleFrom or ShowFrom) with the place `at`; a failure is logged.
    function callControl(member: string, at: var) {
        DBus.SessionBus.asyncCall({
            service: root.launcherName,
            path: root.controlPath,
            iface: root.controlIface,
            member: member,
            signature: "(iis)",
            arguments: [new DBus.int32(at.x), new DBus.int32(at.y), new DBus.string(at.output)],
        }, reply => {}, reply => {
            console.warn("Normandy Launcher:", member, "failed:", reply.error.name, reply.error.message);
        });
    }

    /// Asks the bus to start the launcher (D-Bus activation by name; needs the service file).
    function startLauncher() {
        DBus.SessionBus.asyncCall({
            service: "org.freedesktop.DBus",
            path: "/org/freedesktop/DBus",
            iface: "org.freedesktop.DBus",
            member: "StartServiceByName",
            signature: "(su)",
            arguments: [new DBus.string(root.launcherName), new DBus.uint32(0)],
        }, reply => {}, reply => {
            console.warn("Normandy Launcher: could not start", root.launcherName, "-", reply.error.name, reply.error.message,
                         "(is ~/.local/share/dbus-1/services/io.github.terminus_star.NormandyLauncher.service installed?)");
            root.pendingShow = null;
        });
    }

    /// A click, a tap, Enter / Space, or Meta: toggles the launcher, or starts it and shows it once ready.
    function toggle() {
        const at = place();
        if (ready) {
            callControl("ToggleFrom", at);
            return;
        }
        pendingShow = at;
        pendingTimeout.restart();
        if (!launcherWatcher.registered) {
            startLauncher();
        }
    }

    /// Both names are there: the show asked for while starting is sent (after a short pause, see the timer).
    function showPendingWhenReady() {
        if (ready && pendingShow !== null) {
            readyPause.restart();
        }
    }

    DBus.DBusServiceWatcher {
        id: launcherWatcher
        busType: DBus.BusType.Session
        watchedService: root.launcherName
        onRegisteredChanged: root.showPendingWhenReady()
    }

    // The launcher's window is on screen: it owns io.github.terminus_star.NormandyLauncher.Open only while it is shown
    // (launcher/src/lib.rs OPEN_NAME).
    DBus.DBusServiceWatcher {
        id: openWatcher
        busType: DBus.BusType.Session
        watchedService: "io.github.terminus_star.NormandyLauncher.Open"
    }

    // While the name exists this panel "needs attention": Plasma shows a hidden auto-hide or "dodge windows" panel at once
    // (PanelView::refreshStatus) and keeps it shown until the status returns to normal. The launcher releases the name
    // when it starts closing, or up to 3 s later when the owner clicked a panel (launcher/src/lib.rs `PANEL_GRACE`), so
    // the panel that was clicked does not hide with the launcher. A fixed period, nothing that waits for an event.
    // (A helper window parented to the panel, as Kickoff's popup is, was tried and does not work here: a plain window
    // gets no parent from a Wayland panel, KWin reports `parent=none`; only real popups do.)
    Plasmoid.status: openWatcher.registered ? PlasmaCore.Types.NeedsAttentionStatus : PlasmaCore.Types.ActiveStatus

    DBus.DBusServiceWatcher {
        id: guardWatcher
        busType: DBus.BusType.Session
        watchedService: root.guardName
        onRegisteredChanged: root.showPendingWhenReady()
    }

    // ShowFrom, not ToggleFrom: showing an open launcher does nothing, so a late or repeated call cannot close it.
    Timer {
        id: readyPause
        interval: 150
        onTriggered: {
            if (root.pendingShow !== null) {
                root.callControl("ShowFrom", root.pendingShow);
                root.pendingShow = null;
                pendingTimeout.stop();
            }
        }
    }

    // A launcher that never comes up must not pop up minutes later.
    Timer {
        id: pendingTimeout
        interval: 15000
        onTriggered: {
            if (root.pendingShow !== null) {
                console.warn("Normandy Launcher: the launcher did not come up within", interval / 1000, "s; the click is dropped");
                root.pendingShow = null;
            }
        }
    }

    MouseArea {
        id: button
        anchors.fill: parent

        hoverEnabled: true
        activeFocusOnTab: true

        onClicked: root.toggle()

        Keys.onPressed: event => {
            if ([Qt.Key_Space, Qt.Key_Enter, Qt.Key_Return, Qt.Key_Select].includes(event.key)) {
                root.toggle();
                event.accepted = true;
            }
        }

        Accessible.name: Plasmoid.title
        Accessible.description: tooltip.subText
        Accessible.role: Accessible.Button
        Accessible.onPressAction: root.toggle()

        Kirigami.Icon {
            anchors.centerIn: parent
            width: Math.min(parent.width, parent.height)
            height: width
            source: Plasmoid.icon
            fallback: "start-here-kde"
            // hover highlight like other panel icons; pressed sinks a little; dimmed while the launcher is not running
            active: button.containsMouse || button.activeFocus
            scale: button.pressed ? 0.9 : 1
            opacity: launcherWatcher.registered ? 1 : 0.5

            Behavior on scale {
                NumberAnimation {
                    duration: Kirigami.Units.shortDuration
                    easing.type: Easing.OutQuad
                }
            }
            Behavior on opacity {
                NumberAnimation {
                    duration: Kirigami.Units.longDuration
                }
            }
        }

        PlasmaCore.ToolTipArea {
            id: tooltip
            anchors.fill: parent
            mainText: Plasmoid.title
            subText: launcherWatcher.registered
                ? i18nc("@info:tooltip", "Open or close the launcher")
                : i18nc("@info:tooltip", "The launcher is not running: a click starts it")
            textFormat: Text.PlainText
        }
    }
}
