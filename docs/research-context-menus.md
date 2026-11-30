# Research: KDE Plasma 6.8 right-click menus for every normandy-shell UI element, and which survive without plasmashell

Written 2026-11-20. Goal (owner): "the same menus KDE does now, wherever that option doesn't depend on plasmashell",
drawn by the system's Kvantum-styled Qt menu through the new `normandy-menu` service (menu/, D-Bus
`Popup(request_id, items_json, x, y, output)` -> `Activated` / `Closed`).

## 0. How to read this

**Sources.** Everything below is read from the Plasma 6.8 branch (`Plasma/6.8`) of the KDE repositories and saved
under `scratch/kde-menus-src/` (68 files, about 1.3 MB; created for this research). Citations are `<saved-file>:<line>`; the saved file name starts
with a prefix that names the origin:

| prefix | repository and path |
|---|---|
| `tm-` | plasma-desktop `applets/taskmanager` (`tm-backend.cpp` is `backend.cpp`; `tm-ContextMenu.qml` is `qml/ContextMenu.qml`) |
| `lib-` | plasma-workspace `libtaskmanager` (`lib-waylandtasksmodel.cpp`, `lib-launchertasksmodel.cpp`, `lib-tasktools.cpp`) |
| `kwin-` | kwin `src` (`kwin-useractions.cpp` = `useractions.cpp`, `kwin-wayland_server.cpp`, `kwin-workspace.h`, `kwin-workspace_wrapper.h` = `scripting/workspace_wrapper.h`, `kwin-dbusinterface.h`) |
| `st-` | plasma-workspace `applets/systemtray` (`st-systemtray.cpp`, `st-statusnotifieritemsource.cpp`, `st-StatusNotifierItem.qml`, ...) |
| `dbusmenu*` | plasma-workspace `libdbusmenuqt` (`dbusmenu.xml`, `dbusmenuimporter.cpp`) |
| `dc-` | plasma-workspace `applets/digital-clock` |
| `pg-` / `sd-` / `trash-` | plasma-desktop `applets/pager`, `applets/showdesktop`, `applets/trash` |
| `nt-` / `mc-` / `dn-` | plasma-workspace `applets/notifications`, `applets/mediacontroller`, `applets/devicenotifier` |
| `fv-` | plasma-desktop `containments/desktop` (`fv-main.qml`, `fv-FolderView.qml`, `fv-FolderViewLayer.qml`, `fv-foldermodel.cpp`, `fv-viewpropertiesmenu.cpp`) |
| `ca-` | plasma-workspace `containmentactions/contextmenu/menu.cpp` |
| `ws-` | plasma-workspace `shell` (`ws-shellcorona.cpp`, `ws-desktopview.cpp`, `ws-PlasmaShell.xml`) |
| `lp-` | libplasma `src/plasma` (`lp-applet_p.cpp`, `lp-containment.cpp`, `lp-containment_p.cpp`, `lp-corona.cpp`) and `src/plasmaquick/plasmoid/containmentitem.cpp` (`lp-containmentitem.cpp`) |
| `pn-` / `wp-` | plasma-desktop `containments/panel/main.qml`; plasma-workspace `wallpapers/image` |
| `pa-` / `nm-` / `bd-` / `pd-` | plasma-pa, plasma-nm, bluedevil, powerdevil applet `main.qml` files |
| `plasma-window-management.xml` | plasma-wayland-protocols `src/protocols` (master branch, protocol version 23) |

Local evidence (this machine, read-only commands, 2026-11-20) is marked **LIVE**. Anything I did not see in source or
on this machine is marked **UNCONFIRMED**. Kickoff / launcher menus were already researched line by line in
`docs/research-kickoff.md` and are only cross-referenced here.

**Classification of every entry**

- **(a)** works from outside plasmashell through a stable interface (the call is named).
- **(b)** needs plasmashell (applet configuration, panel edit mode, widget add / remove, containment actions, applet
  settings stored in `plasma-org.kde.plasma.desktop-appletsrc`). We skip it or replace it with our own.
- **(c)** unclear, marked **UNCONFIRMED**.

"Rendered order is not file order" matters in two places (task manager, KWin window menu); both are worked out below.

## 1. Our UI elements and their KDE counterparts (one line each)

Read from `panel/src/bar.rs` (the `Hit` enum, `menu_for` at :488-514, `run_menu_action` at :351-373), `src/lib.rs`
(HUD), `tab-indicator/src/lib.rs` and `docs/roadmap.md`.

| our element | status | KDE counterpart whose right-click menu we copy | section |
|---|---|---|---|
| Panel: launcher button (`Hit::Launcher`) | exists | Kickoff / the widget's own menu | 11, `research-kickoff.md` 1.8 |
| Panel: pager cells (`Hit::Desktop`) | exists | Pager applet | 8 |
| Panel: pin button, title button (`Hit::Pin`, `Hit::TitleButton`) | exists | third-party applets (`org.kde.olib.pinpanel`, bar.rs:945) | 12 (UNCONFIRMED, not KDE source) |
| Panel: tray icons volume, Bluetooth, brightness, network, battery (`Hit::Tray`) | exists, display only | the matching Plasma applets | 5 |
| Panel: clock (`Hit::Clock`), bell (`Hit::Bell`) | exists | Digital Clock, Notifications | 5, 9 |
| Panel: empty bar area | exists | panel containment | 10 |
| Panel: task manager | planned (next, step 1) | Task Manager (icons-only) | 2 |
| Panel: real tray (SNI items, overflow) | planned (step 2) | System Tray + dbusmenu | 4 |
| Panel: dragging | planned (step 3) | Task Manager / tray drag | 2, 4 |
| Panel: notifications server + history | planned | Notifications applet + popup | 9 |
| Panel: Control Center, clock calendar, OSD | planned | volume / network / brightness applets, calendar popup | 5 |
| Launcher (Kickoff port) | in progress | Kickoff | `research-kickoff.md` |
| Gridless desktop icons | upcoming | Folder View (desktop containment) | 6, 7 |
| Tab bar (`normandy-tabbar`, one tab per window) | exists | task manager item menu / KWin window menu | 3 |
| HUD: clock bar, CPU / RAM, storage (drives), network, media pop-up | exist | Digital Clock, System Monitor, Device Notifier, plasma-nm, Media Player | 13 |
| Desktop background (wallpaper, "Edit Mode" replacement) | planned (wallpaper under "making plasmashell optional") | desktop context menu plugin | 6 |
| Launcher "activity islands" (file transfer, new download, drive, screen sharing, app waiting) | planned | no KDE right-click menu known; a dropped drive would use the Device Notifier / Places actions (13); a download would use the notification file menu (9). Rest **UNCONFIRMED** | 9, 13 |
| Card window management (Kadunce-like cards, spread, stacks) | planned | each card is a window: KWin window menu / task manager menu | 3, 2 |
| Clipboard history | planned | Klipper applet (`applets/clipboard/qml/main.qml`): menu **not read, UNCONFIRMED**; Klipper is a plasmashell library (`research-tray-backends.md:194`) | none |
| Control Center controls (volume, brightness, connections, keep awake, power profiles) | planned | the same applets as the tray icons, plus power profiles (battery applet, not read) | 5 |
| Weather | planned, off by default | Weather Report applet (`org.kde.plasma.weather.so` is installed): menu **not read, UNCONFIRMED** | none |
| On-screen displays | planned | plasmashell's OSD (`ws-PlasmaShell.xml` / `/org/kde/osdService`): no menu | none |
| Trash icon / applet | planned with desktop icons | Trash applet and the trash link | 7.3 |
| Show Desktop button | possible | Show Desktop applet | 8 |

## 2. Task manager item menu (Plasma 6.8) - `tm-ContextMenu.qml`

This is **not** KWin's window menu. Plasma's task manager builds its own menu in QML (`PlasmaExtras.Menu`, a QMenu) from
libtaskmanager model data. libtaskmanager gets its data from the Wayland protocol
`org_kde_plasma_window_management` (`lib-waylandtasksmodel.cpp:44-57`, :522) and writes back through the same protocol.

### 2.1 Rendered order (dynamic items go BEFORE the static ones)

`loadDynamicLaunchActions` inserts every dynamic item *before* `startNewInstanceItem`
(`tm-ContextMenu.qml:142`, :153, :171, :192, :203, :219, :249, :268, :270). The static items below are declared
in file order. So the menu a user sees is:

| # | entry (label) | icon | shown when | source |
|---|---|---|---|---|
| 1 | section title **Places** + one entry per KDE Place (max 5; if more than 7 exist: first 5 + "N more Places..."; later Place groups become submenus) | place icon | the app's .desktop has `Categories=...FileManager...` | tm-backend.cpp:248-345 (:263, :330-342, :299-319) |
| 1' | otherwise section title **Recent Files** (title may be replaced by "Recent Downloads" / "Recent Connections" / "Recent Places"), up to 5 recent documents of this app in the current activity, separator, "Forget Recent Files" (same title variants), icon `edit-clear-history` | mime icon | the app has recent documents and "what to remember" is not "no applications" | tm-backend.cpp:347-450 (:354, :371, :384, :419-447); tm-ContextMenu.qml:101-111 |
| 2 | section title **Actions** + the .desktop file's `[Desktop Action ...]` entries (jump list), separators honoured | each action's icon | action not `NoDisplay`. The "Actions" title is shown only if another section exists too | tm-backend.cpp:149-201 (:175-198); tm-ContextMenu.qml:115-119, :138 |
| 2' | `systemsettings.desktop` special case: its five most used KCM entries (from the activity stats agent `org.kde.systemsettings`) instead of its jump list, only if >= 5 are known | | | tm-backend.cpp:168-173, :203-246 |
| 3 | **Previous Track** (`media-skip-backward`) | | the app has an MPRIS player that `canControl`, and the task is a single window | tm-ContextMenu.qml:157-171 |
| 4 | **Pause** / **Play** (`media-playback-pause` / `-start`; Pause only if playing and `canPause`) | | same | :173-192 |
| 5 | **Next Track** (`media-skip-forward`), **Stop** (`media-playback-stop`) | | same | :194-214 |
| 6 | separator | | only if the task has no audio stream (otherwise the Mute entry follows without a separator) | :216-220 |
| 7 | **Restore** (player icon): MPRIS `Raise` | | the item is a launcher without a window, not "Open New Window"-able, player `canRaise` | :237-250 |
| 8 | **Mute** (checkable, `audio-volume-muted`), separator | | the task has an audio stream (any state) | :253-271 |
| 9 | **Open New Window** (`window-new`) | | model role `CanLaunchNewInstance` | :274-281 |
| 10 | **Move to &Desktop** (`virtual-desktops`) submenu: "Move &To Current Desktop"; checkable "&All Desktops"; separator; one checkable entry per desktop; separator; "&New Desktop" (`list-add`) | | more than 1 desktop, the item has a window, and `IsVirtualDesktopsChangeable` | :283-382 |
| 11 | **Show in &Activities** (`activities`) submenu: "Add To Current Activity"; checkable "All Activities"; separator; one checkable entry per running activity (activity icon); separator; "Move to <activity>" entries (hidden for the only current one); separator | | more than 1 running activity and the item has a window | :384-495 |
| 12 | **&Pin to Task Manager** (`window-pin`) | | has a window, not already pinned for the current activity, one activity running | :497-520 |
| 12' | **&Pin to Task Manager** as a submenu: "On All Activities", then (>= 2 activities) "On The Current Activity", separator, one checkable entry per activity | | 2 or more running activities | :522-598 |
| 13 | **Unpin from Task Manager** (`window-unpin`) | | the item is pinned (not startup, one activity) | :600-613 |
| 14 | **More** (`view-more-symbolic`) submenu, see 2.2 | | the item has a window | :615-747 |
| 15 | separator | | | :749 |
| 16 | the task-manager applet's `configure` action (text is the applet's, e.g. "Configure Icons-Only Task Manager...") | | applet config allowed | :751-763 |
| 17 | the containment's `configure` action (panel: **Enter Edit Mode**, `lp-containment.cpp:117-119`) | | | :765-777 |
| 18 | separator | | | :779 |
| 19 | **&Close** (`window-close`), or **&Close All** for a group parent | | has a window; enabled when `IsClosable` | :781-797 |
| 20 | **Quit** (`application-exit`): MPRIS `Quit`. NOTE: added with no "before" argument, so it lands AFTER Close | | no window but player `canQuit` | :222-235 |

The wording of the owner's brief ("Start new instance") is not the 6.8 label: it is **"Open New Window"**
(`tm-ContextMenu.qml:277`). Sections 1 / 1' / 2 are inserted in the order Places-or-Recent, then Actions
(:96-155).

### 2.2 "More" submenu (`tm-ContextMenu.qml:615-747`)

Move (`transform-move`, enabled if `IsMovable`) - Re&size (`transform-scale`, `IsResizable`) - Ma&ximize (checkable,
`window-maximize`) - Mi&nimize (checkable, `window-minimize`) - Keep &Above Others (checkable, `window-keep-above`) -
Keep &Below Others (checkable, `window-keep-below`) - &Fullscreen (checkable, `view-fullscreen`) - &No Titlebar and
Frame (checkable, `edit-none-border`, enabled if `CanSetNoBoder`) - &Hide from Screencast (checkable, `view-private`,
only on Wayland) - separator - "Allow this program to be grouped" (checkable, `view-group`, only if grouping is on and
the item is a window).

What the task manager menu does NOT have, compared with KWin's own window menu (section 3): Move to Screen, Set Window
Shortcut, Special Window / Application Settings, the "Extensions" (KWin script) submenu.

### 2.3 Where each entry goes (classification)

| entry | how it executes | class |
|---|---|---|
| Close | protocol request `close` (`plasma-window-management.xml:188`; `lib-waylandtasksmodel.cpp:1051-1058`) | a |
| Maximize / Minimize / Keep Above / Keep Below / Fullscreen / No Titlebar / Hide from Screencast | `set_state(flags, value)` with the state bits `maximized`, `minimized`, `keep_above`, `keep_below`, `fullscreen`, `no_border`, `exclude_from_capture` (`lib-waylandtasksmodel.cpp:1084-1190`); the enable flags (`maximizable`, `closeable`, ... `can_set_no_border`) come on `state_changed` (xml:26-49) | a |
| Move / Resize | `set_state(active)` then `request_move` / `request_resize` (`lib-waylandtasksmodel.cpp:1060-1082`; xml:243-253). KWin's own handler also warps the pointer to the window centre / corner (`kwin-useractions.cpp:1103-1108`); that this happens for the protocol path too is **UNCONFIRMED** | a |
| Move to Desktop | `request_enter_virtual_desktop(id)` / `request_leave_virtual_desktop(id)` / `request_enter_new_virtual_desktop` (xml:316-337; `lib-waylandtasksmodel.cpp:1189-1237`). The desktop ids and names come from KWin's D-Bus `org.kde.KWin.VirtualDesktopManager` (`kwin-dbusinterface.h:182`; `panel/src/bar.rs:360-370` already calls `createDesktop` / `removeDesktop` on it) or the `org_kde_plasma_virtual_desktop` protocol | a |
| Show in Activities | `request_enter_activity` / `request_leave_activity` (xml:364-371, protocol >= 14; `lib-waylandtasksmodel.cpp:1239-1259`). Activity list, names, icons, current activity: kactivitymanagerd's D-Bus API (`org.kde.ActivityManager`; method names from memory, **UNCONFIRMED**) or the installed `plasma-activities` library | a |
| Open New Window | `runApp(appData)` in libtaskmanager (`lib-waylandtasksmodel.cpp:1033-1040`; `lib-tasktools.cpp:553-569` creates a `KIO::ApplicationLauncherJob`). We do the same with `gio::AppInfo::launch` (or `kioclient6 exec`, **UNCONFIRMED** as an equivalent) | a |
| Places / Recent Files / jump-list actions | .desktop `[Desktop Action]` parsing (our own, `gio::DesktopAppInfo::list_actions`); Places from `~/.local/share/user-places.xbel` (KFilePlacesModel reads it; the file route is **UNCONFIRMED** as a stable interface) or from the files mode of normandy-menu (section 15); Recent Files from `plasma-activities-stats` / kactivitymanagerd (`tm-backend.cpp:371`; the launcher design already reads this DB read-only) | a (Recent: needs the activity DB read, a) |
| Previous / Play / Pause / Next / Stop / Restore / Quit | MPRIS `org.mpris.MediaPlayer2.Player` and `org.mpris.MediaPlayer2` (`Raise`, `Quit`); `src/media.rs` already has this client | a |
| Mute | the task's PipeWire / PulseAudio stream (`tm-` `PulseAudio.qml`, not read): `wpctl` / `pactl` already used by the HUD (README line 43) | a (call UNCONFIRMED: file not read) |
| Pin / Unpin to Task Manager | **writes the applet's own config**: `Plasmoid.configuration.launchers` (`tm-main.qml:191`, :232), which lives in `plasma-org.kde.plasma.desktop-appletsrc` and is owned by plasmashell. Per-activity pins are encoded in the launcher URL (`lib-launchertasksmodel.cpp:547-566`) | **b**: our task manager keeps its own pin list (initial import from the appletsrc file is possible, read-only) |
| Allow this program to be grouped | per-task grouping flag inside the applet (`requestToggleGrouping`) | b (our own setting) |
| applet "Configure ..." and "Enter Edit Mode" (entries 16, 17) | plasmashell-only | b (omit; offer our own panel settings) |

### 2.4 Protocol access (answers "check KWin lets us bind it")

- KWin hides `org_kde_plasma_window_management` only from **sandboxed** clients
  (`kwin-wayland_server.cpp:132-165`; the check is `client->isSandboxed()`, :160-162). An ordinary session program is
  allowed. **LIVE**: `wayland-info -i org_kde_plasma_window_management` run from this session prints
  `interface: 'org_kde_plasma_window_management', version: 21, name: 25`.
- KWin 6.8.2 advertises version 21, the XML on master is version 23: events 22 (`movable_across_screens`) and 23
  (`resource_class_changed`) are not available here (xml:48-49, :427).
- The XML says "Only one client can bind this interface at a time" and "Regular clients must not use this protocol ...
  Backward incompatible changes may be added without bumping the major version" (xml head). Whether KWin enforces
  "only one" is **UNCONFIRMED**; plasmashell and a second binder would have to coexist during the transition, so test
  with a tiny client while plasmashell runs before building on it. The window menu items that need the protocol
  (everything in 2.3 except Pin / Mute / Places) can all be done instead by a KWin script plus D-Bus (what the tab bar
  already does), at the price of more indirection.
- Rust: the crate `wayland-protocols-plasma` (Smithay, MIT) has a `plasma_window_management` module
  (`wayland-protocols-plasma/src/lib.rs`); the age of the XML snapshot inside the crate is **UNCONFIRMED**. Adding it
  (plus `wayland-client`) is a dependency the owner must approve. The XML itself is `LGPL-2.1-or-later`.

## 3. KWin's window operations menu (`UserActionsMenu`, `kwin-useractions.cpp`)

This is the menu KWin shows for a titlebar right-click and for the "Window Menu" shortcut (default Alt+F3,
`kwin-useractions.cpp:826-827`; on this machine Alt+Space belongs to KRunner, `docs/roadmap.md`). It lives inside the
`kwin_wayland` process.

### 3.1 Entries and rendered order

Built once in `init()` (:201-300), adjusted on every `menuAboutToShow()` (:312-373). The three optional submenus are
INSERTED with `insertAction`, so the final order follows the insertion points, not the file order:

1. **&Desktops** (`virtual-desktops`) - inserted before Maximize, only if more than one desktop (:320-325, :400-414)
2. **Show in &Activities** (`activities`) - inserted before Maximize, only if 2 or more activities (:383-398, :432-446);
   it is created after the Desktops submenu, so it ends up between Desktops and Maximize
3. **Ma&ximize** (checkable, `window-maximize`) (:273-277)
4. **Move to &Screen** (`computer`) - inserted before Minimize, only if more than one output and the window can move
   (:326-331, :416-430). Its own comment says "first item after desktop", but the code inserts it before Minimize
   because the activity menu does not exist yet at that moment; **final position UNCONFIRMED live**
5. **Mi&nimize** (`window-minimize`) (:279-282)
6. **Keep &Above Others** (checkable, `window-keep-above`) (:284-288)
7. **&More Actions** (`overflow-menu`) submenu (:290-292), see below
8. separator (:294)
9. **&Extensions** submenu - only if a KWin script adds entries for this window; inserted before Close, so it sits
   AFTER the separator (:349-363, the `insertAction(m_closeOperation, ...)` at :361)
10. **&Close** (`window-close`), disabled if not closeable (:296-299, :346)

Submenus:

- **Desktops** (:448-532): checkable "&All Desktops"; separator; one checkable entry per desktop (name); separator;
  "Move to <desktop>" per desktop (with the "Window to Desktop N" shortcut shown); separator; "Add to &New Desktop" and
  "Move to New Desktop" (both disabled at the desktop maximum).
- **Move to Screen** (:534-563): one checkable radio entry per output, "Screen &N (name)", in output order.
- **Show in Activities** (:565-638): checkable "&All Activities"; separator; one checkable entry per activity (activity
  icon); separator; "Move to <activity>" per activity except when the window is on exactly that one.
- **More Actions** (:213-271): Move (`transform-move`), Resize (`transform-scale`), Keep &Below Others (checkable),
  &Fullscreen (checkable), &No Titlebar and Frame (checkable), **&Hide from Screenshots and Screen Recordings**
  (checkable, `view-private`), separator, Set Window Short&cut... (`configure-shortcuts`), Configure Special &Window
  Settings... and Configure S&pecial Application Settings... (both `preferences-system-windows-actions`, only when KWin
  is built with KCMs).
- Keyboard shortcuts are shown beside entries (`setShortcut`, :149-155, :222-298).
- Conditions: nothing is shown for desktop or dock windows (:132-134) or when the KIOSK action `kwin_rmb` is denied
  (:135).

Compared with the task-manager menu (section 2): same operations, different layout and wording; KWin's has Move to
Screen, Set Window Shortcut, Special Window / Application Settings and the scripts' "Extensions" submenu; the task
manager's has Pin / Unpin, Places, Recent Files, jump-list actions, media controls, Mute.

### 3.2 Can it be invoked for a given window from outside?

Short answer: **only for the active window, and it opens at that window's top-left corner.** (A script that sets
the active window and then calls the slot in one go avoids a race between "activate" and "open menu"; not tested.)

| route | what it does | verdict |
|---|---|---|
| `org.kde.kglobalaccel` `/component/kwin` `org.kde.kglobalaccel.Component.invokeShortcut("Window Operations Menu")` | runs the shortcut action `Workspace::slotWindowOperations` | **LIVE**: the method exists on this machine's `/component/kwin` and `Window Operations Menu` is one of its registered shortcut names. The slot returns early without an active window, otherwise opens the menu at `frameGeometry().topLeft + frameMargins().topLeft` of `m_activeWindow` (`kwin-useractions.cpp:1662-1670`). So: activate the window first (the tab bar already has `activate_window`), then invoke; the menu appears at the window corner, not under the tab |
| KWin script: `workspace.slotWindowOperations()` | the same slot, exposed to scripts (`kwin-workspace_wrapper.h:597`, inside `public Q_SLOTS` which starts at :539) | same limits. Callable from the one-shot scripts the project already loads (`compositor::set_minimized` pattern). Runtime behaviour **UNCONFIRMED** |
| `Workspace::showWindowMenu(const Rect &pos, Window *)` | takes any window and any position (`kwin-workspace.h:298`; `kwin-useractions.cpp:1672-1675`) | internal only: not on `org.kde.KWin` D-Bus (`kwin-dbusinterface.h:52-89` lists `killWindow`, `showDesktop`, `getWindowInfo`, `queryWindowInfo`, ... and nothing for menus; **LIVE** introspection of `/KWin` agrees) and not in the plasma-window-management protocol. The only external trigger is `xdg_toplevel.show_window_menu`, which only the window's own client may send |
| Rebuild the same entries in normandy-menu ("window mode") | every entry except three maps to the plasma-window-management protocol: see 3.3 | the way to get pointer-anchored placement and any window (even minimised) |

Side effects worth knowing: (1) KWin scripts can add entries to this menu (`actionsForUserActionMenu`, :353): this
machine has KZones, Krohnkite and Mouse Tiler registered as KWin shortcut groups (**LIVE** shortcut list), but whether
they add menu entries is **UNCONFIRMED**; a rebuilt menu would not show them, the real menu would. (2) Move and Resize
run `performWindowOperation`, which warps the pointer (:1103-1108).

### 3.3 Window-mode mapping (class)

| KWin entry | protocol / call | class |
|---|---|---|
| Desktops, Move to Desktop, New Desktop | `request_enter_virtual_desktop` / `request_leave_virtual_desktop` / `request_enter_new_virtual_desktop` (xml:316-337) | a |
| Show in Activities | `request_enter_activity` / `request_leave_activity` (xml:364-371) | a |
| Move to Screen | `send_to_output` (xml:393, protocol >= 15; KWin here is 21) | a |
| Maximize, Minimize, Keep Above, Keep Below, Fullscreen, No Titlebar, Hide from Screenshots | `set_state` bits (xml:26-49, :137) | a |
| Move, Resize | `request_move`, `request_resize` (xml:243-253) | a |
| Close | `close` (xml:188) | a |
| Set Window Shortcut... | `Workspace::setupWindowShortcut` (`kwin-useractions.cpp:1199-1200`) opens a KWin-internal dialog; no protocol. Scripts see only `slotWindowOperations`, `slotWindowMove`, `slotWindowResize` of this family (`kwin-workspace_wrapper.h:597-600`; `slotSetupWindowShortcut` is NOT in the wrapper) | c (only through the real menu) |
| Special Window / Application Settings | `m_rulebook->edit(window, ...)` (:1193-1198) in-process; no protocol. Fallback: `kcmshell6 kcm_kwinrules` without the pre-filled window (**UNCONFIRMED** that it opens usefully) | c |
| Extensions (script entries) | in-process only | c (use the real menu, or skip) |

## 4. System tray: StatusNotifierItem menus (dbusmenu)

### 4.1 What Plasma does

For an SNI item, **Plasma adds nothing of its own**: no "Configure", no "Remove". The right-click menu is exactly the
item's dbusmenu (`st-systemtray.cpp:553-581`). Details:

- Right click -> `SystemTray::openContextMenu(service, pos, icon)` (st-systemtray.cpp:553). It fetches an XDG
  activation token, hands it to the item (`ProvideXdgActivationToken`, :576-580), then `StatusNotifierItemSource::contextMenu`
  (`st-statusnotifieritemsource.cpp:603-613`): if the item exposed a `Menu` object path, it calls
  `m_menuImporter->updateMenu()`; **otherwise it falls back to calling the item's own `ContextMenu(x, y)` method**
  and the application shows its own window (:608-611).
- The importer is created from the item's `Menu` property (:439-452); `NewMenu` signal => refresh (:115).
  `ItemIsMenu` (:359): left click also opens the context menu (`st-StatusNotifierItem.qml:45-46`);
  `Activate` failing falls back to the menu too (`st-systemtray.cpp:517-522`, a libappindicator workaround).
- Left click: `Activate(x, y)` (:504-533). Middle click: `SecondaryActivate(x, y)` (:535-551). Scroll:
  `Scroll(delta, orientation)` (:583-593; QML skips delta 0, `st-StatusNotifierItem.qml:78`).
- Every click action first gets a fresh `xdg-activation` token (`KWaylandExtras::xdgActivationToken`) and passes it with
  `ProvideXdgActivationToken`; for menu entries the same is done right before `Event(id, "clicked")`
  (`st-statusnotifieritemsource.cpp:60-71`).
- Items registered here (**LIVE**, `RegisteredStatusNotifierItems` on `org.kde.StatusNotifierWatcher`, 2026-11-20):
  7 items, two of them via the older `/org/ayatana/NotificationItem/...` path (libappindicator, e.g.
  `indicator_solaar`), the others `StatusNotifierItem` paths; whether the ayatana ones expose the same `Menu` property
  is **UNCONFIRMED** (not introspected).
- Plasma's own non-SNI tray entries ("background apps", `st-BackgroundAppItem.qml:73-76`) have one entry:
  **"Quit %1"**. Where those items come from is **UNCONFIRMED** (not read).

### 4.2 The dbusmenu protocol (`com.canonical.dbusmenu`, `dbusmenu.xml`)

| member | signature | notes |
|---|---|---|
| property `Version` (u), `Status` (s) | | |
| `GetLayout(parentId i, recursionDepth i, propertyNames as) -> (revision u, layout (ia{sv}av))` | | Plasma asks `GetLayout(id, 1, [])` per (sub)menu, lazily (`dbusmenuimporter.cpp:83`) |
| `AboutToShow(id i) -> needUpdate b` | | called when a (sub)menu is about to open; if `true`, re-fetch layout (:477-512) |
| `Event(id i, eventId s, data v, timestamp u)` | NoReply | Plasma sends `"opened"` right after `AboutToShow` (:483), `"clicked"` on activation (:458-461), `"closed"` when a menu hides (:514-524) |
| `GetProperty(id, name)`, `GetGroupProperties(ids ai, propertyNames as)` | | declared in the XML; Plasma's importer does not use them |
| signals `LayoutUpdated(revision u, parentId i)`, `ItemsPropertiesUpdated(a(ia{sv}), a(ias))`, `ItemActivationRequested(id i, timestamp u)` | | importer handles all three (:274-280, :298, :327, :361) |

Item properties Plasma honours (`dbusmenuimporter.cpp:105-175`): `type` = "separator"; `children-display` = "submenu";
`toggle-type` = "checkmark" | "radio" (radio => its own action group); `toggle-state`; `label`; `enabled`; `visible`;
`icon-name`; `icon-data` (PNG bytes); `shortcut`; and the KDE extension **`x-kde-title`** (a bold, disabled heading,
:130-135). How the "_" mnemonic marker in `label` is converted is in `utils.cpp` (**not read, UNCONFIRMED**).

### 4.3 How this maps onto normandy-menu

Two designs, same wire protocol:

1. **Service speaks dbusmenu itself (recommended).** New method
   `PopupDBusMenu(request_id, service, menu_path, x, y, output)`. The service does the importer's sequence (`AboutToShow(0)`,
   `Event(0,"opened")`, `GetLayout`, lazy submenus with `AboutToShow`), builds real `QMenu`s (so Kvantum styles them),
   asks for an xdg-activation token, calls `ProvideXdgActivationToken` on the SNI object and `Event(id,"clicked")`, and
   sends `Event("closed")`. The GTK / Rust tray host only passes `(service, path)` and gets `Closed`. No dbusmenu code
   in Rust. If the item has no `Menu`, the host calls the item's `ContextMenu(x, y)` itself.
2. Rust fetches the layout and sends `items_json`; `Activated(id)` comes back and Rust sends `Event`. Needs a dbusmenu
   client in Rust and re-implements submenu laziness; only worth it if normandy-menu must stay generic.

Implementation options for the importer (the owner's decision on licences):

| option | licence | state |
|---|---|---|
| write our own importer from the public XML (about 300 lines of C++ on `Qt6::DBus`) | ours (Apache-2.0) | no new dependency; the protocol is stable and small |
| link `libdbusmenu-lxqt` | not checked (**UNCONFIRMED**, believed LGPL-2.1) | available in `cachyos-extra-znver4` (0.5.0), **not installed**; whether it builds against Qt 6 is **UNCONFIRMED** |
| vendor Plasma's `libdbusmenuqt` sources | `LGPL-2.0-or-later` (`dbusmenuimporter.cpp:5`) | it is a private STATIC library of plasma-workspace (`libdbusmenuqt/CMakeLists.txt`, `add_library(dbusmenuqt STATIC ...)`), not installed, so it can only be copied into the repo; mixing LGPL files into an Apache-2.0 tree is the owner's call |
| `libdbusmenu-qt5` | | Qt 5 only, not installed: no |
| `libdbusmenu-gtk3` | | installed, but GTK3: useless for GTK4 and for this design |

### 4.4 Plasma's own tray additions

- Hidden-items popup and the tray's `Configure System Tray...`: applet / plasmashell UI (b). Our overflow drop-down
  is our own (roadmap step 2; per-entry place-in-bar / popup / hidden comes from Temperance).
- For the Plasma applets shown in the tray (volume, network, ...), the right-click menu is the **applet's contextual
  actions plus its `configure` action**, built by `SystemTray::showPlasmoidMenu` (`st-systemtray.cpp:261-322`:
  `applet->contextualActions()` then `internalAction("configure")`; empty menu => nothing shown). Section 5 lists those
  actions per applet.

## 5. Plasma applets we draw in the panel (tray icons, clock): exact 6.8 menus

Sources: the applets' own `main.qml` (their `Plasmoid.contextualActions` plus a `configure` internal action).

**How the shell wraps an applet's own entries depends on where the applet sits** - this is libplasma, not the applet:

- **Inside the system tray**: `SystemTray::showPlasmoidMenu` = applet's contextual actions, then `configure`
  (`st-systemtray.cpp:261-322`, :302-312).
- **Directly on a panel (clock, pager, show desktop, ...)**: `ContainmentItem::addAppletActions`
  (`lp-containmentitem.cpp:957-1003`): the applet's contextual actions; its `configure` action (if enabled);
  **"Show Alternatives..."** (`widget-alternatives`, `lp-applet_p.cpp:116`) if the applet has alternatives; separator;
  on a panel the containment actions (`org.kde.contextmenu` for panels: "Add or Manage Widgets...", the panel's own
  entries, **"Enter Edit Mode"**; section 10) or, on a desktop containment, just the corona's "Enter Edit Mode" (:979-985);
  and, only when the shell is unlocked and (the containment is not a panel or it is being edited), a separator and
  "Remove <applet>" (:987-998).
  So a clock on the panel shows: Copy to Clipboard >, Configure Digital Clock..., (Show Alternatives...), separator,
  Add or Manage Widgets..., Enter Edit Mode. Everything after the applet's own entries is panel editing (class b).
- The task manager builds its own menu (section 2); the launcher button (Kickoff) adds "Edit Applications..." to the
  same applet-actions block.

`bar.rs:menu_for` holds what we show today; section 14 compares.

| applet | menu entries (in order) | each entry's mechanism | class |
|---|---|---|---|
| Volume (`org.kde.plasma.volume`, `pa-main.qml:760-798`) | "Force mute all playback devices" (checkable, `audio-volume-muted`); "Force mute all input devices" (checkable, `microphone-sensitivity-muted`); "Show virtual devices" (checkable, `audio-card`); then "&Configure Audio Devices..." (`configure`, `kcm_pulseaudio`) | force-mute: plasma-pa's own routine (UNCONFIRMED how); we can mute every sink / source with `wpctl` / `pactl`. Virtual devices: applet setting. Configure: `kcmshell6 kcm_pulseaudio` | a, a, **b**, a |
| Network (`org.kde.plasma.networkmanagement`, `nm-main.qml:76-130`) | "Enable Wi-Fi" (checkable, if wireless hardware); "Enable Mobile Data" (checkable, if WWAN hardware); "Enable Airplane Mode" (checkable, if available); "Open Network Login Page..." (only when connectivity is `Portal`); then "&Configure Network Connections..." (`kcm_networkmanagement`) | NetworkManager's D-Bus properties (`WirelessEnabled`, `WwanEnabled`; names from memory, **UNCONFIRMED here**); airplane mode and portal page: see `docs/research-tray-backends.md` (that document already analyses these backends); configure: `kcmshell6` | a |
| Bluetooth (`org.kde.plasma.bluetooth`, `bd-main.qml:107-149`) | "Enable Bluetooth" (checkable); "Pair Device..." (`list-add-symbolic`, high priority); "Show badge with number of connected devices" (checkable); then "Configure &Bluetooth..." (`kcm_bluetooth`) | BlueZ adapter `Powered` / rfkill (**UNCONFIRMED here**); pairing wizard launch command **UNCONFIRMED**; badge: applet setting | a, c, **b** |
| Battery (`org.kde.plasma.battery`, `pd-batterymonitor-main.qml:308-329`) | "&Show Energy Information..." (`documentinfo`, `KCMLauncher.openInfoCenter("kcm_energyinfo")`); "Show Battery Percentage on Icon When Not Fully Charged" (checkable, `format-number-percent`, only if batteries exist); then "&Configure Power Management..." (`kcm_powerdevilprofilesconfig`) | `kinfocenter kcm_energyinfo` (command **UNCONFIRMED**); percentage is applet config; configure: `kcmshell6 kcm_powerdevilprofilesconfig` | a, **b**, a |
| Brightness and Color (`org.kde.plasma.brightness`, `pd-brightness-main.qml:240-254`) | "Configure Night Light..." (`redshift-status-on`, `kcm_nightlight`); "&Configure Power Management..." (`kcm_powerdevilprofilesconfig`) | `kcmshell6` | a |
| Digital Clock (`dc-main.qml:192-198`) | "Copy to Clipboard" submenu (below); then the applet's `configure` action ("Configure Digital Clock..." - default libplasma wording, `lp-applet_p.cpp:103`; the applet defines no text of its own) | clipboard: Qt `QClipboard` (a Wayland clipboard write needs a focused client, so the menu process must own focus while it is open: **UNCONFIRMED**; `wl-copy` is the fallback). `configure` opens the applet config dialog (b) | a / **b** |
| Notifications (`nt-main.qml:242-277`) | "Clear All Notifications" (`edit-clear-history`, visible only if expired notifications exist); then "&Configure Event Notifications and Actions..." (`configure`, `kcm_notifications`, replaces the default configure action) | clear: the notification history (ours once we run the server; today plasmashell's, b). Configure: `kcmshell6 kcm_notifications` | b (until our server) / a |

**Digital Clock "Copy to Clipboard" submenu** (`dc-clipboardmenu.cpp:48-135`), all formatted with `QLocale::system()`
(so they match the system format settings), built when the submenu opens: (1) time with the seconds setting, (2) time
with the opposite seconds setting, (3) short date, (4) long date, (5) long date + time, (6) ISO date `yyyy-MM-dd`,
(7) ISO date + time; separator; **"Other Calendars"** submenu: "<unix seconds> (UNIX Time)", "<julian date, 5 decimals>
(Julian Date)". The chosen text goes to both the clipboard and the primary selection (:126-129). Because the text is
locale-formatted by Qt, a Qt-built "clock mode" inside normandy-menu gives byte-identical strings with little code.

**Clock: what the owner listed but 6.8 does not have as menu entries.** No timezone submenu and no "Adjust Date and
Time..." / "Set Time Format..." in the context menu. **LIVE check**: `strings -a -e l` on the installed
`/usr/lib/qt6/plugins/plasma/applets/org.kde.plasma.digitalclock.so` contains "Copy to Clipboard" and no "Adjust" text
(the QML is compiled into the plugin). In 6.8 those KCMs are buttons: **Switch...** in the calendar popup's
"Time Zones" section (`dc-CalendarView.qml:424-446`, `kcm_clock`), and buttons in the applet's settings pages
(`dc-configAppearance.qml:140-143` `kcm_clock`, :169-173 `kcm_regionandlang`; `dc-configTimeZones.qml:184-188`).
Time zones are chosen in the applet settings (b); the calendar popup (roadmap: clock calendar) shows them. The
existing `bar.rs` clock menu therefore matches older Plasma, not 6.8 (see section 14).

## 6. Desktop background menu (right click on empty desktop)

On the desktop the Folder View does **not** show its own menu: `fv-FolderView.qml:276-284` opens `openContextMenu` only
when `!dir.usedByContainment` (a Folder View widget on a panel or in a window); on the real desktop "it falls through to
the desktop context menu plugin". That plugin is the containment action **`org.kde.contextmenu`**
(`ca-contextmenu-menu.cpp`). Its order for a Desktop containment (`menu.cpp:59-91`, `contextualActions()` :145-180):

| # | action name | label / what | enabled by default? | source |
|---|---|---|---|---|
| 1 | `_context` = the containment's own `contextualActions` | Folder View pushes `newMenu`, `paste`, `undo`, `emptyTrash`, then **"Icons"** submenu (`view-list-icons`), then a separator | yes | fv-FolderViewLayer.qml:26, :355-364, :371-380 |
| | - `newMenu` | KNewFileMenu: "Create New" submenu (Folder..., Text File, link to application / location, templates). The exact title is KIOFileWidgets' (**UNCONFIRMED**) | | fv-foldermodel.cpp:1830-1845 |
| | - `paste` | "&Paste" (KStandardAction; text becomes e.g. "Paste One File" via `KIO::pasteActionText`); disabled with nothing to paste | | :1785, :1940-1951 |
| | - `undo` | KStandardAction undo wired to `KIO::FileUndoManager` | | :1779-1783 |
| | - `emptyTrash` | "&Empty Trash" (`edit-delete`), visible only for the trash folder or the trash link | | :1797, :1919-1926 |
| | - **Icons** submenu | Sort By {Unsorted, Name, Size, Type, Date; separator; Descending, Folders First}; Icon Size {Tiny, Very Small, Small, Small-Medium, Medium, Large, Huge}; Arrange {In Rows, In Columns}; Sort Alignment {Left-to-Right, Right-to-Left}; Show Previews (checkable); Locked (checkable, `lock`) | | fv-viewpropertiesmenu.cpp:18-95 |
| 2 | `_sep1` | separator | yes | menu.cpp:62 |
| 3 | `configure shortcuts`, `_open_terminal` ("Open Terminal"), `_run_command` ("Show KRunner") | | **no** (disabled set) | menu.cpp:60, :85-91, :107-114 |
| 4 | `add widgets` ("Add or Manage Widgets...", `lp-containment_p.cpp:73`), `_add panel` ("Add Panel", `ws-shellcorona.cpp:2293`) | | **no** | menu.cpp:85-86 |
| 5 | `manage activities` = "Show Activity Switcher" (`ws-shellcorona.cpp:199-201`) | | yes, but hidden when only one activity exists (menu.cpp:222-231) | |
| 6 | `remove` (the label is overwritten with "Remove %1" + the containment title right after the defaults are set: `lp-containment_p.cpp:52-57` then `lp-containment.cpp:110-113`; the exact displayed text is **UNCONFIRMED**) | | only while the user is configuring, or if locked down (menu.cpp:170-175) | |
| 7 | `desktop edit mode` = **"Enter Edit Mode"** / "Exit Edit Mode" (`document-edit`) | | yes; hidden when the shell is system-immutable | menu.cpp:71-72; ws-desktopview.cpp:519-558 |
| 8 | `_sep2` | separator | | |
| 9 | `_lock_screen` ("Lock Screen", `system-lock-screen`), `_logout` ("Show Logout Screen", `system-log-out`) | | **no** (user can enable in "Configure Contextual Menu Plugin") | menu.cpp:90-91, :116-128 |
| 10 | `_sep3`, then `_wallpaper` = the wallpaper plugin's contextual actions: only for the slideshow plugin: "Open Wallpaper Image" (`document-open`) and "Next Wallpaper Image" | | yes | wp-image-main.qml:33-38; wp-slideshow.qml:175 |
| 11 | `_sep4` | separator | | |
| 12 | `configure` = **"Desktop and Wallpaper"** (`preferences-desktop-wallpaper`, Ctrl+Shift+D): opens the containment config (b). Whether KDE displays it as "Configure Desktop and Wallpaper..." is **UNCONFIRMED**: the source text is `"Desktop and Wallpaper"` | | yes | fv-main.qml:451-476 |
| 13 | `_display_settings` = "Display Configuration" (`preferences-desktop-display`): launches the `kcm_kscreen` service; shown only if that KCM is installed and authorised | | yes | menu.cpp:130-132, :214-217, :265-272 |

Notes: (1) **"Refresh Desktop" exists as an action but is not in the menu**: `sharedActions` is only
`newMenu, paste, undo, emptyTrash` (fv-FolderViewLayer.qml:26); the action is relabelled "&Refresh Desktop" in
`fv-foldermodel.cpp:538-542` and has F5 as its shortcut. (2) The brief's "Open in File Manager...", "Show Desktop" and
"Lock/Leave" are not in the default menu: Lock / Leave exist but are off by default (row 9); "Show Desktop" is the
Show Desktop applet (section 8), not a desktop menu entry. (3) Folder View's own widget-mode menu (not the desktop)
is: newMenu, separator, paste, undo, emptyTrash, separator, then "Open With" entries for the folder itself
(`fv-foldermodel.cpp:1983-1994`).

**Plasmashell dependence.** The plugin, the Folder View containment and `Enter Edit Mode` / `Desktop and Wallpaper` /
`Show Activity Switcher` / wallpaper actions are plasmashell (b). The substance behind the first block is plain KIO and
works without it (a): Create New = `KNewFileMenu` (KIOFileWidgets), Paste = `KIO::paste` + `KIO::pasteActionText`,
Undo = `KIO::FileUndoManager` (whether its undo stack is shared between processes is **UNCONFIRMED**; if not, undo only
sees our own operations), Empty Trash = `KIO::DeleteOrTrashJob(EmptyTrash)` (`fv-foldermodel.cpp:2391-2392`), which needs
a UI delegate for its confirmation and the kuiserver progress sink (`org.kde.JobViewServer` / `org.kde.kuiserver` die
with plasmashell, `research-tray-backends.md:94`). Lock Screen / Logout Screen (a): `SessionManagement::lock` and
`requestLogoutPrompt` (menu.cpp:119-128, :245-247; the D-Bus calls behind them are **UNCONFIRMED**, believed
logind / `org.kde.LogoutPrompt`). Display Configuration (a): `kcmshell6 kcm_kscreen`. Edit Mode and Desktop and
Wallpaper: replaced by our own wallpaper / desktop settings (roadmap: "wallpaper" under plasmashell-optional).

**plasmashell's own D-Bus API** (`ws-PlasmaShell.xml`, service `org.kde.plasmashell`, object `/PlasmaShell`) offers
`editMode` (read / write property), `toggleDashboard`, `toggleActivityManager`, `toggleWidgetExplorer`,
`evaluateScript`, `activateLauncherMenu`, `wallpaper` / `setWallpaper` and more. It exists only while plasmashell runs, so
Edit Mode, the activity manager and the widget explorer can be driven from outside *only as long as plasmashell is
there* (class b): useful during the transition, gone when plasmashell is optional.

## 7. Desktop ICON menu (right click on a desktop file or folder)

Built in `FolderModel::openContextMenu` (`fv-foldermodel.cpp:1966-2127`) with `indexes` non-empty. **Correction to the
brief:** `KFileItemActions` supplies only the "Open / Open With" block (:2024) and the Actions block of service menus
and plugins (:2085); Cut, Copy, Rename, Trash, Delete, Paste Into Folder, Empty Trash, Restore, Show Target and
Properties are FolderModel's own QActions (:1776-1848, :2043-2104). "Copy Location" is **not** in this menu (it is in
the notification popup's file menu, `nt-filemenu.cpp:140`, and, I believe but did not read, in Dolphin's menu:
**UNCONFIRMED**).

### 7.1 Rendered order (not in trash, one or several selected)

| # | entry | source | condition |
|---|---|---|---|
| 1 | **Open / Open With ...** actions: `m_fileItemActions->insertOpenWithActionsTo(nullptr, menu, {})` (the preferred application first, other applications, "Open With..." dialog). Exact labels come from KIOWidgets | :2022-2025 | not the trash and not the trash link |
| 2 | "**Empty Trash**" (only visible for the trash link) / in the trash itself "Restore to Former Location" (`edit-reset`) | :2027-2031, :1928-1930 | |
| 3 | separator | :2033 | |
| 4 | "**Show Target**" (`document-open-folder`) + separator | :2036-2040 | exactly one item and it is a symlink |
| 5 | "Cu&t", "&Copy" (KStandardAction) | :2042-2045 | not the trash link; Cut needs `supportsDeleting` (:1936-1938) |
| 6 | one directory selected: "**Paste**" form `pasteto` ("Paste One File"...) ; several items: plain "Paste" | :2047-2053, :1953-1957 | folder writable |
| 7 | "**&Rename...**" (KStandardAction::renameFile) | :2055; :1960-1963 | hidden in trash; enabled if `supportsMoving` |
| 8 | separator | :2057-2059 | not the trash link |
| 9 | either "**&Move to Trash**" (`trash-empty`) + "**&Delete**" (when the "show delete command" setting is on, `isDeleteCommandShown()`), or the single `RemoveAction` (plasma-desktop's own class: "Move to Trash", flips to "Delete" when Shift is held) | :2061-2080; :1795, :1910-1918 | the trash link shows "Remove Trash Icon" (`edit-delete-remove`) instead of Move to Trash (:1911-1914) |
| 10 | separator | :2082 | |
| 11 | `m_fileItemActions->addActionsTo(menu)`: service-menu entries and `KAbstractFileItemActionPlugin` actions; if three or more they collapse into one "**Actions**" submenu (header comment in `kfileitemactions.h`), then (if `dolphinrc` `[General] ShowCopyMoveMenu=true`) `KFileCopyToMenu` "Copy To" / "Move To" + separator | :2084-2095 | not trash |
| 12 | separator + "**&Properties**" (`document-properties`, Alt+Return) via `KPropertiesDialog` | :2097-2104 | `KPropertiesDialog::canDisplay(items)` |

QMenu collapses leading / trailing / repeated separators (documented in `research-kickoff.md` 1.0).

### 7.2 What is on this machine (**LIVE**)

- `KFileItemAction` plugins (`/usr/lib/qt6/plugins/kf6/kfileitemaction/`): compress and extract (Ark), forget,
  gdrive, hide, **kactivitymanagerd_fileitem_linking_plugin**, kdeconnect, kio-admin, movetonewfolder, setfoldericon,
  share, slideshow, snapshot, tags, wallpaper ("set as wallpaper").
- Service menus: `/usr/share/kio/servicemenus/` {ghostty, filelight, installfont, konsolerun}; legacy
  `/usr/share/kservices6/ServiceMenus/steam.desktop`; user ones in `~/.local/share/kio/servicemenus/` {addtosteam,
  com.anthropic.Claude.OpenInCode, com.anthropic.Claude.SendTo, file-minnow-search-here, fsearch-here,
  SetAsWallpaperAndLockScreen, steamos-add-to-steam}. The roadmap's planned "Pin to Start" service menu goes there.
- Packages: `kio 6.31.0` (licence field `LGPL-2.0-only LGPL-3.0-only`; the header of `kfileitemactions.h` says
  `LGPL-2.0-only OR LGPL-3.0-only OR LicenseRef-KDE-Accepted-LGPL`), `ark 26.08.3`, `kio-extras 26.08.3`,
  `dolphin 26.08.3`, `kactivitymanagerd`/`plasma-activities 6.8.2`.

### 7.3 Can normandy-menu give "the same menu" by linking KIO? (assessment)

Yes for the **Open With block (1), the Actions block (11) and Properties (12)**; the rest are a few KStandardActions
that normandy-menu or the caller writes. Facts:

- `KFileItemActions` is a public KF6 class in `KF6::KIOWidgets` (`/usr/include/KF6/KIOWidgets/kfileitemactions.h`):
  `setItemListProperties(KFileItemListProperties)`, `insertOpenWithActionsTo(QAction *before, QMenu *, excludes)`,
  `addActionsTo(QMenu *, MenuActionSources = All, additionalActions, excludeList)`, and (since KF 6.24, installed 6.31)
  `createServiceMenuActions()`. It runs the chosen service-menu command itself, so those entries never need to
  report back to the caller.
- `KNewFileMenu`, `KFileCopyToMenu`, `KFilePlacesModel` are in **`KF6::KIOFileWidgets`** (separate header dir,
  `/usr/include/KF6/KIOFileWidgets/`), `KPropertiesDialog` and `KOpenWithDialog` in KIOWidgets, `KStandardAction` in
  **KConfigWidgets** (+ `KXmlGui`'s `KActionCollection`). Header locations checked with `find`:
  `DeleteOrTrashJob`, `FileUndoManager`, `PasteJob` are in **KIOWidgets** (`/usr/include/KF6/KIOWidgets/kio/`);
  `OpenUrlJob`, `ApplicationLauncherJob` in **KIOGui** (`/usr/include/KF6/KIOGui/kio/`); `CopyJob`, `RestoreJob` in
  KIOCore. The four CMake targets `KF6::KIOCore`, `KIOGui`, `KIOWidgets`, `KIOFileWidgets` exist in
  `/usr/lib/cmake/KF6KIO/KF6KIOTargets.cmake:68-92`; all installed.
- `RemoveAction` is plasma-desktop's own class (`plasma-desktop containments/desktop/plugins/folder/removeaction.cpp`),
  most likely GPL-2.0-or-later like `foldermodel.cpp` (`fv-foldermodel.cpp:1-8`; `removeaction.cpp`'s own header was
  not read, **UNCONFIRMED**) - **do not copy**; write our own small Trash / Delete flip (Shift) in normandy-menu.
- Dolphin's menu (`DolphinContextMenu`) is application code, not a library; only the KFileItemActions layer is shared.
  Dolphin's exact item list was not read (**UNCONFIRMED**).
- It runs in-process in the menu service, so the service needs a real KIO environment (`KIO::` jobs need a running
  event loop, a `QApplication`, and for confirmation dialogs a parent). `Rename...` must go back to the caller (the
  desktop icon's inline editor): emit `Activated("rename")`.
- Plasmashell is not required by any of this. What does need a live owner: KIO progress UI and error dialogs
  (`org.kde.JobViewServer` / `kuiserver` are plasmashell's, `research-tray-backends.md:94`), so large copies and
  trashes show no progress until our own notification / job server exists (roadmap: "file-copy progress (kuiserver
  jobs)").

**Trash applet / trash link on the desktop** (`trash-main.qml:75-92`): "Open" (`document-open-symbolic`), "Empty"
(`trash-empty-symbolic`, enabled when the trash has content and is not emptying), "Trash Settings..." (`configure-symbolic`,
`kcm_trash`, only if authorised). Mechanisms: `KIO::OpenUrlJob("trash:/")` (`trash.cpp:77-82`),
`KIO::DeleteOrTrashJob(EmptyTrash)` (:91-95), `kcmshell6 kcm_trash`. All (a). As a desktop *icon* the trash link gets
the FolderModel menu above (Open, Empty Trash, Remove Trash Icon, ...).

## 8. Pager (virtual desktops) and Show Desktop

**Pager** (`pg-main.qml:601-636`), in this order: "Show Activity Manager" (`activities`, only when the pager is the
activity pager, toggles plasmashell's activity manager: b); **"Add Virtual Desktop"** (`list-add`); **"Remove Virtual
Desktop"** (`list-remove`, enabled only when more than one desktop exists, :618); "&Configure Activities..." (activity
pager only, `kcm_activities`); **"Configure Virtual Desktops..."** (`kcm_kwin_virtualdesktops`, or `..._x11` on X11,
:629-634). The three desktop entries are hidden when the KIOSK action `kcm_kwin_virtualdesktops` is denied. Mouse wheel
switches desktop (:100-136). Mechanisms: add / remove = KWin's `org.kde.KWin.VirtualDesktopManager` `createDesktop` /
`removeDesktop` (already used by `bar.rs:360-370`); which desktop `pagerModel.removeDesktop()` removes is **UNCONFIRMED**
(`pagermodel.cpp` not read; `bar.rs` removes the last). Class a. `bar.rs:menu_for(Hit::Desktop)` matches the labels
except the ellipsis character (Plasma writes "..." as the single character `…`) and the disabled state of Remove.

**Show Desktop** (`sd-main.qml:181-196`): "Minimize All Windows" / "Restore Windows" (`sd-MinimizeAllController.qml:17-18`;
icons `window-minimize-symbolic` / `window-restore-symbolic`) and "Peek at Desktop" / "Stop Peeking at Desktop"
(`sd-PeekController.qml:14-15`; icons `desktop-symbolic` / `window-symbolic`); each is disabled while the other is
active. Peek = KWin `org.kde.KWin /KWin showDesktop(bool)` (`kwin-dbusinterface.h:89`, **LIVE** method present) or the
protocol's `show_desktop` (xml:57). Minimize all = `set_state(minimized)` on each window, or the KWin shortcut
`MinimizeAll` (**LIVE**, it is registered). "Minimize All Windows" is done by the applet itself: it walks libtaskmanager's
model and calls `requestToggleMinimized` on every window that is visible on the current activity and desktop, remembers
them, and on "Restore Windows" toggles those back and re-activates the previously active window
(`sd-MinimizeAllController.qml:72-114`); that is `set_state(minimized)` per window, i.e. the same protocol calls as
section 2.3. `showdesktop.cpp` (Peek) was not read. Class a.

## 9. Notifications: bell, popup, history

- **Bell** (the applet's menu): section 5 row "Notifications". Middle click toggles Do Not Disturb
  (`docs/research-tray-backends.md:195`).
- **A notification (popup or history item) that carries a file** (a download, a screenshot): the thumbnail's right-click
  menu is `FileMenu` (`nt-filemenu.cpp:107-205`): "Open Containing Folder" (`folder-open`, :117), the Open With block
  (`insertOpenWithActionsTo`, :128), "&Copy" (`edit-copy`, :131), "Copy Location" (`edit-copy-path`, :140), "Move to
  Trash" (and/or "Delete", depending on `canTrash` and the delete-command setting, :151-189), the service-menu block
  (`addActionsTo`, :194), "Properties" (`document-properties`, :198) via `KPropertiesDialog`. This is the same library
  surface as the desktop icon menu plus Open Containing Folder / Copy / Copy Location: the files mode of
  normandy-menu should accept **caller-supplied extra entries** and a `flavour` ("desktop-icon" / "notification").
- Text selection in a notification body uses `components/EditContextMenu.qml` (Cut / Copy / Paste / Delete / Select
  All style; **not read, UNCONFIRMED**); in our GTK drawing, GTK's own text menu applies, no KDE equivalent needed.
- Plasmashell dependence: the menu content is KIO (a). The notification **server**, history and job progress belong to
  plasmashell (b) until our server exists (roadmap "Then: making plasmashell optional").

## 10. The panel itself (right click on empty bar area)

The `org.kde.contextmenu` plugin's order for a **panel** containment (`ca-contextmenu-menu.cpp:54-58`): `add widgets`
("Add or Manage Widgets...", `lp-containment_p.cpp:73`), `_context` (the panel's own contextual actions), `configure`
(**"Enter Edit Mode"**, `document-edit`, `lp-containment.cpp:117-119`), `remove` ("Remove this Panel", only while the
panel is being edited, :170-175 and `lp-containment_p.cpp:54`). A long press runs `configure` (touch = enter edit mode,
`pn-main.qml:156`). All of it is panel editing inside plasmashell (b). Replacement: our own short menu (for example
"Panel Settings" opening our settings, "Hide Panel"), drawn through normandy-menu; no KDE counterpart to copy.

## 11. Launcher (Kickoff) and its panel button

Already researched entry by entry: `docs/research-kickoff.md` section 1 (application, favourite, recent file, runner
results, system actions) and 1.8 (the panel launcher button: "Edit Applications..." via `kmenuedit`, plus the widget's
own configure). The owner's decision (roadmap) is that these menus are the system Kvantum menu through normandy-menu.
This document adds nothing there except the `kickeractions` extra entries and the kmenuedit call already listed in
that file. Its items are built from data we have (a: .desktop actions, kactivitymanagerd favourites over D-Bus,
`kmenuedit`, KRunner actions); the Kickoff entries that add to the desktop / task manager / panel are plasmashell
operations (b), and `research-kickoff.md` 1.0 records that Kickoff itself makes them return false (no such entry
is kept in the popup).

## 12. Pin and title-button on our panel

`Hit::Pin` and `Hit::TitleButton` copy two applets (`bar.rs:945`: "The pin applet (org.kde.olib.pinpanel,
CompactRepresentation.qml)"). They are not in the KDE repositories I read, so their menus are **UNCONFIRMED**
(third-party). No KDE menu to copy; `menu_for` already returns an empty list for them (`bar.rs:512`). Recommendation:
keep it empty.

## 13. HUD widgets

`src/lib.rs` draws five panels per monitor: clock bar, CPU / RAM, storage, network, media (`src/lib.rs:1-3`). They
have no right-click menus today (clicks do actions: media cover raises the player, volume readout mutes, CPU logo
switches the style, storage logo cycles icons: `src/lib.rs` comments at :146-149, :214, :295). KDE counterparts:

| HUD panel | KDE counterpart | menu to show | class |
|---|---|---|---|
| clock bar (date / time) | Digital Clock | "Copy to Clipboard" submenu (section 5); optionally "Open Time Zone Settings..." = `kcmshell6 kcm_clock` (Plasma has it as a button, not a menu entry) | a |
| CPU / RAM | Plasma system monitor widgets (their menu was not read, **UNCONFIRMED**) | none, or one entry "Open System Monitor" (`plasma-systemmonitor`, presence on this machine not checked) | a (UNCONFIRMED) |
| storage (a drive) | **Device Notifier** applet menu (`dn-main.qml:110-190`: "Remove All", then Removable / Non Removable / All Devices (radio), "Show popup when new device is plugged in", "Configure Removable Devices..." = `kcm_device_automounter`, `dn-main.qml:110-117`); it has **no per-drive menu** in 6.8 (`dn-DeviceItem.qml` has no Menu). Dolphin's Places panel has a per-drive menu (Unmount, Safely Remove, Properties ...) but I did not read `KFilePlacesView`, **UNCONFIRMED** | per drive: "Open in File Manager" (`org.freedesktop.FileManager1.ShowFolders` or `KIO::OpenUrlJob`), "Unmount" / "Safely Remove" (UDisks2 `Filesystem.Unmount` / `Drive.Eject`, not fetched here), "Properties" (KPropertiesDialog on the mount URL) | a |
| network | `org.kde.plasma.networkmanagement` | section 5 "Network" entries | a |
| media widget (MPRIS) | Media Player applet (`mc-main.qml:105-165`): "Open" (`go-up-symbolic`, if `canRaise`), "Previous Track", "Pause" (if playing and `canPause`) or "Play", "Next Track", "Stop", separator + "Quit" (`application-exit`, if `canQuit`); the Previous / Next icons flip for right-to-left | MPRIS `Raise`, `Previous`, `Pause`/`Play`, `Next`, `Stop`, `Quit` on `org.mpris.MediaPlayer2(.Player)`; `src/media.rs` already implements the client and the HUD already exposes these as buttons and `CanQuit` | a |

## 14. Where today's `bar.rs` menus differ from Plasma 6.8 source (reported, not changed)

`menu_for` (bar.rs:488-514) vs the 6.8 sources in section 5 and 8:

| `Hit` | we show | Plasma 6.8 shows | difference |
|---|---|---|---|
| pager cell | Add Virtual Desktop / Remove Virtual Desktop / Configure Virtual Desktops... | same three | wording uses "..." vs "…"; Remove should be disabled with one desktop (pg-main.qml:618) |
| clock | Adjust Date and Time... / Set Time Format... | "Copy to Clipboard" submenu, then Configure Digital Clock... | **our two entries do not exist in the 6.8 menu** (LIVE string check, section 5). Those KCMs are buttons elsewhere |
| bell | Configure Notifications... | Clear All Notifications (if any), Configure Event Notifications and Actions... | label and a missing entry |
| volume | Configure Audio Devices... | 3 checkable entries + Configure Audio Devices... | missing the three |
| Bluetooth | Configure Bluetooth... | Enable Bluetooth, Pair Device..., Show badge..., Configure Bluetooth... | missing three |
| brightness | Configure Night Light... / Configure Display... | Configure Night Light... / Configure Power Management... | `Configure Display...` (`kcm_kscreen`) is not in the applet; the second entry should be `kcm_powerdevilprofilesconfig` |
| network | Configure Network Connections... | Enable Wi-Fi, Enable Mobile Data, Enable Airplane Mode, Open Network Login Page..., Configure Network Connections... | missing four |
| battery | Configure Energy Saving... (`kcm_powerdevilprofilesconfig`) | Show Energy Information..., Show Battery Percentage..., Configure Power Management... | label differs ("Energy Saving" vs "Power Management"), two entries missing |

Plasma's own labels end with the ellipsis character `…` (U+2026) and use `&` mnemonics; QMenu draws the `&`.

## 15. What normandy-menu needs

Today: `Popup(request_id, items_json, x, y, output)` -> `Activated` / `Closed`, Qt6 `Core Gui Widgets DBus` +
`LayerShellQt` (`menu/CMakeLists.txt:9-16`).

### 15.1 The generic item tree must be rich enough (covers task manager, window mode, applets, launcher, HUD)

Everything in sections 2, 3.3, 5, 8, 13 can be built in Rust and sent as one `items_json`, with **no new C++ link
dependency**. `menu/src/main.cpp` (read 2026-11-20, 13 KB, written while this research ran) already has, in
`MenuService::build` (:241-269): `kind` = `action` (default) | `separator` | `title` (a `QMenu::addSection` row) |
`submenu` (with `children`), `id`, `label`, `icon` (theme name), `enabled`, and `checked` (a bool; presence makes the
action checkable). `Popup(requestId, itemsJson, x, y, outputName)`, `Close(requestId)`, signals `Activated(requestId,
itemId)` / `Closed(requestId)`. That is enough for sections 2, 3.3, 5, 8, 13 apart from the gaps below.

Gaps the schema should get (none needs a new library):

| need | where it comes from | today |
|---|---|---|
| **mnemonics** (`&` in Plasma labels) | every Plasma label has them | `literal()` doubles every `&` so labels show literally (:238-239). Fine if the caller strips `&` from KDE strings; add `"mnemonic": true` only if wanted |
| **radio groups** (`toggle-type radio`; Move to Desktop list, Move to Screen, Device Notifier filters) | sections 2, 3, 13 | not present: `checked` only. Add `"group": "<name>"` |
| **shortcut text** beside an entry (KWin shows them) | section 3 | not present. Add `"shortcut": "Alt+F4"` (display only) |
| **copy text** (clock "Copy to Clipboard") | section 5 | not present; either `"copy_text"` handled in the service, or the caller copies on `Activated` |
| `visible` | dbusmenu / Plasma | omit the item instead |
| submenu `icon` | present (`menu->addMenu(icon, label)`) | ok |
| dynamic (lazy) submenus with `AboutToShow` | dbusmenu mode only | only the new `PopupDBusMenu` needs it |

Behaviour already there that matters: the service owns keyboard focus through an exclusive layer-shell overlay while
the menu is open (:126-128), `Closed` is sent after `Activated` (:197-208), `Close(requestId)` can cancel (:135-141).
Those are what the clock's clipboard write, the xdg-activation token for SNI clicks, and `Rename...` returning to the
caller rely on. Dynamic menus (Places, Recent Files, MPRIS state) are computed by Rust before `Popup`.

### 15.2 New modes

| mode (new D-Bus method, same signals) | does | extra link dependencies |
|---|---|---|
| `PopupDBusMenu(request_id, service, path, x, y, output)` | section 4.3 design 1: the service talks `com.canonical.dbusmenu` to the SNI app itself; emits only `Closed` | own importer: none beyond `Qt6::DBus`. For the xdg-activation token: `KF6::WindowSystem` (`KWaylandExtras::xdgActivationToken`, as Plasma does, `st-systemtray.cpp:528`). To draw icons the way Plasma does (an SNI item may ship its own icon theme path, `PlasmaDBusMenuImporter::iconForName` uses `KIconEngine`, `st-statusnotifieritemsource.cpp:55-58`): `KF6::IconThemes` (**UNCONFIRMED** that plain `QIcon::fromTheme` is not enough; `icon-data` PNGs need nothing extra) |
| `PopupFiles(request_id, urls[], flavour, extras_json, x, y, output)` | section 7: Open With block (`KFileItemActions::insertOpenWithActionsTo`), then caller / built-in verbs, then `addActionsTo` (service menus, plugins, Ark's Compress / Extract, tags, share ...), `KFileCopyToMenu` if enabled, Properties. Built-in verbs it executes itself with KIO: Cut / Copy (clipboard), Paste, Move to Trash / Delete, Open With, Properties; it hands back `Activated(id)` for what only the caller can do: **Rename** (inline editor), "Open Containing Folder" etc. | `KF6::KIOCore`, `KIOGui`, `KIOWidgets`, `KIOFileWidgets` (all four are targets of the installed `KF6KIO` package), `KF6::ConfigWidgets` (KStandardAction), `KF6::I18n`, `KF6::CoreAddons`, `KF6::Service`, `KF6::WindowSystem`, `KF6::JobWidgets` + `KF6::Notifications` (job error delegates; Plasma uses `KNotificationJobUiDelegate`, `tm-backend.cpp:191-193`) |
| `PopupBackground(request_id, folder_url, flavour, extras_json, x, y, output)` | section 6, first block: "Create New" (`KNewFileMenu`, set working directory = the folder), "Paste", "Undo", "Empty Trash" (trash folder only); the caller appends Icons submenu etc. through `extras_json` | same as above (can share one `PopupFiles` entry point with `urls = []` plus `folder_url`) |

Not worth a mode: window menu (Rust + protocol), jump lists (Rust reads .desktop actions), Places (Rust reads
`user-places.xbel`, or the service reads `KFilePlacesModel` for the Places block: one more reason to link
`KIOFileWidgets`).

### 15.3 New dependencies, installed state and licence (all checked with `pacman`, 2026-11-20)

| dependency | for | installed? | licence |
|---|---|---|---|
| `KF6::WindowSystem` (kwindowsystem 6.31.0) | xdg-activation token for SNI activation | yes | LGPL-2.0-only OR LGPL-3.0-only |
| `KF6::IconThemes` (kiconthemes 6.31.0) | custom icon paths for tray menus (maybe) | yes | not queried with `-Qi`; KF6 packages here are LGPL-2.0-only OR 3.0-only |
| `KF6::KIOCore/Gui/Widgets/FileWidgets` (kio 6.31.0) | files / background modes | yes | LGPL-2.0-only OR LGPL-3.0-only |
| `KF6::ConfigWidgets` (kconfigwidgets 6.31.0), `KF6::XmlGui` (kxmlgui 6.31.0, if `KActionCollection` is needed) | `KStandardAction` | yes | same |
| `KF6::I18n`, `KF6::Service`, `KF6::CoreAddons`, `KF6::JobWidgets`, `KF6::Notifications` (6.31.0) | file mode plumbing | yes | same |
| `PlasmaActivitiesStats` (plasma-activities-stats 6.8.2) | only if the C++ side (not Rust) reads Recent Files / Frequently used | yes | LGPL-2.0-or-later |
| `libdbusmenu-lxqt` 0.5.0 | optional dbusmenu importer | **no** (in repo `cachyos-extra-znver4`); Qt 6 support and licence **UNCONFIRMED** | ? |
| existing: `LayerShellQt` (layer-shell-qt 6.8.2) | already linked | yes | GPL-2.0-or-later, LGPL-2.0-or-later |

Rust side (not normandy-menu): `wayland-client` + `wayland-protocols-plasma` (MIT) for the window protocol; both need
the owner's approval (name, what they replace: hand-written protocol bindings or the KWin-script route; licence MIT).
Xml-only alternative: generate bindings from `plasma-window-management.xml` (LGPL-2.1-or-later) with
`wayland-scanner`; not installed here (`plasma-wayland-protocols` is **not** a pacman package on this machine), so the
XML would be fetched or vendored.

Existing GPL boundary: normandy-shell is Apache-2.0. KF6 libraries are LGPL (dynamic linking is fine, as `layer-shell-qt`
already is). **Do not copy** Plasma's QML or `foldermodel.cpp` (GPL-2.0-or-later), `libdbusmenuqt` is LGPL-2.0-or-later.

### 15.4 What libtaskmanager offers (an alternative to the Rust protocol client)

`libtaskmanager` is installed with headers (`/usr/include/taskmanager/`) and CMake config
(`/usr/lib/cmake/LibTaskManager/`), licence `LGPL-2.1-only OR LGPL-3.0-only OR LicenseRef-KDE-Accepted-LGPL`
(`/usr/include/taskmanager/tasksmodel.h:1-6`). It would give `TasksModel` / `WaylandTasksModel` with
`requestClose`, `requestToggleMaximized`, `requestVirtualDesktops`, `requestActivities`, ... and the same data roles
Plasma uses. It is plasma-workspace's internal library (no stability promise is stated in what I read), needs a Qt
event loop and `KWindowSystem` on Wayland (`lib-waylandtasksmodel.cpp:14`, :518), and it can only be used from C++
(so from normandy-menu or a new helper, not from Rust directly). **UNCONFIRMED**: ABI stability across Plasma updates.
Not recommended as the first choice; the Rust protocol client keeps the C++ service dumb.

## 16. Recommendation per part (what to show, plasmashell-free subset, interface)

| part | show | plasmashell-free subset | how |
|---|---|---|---|
| Task manager item (planned) | the 6.8 menu of section 2.1 | everything except Pin-as-applet-config, grouping toggle, Configure, Enter Edit Mode (b: our own pin file and settings replace them) | Rust builds `items_json` from the protocol window state + .desktop actions + MPRIS; normandy-menu renders; actions go back as `Activated` |
| Tab bar tab | KWin's real window menu (phase 1), a rebuilt one (phase 2) | all, via the active window route | phase 1: **one** KWin script that activates the clicked window and then calls `workspace.slotWindowOperations()` (the existing `activate_window` already runs a one-shot script, `tab-indicator/src/lib.rs:1165-1197`, so a separate `invokeShortcut` D-Bus call could fire before the activation lands and open the menu for the previously active window). The `invokeShortcut("Window Operations Menu")` call is the fallback after a short delay. Neither route has been run: **UNCONFIRMED**. The menu opens at the window's corner, not under the tab. Phase 2: section 3.3 mapping through normandy-menu for pointer-anchored placement. The task-manager menu is the other candidate for tabs (its Pin / Places entries make no sense on a tab); recommend the KWin menu |
| Panel tray (SNI items, planned) | the item's own dbusmenu, unchanged | all | `PopupDBusMenu(service, path)`; fall back to the item's `ContextMenu(x,y)` when it has no `Menu`; send `ProvideXdgActivationToken` before clicks |
| Panel built-in applet icons (volume, network, Bluetooth, battery, brightness) | the exact 6.8 entries of section 5 | all except "Show virtual devices", "Show badge", "Show Battery Percentage" (applet config -> our own setting or omit) | generic `Popup`; `kcmshell6 <module>`; `wpctl` / `pactl`; NetworkManager and BlueZ D-Bus |
| Panel clock | "Copy to Clipboard" submenu + a "Time Zones / Adjust Date and Time..." entry (our addition, since 6.8 only has it as a button) | all | generic `Popup` with `copy_text`, or Qt-formatted `QLocale::system()` strings |
| Panel bell | Clear All Notifications (when we hold history), Configure Event Notifications and Actions... | after our notification server exists | `kcmshell6 kcm_notifications` |
| Panel pager | section 8, corrected | all | KWin `VirtualDesktopManager`; `kcmshell6 kcm_kwin_virtualdesktops` |
| Panel empty area | our own short menu | n/a (Plasma's is edit mode) | generic `Popup` |
| Panel launcher button | "Edit Applications..." + our settings | yes | `kmenuedit` |
| Launcher (Kickoff) | `research-kickoff.md` | yes | generic `Popup` built in Rust |
| Desktop icon (gridless, planned) | section 7.1 | all KIO-backed items; kuiserver progress UI missing until our job server exists | `PopupFiles` |
| Desktop background (planned) | section 6, rows 1-2, 5, 7 (own edit mode), 12-13 | Create New / Paste / Undo / Empty Trash (KIO); Icons submenu = our own settings; Display Configuration (`kcmshell6 kcm_kscreen`); Lock / Logout optional | `PopupBackground` + extras |
| Trash icon / applet | Open / Empty / Trash Settings... | yes | `KIO::OpenUrlJob`, `DeleteOrTrashJob`, `kcmshell6 kcm_trash` |
| Show Desktop button (if added) | section 8 | yes | KWin `showDesktop(bool)`, `MinimizeAll` shortcut |
| Notifications (planned) | FileMenu of section 9 | yes (server aside) | `PopupFiles` flavour `notification` |
| HUD media | Media Player applet menu (section 13) | all | generic `Popup`, MPRIS |
| HUD storage drive | Open in File Manager / Unmount / Safely Remove / Properties | all | UDisks2, KIO |
| HUD clock bar, network | Clock / network applet menus | all | generic `Popup` |
| HUD CPU | none (UNCONFIRMED KDE equivalent) | | |

## 17. Tests and open questions before building (all UNCONFIRMED above)

1. Can a second client bind `org_kde_plasma_window_management` while plasmashell holds it? (xml says one client; the
   live global is present, v21.) Smallest test: a 30-line client binding it while plasmashell runs.
2. Live compare of the KWin window menu's real top-level order (section 3.1 items 1-8) with a screenshot.
3. Does `workspace.slotWindowOperations()` run from a loaded KWin script, in the same script right after setting
   `workspace.activeWindow`, without the race a separate D-Bus call would have? (Needed for the tab bar.)
4. Can a layer-shell-focused menu process write the Wayland clipboard (clock entries)? Fallback `wl-copy`.
5. Is `KIO::FileUndoManager`'s stack shared across processes (desktop background "Undo")?
6. Mnemonic handling of `_` in dbusmenu labels (`libdbusmenuqt/utils.cpp` not read).
7. `libdbusmenu-lxqt` against Qt 6 and its licence.
8. Whether KDE shows "Desktop and Wallpaper" or "Configure Desktop and Wallpaper..." (source text is the former).
9. NetworkManager / BlueZ / kinfocenter call names quoted from memory in section 5.

## 18. Things I did not read (so nothing above is claimed about them)

Dolphin's `DolphinContextMenu`; `KFilePlacesView` menus; `libdbusmenuqt/utils.cpp`; `pagermodel.cpp`;
`showdesktop.cpp`; `EditContextMenu.qml`; plasma-pa / plasma-nm / bluedevil C++ behind their actions; the Klipper,
Weather and System Monitor applets' menus; Dolphin; whether a panel applet that defines its own `configure` text
(volume, network, notifications ...) shows that text through `addAppletActions` (it should, :967-969, but the label
on screen was not seen); the KWin `PlasmaWindowInterface` server side; any Plasma 6.9 changes.

Saved Plasma source files: `scratch/kde-menus-src/` (68 files, about 1.3 MB; GPL / LGPL KDE source kept as reading
material only, never to be copied into the repo).

- Not all saved files are cited; `fv-menuhelper.cpp` and `dc-applicationintegration.cpp` are small leftovers.
- Cited line numbers are those of the saved files, which are the upstream files at `Plasma/6.8` (except the protocol XML,
  taken from the master branch of plasma-wayland-protocols, version 23).

## 19. Prioritised table (parts in order of value for effort; effort S = under a day, M = a few days, L = a week or more)

| # | part | KDE menu | plasmashell-free? | interface | effort |
|---|---|---|---|---|---|
| 1 | Panel built-in applet icons and clock/bell/pager (exist today) | corrected 6.8 applet menus (sections 5, 8, 14) | yes, except 3 applet-config toggles | generic `Popup`, `kcmshell6`, `wpctl`, NM / BlueZ / KWin D-Bus | S |
| 2 | Tab bar tab | KWin window menu (active window only, opens at window corner) | yes | one KWin script: activate the window, then `workspace.slotWindowOperations()` (fallback: kglobalaccel `invokeShortcut("Window Operations Menu")`); **untested** | S if it works as read, else M |
| 3 | HUD media widget | Media Player applet menu | yes | generic `Popup` + MPRIS (`media.rs`) | S |
| 4 | Panel tray (SNI items) | the item's dbusmenu | yes | `PopupDBusMenu` (own importer on `Qt6::DBus`; `KF6::WindowSystem` for tokens) | M |
| 5 | Task manager item | section 2.1 menu | yes, minus applet-config entries | Rust protocol client (`wayland-protocols-plasma`) or KWin script + generic `Popup` | L (the menu itself is M; the task manager behind it is L) |
| 6 | Launcher (Kickoff port) | `research-kickoff.md` menus | yes | generic `Popup` | M |
| 7 | Desktop icon (gridless) | section 7.1 (FolderModel + KFileItemActions) | yes (progress UI needs our job server) | `PopupFiles`, KF6 KIO link | L |
| 8 | Desktop background | `org.kde.contextmenu` for the desktop | partly: KIO block yes, edit mode / wallpaper config no | `PopupBackground` + extras | M |
| 9 | Notification file menu | `nt-filemenu.cpp` menu | yes once we own notifications | `PopupFiles` flavour | M |
| 10 | Window menu rebuilt in normandy-menu (phase 2 for tabs, pointer placement) | KWin `UserActionsMenu` entries | mostly (no shortcut / rules / extensions) | plasma-window-management protocol via Rust | M |
| 11 | HUD storage drive | no KDE per-drive menu in the applet; Places-panel style | yes | UDisks2 + KIO | M |
| 12 | Panel empty area, Show Desktop, Trash | own / Show Desktop applet / Trash applet | yes | generic `Popup`, KWin D-Bus, KIO | S |
