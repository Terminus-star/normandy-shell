# Research + spike: reusing Plasma's applet popups and OSD without plasmashell

Date: 2026-11-30. Installed: plasma-workspace 6.8.3, libplasma 6.8.3, layer-shell-qt 6.8.3, kwin 6.8.3, Qt 6.12.0.
Machine: ASUS ROG Flow Z13 (Ryzen AI Max+ 395); plasmashell runs, PSS 277 MB now (400 MB earlier).
Every finding is tagged **measured** (I ran it), **source** (I read the v6.8.3 source) or **unverified**.
Spike code and raw output: `scratch/plasma-reuse/` (see section 8). Nothing was shown on your screen and nothing claims a name on your real session bus
(except the short-lived `org.kde.plasmawindowed` of stock `plasmawindowed`, run off-screen).

## 0. Short answer

1. **Tray popups: write a small own host** (C++, about 250 lines, `normandy-popup`) that loads the applet through libplasma exactly like `plasmawindowed`
   does, but puts the applet's popup (full representation) in a Plasma-styled window that is a **wlr-layer-shell surface** placed at a point we give it.
   I built it and ran it: it loads all 8 applets, draws the full representation, and KWin 6.8.3 (private headless instance) mapped the window
   at exactly the requested place. Stock `plasmawindowed` is not usable as a popup (normal window with title bar, placed by KWin, no close-on-focus-loss,
   one applet per process, process exits when closed). Tricks around it (KWin rule, layer-shell env var) fail or are fragile (section 3).
2. **OSD: the 2026-11-22 route stands** (own host that owns `org.kde.plasmashell`, exports `org.kde.osdService`, loads Plasma's installed QML module
   `org.kde.plasma.workspace.osd`). New evidence: the module loads in a plain `qml6` process off-screen in 0.17 s, and under a real KWin 6.8.3 a
   non-plasmashell client got the OSD role and KWin placed it where Plasma's OSD goes (centred, 2/3 down). The D-Bus adapter itself was not built.
3. **Cost**: one popup open = one process, 0.25 to 0.55 s to first frame, 75 to 140 MB PSS while open (0 when closed). All 8 applets in ONE process:
   166 MB PSS (offscreen) instead of 650 MB for 8 processes. An empty resident host is about 40 MB.
4. **Clipboard and notifications are different**: those applets are not popups on top of a service, they ARE the service (they start Klipper / the
   notification server inside their own process). Do not use the "click opens Plasma's popup" pattern for them (section 2.5).
5. **Dependency question**: a new C++ binary linking libplasma, libplasmaquick, LayerShellQt, KF6 Package/I18n/CoreAddons. All installed, all LGPL. Needs your OK (section 6).

## 1. How I measured (and what the numbers are worth)

- **Off-screen run**: `QT_QPA_PLATFORM=offscreen`. This works for Plasma applets but Qt forces the **software** scene graph ("Loading backend software"),
  so PSS is lower than on a GPU path, and the time to first frame is a lower bound. PSS = `Pss:` in `/proc/PID/smaps_rollup`.
- **Private compositor run**: `dbus-run-session` (private session bus) + `kwin_wayland --virtual` (renders to a framebuffer, no output) +
  a KWin script that prints every window's geometry. Real Wayland platform and real GL path, but the private bus has none of your session services,
  so applets show empty data and PSS includes the GL stack. `nested-inner.sh` stops kwin by PID and also every service the private bus activated
  (kded6, kactivitymanagerd, portals ...; found by their private bus address) after one run left two of them behind that I stopped by PID.
- Config and cache are redirected to `scratch/plasma-reuse/xdg*` (copies of your `kdeglobals` and `plasmarc`), so `~/.config` was not touched
  (checked: no `plasmawindowed*` or `normandy-popup*` file there).
- Time to first frame for stock `plasmawindowed` comes from Qt's `qt.scenegraph.time.renderloop` "Frame rendered" log line, counted from before `exec`.
  For my host it is the first `frameSwapped`. Both include process start and library load.

## 2. A) Applet popups

### 2.1 Startup time and memory per applet (stock `plasmawindowed APPLET`, off-screen, real session bus, **measured**, 2 runs each)

| applet | first frame run 1 / run 2 | PSS at 3 s |
|---|---|---|
| org.kde.plasma.volume | 0.33 / 0.25 s | 95 MB |
| org.kde.plasma.networkmanagement | 0.39 / 0.37 s | 99 MB |
| org.kde.plasma.battery | 0.29 / 0.25 s | 76 MB |
| org.kde.plasma.bluetooth | 0.22 / 0.23 s | 79 MB |
| org.kde.plasma.brightness | 0.24 / 0.23 s | 70 MB |
| org.kde.plasma.keyboardlayout | 0.19 / 0.18 s | 47 to 49 MB |
| org.kde.plasma.mediacontroller | 0.25 / 0.24 s | 109 MB (90 MB at 1 s: +19 MB later, probably player art) |
| org.kde.plasma.devicenotifier | 0.21 / 0.22 s | 73 to 74 MB |

Same applets in **my own host** (section 2.3), **measured** (`out/nested-all.txt`, private headless KWin, Wayland + GL path, empty data):
first frame 0.25 to 0.54 s, PSS at 3 s: volume 124, networkmanagement 139, battery 113, bluetooth 115, brightness 112, keyboardlayout 102,
mediacontroller 117, devicenotifier 110 MB. Reading: expect roughly 110 to 140 MB while a popup is open on the real GL path (GPU memory is not in PSS).
Base costs in my host, off-screen: 16 MB after `QApplication`, 37 to 45 MB after libplasma/corona setup, applet load at +0.14 to 0.22 s.

### 2.2 One process, several applets? **measured + source**

- Stock `plasmawindowed`: **no**. `KDBusService::Unique` makes it a single instance; a second command line is forwarded to the running one, which calls
  `loadApplet` again; that does `m_view = make_unique<PlasmaWindowedView>()`, replacing (destroying) the first window (source, `plasmawindowedcorona.cpp`).
  Closing the window deletes the applet (`hideEvent`: `deleteLater`) and the app quits with its last window. So: one applet, one process, one at a time.
- A libplasma host: **yes**. `Plasma::Corona` holds any number of applets (that is how plasmashell works). In my host I loaded all 8 into one process and
  instantiated each one's full representation (hidden): **166 MB PSS at 3 s** (offscreen) vs about 650 MB for the 8 separate stock processes above.
  Each additional applet took 25 to 70 ms to load in the warm process (e.g. battery 27 ms, brightness 52 ms, mediacontroller 59 ms).

### 2.3 Compact or full? Can it be a popup? Options

Which representation: plasmawindowed puts the applet in a containment with form factor `Application` and sizes the item above the applet's
`switchWidth/switchHeight`, so the applet shows its **full representation** (the popup content), never the compact icon (source). My host does the same;
the log confirms it: `full=Representation_QML... (400x500) compact=none expanded=1` for volume, `full=FullRepresentation ... ` for bluetooth, etc. (**measured**).
keyboardlayout has no real popup: its "full representation" is the layout switcher itself (switch size -1x-1). Use `org.kde.keyboard` directly for it.

| Option | Frameless / placed at a point / closes on focus loss | Verdict |
|---|---|---|
| **1. stock `plasmawindowed` as is** | Normal `xdg_toplevel`, class `org.kde.plasmawindowed`, **server-side title bar**, `skipTaskbar=false`; KWin placed it at 478,206, 324x388 on a 1280x800 screen (**measured**, private KWin). No position control, no focus-loss close. `--statusnotifier` only keeps it alive as a tray icon. | Not a popup. |
| **2. stock + KWin rule / KWin script** | A rule on class `org.kde.plasmawindowed` can set no border, keep above, skip taskbar, position. A script could also read `workspace.cursorPos` and close on deactivation. Needs rules in `kwinrulesrc` or a script installed in KWin; position is per rule (a script is needed for per-click placement). Spawn cost per click as in 2.1. | Possible, **unverified**, fragile (two moving parts outside our repo), still one popup at a time and the Plasma dialog frame is missing. |
| **3. stock + `QT_WAYLAND_SHELL_INTEGRATION=layer-shell`** | LayerShellQt ships a Qt shell-integration plugin, but it has no per-window settings. **Measured:** `plasmawindowed` became a layer-3 surface of **1280x800 at 0,0 (full screen)**, plus the warning "already has a shell integration". There is no env var for anchors or margins (strings of the plugin checked). | Rejected. |
| **4. own host, layer-shell (built)** | `PlasmaQuick::PlasmaWindow` (Plasma dialog frame, theme, rounded corners) + `LayerShellQt::Window`: layer Top, anchored bottom+left, margins from the requested point, keyboard interactivity OnDemand. **Measured:** requested `--right 160 --gap 48` on 1280x800 gave a 368x222 window at **x=904, y=530**, i.e. exactly 800-48-222 = 530 and centred on 1280-160 (KWin dump in `out/nested-all.txt`). `skipTaskbar=true`, got keyboard focus. Close on focus loss and Esc: implemented in 15 lines; the focus-loss path is **unverified live** (no input in the private compositor). | **Recommended.** |
| **5. own host, Plasma's own `AppletPopup`** | `PlasmaQuick::AppletPopup` is installed and is what plasmashell uses: xdg toplevel with plasma-shell role `appletpopup`, KWin removes the title bar, `hideOnWindowDeactivate` built in. But its placement needs a `visualParent` item in another window of the same process (our panel is another process), and the call to place it by point, `PlasmaShellWaylandIntegration::setPosition`, is exported but its header includes `qwayland-plasma-shell.h`, which is **not installed** (no plasma-wayland-protocols package here) so it cannot be called without a hack (redeclaring the class against the exported symbols). KWin itself would accept the request (source: `XdgToplevelWindow::installPlasmaShellSurface` honours `positionChanged` from any client, role AppletPopup gets no decoration). | Plan B if layer-shell shows a problem (animation, stacking). |

### 2.4 What each applet needs at runtime (session bus calls the applet made, **measured** with `busctl --user monitor`, `out/bus-all.txt`)

No applet **claimed** a name and none called `org.kde.plasmashell` while loading. All of them call: `org.freedesktop.portal.Desktop` (colour scheme),
`org.kde.ActivityManager` (current activity), `org.kde.kglobalaccel` (`shortcutKeys`, 3 calls). Specific:

| applet | session-bus services it used | also needs (system bus / kded / other) |
|---|---|---|
| volume | `org.kde.kded6` (loads `audioshortcutsservice`; volume actions go through it and kglobalaccel) | PulseAudio/PipeWire-pulse socket directly (libpulse); **OSD calls go to `org.kde.plasmashell /org/kde/osdService`** when you change volume in the popup: needs section 4 |
| networkmanagement | none extra | NetworkManager (system bus, not monitored: needs root); secret agent for Wi-Fi passwords lives in kded6 module `networkmanagement` |
| battery | `org.kde.Solid.PowerManagement` (profiles, lid, remaining time, inhibition), `org.freedesktop.PowerManagement` | UPower, power-profiles-daemon (system bus, not monitored) |
| bluetooth | none | BlueZ + `/dev/rfkill` (system); pairing agent in kded6 module `bluedevil` |
| brightness | `org.kde.ScreenBrightness`, `org.kde.KWin.NightLight`, `org.kde.Solid.PowerManagement` (keyboard backlight), `org.kde.kded6` (`kameleon`) | OSD for brightness is sent by powerdevil, not by the applet |
| keyboardlayout | `org.kde.keyboard` (`getLayout`, `getLayoutsList`; owned by kwin_wayland) | OSD on layout change comes from KWin |
| mediacontroller | every `org.mpris.MediaPlayer2.*` player directly (here ytm_rs and mpris_prime) | none |
| devicenotifier | none seen at start | UDisks2 (system), kded6 `device_automounter` for mounting |

So: kded6, kglobalaccel, kwin_wayland, powerdevil and kactivitymanagerd must stay (they already run without plasmashell). Everything else is the applet's own library code.
The applets keep their own settings in the host's config (`normandy-popup-appletsrc`), not in plasmashell's `plasma-org.kde.plasma.desktop-appletsrc`: settings you
made in Plasma's tray do not carry over (matters only until plasmashell is gone).

### 2.5 Clipboard and notifications (**source only, not started**)

- `org.kde.plasma.clipboard` (`applets/clipboard/qml/main.qml`) instantiates `Private.KlipperInterface`, whose constructor calls `Klipper::self()`
  (`klipper/declarative/klipperinterface.cpp`), and `Private.HistoryModel` -> `HistoryModel::self()`. `Klipper`'s constructor registers
  `org.kde.klipper` and `/klipper` on the session bus (`klipper/klipper.cpp:59-60`). So loading this applet **makes the host the clipboard manager**:
  history exists only while the host process lives, and next to a running plasmashell it would fight for the name and double-watch the clipboard.
  Usable only after plasmashell is gone, and then only as a **resident** process. Until then keep the research recommendation (cliphist or an own list).
- `org.kde.plasma.notifications` (`applets/notifications/global/Globals.qml`) creates `NotificationManager.Notifications` models and sets
  `NotificationManager.Server.inhibited/valid`; the server singleton inside libnotificationmanager registers `org.freedesktop.Notifications`
  with ReplaceExistingService (from `docs/research-tray-backends.md`, `server_p.cpp`). Loading it would steal the name from plasmashell or from our `notify/`.
  Per your decision (notifications paused) it stays untouched; our own `notify/` plus a bell icon in the panel is the route.

## 3. B) OSD (`org.kde.osdService`)

Route confirmed from `docs/research-osd-takeover.md` option (b): own host owns `org.kde.plasmashell`, exports `/org/kde/osdService`, loads the
installed GPL QML module by URI (no GPL code copied; module stays in `/usr/lib/qt6/qml/org/kde/plasma/workspace/osd/`, installed by plasma-workspace).
No need for the local verbatim copy (option e).

Spike (`osd-test.qml`, `osd-test-hold.qml`, **measured**):
- A plain `qml6 --apptype gui` process imports `org.kde.plasma.workspace.osd`, creates `Osd {}`, sets `icon`, `osdValue`, `osdMaxValue`,
  `osdAdditionalText`, `showingProgress` (the properties `osd.cpp` sets): no errors, 278x60 px, `timeout` = 1800 ms, off-screen to first frame in
  **0.17 s wall**, **61 MB PSS** (software render, includes the qml runtime).
- Only message: `KLocalizedString: Domain is not set` for the "%1%" string. The C++ host must call
  `KLocalizedString::setApplicationDomain("plasmashell")` (as `docs/research-osd-takeover.md` said).
- Under the private KWin 6.8.3 the same QML, run by a client that is not plasmashell, produced a window of class `org.qt-project.qml6`, layer 8
  (the OSD window type), not normal, skip taskbar, at **x=501, y=505**, 278x56 on 1280x800: centred horizontally and its centre at 533 = 2/3 of 800.
  So KWin accepts the OSD role from any client and does the placement itself (matches the source reading of 2026-11-22).
- Not built: the D-Bus adapter (17 slots, 2 signals, icon/text tables, 1800 ms timer, `[OSD]` config). That part is plain Qt D-Bus; it is the "M" step of the old plan.
- Unverified: visual match with plasmashell's OSD (I used `qml6`, not `PlasmaQuick::globalEngine()`, which sets up the Plasma Qt Quick style; the host should use it, it is
  public API since 6.8); multi-display behaviour.

Memory: an OSD host in Qt/QML is about 45 to 60 MB resident (the OSD module + Kirigami + Plasma components), against 18 MB for our Rust HUD. If that matters later,
the same D-Bus handler can drive a Rust/GTK OSD (old option c).

## 4. C) Placement test for you

`bash scratch/plasma-reuse/placement-test.sh [APPLET] [RIGHT_PX] [GAP_PX]` (defaults: volume, 160, 48). Run it from the project directory.
It builds the host if needed, runs ONE process for 15 s (timeout wrapper at 20 s), logs to the terminal and to `scratch/plasma-reuse/out/placement-HHMMSS.log`,
claims no bus name, writes nothing to `~/.config` (it copies `kdeglobals` and `plasmarc` into `scratch/plasma-reuse/xdg-owner`), and ends with a `ps` that must list nothing.
It places the popup like the panel would on a tray click: glued `GAP_PX` above the bottom edge, centred `RIGHT_PX` from the right edge, layer Top.

Judge: (1) position and clamping; (2) Plasma look (frame, corners, shadow, theme, fonts); (3) does the applet work (slider, lists), is the log line "popup got keyboard focus" there;
(4) click another window: "popup lost focus: closing" (clicking the bare desktop may not take keyboard focus away: **unverified**, then Esc or the 15 s timer closes it);
(5) the "FIRST FRAME" line is the real-GPU startup time; (6) try other applets: `.networkmanagement`, `.battery`, `.bluetooth`, `.brightness`, `.mediacontroller`.
Known rough edge: the size is polled from the applet's `Layout.*` hints (clamped to its minimum/maximum like `AppletPopup` does); `mediacontroller` flip-flops between 364x115 and
400x500 (the host freezes the size after 4 changes). The real host needs signal-driven sizing.

## 5. Recommendation and the work it needs

**Tray popups** (hybrid, as you decided): our icons in our Rust panel; a click runs `normandy-popup APPLET --edge bottom --x <icon centre px> --gap <panel height + air> --screen <name>`.
Step 1 (S/M, now): spawn per click, quit on focus loss/Esc. Cost: 0.25 to 0.55 s to the first frame and 110 to 140 MB while open, nothing when closed.
Step 2 (M, only if the delay annoys): one resident host (about 40 MB empty) with a D-Bus method `Show(applet, screen, edge, x, gap)` that creates the applet on demand
(25 to 70 ms in a warm process) and destroys it on close; or keep chosen applets alive.

| Work | Size |
|---|---|
| Move the spike into a real project (`popup/`: CMake, Qt6 Widgets/Quick/DBus, KF6 Package/I18n/CoreAddons, Plasma, PlasmaQuick, LayerShellQt); tidy, tests (private-bus test like `scripts/notify-private-bus.sh`) | M |
| Signal-driven sizing from `Layout.*` and implicit size with min/max (replace the 250 ms poll) | S |
| Panel side: on click compute the point from the icon, pass screen name, handle the toggle race (the popup closes on focus loss BEFORE the click on the icon arrives, so a click within about 200 ms of a close must not reopen; plasmashell uses a timer for this) | S |
| Context menus and tooltips inside popups (xdg_popup under a layer surface; Plasma tooltips) and the applets' "Configure..." (`Containment::configureRequested`, `PlasmaQuick::ConfigView`, as plasmawindowed does) | M, **unverified** that menus work |
| Tray icons for the 8 applets drawn by the panel from its own data (volume %, battery, ...). The popup is only the click target | already in your panel plan |
| D-Bus-activated service file + systemd user unit if step 2; the host dies with the session | S |
| Which applets: volume, networkmanagement, battery, bluetooth, brightness, mediacontroller, devicenotifier use the popup. keyboardlayout: call `org.kde.keyboard`. clipboard/notifications: section 2.5 | |

**OSD:** build the `osd/` host of the old plan (steps 3 to 6), start with the 17 slots, own icon/text tables written from observed behaviour, `[OSD]` config, 1800 ms timer,
`DO_NOT_QUEUE` name request, user unit with `BusName=org.kde.plasmashell`. Use `PlasmaQuick::globalEngine()`. It must keep working only while plasma-workspace stays installed
(the module is part of that package); if that package goes, fall back to the Rust OSD. One option to save RAM: make the popup host and the OSD host the same resident process.
I would still keep them as two binaries with documented interfaces (your rule: replaceable parts) and only merge if memory demands it.

## 6. Dependencies and licences (ask before adding; nothing was added to the repo)

New C++ project, all installed, all dynamically linked:
- **libplasma** (`Plasma`, `PlasmaQuick`) 6.8.3: LGPL-2.0-or-later (SPDX in the headers I read). `AppletQuickItem` and `AppletPopup` headers carry
  "not part of the public Plasma API": expect to rebuild on Plasma updates. `PlasmaQuick::globalEngine()` is public since 6.8.
- **LayerShellQt** 6.8.3: LGPL-2.1-only OR LGPL-3.0-only (already used by `normandy-menu`).
- **KF6 Package, I18n, CoreAddons (KSignalHandler), Config**: LGPL-2.0/2.1+. **Qt6** Widgets, Quick, Qml, DBus: LGPL-3.0 (Core/Gui/Widgets/DBus already used).
- Runtime only, not linked: the applets (compiled plugins from plasma-workspace, plasma-nm, plasma-pa, bluedevil, powerdevil; GPL-2.0-or-later) and the OSD QML module (GPL-2.0-or-later).
- `plasmawindowed` source is GPL-2.0-only OR GPL-3.0-only: I **read** it to learn the call sequence and wrote my host from the public libplasma API; no lines are copied.
  Keep it that way if the host goes into the Apache-2.0 repo.
- Not linking libplasma into `normandy-menu` is recommended: it would add the Quick/QML/Plasma stack (resident 40+ MB) to a 2 MB helper and put popups in the menu process's crash domain.

## 7. Unverified, risks

- Look of the popup, shadow, and whether applet context menus work (no screenshots allowed; you judge with the test script).
- Close on focus loss on the real compositor; clicking the bare desktop.
- System-bus use per applet (needs root to monitor): taken from the earlier research and library knowledge, not traced.
- The numbers: off-screen = software renderer; nested = empty data. NM and battery popups may grow with real data; real-GPU PSS is not measured (the real test is your run).
- `AppletQuickItem`/layer-shell behaviour across Plasma updates (private-ish API).
- D-Bus OSD adapter not built; stock `plasmawindowed` single-instance replacement was read in the source, not observed.
- Toggling race between our panel click and the focus-loss close.

## 8. Files created (all under `scratch/plasma-reuse/` unless noted)

`host/popup-host.cpp`, `host/CMakeLists.txt`, `build-host.sh`, `host/build/` (build tree); `placement-test.sh` (yours); `measure.py`, `run-all.sh` (plasmawindowed timing/PSS);
`trace-bus.sh`, `trace-all.sh` (D-Bus trace); `nested-inner.sh`, `nested-all.sh`, `kwin-dump.js` (private KWin runs); `sizes-realbus.sh`; `osd-test.qml`, `osd-test-hold.qml`;
`out/` (all results), `src/` (read-only downloads of plasma-workspace, libplasma and kwin v6.8.3 sources, untrusted, GPL/LGPL: never `git add scratch/`), `xdg/` (copies of kdeglobals/plasmarc, cache).
This document is the only file outside `scratch/plasma-reuse/` and `scratch/progress/plasma-reuse.log`.

Safe to delete (run from the project dir; none is used by anything else; all irreversible):
```
rm -r "scratch/plasma-reuse/host/build"
rm -r "scratch/plasma-reuse/xdg"
rm -r "scratch/plasma-reuse/xdg-owner"
rm -r "scratch/plasma-reuse/src"
rm -r "scratch/plasma-reuse/out"
```
(`xdg-owner` exists only after you ran `placement-test.sh`; `out/` holds the evidence quoted here, keep it until you have read this.)
The private dbus-daemon sockets I created in `/tmp` were removed by `dbus-run-session`; two other `/tmp/dbus-*` sockets from 15:24 belong to someone else's earlier test.

Learning note (append to `docs/learning-notes.md`): *Plasma applets are plugins loaded by a `Plasma::Corona`; a "popup" is just the applet's full representation in a window.
The concept to learn: a Wayland client chooses its role (xdg_toplevel, plasma-shell surface, wlr-layer-shell), and the compositor decides placement from it; layer-shell
anchors plus margins are how a process that is not the panel can put a window at a point.*
