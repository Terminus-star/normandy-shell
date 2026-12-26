# Audit: are the parts replaceable? (2026-11-22)

Read-only audit against the principle in `docs/roadmap.md` ("Principle: replaceable parts"): every part usable on its
own by other tools and frontends; backend and frontend separate with documented interfaces; standards first; no
hardcoding; open data formats in XDG locations; standalone and also hostable in `normandy-host`; clean degradation when
a peer is absent.

How to read this file:
- Every citation is `file:line` as seen when this audit ran. Line numbers drift; the symbol names are stable.
- Fix lines start with a tag `- [P#][S|M|L] ID: ...` (P1 = blocks reuse or user-specific, P2 = config/documentation gap,
  P3 = nicety; S/M/L = size). The tags can be counted with `grep -c '^- \[P1\]'`.
- "Legitimate constant" = art geometry tied to an asset, a protocol or spec value, or a value copied from KDE/Plasma on
  purpose. "Real hardcoding" = a user-specific value or one that should be config / discovery.
- `notify/` is being edited by another agent right now (step S2). Its section describes the state at the time of the
  audit (the `notify/src` folder's last change was 22 Nov 16:37); expect line numbers there to be stale first.
- Nothing was run or started; the audit is source reading and `grep` only. See "Unverified" at the end.

## 0. The big picture (read this first)

1. **No interface is stored as a file.** There is not one D-Bus introspection XML in the repo (the only `.xml` is the
   plasmoid's KConfigXT `plasmoid/io.github.terminus_star.normandy.launcher/contents/config/main.xml`). Interfaces live as inline XML
   strings in Rust (`panel/src/lib.rs:262`, `:291`; `src/lib.rs:2445`; `tab-indicator/src/lib.rs:1010-1021`;
   `launcher/src/lib.rs:280-285`; `notify/src/control.rs:20-27`; `notify/src/server.rs:39`), as `Q_CLASSINFO` in C++
   (`menu/src/main.cpp:63`, `menu/src/tasks.h:28`), and as prose tables. The best-documented one is
   `menu/README.md` (tables of every member). The service and object names are repeated as string constants in many
   places (see section 15).
2. **The shell cannot be installed anywhere but this checkout.** Four systemd units, seven `.desktop` files, one D-Bus
   activation file and one install script carry `~/Projects/normandy-shell/...`. Three programs find their
   assets / KWin script through `env!("CARGO_MANIFEST_DIR")` baked in at compile time. There is no `install` step for
   any part (the menu's CMake file says installing is manual, `menu/CMakeLists.txt:24`; `packaging/` holds only the
   Kwi terminal fork).
3. **Window data is a hub with three hardcoded sinks.** `tab-indicator/kwin-script/watch.js:19-33` pushes the window
   report to the tab bar, the HUD and the panel by name. No other program can subscribe, and the HUD and panel get
   window data only while a KWin script (loaded by the tab bar) runs.
4. **`normandy-host`, `normandy` (control) and systemd know exactly three parts** (HUD, panel, tab bar). The launcher,
   desktop layer, notify and menu are not hostable and not supervised.
5. **Good news**, so the fixes are not all red: the task service (`io.github.terminus_star.NormandyTasks`) and the menu service have
   a real, documented, client/server split with graceful degradation; the tray host follows the freedesktop / KDE SNI
   standard; notify implements `org.freedesktop.Notifications` and `org.kde.NotificationManager` (standards first);
   the launcher discovers Plasma panel ids at run time (359 / 421 / 473 / 515 appear only in tests and comments);
   the desktop layer uses the freedesktop thumbnail spec and `XDG_*` directories; every module guards itself with one
   D-Bus name and quits cleanly when it is taken.

## 1. HUD (`src/`, crate `normandy-hud`, program `normandy-hud`)

### 1.1 What it is and its interface today
- Library (`HudModule`, `src/lib.rs`) plus a thin program (`src/main.rs`); also linked into `normandy-host`.
- **D-Bus / GApplication** (documented only in code comments and `README.md` prose):
  - app id and bus name `io.github.terminus_star.NormandyHud` (`src/main.rs:14`); guard name `io.github.terminus_star.NormandyHudService`
    (`src/lib.rs:36`); the host takes the HUD's app id (`host/src/main.rs:24`).
  - GApplication actions `popup-sddm`, `popup-kde`, `mpv-state` (`src/lib.rs:1737`, comments `:2063-2076`), `module`
    (`src/modules.rs:7`, only module name `shell`, `src/modules.rs:13`), and `panel-toggle` (host only, `host/src/main.rs:7`).
  - Object `/io/github/terminus_star/NormandyHud/Windows`, interface `io.github.terminus_star.NormandyHud.Windows`, method
    `UpdateWindows(s payload)` (inline XML `src/lib.rs:2441-2445`). The payload is the RS/US-separated report described
    only in `common/src/kwin_report.rs:1-4` and `watch.js`.
- **Consumes**: MPRIS (`org.mpris.MediaPlayer2.*`, standard), MPRIS-PRIME's own `org.mpris_prime.Dev` interface and bus
  prefix (`src/media.rs:33-35`), KGlobalAccel media-key signals (`src/mediakeys.rs:42`), KWin windows runner / Scripting
  (`src/compositor.rs:32-34`, `:218-235`) or Hyprland's socket (`src/compositor.rs:14`), PipeWire through the `wpctl` and
  `pactl` programs (`common/src/audio.rs:1-8`, `:149`), `smartctl` (`src/lib.rs:1628`), `/proc`, `/sys`, statvfs.
- **Files**: `~/.config/normandy-shell/popup.conf` (style, `clock_seconds`, slide tuning; `src/lib.rs:216-297`,
  `src/popup.rs:103-107`), `.../modules` (one name per line, `src/modules.rs:47`), `.../storage-logos.txt`
  (`label=index` lines, `src/lib.rs:1405-1440`), `.../media-keys-owned` marker (`src/mediakeys.rs:64`, `:320`),
  `$XDG_DATA_HOME/normandy-shell/me1-art/` (private art, `src/lib.rs:357`, `common/src/hud_art.rs:74`), art written to
  `$XDG_RUNTIME_DIR/normandy-hud-art` (`src/media.rs:608`). None has a format document; the formats are in code comments.
  `assets/mpv/normandy-shell.lua` is the mpv-side producer of `mpv-state` (README).

### 1.2 Hardcoded values
| What | Where | Verdict |
|---|---|---|
| `DRIVE_ORDER = ["root","OS","PortableSSD","Transcend"]` | `src/lib.rs:69` (used `:854`) | **Real hardcoding, user-specific drive names**. The comment itself says "personal preference". Config. |
| `MAX_DRIVES = 4`, `DRIVE_BUTTON_X` | `src/lib.rs:64`, `:82` | Art geometry (button slots in the background art). Legit; the count could follow the art. |
| `IGNORED_FSTYPES`, `IGNORED_MOUNTS` | `src/lib.rs:1195`, `:1203` | Policy list; P3 config (`/boot`, `/efi` are Linux-wide). |
| `SMART_POLL` 60 s, `SMART_RETRY` 600 s, `SMART_MODES`, `SENSOR_RESCAN_TICKS`, `TEMP_BAR_MIN_C/MAX_C` | `src/lib.rs:566`, `:590-597`, `:4289-4290` | Timings / limits; P3 config. `SMART_MODES` are smartctl `-d` types (protocol values), legit. |
| `ASSET_DIR` = `CARGO_MANIFEST_DIR/assets` | `src/lib.rs:37` | **Real hardcoding** (compile-time checkout path). See X-2. |
| `BAR_HEIGHT`, `CPU_PANEL_*`, `NET_*`, `MEDIA_*` (rects, text px, `MEDIA_PANEL_W/H` 300x130) | `src/lib.rs:56-182` | Art geometry tied to the PNGs. Legit. |
| `COLOR_BAR/FONT/ROUND/DARK/DOWNLOAD`, `MEDIA_VOLUME_FILL_*`, `MEDIA_ICON_*` | `src/lib.rs:167-172`, `:480-487` | Palette. Repeated in tab bar, notify, panel: one preset (X-6). `grep -c` finds 12 colour literals in `src/lib.rs`, 29 in `src/style_me1.rs`, 2 in `src/media.rs`. |
| `FPS 30`, `SDDM_EASE`, `KDE_SLIDE_OMEGA 30`, `KDE_FADE_OMEGA` | `src/popup.rs:19-45` | Values taken from the game / KWin source, documented. Legit. (`popup.conf` already scales them.) |
| `HOLD_SECS 1.0`, `PAUSE_WINDOW_SECS 1.5`, `EARLY_DROP_SECS 0.3`, `MPRIS_CALL_TIMEOUT 2000 ms`, `RAISE_SETTLE_MS 150` | `src/popup.rs:46-130`, `src/media.rs:40-42` | Timings; `hold` is already in popup.conf, the rest P3. |
| Browser name lists (`firefox floorp chrom brave vivaldi opera edge librewolf zen`) | `src/media.rs:760-775` | Heuristic list for "is this a browser"; P2 data table (config override). |
| MPRIS-PRIME bus prefix and `Dev` interface | `src/media.rs:33-35` | Names of the owner's own sibling project. Needs a documented contract; degrade is unverified. |
| `ACTION_NAMES` | `src/lib.rs:1737` | Our interface names (see doc gap). |
| `LEGACY_CONFIG_DIRS` (`sys-ally`, `mass-effect-hud`) | `src/lib.rs:1355` | Migration code, owner-specific history; P3 (drop after migration window). |
| `/proc`, `/sys`, `/proc/diskstats` | `src/lib.rs` (many) | Kernel interfaces. Legit. |

### 1.3 Couplings
- **Needs the tab bar's KWin script** for window data (fullscreen outputs, minimize target): README says that without the
  tab bar "mpv's own report decides alone" (graceful, per README; not run here).
- Panel module inside the HUD (`src/modules.rs`: the only module is the panel); standalone panel is the same code.
- Needs `wpctl`, `pactl` (README line 43), `smartctl` (optional, SMART temperature; permission needs the udev rule in
  `scripts/`). `smartctl` absent: unverified.
- KDE-only parts: KGlobalAccel media keys, KWin runner raise. Hyprland backend exists, "has not been run" (README).
- Anything only reachable through our UI: the drive-logo choice (click the logo, `storage-logos.txt`), the HUD style
  switch (click the CPU logo, writes `popup.conf`). Both are also plain files, fine.

### 1.4 Standalone-ness
Own binary, own unit (`systemd/normandy-hud.service`), hostable in `normandy-host`. A third party cannot use any HUD
backend: sensors, storage, network and media state are library internals (`src/lib.rs`, `src/media.rs`) with no D-Bus
or library API intended for reuse; the media model is the only part worth exposing.

### 1.5 Fixes
- [P1][S] HUD-1: move `DRIVE_ORDER` (`src/lib.rs:69`) into a config file (`storage.conf`: `order = root, OS, ...`); default order = encounter order, which the code already falls back to.
- [P2][M] HUD-2: write the HUD's interface doc (actions `popup-sddm`/`popup-kde`/`mpv-state`/`module`, the `Windows` object and its payload, the files and their formats) and keep the `Windows` XML as a file (see X-4).
- [P2][S] HUD-3: browser-name list `src/media.rs:760-775` and `PAUSE_*`/`EARLY_DROP` timings to a small config table with the current values as defaults.
- [P2][S] HUD-4: document the `popup.conf` keys (style, clock_seconds, slow_in, slow_out, hold) in one place; `storage-logos.txt` and `modules` formats likewise.
- [P2][M] HUD-5: make `org.mpris_prime.Dev` optional and documented (what the HUD does when it is absent), or move it behind a small "player plugin" trait.
- [P3][S] HUD-6: `IGNORED_FSTYPES`, `IGNORED_MOUNTS`, SMART poll timings, temperature bar limits to config.
- [P3][M] HUD-7: expose the media model (players, selected, status) on a small documented D-Bus interface so another frontend can reuse it; today only this HUD reads it.
- [P3][S] HUD-8: drop `LEGACY_CONFIG_DIRS` migration (`src/lib.rs:1355-1385`) once the owner has migrated.

## 2. normandy-panel (`panel/`, crate `normandy-panel`, program `normandy-panel`)

### 2.1 Interface today
- Guard name `io.github.terminus_star.NormandyPanelService` (`panel/src/lib.rs:22`), app id `io.github.terminus_star.NormandyPanel`
  (`panel/src/main.rs:12`; action `panel-toggle`).
- Object `/io/github/terminus_star/NormandyPanel/Windows`, interface `io.github.terminus_star.NormandyPanel.Windows`, `UpdateWindows(s)` (inline XML,
  `panel/src/lib.rs:23-24`, `:262`).
- TEST ONLY, behind `NORMANDY_PANEL_TEST_MENUS`: `io.github.terminus_star.NormandyPanel.Test.OpenMenu(s) -> s` (`panel/src/lib.rs:26-31`, `:291`).
- Consumes: normandy-launcher `ToggleFrom` (`panel/src/bar.rs:562-564`), normandy-menu (`common::menu_client`), KWin
  `VirtualDesktopManager` (`panel/src/bar.rs:192-194`), UPower and PowerProfiles (`:428-446`), NetworkManager and BlueZ
  (`panel/src/menus.rs:413-461`), `pactl` (`panel/src/menus.rs:403-513`), `kcmshell6` / `kinfocenter` / `bluedevil-wizard`
  (`panel/src/bar.rs:364-399`), KDE settings files via `common::kde_settings`.
- Files: none of its own. All state comes from KDE config, so there is no panel configuration file to document.

### 2.2 Hardcoded values
| What | Where | Verdict |
|---|---|---|
| Panel layout: height `HEIGHT = 40`, launcher icon `"systems-alliance"`, bell icon, built-in applet list (8 applets), tray order | `panel/src/bar.rs:35`, `:972`, `:984`, `panel/src/menus.rs:40-48` | **Real hardcoding**: which applets, in which order, which icons; no `panel.conf`. |
| Colours `MENU_ORANGE`, `CLOCK_WHITE`, `DATE_BLUE_GREY`, `SELECTED_TEXT`, `TIP_TEXT`, `PAGER_TEXT`, `THEME_INK` | `panel/src/bar.rs:38-53` | Palette (X-6); 28 colour literals in `bar.rs`. |
| Fonts `Biomass_jpn`, `Myriad Pro+DFGGothicP-W5` | `panel/src/bar.rs:44-45` | Game fonts (private asset). Needs fallback / override. |
| `TRAY_ICON 22`, `TRAY_STEP 30` | `panel/src/bar.rs:58-59` | Copied from Plasma 6.8 on purpose (commented). Legit. |
| `TIP_*` sizes, `TIP_DELAY_MS 700` | `panel/src/bar.rs:1081-1088` | Plasma tooltip values (commented). Legit. |
| `UPOWER_*` state numbers | `panel/src/bar.rs:648-651` | Protocol constants. Legit. |
| Launcher bus name/path/interface | `panel/src/bar.rs:562-564` | Peer name hardcoded; graceful (warns once, `:575-583`). |
| `kcmshell6`, `kinfocenter`, `bluedevil-wizard`, `pactl` | `panel/src/bar.rs:364-399`, `panel/src/menus.rs:403`, `:511-513` | KDE-specific program names; config "settings command". |
| `.desktop` `Exec=` abs path | `panel/normandy-panel.desktop:6` | **Real**; see X-1. |
| Comment claims band images come from the installed SDDM theme | `panel/src/bar.rs:2-7`, `:37` | Only comments mention it; no path was found in code. Stale claim or hidden path (unverified). |

### 2.3 Couplings
- Window report (`UpdateWindows`) comes only from the tab bar's KWin script. Without it the "transparent when no
  windows" mode has nothing to react to (degradation unverified).
- Launcher missing: start button does nothing (graceful). normandy-menu missing: no right-click menus, one log line
  (`common/src/menu_client.rs:322-334`, graceful).
- Task manager and tray models exist in `common/` but no code in `panel/src` uses them (grep for `tasks::`, `tray::`,
  `TaskView`, `shared_source` in `panel/src` returned nothing). The panel's tray is still the fixed built-in applets.
- Only reachable through our UI: the right-click menus and the pager are in-process; nothing is exposed.

### 2.4 Standalone-ness
Own binary, own unit, hostable (in the host and in the HUD as module `shell`). A third-party frontend cannot reuse it:
the applet logic (battery text, volume icon choice, network/bluetooth menu state in `panel/src/menus.rs`) is mixed with
drawing.

### 2.5 Fixes
- [P1][M] PNL-1: `panel.conf` (documented defaults): height, which applets in which order, launcher icon, bell, per-applet on/off; read at start, re-read on change.
- [P2][S] PNL-2: fonts `FONT_TITLE` / `FONT_DIALOG` (`panel/src/bar.rs:44-45`) overridable, with a fallback chain ending in the KDE UI font.
- [P2][S] PNL-3: start-button target (launcher name) and settings/pair/pactl commands as config with the current names as defaults.
- [P2][M] PNL-4: split the applet state (what is shown, what the menu offers) from drawing in `bar.rs` / `menus.rs`, so another frontend can reuse it.
- [P2][S] PNL-5: pick the panel's colours from the shared palette preset (X-6), not constants.
- [P3][S] PNL-6: fix or delete the stale SDDM comment `panel/src/bar.rs:2-7`.
- [P3][S] PNL-7: wire the existing task model and tray host into the panel (roadmap step), behind the same config (a gap, not a hardcode).

## 3. Tab bar (`tab-indicator/`, crate `normandy-tabbar`, program `normandy-tabbar`)

### 3.1 Interface today
- Guard name `io.github.terminus_star.NormandyTabbarService`, object `/io/github/terminus_star/NormandyTabbar`, interface `io.github.terminus_star.NormandyTabbar`
  with `UpdateWindows(s)`, `IsVisible() -> b`, signal `VisibilityChanged(b)` (inline XML `tab-indicator/src/lib.rs:36-38`,
  `:1010-1021`; duplicated in `watch.js:19-21`). App id `io.github.terminus_star.NormandyTabbar` (`tab-indicator/src/main.rs:13`).
- The wire format (RS/US-separated records) is described in comments of `watch.js:44-50`, `tab-indicator/src/lib.rs:40-43` and
  `common/src/kwin_report.rs:1-4`: three places.
- Consumes: KWin Scripting (`org.kde.kwin.Scripting`, `tab-indicator/src/lib.rs:1074-1264`) or Hyprland hy3 over its
  socket (`tab-indicator/src/hypr.rs`, `$XDG_RUNTIME_DIR/hypr/...`, `:13`, `:61`).
- Files: none of its own. It writes nothing; the KWin script is loaded from a path.

### 3.2 Hardcoded values
| What | Where | Verdict |
|---|---|---|
| `KWIN_SCRIPT_PATH` = `CARGO_MANIFEST_DIR/kwin-script/watch.js` | `tab-indicator/src/lib.rs:24` | **Real hardcoding** (X-2). |
| `ASSET_DIR` | `tab-indicator/src/main.rs:14` | **Real hardcoding** (X-2). |
| Three consumer names inside `watch.js` | `tab-indicator/kwin-script/watch.js:19-33` | **Real coupling** (X-3). |
| `COLOR_ROUND/DOWNLOAD/DARK/FONT` (copies of the HUD's) | `tab-indicator/src/lib.rs:53-56` | Palette (X-6). |
| `TAB_HEIGHT 16`, `TAB_FONT_SIZE 11`, `TAB_GAP 3`, `FLASH_MS 500`, `CLOCK_WIDEST "12:59 PM"` | `tab-indicator/src/lib.rs:60-73` | Look values; P2 config. `CLOCK_WIDEST` is an English 12 h assumption used to size the clock. |
| Fallback fonts `Noto Sans Arabic`, `Noto Sans CJK JP` (duplicate of `common/src/draw.rs:162-172`) | `tab-indicator/src/lib.rs:876-879` | Duplicated list; P3. |
| `TAB_OVERLAP 0.7`, `SOCKET_TIMEOUT 500 ms` | `tab-indicator/src/hypr.rs:26-31` | Hyprland tuning; P3. |
| `Exec=` / `Icon=` abs paths | `tab-indicator/normandy-tabbar.desktop:5-6` | **Real** (X-1). |

### 3.3 Couplings
Hub for the window report to the HUD and the panel (X-3). KWin-only (script + `org.kde.kwin.*`); the Hyprland path covers
only hy3 tab groups. With KWin absent the program starts but receives no data (unverified).

### 3.4 Standalone-ness
Own binary, own unit, hostable. The backend (the window report) is more valuable than the bar and is not reusable:
only the three named consumers receive it.

### 3.5 Fixes
- [P1][M] TAB-1: load `watch.js` from the installed location (X-2), not the build tree.
- [P1][M] TAB-2: make the window report a documented interface with a broadcast signal (X-3) so the HUD, panel and third parties subscribe themselves.
- [P2][S] TAB-3: tab bar's sizes and colours to config / palette (X-6); size the clock from the real face, not `"12:59 PM"`.
- [P3][S] TAB-4: delete the duplicated fallback-font list and use `draw::fallback_font_for`.

## 4. normandy-host (`host/`, program `normandy-host`)

### 4.1 Interface today
No interface of its own. It owns the HUD's app id `io.github.terminus_star.NormandyHud` (`host/src/main.rs:24`), adds a GApplication action
`panel-toggle` (`:55-60`), and starts exactly three modules (`:43-45`). It asks each module for its own guard name and
tolerates a refusal (`:46-48`, graceful).

### 4.2 Hardcoded
The module list is in code: `HudModule::start`, `PanelModule::start`, `TabBarModule::start` (`host/src/main.rs:43-45`;
`host/Cargo.toml` depends on the three crates by path). `host/normandy-host.desktop:5-6` has absolute paths.

### 4.3 Couplings
Hosts modules by linking their crates. A fourth part (launcher, desktop, notify) cannot be hosted: those crates expose no
common start/stop shape, and the launcher's `main.rs` runs its own `Application`. The HUD can host only `shell`
(`src/modules.rs:13`), a second, different hosting mechanism.

### 4.4 Fixes
- [P1][L] HOST-1: one `Module` trait (`start(app) -> handle`, `on_refused`, `stop`) in `common/`, implemented by every part, and a module list in config; the host and the HUD's `module` action both use it. Today the three modules share the pattern by copy (`panel/src/lib.rs:90-130`, `desktop/src/lib.rs:28-60`).
- [P2][S] HOST-2: document why the host takes the HUD's app id (so `gapplication action io.github.terminus_star.NormandyHud ...` works in both setups) in the interface doc.
- [P2][S] HOST-3: `normandy-host.desktop` / toggle script paths (X-1).

## 5. Control tool (`control/`, program `normandy`)

### 5.1 Interface today
CLI (`normandy status | mode standalone|host|toggle | start|stop|restart`, README "Control command"). Reads `/proc/<pid>/exe`
(`control/src/main.rs:79-86`), `busctl`/`systemctl` (`:100-196`), and finds binaries next to itself (`bin_dir`,
`control/src/main.rs:72-76`: portable, good).

### 5.2 Hardcoded
`Component` enum with binary names, unit names and guard names (`control/src/logic.rs:30-62`); `normandy-standalone.target`
(`logic.rs:~66`). The guard names duplicate the modules' own constants (`panel/src/lib.rs:22`, `src/lib.rs:36`,
`tab-indicator/src/lib.rs:36`): three copies that can drift. `control/normandy-switch.desktop:6` has an absolute path to
`target/release/normandy`.

### 5.3 Couplings / standalone
Knows only the three parts; the launcher, desktop, notify and menu are invisible to `normandy status`. It is its own
program and does not need the others to run (graceful: it reports "none").

### 5.4 Fixes
- [P1][M] CTL-1: describe components as data (one small file per part: binary, unit, guard name, "conflicts with host?") under `$XDG_DATA_DIRS/normandy-shell/components.d/`, and have `normandy` and the host read them (X-5).
- [P2][S] CTL-2: the guard-name constants shared from one place (`common`), not three copies.
- [P3][S] CTL-3: `normandy-switch.desktop` generated from a template (X-1).

## 6. `common/` (crate `normandy-common`)

| Module | What it is | Interface | Notes |
|---|---|---|---|
| `clock` (`common/src/clock.rs`) | One wall-clock-aligned timer per process; resume-from-sleep via logind (`:320-323`), timezone via a monitor on `/etc/localtime` (`:338`) | Rust API only (`ClockTick::shared`, `ClockSubscription`) | `/etc/localtime` is the standard place; fine. In-process, so a third party cannot share the tick (not needed). |
| `tray` (`tray/mod.rs`, `tray/host.rs`) | StatusNotifier **host** (freedesktop/KDE SNI) | Rust API (`Host`, `TrayEvent`, `activate`/`scroll`/`context_menu`) plus the standard bus protocol | Standards first: `org.kde.StatusNotifierWatcher` (`host.rs:36-38`); "no KDE code is used". Not wired into the panel yet. |
| `tasks` (`tasks/*.rs`) | Task model, app matching, grouping, pure "cells" logic, KDE client of `normandy-menu`'s task service | Rust `TaskSource` trait + D-Bus `io.github.terminus_star.NormandyTasks` (documented in `menu/README.md`) | `select_backend` picks by Wayland globals; wlroots and ext-foreign-toplevel backends are **planned, not implemented** (`tasks/mod.rs:386-390`). `print_tasks` / `print_tray` bins are read-only debug tools. |
| `audio` | Volume / mute | Rust API; shells out to `wpctl` and a long-lived `pactl subscribe` (`audio.rs:1-8`, `:149`); `tie_to_parent` kills the child with its parent (`:181`) | No D-Bus API; CLI dependency. |
| `draw` | Cairo helpers, bundled "Slider" font, CSS, fallback fonts | Rust API | `ASSET_DIR` compile-time path (`common/src/draw.rs:15`). Mixed concerns: GTK drawing sits in the same crate as the pure logic libraries (clock/tasks/tray/kde_settings). |
| `hud_art` | Bar/ring fill helpers, `background_path` (private art override, `:73-74`) | Rust API | Game art stays private (documented). |
| `menu_client` | Client of normandy-menu; names at `:33-35`; JSON build; request-id router; warns once when the service is absent (`:322-334`) | Rust API over the documented D-Bus API | The launcher does not use it for the call (see 7). |
| `kde_settings` | Reads `kdeglobals`, `plasma-localerc`, `kcmfonts` (`:3-6`, `:150`), watches them; `parse_kconfig` (also used for notify and desktop) | Rust API | Defaults when files are missing (`font_family: "Noto Sans"`, `:40`). KDE-only; no freedesktop appearance-portal path. |
| `anim` | KDE "animation speed" factor from `kdeglobals` `[KDE] AnimationDurationFactor` | Rust API | Default when unset: unverified. |
| `kwin_report` | Parsers for the window report payload | Rust API | Format only in the file comment. |

### 6.1 Hardcoded
- `ASSET_DIR` (`common/src/draw.rs:15`): real (X-2).
- `appmatch.rs` default XDG dirs (`:160`) are the standard fallback (legit). The `/usr/...` / `/opt/...` strings at
  `appmatch.rs:181-186` and `tray/mod.rs:476` are test fixtures.
- `kde_settings` default font `Noto Sans` (`:40`): documented default, legit, but not overridable.
- Fallback fonts `Noto Sans Arabic`, `Noto Sans CJK JP`, `DejaVu Sans` (`common/src/draw.rs:162-172`): legit defaults.
- Colour literals: 9 in `draw.rs` (CSS and helpers).

### 6.2 Couplings / standalone
`common` is a library, so "standalone" means "reusable by another Rust/GTK4 program". It carries a GTK4 + cairo dependency
for everything, even `clock`, `kde_settings`, `tasks::cells` and `kwin_report`, which are pure. A non-GTK or non-Rust
frontend can use only the D-Bus parts (`NormandyTasks`, `NormandyMenu`) and the standards (SNI).

### 6.3 Fixes
- [P1][S] COM-1: drop the compile-time `ASSET_DIR` (X-2).
- [P2][M] COM-2: split `common` into crates by dependency weight: pure (`kde_settings`, `kwin_report`, `tasks::cells`/`appmatch`/`group`, `anim`, `clock` core), GTK/cairo (`draw`, `hud_art`), D-Bus clients (`menu_client`, `tasks::kde`, `tray`). Lets a third party take `tasks` or `tray` without our look.
- [P2][L] COM-3: implement the planned wlroots / ext-foreign-toplevel task backends (`tasks/mod.rs:386-390`) so the task service is not Plasma-internal-only (see MNU-4).
- [P2][S] COM-4: the launcher uses its own copies of the menu service names (`launcher/src/lib.rs:299-301`); use `common::menu_client` constants.
- [P3][M] COM-5: add an `org.freedesktop.appearance` / settings-portal path to `kde_settings` for non-KDE sessions.
- [P3][M] COM-6: a documented D-Bus API for `audio` (or move to the PipeWire / WirePlumber D-Bus-less API) instead of two CLI tools.

## 7. Launcher (`launcher/`, crate `normandy-launcher`, program `normandy-launcher`)

### 7.1 Interface today
- App id `io.github.terminus_star.NormandyLauncher` (`launcher/src/main.rs:17`), guard `io.github.terminus_star.NormandyLauncherService`
  (`launcher/src/lib.rs:470`), object `/io/github/terminus_star/NormandyLauncher/Control` interface
  `io.github.terminus_star.NormandyLauncher.Control` (`launcher/src/lib.rs:264-285`): `Toggle`, `Show`, `Hide`, `ReloadIcons`,
  `ShowFrom(i x, i y, s output)`, `ToggleFrom(...)`, and the **test-only** `OpenMenuForFirstPin` in the same interface.
  `x`,`y` are "kept for compatibility and unused" (`:268-270`). Documented in comments and `plasmoid/.../README.md`; no XML file.
- GApplication action `launcher-toggle` (`launcher/src/main.rs:2`).
- Registers a global shortcut through KGlobalAccel (`launcher/src/lib.rs:303-322`), Meta+Space default.
- Consumes: Plasma data (pins from `plasma-org.kde.plasma.desktop-appletsrc`, `data.rs:679-680`; activity database
  read-only, `data.rs:330`; writes through kactivitymanagerd D-Bus and by rewriting `kactivitymanagerd-statsrc`,
  `menu.rs:832`; `plasmashell.evaluateScript`, `menu.rs:1137`), KRunner runners (`org.kde.krunner1`, `search.rs:32`),
  honouring `krunnerrc` (`search.rs:104-145`), Amalgam Search daemon `ams` (`search.rs:2525`), normandy-menu, FileManager1
  (`menu.rs:857`), login1 / ksmserver / LogoutPrompt (`lib.rs:4121-4156`), KIconLoader signal (`lib.rs:1310`).
- Files: `~/.config/normandy-shell/launcher.conf` (key = value, `#` comments; `width`, `height`, `scale`, `amalgam_mode`...;
  `launcher/src/lib.rs:314-380`), format only in code comments.
- Standard: reads `.desktop` files from `XDG_DATA_DIRS` (`lib.rs:143`, `:4404-4409`), desktop-entry actions, mimeapps.

### 7.2 Hardcoded
| What | Where | Verdict |
|---|---|---|
| `ams` at `~/.local/bin/ams` | `launcher/src/search.rs:2525-2526` | **Real, user-specific** path to a third-party tool. |
| Meta+Space default, shortcut component `normandy-launcher` | `launcher/src/lib.rs:304-309` | Default key; config. User changes in System Settings are kept (`:314-315`). KDE-only mechanism. |
| Appstream dirs `/usr/share/metainfo`, `/usr/share/appdata`, `/var/lib/flatpak/exports/share/metainfo` | `launcher/src/menu.rs:1244` | **Real**: should come from `XDG_DATA_DIRS` plus flatpak exports. |
| Search tunables `MIN_QUERY 2`, `DEBOUNCE_MS 70`, `RUNNER_TIMEOUT_MS 400`, `MAX_PER_RUNNER 20`, `MAX_APPS 12`, AMS timeouts | `launcher/src/search.rs:22-32`, `:1464-1477`, `:1967-1971` | Config gap (P2). |
| Animation timings `OPEN_MS 560`, `CLOSE_MS 400`, `SLIDE_END`, flick constants | `launcher/src/anim.rs:30-39`, `:282-286` | Mostly copied from Kirigami (commented); scaled by the KDE animation factor already. Legit, P3. |
| `UI_SCALE_DEFAULT 0.75`, range | `launcher/src/lib.rs:379-381` | Already config (`scale`). Good example of the target pattern. |
| Colours | `launcher/src/view.rs` (79 literals), `launcher/src/lib.rs` (26) | Palette / theme (X-6). |
| Plasma ids: `org.kde.plasma.favorites.applications`, `org.kde.plasma.kickoff`, taskmanager plugin names | `launcher/src/data.rs:14-16`, `:1022-1036` | Plasma's own identifiers (legit, they are what Plasma wrote). |
| Panel / applet ids 359, 360, 368, 421, 473, 600, ... | `launcher/src/data.rs:1379-1527`, `launcher/src/menu.rs:1507-1792` | **Test fixtures only.** The runtime finds the main panel by scanning appletsrc (`data.rs:966-1050`). Not hardcoded. |
| `NORMANDY_PLUGIN = "io.github.terminus_star.normandy.launcher"` | `launcher/src/data.rs:960` | Our own widget id; legit. |
| `/home/x/...` strings | tests in `data.rs`, `search.rs`, `menu.rs`, `lib.rs:4979-4997` | Test fixtures. |
| `scratch/` paths via `CARGO_MANIFEST_DIR` | `launcher/src/lib.rs:5093...`, `sort.rs:400` | Test-only code (`#[cfg(test)]`). |
| `.desktop` `Exec=` abs path | `launcher/normandy-launcher.desktop:6` | **Real** (X-1). |

### 7.3 Couplings
- **Needs Plasma for its data**: favourites / pin order, "most used" and recent items live in Plasma's files and
  kactivitymanagerd; there is no own pin store. Outside Plasma the launcher shows an empty favourites list (degradation
  unverified; the code reads the files with `unwrap_or_default`).
- normandy-menu absent: no right-click menu, one log line (`launcher/src/lib.rs:3595`, graceful).
- `ams` absent: logs "could not start" (`lib.rs:1737`); graceful as far as read.
- Panel start button and the plasmoid both call `ToggleFrom`; either can be replaced by any D-Bus client.
- Only reachable through our UI: the sort and pin edits (`menu.rs` effects) write Plasma's config; there is no CLI.

### 7.4 Standalone-ness
Own binary, D-Bus activatable (when the service file is installed), no systemd unit, not hostable. The `Control` interface
is usable by any frontend (a third party can toggle it); the search / pin / app list backend is internal.

### 7.5 Fixes
- [P1][S] LCH-1: `ams` path from config (`ams_path`) then `PATH`, never `~/.local/bin/ams` (`search.rs:2525`).
- [P1][L] LCH-2: put pins/favourites behind a trait with an own backend (documented file in `$XDG_DATA_HOME/normandy-shell/`) and Plasma's files as the optional backend, so the launcher works without plasmashell and without writing Plasma's rc files.
- [P2][S] LCH-3: move `OpenMenuForFirstPin` into a separate `...Control.Test` interface, drop the unused `x`/`y` from a new method, and save the XML as a file (X-4).
- [P2][S] LCH-4: document `launcher.conf` (keys, ranges, defaults) in one doc; add `shortcut`, `ams_path`, search tunables.
- [P2][S] LCH-5: appstream directories from `XDG_DATA_DIRS` (`menu.rs:1244`).
- [P2][S] LCH-6: the colour palette from the shared preset (X-6).
- [P3][M] LCH-7: global-shortcut registration as an interface with a KDE implementation and a no-op fallback (compositor-native binding documented).
- [P3][S] LCH-8: power / logout actions (`lib.rs:4121-4156`) selectable (`systemctl`/login1 only, KDE ones optional).

## 8. Desktop layer (`desktop/`, crate `normandy-desktop`, program `normandy-desktop`)

### 8.1 Interface today
Guard name `io.github.terminus_star.NormandyDesktopService` (`desktop/src/lib.rs:21`), app id `io.github.terminus_star.NormandyDesktop`
(`desktop/src/main.rs:31`). CLI: `--folder PATH --state PATH --namespace NAME --whole-input --headless --dir`
(`desktop/src/main.rs:32-51`). No D-Bus interface other than the guard name. Early stage (step D2, `lib.rs:4-6`).
- Files: `~/.config/normandy-shell/desktop-state.conf`, KConfig style, `[Positions][<activity>][<screen>]` with
  percent-encoded names = `col,row` (documented in the header of `desktop/src/store.rs:1-9`; the only data format
  with an in-source format spec). Reads Plasma's files read-only. Thumbnails per the freedesktop thumbnail spec
  (`$XDG_CACHE_HOME/thumbnails`, `desktop/src/thumbs.rs:16-18`, md5 check `:79-80`): a standard, good.
- Folder backend through GIO (`desktop/src/source/gio.rs`), behind the `Source` trait (`desktop/src/model.rs`): the
  source is already a replaceable seam.

### 8.2 Hardcoded
- `--folder` is **required** and the desktop folder is refused "until desktop.conf exists, step D5" (`desktop/src/main.rs:~58-66`):
  a deliberate safety gate, not hardcoding; the config file is the missing piece.
- Font `"Sans"` and 4 colour literals (`desktop/src/surface.rs:551`); grid maths constants in `grid.rs`.
- `DEFAULT_NAMESPACE` (layer-shell namespace) in `surface.rs` (name not read; counts as default).
- No absolute home paths (tests only: `/home/u/Desktop`).

### 8.3 Couplings / standalone
Independent of the other parts. Own binary, no unit, not hostable. Without plasmashell it only needs the compositor.
Icon positions are per-activity (Plasma's concept) but the activity is "none" until D12.

### 8.4 Fixes
- [P1][M] DSK-1: `desktop.conf` (folder, grid, sort, label size, snap) with documented defaults (the folder defaulting to the XDG desktop dir, `desktop_dir()` `main.rs:92-94`) before the safety gate is lifted.
- [P2][S] DSK-2: a documented format file for `desktop-state.conf` in docs, and a unit + `Module` impl (X-5).
- [P2][S] DSK-3: font from `kde_settings` / palette from the shared preset, not `"Sans"` and literals.
- [P3][M] DSK-4: a small control interface (show / hide / reload) like the launcher's, so other frontends can drive it.

## 9. Notifications (`notify/`, crate `normandy-notify`) (IN FLUX: another agent is editing it; this is the state at audit time)

### 9.1 Interface today
- Implements the standards: `org.freedesktop.Notifications` at `/org/freedesktop/Notifications` and
  `org.kde.NotificationManager` (inline XML `notify/src/server.rs:39-?`, names `:16-19`). Our own
  `io.github.terminus_star.NormandyNotify` (`Dump`) and `.Test` objects (`notify/src/control.rs:14-27`, test methods only with
  `NORMANDY_NOTIFY_TEST`, `:18`), errors `io.github.terminus_star.NormandyNotify.Error.*` (`server.rs:399-400`).
- Program: `normandy-notify [--bus-name NAME] [--takeover] [--headless]`; default bus name is the **Test** name, and the
  real `org.freedesktop.Notifications` is refused without `--takeover` (`notify/src/main.rs:22-39`).
- Files: reads `plasmanotifyrc` `[Notifications] PopupTimeout` through the KConfig cascade (`notify/src/lib.rs:19-37`).
  No history file yet (the model is in memory with `STORE_CAP 1000`, `notify/src/model.rs:14-18`), so the roadmap's
  "open history format" is still open.

### 9.2 Hardcoded
- Card geometry `CARD_W/H 300x130` and the rects, copied from the HUD's media widget (`notify/src/card.rs:33-62`, comments
  cite the `MEDIA_*` names): art geometry but **duplicated** from `src/lib.rs`.
- Colour constants `C_*`, `M_*` (`card.rs:66-81`), 12 literals total: copies of the HUD palette (X-6).
- ME1 motion tables (`notify/src/motion.rs:16-49`): art-derived timings. Legit.
- KDE slide springs `motion.rs:171-179`: copied from KWin (commented), duplicates `src/popup.rs:40-45`.
- Title font `Biomass_jpn` else `Slider` (`card.rs:293-296`).
- `"/mnt/PortableSSD/Videos"` in a preview fixture (`notify/src/preview.rs:240`): `preview` is `#[cfg(test)]` (`lib.rs:13-14`), user-specific text in a test only; P3.
- `DEFAULT_POPUP_TIMEOUT_MS 5000`, `URLS_EXTRA_MS 5000` (`spec.rs:292-294`): KDE's defaults, legit.

### 9.3 Couplings / standalone
Clean split: `spec` (pure) / `model` (pure store) / `server` (D-Bus) / `card` and `motion` (pure drawing). It owns a
well-known name, so only one notification server exists (the standard arbitration). No window or panel coupling yet.
Own binary; no unit; not hostable; there is no frontend/backend D-Bus split beyond the standard (a third-party frontend
cannot show our history because there is no history interface).

### 9.4 Fixes
- [P1][M] NTF-1: a documented history/state surface: `io.github.terminus_star.NormandyNotify` methods/signals (list, dismiss, count) and a history file in `$XDG_STATE_HOME` or `$XDG_DATA_HOME`, with the format written down, before a bell UI depends on it.
- [P2][S] NTF-2: keep the interface XML as files (`FDO_XML`, `CONTROL_XML`) and `include_str!` them (X-4).
- [P2][S] NTF-3: share card geometry / palette / spring constants with the HUD through `common` (X-6) instead of copying.
- [P2][M] NTF-4: unit + `Module` impl so the host can run it, and a documented takeover (stop plasmashell's server) procedure.
- [P3][S] NTF-5: neutral fixture text in `preview.rs:240`.

## 10. normandy-menu (`menu/`, C++/Qt6 program `normandy-menu`)

### 10.1 Interface today
- `io.github.terminus_star.NormandyMenu` at `/io/github/terminus_star/NormandyMenu`: `Popup(s id, s items_json, i x, i y, s output)`, `Close(s)`,
  signals `Activated`, `Closed`; JSON item format (kind/id/label/icon/enabled/checked/children). **Fully tabled in
  `menu/README.md`**; names in `menu/src/main.cpp:63`, `:322`, `:331`.
- `io.github.terminus_star.NormandyTasks` at `/io/github/terminus_star/NormandyTasks` (`menu/src/tasks.h:28`, `main.cpp:338-343`): views, `GetTasks`,
  actions, signals; options and row keys **fully documented in `menu/README.md`**.
- Activation files: `io.github.terminus_star.NormandyMenu.service.in`, `io.github.terminus_star.NormandyTasks.service.in` generated into the
  build dir by CMake with `@NORMANDY_MENU_BIN@` (`menu/CMakeLists.txt:21-30`); no `install()` rule (grep for `install`
  finds one comment line).
- Debug env `NORMANDY_MENU_DUMP` (README).

### 10.2 Hardcoded
- `kFocusTimeoutMs = 300` (`main.cpp:312`); the task-model options fixed "as in Plasma 6.8" (README, "Fixed, as in Plasma
  6.8's icon task manager": `hideActivatedLaunchers`, `launchInPlace`, `separateLaunchers`, `groupInline`,
  threshold); icon render size 48 and `$XDG_RUNTIME_DIR/normandy-tasks-icons` (README). No user paths, no colours (the
  look comes from the Qt platform theme / Kvantum: good).
- The menu's activation Exec is the build-dir binary (generated), not a prefix path.

### 10.3 Couplings / standalone
Best-in-class: GTK parts use it only through D-Bus, and degrade with one log line when it is absent. One process owns two
names (menu, tasks); if the tasks name is taken, only the task service is disabled (`main.cpp:338-343`). The task service
depends on `libtaskmanager`, "plasma-workspace's internal library: no ABI promise, rebuild after Plasma updates"
(README), so it is Plasma-only. A third-party frontend can use both services today (documented).

### 10.4 Fixes
- [P1][S] MNU-1: export both interfaces to XML files in the repo (`qdbuscpp2xml` / `qt_generate_dbus_interface`) and check them in as the contract (X-4); generate the Rust constants from them or test they match.
- [P1][S] MNU-2: add `install()` rules (binary, both D-Bus service files with `@CMAKE_INSTALL_FULL_BINDIR@`) so activation does not depend on the build dir.
- [P2][S] MNU-3: `kFocusTimeoutMs` as env/config.
- [P2][M] MNU-4: allow another process to own `io.github.terminus_star.NormandyTasks` (a native wlroots backend, COM-3) and document the "service replacement" contract (the clients already fall back via `select_backend`).
- [P3][S] MNU-5: expose the fixed task-model options as optional `OpenView` keys.

## 11. Plasma panel widget (`plasmoid/`)

### 11.1 Interface today
Plasma applet `io.github.terminus_star.normandy.launcher` (`plasmoid/.../metadata.json`), KConfigXT config with one `icon` key
(`contents/config/main.xml`: a good documented-config example, defaults `systems-alliance`). It calls
`io.github.terminus_star.NormandyLauncher.Control.ToggleFrom` and waits for both bus names (`contents/ui/main.qml:26-29`, `:12-13`),
shows a message and does nothing when the launcher is missing (`main.qml:90`; graceful). Its README documents it.

### 11.2 Hardcoded
- `plasmoid/io.github.terminus_star.NormandyLauncher.service:3`: `Exec=~/Projects/normandy-shell/target/release/normandy-launcher`.
- `scripts/install-launcher-plasmoid.sh:11`: `project=~/Projects/normandy-shell`.
- The four D-Bus constants in `main.qml:26-29` are a protocol dependency, legit but a fifth copy of the names.

### 11.3 Fixes
- [P1][S] PLM-1: generate the activation file from a template (`@BINDIR@`) and make `install-launcher-plasmoid.sh` take its project dir from the script's location (X-1).
- [P2][S] PLM-2: the widget reads the names from one place (a shared constants file) or the doc, not a fifth copy.

## 12. systemd (`systemd/`)

### 12.1 What is there
`normandy-hud.service`, `normandy-panel.service`, `normandy-tabbar.service`, `normandy-host.service`,
`normandy-standalone.target`, `README.md` (install with `systemctl --user link`). `Conflicts=` between host and the three
standalone units, `OnFailure=` fallback, `KillSignal=SIGTERM` (programs quit cleanly).

### 12.2 Hardcoded
`ExecStart=~/Projects/normandy-shell/target/release/...` in all four units (`systemd/normandy-hud.service:13`,
`normandy-panel.service:13`, `normandy-tabbar.service:13`, `normandy-host.service:13`). Unit names are repeated in
`control/src/logic.rs:43-50` and in the three toggle scripts.

### 12.3 Coverage
Only three parts + the host. No units for the launcher (D-Bus activated via a file the owner installs by script), the
desktop layer, notify, normandy-menu (D-Bus activation file, not installed by CMake). The toggle scripts and `normandy`
use the units "when installed" and otherwise spawn directly (good degradation).

### 12.4 Fixes
- [P1][S] SYS-1: `ExecStart` without an absolute home path (generated from a template with the install prefix, or `%h/.local/bin/...`); see X-1.
- [P2][M] SYS-2: units for launcher, desktop, notify, menu (or `SystemdService=` keys in their D-Bus files) so `normandy status` and `Conflicts=` cover every part; add them to the target.
- [P3][S] SYS-3: a `normandy-shell.target` that is the only thing a user enables, with host vs standalone as alternatives.

## 13. scripts/ and the root-level scripts

| Script | What | Hardcoding |
|---|---|---|
| `scripts/install-launcher-plasmoid.sh` | installs the widget + D-Bus file | `~/Projects/normandy-shell` (`:11`) |
| `scripts/70-mass-effect-hud-usb-smart.rules` | udev uaccess for one USB drive | **user-specific**: SanDisk Portable SSD `0781:55bb` (`:2`, `:14`), legacy project name in the file name |
| `scripts/icon-green-scan.sh` | dev scan of game icons | `/mnt/PortableSSD/SteamLibrary/...` (`:5`) |
| `scripts/check-worktrees.sh` | worktree report | doc example path only (`:18`) |
| `scripts/media-keys-to-hud.sh`, `test-mpv-minimize.sh`, `mpris-command-log.py`, `popup-try-speed.sh`, `tabbar_kde_probe.sh`, `launcher-memory-test.sh`, `measure-compositor-ram.sh`, `notify-private-bus.sh`, `youtube-tab-loop.py`, `wallpaper-videos-local.sh`, `install-*.sh`, `render-youtube-compare.sh` | dev / test / install helpers | not checked line by line (see Unverified) |
| `scripts/gen_login_designs.py`, `*_sddm_theme*.sh` | login-screen work | out of scope (SDDM is a separate part) |
| `normandy-hud-toggle.sh`, `panel/normandy-panel-toggle.sh`, `launcher/...`, `host/...`, `tab-indicator/...` | start/stop toggles | find the binary at `<repo>/target/release/...` (`normandy-hud-toggle.sh:10`, `panel/normandy-panel-toggle.sh:11`): only work in a checkout |
| `mass-effect-hud-toggle.sh`, `tab-indicator/wm-tab-indicator-toggle.sh` | compatibility wrappers for old autostart entries | legacy |

### Fixes
- [P1][S] SCR-1: `install-launcher-plasmoid.sh:11` derive the project dir from `$0`.
- [P1][S] SCR-2: turn the udev rule into a documented template (`vendor`/`model` ids as arguments or a `.rules.example`), rename off the legacy `mass-effect-hud` name.
- [P2][S] SCR-3: toggle scripts find the binary on `PATH` / the installed prefix before the checkout path.
- [P3][S] SCR-4: parameterise `icon-green-scan.sh:5` (game path argument).
- [P3][S] SCR-5: retire the two compatibility wrappers once the old autostart entries are gone (list in `docs/safe-to-delete.md` by the owner; not done here).

## 14. packaging/

Only `packaging/kwi-normandy-git/` (a patched KDE terminal "Kwi": PKGBUILD, 11 patches, README, a bundled git mirror
under `kwi/`). It is a separate product, not a shell part; it hardcodes nothing of ours. There is **no packaging for the
shell itself**: no PKGBUILD, Makefile or `install` target for HUD / panel / tab bar / host / control / launcher / desktop /
notify / menu. This is the root cause of X-1.

- [P1][L] PKG-1: a packaging path for the shell (a `PKGBUILD` for `normandy-shell-git` or a `make install PREFIX=...`) that installs binaries, units, desktop files, D-Bus service files, the KWin script and assets into one prefix (X-1, X-2).

## 15. Cross-cutting findings

### 15.1 Absolute checkout paths (X-1)
`~/Projects/normandy-shell` appears in: `normandy-hud.desktop:5-6`, `panel/normandy-panel.desktop:6`,
`tab-indicator/normandy-tabbar.desktop:5-6`, `host/normandy-host.desktop:5-6`, `launcher/normandy-launcher.desktop:6`,
`control/normandy-switch.desktop:6`, `plasmoid/io.github.terminus_star.NormandyLauncher.service:3`, the four systemd units (line 13),
`scripts/install-launcher-plasmoid.sh:11`, plus prose in READMEs. The menu's CMake already shows the right pattern
(`configure_file(... @ONLY)`, `menu/CMakeLists.txt:21-30`).

### 15.2 Compile-time build paths (X-2)
`concat!(env!("CARGO_MANIFEST_DIR"), ...)` in non-test code: `src/lib.rs:37` (HUD assets), `common/src/draw.rs:15` (shared
`ASSET_DIR`, also used by `notify/src/card.rs:25`, `:189`), `tab-indicator/src/main.rs:14`, and
`tab-indicator/src/lib.rs:24` (the KWin script KWin itself must read). A moved or installed binary loses its art, font and
script. (The other `CARGO_MANIFEST_DIR` uses are `#[cfg(test)]` code writing under `scratch/` and `target/`.)

### 15.3 Window report fan-out (X-3)
`tab-indicator/kwin-script/watch.js:19-33` calls three names, in code. The consumers are `io.github.terminus_star.NormandyTabbarService`
(`/io/github/terminus_star/NormandyTabbar`), `io.github.terminus_star.NormandyHud` (`.../Windows`) and `io.github.terminus_star.NormandyPanelService`
(`.../Windows`): note the HUD's object is on its **app-id** name while the others use a **guard** name (two naming
schemes). The format is a custom control-character record (documented in 3 comments). A KWin script has no listener
registry, so the producer must either call a known name or broadcast a signal: a signal on a documented interface is the
replaceable form.

### 15.4 Interface sources of truth (X-4)
| Interface | Defined in | Documented in |
|---|---|---|
| `io.github.terminus_star.NormandyMenu` | `menu/src/main.cpp:63`; client constants `common/src/menu_client.rs:33-35`; **duplicate** `launcher/src/lib.rs:299-301` | `menu/README.md` (table) |
| `io.github.terminus_star.NormandyTasks` | `menu/src/tasks.h:28`; client `common/src/tasks/kde.rs:19-21` | `menu/README.md` (table) |
| `io.github.terminus_star.NormandyLauncher.Control` | `launcher/src/lib.rs:280-285`; client `panel/src/bar.rs:562-564`; `plasmoid/.../main.qml:26-29`; `launcher/normandy-launcher-toggle.sh:21` | code comments, plasmoid README |
| `io.github.terminus_star.NormandyTabbar` | `tab-indicator/src/lib.rs:1010-1021`; `watch.js:19-21` | comments |
| `io.github.terminus_star.NormandyPanel.Windows`, `.Test` | `panel/src/lib.rs:262`, `:291`; `watch.js:31-33` | comments |
| `io.github.terminus_star.NormandyHud.Windows` + GApplication actions | `src/lib.rs:2441-2445`, `:1737`; `watch.js:25-27` | comments, README prose |
| `io.github.terminus_star.NormandyNotify`, `.Test`, standard FDO/KDE | `notify/src/control.rs:20`, `notify/src/server.rs:39` | code comments, `docs/plan-notifications.md` |
| Window report payload | `common/src/kwin_report.rs`, `watch.js`, `tab-indicator/src/lib.rs:40-43` | comments (3 copies) |
| Guard names of HUD/panel/tab bar | each `SERVICE` const + `control/src/logic.rs:55-58` | `systemd/README.md` |

### 15.5 Palette repeated (X-6)
The same game colours are separate constants in `src/lib.rs:480-487` and `:167-172`, `tab-indicator/src/lib.rs:53-56`,
`notify/src/card.rs:66-81`, `panel/src/bar.rs:38-53`, plus 79 literals in `launcher/src/view.rs`, 26 in
`launcher/src/lib.rs`, 4 in `desktop/src/surface.rs` (counts from `grep -c`). Changing the theme means editing six
crates.

### 15.6 Config files and formats (X-7)
All in `~/.config/normandy-shell/`, each with its own format and parser:
`popup.conf` (key lines, HUD), `modules` (names per line), `storage-logos.txt` (`label=index`), `launcher.conf`
(`key = value`), `desktop-state.conf` (KConfig groups), `media-keys-owned` (marker). None is documented outside code
comments; none has a system-wide fallback (`$XDG_CONFIG_DIRS`) or a drop-in directory. `common::kde_settings::parse_kconfig`
already parses KConfig-style text and notify and desktop already use it.

### 15.7 Degradation summary
| Peer absent | Result |
|---|---|
| normandy-menu | Panel / launcher: no right-click menu, one log line each (`menu_client.rs:322-334`, `launcher/src/lib.rs:3595`). Graceful. |
| normandy-launcher | Panel start button logs once (`bar.rs:575-583`); plasmoid shows message (`main.qml:90`). Graceful. |
| tab bar (KWin script) | HUD: mpv's own report decides alone (README). Panel transparent mode: unverified. |
| Plasma | Launcher: favourites empty (unverified). Tasks: `select_backend` picks no backend and logs once (`tasks/mod.rs:358-390`). |
| `wpctl` / `pactl` / `smartctl` | unverified |
| Second copy of any module | Refused guard name, quits (all modules). Graceful. |

## 16. Ranked top-15 fixes (across all parts)

Ranked by "how much it blocks reuse or installation", then by size.

1. [P1][L] X-1 / PKG-1: an install step with a prefix; generate every `.desktop`, `.service` and unit from templates (`@BINDIR@`); remove the 12 absolute checkout paths (section 15.1). Includes SYS-1, PLM-1, SCR-1, MNU-2.
2. [P1][M] X-2 / COM-1 / TAB-1: runtime resource lookup (`$NORMANDY_DATA_DIR`, then `$XDG_DATA_DIRS/normandy-shell/`, then compile-time prefix, then the checkout for development) for assets, the font and `watch.js`; remove the four `CARGO_MANIFEST_DIR` uses in non-test code.
3. [P1][M] X-4: interface XML files in the repo (`dbus/*.xml`), loaded by `include_str!` in Rust and exported from Qt for C++, plus one doc index (section 17). Includes MNU-1, LCH-3, NTF-2.
4. [P1][M] X-3 / TAB-2: the window report as a documented interface with a broadcast signal; `watch.js` pushes to one place; HUD, panel and third parties subscribe.
5. [P1][L] HOST-1 / X-5: one `Module` trait and a registry (components described as data), used by `normandy-host`, the HUD's `module` action and `normandy`. Includes CTL-1.
6. [P1][L] LCH-2: launcher pins/favourites behind a trait with its own documented store; Plasma becomes the optional backend.
7. [P1][S] HUD-1: `DRIVE_ORDER` (`src/lib.rs:69`) to config (user-specific drive names).
8. [P1][S] LCH-1: the `ams` path (`launcher/src/search.rs:2525`, `~/.local/bin/ams`) from config / `PATH`.
9. [P1][S] SCR-2: the udev rule's USB ids (`scripts/70-mass-effect-hud-usb-smart.rules`) as a template / argument.
10. [P1][M] PNL-1: `panel.conf` for height, applets, order, icons.
11. [P1][M] NTF-1: a documented notification history/state interface and file format before the bell UI exists.
12. [P1][M] DSK-1: `desktop.conf` with documented defaults (the folder gate in `desktop/src/main.rs` waits for it).
13. [P2][M] X-6: one palette / theme preset (colours, fonts, key geometry) overridable from `$XDG_CONFIG_HOME/normandy-shell/theme.conf`; replaces six copies.
14. [P2][M] X-7: config convention (section 17): one documented file per part, KConfig-style, system + user + drop-in; document every key. Includes HUD-4, LCH-4.
15. [P2][M] COM-2: split `common` into pure, GTK and D-Bus-client crates so a third party can take `tasks`, `tray` or `kde_settings` without GTK drawing.

### 16.1 Cross-cutting fix list (counted once)
- [P1][L] X-1: install layout and templated absolute paths (also PKG-1).
- [P1][M] X-2: runtime lookup of assets, font and KWin script.
- [P1][M] X-3: window report broadcast.
- [P1][M] X-4: interface XML in the repo and an interface doc index.
- [P1][L] X-5: component registry / module trait (also HOST-1).
- [P2][M] X-6: shared palette / theme preset.
- [P2][M] X-7: config convention and documented formats.
- [P2][S] X-8: one naming scheme for guard names vs app ids (HUD's object is on its app-id name, panel and tab bar on guard names; the host answers on the HUD's app id) and one constants module (`common::names`).
- [P3][S] X-9: remove legacy-name compatibility (`LEGACY_CONFIG_DIRS`, wrappers) after migration.

## 17. Proposed convention

### 17.1 Where interface XMLs live
- `dbus/` at the repo root, one file per interface, named by the interface: `dbus/io.github.terminus_star.NormandyMenu.xml`,
  `io.github.terminus_star.NormandyTasks.xml`, `io.github.terminus_star.NormandyLauncher.Control.xml`, `io.github.terminus_star.NormandyTabbar.xml`,
  `io.github.terminus_star.NormandyWindows.xml` (the new window report), `io.github.terminus_star.NormandyNotify.xml`, `...NormandyPanel.xml`
  (test interfaces in `dbus/test/`).
- Each member carries a `<doc:doc>` comment (the freedesktop introspection doc convention): meaning, argument units,
  error names.
- Rust uses `include_str!("../../dbus/...")` instead of an inline string (the XML still reaches
  `DBusNodeInfo::for_xml`); C++ regenerates its file with `qdbuscpp2xml` / `qt_generate_dbus_interface` and CI/tests compare.
  A test per part checks the registered interface equals the file.
- Names live in one `common::names` module (or a generated header), not copied; the plasmoid and `watch.js` list them in
  one comment each, checked by a grep test.

### 17.2 Config files
- Directory `$XDG_CONFIG_HOME/normandy-shell/`, system fallback `$XDG_CONFIG_DIRS/normandy-shell/`, drop-ins in
  `<name>.conf.d/*.conf` (later wins). Format: KConfig-style INI (`[Section]`, `key=value`, `#` comments), because
  `kde_settings::parse_kconfig` exists and KDE users know it. One file per part: `hud.conf` (today `popup.conf`),
  `panel.conf`, `tabbar.conf`, `launcher.conf`, `desktop.conf`, `notify.conf`, `storage.conf`, `theme.conf`.
- Every key has a documented default in the source of truth `docs/config/<part>.md`; an unknown key is ignored and logged
  once; a missing file means defaults (already the behaviour of `popup.conf` and `launcher.conf`).
- Data the program writes (positions, history, logo choices) is **state**, not config: `$XDG_STATE_HOME/normandy-shell/`
  or `$XDG_DATA_HOME/normandy-shell/`, in a documented format (`desktop-state.conf` already is: keep).

### 17.3 Presets and overrides
- Shipped presets in `$XDG_DATA_DIRS/normandy-shell/presets/<kind>/<name>.conf` (kinds: `theme`, `panel-layout`,
  `launcher`), selected by `preset = name` in the part's config, overridden key by key in the user's file, and by a
  same-named file in `$XDG_DATA_HOME/normandy-shell/presets/`. The ME1 look is then a preset, not the default code path.
- Art geometry tied to a PNG stays a constant next to the asset, with a sidecar file `<asset>.geometry` or comment, because
  it is not meant to be tuned.

### 17.4 Doc index of all interfaces
`docs/interfaces.md`, one row per interface: name, bus, path, owner part, file in `dbus/`, status (stable / test only /
planned), consumers, what happens when it is absent. Companion `docs/config/` (one file per config) and
`docs/formats/` (window report, `desktop-state.conf`, history). The audit's section 15.4 table is the starting content.

### 17.5 Standalone and degradation rule
Each part: own program, own unit (or D-Bus activation file with `SystemdService=`), `Module` impl, one guard name, a
`--check` or log line that says which peers it found. A peer's absence must produce one log line and a documented fallback;
"nothing happens" is not a fallback.

## 18. Unverified (things not read or not run)
- Nothing was built, started or screenshotted; no process was observed. All "graceful" statements come from reading code
  or READMEs, not from removing a peer.
- Not read line by line: `src/media.rs` (4020 lines), `launcher/src/view.rs`, `layout.rs`, `wheel.rs`, `blur.rs`, `warm.rs`,
  `desktop/src/grid.rs` / `surface.rs`, most of `scripts/*.sh`, `theme/` (not in scope), `SDDM/` (separate part, not
  audited), `assets/mpv/normandy-shell.lua`, `docs/*` other than the roadmap.
- Colour counts are `grep -c` totals of hex / `Rgb(` / `rgba(` / `set_source_rgb` patterns; they include test code and
  non-palette literals, so they are an order of magnitude, not an exact number.
- Whether the HUD and panel degrade without the KWin window report (panel transparent mode, HUD fullscreen suppression);
  whether `smartctl` / `wpctl` / `pactl` absence is handled; what the launcher shows outside Plasma; whether `anim` defaults
  to factor 1 when `kdeglobals` has no key; whether the Hyprland backends work (README says untested).
- The claim in `panel/src/bar.rs:2-7` that band images are read from the installed SDDM theme: no matching code was found by
  `grep -n -i sddm panel/src/bar.rs` (only comments); the panel may load them elsewhere or the comment may be stale.
- `notify/src/server.rs` line numbers other than the ones cited from grep output (`:16-19`, `:39`, `:73`, `:399-400`) are
  approximate, and the whole crate is being edited.
- `desktop/src/main.rs` line numbers for the folder gate are approximate (`~58-66`).
- MPRIS-PRIME's contract (`org.mpris_prime.Dev`) belongs to a sibling project that was not read.
