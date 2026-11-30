//! The panel's right-click menus: Plasma 6.8's menus for the applets the bar imitates, entry for entry, as item trees
//! for `normandy-menu` (common/src/menu_client.rs), plus what each entry does.
//!
//! Source of the entries: docs/research-context-menus.md section 5 and 8, read from the Plasma/6.8 sources in
//! scratch/kde-menus-src (`pa-main.qml`, `nm-main.qml`, `bd-main.qml`, `pd-*.qml`, `nt-main.qml`, `pg-main.qml`,
//! `dc-clipboardmenu.cpp`). The applets of the system tray show their own contextual actions and then the applet's
//! `configure` action, with no separators (`st-systemtray.cpp:261-322`); the pager and the clock sit directly on the
//! panel, where libplasma adds panel-editing entries after them (`lp-containmentitem.cpp:957-1003`).
//!
//! Left out because they need plasmashell (applet or panel configuration, or state that lives in the applet's
//! config): the applets' default "Configure <applet>…" and "Show Alternatives…", "Add or Manage Widgets…", "Enter
//! Edit Mode", "Show virtual devices", "Show badge with number of connected devices", "Show Battery Percentage on
//! Icon…" and "Enable Airplane Mode". ("Clear All Notifications" and, since S5, a "Do not disturb" toggle are shown
//! only while our notification service runs, which has D-Bus calls for them; plasmashell's history has none, and
//! Plasma's own bell menu has no DND row: it uses a middle click.) Labels have Plasma's `&` mnemonic markers removed
//! (normandy-menu shows labels literally) and keep its `…` character.
//!
//! The trees are built by pure functions of a small state value, so the tests need no bus, no display and run no
//! action. The state is gathered separately (`items_for`, async).

use std::ffi::OsStr;

use gtk::gio::{self, prelude::*};
use gtk::glib;
use normandy_common::menu_client::MenuItem;

/// The applets of Plasma's panel that have a menu here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applet {
    Volume,
    Network,
    Bluetooth,
    Brightness,
    Battery,
    Notifications,
    Clock,
    Pager,
}

impl Applet {
    /// The names the test trigger uses (the same as the screenshot file names).
    pub const ALL: [(&'static str, Applet); 8] = [
        ("volume", Applet::Volume),
        ("network", Applet::Network),
        ("bluetooth", Applet::Bluetooth),
        ("brightness", Applet::Brightness),
        ("battery", Applet::Battery),
        ("notifications", Applet::Notifications),
        ("clock", Applet::Clock),
        ("pager", Applet::Pager),
    ];

    pub fn from_name(name: &str) -> Option<Applet> {
        Self::ALL.iter().find(|(n, _)| *n == name).map(|(_, a)| *a)
    }

    /// Which applet a tray icon belongs to, by its icon name (the order matters: the Bluetooth icon is called
    /// `network-bluetooth-symbolic`). None for the "show hidden icons" arrow and anything unknown.
    pub fn from_tray_icon(icon: &str) -> Option<Applet> {
        match icon {
            n if n.starts_with("audio-volume") => Some(Applet::Volume),
            n if n.contains("bluetooth") => Some(Applet::Bluetooth),
            n if n.starts_with("brightness") => Some(Applet::Brightness),
            n if n.starts_with("network") => Some(Applet::Network),
            n if n.starts_with("battery") => Some(Applet::Battery),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// What an entry does
// ---------------------------------------------------------------------------------------------------------------

/// What choosing an entry does. Entries carry it in their id (`id()` / `parse()`), so the Activated callback only
/// has to parse the id it gets back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// A System Settings page: `kcmshell6 <module>`.
    Settings(String),
    /// A page of the Info Center: `kinfocenter <module>` (Plasma's `KCMLauncher.openInfoCenter`).
    InfoCenter(String),
    /// The pager's "Add Virtual Desktop" / "Remove Virtual Desktop" (KWin's createDesktop / removeDesktop).
    AddDesktop,
    RemoveDesktop,
    /// "Force mute all playback devices" (sources: false) or "... input devices" (sources: true), to `mute`.
    MuteAll { sources: bool, mute: bool },
    /// NetworkManager's WirelessEnabled / WwanEnabled.
    Wifi(bool),
    Wwan(bool),
    /// "Open Network Login Page…": the connectivity check URL in the default browser.
    LoginPage,
    /// "Enable Bluetooth": rfkill plus every BlueZ adapter's Powered.
    Bluetooth(bool),
    /// "Pair Device…": the Bluedevil wizard.
    PairDevice,
    /// A "Copy to Clipboard" entry: this text goes to the clipboard and the primary selection.
    Copy(String),
    /// "Clear All Notifications": `ClearAll` on the notification service (io.github.terminus_star.NormandyNotify).
    ClearNotifications,
    /// "Do not disturb" (S5): `SetDnd(on, 0)` on the notification service: on = until switched off, off = Plasma's
    /// switch-off. The same as a middle click on the bell.
    Dnd(bool),
}

impl Action {
    pub fn id(&self) -> String {
        let b = |v: &bool| if *v { '1' } else { '0' };
        match self {
            Action::Settings(m) => format!("kcm:{m}"),
            Action::InfoCenter(m) => format!("info:{m}"),
            Action::AddDesktop => "vd:add".into(),
            Action::RemoveDesktop => "vd:remove".into(),
            Action::MuteAll { sources, mute } => format!("mute:{}:{}", if *sources { "sources" } else { "sinks" }, b(mute)),
            Action::Wifi(on) => format!("wifi:{}", b(on)),
            Action::Wwan(on) => format!("wwan:{}", b(on)),
            Action::LoginPage => "login".into(),
            Action::Bluetooth(on) => format!("bt:{}", b(on)),
            Action::PairDevice => "pair".into(),
            Action::Copy(text) => format!("copy:{text}"),
            Action::ClearNotifications => "notify:clear-all".into(),
            Action::Dnd(on) => format!("notify:dnd:{}", b(on)),
        }
    }

    pub fn parse(id: &str) -> Option<Action> {
        let flag = |s: &str| match s {
            "1" => Some(true),
            "0" => Some(false),
            _ => None,
        };
        if let Some(m) = id.strip_prefix("kcm:") {
            return Some(Action::Settings(m.to_string()));
        }
        if let Some(m) = id.strip_prefix("info:") {
            return Some(Action::InfoCenter(m.to_string()));
        }
        if let Some(text) = id.strip_prefix("copy:") {
            return Some(Action::Copy(text.to_string()));
        }
        if let Some(rest) = id.strip_prefix("mute:") {
            let (which, mute) = rest.split_once(':')?;
            return Some(Action::MuteAll { sources: match which { "sources" => true, "sinks" => false, _ => return None }, mute: flag(mute)? });
        }
        if let Some(v) = id.strip_prefix("wifi:") {
            return flag(v).map(Action::Wifi);
        }
        if let Some(v) = id.strip_prefix("wwan:") {
            return flag(v).map(Action::Wwan);
        }
        if let Some(v) = id.strip_prefix("bt:") {
            return flag(v).map(Action::Bluetooth);
        }
        if let Some(v) = id.strip_prefix("notify:dnd:") {
            return flag(v).map(Action::Dnd);
        }
        match id {
            "vd:add" => Some(Action::AddDesktop),
            "vd:remove" => Some(Action::RemoveDesktop),
            "login" => Some(Action::LoginPage),
            "pair" => Some(Action::PairDevice),
            "notify:clear-all" => Some(Action::ClearNotifications),
            _ => None,
        }
    }
}

fn item(action: Action, label: &str) -> MenuItem {
    MenuItem::action(action.id(), label)
}

fn configure(module: &str, label: &str, icon: &str) -> MenuItem {
    item(Action::Settings(module.into()), label).icon(icon)
}

// ---------------------------------------------------------------------------------------------------------------
// The trees
// ---------------------------------------------------------------------------------------------------------------

/// Volume (`pa-main.qml:760-798`): the two force-mute toggles, then "Configure Audio Devices…". ("Show virtual
/// devices" is the applet's own setting and is left out.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VolumeState {
    /// Every playback device is muted.
    pub sinks_muted: bool,
    pub sources_muted: bool,
}

pub fn volume_menu(s: &VolumeState) -> Vec<MenuItem> {
    vec![
        item(Action::MuteAll { sources: false, mute: !s.sinks_muted }, "Force mute all playback devices").icon("audio-volume-muted").checked(s.sinks_muted),
        item(Action::MuteAll { sources: true, mute: !s.sources_muted }, "Force mute all input devices").icon("microphone-sensitivity-muted").checked(s.sources_muted),
        configure("kcm_pulseaudio", "Configure Audio Devices…", "configure"),
    ]
}

/// Network (`nm-main.qml:76-130`). The conditions are the applet's: Wi-Fi needs the hardware switch on and a Wi-Fi
/// device, mobile data the same with a modem, the login page entry only shows when NetworkManager says the network
/// is behind a captive portal. (Airplane mode is left out: its state is plasma-nm's own setting.)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkState {
    pub wifi_hardware_enabled: bool,
    pub wifi_enabled: bool,
    pub wifi_device: bool,
    pub wwan_hardware_enabled: bool,
    pub wwan_enabled: bool,
    pub modem_device: bool,
    /// NetworkManager's Connectivity is PORTAL (2).
    pub portal: bool,
}

pub fn network_menu(s: &NetworkState) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if s.wifi_hardware_enabled && s.wifi_device {
        items.push(item(Action::Wifi(!s.wifi_enabled), "Enable Wi-Fi").icon("network-wireless-on").checked(s.wifi_enabled));
    }
    if s.wwan_hardware_enabled && s.modem_device {
        items.push(item(Action::Wwan(!s.wwan_enabled), "Enable Mobile Data").icon("network-mobile-on").checked(s.wwan_enabled));
    }
    if s.portal {
        items.push(item(Action::LoginPage, "Open Network Login Page…").icon("internet-web-browser-symbolic"));
    }
    items.push(configure("kcm_networkmanagement", "Configure Network Connections…", "configure"));
    items
}

/// Bluetooth (`bd-main.qml:107-149`). "Show badge with number of connected devices" is the applet's setting: left out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BluetoothState {
    /// rfkill blocks Bluetooth (soft or hard).
    pub blocked: bool,
    pub adapters: usize,
    /// At least one adapter is powered.
    pub powered: bool,
}

impl BluetoothState {
    /// BluezQt's `bluetoothOperational`: not blocked and an adapter is on.
    pub fn operational(&self) -> bool {
        !self.blocked && self.powered
    }
}

pub fn bluetooth_menu(s: &BluetoothState) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if s.blocked || s.adapters > 0 {
        items.push(item(Action::Bluetooth(!s.operational()), "Enable Bluetooth").icon("preferences-system-bluetooth-symbolic").checked(s.operational()));
    }
    if !s.blocked {
        items.push(item(Action::PairDevice, "Pair Device…").icon("list-add-symbolic"));
    }
    items.push(configure("kcm_bluetooth", "Configure Bluetooth…", "configure-symbolic"));
    items
}

/// Brightness and Color (`pd-brightness-main.qml:240-254`).
pub fn brightness_menu() -> Vec<MenuItem> {
    vec![
        configure("kcm_nightlight", "Configure Night Light…", "redshift-status-on"),
        configure("kcm_powerdevilprofilesconfig", "Configure Power Management…", "configure"),
    ]
}

/// Battery (`pd-batterymonitor-main.qml:308-329`). "Show Battery Percentage on Icon…" is the applet's setting: left out.
pub fn battery_menu() -> Vec<MenuItem> {
    vec![
        item(Action::InfoCenter("kcm_energyinfo".into()), "Show Energy Information…").icon("documentinfo"),
        configure("kcm_powerdevilprofilesconfig", "Configure Power Management…", "configure"),
    ]
}

/// Notifications (`nt-main.qml:242-277`). `expired` is our notification service's `ExpiredCount` and `dnd` its `Dnd`,
/// both None while the service is not on the bus. Plasma shows "Clear All Notifications" only while its history has
/// expired entries; plasmashell's history has no D-Bus call for it, so without our service the entry is left out.
///
/// "Do not disturb" (S5, our addition while the service runs): Plasma's bell menu has no such row (it toggles on a
/// middle click and in its popup's header), so this is one checkable toggle with the middle click's meaning: on =
/// until switched off, off = Plasma's switch-off. The durations ("For 1 hour" …) are in the history panel's switch.
pub fn notifications_menu(expired: Option<u32>, dnd: Option<bool>) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if let Some(on) = dnd {
        items.push(item(Action::Dnd(!on), "Do not disturb").icon("notifications-disabled").checked(on));
    }
    if expired.is_some_and(|n| n > 0) {
        items.push(item(Action::ClearNotifications, "Clear All Notifications").icon("edit-clear-history"));
    }
    items.push(configure("kcm_notifications", "Configure Event Notifications and Actions…", "configure"));
    items
}

/// Pager (`pg-main.qml:601-636`): "Remove Virtual Desktop" is disabled with one desktop left; the Configure entry has
/// no icon.
pub fn pager_menu(desktops: usize) -> Vec<MenuItem> {
    vec![
        item(Action::AddDesktop, "Add Virtual Desktop").icon("list-add"),
        item(Action::RemoveDesktop, "Remove Virtual Desktop").icon("list-remove").enabled(desktops > 1),
        MenuItem::action(Action::Settings("kcm_kwin_virtualdesktops".into()).id(), "Configure Virtual Desktops…"),
    ]
}

// ---- the clock's "Copy to Clipboard" submenu -------------------------------------------------------------------

/// Qt (CLDR) writes a narrow no-break space before AM / PM in English (checked against Qt 6.12 with
/// scratch/qlocale-probe/probe.cpp).
const NNBSP: char = '\u{202f}';

fn time_string(now: &glib::DateTime, long: bool, with_seconds: bool, use_24h: bool) -> String {
    let (h, m) = (now.hour(), now.minute());
    let s = if with_seconds { now.second() } else { 0 };
    let mut out = if use_24h {
        if long { format!("{h:02}:{m:02}:{s:02}") } else { format!("{h:02}:{m:02}") }
    } else {
        let (h12, ap) = (if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" });
        if long { format!("{h12}:{m:02}:{s:02}{NNBSP}{ap}") } else { format!("{h12}:{m:02}{NNBSP}{ap}") }
    };
    if long {
        // Qt's LongFormat ends with the time zone's full name ("Arabian Standard Time"). GLib only knows the
        // abbreviation, so that is what is written; UTC is the one name known here.
        let zone = now.timezone_abbreviation();
        out.push(' ');
        out.push_str(if zone == "UTC" { "Coordinated Universal Time" } else { zone.as_str() });
    }
    out
}

fn short_date(now: &glib::DateTime) -> String {
    format!("{}/{}/{:02}", now.month(), now.day_of_month(), now.year() % 100)
}

fn long_date(now: &glib::DateTime) -> String {
    let name = |f: &str| now.format(f).map(|s| s.to_string()).unwrap_or_default();
    format!("{}, {} {}, {}", name("%A"), name("%B"), now.day_of_month(), now.year())
}

fn iso_date(now: &glib::DateTime) -> String {
    format!("{:04}-{:02}-{:02}", now.year(), now.month(), now.day_of_month())
}

/// The clock's "Copy to Clipboard" submenu, as `dc-clipboardmenu.cpp:48-135` builds it: seven formats, a separator and
/// "Other Calendars" (UNIX time, Julian date). The strings follow QLocale::system() = en_US exactly; for another
/// locale they are English-pattern approximations (no CLDR data in GLib). `with_seconds` is the clock's "show
/// seconds" setting (the bar's clock has none, so false: the time is cut to hh:mm:00 for all entries).
pub fn clock_menu(now: &glib::DateTime, with_seconds: bool, use_24h: bool) -> Vec<MenuItem> {
    let time = |long: bool| time_string(now, long, with_seconds, use_24h);
    let texts = [
        time(with_seconds),
        time(!with_seconds),
        short_date(now),
        long_date(now),
        format!("{} {}", long_date(now), time(with_seconds)),
        iso_date(now),
        format!("{} {}", iso_date(now), time(with_seconds)),
    ];
    let mut items: Vec<MenuItem> = texts.iter().map(|t| MenuItem::action(Action::Copy(t.clone()).id(), t.as_str())).collect();
    items.push(MenuItem::separator());
    let secs = now.to_unix() - if with_seconds { 0 } else { now.second() as i64 };
    let ms = if with_seconds { (now.microsecond() / 1000) as f64 } else { 0.0 };
    let unix = secs.to_string();
    let julian = format!("{:.5}", 2440587.5 + (secs as f64 * 1000.0 + ms) / 86_400_000.0);
    items.push(MenuItem::submenu(
        "Other Calendars",
        vec![
            MenuItem::action(Action::Copy(unix.clone()).id(), format!("{unix} (UNIX Time)")),
            MenuItem::action(Action::Copy(julian.clone()).id(), format!("{julian} (Julian Date)")),
        ],
    ));
    vec![MenuItem::submenu("Copy to Clipboard", items).icon("edit-copy")]
}

// ---------------------------------------------------------------------------------------------------------------
// Gathering the state (async; the trees above are pure)
// ---------------------------------------------------------------------------------------------------------------

/// What `items_for` needs from the bar itself.
pub struct BarState {
    pub desktops: usize,
    pub use_24h: bool,
    /// The notification service's `ExpiredCount`; None while it is not on the bus.
    pub notifications_expired: Option<u32>,
    /// Its `Dnd`; None while it is not on the bus.
    pub notifications_dnd: Option<bool>,
}

/// The menu for `applet` with the live state it depends on (read-only calls: `pactl list`, NetworkManager and BlueZ
/// properties, `rfkill list`).
pub async fn items_for(applet: Applet, system: Option<&gio::DBusConnection>, bar: &BarState) -> Vec<MenuItem> {
    match applet {
        Applet::Volume => volume_menu(&read_volume().await),
        Applet::Network => network_menu(&match system {
            Some(c) => read_network(c).await,
            None => NetworkState::default(),
        }),
        Applet::Bluetooth => bluetooth_menu(&match system {
            Some(c) => read_bluetooth(c).await,
            None => BluetoothState::default(),
        }),
        Applet::Brightness => brightness_menu(),
        Applet::Battery => battery_menu(),
        Applet::Notifications => notifications_menu(bar.notifications_expired, bar.notifications_dnd),
        Applet::Clock => clock_menu(&glib::DateTime::now_local().unwrap_or_else(|_| glib::DateTime::from_unix_utc(0).expect("epoch")), false, bar.use_24h),
        Applet::Pager => pager_menu(bar.desktops),
    }
}

/// Runs `argv` with the C locale and returns its stdout.
async fn run_capture(argv: &[&str]) -> Option<String> {
    let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE);
    launcher.setenv("LC_ALL", "C", true);
    let argv: Vec<&OsStr> = argv.iter().map(OsStr::new).collect();
    let child = launcher.spawn(&argv).ok()?;
    let (stdout, _) = child.communicate_utf8_future(None::<String>).await.ok()?;
    stdout.map(|s| s.to_string())
}

/// True if every device listed by `pactl list sinks|sources` that is not a monitor has `Mute: yes` (and there is one).
pub fn all_muted(pactl_list: &str) -> bool {
    let (mut name_is_monitor, mut seen, mut all) = (false, false, true);
    for line in pactl_list.lines() {
        if let Some(name) = line.strip_prefix("\tName: ") {
            name_is_monitor = name.ends_with(".monitor");
        } else if let Some(mute) = line.strip_prefix("\tMute: ") {
            if !name_is_monitor {
                seen = true;
                all &= mute.trim() == "yes";
            }
        }
    }
    seen && all
}

async fn read_volume() -> VolumeState {
    VolumeState {
        sinks_muted: run_capture(&["pactl", "list", "sinks"]).await.is_some_and(|t| all_muted(&t)),
        sources_muted: run_capture(&["pactl", "list", "sources"]).await.is_some_and(|t| all_muted(&t)),
    }
}

/// Names from `pactl list short sinks|sources` (second column), monitors left out.
pub fn device_names(pactl_short: &str) -> Vec<String> {
    pactl_short.lines().filter_map(|l| l.split('\t').nth(1)).filter(|n| !n.ends_with(".monitor")).map(str::to_string).collect()
}

const NM: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const NM_DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const NM_DEVICE_TYPE_WIFI: u32 = 2;
const NM_DEVICE_TYPE_MODEM: u32 = 8;
const NM_CONNECTIVITY_PORTAL: u32 = 2;
const PROPS: &str = "org.freedesktop.DBus.Properties";

async fn get_all(conn: &gio::DBusConnection, name: &str, path: &str, iface: &str) -> Option<glib::VariantDict> {
    let reply = conn
        .call_future(Some(name), path, PROPS, "GetAll", Some(&(iface,).to_variant()), None, gio::DBusCallFlags::NONE, 2000)
        .await
        .ok()?;
    Some(glib::VariantDict::new(Some(&reply.child_value(0))))
}

pub(crate) async fn read_network(conn: &gio::DBusConnection) -> NetworkState {
    let mut s = NetworkState::default();
    let Some(props) = get_all(conn, NM, NM_PATH, NM).await else { return s };
    let flag = |key: &str| props.lookup_value(key, None).and_then(|v| v.get::<bool>()).unwrap_or(false);
    s.wifi_hardware_enabled = flag("WirelessHardwareEnabled");
    s.wifi_enabled = flag("WirelessEnabled");
    s.wwan_hardware_enabled = flag("WwanHardwareEnabled");
    s.wwan_enabled = flag("WwanEnabled");
    s.portal = props.lookup_value("Connectivity", None).and_then(|v| v.get::<u32>()) == Some(NM_CONNECTIVITY_PORTAL);
    if let Some(devices) = props.lookup_value("Devices", None) {
        for i in 0..devices.n_children() {
            let child = devices.child_value(i);
            let Some(path) = child.str() else { continue };
            let reply = conn
                .call_future(Some(NM), path, PROPS, "Get", Some(&(NM_DEVICE, "DeviceType").to_variant()), None, gio::DBusCallFlags::NONE, 2000)
                .await;
            match reply.ok().and_then(|r| r.get::<(glib::Variant,)>()).and_then(|(v,)| v.get::<u32>()) {
                Some(NM_DEVICE_TYPE_WIFI) => s.wifi_device = true,
                Some(NM_DEVICE_TYPE_MODEM) => s.modem_device = true,
                _ => {}
            }
        }
    }
    s
}

const BLUEZ: &str = "org.bluez";
const BLUEZ_ADAPTER: &str = "org.bluez.Adapter1";

/// (object path, Powered) of every BlueZ adapter.
async fn bluez_adapters(conn: &gio::DBusConnection) -> Vec<(String, bool)> {
    let Ok(reply) = conn
        .call_future(Some(BLUEZ), "/", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", None, None, gio::DBusCallFlags::NONE, 2000)
        .await
    else {
        return Vec::new();
    };
    let objects = reply.child_value(0);
    let mut adapters = Vec::new();
    for i in 0..objects.n_children() {
        let entry = objects.child_value(i);
        let (path, interfaces) = (entry.child_value(0), entry.child_value(1));
        let Some(path) = path.str() else { continue };
        for j in 0..interfaces.n_children() {
            let iface = interfaces.child_value(j);
            if iface.child_value(0).str() == Some(BLUEZ_ADAPTER) {
                let props = glib::VariantDict::new(Some(&iface.child_value(1)));
                adapters.push((path.to_string(), props.lookup_value("Powered", None).and_then(|v| v.get::<bool>()).unwrap_or(false)));
            }
        }
    }
    adapters
}

/// True if any Bluetooth rfkill switch is blocked, from `rfkill -n -r -o TYPE,SOFT,HARD list bluetooth`.
pub fn rfkill_blocked(rfkill_raw: &str) -> bool {
    rfkill_raw.lines().any(|l| l.split_whitespace().skip(1).any(|w| w == "blocked"))
}

pub(crate) async fn read_bluetooth(conn: &gio::DBusConnection) -> BluetoothState {
    let adapters = bluez_adapters(conn).await;
    let blocked = run_capture(&["rfkill", "-n", "-r", "-o", "TYPE,SOFT,HARD", "list", "bluetooth"]).await.is_some_and(|t| rfkill_blocked(&t));
    BluetoothState { blocked, adapters: adapters.len(), powered: adapters.iter().any(|(_, p)| *p) }
}

// ---------------------------------------------------------------------------------------------------------------
// Doing things (only reached from a chosen entry, never from tests)
// ---------------------------------------------------------------------------------------------------------------

/// Starts a program detached; `wait_async` reaps it when it exits.
pub fn spawn(argv: &[&str]) {
    let os: Vec<&OsStr> = argv.iter().map(OsStr::new).collect();
    match gio::Subprocess::newv(&os, gio::SubprocessFlags::NONE) {
        Ok(child) => child.wait_async(gio::Cancellable::NONE, |_| {}),
        Err(e) => eprintln!("normandy-panel: could not start {}: {e}", argv.join(" ")),
    }
}

/// Mutes or unmutes every playback (or input) device with `pactl`.
pub fn mute_all(sources: bool, mute: bool) {
    glib::spawn_future_local(async move {
        let kind = if sources { "sources" } else { "sinks" };
        let Some(list) = run_capture(&["pactl", "list", "short", kind]).await else { return };
        for name in device_names(&list) {
            spawn(&["pactl", if sources { "set-source-mute" } else { "set-sink-mute" }, &name, if mute { "1" } else { "0" }]);
        }
    });
}

/// NetworkManager's `WirelessEnabled` / `WwanEnabled` (polkit decides whether the user may).
pub fn set_network_radio(conn: &gio::DBusConnection, property: &'static str, on: bool) {
    conn.call(
        Some(NM),
        NM_PATH,
        PROPS,
        "Set",
        Some(&(NM, property, on.to_variant()).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        5000,
        gio::Cancellable::NONE,
        move |r| {
            if let Err(e) = r {
                eprintln!("normandy-panel: could not set {property}: {e}");
            }
        },
    );
}

/// The Bluetooth switch as Plasma does it (`bd-main.qml:99-105`): the rfkill block, and every adapter's Powered.
pub fn set_bluetooth(conn: &gio::DBusConnection, on: bool) {
    let conn = conn.clone();
    glib::spawn_future_local(async move {
        if on {
            let _ = run_capture(&["rfkill", "unblock", "bluetooth"]).await;
        }
        for (path, _) in bluez_adapters(&conn).await {
            let _ = conn
                .call_future(
                    Some(BLUEZ),
                    &path,
                    PROPS,
                    "Set",
                    Some(&(BLUEZ_ADAPTER, "Powered", on.to_variant()).to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    5000,
                )
                .await;
        }
        if !on {
            let _ = run_capture(&["rfkill", "block", "bluetooth"]).await;
        }
    });
}

/// The connectivity check URL NetworkManager uses, opened in the default browser (what the applet's
/// `networkStatus.networkCheckUrl` is).
pub fn open_login_page(conn: &gio::DBusConnection) {
    let conn = conn.clone();
    glib::spawn_future_local(async move {
        let Some(props) = get_all(&conn, NM, NM_PATH, NM).await else { return };
        let Some(uri) = props.lookup_value("ConnectivityCheckUri", None).and_then(|v| v.get::<String>()) else { return };
        if let Err(e) = gio::AppInfo::launch_default_for_uri(&uri, None::<&gio::AppLaunchContext>) {
            eprintln!("normandy-panel: could not open {uri}: {e}");
        }
    });
}

/// Puts `text` on the clipboard and the primary selection, as the clock's menu does (`dc-clipboardmenu.cpp:126-129`).
/// This runs in the panel's own process: the menu process is a different Wayland client.
pub fn copy_text(text: &str) {
    use gtk::prelude::DisplayExt;
    if let Some(display) = gtk::gdk::Display::default() {
        display.clipboard().set_text(text);
        display.primary_clipboard().set_text(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use normandy_common::menu_client::{to_json, MenuKind};

    /// (label, icon, checked, enabled) of the entries, separators as "---".
    fn rows(items: &[MenuItem]) -> Vec<String> {
        items
            .iter()
            .map(|i| match i.kind {
                MenuKind::Separator => "---".to_string(),
                MenuKind::Title => format!("# {}", i.label),
                _ => format!(
                    "{}|{}|{}|{}{}",
                    i.label,
                    i.icon.as_deref().unwrap_or("-"),
                    match i.checked { Some(true) => "[x]", Some(false) => "[ ]", None => "" },
                    if i.enabled { "on" } else { "off" },
                    if i.kind == MenuKind::Submenu { format!(" >{}", i.children.len()) } else { String::new() }
                ),
            })
            .collect()
    }

    #[test]
    fn volume_has_the_two_force_mute_toggles_then_configure() {
        let tree = volume_menu(&VolumeState::default());
        assert_eq!(
            rows(&tree),
            [
                "Force mute all playback devices|audio-volume-muted|[ ]|on",
                "Force mute all input devices|microphone-sensitivity-muted|[ ]|on",
                "Configure Audio Devices…|configure||on",
            ]
        );
        let muted = volume_menu(&VolumeState { sinks_muted: true, sources_muted: false });
        assert_eq!(muted[0].checked, Some(true));
        assert_eq!(Action::parse(&muted[0].id), Some(Action::MuteAll { sources: false, mute: false }), "ticked entry unmutes");
        assert_eq!(Action::parse(&muted[1].id), Some(Action::MuteAll { sources: true, mute: true }), "unticked entry mutes");
        assert_eq!(Action::parse(&tree[2].id), Some(Action::Settings("kcm_pulseaudio".into())));
    }

    #[test]
    fn network_entries_follow_the_applets_conditions() {
        let none = NetworkState::default();
        assert_eq!(rows(&network_menu(&none)), ["Configure Network Connections…|configure||on"], "no radio, no portal: only Configure");
        let laptop = NetworkState { wifi_hardware_enabled: true, wifi_enabled: true, wifi_device: true, wwan_hardware_enabled: true, ..none.clone() };
        assert_eq!(
            rows(&network_menu(&laptop)),
            ["Enable Wi-Fi|network-wireless-on|[x]|on", "Configure Network Connections…|configure||on"],
            "WWAN hardware without a modem device shows nothing"
        );
        let all = NetworkState { wwan_hardware_enabled: true, modem_device: true, portal: true, ..laptop.clone() };
        assert_eq!(
            rows(&network_menu(&all)),
            [
                "Enable Wi-Fi|network-wireless-on|[x]|on",
                "Enable Mobile Data|network-mobile-on|[ ]|on",
                "Open Network Login Page…|internet-web-browser-symbolic||on",
                "Configure Network Connections…|configure||on",
            ]
        );
        let switch_off = NetworkState { wifi_hardware_enabled: false, ..laptop.clone() };
        assert_eq!(network_menu(&switch_off).len(), 1, "the hardware switch hides the entry");
        assert_eq!(Action::parse(&network_menu(&laptop)[0].id), Some(Action::Wifi(false)), "Wi-Fi is on, so the entry turns it off");
        assert_eq!(Action::parse(&network_menu(&all)[1].id), Some(Action::Wwan(true)));
    }

    #[test]
    fn bluetooth_entries_follow_the_applets_conditions() {
        let on = BluetoothState { blocked: false, adapters: 1, powered: true };
        assert_eq!(
            rows(&bluetooth_menu(&on)),
            [
                "Enable Bluetooth|preferences-system-bluetooth-symbolic|[x]|on",
                "Pair Device…|list-add-symbolic||on",
                "Configure Bluetooth…|configure-symbolic||on",
            ]
        );
        let blocked = BluetoothState { blocked: true, adapters: 1, powered: true };
        assert_eq!(
            rows(&bluetooth_menu(&blocked)),
            ["Enable Bluetooth|preferences-system-bluetooth-symbolic|[ ]|on", "Configure Bluetooth…|configure-symbolic||on"],
            "blocked: unticked, and no Pair Device"
        );
        assert_eq!(Action::parse(&bluetooth_menu(&blocked)[0].id), Some(Action::Bluetooth(true)));
        assert_eq!(Action::parse(&bluetooth_menu(&on)[0].id), Some(Action::Bluetooth(false)));
        let no_hardware = BluetoothState::default();
        assert_eq!(rows(&bluetooth_menu(&no_hardware)), ["Pair Device…|list-add-symbolic||on", "Configure Bluetooth…|configure-symbolic||on"], "no adapter, not blocked: no Enable entry");
    }

    #[test]
    fn brightness_battery_and_bell_menus() {
        assert_eq!(rows(&brightness_menu()), ["Configure Night Light…|redshift-status-on||on", "Configure Power Management…|configure||on"]);
        assert_eq!(rows(&battery_menu()), ["Show Energy Information…|documentinfo||on", "Configure Power Management…|configure||on"]);
        assert_eq!(rows(&notifications_menu(None, None)), ["Configure Event Notifications and Actions…|configure||on"], "no service: as before");
        assert_eq!(Action::parse(&battery_menu()[0].id), Some(Action::InfoCenter("kcm_energyinfo".into())));
        assert_eq!(Action::parse(&battery_menu()[1].id), Some(Action::Settings("kcm_powerdevilprofilesconfig".into())));
        assert_eq!(Action::parse(&brightness_menu()[0].id), Some(Action::Settings("kcm_nightlight".into())));
        assert_eq!(Action::parse(&notifications_menu(None, None)[0].id), Some(Action::Settings("kcm_notifications".into())));
    }

    // nt-main.qml:242-260: "Clear All Notifications" only while the history has expired entries (and our service runs).
    #[test]
    fn the_bell_menu_offers_clear_all_with_the_service() {
        assert_eq!(
            rows(&notifications_menu(Some(0), Some(false))),
            ["Do not disturb|notifications-disabled|[ ]|on", "Configure Event Notifications and Actions…|configure||on"],
            "nothing to clear"
        );
        let with = notifications_menu(Some(3), Some(false));
        assert_eq!(
            rows(&with),
            ["Do not disturb|notifications-disabled|[ ]|on", "Clear All Notifications|edit-clear-history||on", "Configure Event Notifications and Actions…|configure||on"]
        );
        assert_eq!(Action::parse(&with[1].id), Some(Action::ClearNotifications));
        assert_eq!(Action::parse(&with[2].id), Some(Action::Settings("kcm_notifications".into())));
    }

    // S5: the "Do not disturb" toggle (a middle click's meaning), only with the service.
    #[test]
    fn the_bell_menu_toggles_do_not_disturb() {
        let off = notifications_menu(Some(0), Some(false));
        assert_eq!(Action::parse(&off[0].id), Some(Action::Dnd(true)), "off: switches it on (until switched off)");
        let on = notifications_menu(Some(0), Some(true));
        assert_eq!(rows(&on)[0], "Do not disturb|notifications-disabled|[x]|on");
        assert_eq!(Action::parse(&on[0].id), Some(Action::Dnd(false)), "on: switches it off");
        assert!(notifications_menu(None, None).iter().all(|i| Action::parse(&i.id) != Some(Action::Dnd(true))), "no service: no toggle");
        assert_eq!(Action::parse("notify:dnd:2"), None);
    }

    #[test]
    fn pager_remove_is_disabled_with_one_desktop() {
        assert_eq!(
            rows(&pager_menu(3)),
            ["Add Virtual Desktop|list-add||on", "Remove Virtual Desktop|list-remove||on", "Configure Virtual Desktops…|-||on"]
        );
        assert!(!pager_menu(1)[1].enabled);
        assert_eq!(Action::parse(&pager_menu(2)[0].id), Some(Action::AddDesktop));
        assert_eq!(Action::parse(&pager_menu(2)[1].id), Some(Action::RemoveDesktop));
        assert_eq!(Action::parse(&pager_menu(2)[2].id), Some(Action::Settings("kcm_kwin_virtualdesktops".into())));
    }

    #[test]
    fn the_clock_menu_is_qts_copy_to_clipboard_submenu() {
        // 2022-04-28 12:30:01 UTC; the probe (Qt 6.12, en_US) gave these strings for 12:30:00.
        let now = glib::DateTime::from_utc(2022, 4, 28, 12, 30, 1.0).unwrap();
        let tree = clock_menu(&now, false, false);
        assert_eq!(rows(&tree), ["Copy to Clipboard|edit-copy||on >9"], "the clock menu is the one submenu (no panel-editing entries)");
        let sub = &tree[0].children;
        let labels: Vec<&str> = sub.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "12:30\u{202f}PM",
                "12:30:00\u{202f}PM Coordinated Universal Time",
                "4/28/22",
                "Thursday, April 28, 2022",
                "Thursday, April 28, 2022 12:30\u{202f}PM",
                "2022-04-28",
                "2022-04-28 12:30\u{202f}PM",
                "",
                "Other Calendars",
            ]
        );
        assert_eq!(sub[7].kind, MenuKind::Separator);
        let other = &sub[8].children;
        assert_eq!(other[0].label, "1651149000 (UNIX Time)");
        assert_eq!(other[1].label, "2459698.02083 (Julian Date)");
        // what is copied is the entry's text (the Julian / UNIX entries copy the bare number)
        assert_eq!(Action::parse(&sub[0].id), Some(Action::Copy("12:30\u{202f}PM".into())));
        assert_eq!(Action::parse(&other[0].id), Some(Action::Copy("1651149000".into())));
        assert_eq!(Action::parse(&other[1].id), Some(Action::Copy("2459698.02083".into())));
    }

    #[test]
    fn the_clock_menu_with_seconds_shown_swaps_the_two_time_forms() {
        let now = glib::DateTime::from_utc(2022, 4, 28, 12, 30, 1.0).unwrap();
        let sub = &clock_menu(&now, true, false)[0].children;
        assert_eq!(sub[0].label, "12:30:01\u{202f}PM Coordinated Universal Time", "seconds on: the first entry is the long form");
        assert_eq!(sub[1].label, "12:30\u{202f}PM");
        assert_eq!(sub[4].label, "Thursday, April 28, 2022 12:30:01\u{202f}PM Coordinated Universal Time");
        assert_eq!(sub[8].children[0].label, "1651149001 (UNIX Time)");
    }

    /// KNOWN GAP, documented: outside UTC the second entry ends with GLib's zone abbreviation, where Qt writes the zone's
    /// full name ("Arabian Standard Time" for +03, checked with the probe on this machine). Only that one entry differs.
    #[test]
    fn the_long_time_zone_name_is_only_an_abbreviation_outside_utc() {
        let zone = glib::TimeZone::new(Some("Asia/Riyadh"));
        if zone.identifier() != "Asia/Riyadh" {
            return; // no tz database here: GLib fell back to UTC
        }
        let now = glib::DateTime::new(&zone, 2022, 4, 28, 12, 30, 1.0).unwrap();
        let sub = &clock_menu(&now, false, false)[0].children;
        assert_eq!(sub[1].label, "12:30:00\u{202f}PM +03", "Qt: 12:30:00 PM Arabian Standard Time");
        assert_eq!(sub[0].label, "12:30\u{202f}PM", "the other six entries match Qt");
    }

    #[test]
    fn clock_edge_hours_and_dates() {
        let midnight = glib::DateTime::from_utc(2022, 12, 5, 0, 5, 0.0).unwrap();
        let sub = &clock_menu(&midnight, false, false)[0].children;
        assert_eq!((sub[0].label.as_str(), sub[2].label.as_str(), sub[3].label.as_str()), ("12:05\u{202f}AM", "12/5/22", "Monday, December 5, 2022"));
        let evening = glib::DateTime::from_utc(2022, 12, 5, 18, 7, 0.0).unwrap();
        assert_eq!(clock_menu(&evening, false, false)[0].children[0].label, "6:07\u{202f}PM");
        assert_eq!(clock_menu(&evening, false, true)[0].children[0].label, "18:07", "24-hour locale");
    }

    #[test]
    fn every_entry_id_round_trips_and_every_tree_serializes() {
        let actions = [
            Action::Settings("kcm_clock".into()),
            Action::InfoCenter("kcm_energyinfo".into()),
            Action::AddDesktop,
            Action::RemoveDesktop,
            Action::MuteAll { sources: true, mute: false },
            Action::Wifi(true),
            Action::Wwan(false),
            Action::LoginPage,
            Action::Bluetooth(true),
            Action::PairDevice,
            Action::Copy("a:b \"c\"".into()),
            Action::ClearNotifications,
        ];
        for a in actions {
            assert_eq!(Action::parse(&a.id()).as_ref(), Some(&a), "{}", a.id());
        }
        assert_eq!(Action::parse("nonsense"), None);
        assert_eq!(Action::parse("wifi:2"), None);
        assert_eq!(Action::parse("mute:other:1"), None);
        let now = glib::DateTime::from_utc(2022, 4, 28, 12, 30, 1.0).unwrap();
        let everything = [
            volume_menu(&VolumeState::default()),
            network_menu(&NetworkState::default()),
            bluetooth_menu(&BluetoothState::default()),
            brightness_menu(),
            battery_menu(),
            notifications_menu(Some(1), Some(false)),
            pager_menu(2),
            clock_menu(&now, false, false),
        ];
        for tree in everything {
            let json = to_json(&tree);
            assert!(json.starts_with('[') && json.ends_with(']'));
            for i in &tree {
                if i.kind == MenuKind::Action {
                    assert!(Action::parse(&i.id).is_some(), "{} has an id nobody understands: {}", i.label, i.id);
                }
            }
        }
    }

    #[test]
    fn labels_have_no_mnemonic_markers_and_use_the_ellipsis_character() {
        let all: Vec<MenuItem> = [
            volume_menu(&VolumeState::default()),
            network_menu(&NetworkState { wifi_hardware_enabled: true, wifi_device: true, wwan_hardware_enabled: true, modem_device: true, portal: true, ..Default::default() }),
            bluetooth_menu(&BluetoothState { adapters: 1, ..Default::default() }),
            brightness_menu(),
            battery_menu(),
            notifications_menu(Some(1), Some(true)),
            pager_menu(2),
        ]
        .concat();
        for i in &all {
            assert!(!i.label.contains('&'), "{}", i.label);
            assert!(!i.label.contains("..."), "{}", i.label);
        }
    }

    #[test]
    fn tray_icons_map_to_their_applet() {
        assert_eq!(Applet::from_tray_icon("audio-volume-muted-symbolic"), Some(Applet::Volume));
        assert_eq!(Applet::from_tray_icon("network-bluetooth-symbolic"), Some(Applet::Bluetooth), "not the network applet");
        assert_eq!(Applet::from_tray_icon("brightness-high-symbolic"), Some(Applet::Brightness));
        assert_eq!(Applet::from_tray_icon("network-wired-activated-symbolic"), Some(Applet::Network));
        assert_eq!(Applet::from_tray_icon("battery-080-symbolic"), Some(Applet::Battery));
        assert_eq!(Applet::from_tray_icon("arrow-up"), None, "the expander has no menu");
        assert_eq!(Applet::from_name("clock"), Some(Applet::Clock));
        assert_eq!(Applet::from_name("nope"), None);
    }

    #[test]
    fn mute_state_and_device_lists_are_read_from_pactl_text() {
        let sinks = "Sink #56\n\tState: SUSPENDED\n\tName: alsa_output.analog\n\tMute: no\n\tProperties:\n\t\tnode.name = \"x\"\nSink #7\n\tName: easy\n\tMute: yes\n";
        assert!(!all_muted(sinks), "one device is not muted");
        assert!(all_muted("Sink #7\n\tName: easy\n\tMute: yes\nSink #8\n\tName: b\n\tMute: yes\n"));
        assert!(!all_muted(""), "no devices: not 'all muted'");
        let sources = "Source #1\n\tName: mic\n\tMute: yes\nSource #2\n\tName: alsa_output.analog.monitor\n\tMute: no\n";
        assert!(all_muted(sources), "monitors are ignored");
        assert_eq!(device_names("56\talsa_output.analog\tPipeWire\ts32le\tSUSPENDED\n57\talsa_output.analog.monitor\tPipeWire\n"), ["alsa_output.analog"]);
        assert!(rfkill_blocked("bluetooth unblocked blocked\n"));
        assert!(!rfkill_blocked("bluetooth unblocked unblocked\nbluetooth unblocked unblocked\n"));
        assert!(!rfkill_blocked(""));
    }
}
