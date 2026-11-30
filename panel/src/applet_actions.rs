//! Middle-click and wheel actions of Plasma 6.8's built-in tray applets (tray step C7).
//!
//! The mapping from `(applet key, input)` to [`AppletAction`] is pure and unit-tested here; [`perform`] runs the
//! asynchronous gio D-Bus calls (no blocking) using the bar's own session and system connections.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::gio::{self, prelude::*};
use gtk::glib;

use crate::bar::PanelBar;
use crate::menus;

const TIMEOUT_MS: i32 = 2000;
const PROPS: &str = "org.freedesktop.DBus.Properties";

const KWIN: &str = "org.kde.KWin";
const NIGHT_LIGHT_PATH: &str = "/org/kde/KWin/NightLight";
const NIGHT_LIGHT_IFACE: &str = "org.kde.KWin.NightLight";

const POWER_INHIBIT_NAME: &str = "org.freedesktop.PowerManagement.Inhibit";
const POWER_INHIBIT_PATH: &str = "/org/freedesktop/PowerManagement/Inhibit";
const SCREENSAVER_NAME: &str = "org.freedesktop.ScreenSaver";
const SCREENSAVER_PATH: &str = "/ScreenSaver";
const INHIBIT_APP: &str = "normandy-panel";
const INHIBIT_REASON: &str = "Blocked from the panel";

const PPD_NAME: &str = "org.freedesktop.UPower.PowerProfiles";
const PPD_PATH: &str = "/org/freedesktop/UPower/PowerProfiles";

const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";
const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
const MPRIS_PLAYER: &str = "org.mpris.MediaPlayer2.Player";

/// Pointer input on a built-in tray applet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Middle,
    /// Vertical wheel steps: positive = wheel up (louder / brighter / towards performance), negative = down.
    Wheel { notches: i32, shift: bool },
}

/// What a middle-click or wheel turn on a built-in tray applet should do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppletAction {
    /// Load kded6 `audioshortcutsservice`, then invoke a kmix global shortcut `times` times.
    VolumeShortcut { shortcut: &'static str, times: u32 },
    /// Toggle Bluetooth via rfkill + BlueZ adapters (`menus::read_bluetooth` / `menus::set_bluetooth`).
    ToggleBluetooth,
    /// Toggle KWin Night Light inhibition (only when Night Light is enabled).
    ToggleNightLight,
    /// `org.kde.ScreenBrightness.AdjustBrightnessStep(action, 0)` repeated `times` times.
    /// `action`: 0 = increase, 1 = decrease, 2 = increase small, 3 = decrease small (Shift).
    BrightnessStep { action: u32, times: u32 },
    /// Toggle Airplane Mode (only when a Wi-Fi or WWAN device exists).
    ToggleAirplaneMode,
    /// Toggle sleep and screen-locking inhibition (`PowerManagement.Inhibit` + `ScreenSaver`).
    ToggleSleepInhibit,
    /// Move `UPower.PowerProfiles.ActiveProfile` by `notches` places (positive = towards the last listed).
    StepPowerProfile { notches: i32 },
    /// Call `org.mpris.MediaPlayer2.Player.PlayPause` on the active MPRIS player.
    MediaPlayPause,
    /// Same as left-click on `org.kde.plasma.keyboardlayout`: switch to the next layout.
    SwitchKeyboardLayout,
    /// Same as left-click: open the applet's popup (handled by the caller, which has the anchor widget and token).
    OpenPopup,
}

/// Radio states remembered when Airplane Mode is switched on, restored when it is switched off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AirplaneSaved {
    pub wifi: bool,
    pub wwan: bool,
    pub bluetooth: bool,
}

/// Per-`PanelBar` state kept across middle-clicks: inhibition cookies (held on the bar's session connection)
/// and Airplane Mode's saved radio states.
#[derive(Default)]
pub(crate) struct AppletState {
    pub night_light_cookie: Cell<Option<u32>>,
    pub power_inhibit_cookie: Cell<Option<u32>>,
    pub screensaver_inhibit_cookie: Cell<Option<u32>>,
    pub airplane_saved: RefCell<Option<AirplaneSaved>>,
}

/// Pure Plasma 6.8 mapping for a built-in tray applet's middle-click or wheel turn.
pub fn action_for(key: &str, input: Input) -> Option<AppletAction> {
    match (key, input) {
        ("org.kde.plasma.volume", Input::Middle) => Some(AppletAction::VolumeShortcut { shortcut: "mute", times: 1 }),
        ("org.kde.plasma.volume", Input::Wheel { notches, shift }) if notches != 0 => {
            let shortcut = match (notches > 0, shift) {
                (true, false) => "increase_volume",
                (false, false) => "decrease_volume",
                (true, true) => "increase_volume_small",
                (false, true) => "decrease_volume_small",
            };
            Some(AppletAction::VolumeShortcut { shortcut, times: notches.unsigned_abs() })
        }
        ("org.kde.plasma.bluetooth", Input::Middle) => Some(AppletAction::ToggleBluetooth),
        ("org.kde.plasma.brightness", Input::Middle) => Some(AppletAction::ToggleNightLight),
        ("org.kde.plasma.brightness", Input::Wheel { notches, shift }) if notches != 0 => {
            // Assumption from powerdevil's StepAction enum: 0 = Increase, 1 = Decrease, 2 = IncreaseSmall, 3 = DecreaseSmall; flags = 0.
            let action = match (notches > 0, shift) {
                (true, false) => 0,
                (false, false) => 1,
                (true, true) => 2,
                (false, true) => 3,
            };
            Some(AppletAction::BrightnessStep { action, times: notches.unsigned_abs() })
        }
        ("org.kde.plasma.networkmanagement", Input::Middle) => Some(AppletAction::ToggleAirplaneMode),
        ("org.kde.plasma.battery", Input::Middle) => Some(AppletAction::ToggleSleepInhibit),
        ("org.kde.plasma.battery", Input::Wheel { notches, .. }) if notches != 0 => Some(AppletAction::StepPowerProfile { notches }),
        // Wheel on mediacontroller changes the player's own volume in Plasma; intentionally skipped in C7.
        ("org.kde.plasma.mediacontroller", Input::Middle) => Some(AppletAction::MediaPlayPause),
        ("org.kde.plasma.keyboardlayout", Input::Middle) => Some(AppletAction::SwitchKeyboardLayout),
        ("org.kde.plasma.devicenotifier", Input::Middle) => Some(AppletAction::OpenPopup),
        _ => None,
    }
}

/// Runs a non-popup [`AppletAction`] asynchronously over D-Bus on `bar`'s connections.
/// (`AppletAction::OpenPopup` needs the click's widget and activation token, so callers handle it directly.)
pub(crate) fn perform(bar: &PanelBar, action: AppletAction) {
    match action {
        AppletAction::VolumeShortcut { shortcut, times } => run_volume_shortcut(bar, shortcut, times),
        AppletAction::ToggleBluetooth => toggle_bluetooth(bar),
        AppletAction::ToggleNightLight => toggle_night_light(bar),
        AppletAction::BrightnessStep { action, times } => adjust_brightness(bar, action, times),
        AppletAction::ToggleAirplaneMode => toggle_airplane_mode(bar),
        AppletAction::ToggleSleepInhibit => toggle_sleep_inhibit(bar),
        AppletAction::StepPowerProfile { notches } => step_power_profile(bar, notches),
        AppletAction::MediaPlayPause => media_play_pause(bar),
        AppletAction::SwitchKeyboardLayout => crate::bar::switch_keyboard_layout(),
        AppletAction::OpenPopup => {}
    }
}

/// Drops any inhibition cookies held by `bar` when the bar is torn down (e.g. stopping the panel inside the HUD host,
/// where the shared session connection stays open).
pub(crate) fn release_inhibitions(bar: &PanelBar) {
    let Some(conn) = bar.connection.as_ref() else { return };
    if let Some(cookie) = bar.applet_state.night_light_cookie.take() {
        uninhibit_call(conn, KWIN, NIGHT_LIGHT_PATH, NIGHT_LIGHT_IFACE, "uninhibit", cookie);
    }
    if let Some(cookie) = bar.applet_state.power_inhibit_cookie.take() {
        uninhibit_call(conn, POWER_INHIBIT_NAME, POWER_INHIBIT_PATH, POWER_INHIBIT_NAME, "UnInhibit", cookie);
    }
    if let Some(cookie) = bar.applet_state.screensaver_inhibit_cookie.take() {
        uninhibit_call(conn, SCREENSAVER_NAME, SCREENSAVER_PATH, SCREENSAVER_NAME, "UnInhibit", cookie);
    }
}

fn uninhibit_call(conn: &gio::DBusConnection, name: &'static str, path: &'static str, iface: &'static str, method: &'static str, cookie: u32) {
    conn.call(
        Some(name),
        path,
        iface,
        method,
        Some(&(cookie,).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        TIMEOUT_MS,
        gio::Cancellable::NONE,
        move |r| {
            if let Err(e) = r {
                eprintln!("normandy-panel: {iface}.{method}({cookie}) failed: {e}");
            }
        },
    );
}

fn run_volume_shortcut(bar: &PanelBar, shortcut: &'static str, times: u32) {
    let Some(conn) = bar.connection.clone() else { return };
    glib::spawn_future_local(async move {
        // Ensure kded6's audio shortcut handler is loaded before invoking kmix; ignore the result, as Plasma does.
        let _ = conn
            .call_future(
                Some("org.kde.kded6"),
                "/kded",
                "org.kde.kded6",
                "loadModule",
                Some(&("audioshortcutsservice",).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                TIMEOUT_MS,
            )
            .await;
        for _ in 0..times {
            if let Err(e) = conn
                .call_future(
                    Some("org.kde.kglobalaccel"),
                    "/component/kmix",
                    "org.kde.kglobalaccel.Component",
                    "invokeShortcut",
                    Some(&(shortcut,).to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    TIMEOUT_MS,
                )
                .await
            {
                eprintln!("normandy-panel: kmix invokeShortcut({shortcut}) failed: {e}");
                break;
            }
        }
    });
}

fn toggle_bluetooth(bar: &PanelBar) {
    let Some(sys) = bar.system.clone() else { return };
    glib::spawn_future_local(async move {
        let state = menus::read_bluetooth(&sys).await;
        // Turn on when rfkill-blocked (or adapter off); matches Plasma's bluetoothOperational and menus.rs.
        if state.blocked || state.adapters > 0 {
            menus::set_bluetooth(&sys, !state.operational());
        }
    });
}

fn toggle_night_light(bar: &PanelBar) {
    let Some(conn) = bar.connection.clone() else { return };
    let weak = Rc::downgrade(&bar.applet_state);
    glib::spawn_future_local(async move {
        let enabled = match conn
            .call_future(
                Some(KWIN),
                NIGHT_LIGHT_PATH,
                PROPS,
                "Get",
                Some(&(NIGHT_LIGHT_IFACE, "enabled").to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                TIMEOUT_MS,
            )
            .await
        {
            Ok(reply) => reply.get::<(glib::Variant,)>().and_then(|(v,)| v.get::<bool>()).unwrap_or(false),
            Err(e) => {
                eprintln!("normandy-panel: could not read NightLight.enabled: {e}");
                return;
            }
        };
        if !enabled {
            return;
        }
        let Some(state) = weak.upgrade() else { return };
        if let Some(cookie) = state.night_light_cookie.take() {
            if let Err(e) = conn
                .call_future(
                    Some(KWIN),
                    NIGHT_LIGHT_PATH,
                    NIGHT_LIGHT_IFACE,
                    "uninhibit",
                    Some(&(cookie,).to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    TIMEOUT_MS,
                )
                .await
            {
                eprintln!("normandy-panel: NightLight.uninhibit({cookie}) failed: {e}");
            }
        } else {
            match conn
                .call_future(Some(KWIN), NIGHT_LIGHT_PATH, NIGHT_LIGHT_IFACE, "inhibit", None, None, gio::DBusCallFlags::NONE, TIMEOUT_MS)
                .await
            {
                Ok(reply) => match reply.get::<(u32,)>() {
                    Some((cookie,)) => state.night_light_cookie.set(Some(cookie)),
                    None => eprintln!("normandy-panel: NightLight.inhibit returned unexpected reply"),
                },
                Err(e) => eprintln!("normandy-panel: NightLight.inhibit failed: {e}"),
            }
        }
    });
}

fn adjust_brightness(bar: &PanelBar, action: u32, times: u32) {
    let Some(conn) = bar.connection.clone() else { return };
    glib::spawn_future_local(async move {
        // Assumption from powerdevil's StepAction enum: 0 = Increase, 1 = Decrease, 2 = IncreaseSmall, 3 = DecreaseSmall; flags = 0.
        for _ in 0..times {
            if let Err(e) = conn
                .call_future(
                    Some("org.kde.ScreenBrightness"),
                    "/org/kde/ScreenBrightness",
                    "org.kde.ScreenBrightness",
                    "AdjustBrightnessStep",
                    Some(&(action, 0u32).to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    TIMEOUT_MS,
                )
                .await
            {
                eprintln!("normandy-panel: AdjustBrightnessStep({action}, 0) failed: {e}");
                break;
            }
        }
    });
}

fn toggle_airplane_mode(bar: &PanelBar) {
    let Some(sys) = bar.system.clone() else { return };
    if let Some(saved) = bar.applet_state.airplane_saved.borrow_mut().take() {
        menus::set_network_radio(&sys, "WirelessEnabled", saved.wifi);
        menus::set_network_radio(&sys, "WwanEnabled", saved.wwan);
        menus::set_bluetooth(&sys, saved.bluetooth);
        return;
    }
    let weak = Rc::downgrade(&bar.applet_state);
    glib::spawn_future_local(async move {
        let net = menus::read_network(&sys).await;
        if !net.wifi_device && !net.modem_device {
            return;
        }
        let bt = menus::read_bluetooth(&sys).await;
        let Some(state) = weak.upgrade() else { return };
        if state.airplane_saved.borrow().is_some() {
            return;
        }
        *state.airplane_saved.borrow_mut() = Some(AirplaneSaved {
            wifi: net.wifi_enabled,
            wwan: net.wwan_enabled,
            bluetooth: bt.operational(),
        });
        menus::set_network_radio(&sys, "WirelessEnabled", false);
        menus::set_network_radio(&sys, "WwanEnabled", false);
        menus::set_bluetooth(&sys, false);
    });
}

fn toggle_sleep_inhibit(bar: &PanelBar) {
    let Some(conn) = bar.connection.clone() else { return };
    let pm = bar.applet_state.power_inhibit_cookie.take();
    let ss = bar.applet_state.screensaver_inhibit_cookie.take();
    if pm.is_some() || ss.is_some() {
        if let Some(cookie) = pm {
            uninhibit_call(&conn, POWER_INHIBIT_NAME, POWER_INHIBIT_PATH, POWER_INHIBIT_NAME, "UnInhibit", cookie);
        }
        if let Some(cookie) = ss {
            uninhibit_call(&conn, SCREENSAVER_NAME, SCREENSAVER_PATH, SCREENSAVER_NAME, "UnInhibit", cookie);
        }
        return;
    }
    let weak_pm = Rc::downgrade(&bar.applet_state);
    conn.call(
        Some(POWER_INHIBIT_NAME),
        POWER_INHIBIT_PATH,
        POWER_INHIBIT_NAME,
        "Inhibit",
        Some(&(INHIBIT_APP, INHIBIT_REASON).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        TIMEOUT_MS,
        gio::Cancellable::NONE,
        move |r| match r {
            Ok(reply) => match (weak_pm.upgrade(), reply.get::<(u32,)>()) {
                (Some(state), Some((cookie,))) => state.power_inhibit_cookie.set(Some(cookie)),
                (Some(_), None) => eprintln!("normandy-panel: PowerManagement.Inhibit returned unexpected reply"),
                (None, _) => {}
            },
            Err(e) => eprintln!("normandy-panel: PowerManagement.Inhibit failed: {e}"),
        },
    );
    let weak_ss = Rc::downgrade(&bar.applet_state);
    conn.call(
        Some(SCREENSAVER_NAME),
        SCREENSAVER_PATH,
        SCREENSAVER_NAME,
        "Inhibit",
        Some(&(INHIBIT_APP, INHIBIT_REASON).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        TIMEOUT_MS,
        gio::Cancellable::NONE,
        move |r| match r {
            Ok(reply) => match (weak_ss.upgrade(), reply.get::<(u32,)>()) {
                (Some(state), Some((cookie,))) => state.screensaver_inhibit_cookie.set(Some(cookie)),
                (Some(_), None) => eprintln!("normandy-panel: ScreenSaver.Inhibit returned unexpected reply"),
                (None, _) => {}
            },
            Err(e) => eprintln!("normandy-panel: ScreenSaver.Inhibit failed: {e}"),
        },
    );
}

/// The profile `notches` places from `active` in `profiles` (positive = towards the last listed), clamped at the ends.
/// None if `active` is not in `profiles` or is already at the clamped end.
pub fn next_profile<'a>(profiles: &'a [String], active: &str, notches: i32) -> Option<&'a str> {
    let idx = profiles.iter().position(|p| p == active)?;
    let last = profiles.len().checked_sub(1)? as isize;
    let target = (idx as isize).saturating_add(notches as isize).clamp(0, last) as usize;
    (target != idx).then_some(profiles[target].as_str())
}

fn step_power_profile(bar: &PanelBar, notches: i32) {
    let Some(sys) = bar.system.clone() else { return };
    glib::spawn_future_local(async move {
        let reply = match sys
            .call_future(Some(PPD_NAME), PPD_PATH, PROPS, "GetAll", Some(&(PPD_NAME,).to_variant()), None, gio::DBusCallFlags::NONE, TIMEOUT_MS)
            .await
        {
            Ok(r) => r,
            Err(e) => {
                // Do nothing silently when power-profiles-daemon is not installed or running.
                if !matches!(
                    gio::DBusError::remote_error(&e).as_deref(),
                    Some("org.freedesktop.DBus.Error.ServiceUnknown" | "org.freedesktop.DBus.Error.NameHasNoOwner")
                ) {
                    eprintln!("normandy-panel: could not read PowerProfiles: {e}");
                }
                return;
            }
        };
        let props = glib::VariantDict::new(Some(&reply.child_value(0)));
        let Some(active) = props.lookup_value("ActiveProfile", None).and_then(|v| v.get::<String>()) else { return };
        let Some(raw) = props.lookup_value("Profiles", None) else { return };
        let profiles: Vec<String> = (0..raw.n_children())
            .filter_map(|i| {
                let dict = glib::VariantDict::new(Some(&raw.child_value(i)));
                dict.lookup_value("Profile", None).and_then(|v| v.get::<String>())
            })
            .collect();
        let Some(target) = next_profile(&profiles, &active, notches) else { return };
        if let Err(e) = sys
            .call_future(
                Some(PPD_NAME),
                PPD_PATH,
                PROPS,
                "Set",
                Some(&(PPD_NAME, "ActiveProfile", target.to_variant()).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                TIMEOUT_MS,
            )
            .await
        {
            eprintln!("normandy-panel: could not set ActiveProfile to {target}: {e}");
        }
    });
}

fn media_play_pause(bar: &PanelBar) {
    let Some(conn) = bar.connection.clone() else { return };
    glib::spawn_future_local(async move {
        let reply = match conn
            .call_future(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "ListNames",
                None,
                None,
                gio::DBusCallFlags::NONE,
                TIMEOUT_MS,
            )
            .await
        {
            Ok(r) => r,
            Err(e) => {
                eprintln!("normandy-panel: DBus.ListNames failed: {e}");
                return;
            }
        };
        let Some((names,)) = reply.get::<(Vec<String>,)>() else { return };
        let players: Vec<String> = names.into_iter().filter(|n| n.starts_with(MPRIS_PREFIX)).collect();
        if players.is_empty() {
            return;
        }
        let mut chosen = None;
        for name in &players {
            let status = conn
                .call_future(
                    Some(name),
                    MPRIS_PATH,
                    PROPS,
                    "Get",
                    Some(&(MPRIS_PLAYER, "PlaybackStatus").to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    TIMEOUT_MS,
                )
                .await
                .ok()
                .and_then(|r| r.get::<(glib::Variant,)>())
                .and_then(|(v,)| v.get::<String>());
            if status.as_deref() == Some("Playing") {
                chosen = Some(name.clone());
                break;
            }
        }
        let target = chosen.unwrap_or_else(|| players[0].clone());
        if let Err(e) = conn
            .call_future(Some(&target), MPRIS_PATH, MPRIS_PLAYER, "PlayPause", None, None, gio::DBusCallFlags::NONE, TIMEOUT_MS)
            .await
        {
            eprintln!("normandy-panel: MPRIS PlayPause on {target} failed: {e}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_middle_and_wheel_match_plasma() {
        let k = "org.kde.plasma.volume";
        assert_eq!(action_for(k, Input::Middle), Some(AppletAction::VolumeShortcut { shortcut: "mute", times: 1 }));
        assert_eq!(
            action_for(k, Input::Wheel { notches: 1, shift: false }),
            Some(AppletAction::VolumeShortcut { shortcut: "increase_volume", times: 1 })
        );
        assert_eq!(
            action_for(k, Input::Wheel { notches: -2, shift: false }),
            Some(AppletAction::VolumeShortcut { shortcut: "decrease_volume", times: 2 })
        );
        assert_eq!(
            action_for(k, Input::Wheel { notches: 3, shift: true }),
            Some(AppletAction::VolumeShortcut { shortcut: "increase_volume_small", times: 3 })
        );
        assert_eq!(
            action_for(k, Input::Wheel { notches: -1, shift: true }),
            Some(AppletAction::VolumeShortcut { shortcut: "decrease_volume_small", times: 1 })
        );
        assert_eq!(action_for(k, Input::Wheel { notches: 0, shift: false }), None);
    }

    #[test]
    fn bluetooth_middle_toggles_and_wheel_propagates() {
        let k = "org.kde.plasma.bluetooth";
        assert_eq!(action_for(k, Input::Middle), Some(AppletAction::ToggleBluetooth));
        assert_eq!(action_for(k, Input::Wheel { notches: 1, shift: false }), None);
        assert_eq!(action_for(k, Input::Wheel { notches: -1, shift: true }), None);
    }

    #[test]
    fn brightness_middle_toggles_night_light_and_wheel_steps_brightness() {
        let k = "org.kde.plasma.brightness";
        assert_eq!(action_for(k, Input::Middle), Some(AppletAction::ToggleNightLight));
        assert_eq!(action_for(k, Input::Wheel { notches: 1, shift: false }), Some(AppletAction::BrightnessStep { action: 0, times: 1 }));
        assert_eq!(action_for(k, Input::Wheel { notches: -2, shift: false }), Some(AppletAction::BrightnessStep { action: 1, times: 2 }));
        assert_eq!(action_for(k, Input::Wheel { notches: 1, shift: true }), Some(AppletAction::BrightnessStep { action: 2, times: 1 }));
        assert_eq!(action_for(k, Input::Wheel { notches: -1, shift: true }), Some(AppletAction::BrightnessStep { action: 3, times: 1 }));
        assert_eq!(action_for(k, Input::Wheel { notches: 0, shift: true }), None);
    }

    #[test]
    fn network_middle_toggles_airplane_mode_and_wheel_propagates() {
        let k = "org.kde.plasma.networkmanagement";
        assert_eq!(action_for(k, Input::Middle), Some(AppletAction::ToggleAirplaneMode));
        assert_eq!(action_for(k, Input::Wheel { notches: 1, shift: false }), None);
    }

    #[test]
    fn battery_middle_inhibits_and_wheel_steps_power_profile() {
        let k = "org.kde.plasma.battery";
        assert_eq!(action_for(k, Input::Middle), Some(AppletAction::ToggleSleepInhibit));
        assert_eq!(action_for(k, Input::Wheel { notches: 1, shift: false }), Some(AppletAction::StepPowerProfile { notches: 1 }));
        assert_eq!(action_for(k, Input::Wheel { notches: -2, shift: true }), Some(AppletAction::StepPowerProfile { notches: -2 }));
        assert_eq!(action_for(k, Input::Wheel { notches: 0, shift: false }), None);
    }

    #[test]
    fn mediacontroller_keyboardlayout_devicenotifier_and_unknown() {
        assert_eq!(action_for("org.kde.plasma.mediacontroller", Input::Middle), Some(AppletAction::MediaPlayPause));
        assert_eq!(action_for("org.kde.plasma.mediacontroller", Input::Wheel { notches: 1, shift: false }), None);

        assert_eq!(action_for("org.kde.plasma.keyboardlayout", Input::Middle), Some(AppletAction::SwitchKeyboardLayout));
        assert_eq!(action_for("org.kde.plasma.keyboardlayout", Input::Wheel { notches: 1, shift: false }), None);

        assert_eq!(action_for("org.kde.plasma.devicenotifier", Input::Middle), Some(AppletAction::OpenPopup));
        assert_eq!(action_for("org.kde.plasma.devicenotifier", Input::Wheel { notches: -1, shift: false }), None);

        assert_eq!(action_for("org.kde.plasma.unknown", Input::Middle), None);
        assert_eq!(action_for("org.kde.plasma.unknown", Input::Wheel { notches: 1, shift: false }), None);
    }

    #[test]
    fn power_profile_steps_and_clamps_at_the_ends() {
        let profiles: Vec<String> = ["power-saver", "balanced", "performance"].into_iter().map(str::to_string).collect();
        assert_eq!(next_profile(&profiles, "balanced", 1), Some("performance"), "wheel up moves towards performance");
        assert_eq!(next_profile(&profiles, "balanced", -1), Some("power-saver"), "wheel down moves towards power-saver");
        assert_eq!(next_profile(&profiles, "power-saver", 5), Some("performance"), "multi-notch clamps at end");
        assert_eq!(next_profile(&profiles, "performance", 1), None, "already at top");
        assert_eq!(next_profile(&profiles, "power-saver", -1), None, "already at bottom");
        assert_eq!(next_profile(&profiles, "unknown", 1), None);
        assert_eq!(next_profile(&[], "balanced", 1), None);
    }
}
