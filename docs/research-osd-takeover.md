# Research: taking over plasmashell's OSDs (org.kde.osdService)

Date: 2026-11-22. Research only: nothing installed, built, run, or claimed on the bus.
Version checked: plasma-workspace 6.8.3-1.1 (tag v6.8.3), libplasma 6.8.3, kwin 6.8.3.
Sources downloaded (untrusted, read only) to `scratch/osd-research/` (created by this research; add to safe-to-delete when done).

Owner's question: can we take over the OSDs as is, using the same code, then edit later once plasmashell is retired?

## 0. Short answer

Yes, and it is much easier than expected. In 6.8.3 the OSD QML is NOT part of plasmashell the binary and NOT read from the look-and-feel package. It is a standalone, already-installed QML module `org.kde.plasma.workspace.osd` (`/usr/lib/qt6/qml/org/kde/plasma/workspace/osd/`, plugin `libplasmashell_osd.so`) that any QML engine can load. plasmashell's C++ (`shell/osd.cpp`, ~350 lines) is only a thin D-Bus-to-QML-property adapter. A small host process that exports `org.kde.osdService` at `/org/kde/osdService`, owns the bus name `org.kde.plasmashell`, and loads that installed QML module reproduces the OSD pixel for pixel.

## 1. Where the OSD lives (findings)

### 1.1 Look-and-feel is irrelevant in 6.8.3
- Active LnF: `~/.config/kdeglobals [KDE] LookAndFeelPackage=ME-Citadel`.
- `~/.local/share/plasma/look-and-feel/ME-Citadel/` has NO `contents/osd/` (checked with find). Only `CachyOS-Nord` and `Iridescent-round` in /usr/share have `contents/osd/Osd.qml`.
- `shell/osd.cpp` `Osd::init()` does `QQmlComponent(engine, "org.kde.plasma.workspace.osd", "Osd")`: it loads the module by URI, never a LnF path. So LnF osd/ directories are dead files on 6.8.3 (older Plasma 5/6.0-6.7 loaded them via KPackage). Consequence: the Mass Effect LnF cannot theme the OSD today; "editing later" means editing OUR copy/host, not a LnF.
- The CachyOS-Nord osd/Osd.qml is an old-style `PlasmaCore.Dialog` with GPL-2+ boilerplate header; not used.

### 1.2 Files (all in KDE/plasma-workspace, tag v6.8.3, `shell/`)
| File | Role | SPDX |
|---|---|---|
| `osd.h` / `osd.cpp` | D-Bus object, slots to properties, timer | GPL-2.0-or-later |
| `osdwindow.h` / `osdwindow.cpp` | `OsdWindow : PlasmaQuick::PlasmaWindow`, sets Wayland role `onscreendisplay`, no focus, input-transparent | GPL-2.0-or-later |
| `qml/Osd.qml` | `OsdWindow { ... mainItem: OsdItem }`, width/height logic | GPL-2.0-or-later |
| `qml/OsdItem.qml` | RowLayout: Kirigami.Icon, Heading, ProgressBar, percent label (colour warns above 100/125) | GPL-2.0-or-later |
| CMake (`shell/CMakeLists.txt` lines ~75-106) | `ecm_add_qml_module(plasmashell_osd URI org.kde.plasma.workspace.osd ...)`, links Plasma::PlasmaQuick, Wayland::Client, generates plasma-shell.xml client | (build file) |

Installed copies of Osd.qml and OsdItem.qml are byte-identical to the v6.8.3 sources (diff empty).

D-Bus XML: there is NO XML in plasma-workspace for this interface. `osd.h` has `Q_CLASSINFO("D-Bus Interface", "org.kde.osdService")` and `registerObject("/org/kde/osdService", this, ExportAllSlots | ExportAllSignals)`; the interface is derived from Qt slots. `KDE/plasma-pa:src/dbus/osdService.xml` is an old, incomplete client-side copy (missing most methods; `osdProgress` signal lacks maximumPercent). The authoritative interface is the slot list below.

### 1.3 What the C++ does (Osd class)
Exported slots (all on `org.kde.osdService`, path `/org/kde/osdService`):
`brightnessChanged(i)`, `screenBrightnessChanged(i percent, s displayId, s displayLabel, i priority, (iiii) screenRect)`, `keyboardBrightnessChanged(i)`, `volumeChanged(i)` and `volumeChanged(i, i max)` (overload), `microphoneVolumeChanged(i)`, `mediaPlayerVolumeChanged(i, s player, s icon)`, `kbdLayoutChanged(s)`, `virtualDesktopChanged(s)`, `touchpadEnabledChanged(b)`, `wifiEnabledChanged(b)`, `bluetoothEnabledChanged(b)`, `wwanEnabledChanged(b)`, `virtualKeyboardEnabledChanged(b)`, `powerManagementInhibitedChanged(b)`, `powerProfileChanged(s)`, `showText(s icon, s text)`, `hide()`.
Signals: `osdProgress(s icon, i percent, i maximumPercent, s additionalText)`, `osdText(s icon, s text)`. (Plasma Mobile / bigscreen listen to these.)

Mapping to QML (two primitives):
- `showProgress(icon, percent, max, additionalText)`: sets on the QML root `osdMaxValue`, `osdValue` (clamped 0..max), `osdAdditionalText`, `showingProgress=true`, `icon`; emits `osdProgress`; `showOsd()`.
- `showText(icon, text)`: `showingProgress=false`, `osdValue=text`, `icon`; emits `osdText`; `showOsd()`.
- Icon choice for volume: <=0 muted (and shows TEXT "Audio Muted"), <=25 low, <=75 medium, <=100 high, <=125 high-warning, else high-danger. Microphone similar (`microphone-sensitivity-*`). Brightness: `video-display-brightness`; keyboard: `input-keyboard-brightness`. Other toggles map to fixed icon+string pairs (wifi, bluetooth, wwan, touchpad, on-screen keyboard, power profile, sleep inhibit). `kbdLayoutChanged` honours `[OSD] kbdLayoutChangedEnabled` in plasmashellrc; the whole OSD honours `[OSD] Enabled`.
- `screenBrightnessChanged`: stores per-display info; with one screen and the id equals the primary screen: progress with no label; one display entry: progress with the label; several displays: a TEXT OSD listing "label: N%" per display sorted by priority (TODO upstream for per-screen OSDs).
- Timeout: reads QML property `timeout` once at init = 1800 ms (OsdItem default). Single-shot QTimer restarts on each call; on expiry `hide()` sets visible=false, osdValue=0, clears brightness map.
- Fade: if the root has `animateOpacity` it does the opacity trick (current Osd.qml has no such property, so it just sets visible=true).
- Which screen / placement: the C++ does NOT choose a screen. The window is a Wayland surface with plasma-shell role `onscreendisplay`; KWin places it (`Placement::placeOnScreenDisplay`: horizontally centred, vertical centre at 2/3 of the screen height, on the output KWin picks for new windows, normally the active/cursor output). Verified in kwin v6.8.3 `src/placement.cpp`.
- Window type/layer: NOT layer-shell. `OsdWindow` is a `PlasmaQuick::PlasmaWindow` (libplasma, LGPL-2.0-or-later, SPDX in plasmawindow.cpp) which draws the theme's `dialogs/background` SVG (KSvg) behind `mainItem`; `PlasmaShellWaylandIntegration` sets `org_kde_plasma_surface::role_onscreendisplay`, `setTakesFocus(false)`; flags `WindowDoesNotAcceptFocus` and `WindowTransparentForInput`.
- KWin does not restrict the `org_kde_plasma_shell` global: the restricted list in kwin `wayland_server.cpp` is plasma_window_management, fake_input, screencast, activation_feedback, lockscreen overlay, security_context, data_control (and only enforced for sandboxed clients). So a non-plasmashell, non-sandboxed process can create the OSD role. (kscreen's display OSD already works as its own process; not re-verified from source here.)
- Dependencies of osd.cpp: Qt Core/DBus/Qml/Quick/Gui, KF6 Config (KConfigWatcher, KSharedConfig), KF6 I18n (+I18nQml `KLocalizedQmlContext`), KF6 KRuntimePlatform (a KF6 CoreAddons/ `KRuntimePlatform` in plasma-workspace libkworkspace? Header included as `<KRuntimePlatform>`; it is only used for the "phone" check and can be dropped), `PlasmaQuick::globalEngine()` (libplasmaquick, present in installed headers), and plasmashell-internal `ShellCorona` + `ScreenPool` + `debug.h`.
- The ShellCorona dependency is tiny: exactly one use, `m_corona->numScreens() == 1 && ... screenPool()->primaryScreen()->name() == displayId` (osd.cpp line 58), plus the logging category from debug.h and QObject parent. Replaceable by `QGuiApplication::screens().size()` and `QGuiApplication::primaryScreen()->name()`.

Can a non-plasmashell process provide the QML imports? Osd.qml imports only `QtQuick`, `org.kde.kirigami`, and the osd module itself; OsdItem imports `QtQuick.Layouts`, `org.kde.plasma.components`, `org.kde.plasma.extras`, `org.kde.kirigami`. All are installed, ordinary QML modules, used by many non-shell apps. No Plasma corona is needed (the old `PlasmaCore.Dialog` approach needed one; the new `PlasmaWindow` does not). The only requirement is `i18nc` in QML: provide it with `KLocalizedQmlContext` (KF6::I18nQml) as osd.cpp does. Kirigami/Plasma theming needs the normal session environment (`QT_QPA_PLATFORMTHEME=kde`, plasma-integration). Not yet tested at runtime (guess: works; see test plan).

## 2. Licences

- plasma-workspace OSD C++ and QML: GPL-2.0-or-later (SPDX in each file header, quoted above).
- libplasma `PlasmaWindow`/`PlasmaShellWaylandIntegration`: LGPL-2.0-or-later. KF6 libs: mostly LGPL-2.1+ (I18n, Config, Kirigami LGPL-2.0+). Qt: LGPL-3 / GPL.
- pacman's "LGPL-2.0-or-later" tag for plasma-workspace is a coarse package label; the per-file SPDX is authoritative (GPL-2.0-or-later for these files).
- normandy-shell is Apache-2.0. Apache-2.0 is one-way compatible with GPL-3 for combined works, but GPL-2.0-only is not; "or-later" files can be taken under GPL-3. Anyway, the Apache-licensed repo must not contain GPL source files, or the repo's distribution would be affected for those files.

## 3. Options evaluated

### (a) Copy verbatim into our repo
Our repo would then contain GPL-2+ files. Allowed only as a clearly separate GPL-licensed subdirectory with intact headers and a LICENSES/ entry, and any binary built from it is GPL (a combined work with Apache parts must be distributed under GPL terms). Contradicts the repo's Apache-2.0 position. Rejected (owner already decided not to ship it in the repo).

### (b) A tiny host of our own code that loads the INSTALLED osd QML module
- We write ~150-250 lines of C++/Qt6 ourselves (own D-Bus object, own timer, own icon logic). We copy NO GPL text; the GPL QML module stays at `/usr/lib/qt6/qml/...` installed by Arch's plasma-workspace package.
- Legally: the module is dynamically loaded at runtime by URI, like any QML import; our code is a separate work that merely uses its public QML interface (properties timeout, osdValue, osdMaxValue, osdAdditionalText, icon, showingProgress, visible). This is the normal "use an installed GPL component" situation; our repo stays Apache. Caveat (not legal advice): the module's properties are an internal, non-versioned contract (`254.0` import version) that can change between plasma-workspace releases, so the host should check `QQmlComponent::status()` and degrade gracefully. Behaviour/strings are re-derived from the observable D-Bus behaviour and our own wording, not pasted, to avoid copying GPL expression (the icon-name tables and thresholds are functional facts; the exact i18n strings we should write ourselves).
- Technically: fine, as analysed in 1.3. If plasmashell is removed from the system (package uninstalled) the module goes with plasma-workspace; if the package stays installed but the process is retired, the module remains. Must keep plasma-workspace (or at least this module) installed; otherwise fall back to (c).
- Visual result: identical to today (Plasma theme dialog background, Kirigami icon + heading + progress bar). It does not follow ME-Citadel LnF (neither does the current one).
- Size: S/M. Needs deps: Qt6 Quick/Qml/DBus, KF6 I18nQml (LGPL). Does NOT need PlasmaQuick at compile time (it only needs it at runtime via the module).

### (c) Reimplement in our Rust HUD style from the start
Own layer-shell or custom window, own style (ME). Biggest value long term (we can match the Mass Effect look) but L: new window code, animation, theme, plus the same D-Bus interface. Visual change: totally different look; no Plasma theme integration. Best done as a second step after (b) or (e) works, reusing the same D-Bus handler.

### (d) Keep plasmashell's OSD, only the OSD
Impossible: the OSD is created inside the plasmashell process (`Osd` owned by ShellCorona, uses `PlasmaQuick::globalEngine()`), and the name `org.kde.plasmashell` is owned by that process. Cannot run it alone without the rest of the shell. (The relevant QML plugin is reusable, which is option (b)/(e).)

### (e) Verbatim copy, local-only (owner's new decision, 2026-11-22)
Owner permits copying plasmashell's OSD code verbatim as a TEMPORARY replacement, NOT shipped in the repo: kept in an untracked folder (proposed `scratch/plasma-borrowed/osd/`), never git-added, GPL headers intact, built and installed locally only.

Licence view: copying and building GPL code for personal local use, with no distribution, is permitted by the GPL (the obligations arise on conveying). Conditions to keep it so: never `git add` it, never push or publish the binary, keep headers. NOTE: `scratch/` is untracked now; the project memory says never `git add scratch/` (game art), which already covers this. Safer: add `scratch/plasma-borrowed/` to `.git/info/exclude` (local, not tracked) so `git add .` cannot pick it up. If a built binary is ever shared or packaged, GPL source obligations return. (Not legal advice.)

Which files to copy (from tag v6.8.3, `shell/`):
1. `osd.h`, `osd.cpp` (patched, see below).
2. `osdwindow.h`, `osdwindow.cpp`, `qml/Osd.qml`, `qml/OsdItem.qml`: only needed if we build our OWN `plasmashell_osd` module. They are NOT needed for a first working copy because the same module is already installed and `osd.cpp` loads it by URI. Copy them only if we want to edit the look (the "edit later" goal): then we must build and install our own QML module under a different URI (e.g. `io.github.terminus_star.normandy.osd`) to avoid shadowing the system one, and change one string in `Osd::init()`.
3. A D-Bus XML: none exists upstream for this interface (it is Qt-slot introspected), so nothing to copy; for a client-side doc we write our own.
4. CMake snippet: re-derive from `shell/CMakeLists.txt` lines 75-106 (the `ecm_add_qml_module` block), our own wording.

What must be cut or replaced to build standalone:
- `#include "shellcorona.h"`, `"screenpool.h"`, `"debug.h"`: remove. Replace `ShellCorona *corona` ctor parameter and member (`m_corona`) with nothing; parent = `QObject *parent`.
- The single use in `screenBrightnessChanged` (line 58): `m_corona->numScreens()` becomes `QGuiApplication::screens().size()` (approximation: Plasma's corona counts non-redundant screens; can differ with mirrored outputs) and `m_corona->screenPool()->primaryScreen()->name()` becomes `QGuiApplication::primaryScreen()->name()`.
- `qCWarning(PLASMASHELL)`: define a local `Q_LOGGING_CATEGORY` or use `qWarning()`.
- `KRuntimePlatform::runtimePlatform().contains("phone")`: can stay if the header is available from an installed lib, otherwise drop (we are desktop); the include comes from plasma-workspace/kworkspace-like libs; check `/usr/include` before relying on it (not checked yet, guess: part of KF6::Config or `libplasmaquick`; if absent, delete the 4-line branch).
- `PlasmaQuick::globalEngine()`: public API of libplasmaquick (confirmed in `/usr/include/PlasmaQuick/plasmaquick/plasmaquick.h`), usable as is, or use our own `QQmlEngine`.
- The ctor takes a `KSharedConfig::Ptr config` from plasmashell (the plasmashellrc); in standalone use `KSharedConfig::openConfig("plasmashellrc")` so `[OSD] Enabled/kbdLayoutChangedEnabled` keep working.
- The `registerObject` is in `Osd`, but the bus name `org.kde.plasmashell` is registered elsewhere (by plasmashell's main/ShellCorona); the new main() must `registerService("org.kde.plasmashell")` itself. `Q_CLASSINFO("D-Bus Interface", "org.kde.osdService")` stays. `main()` is new: our own code, QGuiApplication + KLocalizedQmlContext set on the engine's root context.
- i18n: `i18nc` in C++ needs the translation domain `plasmashell`; `KLocalizedString::setApplicationDomain("plasmashell")` to reuse installed translations.

Build: CMake project in `scratch/plasma-borrowed/osd/`: `find_package(ECM)`, `Qt6 Core Gui DBus Qml Quick`, `KF6 Config I18n I18nQml`, `PlasmaQuick` (only if using globalEngine; else drop), `Wayland` + `plasma-shell.xml` (only if we copy osdwindow and build our own module). Requires dev packages that are likely present (headers exist for PlasmaQuick and KI18n); `extra-cmake-modules`, `plasma-wayland-protocols` (for plasma-shell.xml) only needed for the own-module variant (check with pacman before; not installed or checked now).

Patch volume: osd.cpp ~10 lines changed, osd.h ~5 lines; trivial. QML unchanged for first version.

Compare (e) vs (b):
| | (b) own host, loads installed QML | (e) verbatim copy, local only |
|---|---|---|
| Lines we write | ~200 (own C++) | ~15 patched + new main() ~40 |
| Fidelity to upstream behaviour | re-derived, may miss edge cases (multi-display text, overloads) | exact |
| Can live in the repo | yes (Apache, our code) | NO, local only |
| Reproducible for others | yes | no (each person must fetch/copy) |
| Edit later (Mass Effect look) | edit our QML/own module freely | must copy QML too, GPL files edited locally only; any look we want to keep must be rewritten anyway for the repo |
| Risk | internal module contract may change per release | same module contract unless we copy QML |
| Time to working | M | S |

Recommendation: do (e) FIRST only as a quick local bridge if the owner wants plasmashell gone quickly (hours), but plan (b) as the real, committed component, because (e) cannot be in the repo and all its value (the behaviour table) can be re-implemented in ~200 lines. In practice (b) is nearly as fast as (e), since both need a new main(), a service registration, and the same patches, so I recommend (b) with the upstream code as a reference to read (not paste). Then (c) in Rust/ME style as a later visual rewrite, reusing the same D-Bus handler. Choose (e) only if exact upstream behaviour (esp. screenBrightnessChanged logic) matters on day one.

## 4. Takeover mechanics

- Callers (checked via `strings -a` and `strings -el` on installed binaries, plus upstream source for the key ones): audioshortcutsservice (kded: volumeChanged, microphoneVolumeChanged, showText), libplasma-volume-declarative (volume, mic, mediaPlayer, brightness, keyboard brightness, kbdLayout, virtualDesktop, showText), libpowerdevilcore (screenBrightnessChanged, brightnessChanged, keyboardBrightnessChanged), powerdevil_powerprofileaction (powerProfileChanged), plasma_engine_powermanagement and libbatterymonitorplugin (powerManagementInhibitedChanged, powerProfileChanged), kwin plugins TouchpadShortcutsPlugin (touchpadEnabledChanged), nightlight (showText), libkwin (kbdLayoutChanged; also input method virtual keyboard), geotimezoned (showText), applets/notifications globalshortcuts (showText), kmix, kscreenlocker greeter (osdService on lockscreen).
- Which bus name: every caller I checked in source (powerdevil `powerdevilscreenbrightnessagent.cpp`, geotimezoned) calls `createMethodCall("org.kde.plasmashell", "/org/kde/osdService", "org.kde.osdService", ...)`. i.e. service name is `org.kde.plasmashell`, path `/org/kde/osdService`, interface `org.kde.osdService`. The binary strings show both `org.kde.plasmashell` and `org.kde.osdService` in every caller, consistent with this. No caller strings showed the bare name `org.kde.osdService` used as a bus name (strings alone cannot prove this; the source search is stronger evidence). So: we must own `org.kde.plasmashell` (plasmashell is gone, yes we can), and export the object at `/org/kde/osdService`. Registering an extra `org.kde.osdService` well-known name as well costs nothing and covers any caller that uses it as the bus name (harmless safety net; optional).
- Other things callers expect at `org.kde.plasmashell` (NOT OSD, would silently fail or error once plasmashell is gone): object `/PlasmaShell`, interface `org.kde.PlasmaShell` (methods: toggleActivityManager, activateLauncherMenu, evaluateScript, color, toggleDashboard, showInteractiveConsole, ...): used by KWin screen-edge actions (`screenedge.cpp`: toggleActivityManager, activateLauncherMenu), plasma-desktop pager, activity switcher, wallpaper KCM, colors KCM (accent colour `color`), spectacle (PlasmaVersion), plasma-desktop runner, KWin kcm. And `org.kde.PlasmaShell.StrutManager` (latte), `org.kde.plasmashell.accentColor` (separate name, owned by a kded-like service, not by plasmashell proper). A drop-in OSD host does NOT need to implement these; calls to missing methods return `UnknownMethod`/`UnknownObject` errors, which are ignored by async fire-and-forget callers. The `normandy-shell` panel and launcher already stand in for the launcher/activity actions where wanted; a stub `/PlasmaShell` implementing `activateLauncherMenu` (to forward to our launcher) is a cheap optional extra.
- Bus activation trap: `plasma-plasmashell.service` is `Type=dbus`, `BusName=org.kde.plasmashell` (installed `/usr/lib/systemd/user/plasma-plasmashell.service`), `Restart=on-failure`, `WantedBy=plasma-core.target`. There is NO D-Bus activation `.service` file for the name in `/usr/share/dbus-1` or `/etc/dbus-1` (grep empty), so a caller will not auto-start plasmashell through the bus. But systemd's Type=dbus unit would fail/restart if our process takes the name and plasmashell is also started: the plasmashell unit must be masked/disabled (owner's step when retiring) or our host started first and plasmashell launched with `--replace`-like behaviour (not available; it would just fail to register the name). Our host should run as its own user unit with `BusName=org.kde.plasmashell` (`Type=dbus`) or start after that; and request the name WITHOUT replacing (`DBUS_NAME_FLAG_DO_NOT_QUEUE`) so it fails loudly if plasmashell still owns it, instead of stealing.
- Services that wait for plasmashell: `plasma-core.target` ordering and `plasma-workspace` startup sound code reference `org.kde.plasmashell.desktop`; they are outside this scope; owner to review when removing plasmashell (separate research).
- Testing without retiring plasmashell (owner's call, I did none of this):
  1. Cheapest and safe: run our host on a PRIVATE bus: `dbus-run-session` + a fake caller (`busctl --user` pointed at it via `DBUS_SESSION_BUS_ADDRESS`), with our host requesting `org.kde.plasmashell` on that private bus (the real bus untouched). The OSD window still appears on the real Wayland compositor if `WAYLAND_DISPLAY` is passed, so visual test is possible with plasmashell still running. Needs a GUI run: the owner decides.
  2. Nested session: `kwin_wayland --x11-display`/nested `kwin_wayland` window plus a private bus, run our host and `kdeinit`-free apps. Heavier.
  3. Real test: temporarily stop `plasma-plasmashell.service` (owner's decision; the desktop disappears until restart), start the host, press volume keys.
  Do not use `plasmashell evaluateScript` for any of this.
  Cheap non-GUI check: unit-test the D-Bus layer by pointing the host at the private bus with `QT_QPA_PLATFORM=offscreen` (window is not shown on a real compositor; the QML module still loads; verifies object export, name, overload dispatch, timer). Offscreen has no plasma-shell role, but `PlasmaShellWaylandIntegration` should degrade (guess; to verify).

## 5. Plan

Preferred plan = (b), with (e) listed as a local bridge.

Steps (S/M/L):
1. S: Decide option and location (owner). Add a design note.
2. S: Spike (b) in `scratch/` or `menu/`-style new folder `osd/` with CMake: load `QQmlComponent(engine, "org.kde.plasma.workspace.osd", "Osd")`, set properties by hand, show it, no D-Bus. Confirms the module works outside plasmashell (the main unknown). Needs a GUI run (owner approval).
3. M: Add the D-Bus object (`org.kde.osdService` at `/org/kde/osdService`, slots as in 1.3, signals `osdProgress`/`osdText`), own icon/text logic, timer 1800 ms (read from the QML property `timeout`), `hide()`. Register service `org.kde.plasmashell` (no replace).
4. S: Config: read `plasmashellrc [OSD] Enabled` and `kbdLayoutChangedEnabled`.
5. M: Tests: (i) private-bus unit test with `QT_QPA_PLATFORM=offscreen` calling each method with `busctl --user call`, asserting property changes; (ii) manual visual test on the real session with the private bus + WAYLAND_DISPLAY; (iii) real-bus test after retiring plasmashell: volume keys, brightness keys, kbd layout switch, power profile, touchpad toggle, night light.
6. S: systemd user unit `normandy-osd.service` (`Type=dbus`, `BusName=org.kde.plasmashell`, `PartOf=graphical-session.target`, `Restart=on-failure`), ordering vs `plasma-plasmashell.service`; the process dies with the session (unit) and the host exits on SIGTERM; owner masks plasma-plasmashell.service.
7. L (later): replace the QML look with our own ME-style QML/Rust window; keep the D-Bus handler.

(e) variant, if chosen instead of steps 2-3: copy step = run once, by the owner, from the project dir:
`gh api -H "Accept: application/vnd.github.raw" "repos/KDE/plasma-workspace/contents/shell/osd.cpp?ref=v6.8.3" > scratch/plasma-borrowed/osd/osd.cpp` (same for osd.h, and optionally osdwindow.*, qml/Osd.qml, qml/OsdItem.qml); the local copies already exist in `scratch/osd-research/` (osd.cpp, osd.h, osdwindow.cpp/.h, Osd.qml, OsdItem.qml) and could simply be copied with `cp` (note: never `git add scratch/`). Then patch as in 3(e), write `main.cpp` + `CMakeLists.txt`, `cmake -S . -B build`, run on the private bus first. Exclude with `echo 'scratch/plasma-borrowed/' >> .git/info/exclude`.

Files: new `osd/CMakeLists.txt`, `osd/src/main.cpp`, `osd/src/osdservice.{h,cpp}`, `osd/README.md`, `systemd/normandy-osd.service`, tests script `scripts/test-osd-private-bus.sh`, a `docs/learning-notes.md` entry.

Dependencies and licences:
- Qt6 Core/Gui/DBus/Qml/Quick: LGPL-3.0 (already used).
- KF6 I18n + I18nQml (KLocalizedQmlContext), KF6 Config: LGPL-2.0-or-later / 2.1+. Already on system; asking approval before adding to CMake (rule: ask per dependency).
- Runtime only (not linked): the installed QML module `org.kde.plasma.workspace.osd` (GPL-2.0-or-later, from plasma-workspace), Kirigami (LGPL-2.0-or-later), libplasma Plasma components/PlasmaQuick (LGPL-2.0-or-later).
- Optional: LayerShellQt (LGPL-2.1+) only for option (c).
- (e) additionally: GPL-2.0-or-later source files kept local; PlasmaQuick for `globalEngine()`, `plasma-wayland-protocols` (LGPL-2.1-or-later, protocol XML), if building our own module.

## 6. Open decisions for the owner

1. Option: (b) own host loading the installed QML module (recommended), or (e) local verbatim copy as a fast bridge, then (b)/(c). 
2. Is it acceptable that the OSD keeps depending on the installed `plasma-workspace` package (QML module) until the (c) rewrite? If plasma-workspace will be uninstalled entirely, we must go (c) or (e)-with-own-module.
3. Registering an extra stub `/PlasmaShell` (e.g. `activateLauncherMenu` forwarding to our launcher, `toggleActivityManager` no-op) so KWin screen-edge actions do not error: yes/no?
4. Name policy: also own `org.kde.osdService` as a second bus name: yes/no (harmless).
5. Test method: private bus with the real Wayland display (plasmashell still running), nested session, or temporarily stopping plasma-plasmashell.service.
6. Multi-display brightness: keep upstream's text list behaviour, or show one OSD per output later.
7. Packaging: user systemd unit `Type=dbus`, mask plasma-plasmashell.service when ready.
8. Approval of KF6 I18nQml dependency (LGPL) for `i18nc` in QML.

## 7. Unverified / uncertain
- Running the module outside plasmashell is analysed from source, not executed.
- `KRuntimePlatform` header origin not checked.
- Whether `PlasmaShellWaylandIntegration` degrades cleanly under `QT_QPA_PLATFORM=offscreen` is a guess.
- The earlier version of the OSD (Plasma <= 6.7) used LnF packages; 6.8.3 does not, per the source read.
- Legal statements are my reading, not legal advice.

## 8. Created by this research
`scratch/osd-research/` (untrusted downloads: osd.cpp, osd.h, osdwindow.*, Osd.qml, OsdItem.qml, plasmawindow.*, shell-CMakeLists.txt, kwin-placement.cpp, kwin-wayland_server.cpp, osd.cpp.b64). Safe to delete when done: `rm -r "scratch/osd-research"` (run from the project dir; irreversible).
