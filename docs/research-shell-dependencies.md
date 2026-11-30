# Research: which dependencies Hyprland shells use, per function, and what fits a Rust/gio bar

Date: 2026-11-19. This builds on `docs/research-tray-backends.md` (Plasma's own applets, their D-Bus
services, the tray-host crates and the notification-server options). That material is not repeated
here; where it settles something, this report points to it.

## How to read this

- **Sources.** Upstream files were read with `gh api` on each repo's default branch as of
  2026-11-19. Most per-shell file reads were done by four research subagents I briefed. I read the
  Caelestia README, the Omarchy shell files, the hyprsunset README and wiki, the `wayle-services`
  crates, and every crates.io, pacman and AUR query myself. Paths are given relative to each repo.
- **Packaging** comes from `pacman -Si` / `pacman -Ss` on this CachyOS machine and from the AUR RPC
  (`aur.archlinux.org/rpc/v5/info`). "extra" means the official Arch `extra` repo. CachyOS mirrors
  `extra` under `cachyos-extra-*`, and only the `extra` line is used here. Things that appear **only** in a
  `cachyos` repo are marked so. `pacman -Si` shows that a package is available, not that it is installed.
- **KWin protocol evidence** comes from running `wayland-info` in this Plasma 6.8 session (section 3).
  The Plasma column for each Wayland tool is derived from that list. **I did not run the tools on
  KWin.** Those cells say "protocol absent on this machine" or "protocol present", not "tested".
- **Labels.** *(unverified)* means inferred, not read. *(search hit)* means GitHub code search
  matched but the file was not opened. *(pkg only)* means the program is in an install or package list but
  no call to it was found in the shell's source. Those are different claims: Ax-Shell's README lists
  `grimblast` but never calls it, and Nucleus installs `hyprsunset` but its toggle runs `gammastep`.
- **Counting.** Section 4 names, per function, which projects use a dependency **directly** (the
  shell calls or links it itself) and which get it **via a framework** (Quickshell, Astal or Fabric
  does it for them). The counts in sections 5.1 and 6 are **totals** of both. The counts in section
  5.2 are direct use only.
- **The bar crate.** The bar is its own crate in `shell/` (`mass-effect-shell`, Apache-2.0, gtk4 0.11,
  glib 0.22, gtk4-layer-shell 0.8, plus `mass-effect-common`). The KWin and Hyprland code that already
  exists lives in the HUD crate (`src/compositor.rs`) and the tab indicator's KWin script
  (`tab-indicator/kwin-script/watch.js`). "Already exists" below means in this repo, not necessarily
  in the bar crate.

---

## 1. What was surveyed, and what changed upstream

Denominator: **13 shells/bars** plus **3 dotfile bundles**. A bundle picks third-party tools rather
than implementing them.

| # | Project | Framework / language | Status (2026-11-19) | Compositors claimed |
|---|---|---|---|---|
| 1 | Caelestia (`caelestia-dots/shell`) | Quickshell + own C++ QML plugin | active; AUR `caelestia-shell` 2.5.0 | Hyprland only (README "Components"; `services/Hypr.qml`) |
| 2 | Noctalia | **v5 is native C++** (README.md:36: "built directly on Wayland and OpenGL ES with no Qt or GTK dependency"). **v4.7.7 (2026-05-13) was the last Quickshell version** and needed the `noctalia-qs` fork (now archived). | `noctalia-dev/noctalia-shell` redirects to `noctalia-dev/noctalia`. `extra/noctalia` 5.5.0 (MIT). The `cachyos` repo still ships a Quickshell-based `noctalia-shell` 5.5.0 on `noctalia-qs`; that version mismatch was not explained *(unverified)* | v4: Niri, Hyprland, Sway, Scroll, Labwc, MangoWC; v5 adds dwl and ext-workspace-v1 |
| 3 | end-4 illogical-impulse (`end-4/dots-hyprland`, `dots/.config/quickshell/ii`) | Quickshell (pinned commit 4f508be) | active | Hyprland |
| 4 | "Nucleus shell": **`nucleus-hq/nucleus-shell`** | Quickshell | **archived** (`.github/README.md:28`: "nucleus-shell has been archived"), last push 2026-07-11 | Hyprland, Niri |
| 5 | DankMaterialShell, now **dux-shell** (`AvengeMedia/DankMaterialShell` redirects to `duxlabs-dev/dux-shell`, "Dux Modular Shell (DMS)") | Quickshell + Go daemon (`dms`, `core/`) | active; `extra/dux-shell` 2.1.2 (MIT), "Provides dms-shell, Replaces dms-shell" | niri, Hyprland, Sway, MangoWC, labwc, Scroll, Miracle WM |
| 6 | HyprPanel (`Jas-SinghFSU/HyprPanel`) | AGS v2 / Astal, GTK3 | **archived**; README says development moved to **Wayle** (Rust, GTK4) | Hyprland |
| 7 | Ironbar (`JakeStanger/ironbar`) | Rust, gtk4 0.10 / glib 0.21, tokio, zbus 6 | active; `extra/ironbar` 0.19.1 (MIT) | Sway, Hyprland, Niri (`src/clients/compositor/mod.rs`) |
| 8 | Waybar (`Alexays/Waybar`) | C++, gtkmm-3 | active; `extra/waybar` 0.16.0 (MIT) | Sway, Hyprland, Niri, River, dwl, Wayfire, … |
| 9 | Ax-Shell (`Axenide/Ax-Shell`) | Python, Fabric (GTK3) | **archived**, deprecated in favour of Ambxst | Hyprland |
| 10 | Ambxst (`Axenide/Ambxst`) | Quickshell + Go daemon | active | (not checked) |
| 11 | serpantinum (`ilyamiro/serpantinum`, 7.7k stars) | Quickshell + own Rust helper daemons | active, AGPL-3.0 | Hyprland, niri, sway, mango |
| 12 | nwg-panel (`nwg-piotr/nwg-panel`) | Python, GTK3 | active; `extra/nwg-panel` 0.12.4 (MIT) | sway, Hyprland, niri, mango (`main.py:96-128`); **not KWin** |
| 13 | omarchy-shell (`basecamp/omarchy`, `shell/`) | Quickshell | active. Omarchy now ships its own Quickshell shell (`docs/omarchy-shell.md`); `quickshell` is in `install/omarchy-base.packages` | Hyprland |
| B1 | ML4W dotfiles (`mylinuxforwork/dotfiles`) | default bar is now **Quickshell** (`.config/ml4w/settings/statusbar`); Waybar themes still shipped | active | Hyprland |
| B2 | JaKooLit Arch-Hyprland | Waybar + swaync + rofi | last push 2026-02-22 | Hyprland |
| B3 | nwg-shell defaults (`nwg_shell/skel/config/hypr/`) | nwg-panel + helpers | active | Hyprland, sway |

Why I picked `nucleus-hq/nucleus-shell` for "Nucleus shell": it is the only candidate with Hyprland
and Quickshell topics and real use (718 stars). The org also has `nucleus-plugins`, `nucleus-colorschemes` and
`nucleus-cli`. Other hits are unrelated: `soubhagya2001/Nucleus-Shell` is a NodeJS command shell, and
`vamp-spell/nucleus-shell-main` has 0 stars. Since it is archived, it says little about what is
maintained.

Omarchy was read only partly: night light, idle, network, Bluetooth, tray, brightness and weather.
Its weather panel says "Parsed wttr.in j1 response" but also sets an Open-Meteo user agent
(`shell/plugins/panels/weather/Panel.qml`), so its provider is ambiguous in what I read.

Skipped: "exo". `gh search repos exo quickshell` found only `T-Cypher/Exo-x11-xfce` (0 stars,
archived, an X11 port), so I could not identify a notable "exo" Quickshell config.

**What this means for you:**
- **Quickshell has largely won.** Eight of the 13 shells (Caelestia, Noctalia v4, end-4, Nucleus,
  DMS/dux, Ambxst, serpantinum, omarchy-shell) build on it, plus the ML4W bundle.
- **Three are archived:** HyprPanel, Nucleus and Ax-Shell.
- **No surveyed project targets KWin.**

---

## 2. What the frameworks bundle, and what they depend on

Most of the "dependencies" of a Quickshell shell are really Quickshell modules. Each module talks to a
system service, and those services are what a Rust bar would talk to directly.

### 2.1 Quickshell 0.3.2 (`extra/quickshell`, LGPL-3.0-only, C++/Qt 6)

Arch deps: qt6-base, qt6-declarative, qt6-svg, qt6-wayland, libpipewire, pam, polkit, jemalloc,
cpptrace. All D-Bus goes through Qt DBus.

| QML module | Backing system service / protocol | Source (quickshell repo) | Works on KWin? |
|---|---|---|---|
| `Quickshell.Services.SystemTray` | own SNI **watcher + host** + own dbusmenu parser | `src/services/status_notifier/`, `src/dbus/dbusmenu/` | yes (D-Bus) |
| `Quickshell.Services.Notifications` | **owns** `org.freedesktop.Notifications` (a real server) | `src/services/notifications/` | yes, but plasmashell grabs the name (see previous report) |
| `Quickshell.Services.Pipewire` | **libpipewire-0.3 directly**, not WirePlumber | `src/services/pipewire/CMakeLists.txt:2,28` | yes |
| `Quickshell.Services.Mpris` | `org.mpris.MediaPlayer2.*` | `src/services/mpris/` | yes |
| `Quickshell.Services.UPower` (+ `PowerProfiles`) | `org.freedesktop.UPower`; `org.freedesktop.UPower.PowerProfiles` (power-profiles-daemon) | `src/services/upower/powerprofiles.cpp:74-89` | yes |
| `Quickshell.Bluetooth` | BlueZ `org.bluez` | `src/bluetooth/` | yes |
| `Quickshell.Networking` | NetworkManager D-Bus (Device, Wireless, AccessPoint, Settings…) | `src/network/nm/` | yes |
| `Quickshell.Services.Pam` | libpam | `src/services/pam/` | yes |
| `Quickshell.Services.Polkit` | polkit-agent-1 (it **is** a polkit agent) | `src/services/polkit/` | yes, but Plasma already runs polkit-kde-agent |
| `Quickshell.Services.Greetd` | greetd socket | `src/services/greetd/connection.cpp` | n/a |
| `Quickshell.Hyprland` | Hyprland IPC sockets + hyprland-specific protocols | `src/wayland/hyprland/` | **no** |
| `Quickshell.I3` | i3/Sway IPC | `src/x11/i3/ipc/` | **no** |
| `ToplevelManager` | wlr-foreign-toplevel-management | `src/wayland/toplevel/` | **no**, protocol absent on this KWin |
| `Quickshell.WindowManager` (new) | ext-workspace-v1 | `src/windowmanager/` | **no**, protocol absent on this KWin |
| `WlSessionLock` | ext-session-lock-v1 | `src/wayland/session_lock/` | **no**, protocol absent on this KWin |
| `IdleMonitor` | ext-idle-notify-v1 | `src/wayland/idle_notify/` | protocol present |
| `IdleInhibitor` | zwp-idle-inhibit-v1 | `src/wayland/idle_inhibit/` | protocol present |
| `ScreencopyView` | ext-image-copy-capture / wlr-screencopy / hyprland-toplevel-export | `src/wayland/screencopy/` | **no**, all absent on this KWin |
| `DesktopEntries` | own `.desktop` parser and monitor | `src/core/desktopentry*.cpp` | yes |

### 2.2 Astal (`Aylur/astal`, LGPL-2.1, Vala/GObject; used by HyprPanel)

| Library | Depends on | Source |
|---|---|---|
| hyprland | Hyprland IPC sockets, json-glib | `lib/hyprland/src/hyprland.vala:7-24` |
| tray | own `org.kde.StatusNotifierWatcher` + **appmenu-glib-translator** (dbusmenu → GMenuModel) | `lib/tray/meson.build:44`, `src/watcher.vala` |
| notifd | owns `org.freedesktop.Notifications` | `lib/notifd/src/daemon.vala` |
| wireplumber | libwireplumber-0.5 + libpipewire-0.3 | `lib/wireplumber/src/meson.build:18-19` |
| mpris | MPRIS over gio, libsoup-3 for cover art | `lib/mpris/meson.build:42-43` |
| network | **libnm** | `lib/network/meson.build:36` |
| bluetooth | BlueZ D-Bus over gio | `lib/bluetooth/src/bluetooth.vala:11` |
| battery | UPower D-Bus | `lib/battery/src/upower.vala:52` |
| powerprofiles | `org.freedesktop.UPower.PowerProfiles` | `lib/powerprofiles/src/power-profiles.vala` |
| brightness (new) | sysfs `/sys/class/backlight|leds` + logind Session (no ddcutil) | `lib/brightness/src/brightness-device.vala:47-89` |
| apps | **gio `AppInfo` / `AppInfoMonitor`** | `lib/apps/src/apps.vala` |
| auth | PAM | `lib/auth/src/meson.build:5` |
| workspace, idle-notify (new) | ext-workspace-v1, ext-idle-notify-v1 | `lib/workspace/`, `lib/idle-notify/` |
| cava, river, greet | libcava; river protocols; greetd *(socket unverified)* | `lib/*/meson.build` |

Packaging: **not in Arch extra.** AUR has `libastal-git` (LGPL-2.1, last updated 2025-11),
`libastal-meta`, `appmenu-glib-translator-git` and `aylurs-gtk-shell-git`.
Rust bindings: the unofficial crates (`codeberg.org/Daru-san/astal-rs`, mostly 0.1.0, a few hundred
downloads) require **glib/gio ^0.21.5**, so they do not fit your 0.22. There is no crate for
powerprofiles, brightness, workspace or idle-notify.

### 2.3 Fabric (`Fabric-Development/fabric`, AGPL-3.0, Python/GTK3; used by Ax-Shell)

Built in:
- Hyprland, i3/sway and niri IPC.
- A notifications server.
- An SNI tray (`system_tray/service.py`, owns `org.kde.StatusNotifierWatcher`, uses DbusmenuGtk3).
- Power profiles through `net.hadess.PowerProfiles`.
- Audio through **libcvc** (Cinnamon's volume-control library). Its packaging is unverified: the only
  hint is an import error that names `cinnamon-desktop`.
- Bluetooth through **GnomeBluetooth 3.0**.
- Desktop-app listing.

Not built in: network, MPRIS, brightness and battery. Ax-Shell writes its own for these.
Ax-Shell's tray uses the separate **Gray** library (AGPL-3.0, 13 stars).

### 2.4 Wayle services (`wayle-rs/wayle-services`, MIT, Rust): HyprPanel's successor

This is the one framework written in your language. I read it myself (`Cargo.toml` and the
`wayle-systray` sources).

- **Toolkit versions match yours.** The workspace pins `glib = "0.22.0"`, `gtk4 = "0.11.2"` and
  `gdk-pixbuf = "0.22.0"`.
- **It needs tokio and zbus.** Every crate requires `tokio` 1.47 and `zbus` 5.11 with the `tokio`
  feature.
- **Crates on crates.io, all MIT:**
  - wayle-audio 0.1.4 (built on `libpulse-binding`)
  - wayle-battery 0.1.3 (UPower)
  - wayle-bluetooth 0.1.2 (BlueZ)
  - wayle-brightness 0.1.2 (`backend/sysfs.rs`, `backend/logind.rs`)
  - wayle-hyprland 0.3.0
  - wayle-media 0.1.3 (MPRIS)
  - wayle-network 0.1.2 (NetworkManager D-Bus proxies, including `agent_manager.rs`)
  - wayle-notification 0.1.4 (a notification daemon)
  - wayle-power-profiles 0.1.4
  - wayle-systray 0.1.5
  - wayle-sysinfo, wayle-weather, wayle-wallpaper, wayle-cava, wayle-niri and wayle-mango
- **wayle-systray in detail:**
  - It includes a watcher (`src/watcher/`).
  - Its SNI proxy has `scroll(delta, orientation)` and `provide_xdg_activation_token`
    (`src/proxy/status_notifier_item.rs`), which `system-tray` lacks (previous report).
  - The optional `adapter-gtk` feature builds a **`gio::Menu` + `SimpleActionGroup` → `gtk::PopoverMenu`**
    (`src/adapters/gtk4/mod.rs`). The published 0.1.5 lists glib ^0.22 / gtk4 ^0.11.2 as optional
    dependencies, as on HEAD.
  - **Caveat:** the adapter's menu actions call `tokio::spawn`. GTK's thread would have to enter
    a tokio runtime (`Runtime::enter`) or the click panics *(read in source, not tried)*.
- **Maturity:** 0.1.x versions with about 3-6k downloads each. The project is young. That counts
  against "well maintained", even though the API shape fits.

---

## 3. What KWin offers here (`wayland-info`, Plasma 6.8 session)

This settles many "does it work on Plasma?" questions that the subagents had to leave open.

| Present on this KWin | Absent on this KWin |
|---|---|
| `zwlr_layer_shell_v1`<br>`ext_data_control_manager_v1`<br>`ext_idle_notifier_v1`<br>`zwp_idle_inhibit_manager_v1`<br>`xdg_activation_v1`<br>`org_kde_plasma_window_management`<br>`org_kde_plasma_virtual_desktop_management`<br>`kde_output_management_v2`<br>`zkde_screencast_unstable_v1`<br>`org_kde_kwin_fake_input`<br>`org_kde_kwin_keystate`<br>`zwp_text_input_manager_v3` | `zwlr_foreign_toplevel_manager_v1`<br>`ext_foreign_toplevel_list_v1`<br>`ext_workspace_manager_v1`<br>`zwlr_gamma_control_manager_v1`<br>`hyprland_ctm_control_manager_v1`<br>`ext_session_lock_manager_v1`<br>`zwlr_screencopy_manager_v1`<br>`ext_image_copy_capture_manager_v1`<br>`zwp_virtual_keyboard_manager_v1`<br>`zwlr_output_manager_v1`<br>`zwlr_data_control_manager_v1` |

What follows for each tool:

| Tool | Status on this KWin |
|---|---|
| wlsunset, gammastep (Wayland mode) | Need wlr-gamma-control: protocol absent, so they cannot work. |
| hyprsunset | README: "relies on … `hyprland-ctm-control-v1` … most likely hyprland-exclusive". Absent. |
| grim, wf-recorder, Quickshell `ScreencopyView` | Need screencopy: protocol absent. |
| hyprlock, swaylock, `WlSessionLock` | Need ext-session-lock: protocol absent. |
| wtype, wvkbd | Need virtual-keyboard: protocol absent. |
| wlr-randr | Needs wlr-output-management: protocol absent. Noctalia depends on it. |
| Ironbar `focused`/`launcher`, Waybar `wlr/taskbar`, Quickshell `ToplevelManager` | Need wlr-foreign-toplevel: protocol absent. |
| Waybar `ext/workspaces`, Quickshell `WindowManager` | Need ext-workspace: protocol absent. |
| cliphist + wl-clipboard | **ext-data-control is present**, and the wl-clipboard v2.3.0 release notes say "Support for the `ext-data-control-v1` protocol, kindly contributed by @zzag" (a KWin developer). `extra/wl-clipboard` is 2.3.0. This should work on Plasma (**not run**), and it answers an open question of the previous report. |
| slurp | Needs layer-shell and xdg-output, which are present. Probably works *(unverified)*. |
| hypridle | ext-idle-notify is present. Whether hypridle runs on KWin was not checked, and powerdevil already does this job on Plasma. |

`org_kde_plasma_window_management` was listed to `wayland-info` run from a terminal. KWin can
restrict some interfaces to clients whose `.desktop` file declares `X-KDE-Wayland-Interfaces`.
Whether this one is restricted, and whether the HUD could bind it, is **unverified**. The HUD
already avoids this question: it gets windows through a KWin script push
(`tab-indicator/kwin-script/watch.js`) and the krunner WindowsRunner (`src/compositor.rs:9-12`).

KWin virtual desktops over D-Bus (verified here with
`busctl --user introspect org.kde.KWin /VirtualDesktopManager`):
- **Properties:** `count`, `current` (writable), `desktops` (`a(iss)`), `rows`.
- **Signals:** `currentChanged`, `desktopCreated`, `desktopDataChanged`, `desktopRemoved`.
- **Methods:** `createDesktop`, `removeDesktop`, `setDesktopName`.

---

## 4. Per-function survey

Per function: what each project uses. "QS" is Quickshell, "→" means "which talks to". Paths come from
the subagent reads unless marked.

### 4.1 Workspaces / window list
- **Quickshell.Hyprland** (Hyprland IPC):
  - Caelestia (`services/Hypr.qml`)
  - Noctalia v4 (`Services/Compositor/HyprlandService.qml`, plus `hyprctl`)
  - end-4 (`services/HyprlandData.qml`, plus `hyprctl clients/monitors/workspaces -j`)
  - Nucleus (`services/Hyprland.qml`)
  - DMS (`Services/HyprlandService.qml`)
  - ML4W (`StatusbarApp/WorkspacesModule.qml`)
  - omarchy-shell (`shell/services/BrightnessKeys.qml` imports `Quickshell.Hyprland`)
- **AstalHyprland:** HyprPanel. **Fabric:** Ax-Shell (`fabric/hyprland/service.py`).
- **Own socket clients:**
  - Waybar (`src/modules/hyprland/backend.cpp`)
  - nwg-panel (`.socket2.sock` + `hyprctl`)
  - Ironbar (the `hyprland` crate 0.4.0-beta.3)
  - serpantinum: Hyprland handled by the shell itself, other compositors through its Rust core
    daemon (docs claim)
  - Ambxst (`axctl`, AGENTS.md only)
- **Other compositors:**
  - niri: Noctalia, DMS, Nucleus, Ironbar, Waybar, nwg-panel
  - Sway: `Quickshell.I3`, `swayipc-async`, i3ipc
- **KWin: none.**

### 4.2 System tray host (SNI + dbusmenu)
- **QS SystemTray (8):** Caelestia, Noctalia v4, end-4, Nucleus, DMS, serpantinum, ML4W, omarchy-shell
  (`shell/plugins/bar/widgets/Tray.qml`).
- **Others:**
  - AstalTray: HyprPanel
  - Gray: Ax-Shell
  - `system-tray` crate: Ironbar
  - own gdbus-codegen host + **libdbusmenu-gtk3**: Waybar
  - own dasbus host: nwg-panel. Its README warns that a running `kded6` takes the watcher name.
  - Ambxst: unverified (`AxctlSystemTray.qml` calls its backend).
- Every project hosts the tray **in-process** with its own watcher fallback. **No external tray daemon
  exists to reuse.**

### 4.3 Notifications server
- **Embedded server (9 of the 16):**
  - QS Notifications (7): Caelestia, Noctalia v4, end-4, Nucleus, DMS, serpantinum, Ambxst
  - AstalNotifd: HyprPanel
  - Fabric: Ax-Shell
  - Outside the 16, Wayle uses wayle-notification. omarchy-shell has a `notifications` IPC target, but
    its backend was not read.
- **swaync (external daemon):**
  - Ironbar talks to it as a client over `org.erikreider.swaync.cc` (`src/clients/swaync/dbus.rs`).
  - nwg-panel runs `swaync-client -t`.
  - ML4W, JaKooLit and nwg-shell install it as their notification daemon.
- Waybar has no notification module.

### 4.4 Audio / volume
- **libpipewire directly, through QS Pipewire (9):** Caelestia, Noctalia v4 (+ `wpctl`), end-4,
  Nucleus, DMS (+ `pactl` for ports), serpantinum, Ambxst, ML4W, omarchy-shell (its Bluetooth panel
  imports it).
- **libwireplumber:** HyprPanel (AstalWp), Waybar `wireplumber` module.
- **libpulse:**
  - Ironbar (`libpulse-binding` 2.30.1)
  - Waybar `pulseaudio` module
  - wayle-audio
- **libcvc:** Ax-Shell. **`pactl` CLI:** nwg-panel. **pamixer:** JaKooLit, Omarchy (pkg).
- **System side everywhere:** pipewire + pipewire-pulse + wireplumber.

### 4.5 Media / MPRIS
- **QS Mpris (8):** Caelestia, Noctalia v4, end-4, Nucleus, DMS, serpantinum, Ambxst, ML4W.
- **libplayerctl:** Waybar, Ax-Shell, nwg-panel.
- **`mpris` crate** (blocking `dbus`): Ironbar. **AstalMpris:** HyprPanel.
- All of these speak the same `org.mpris.MediaPlayer2` D-Bus interface, which is what `src/media.rs`
  already does.

### 4.6 Network / Wi-Fi
- **NetworkManager everywhere except Waybar and DMS's alternative backends.**
- **`nmcli` CLI:**
  - Caelestia (`services/Nmcli.qml:190-192`)
  - end-4 (`services/Network.qml`, `nmcli monitor`)
  - Nucleus
  - Ambxst (Go daemon running `nmcli monitor`)
  - Noctalia v4 and omarchy-shell, alongside QS Networking
- **NM D-Bus:**
  - QS Networking: Noctalia, serpantinum, omarchy-shell
  - zbus: Ironbar
  - Go (NM, iwd, networkd or wpa_supplicant): DMS
  - wayle-network
- **libnm:** HyprPanel (AstalNetwork), Ax-Shell (+ `nmcli` to connect).
- **netlink only:** Waybar (`libnl`, not NetworkManager).
- **nm-applet as the UI / secret agent:** ML4W, JaKooLit, nwg-shell, Ambxst (install).

### 4.7 Bluetooth
- **BlueZ D-Bus everywhere:**
  - QS Bluetooth: Caelestia, Noctalia (+ `bluetoothctl`), end-4, Nucleus, DMS, serpantinum, omarchy-shell
  - AstalBluetooth: HyprPanel
  - GnomeBluetooth: Ax-Shell
  - `bluer` (tokio): Ironbar
  - gio GDBusObjectManager: Waybar
  - `bluetoothctl`: Ambxst
- **Pairing agent:**
  - Built in: DMS (Go), Noctalia (Python helper).
  - Everyone else relies on **blueman** (ML4W, JaKooLit, Ambxst install), or on bluedevil, which
    end-4 installs.

### 4.8 Battery / power profiles
- **UPower D-Bus everywhere:**
  - QS UPower (7): Caelestia, Noctalia, end-4, DMS, serpantinum, Ambxst, ML4W
  - Others: AstalBattery, Ax-Shell (python-dbus), Ironbar (zbus), Waybar (`upower-glib`, plus sysfs
    `battery`)
  - CLI: Nucleus and nwg-panel parse the `upower` output
- **Power profiles go through power-profiles-daemon:**
  - Via QS `PowerProfiles` (`org.freedesktop.UPower.PowerProfiles`): Caelestia, Noctalia, serpantinum,
    ML4W. end-4's backend was not read.
  - Others: AstalPowerProfiles, Ironbar (zbus), Waybar (`net.hadess.PowerProfiles`), Ax-Shell
    (`powerprofilesctl`).
  - Omarchy ships its own patched `omarchy-power-profiles-daemon`.

### 4.9 Brightness
- **brightnessctl (11 projects):** Caelestia, Noctalia, end-4, Nucleus, HyprPanel, Ax-Shell, Ambxst,
  nwg-panel, omarchy-shell (`BrightnessKeys.qml`), ML4W, JaKooLit.
- **ddcutil for external monitors (10):** Caelestia, Noctalia, end-4, Nucleus, Ax-Shell, Ambxst,
  nwg-panel, serpantinum, ML4W, Omarchy (pkg).
- **logind `Session.SetBrightness`:**
  - Waybar (`src/util/backlight_backend.cpp`)
  - DMS (`server/brightness/logind.go`, plus DDC over raw `/dev/i2c` instead of ddcutil)
  - serpantinum core
  - Astal brightness
  - wayle-brightness
  - Ironbar *(presumed)*
- `asdbctl` for Apple displays: Caelestia, Noctalia.

### 4.10 Night light
- **hyprsunset**, controlled with `hyprctl hyprsunset temperature|identity|gamma`:
  - end-4 (`services/Hyprsunset.qml`)
  - HyprPanel
  - Ax-Shell (`hyprsunset -t 3500`, pkill)
  - omarchy-shell (`shell/plugins/services/nightlight/Service.qml`)
  - ML4W
- **wlsunset:** Noctalia (`Services/Location/NightLightService.qml`), Ambxst, nwg-shell.
- **gammastep:** Caelestia (started by its dotfiles, with geoclue), Nucleus (source runs it, pkg list
  has hyprsunset).
- **Own wlr-gamma-control code:** DMS (Go), serpantinum (`serpantinum-gamma`, also using hyprland-ctm).
- None in Waybar or Ironbar.

### 4.11 Idle / lock / inhibit
- **Idle detection:**
  - QS IdleMonitor (ext-idle-notify): Caelestia, Noctalia, DMS, omarchy-shell
    (`shell/plugins/services/idle/Service.qml`)
  - **hypridle:** end-4, Ax-Shell, ML4W, JaKooLit
- **Lock:**
  - Own lock screen via QS `WlSessionLock` + `Pam`: Caelestia, Noctalia, end-4 (falls back to hyprlock),
    Nucleus, DMS, serpantinum, Ambxst
  - **hyprlock:** Ax-Shell, ML4W, JaKooLit, end-4 fallback
  - gtklock: nwg-shell
- **Inhibit:**
  - QS IdleInhibitor: Caelestia, Noctalia, end-4
  - Wayland idle-inhibit: Waybar, Ax-Shell (pywayland)
  - GTK `Application::inhibit`: Ironbar
  - Owns `org.freedesktop.ScreenSaver`: serpantinum
  - logind inhibitors: Caelestia (`sessionmanager.cpp`), DMS, serpantinum, Waybar `inhibitor`

### 4.12 Clipboard
- **cliphist + wl-clipboard (8):**
  - Caelestia (`caelestia clipboard`, which also runs fuzzel)
  - Noctalia (`Keyboard/ClipboardService.qml`)
  - end-4 (`services/Cliphist.qml`)
  - Ax-Shell, serpantinum, ML4W, JaKooLit, nwg-shell
- **Own data-control client:** DMS (ext-data-control + bbolt), Ironbar (wlr-data-control, which is
  **absent** on this KWin), Ambxst (AGENTS.md only).

### 4.13 App launcher / desktop entries
- **QS DesktopEntries:** Caelestia, Noctalia, end-4, Nucleus, DMS.
- **Frameworks:** Fabric for Ax-Shell. Astal apps uses gio AppInfo, but HyprPanel does not import it.
- **External launchers:**
  - fuzzel: end-4 pkg, Caelestia clipboard, Ambxst
  - walker: ML4W. Note that `walker` is only in the `cachyos` repo, not Arch `extra`.
  - rofi: JaKooLit
  - nwg-drawer: nwg-shell

### 4.14 Calendar / weather
- **Open-Meteo (no API key):**
  - Caelestia (`services/Weather.qml`)
  - Noctalia (geocoding through `api.noctalia.dev`)
  - DMS (Go)
  - serpantinum *(search hit)*, Ambxst *(search hit)*
- **wttr.in:** end-4 (`curl wttr.in/…?format=j1`), Ax-Shell, Omarchy (ambiguous, see section 1).
- **Keyed APIs:** WeatherAPI.com (HyprPanel), OpenWeatherMap (nwg-panel).
- **Calendar events:** khal (Noctalia, DMS) or evolution-data-server (Noctalia). Others draw only a
  month grid.

### 4.15 OSDs
- Every shell **draws its own**, fed by its audio and brightness services: Caelestia `modules/osd`,
  end-4 `modules/ii/onScreenDisplay`, omarchy `omarchy.osd`, and so on.
- Ax-Shell's README marks its OSD as not done.
- No surveyed project uses `swayosd` (extra, GPL-3.0) or `wob`.

### 4.16 Screenshots / recording
- **Screenshots:**
  - grim + slurp: Caelestia (`caelestia screenshot`), end-4, omarchy (pkg), ML4W, JaKooLit, serpantinum
    (pkg)
  - swappy or satty for annotation: Caelestia, end-4, JaKooLit, nwg-shell, serpantinum
  - hyprshot: Ax-Shell
  - grimblast: HyprPanel, ML4W
  - Own screencopy: DMS (Go, wlr-screencopy), Nucleus (QS `ScreencopyView`), end-4 (region selector)
- **Recording:**
  - **gpu-screen-recorder:** Caelestia, Ax-Shell, Ambxst, serpantinum, Omarchy (pkg)
  - wf-recorder: end-4, HyprPanel, serpantinum
  - ffmpeg: Nucleus

### 4.17 Theming
- **matugen (8):** end-4, Nucleus, DMS (run by its Go daemon; it can also call
  `plasma-apply-colorscheme`), HyprPanel, Ax-Shell, serpantinum, Ambxst, ML4W.
- **Own Material generator:** Caelestia (Python `materialyoucolor`), Noctalia (`template-processor.py`).
- **wallust:** JaKooLit. **pywal:** optional in HyprPanel.

### 4.18 Keyboard layout, on-screen keyboard, polkit
- **Layout:** Hyprland IPC everywhere (`hyprctl devices -j` plus the `activelayout` event on socket2).
  Caelestia uses its own plugin.
- **On-screen keyboard:** end-4 only, typing with **ydotool** (uinput daemon). No other shell has one.
- **Polkit agent:**
  - QS Polkit: end-4, Nucleus, DMS, serpantinum
  - polkit-gnome: Caelestia, nwg-shell, ML4W fallback
  - hyprpolkitagent: ML4W, JaKooLit

---

## 5. Dependency catalogue

Columns:
- **Count**: out of the 16 projects in section 1. In 5.1 it is the total of direct and via-framework
  use; in 5.2 it is direct use only. Section 4 has the split.
- **Plasma**: whether it works on KWin, based on section 3.
- **Rust**: whether it is usable from a gio/glib 0.22 program.

Licences come from `pacman -Si`, or from crates.io for crates.

### 5.1 System services (D-Bus daemons; a Rust bar talks to them through gio, with no new crate)

| Dependency | What it does | Licence | Arch | Interface | Count | Plasma |
|---|---|---|---|---|---|---|
| NetworkManager | network, Wi-Fi | LGPL-2.1+/GPL-2.0+ | extra | `org.freedesktop.NetworkManager` (system bus); `nmcli` | ~14 | yes (plasma-nm uses it) |
| BlueZ (`bluez`, `bluez-utils`) | Bluetooth | GPL-2.0-only | extra | `org.bluez`; `bluetoothctl` | 13 | yes |
| UPower | battery | GPL-2.0+ | extra | `org.freedesktop.UPower` | 13 | yes |
| power-profiles-daemon | power profiles | GPL-3.0-only | extra | `org.freedesktop.UPower.PowerProfiles` (also old `net.hadess.PowerProfiles`); `powerprofilesctl` | ~11 | yes (powerdevil wraps it) |
| PipeWire + WirePlumber + pipewire-pulse | audio | MIT (wireplumber) | extra | libpipewire, libwireplumber, Pulse protocol; `wpctl`, `pactl` | 15 | yes |
| MPRIS (protocol, served by players) | media | – | – | `org.mpris.MediaPlayer2.*` | 15 | yes |
| SNI + dbusmenu (protocol) | tray | – | – | `org.kde.StatusNotifier*`, `com.canonical.dbusmenu` | 15 | yes; kded6 owns the watcher |
| systemd-logind | brightness write, lock, inhibit, suspend | systemd | core | `org.freedesktop.login1` (`Session.SetBrightness`, `LockSession`, `Inhibit`) | ~7 | yes |
| polkit agent (hyprpolkitagent BSD-3 / polkit-gnome LGPL-2+ / polkit-kde-agent) | auth prompts | see left | extra | own | ~9 | Plasma ships polkit-kde-agent |
| xdg-desktop-portal (+ -hyprland MIT / -kde) | screenshot, screencast, file chooser | MIT / LGPL-2+ | extra | `org.freedesktop.portal.*` | indirect | yes |

### 5.2 CLIs and user daemons

| Dependency | Function | Licence | Arch | Interface | Count (direct) | Plasma |
|---|---|---|---|---|---|---|
| brightnessctl 0.5.1 | backlight | MIT | extra | CLI (sysfs + logind) | 11 | yes, but powerdevil also owns brightness |
| ddcutil 3.0.2 | external-monitor brightness | GPL-2.0+ | extra | CLI (also libddcutil) | 10 | yes (needs i2c access) |
| cliphist 0.7.0 + wl-clipboard 2.3.0 | clipboard history | GPL-3 / GPL-3.0+ | extra | CLI (`wl-paste --watch cliphist store`) | 8 | **probably yes** (ext-data-control present, wl-clipboard 2.3 supports it; not run) |
| matugen 4.2.0 | Material colour scheme from a wallpaper | GPL-2.0-only | extra | CLI + templates | 8 | yes (compositor-independent) |
| hyprsunset 0.4.0 | night light | BSD-3-Clause | extra | `hyprctl hyprsunset …` IPC | 5 | **no** (hyprland-ctm only) |
| wlsunset 0.4.0 | night light | MIT | extra | CLI (`-t/-T`), no IPC | 3 | **no** (wlr-gamma absent) |
| gammastep 2.0.11 | night light | GPL-3.0+ | extra | CLI | 2 | **no** on Wayland |
| hypridle 0.1.8 | idle daemon | BSD-3-Clause | extra | config file. It honours D-Bus, systemd and Wayland idle inhibitors (`ignore_dbus_inhibit`, `ignore_systemd_inhibit`, `ignore_wayland_inhibit`), and runs `lock_cmd` on logind's `Lock` signal (hyprland-wiki `content/hypr-ecosystem/user/hypridle.md`). The wiki does not name the D-Bus service it serves. | 4 | not checked; powerdevil does this on Plasma |
| hyprlock 0.9.7 | lock screen | BSD-3-Clause | extra | CLI | 4 | **no** (ext-session-lock absent) |
| grim 1.5.0 / slurp 1.5.0 | screenshot, region pick | MIT | extra | CLI | 6 / 5 | grim **no**; slurp probably yes |
| swappy 1.8.0 / satty 0.22.0 | annotate | MIT / MPL-2.0 | extra | CLI | 5 / 2 | yes (normal windows) |
| hyprshot 1.3.0 / grimblast | screenshot wrappers | GPL-3.0 / AUR `grimblast-git` | extra / AUR | CLI | 1 / 2 | no |
| gpu-screen-recorder 6.1.7 | recording | GPL-3.0-only | extra | CLI | 5 | it has a portal capture mode, which should work on KWin *(unverified)* |
| wf-recorder 0.6.0 | recording | MIT | extra | CLI | 3 | **no** (screencopy absent) |
| swaync 0.12.6 | notification daemon + control centre | GPL-3.0-only | extra | `swaync-client`, D-Bus `org.erikreider.swaync.cc` | 5 (Ironbar, nwg-panel, 3 bundles) | yes, but plasmashell grabs the name (previous report) |
| fuzzel 1.15 / rofi 2.1 / walker 2.17 | launchers | MIT / MIT / GPL | extra / extra / **`cachyos` repo only** (not in `extra`; AUR not checked) | CLI | 3 / 1 / 1 | yes (layer-shell) |
| blueman 2.4.6 | Bluetooth UI + pairing agent | GPL-3.0+ | extra | SNI applet | 3 | yes |
| network-manager-applet 1.36 | Wi-Fi UI + secret agent | GPL-2.0+ | extra | SNI applet | 4 | yes |
| playerctl 2.4.1 | MPRIS CLI / lib | LGPL-3.0-only | extra | CLI + GObject lib | 3 lib + several pkg | yes |
| ydotool 1.0.4 | key injection (on-screen keyboard) | AGPL-3.0+ | extra | uinput daemon | 1 | yes |
| wtype 0.4 | key injection | MIT | extra | CLI | pkg only | **no** (virtual-keyboard absent) |
| wvkbd | on-screen keyboard | GPL-3 | AUR | – | 0 | **no** |
| swayosd 0.3.2 / wob 0.16 | OSD daemons | GPL-3.0 / ISC | extra | CLI | **0** | yes |
| wallust 3.5.2 | palette generator | MIT | AUR | CLI | 1 | yes |
| wlr-randr 0.5.0 | output config | MIT | extra | CLI | 1 (Noctalia) | **no** |
| cava 1.0.0 | visualiser | MIT | extra | CLI / libcava | 4 | yes |

### 5.3 Rust crates relevant to your stack

| Crate | Version / licence | Runtime | Fits glib 0.22 without tokio? | Note |
|---|---|---|---|---|
| `gtk4-layer-shell` | 0.8.1, MIT | – | **yes** (glib ^0.22, gtk4 ^0.11) | already in `Cargo.toml` and `shell/Cargo.toml` |
| `libpulse-binding` + `libpulse-glib-binding` | 2.30.1 / 2.29.0, MIT OR Apache-2.0 | GLib main loop | **probably**: deps are `glib ^0`, `glib-sys ^0`, `libpulse-mainloop-glib-sys ^1.22` (read from crates.io). `^0` lets Cargo unify on 0.22; whether it compiles was **not built** | used by Ironbar, wayle-audio |
| `wayle-*` (systray, network, bluetooth, battery, media, notification, brightness, power-profiles, hyprland) | 0.1.x, MIT | **tokio + zbus 5** | glib 0.22 / gtk4 0.11 yes; runtime no | young, see section 2.4 |
| `system-tray` | 0.8.9, MIT | tokio + zbus 5 | no | Ironbar's tray; no Scroll (previous report) |
| `bluer` | 0.17.4, BSD-2 | tokio | no | Ironbar |
| `mpris` | 2.1.0, Apache-2.0 | blocking `dbus` (libdbus) | n/a (thread) | Ironbar; you already have gio MPRIS |
| `hyprland` | 0.3.13 stable / 0.4.0-beta.3, **GPL-3.0-or-later** | async (tokio / async-std optional) | n/a | **linking it would put a GPL-3 crate into your Apache-2.0 binary.** Not worth it: the socket protocol is about 30 lines. The HUD crate's `src/compositor.rs:240-268` already does it; the bar would need it moved into `common/` or copied |
| `material-colors` | 0.5.0, MIT OR Apache-2.0 | none (pure Rust) | yes | in-process alternative to the matugen CLI |
| `freedesktop-desktop-entry` | 0.8.4, MPL-2.0 | none | yes | but `gio::AppInfo` already does this (Astal apps uses it) |
| `wl-clipboard-rs` | 0.9.5, MIT OR Apache-2.0 | own Wayland connection | yes (no glib) | in-process alternative to the wl-clipboard CLIs |
| `nm-rs`, `astal-*` | 0.1.x | GLib | **no**, they require glib 0.21 | |
| `wireplumber` | 0.0.1 (2023) | – | – | placeholder, unusable |
| `upower_dbus` | 0.3.2 (2023) | zbus 3 | no | stale |

Linking note: your crate is `Apache-2.0`. Running CLIs and talking to daemons over D-Bus creates no
linking obligation. Linking LGPL C libraries such as libpulse or libnm dynamically is fine. Linking GPL
or AGPL code into the binary is the case to avoid: the `hyprland` crate (GPL-3), Gray and Fabric (AGPL).

---

## 6. Common core

The dependencies that appear across most projects:

| Dependency | Type | Projects (of 16) | Plasma | Arch |
|---|---|---|---|---|
| PipeWire (+ WirePlumber, pipewire-pulse) | daemon / lib | 15 | yes | extra |
| MPRIS | D-Bus protocol | 15 | yes | – |
| SNI + dbusmenu (in-process host) | D-Bus protocol | 15 | yes | – |
| NetworkManager | system D-Bus daemon | ~14 | yes | extra |
| BlueZ | system D-Bus daemon | 13 | yes | extra |
| UPower | system D-Bus daemon | 13 | yes | extra |
| Hyprland IPC sockets | socket | 13 (all Hyprland ones) | **no** | – |
| power-profiles-daemon | system D-Bus daemon | ~11 | yes | extra |
| brightnessctl | CLI | 11 | yes | extra |
| ddcutil | CLI | 10 | yes | extra |
| own `org.freedesktop.Notifications` server inside the shell | embedded | 9 | yes (once plasmashell is gone) | – |
| Quickshell (as the framework) | framework | 9 (8 shells + ML4W) | partly | extra |
| cliphist + wl-clipboard | CLI | 8 | probably yes | extra |
| matugen | CLI | 8 | yes | extra |
| PAM (own lock screen) | lib | 7 | – | core |
| logind | system D-Bus | ~7 | yes | core |
| grim + slurp | CLI | 6 / 5 | grim no | extra |
| hyprsunset | CLI + hyprctl IPC | 5 | **no** | extra |
| gpu-screen-recorder | CLI | 5 | portal mode *(unverified)* | extra |
| swaync | daemon | 5 | yes | extra |
| Open-Meteo / wttr.in | HTTP API | 5 / 3 | yes | – |
| hypridle / hyprlock | daemon / CLI | 4 / 4 | not checked / no | extra |

The common core is almost entirely **stable freedesktop D-Bus services**. The CLIs on top of them are
small and packaged in `extra`. Each framework wraps the same system services, so going without a
framework loses nothing at the service level.

---

## 7. Recommendations for a Rust/gio bar that must run on Plasma and Hyprland

This section picks the shared dependencies first and the compositor-specific ones second, prefers
`extra` packages, and prefers stable D-Bus or CLI interfaces.

### 7.1 The one real decision

1. **Stay pure gio (recommended default).** Talk to the system D-Bus services in section 5.1 directly
   with `gio::DBusProxy` / `DBusConnection`, as `src/media.rs` and `src/compositor.rs` already do. Run
   the CLIs from section 5.2 with `gio::Subprocess`. This adds no crate and no second event loop, and
   each service API is stable and documented. The cost is writing the tray host and small service
   wrappers yourself.
2. **Accept one tokio thread and take a bundle.** `wayle-*` is MIT, already on glib 0.22 / gtk4 0.11, and
   covers tray (with Scroll, xdg-activation and a GTK4 menu adapter), network, Bluetooth, battery,
   profiles, media, notifications and brightness. Alternatively, `system-tray` + `bluer`. The costs:
   tokio + zbus in the binary, a channel bridge to the GTK main loop, the `tokio::spawn`-in-GTK-callback
   caveat, and the risk of 0.1.x crates.

Do not mix the two without meaning to. Picking "gio for most things, `system-tray` for the tray" still
pulls in all of tokio. If tokio ever comes in, take the whole wayle set rather than one crate.

### 7.2 Per function (for option 1; differences for option 2 noted)

| Function | Plasma | Hyprland | Dependency to add | Why |
|---|---|---|---|---|
| Workspaces | gio → `org.kde.KWin /VirtualDesktopManager` (`desktops`, `current`, signals; verified here) | own client on `$XDG_RUNTIME_DIR/hypr/$HIS/.socket.sock` + `.socket2.sock` events (`workspace>>`, `activewindow>>`, `activelayout>>`) | none | No shell supports KWin. The `hyprland` crate is GPL-3 and async. `hypr_request` already exists in the HUD crate (`src/compositor.rs`), not yet in `shell/`. |
| Window list / focused window | existing KWin-script push (`watch.js`) + krunner WindowsRunner | `hyprctl clients -j` / socket + socket2 events | none | wlr-foreign-toplevel is absent on KWin, so the Quickshell, Ironbar and Waybar approaches don't apply. |
| Tray host | register as host with kded6's watcher | own watcher fallback | none (option 1) or `wayle-systray` (option 2) | Every shell hosts it in-process. See previous report for the host/menu details. |
| Notifications | swaync after plasmashell is gone | swaync | `swaync` (extra) | Same as previous report. Most modern shells embed a server; that is a later "write it" option. |
| Audio | `wpctl` / `pactl subscribe` (what `common/src/audio.rs` already uses) or libpulse | same | optional `libpulse-binding` + `libpulse-glib-binding` (MIT/Apache, needs your OK; 0.22 build untested) | PipeWire-pulse runs on both. Under the names I queried, crates.io had no usable WirePlumber crate: `wireplumber` is a 0.0.1 placeholder from 2023. |
| Media | existing gio MPRIS | same | none | universal |
| Network | gio → NetworkManager | same | none; `nmcli` for connect-with-password; `nm-applet` (extra) as secret agent on Hyprland only | every shell uses NM |
| Bluetooth | gio → `org.bluez` | same | `blueman` (extra) for pairing on Hyprland | Plasma has bluedevil's agent in kded6 |
| Battery / profiles | gio → UPower, `org.freedesktop.UPower.PowerProfiles` | same | none | universal |
| Brightness | gio → `org.kde.ScreenBrightness` (powerdevil owns brightness and its OSD hooks; previous report) | read sysfs, write with logind `Session.SetBrightness` via gio (no root, no CLI); `ddcutil` (extra) for external monitors | `ddcutil` optional | brightnessctl is the most common choice, but logind is the same mechanism without a process spawn |
| Night light | gio → `org.kde.KWin.NightLight` (hold the cookie) | `hyprsunset` + `hyprctl hyprsunset temperature N` / `identity` / `gamma`; query with `hyprctl hyprsunset temperature` (omarchy-shell does exactly this) | `hyprsunset` (extra, BSD-3), Hyprland only | wlsunset/gammastep cannot work on KWin, and hyprsunset has IPC. This answers the previous report's "hyprsunset IPC" question. |
| Idle inhibit | `org.freedesktop.ScreenSaver.Inhibit` + `PowerManagement.Inhibit` on your own connection (previous report) | the bar's own Wayland idle-inhibit surface, or a logind `Inhibit("idle")` fd. hypridle honours Wayland, systemd and D-Bus inhibitors (wiki). | none | idle-inhibit is present on both. Whether `gtk::Application::inhibit` uses it on Wayland was not checked. |
| Lock | `loginctl lock-session` / logind `LockSession`. That kscreenlocker reacts to it is *unverified* | same. The hypridle wiki confirms that `loginctl lock-session` "only emits logind's `Lock` signal"; hypridle then runs `lock_cmd = pidof hyprlock \|\| hyprlock` | `hypridle` + `hyprlock` (extra), Hyprland only | one call for both compositors; the bar never draws a lock screen |
| Clipboard | `cliphist` + `wl-clipboard` | same | `cliphist`, `wl-clipboard` (extra) | 8 projects use it; ext-data-control is on this KWin. Run `wl-paste --watch cliphist store` from the bar's session. Not run on Plasma yet. |
| Launcher / desktop entries | `gio::AppInfo::all()` + `gio::AppInfoMonitor` | same | none | in gio already (what Astal apps uses) |
| Weather | Open-Meteo (no key) | same | an HTTP client: `curl` CLI via `gio::Subprocess` (no crate), or a crate needing your OK | the most common keyless provider. **Caveat:** a comment in Omarchy's `shell/plugins/panels/weather/Panel.qml` says "Open-Meteo's API answers curl's default User-Agent with 403 Forbidden", so send your own `-A` user agent (not tested here). |
| Calendar | `gtk::Calendar`; events via `khal` if wanted | same | optional `khal` | only 2 shells show events |
| OSD | draw your own | same | none | every shell draws its own; plasmashell's OSD is unavailable (previous report) |
| Screenshot | `org.freedesktop.portal.Screenshot` via gio. Verified present here: `busctl --user introspect org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop` lists `Screenshot` (version 2) and `PickColor` | same portal (xdg-desktop-portal-hyprland implementing Screenshot is *from memory, unverified*), or `grim` + `slurp` | none for the portal; `grim`, `slurp` (extra) Hyprland only | grim cannot work on KWin, and the portal is one code path for both |
| Recording | `gpu-screen-recorder -w portal` *(portal mode unverified)* | `gpu-screen-recorder` | `gpu-screen-recorder` (extra, GPL-3 CLI) | most-used recorder; wf-recorder is wlroots-only |
| Theming | `matugen` CLI writing a GTK CSS template | same | `matugen` (extra, GPL-2 CLI) or `material-colors` crate (MIT/Apache, needs OK) | 8 projects use matugen; the crate avoids a process spawn |
| Keyboard layout | gio → `org.kde.keyboard` (previous report) | `hyprctl switchxkblayout` + `activelayout>>` event | none | |
| On-screen keyboard | skip (KWin has its own virtual keyboard) | skip (end-4 is alone with ydotool) | – | |
| Polkit agent | not the bar's job (polkit-kde-agent) | `hyprpolkitagent` (extra, BSD-3) started by the session | – | |

Packages to install on the Hyprland side only: hyprsunset, hypridle, hyprlock, hyprpolkitagent,
grim, slurp, blueman, network-manager-applet, swaync. On Plasma add swaync, cliphist and
wl-clipboard. All are in `extra`. This is a list, not an instruction; nothing was installed.

---

## 8. What no dependency covers (must be written)

1. **The compositor dispatch layer.** A small trait or enum with a KWin backend and a Hyprland backend
   for workspaces, window list, focus, keyboard layout and night light. Neither side has a library
   that serves both. The HUD crate's `src/compositor.rs::detect()` is the start of it. The bar crate
   (`shell/`) would need that code shared through `common/`.
2. **The KWin backends.** Virtual desktops over D-Bus, and the window list through the existing
   KWin-script push. No surveyed shell has any KWin code to borrow.
3. **The Hyprland socket client:** request socket plus the line-based socket2 event stream on the GLib
   loop. It is small (`src/compositor.rs:240-268` already does requests), and avoiding the
   GPL-3 `hyprland` crate is worth the ~100 lines.
4. **The tray host and its GTK4 menus** (option 1). This means the dbusmenu → `gio::Menu` translation,
   which GTK4 has no library for. About 600-1000 lines (previous report's estimate). Option 2 replaces
   this with wayle-systray.
5. **All UI:** OSDs, popups/panels, notification UI if you ever embed the server, and the calendar and
   weather views. Every surveyed shell writes these itself.
6. **Thin service wrappers** over NM, BlueZ, UPower, PowerProfiles, logind, KWin NightLight and
   ScreenBrightness. Each is a few `DBusProxy` property reads plus a `g-properties-changed` handler.
7. **Glue logic:** Plasma-style Airplane mode (previous report), parsing of the weather JSON, and
   applying matugen output to the GTK CSS.

---

## 9. Not verified / open questions

- That cliphist/wl-clipboard, slurp and gpu-screen-recorder's portal mode actually run on this KWin.
  The protocol evidence points one way, but none of them was run.
- Whether KWin restricts `org_kde_plasma_window_management` to clients with `X-KDE-Wayland-Interfaces`.
- Which D-Bus name hypridle serves for "D-Bus idle inhibit events" (the wiki says it honours them,
  but does not name the service), and whether xdg-desktop-portal-hyprland implements Screenshot (from
  memory).
- Whether kscreenlocker locks on `loginctl lock-session` on this Plasma.
- Whether `libpulse-glib-binding` 2.29.0 actually builds against glib 0.22. The manifest allows it.
- Whether GTK4's `Application::inhibit` on Wayland uses idle-inhibit or the portal.
- Noctalia v5 (native C++) was mapped only at package level (`extra/noctalia` deps: sdbus-cpp,
  libpipewire, libwireplumber, pam, polkit, libqalculate, libical, libsecret; optional ddcutil,
  power-profiles-daemon, upower). The per-function table uses v4.7.7.
- Omarchy's weather provider (wttr.in vs Open-Meteo), and its battery and audio services, were not read.
- Ambxst's tray, workspaces and clipboard are from its `AGENTS.md` only. serpantinum's Hyprland
  workspaces and weather are from docs or search hits.
- The project counts in sections 5 and 6 are hand tallies from the per-function lists. Treat them as
  ±1.
