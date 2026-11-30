/*
    SPDX-FileCopyrightText: 2026 Seifelden Abdelmonem
    SPDX-License-Identifier: Apache-2.0

    Normandy Notifications: a panel bell for our own notification service, normandy-notify.

    The service's control interface is notify/dbus/io.github.terminus_star.NormandyNotify.xml. This widget reads these
    properties: UnreadCount, ExpiredCount, Dnd, DndUntil, JobCount and JobPercent. It listens to their
    PropertiesChanged (DBus.SignalWatcher below) and asks for all of them once when the name appears, so it never
    polls. The icon follows Plasma's own bell, with the same priority: running jobs (a pie ring and the job count),
    then do not disturb (a separate icon over the hidden bell), then unread (the ringing bell, which swings once),
    else the plain bell. Clicking calls ToggleHistory(output); a middle click toggles do not disturb with
    SetDnd(b, x); the context menu offers Plasma's DND durations (common/src/dnd_menu.rs), ClearAll and the
    notifications KCM.

    QML offers no xdg-activation token (the compositor hands one to a client for an input event; the QML D-Bus
    module and KWindowSystem can set a token but not ask for one), so the click calls ToggleHistory, not
    ToggleHistoryWithToken: the history window may open without keyboard focus.

    The service is started by systemd, so there is no D-Bus activation here. Without io.github.terminus_star.NormandyNotify the
    bell is greyed and its tooltip says so; a PropertiesChanged listener and the name watcher bring it back.
*/
// Plasmashell injects i18n / i18nc / i18ncp as global context functions; qmllint cannot see them.
// qmllint disable unqualified
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import org.kde.kcmutils as KCMUtils
import org.kde.kirigami as Kirigami
import org.kde.plasma.components as PlasmaComponents3
import org.kde.plasma.core as PlasmaCore
import org.kde.plasma.plasmoid
import org.kde.plasma.workspace.dbus as DBus
import org.kde.quickcharts as Charts
import "bell.js" as Bell

PlasmoidItem {
    id: root

    // The notification service's public D-Bus interface (notify/dbus/io.github.terminus_star.NormandyNotify.xml).
    readonly property string notifyName: "io.github.terminus_star.NormandyNotify"
    readonly property string notifyPath: "/io/github/terminus_star/NormandyNotify"
    readonly property string notifyIface: "io.github.terminus_star.NormandyNotify"

    // The service is on the bus. No call starts it: systemd does.
    readonly property bool running: notifyWatcher.registered

    // What the last GetAll / PropertiesChanged said; the defaults are the "not running" ones.
    property int unread: 0
    property int expired: 0
    property bool dnd: false
    property double dndUntil: 0
    property int jobs: 0
    property int jobPercent: 0

    // Re-evaluated once a minute (and when the menu opens) so the time-of-day DND entries disappear in time.
    property double clock: Date.now()
    readonly property var now: new Date(root.clock)

    readonly property string bellState: Bell.bellState(running, jobs, dnd, unread)
    readonly property string iconName: Bell.bellIcon(bellState)
    readonly property string badgeLabel: Bell.badgeText(running, dnd, unread)
    readonly property real jobFraction: Bell.jobFraction(jobs, jobPercent)
    readonly property bool dndState: bellState === "dnd"
    readonly property bool jobsState: bellState === "jobs"

    // The state before the last change; the bell only swings on the transition from "normal" to "unread".
    property string previousBellState: "normal"

    readonly property bool inPanel: [PlasmaCore.Types.TopEdge, PlasmaCore.Types.RightEdge, PlasmaCore.Types.BottomEdge, PlasmaCore.Types.LeftEdge].includes(Plasmoid.location)
    readonly property bool vertical: Plasmoid.formFactor === PlasmaCore.Types.Vertical

    // In a panel the button fills the panel's thickness (square, at most a huge icon), like the launcher widget.
    readonly property int buttonSize: inPanel ? Math.min(vertical ? width : height, Kirigami.Units.iconSizes.huge) : Kirigami.Units.iconSizes.large

    // No popup: the button itself is what the panel shows; the history window is normandy-notify's.
    preferredRepresentation: fullRepresentation
    Plasmoid.icon: "notification-active-symbolic"
    Plasmoid.title: i18nc("@title", "Normandy Notifications")
    Plasmoid.backgroundHints: PlasmaCore.Types.NoBackground
    // In a vertical panel, take the whole width like the task manager does (see the launcher widget's comment).
    Plasmoid.constraintHints: vertical ? Plasmoid.CanFillArea : Plasmoid.NoHint

    Layout.minimumWidth: inPanel && vertical ? 0 : buttonSize
    Layout.minimumHeight: inPanel && !vertical ? 0 : buttonSize
    Layout.preferredWidth: Layout.minimumWidth
    Layout.preferredHeight: Layout.minimumHeight

    // The menu's "Do not disturb" entries are built from the clock; refresh visibility before it opens too.
    Plasmoid.onContextualActionsAboutToShow: root.clock = Date.now()

    /// Reads all six properties in one call. Called when the service name appears (and once by the bus watcher).
    function refresh() {
        if (!running)
            return;
        DBus.SessionBus.asyncCall({
            service: root.notifyName,
            path: root.notifyPath,
            iface: "org.freedesktop.DBus.Properties",
            member: "GetAll",
            signature: "(s)",
            arguments: [new DBus.string(root.notifyIface)],
        }, reply => {
            root.applyProperties(reply.value);
        }, reply => {
            console.warn("Normandy Notifications: GetAll failed:", reply.error.name, reply.error.message);
        });
    }

    /// Copies the properties a GetAll reply or a PropertiesChanged map carries; unknown keys are ignored.
    function applyProperties(values) {
        if (!values)
            return;
        if (values.UnreadCount !== undefined)
            root.unread = Number(values.UnreadCount) || 0;
        if (values.ExpiredCount !== undefined)
            root.expired = Number(values.ExpiredCount) || 0;
        if (values.Dnd !== undefined)
            root.dnd = values.Dnd === true;
        if (values.DndUntil !== undefined)
            root.dndUntil = Number(values.DndUntil) || 0;
        if (values.JobCount !== undefined)
            root.jobs = Number(values.JobCount) || 0;
        if (values.JobPercent !== undefined)
            root.jobPercent = Number(values.JobPercent) || 0;
    }

    /// The service left: forget its state so the next appearance starts from the defaults.
    function resetState() {
        unread = 0;
        expired = 0;
        dnd = false;
        dndUntil = 0;
        jobs = 0;
        jobPercent = 0;
    }

    /// Calls one method of the control interface; a failure is logged, never shown to the user.
    function callNotify(member, signature, args) {
        DBus.SessionBus.asyncCall({
            service: root.notifyName,
            path: root.notifyPath,
            iface: root.notifyIface,
            member: member,
            signature: signature,
            arguments: args,
        }, reply => {}, reply => {
            console.warn("Normandy Notifications:", member, "failed:", reply.error.name, reply.error.message);
        });
    }

    /// Left click / Enter / Space: normandy-notify opens or closes its history on this screen. QML cannot get an
    /// xdg-activation token, so this is ToggleHistory(s) and not ToggleHistoryWithToken(s, s).
    function toggleHistory() {
        if (!running)
            return;
        const output = button.Screen ? button.Screen.name : "";
        callNotify("ToggleHistory", "(s)", [new DBus.string(output)]);
    }

    /// Middle click and the menu's checkable row: on = until manually disabled, off = Plasma's switch-off.
    function toggleDnd() {
        if (!running)
            return;
        const args = Bell.dndToggleArguments(dnd);
        setDnd(args.on, args.untilUnix);
    }

    function setDnd(on, untilUnix) {
        callNotify("SetDnd", "(bx)", [new DBus.bool(on), new DBus.int64(untilUnix)]);
    }

    /// A menu duration: compute it now (Plasma starts them when its menu opens), then turn DND on.
    function chooseDnd(id) {
        const choice = Bell.dndChoice(new Date(), id);
        if (choice)
            setDnd(true, choice.untilUnix);
    }

    function clearAll() {
        callNotify("ClearAll", "()", []);
    }

    DBus.DBusServiceWatcher {
        id: notifyWatcher
        busType: DBus.BusType.Session
        watchedService: root.notifyName
        onRegisteredChanged: {
            if (registered)
                root.refresh();
            else
                root.resetState();
        }
    }

    // The service announces UnreadCount, ExpiredCount, Dnd, DndUntil, JobCount and JobPercent with
    // org.freedesktop.DBus.Properties.PropertiesChanged; SignalWatcher calls `dbusPropertiesChanged`.
    DBus.SignalWatcher {
        id: propertiesWatcher
        busType: DBus.BusType.Session
        service: root.notifyName
        path: root.notifyPath
        iface: "org.freedesktop.DBus.Properties"

        function dbusPropertiesChanged(interfaceName, changedProperties, invalidatedProperties) {
            if (interfaceName === root.notifyIface)
                root.applyProperties(changedProperties);
        }
    }

    Timer {
        interval: 60000
        repeat: true
        running: true
        onTriggered: root.clock = Date.now()
    }

    Plasmoid.contextualActions: [
        PlasmaCore.Action {
            id: dndAction
            text: i18nc("@action", "Do not disturb")
            icon.name: "notifications-disabled"
            checkable: true
            checked: root.dnd
            enabled: root.running
            onTriggered: root.toggleDnd()
        },
        PlasmaCore.Action {
            text: i18nc("@action", "For 1 hour")
            enabled: root.running
            onTriggered: root.chooseDnd("hour1")
        },
        PlasmaCore.Action {
            text: i18nc("@action", "For 4 hours")
            enabled: root.running
            onTriggered: root.chooseDnd("hour4")
        },
        PlasmaCore.Action {
            text: i18nc("@action", "Until this evening")
            visible: Bell.dndChoice(root.now, "evening") !== null
            enabled: root.running
            onTriggered: root.chooseDnd("evening")
        },
        PlasmaCore.Action {
            text: i18nc("@action", "Until tomorrow morning")
            visible: Bell.dndChoice(root.now, "morning") !== null
            enabled: root.running
            onTriggered: root.chooseDnd("morning")
        },
        PlasmaCore.Action {
            text: i18nc("@action", "Until Monday")
            visible: Bell.dndChoice(root.now, "monday") !== null
            enabled: root.running
            onTriggered: root.chooseDnd("monday")
        },
        PlasmaCore.Action {
            text: i18nc("@action", "Until manually disabled")
            enabled: root.running
            onTriggered: root.chooseDnd("manual")
        },
        PlasmaCore.Action {
            isSeparator: true
        },
        PlasmaCore.Action {
            text: i18nc("@action", "Clear All Notifications")
            icon.name: "edit-clear-history"
            enabled: root.running && root.expired > 0
            onTriggered: root.clearAll()
        }
    ]

    // Plasma's own Notifications applet has no settings page either: its Configure row opens the KCM. Do the same,
    // so the standard context-menu entry is "Configure notifications…" and not an empty applet dialog.
    PlasmaCore.Action {
        id: configureAction
        text: i18nc("@action", "Configure notifications…")
        icon.name: "configure"
        onTriggered: KCMUtils.KCMLauncher.openSystemSettings("kcm_notifications")
    }

    Component.onCompleted: Plasmoid.setInternalAction("configure", configureAction)

    MouseArea {
        id: button
        anchors.fill: parent
        hoverEnabled: true
        activeFocusOnTab: true
        acceptedButtons: Qt.LeftButton | Qt.MiddleButton

        onClicked: mouse => {
            if (mouse.button === Qt.MiddleButton)
                root.toggleDnd();
            else
                root.toggleHistory();
        }

        Keys.onPressed: event => {
            if ([Qt.Key_Space, Qt.Key_Enter, Qt.Key_Return, Qt.Key_Select].includes(event.key)) {
                root.toggleHistory();
                event.accepted = true;
            }
        }

        Accessible.name: Plasmoid.title
        Accessible.description: tooltip.subText
        Accessible.role: Accessible.Button
        Accessible.onPressAction: root.toggleHistory()

        // The bell and what Plasma paints on top of it. KDE's CompactRepresentation keeps its chart, count
        // label and busy spinner inside the icon; the holder carries the do-not-disturb fade/scale so the
        // bell's own short press-scale is independent of it.
        Item {
            id: bellHolder
            anchors.centerIn: parent
            width: Math.min(parent.width, parent.height)
            height: width
            opacity: root.dndState ? 0 : (root.running ? 1 : 0.4)
            scale: root.dndState ? 0 : 1

            Behavior on opacity {
                NumberAnimation {
                    duration: Kirigami.Units.longDuration
                    easing.type: Easing.InOutQuad
                }
            }
            Behavior on scale {
                NumberAnimation {
                    duration: Kirigami.Units.longDuration
                    easing.type: Easing.InOutQuad
                }
            }

            Kirigami.Icon {
                id: bell
                anchors.fill: parent
                source: root.iconName
                fallback: "notification-inactive-symbolic"
                active: button.containsMouse || button.activeFocus
                scale: button.pressed ? 0.9 : 1

                Behavior on scale {
                    NumberAnimation {
                        duration: Kirigami.Units.shortDuration
                        easing.type: Easing.OutQuad
                    }
                }

                // KDE's job ring: org.kde.quickcharts' circular chart, thickness 5, highlight colour.
                Charts.PieChart {
                    id: jobChart
                    anchors.fill: parent
                    visible: root.jobsState
                    range { from: 0; to: 100; automatic: false }
                    valueSources: Charts.SingleValueSource { value: root.jobFraction * 100 }
                    colorSource: Charts.SingleValueSource { value: Kirigami.Theme.highlightColor }
                    thickness: 5
                }

                // KDE's count label: the job count in the middle of the ring, and only during jobs.
                Text {
                    id: jobLabel
                    anchors.centerIn: parent
                    width: Math.round(parent.width * (text.length > 1 ? 0.67 : 0.75))
                    height: width
                    text: root.jobsState ? String(root.jobs) : ""
                    visible: root.jobsState
                    color: Kirigami.Theme.textColor
                    fontSizeMode: Text.Fit
                    font.pointSize: 1024
                    minimumPointSize: 5
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                    textFormat: Text.PlainText
                    renderType: Text.QtRendering
                }

                // KDE's busy spinner while the aggregate percentage is still 0: a job is running, but it has
                // not reported progress yet.
                PlasmaComponents3.BusyIndicator {
                    anchors.fill: parent
                    visible: root.jobsState && root.jobPercent === 0
                    running: visible
                }
            }
        }

        // KDE's swing on first becoming unread: +30, then -30 (twice as long, same speed), then back to 0.
        // A zero animation speed makes every step 0 ms, so nothing moves.
        SequentialAnimation {
            id: bellSwing

            RotationAnimation {
                target: bell
                property: "rotation"
                to: 30
                duration: Kirigami.Units.longDuration
                easing.type: Easing.InOutQuad
            }
            RotationAnimation {
                target: bell
                property: "rotation"
                to: -30
                duration: Kirigami.Units.longDuration * 2
                easing.type: Easing.InOutQuad
            }
            RotationAnimation {
                target: bell
                property: "rotation"
                to: 0
                duration: Kirigami.Units.longDuration
                easing.type: Easing.InOutQuad
            }
        }

        // Declared after the animation, so this cannot run before bellSwing exists (a signal emitted during
        // the root's construction is simply missed; the initial state is "normal" either way).
        Connections {
            target: root

            function onBellStateChanged() {
                if (Bell.bellSwings(root.previousBellState, root.bellState)) {
                    bellSwing.restart();
                } else if (root.bellState !== "unread" && bellSwing.running) {
                    // Interrupted (do not disturb, or a job started): put the bell back upright.
                    bellSwing.stop();
                    bell.rotation = 0;
                }
                root.previousBellState = root.bellState;
            }
        }

        // KDE's do-not-disturb overlay: a second icon over the bell, which fades and shrinks away beneath it.
        Kirigami.Icon {
            id: dndIcon
            anchors.centerIn: parent
            width: Math.min(parent.width, parent.height)
            height: width
            source: "notifications-disabled-symbolic"
            opacity: root.dndState ? 1 : 0
            scale: root.dndState ? 1 : 2
            visible: opacity > 0
            active: button.containsMouse || button.activeFocus

            Behavior on opacity {
                NumberAnimation {
                    duration: Kirigami.Units.longDuration
                    easing.type: Easing.InOutQuad
                }
            }
            Behavior on scale {
                NumberAnimation {
                    duration: Kirigami.Units.longDuration
                    easing.type: Easing.InOutQuad
                }
            }
        }

        Rectangle {
            id: badge
            visible: root.badgeLabel !== ""
            anchors.right: bell.right
            anchors.top: bell.top
            width: Math.max(height, badgeText.implicitWidth + Math.round(height * 0.5))
            height: Math.max(10, Math.round(bell.height * 0.4))
            radius: height / 2
            color: Kirigami.Theme.highlightColor
            border.width: 1
            border.color: Kirigami.Theme.backgroundColor

            Text {
                id: badgeText
                anchors.centerIn: parent
                text: root.badgeLabel
                color: Kirigami.Theme.highlightedTextColor
                font.pixelSize: Math.max(6, Math.round(parent.height * 0.72))
                font.bold: true
                textFormat: Text.PlainText
            }
        }

        PlasmaCore.ToolTipArea {
            id: tooltip
            anchors.fill: parent
            mainText: Plasmoid.title
            subText: !root.running
                ? i18nc("@info:tooltip", "normandy-notify is not running")
                : root.dnd
                    ? i18nc("@info:tooltip", "Do not disturb is on")
                    : root.unread > 0
                        ? i18ncp("@info:tooltip", "%1 unread notification", "%1 unread notifications", root.unread)
                        : i18nc("@info:tooltip", "Click to show notifications")
            textFormat: Text.PlainText
        }
    }
}
