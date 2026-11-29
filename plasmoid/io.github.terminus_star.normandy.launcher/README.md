# Normandy Launcher (Plasma 6 panel widget)

A panel button that goes where Kickoff was. Instead of opening a popup, it opens **our** launcher
(`normandy-launcher`) over D-Bus. Our own QML (Apache-2.0); Kickoff was used only as a reference for how it behaves.

- **Click / tap / Enter / Space** calls `ToggleFrom(x, y, output)` on `io.github.terminus_star.NormandyLauncher`
  (`/io/github/terminus_star/NormandyLauncher/Control`, interface `io.github.terminus_star.NormandyLauncher.Control`). `output` is the connector
  name of the panel's screen (`Screen.name`, e.g. `eDP-1`). The launcher uses only that name and ignores x and y.
- **Meta** works because metadata.json declares `X-Plasma-Provides: ["org.kde.plasma.launchermenu"]`. When you tap
  Meta, plasmashell (`ShellCorona::activateLauncherMenu`) emits `activated` on the first applet that provides it. It
  looks at the active screen's containments first, panels before desktops, lowest containment id first. The widget
  handles that like a click. Kickoff's Alt+F1 also moves to the widget when you swap with Show Alternatives.
- **Auto-hide panels:** while the launcher is open the widget's status is `NeedsAttentionStatus`, which makes Plasma show a
  hidden auto-hide or "dodge windows" panel that holds the widget and keep it shown. The panel hides together with the fold,
  not after it. When the launcher closes because the owner clicked a panel (the pointer was on one), it keeps the
  status for 3 s (`PANEL_GRACE`), so the clicked panel does not hide with the launcher. A panel's own menu keeps that panel up
  by Plasma's rule. Kickoff does none of this itself: its popup is a real child window of the panel. A plain helper window
  does not work for us (KWin reports `parent=none` for it). The
  launcher tells the widget by owning the bus name `io.github.terminus_star.NormandyLauncher.Open` from when it is shown until `hide`
  starts; the widget watches that name (the QML D-Bus module can watch names, not signals). Only the panel with this widget
  gets the helper popup; any other panel keeps itself up the same way while its own menu is open. Check with
  `busctl --user list | grep NormandyLauncher.Open` while the launcher is open. An upgrade needs the install script and a
  plasmashell restart.
- **Launcher not running:** the icon is dimmed and the tooltip says a click starts it. A click asks the bus to start it
  (`StartServiceByName`, served by the activation file below). The widget then waits until both
  `io.github.terminus_star.NormandyLauncher` and the launcher's guard name `io.github.terminus_star.NormandyLauncherService` are owned, and
  sends `ShowFrom`. It waits because the program owns its app name *before* its Control object exists. If the
  launcher is not up within 15 s, the click is dropped.
- **Settings:** right-click, then Configure, then General. There you set the icon (default `systems-alliance`). The
  setting is stored in the key `icon` in group `General`, the same key Kickoff uses, so the icon carries over when you
  swap.
- D-Bus errors go to plasmashell's log as `Normandy Launcher: ...` warnings:
  `journalctl --user -b | grep "Normandy Launcher"`.

## Install (you run it)

```
bash scripts/install-launcher-plasmoid.sh
```

The script installs the package with `kpackagetool6` (it upgrades it if it is already there) into
`~/.local/share/plasma/plasmoids/io.github.terminus_star.normandy.launcher/`. It also copies `plasmoid/io.github.terminus_star.NormandyLauncher.service`
to `~/.local/share/dbus-1/services/`, and that file starts `~/Projects/normandy-shell/target/release/normandy-launcher`
(dbus-broker runs it as a transient systemd unit, like `io.github.terminus_star.NormandyMenu` already is). After an
**upgrade**, plasmashell picks up the new QML only after it restarts.

Manual test without the panel (opens a window; you run it): `plasmoidviewer -a io.github.terminus_star.normandy.launcher`.

## Swap Kickoff for it

Right-click the Kickoff button, choose **Show Alternatives…**, then **Normandy Launcher**, then **Switch**. Plasma
puts the widget in Kickoff's place, copies Kickoff's settings into it, moves the global shortcut and removes Kickoff.
To go back, use Show Alternatives on our widget and pick Application Launcher.
You can also add it with right-click on the panel, then **Add Widgets…**, then "Normandy Launcher".

The Show Alternatives list holds every installed widget whose `X-Plasma-Provides` shares a value with the clicked
widget's, as long as it is not `NoDisplay` and fits the form factor (plasma-workspace `PlasmaAppletItemModel`).

**Pin order:** with no Kickoff left on the main panel, the launcher keeps the pin order under this widget's applet id
(`Favorites-org.kde.plasma.kickoff.favorites.instance-<id>-…` in kactivitymanagerd-statsrc). The first time, it copies
in the order it adopted from the highest-numbered older instance.

## Uninstall (you run these, from the project root)

```
kpackagetool6 --type Plasma/Applet --remove io.github.terminus_star.normandy.launcher
rm "$HOME/.local/share/dbus-1/services/io.github.terminus_star.NormandyLauncher.service"
```

Before you remove the package, swap the widget back to Kickoff (Show Alternatives) so the panel keeps a launcher.
Deleting the service file means a click can no longer start the launcher. Neither step can be undone, but the install
script puts both back.
