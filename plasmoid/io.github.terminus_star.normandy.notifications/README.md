# Normandy Notifications (Plasma 6 panel widget)

A small bell for **normandy-notify**, meant to replace Plasma's own Notifications applet in the panel after the
takeover. Our own QML (Apache-2.0); Plasma's applet was read only as a reference for its icons and do-not-disturb
rules.

KDE files read as the reference (GPL, read but not copied; local copies are in
`scratch/plasma-borrowed/notifications/`): `applets/notifications/CompactRepresentation.qml` (states, icon names,
the QuickCharts ring, the transitions and the swing), `applets/notifications/global/Globals.qml`
(`toggleDoNotDisturbMode` and `revokeInhibitions`) and `applets/notifications/main.qml` (how `inhibited`,
`unreadCount`, `jobsCount` and `jobsPercentage` are fed to the compact representation).

## Which kind of Plasma widget is this?

Plasma's own Notifications applet (plasma-workspace 6.8.3) is a **system tray applet**. Its metadata, embedded in
`/usr/lib/qt6/plugins/plasma/applets/org.kde.plasma.notifications.so` on this Arch system (there is no
`/usr/share/plasma/plasmoids/org.kde.plasma.notifications`), says:

- `Icon`: `preferences-desktop-notification-bell`
- `Category`: `Tasks`
- `X-Plasma-NotificationAreaCategory`: `SystemServices`
- `X-Plasma-Provides`: `["org.kde.plasma.notifications"]`

Ours is a **normal panel widget**, like `io.github.terminus_star.normandy.launcher`, so it uses the panel thickness and the
vertical-panel `CanFillArea` fix. It deliberately does **not** set `X-Plasma-NotificationArea` or
`X-Plasma-NotificationAreaCategory`: either would make Plasma treat it as a tray-only applet and take it out of the
normal Add Widgets / panel flow.

It does declare the same `X-Plasma-Provides: ["org.kde.plasma.notifications"]`, so right-clicking Plasma's
Notifications applet and choosing **Show Alternatives…** lists this widget (and the reverse). Because Show
Alternatives creates the replacement in the same containment, the reliable place to put this one is the panel:
right-click the panel → **Add Widgets…** → **Normandy Notifications**.

## What it shows

The icon follows Plasma's own Notifications bell (`applets/notifications/CompactRepresentation.qml`), with the
same state priority: **jobs, then do not disturb, then unread**.

- **Jobs** (`JobCount > 0`): the `notification-progress-inactive` icon, a ring filled to `JobPercent` in the
  theme's highlight colour (`org.kde.quickcharts`' `PieChart`, thickness 5, as in Plasma), the **job count** in
  the middle, and a `PlasmaComponents3.BusyIndicator` while the percentage is still 0. Plasma's `main.qml` feeds
  `jobsCount` / `jobsPercentage` from its history model; ours come from `JobCount` / `JobPercent`.
- **Do not disturb** (`Dnd`): a separate `notifications-disabled-symbolic` icon *over* the bell, which fades and
  shrinks away beneath it. Plasma's `global/Globals.qml` calls this "inhibited"; its `main.qml` passes
  `inhibitedOrBroken` to the compact representation.
- **Unread** (`UnreadCount > 0`): `notification-active-symbolic`, the ringing bell. When the state changes from
  normal to unread the bell swings +30°, then -30° (twice as long, same speed), then back to 0, exactly like
  Plasma's `from: ""` / `to: "UNREAD"` transition.
- **Normal**: `notification-inactive-symbolic`, the plain bell.
- Without `io.github.terminus_star.NormandyNotify` on the bus the bell is greyed and the tooltip says
  "normandy-notify is not running". Nothing is D-Bus-activated: systemd starts the server.
- A corner badge shows the unread count (`99+` above 99) and is hidden in do-not-disturb. While jobs run, the job
  count is **not** repeated there: Plasma's centred job label already shows it (Plasma itself has no corner
  badge at all).
- Entering and leaving do-not-disturb fade/scale both icons with `Kirigami.Units.longDuration` and
  `Easing.InOutQuad`; `longDuration` already carries Plasma's animation-speed setting, so at speed 0 nothing
  animates. The swing follows the same durations.

The ring needs the `org.kde.quickcharts` QML module (`/usr/lib/qt6/qml/org/kde/quickcharts` here, shipped with
Plasma); without it the widget would not load. This machine has it, so the `QtQuick.Shapes` fallback arc is not
used.

## D-Bus interface used

`notify/dbus/io.github.terminus_star.NormandyNotify.xml`, at `io.github.terminus_star.NormandyNotify`, object path
`/io/github/terminus_star/NormandyNotify`, interface `io.github.terminus_star.NormandyNotify`.

Read (properties):

| Property | Use |
| --- | --- |
| `UnreadCount` | badge and `notification-active-symbolic` |
| `ExpiredCount` | enables **Clear All Notifications** |
| `Dnd` | DND icon and the checkable menu row |
| `DndUntil` | kept from the reply; the menu's durations are computed locally |
| `JobCount`, `JobPercent` | jobs icon, centred count and ring |

Called:

| Method | When |
| --- | --- |
| `ToggleHistory(s)` | left click / Enter / Space, with `Screen.name` (e.g. `eDP-1`) |
| `SetDnd(b, x)` | middle click and every menu duration; on = `until_unix`, off = `(false, 0)` |
| `ClearAll()` | **Clear All Notifications** |
| `org.freedesktop.DBus.Properties.GetAll(s)` | once when the service name appears |

### Live updates, not polling

The server announces `UnreadCount`, `ExpiredCount`, `Dnd`, `DndUntil`, `JobCount` and `JobPercent` with
`org.freedesktop.DBus.Properties.PropertiesChanged` (notify/src/server.rs `touch`, notify/src/jobs/bus.rs,
notify/src/dnd.rs `dnd_refresh`). The widget subscribes to those signals with
`org.kde.plasma.workspace.dbus`'s `DBus.SignalWatcher` (`dbusPropertiesChanged`) and calls `GetAll` once when the
name appears, so it **does not poll**. `DBus.DBusServiceWatcher` supplies the running/stopped state.

### Activation token

A plasmoid cannot get an xdg-activation token in QML. A token is requested from the compositor for a specific input
event (a Wayland serial); the QML D-Bus module only makes calls, and `org.kde.kwindowsystem`'s
`KWindowSystem.setCurrentXdgActivationToken()` only *sets* a token it was given, it cannot ask for one. So this
widget calls the old `ToggleHistory(output)` and not `ToggleHistoryWithToken(output, token)`: normandy-notify's
history window may open without keyboard focus. (The panel bell is a native program and uses GDK's app launch
context for its token.)

## Clicks and menu

- **Left click / Enter / Space**: `ToggleHistory(output)`.
- **Middle click**: toggles do not disturb like Plasma's `toggleDoNotDisturbMode`, through `SetDnd(b, x)`; the
  arguments come from `bell.js`'s `dndToggleArguments`:
  - **on**: `SetDnd(true, 0)`, i.e. "until manually disabled" — the server writes a date a year ahead into
    `plasmanotifyrc`, as Plasma does, and app inhibitions stay;
  - **off**: `SetDnd(false, 0)`, Plasma's switch-off: the manual end is removed, **every app inhibition is
    dropped**, and the fullscreen and mirrored triggers count as off until they next change — the same three
    things `revokeInhibitions` does. The inhibiting apps are not told (Plasma's
    `revokeApplicationInhibitions` does not tell them either). Plasma's DND OSD (`showDoNotDisturbOsd`) is not
    shown: our server has no OSD interface and this widget has no OSD.
- **Right click** (Plasma's context menu):
  - **Do not disturb** (checkable) and Plasma's durations, from `common/src/dnd_menu.rs`: *For 1 hour*,
    *For 4 hours*, *Until this evening* (before 20:00), *Until tomorrow morning* (after 06:00), *Until Monday*
    (Friday or Saturday only), *Until manually disabled*.
  - **Clear All Notifications** (`ClearAll`, enabled while there are expired entries).
  - **Configure notifications…** opens `systemsettings kcm_notifications`, like Plasma's applet's Configure row.

## Install (you run it, from the project root)

```
kpackagetool6 --type Plasma/Applet --install plasmoid/io.github.terminus_star.normandy.notifications
```

If it is already installed, upgrade it instead:

```
kpackagetool6 --type Plasma/Applet --upgrade plasmoid/io.github.terminus_star.normandy.notifications
```

Both write `~/.local/share/plasma/plasmoids/io.github.terminus_star.normandy.notifications/`. After an **upgrade**, restart
plasmashell (or log out and back in) to load the new QML. This task installed it with `--install` and then
`--upgrade`; it was not added to any panel.

Manual test without the panel (opens a window; you run it): `plasmoidviewer -a io.github.terminus_star.normandy.notifications`.

## Swap it in

1. Right-click the panel → **Add Widgets…** → **Normandy Notifications**, or right-click Plasma's Notifications
   tray icon → **Show Alternatives…** → **Normandy Notifications** (which puts it in the tray containment).
2. If you used the tray, you may prefer to hide Plasma's dead Notifications entry: right-click the tray → **Configure
   System Tray…** → **Entries** → set **Notifications** to *Always hidden*.
3. To go back, right-click our widget → **Show Alternatives…** → **Notifications**, or remove it from the panel.

The widget uses the same panel sizing as `io.github.terminus_star.normandy.launcher`: it fills the panel thickness, up to
`Kirigami.Units.iconSizes.huge`, and in a vertical panel it takes the whole width (`CanFillArea`).

## Tests

From the project root:

```
/usr/lib/qt6/bin/qmllint -I /usr/lib/qt6/qml plasmoid/io.github.terminus_star.normandy.notifications/contents/ui/main.qml
QT_QPA_PLATFORM=offscreen /usr/lib/qt6/bin/qmltestrunner -input plasmoid/io.github.terminus_star.normandy.notifications/tests
```

`tests/tst_bell.qml` covers the pure rules in `contents/ui/bell.js` (state priority, Plasma's icon names, when the
bell swings, the middle click's `SetDnd` arguments, the unread badge and its cap, the job ring fraction, and
Plasma's DND durations and their time-of-day edges). `tests/tst_dbus.qml` checks the argument wrappers the widget
builds (`string`, `bool`, `int64`) without touching a bus. `qmllint` is clean; `main.qml` disables its
`unqualified` check because plasmashell injects `i18n` / `i18nc` / `i18ncp` as global context functions that
qmllint cannot see.

## Uninstall (you run it, from the project root)

```
kpackagetool6 --type Plasma/Applet --remove io.github.terminus_star.normandy.notifications
```

Remove the widget from the panel first (or swap Plasma's Notifications back in), so the panel does not keep an
empty slot.
