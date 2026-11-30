# Research: Plasma system tray applets, their backends, and replacements for the HUD bar

Date: 2026-11-19. Installed: Plasma 6.8.2 (plasma-workspace, plasma-pa, bluedevil, powerdevil,
plasma-nm, kdeplasma-addons, kscreen, plasma-desktop), kdeconnect 26.08.3.

## How to read this

- **Sources.** Quotes come from the GitHub mirrors under `github.com/KDE/*`. `@6.8` means branch
  `Plasma/6.8`, which matches the installed packages. `@master` means the current development branch
  (6.9 dev). If a line number is given without a ref, it is `@master` and I checked that the same code
  exists on `@6.8`. KDE Connect was read from the installed files in
  `/usr/share/plasma/plasmoids/org.kde.kdeconnect/`.
- **Bus owners.** "Owner" columns come from `busctl --user list` on this machine, taken while
  plasmashell was running. That shows which process owns each name, so it shows directly what dies
  with plasmashell.
- **Unverified items** are marked *(unverified)*.

### Rule 1: how the tray delivers clicks (needed for every "middle" cell)

The tray wraps every applet in `applets/systemtray/qml/AbstractItem.qml`. Its own `MouseArea` has
`acceptedButtons: Qt.AllButtons` (@6.8 line 72) and sits *below* the applet (`z: 0` in the visible
row, line 67). `PlasmoidItem.qml` @6.8 then forwards the event:

```qml
// applets/systemtray/qml/PlasmoidItem.qml @6.8 lines 48-49, 67, 85
if (mouseArea && mouse.button !== Qt.RightButton) {
    mouseArea.clicked(mouse)          // calls the applet's onClicked for ANY non-right button
...
mouseArea.onPressed(mouse)
...
mouseArea.wheel(wheel)
```

`findMouseArea()` returns the compact representation if it *is* a `MouseArea`, or else a child
`MouseArea` that fills it. This call goes around the applet's own `acceptedButtons` filter. So:

- An applet with an **explicit middle-button branch** gets its own action.
- An applet using the **default compact representation**
  (`plasma-desktop/desktoppackage/contents/applet/DefaultCompactRepresentation.qml` @6.8 lines 74-75)
  gets:
  ```qml
  if (mouse.button === Qt.MiddleButton) {
      Plasmoid.secondaryActivated();
  ```
  The middle-click then does whatever the applet's `Plasmoid.onSecondaryActivated` handler does, or
  nothing if there is no handler. `secondaryActivated` is documented in `libplasma/src/plasma/applet.h`
  as "Emitted when activation is requested due to, for example, middle click. \since 6.3".
- An applet whose **custom `MouseArea.onClicked` ignores the button** treats middle-click like
  left-click. I worked this out from the forwarding code above and did **not test it live**.

To find which applets have no `onSecondaryActivated` handler, I searched GitHub code across the whole
KDE org. Only `bluedevil` and `plasma-nm` use it among the tray applets. Code search can miss files, so
the "no handler" cells rely on that search plus reading each applet's `main.qml` @6.8.

### Rule 2: SNI items (third-party tray icons) in Plasma's tray

From `applets/systemtray/qml/StatusNotifierItem.qml` @6.8 lines 44-85 and
`statusnotifieritemsource.cpp` @6.8:

| Input | What Plasma does |
|---|---|
| Left | `Activate(x,y)`. If `ItemIsMenu` is true, it opens the menu instead. |
| Middle | `SecondaryActivate(x,y)` (line 71-72: `case Qt.MiddleButton: Plasmoid.secondaryActivate(...)`) |
| Right | Shows the item's `com.canonical.dbusmenu` menu through `DBusMenuImporter`. If the item has no menu, it calls `ContextMenu(x,y)`. |
| Wheel | `Scroll(delta, "vertical")` and/or `Scroll(delta, "horizontal")`, sending raw `angleDelta`. It never sends a delta of 0 (comment: "some clients seem to break (kmix)"). |
| Wayland | It also calls `ProvideXdgActivationToken(token)` (a KDE extension), so the app may raise its window. |

### Cross-cutting findings

1. **OSDs die with plasmashell.** The volume, mute, power-profile and inhibition OSDs are all D-Bus
   calls to `org.kde.plasmashell /org/kde/osdService`. Sources: `plasma-pa/src/kded/audioshortcutsservice.cpp`
   lines 30-31, `powerdevil/applets/batterymonitor/plugin/powerprofilescontrol.cpp` line 373 and
   `inhibitmonitor_p.cpp`. Powerdevil's brightness OSD is very likely the same *(unverified)*. Without
   plasmashell those calls fail and nothing appears. The bar has to draw its own OSD.
2. **Inhibitions are tied to the caller's D-Bus connection.** KWin Night Light `inhibit()` stores the
   cookie under `QDBusContext::message().service()` and watches that name
   (`kwin/src/plugins/nightlight/nightlightdbusinterface.cpp` lines 224-236). Powerdevil's PolicyAgent
   does the same (`addInhibitionWithExplicitDBusService(..., message().service())` and
   `onServiceUnregistered`, `daemon/powerdevilpolicyagent.cpp` lines 516, 622, 699). So a one-shot
   `busctl`/`gdbus call` inhibition ends the moment the CLI exits. The bar must make the call on its
   **own long-lived gio connection** and keep the cookie. A side effect: if the HUD crashes, the
   inhibition is released.
   `org.freedesktop.ScreenSaver.Inhibit` is owned by `kwin_wayland` here. The freedesktop spec expects
   the same behaviour, but I did not check KWin's code for it *(unverified)*.
3. **Global shortcuts are owned by KWin.** On this machine `org.kde.kglobalaccel` is owned by
   `kwin_wayland`, and `org.kde.kded6` runs as `plasma-kded6.service`. Both survive without plasmashell.
   They do not exist on Hyprland unless you start them.

### Owners on this machine (with plasmashell running)

| Bus name | Owner process | Survives without plasmashell? |
|---|---|---|
| `org.freedesktop.Notifications` | plasmashell | **No** |
| `org.kde.JobViewServer`, `org.kde.kuiserver` | plasmashell | **No** (KIO copy progress has nowhere to go) |
| `org.kde.klipper` | plasmashell | **No** |
| `org.kde.plasmashell` (`/org/kde/osdService`) | plasmashell | **No** |
| `org.kde.StatusNotifierWatcher` | kded6 | Yes (Plasma only) |
| `org.kde.kded6` | kded6 | Yes |
| `org.kde.kglobalaccel` | kwin_wayland | Yes (Plasma only) |
| `org.kde.KWin.NightLight`, `org.kde.keyboard`, `org.kde.KWin`, `org.freedesktop.ScreenSaver` | kwin_wayland | Yes (Plasma only) |
| `org.kde.Solid.PowerManagement`, `org.kde.ScreenBrightness`, `org.freedesktop.PowerManagement(.Inhibit)` | org_kde_powerdevil (`plasma-powerdevil.service`) | Yes |
| `org.kde.NightTime` | knighttimed (`plasma-knighttimed.service`) | Yes |
| `org.kde.kdeconnect` | kdeconnectd | Yes (also D-Bus activatable) |
| `org.kde.kscreen.osdService` | (activatable) | Yes |
| `org.kde.xembedsniproxy` | xembedsniproxy (own unit) | Yes |

System-bus services (NetworkManager, BlueZ, UPower, power-profiles-daemon, UDisks2) do not depend on
the desktop at all. All of them are installed here.

---

## Shown applets

### org.kde.plasma.volume (plasma-pa)

| | |
|---|---|
| Left | Toggles the popup (`main.expanded = !wasExpanded`). |
| **Middle** | `applet/main.qml` @6.8 lines 221-226: `acceptedButtons: Qt.LeftButton \| Qt.MiddleButton` … `} else if (mouse.button == Qt.MiddleButton) { GlobalService.globalMuteSinks(); }`. This runs on **press**, not release. The tooltip says "Middle-click to mute all audio". |
| Scroll | 120 units of `angleDelta` = one step: `GlobalService.volumeUp()/volumeDown()`. With Shift: `volumeUpSmall()/volumeDownSmall()`. Horizontal scroll counts as inverted vertical (master 234-262). |
| Backend | `src/qml/globalservice.cpp` does **not** touch PulseAudio. It first calls `org.kde.kded6 /kded loadModule("audioshortcutsservice")`, then calls `org.kde.kglobalaccel /component/kmix org.kde.kglobalaccel.Component.invokeShortcut("mute")`. Scroll uses the same path with `increase_volume`, `decrease_volume`, `increase_volume_small` and `decrease_volume_small`. The work is done by the kded6 module `audioshortcutsservice` (`src/kded/audioshortcutsservice.cpp`), which talks to PulseAudio/PipeWire-pulse through libpulse. Its "mute" is a **global mute of all sinks** that remembers which sinks were already muted (`globalMuteSinksMutedDevices`, lines 400-457). The popup's device and stream lists use libpulse in-process. |
| Survives without plasmashell | **Yes** for the action (kded6 + kglobalaccel/KWin). **No** for the OSD. |
| Replacement options | (a) Copy Plasma's behaviour exactly with one gio call: `invokeShortcut("mute")` on `/component/kmix`. The HUD already calls `org.kde.kglobalaccel.Component` in `src/main.rs`/`src/mediakeys.rs`. (b) Keep the current `wpctl`/`pactl subscribe` path in `src/audio.rs`. That mutes only the default sink, which is a different result. (c) [`libpulse-binding`](https://crates.io/crates/libpulse-binding) 2.30.1 (MIT OR Apache-2.0) plus [`libpulse-glib-binding`](https://crates.io/crates/libpulse-glib-binding) 2.29.0, which runs on the GLib main loop. It declares `glib ^0`, so it should accept glib 0.22, but I have not built it *(unverified)*. (d) [`pipewire`](https://crates.io/crates/pipewire) 0.10.1 (MIT) has its own loop and needs a thread. (e) Astal WirePlumber (GLib/GObject, LGPL-2.1, Rust crate `astal-wp`): see the Astal note under the tray host. |
| **Recommendation** | On Plasma, use `invokeShortcut` for middle-click and scroll (identical semantics, no new dependency). On Hyprland, fall back to `wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle` (default sink only). The bar draws its own OSD. |

### org.kde.plasma.bluetooth (bluedevil)

| | |
|---|---|
| Left | Toggles the popup (default compact representation). |
| **Middle** | `src/applet/qml/main.qml` @6.8 lines 95-97: `Plasmoid.onSecondaryActivated: { toggleBluetoothAction.trigger(); }`. Triggering the checkable action flips it and runs `setBluetoothEnabled(checked)`, which sets `BluezQt.Manager.bluetoothBlocked = !enable` and `adapter.powered = enable` for every adapter (lines 99-105). Tooltip: "Middle-click to disable Bluetooth" / "Bluetooth is disabled; middle-click to enable". |
| Scroll | None. |
| Backend | BluezQt (in-process) talking to `org.bluez` on the system bus (`ObjectManager`, `Adapter1.Powered`, `Device1`). rfkill is written directly through `/dev/rfkill` (`bluez-qt/src/rfkill.cpp` line 95). Here `/dev/rfkill` is user-writable because of the udev rule `70-uaccess.rules:97 KERNEL=="rfkill" … TAG+="uaccess"`. The pairing agent and OBEX live in the kded6 module `bluedevil` (`src/kded/bluezagent.cpp`, `obexagent.cpp`). |
| Survives without plasmashell | **Yes**: bluetoothd, plus the agent in kded6. On Hyprland there is no pairing agent unless something provides one. |
| Replacement options | (a) gio directly: `org.bluez` `GetManagedObjects` plus a `Properties.Set` of `Adapter1.Powered`, with the rfkill write through `/dev/rfkill` or the util-linux `rfkill block/unblock bluetooth` CLI. (b) [`bluer`](https://crates.io/crates/bluer) 0.17.4 (BSD-2-Clause), which needs **tokio**. (c) Astal Bluetooth (GLib, LGPL-2.1; crate `astal-bluetooth`). (d) `blueman-applet` (GPL-3.0-or-later, in the repos). It shows up as an SNI item and brings its own agent, but its UI is GTK3 and not your style. |
| **Recommendation** | Use gio + `/dev/rfkill` for the toggle and device list: small, no runtime. On Hyprland, add `blueman-applet` only for pairing. |

### org.kde.plasma.brightness ("Brightness & Color": powerdevil + Night Light)

| | |
|---|---|
| Left | Toggles the popup. |
| **Middle** | **@6.8 (installed)**, `applets/brightness/main.qml` lines 212-215: `if (mouse.button == Qt.MiddleButton) { if (nightLightControl.enabled) { NightLightInhibitor.toggleInhibition(); } }`. That is `org.kde.KWin.NightLight.inhibit()`/`uninhibit(cookie)` (`plugin/nightlightinhibitor.cpp` @6.8), and it does nothing if Night Light is disabled. **@master (upcoming)**, lines 228-229: `nightLightControl.activateOrDeactivate()`. This clears a temporary override, or else calls `activateUntil(nextMorning)` / `deactivateUntil(nextEvening)` with times from `org.kde.NightTime` (knighttimed). **Those methods are not on the installed KWin**: `busctl --user introspect org.kde.KWin.NightLight /org/kde/KWin/NightLight` lists only `inhibit`, `uninhibit`, `preview` and `stopPreview`. |
| Scroll | Screen brightness (master 203-221). A delta under 120 (touchpad) calls `AdjustBrightnessRatio(delta/120*0.05)`. A wheel step calls `AdjustBrightnessStep(Increase/Decrease)`, or the `…Small` variants with Shift. |
| Backend | Screen: `org.kde.ScreenBrightness` `/org/kde/ScreenBrightness` (methods `AdjustBrightnessRatio`, `AdjustBrightnessStep`; per display `org.kde.ScreenBrightness.Display.SetBrightnessWithContext`), owned by powerdevil. Keyboard backlight: `org.kde.Solid.PowerManagement /org/kde/Solid/PowerManagement/Actions/KeyboardBrightnessControl`. Night Light: `org.kde.KWin.NightLight` (KWin). |
| Survives without plasmashell | **Yes** (powerdevil + KWin). The Night Light inhibition is tied to the caller's connection (cross-cutting finding 2). |
| Replacement options | (a) gio calls to the services above. (b) Hyprland: [`brightness`](https://crates.io/crates/brightness) 0.8.0 (0BSD), which uses zbus 5 and logind `SetBrightness`, with an optional `blocking` feature. Or the `brightnessctl` CLI. Night Light on Hyprland: `hyprsunset` with its IPC *(unverified)*. |
| **Recommendation** | Use gio to `org.kde.ScreenBrightness` for scroll. For middle-click, call KWin `inhibit`/`uninhibit` on the bar's own connection, only when `enabled` is true (6.8 semantics). Switch to `activateUntil` once KWin has it. |

### org.kde.plasma.networkmanagement (plasma-nm)

| | |
|---|---|
| Left | Toggles the popup. |
| **Middle** | `applet/main.qml` @6.8 lines 70-74: `Plasmoid.onSecondaryActivated: { if (mainWindow.airplaneModeAvailable) { mainWindow.planeModeSwitchAction.trigger(); } }`. This toggles **Airplane Mode** and only does so when a Wi-Fi or modem device exists. Tooltip: "Middle-click to turn on/off Airplane Mode". |
| Scroll | None. |
| Backend | `libs/handler.cpp` `Handler::enableAirplaneMode` (lines 523-540). When turning it on, it saves the current `WirelessEnabled`/`WwanEnabled` and then switches off Bluetooth (`org.bluez` `Adapter1.Powered=false` for each adapter, through `ObjectManager.GetManagedObjects`), Wi-Fi and WWAN. When turning it off, it switches Bluetooth back on and restores only the radios that were on before. The state is stored in plasma-nm's own config (`PlasmaNM.Configuration.airplaneModeEnabled`). The NetworkManager parts use NetworkManagerQt against `org.freedesktop.NetworkManager` (system bus). The secret agent, which handles Wi-Fi password prompts, lives in the kded6 module `networkmanagement` (`kded/secretagent.cpp`). |
| Survives without plasmashell | **Yes** (NetworkManager, plus the secret agent in kded6). On Hyprland there is no secret agent unless nm-applet or similar is running. |
| Replacement options | (a) gio: `org.freedesktop.NetworkManager` properties `WirelessEnabled`/`WwanEnabled` (settable, polkit-checked) plus the BlueZ call above. (b) [`networkmanager`](https://crates.io/crates/networkmanager) 0.5.0 (MIT OR Apache-2.0), blocking `dbus` crate. (c) [`nm-rs`](https://crates.io/crates/nm-rs) 0.1.3 (MIT), libnm GIR bindings, but it requires **glib 0.21** (you use 0.22). (d) Astal Network (crate `astal-network`, also glib 0.21). (e) `nm-applet` (network-manager-applet, GPL-2.0-or-later) as an SNI item: gives you the secret agent and menus, but GTK3 styling. |
| **Recommendation** | Use gio and reimplement `enableAirplaneMode`; it is about 40 lines and the bar keeps its own saved state. Open the connection list or editor externally (`kcmshell6 kcm_networkmanagement`). |

### org.kde.plasma.battery ("Power & Battery")

| | |
|---|---|
| Left | Toggles the popup. |
| **Middle** | `applets/batterymonitor/main.qml` @6.8 lines 237-238: `if (mouse.button === Qt.MiddleButton) { batterymonitor.inhibitionChangeRequested(!inhibitionControl.isManuallyInhibited);`. This toggles "**disable automatic sleep and screen locking**". Tooltip: "Middle-click to disable automatic sleep and screen locking". |
| Scroll | Changes the power profile by `round(delta/120)` steps through `profiles`, clamped at the ends (master 244-263). It does nothing if power-profiles-daemon is missing. |
| Backend | Inhibit (`plugin/inhibitmonitor_p.cpp`): `org.freedesktop.PowerManagement.Inhibit /org/freedesktop/PowerManagement/Inhibit Inhibit(app, reason)` → cookie, **plus** `org.freedesktop.ScreenSaver /ScreenSaver Inhibit`. The first is owned by powerdevil, the second by KWin. Profiles: `org.kde.Solid.PowerManagement /org/kde/Solid/PowerManagement/Actions/PowerProfile`, which wraps power-profiles-daemon (`org.freedesktop.UPower.PowerProfiles`). Battery data: `BatteryControlModel` (`plasma-workspace/components/batterycontrol/batterycontrol.cpp`) reads `org.freedesktop.UPower` directly. |
| Survives without plasmashell | **Yes** (powerdevil, KWin, UPower, ppd). Both inhibitions are tied to the caller's connection (cross-cutting finding 2). |
| Replacement options | (a) gio to the same names. (b) Hyprland: `org.freedesktop.login1.Manager.Inhibit("sleep:idle", …)` returns an fd that you hold, plus Wayland idle-inhibit. Profiles: `org.freedesktop.UPower.PowerProfiles` `ActiveProfile`. (c) [`upower_dbus`](https://crates.io/crates/upower_dbus) 0.3.2 (MIT): zbus **3**, last release 2023. (d) [`starship-battery`](https://crates.io/crates/starship-battery) 0.12.0 (ISC): blocking sysfs reads, no events. |
| **Recommendation** | Use gio for everything. Hold both inhibit cookies on the bar's own connection. Use UPower `DisplayDevice` for the icon. |

### Tray expander (org.kde.plasma.systemtray.expand, `ExpanderArrow.qml`)

| | |
|---|---|
| Left | `TapHandler { … onTapped: systemTrayState.expanded = !tooltip.wasExpanded; … }` (@6.8 lines 43-50). |
| **Middle** | **None.** A `TapHandler` accepts only the left button by default, and no other handler exists. |
| Scroll | None. |
| Icons | For a bottom panel: `arrow-up-symbolic` when collapsed and `arrow-down-symbolic` when expanded, cross-faded with a 180° rotation. Top, left and right edges use the matching other directions. |
| Backend | None (UI only). |
| **Recommendation** | Build it yourself in GTK4. Nothing to reuse. |

---

## Hidden / passive applets

Middle-click classes follow Rule 1.

| Applet | Left | Middle | Scroll | Backend (owner) | Survives without plasmashell | Replacement / recommendation |
|---|---|---|---|---|---|---|
| **org.kde.kdeconnect** | Toggles popup (`CompactRepresentation.qml` installed, lines 35-37) | **No dedicated action.** The custom `onClicked` ignores the button, so in the tray middle also toggles the popup (worked out from code, not tested live) | None | `org.kde.kdeconnect` (kdeconnectd), `/modules/kdeconnect/...` | **Yes** (own daemon, autostart + D-Bus activation) | Call `org.kde.kdeconnect` from gio, or let `kdeconnect-indicator` (ships with kdeconnect) appear as an SNI item in your tray host. **Rec:** SNI indicator first, custom UI later. |
| **org.kde.plasma.clipboard** (Klipper) | Toggles popup | **None** (default compact representation, no `onSecondaryActivated`) | None | Klipper is a **shared library loaded by plasmashell**. `klipper/CMakeLists.txt` builds only `add_library(klipper SHARED …)`, `org.kde.klipper.desktop` has `Exec=/usr/bin/false`, and `org.kde.klipper` is owned by plasmashell | **No** | Plasma Wayland: `wl-clipboard` + `cliphist`, or `copyq` (GPL, own UI, CLI; licence variant *unverified*). Whether KWin offers the data-control protocol these need is *(unverified)*. Hyprland: `wl-clipboard` + `cliphist`. **Rec:** `cliphist`, with a bar popup listing `cliphist list`. |
| **org.kde.plasma.notifications** | Toggles popup | `CompactRepresentation.qml` @6.8 lines 37-38: `if (mouse.button === Qt.MiddleButton) { Notifications.Globals.toggleDoNotDisturbMode();`. **Toggles DND**: if inhibited it revokes, otherwise it sets `notificationsInhibitedUntil` to now + 1 year (`global/Globals.qml` 779-796) | None | Server inside plasmashell (`libnotificationmanager/server_p.cpp`), owner plasmashell | **No** | See the notification server section. **Rec:** swaync, with middle-click running `swaync-client -d`. |
| **org.kde.plasma.mediacontroller** | Toggles popup | `CompactRepresentation.qml` @6.8 lines 96-97: `case Qt.MiddleButton: root.togglePlaying()`. That calls `Pause()` if playing, otherwise `Play()` (`main.qml` 187-195). **Back/Forward** mouse buttons call `previous()`/`next()` | Player volume `changeVolume(±volumePercentStep/100)` for every 120 units | MPRIS `org.mpris.MediaPlayer2.*` (in-process libkmpris). Media keys are handled by the kded6 `mprisservice` module | **Yes** (players own their names) | The HUD already has MPRIS in `src/media.rs`. **Rec:** reuse it and add middle = Play/Pause and back/forward = Previous/Next. |
| **org.kde.plasma.devicenotifier** | Toggles popup | **None** (default compact representation, no handler) | None | Solid, which talks to `org.freedesktop.UDisks2` (system bus). Automount is the kded6 `device_automounter` module | **Yes** | gio directly to UDisks2. `gio::VolumeMonitor` only sees removable drives if **gvfs** is installed, and gvfs is not installed here. Or `udiskie` (MIT, SNI). **Rec:** gio to UDisks2 for the list, eject and unmount. |
| **org.kde.kscreen** | Toggles popup | **None** (default compact representation, no handler) | None | libkscreen (KWin output management, in-process). Presentation mode reads powerdevil inhibitions through the `powermanagement` P5Support engine. Layout OSD is `org.kde.kscreen.osdService` (activatable) | **Yes** for the services | **Rec:** skip, or a button that opens `kcmshell6 kcm_kscreen`. Hyprland: `hyprctl keyword monitor …` / kanshi. |
| **org.kde.plasma.keyboardlayout** | Next layout (`KeyboardLayoutSwitcher.qml` @6.8 line 16 `onClicked: keyboardLayout.switchToNextLayout()`) | **No dedicated action.** The `onClicked` ignores the button, so middle = next layout in the tray (worked out from code, not tested live) | Wheel up = previous, wheel down = next (lines 26, 30) | `org.kde.keyboard /Layouts` (owner **kwin_wayland**) | **Yes** (Plasma only) | gio to `org.kde.keyboard`. Hyprland: `hyprctl switchxkblayout` plus the `activelayout` event on socket2. **Rec:** gio. |
| **org.kde.plasma.keyboardindicator** (Caps/Num Lock, latched modifiers) | Toggles popup (@6.8 line 83) | **No dedicated action.** Forwarded middle also toggles the popup (worked out from code) | None | `KModifierKeyInfo` (KGuiAddons, in-process). On Wayland it presumably uses KWin's keystate protocol *(unverified)*. Status is Hidden unless something is active | In-process only | **Rec:** low priority. GDK can report Caps/Num Lock through `gdk::Device::caps_lock_state()`/`num_lock_state()` on the keyboard device *(not checked whether these work on layer-shell surfaces)*. |
| **org.kde.plasma.manage-inputmethod** (on-screen keyboard) | `Plasmoid.activated()` (@6.8 line 57): force-show the virtual keyboard, hide it, or open settings, depending on state | **No dedicated action.** Forwarded middle does the same as left (worked out from code) | None | `org.kde.KWin /VirtualKeyboard` (`components/keyboardlayout/virtualkeyboard.cpp`) | **Yes** (Plasma only) | **Rec:** skip unless you use touch. |
| **org.kde.plasma.cameraindicator** | Toggles popup | **None** (default compact representation, no handler) | None | PipeWire monitor (`org.kde.pipewire.monitor`, in-process) | In-process only | [`pipewire`](https://crates.io/crates/pipewire) crate, or watch `pw-dump`. **Rec:** later. |
| **org.kde.plasma.weather** | Toggles popup (@6.8 `CompactRepresentation.qml` lines 45-47) | **No dedicated action.** Forwarded middle also toggles (worked out from code) | None | In-process weather "ion" plugins (BBC, DWD, EnvCan, NOAA, Open-Meteo). Plugin layout read on master; 6.8 not checked file by file | In-process only | **Rec:** Open-Meteo HTTP from the bar if wanted. Nothing to reuse. |
| **org.kde.plasma.addons.katesessions** | Toggles popup | **None** (default compact representation, no handler) | None | `org.kde.plasma.private.profiles` `ProfilesModel { appName: "kate" }`, which reads Kate's session list and launches Kate | In-process only | **Rec:** skip. |
| **org.kde.plasma.dwellclicker** | Toggles popup | **None** (default compact representation, no handler) | None | `org.kde.KWin.DwellClicker /org/kde/KWin/DwellClicker`, property `button`. Hidden unless KWin registers that service (accessibility feature on) | **Yes** (Plasma only) | **Rec:** skip. |

---

## Tray host (StatusNotifierItem host + dbusmenu)

The host side means registering `org.kde.StatusNotifierHost-…`, reading items from the watcher,
tracking properties, and rendering `com.canonical.dbusmenu` menus. On Plasma the watcher
`org.kde.StatusNotifierWatcher` is a **kded6 module** (`plasma-workspace/statusnotifierwatcher`,
`kcoreaddons_add_plugin(... INSTALL_NAMESPACE "kf6/kded")`), so it survives without plasmashell. On
Hyprland there is no watcher unless your host library provides one, or you run kded6. XEmbed-only
apps need `xembedsniproxy`, which has its own unit here.

Note: **GIO's `GDBusMenuModel` speaks `org.gtk.Menus`, not `com.canonical.dbusmenu`**, so GTK4 cannot
consume SNI menus natively. You need a translator (Astal uses `appmenu-glib-translator`) or you build
`gtk::PopoverMenu`/`gio::Menu` from the parsed tree yourself.

| Crate / lib | Licence | Runtime | dbusmenu | Watcher included | Notes |
|---|---|---|---|---|---|
| [`system-tray`](https://crates.io/crates/system-tray) 0.8.9 (used by ironbar) | MIT | **tokio + zbus 5** (README: "Requires Tokio") | Yes, as a native Rust tree (`MenuConnect`, `UpdateEvent`). Optional `dbusmenu-gtk3` feature is **GTK3 only**: "No equivalent library exists for GTK4" | **Yes**: `StatusNotifierWatcher::new().attach_to(&connection)` before registering the host, and it takes over if another watcher leaves | `ActivateRequest` has `Default`, `Secondary` and `MenuItem` but **no `Scroll`**. Items expose `icon_name`, `icon_theme_path` and `icon_pixmap`. Needs a tokio thread bridged to GLib (e.g. `glib::MainContext::channel` / `async-channel`). Most mature option. |
| [`status-notifier`](https://crates.io/crates/status-notifier) 0.1.1 (2026-09) | MIT | **libdbus (`dbus` crate)**, blocking or poll/epoll-style | Yes, keeps menus up to date | **Yes** ("Built-in StatusNotifierWatcher fallback") | The poll-style API could hook into GLib with `glib::unix_fd_add_local` *(not tried)*. Very new, about 2.5k downloads. |
| [`stray`](https://crates.io/crates/stray) 0.1.3 (2023-01) | MIT | tokio + **zbus 3** | Yes | Its description says it is a watcher implementation | Unmaintained since 2023. **Avoid.** |
| [`ksni`](https://crates.io/crates/ksni) 0.3.7 | Unlicense | zbus | n/a | n/a | **Item side only** ("implementation of the … StatusNotifierItem specification"), so it publishes an icon and cannot host one. Not what you need. |
| **Astal Tray** (`libastal-tray`, Aylur/astal `lib/tray`) | LGPL-2.1 | **GLib/GIO native** (Vala; deps glib, gio, json-glib, gdk-pixbuf, `appmenu-glib-translator`) | Yes, as **`GMenuModel` + `GActionGroup`** (`menu_model`, `action_group`): plug straight into `gtk::PopoverMenu` | **Yes** (`src/watcher.vala`; owns `org.kde.StatusNotifierWatcher` if none is running) | Has `activate`, `secondary_activate`, `scroll(delta, orientation)` and `about_to_show`. Best fit for gtk4 + gio. **But:** the Rust crate [`astal-tray`](https://crates.io/crates/astal-tray) 0.1.0 (MIT bindings, about 170 downloads) depends on **glib/gio 0.21**, which conflicts with your 0.22. Also neither libastal nor `appmenu-glib-translator` is in the Arch/CachyOS repos (AUR or Nix only). You would generate your own bindings with `gir` against 0.22, or wait for an update. |
| Hand-rolled with gio | yours | GLib | You write the dbusmenu parser (`GetLayout`, `LayoutUpdated`, `Event`, `AboutToShow`) | You write it (simple: 2 methods, 3 properties, 4 signals) | Roughly 600-1000 lines in total *(estimate)*. |

**Recommendation:** If you accept tokio, use `system-tray` (mature, has a watcher, but no Scroll and you
build the GTK4 menu from its tree). If you want to stay pure gio, use Astal Tray with self-generated
0.22 bindings. Wait on `status-notifier` until it is more established.

## Notification server (who owns `org.freedesktop.Notifications` without plasmashell)

Today plasmashell owns it through `libnotificationmanager`. When it starts it calls
`registerService(..., ReplaceExistingService, DontAllowReplacement)`
(`libnotificationmanager/server_p.cpp` lines 103-105), so it **grabs the name from any other daemon
and will not give it back**. During a transition you cannot run swaync next to plasmashell. KDE's
extensions are lost with it: job progress (`org.kde.JobViewServer`/`kuiserver`, also owned by
plasmashell), `x-kde-*` hints and inline reply.

| Option | Licence | Theming | DND / control from the bar | Fit |
|---|---|---|---|---|
| **swaync** 0.12.6 (repos) | GPL-3.0-only | **GTK4 + CSS** (`style.css`, reload with `swaync-client -rs`), layer-shell popups plus a control-center panel with history | `swaync-client -d` (toggle DND), `-D`, `-dn/-df`, `-t` (toggle panel), `-c` (count), `-s` (subscribe to JSON events: count, DND) | **Best match**: same toolkit and CSS as the HUD, and it runs on KWin and Hyprland (layer-shell). |
| mako 1.11.0 | MIT | INI config (colours, fonts, borders, criteria), no CSS | `makoctl mode -t do-not-disturb` (with a matching `[mode=…]` section), `makoctl history/restore/dismiss` | Light, but no history panel and limited styling. |
| dunst 1.13.2 | BSD-3-Clause (LICENSE file; GitHub shows NOASSERTION) | `dunstrc` | `dunstctl set-paused toggle`, `count`, `history-pop` | Same trade-off as mako. |
| Implement it in the HUD (gio `DBusConnection::register_object`) | yours | your GTK CSS | yours | Most consistent look, but you also own popups, history, actions, images, inhibitions and DND. Medium-to-large job. |

Clients: [`notify-rust`](https://crates.io/crates/notify-rust) 4.19.0 (MIT OR Apache-2.0) is a
*client* for sending notifications. It is not a server.

**Recommendation:** Use **swaync** now. The bar's bell icon subscribes with `swaync-client -s`
(a long-lived child, like your `pactl subscribe`). Left-click runs `-t`, middle-click runs `-d`
(matching Plasma's DND toggle). Consider an in-HUD server later.

---

## Summary: recommended dependencies

| Need | Recommended | Licence | Runtime | Notes |
|---|---|---|---|---|
| Volume mute/step (Plasma) | none, gio → `org.kde.kglobalaccel /component/kmix invokeShortcut` | n/a | gio | Same as Plasma's global mute; needs kded6 + kglobalaccel. |
| Volume (Hyprland / lists) | keep `wpctl`/`pactl`, or `libpulse-binding` + `libpulse-glib-binding` | MIT OR Apache-2.0 | GLib main loop | glib 0.22 compatibility *(unverified)*. |
| Bluetooth | none, gio → `org.bluez` + `/dev/rfkill` | n/a | gio | `blueman-applet` (GPL-3+) for pairing on Hyprland. |
| Brightness + Night Light (Plasma) | none, gio → `org.kde.ScreenBrightness`, `org.kde.KWin.NightLight` | n/a | gio | Hold the inhibit cookie. |
| Brightness (Hyprland) | `brightness` crate or `brightnessctl` | 0BSD | zbus 5 (+`blocking`) | |
| Network + Airplane | none, gio → `org.freedesktop.NetworkManager` + `org.bluez` | n/a | gio | `nm-applet` (GPL-2+) for the secret agent on Hyprland. |
| Battery / profiles / inhibit | none, gio → UPower, powerdevil / ppd, PowerManagement.Inhibit + ScreenSaver | n/a | gio | Hold both cookies. |
| Media | existing `src/media.rs` | n/a | gio | Add middle = Play/Pause, back/forward buttons. |
| Removable drives | none, gio → `org.freedesktop.UDisks2` | n/a | gio | gvfs is not installed, so `gio::VolumeMonitor` would not show drives. |
| Clipboard | `wl-clipboard` + `cliphist` (CLIs) | GPL-3.0 (wl-clipboard), GPL-3.0 (cliphist) *(licences unverified)* | process | Klipper dies with plasmashell. |
| KDE Connect | `kdeconnect-indicator` via the tray host | GPL (exact variant *unverified*) | n/a | Daemon survives. |
| Tray host | `system-tray` **or** Astal Tray (own 0.22 bindings) | MIT / LGPL-2.1 | tokio+zbus / GLib | See trade-off above. |
| Notifications | `swaync` | GPL-3.0-only | own daemon | GTK4 CSS. |

### Open questions / not verified

- Middle-click in the "middle = same as left" applets (kdeconnect, keyboardlayout, keyboardindicator,
  manage-inputmethod, weather) was derived from the tray's forwarding code, not tested by clicking.
- Whether `libpulse-glib-binding`'s `glib ^0` requirement actually compiles against glib 0.22.
- Whether KWin offers `wlr`/`ext` data-control for cliphist on Plasma.
- The exact powerdevil call for the brightness OSD, and KWin's ScreenSaver inhibit lifetime.
- hyprsunset IPC details.
