//! The panel: the bottom panel that is meant to replace plasmashell's, drawn in the style of the Mass Effect
//! login screen (the SDDM theme's game look, not the Plasma style / Kvantum one):
//!   * background: the login screen's "glass floor" (a dark navy strip, a blue glow toward the bottom, a metallic rim
//!     along the top edge), or nothing at all on a desktop with no windows, so the icons sit on the clock bar's
//!     bottom line;
//!   * the menu's colours: unselected items in its blue, the selected one in orange on its highlight band (the band
//!     images are read from the installed SDDM theme at run time, never copied into the repo);
//!   * the clock in white with the date in the login screen's small-caps blue-grey.
//!
//! Step 1 of the bar (see docs/learning-notes.md): look, clock, pager (switches desktop on click), and the tray icons
//! of Plasma's own applets drawn from the same icon theme, display only. The tray host, the applets' clicks and the
//! notification bell come in later steps.
//!
//! While plasmashell still runs, the bar is an Overlay-layer window lying exactly over Plasma's 40-px bottom panel.
//! It runs as its own program, normandy-panel (main.rs); `gapplication action io.github.terminus_star.NormandyPanel panel-toggle`
//! hides and shows it.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gtk::cairo::{Context, LinearGradient};
use gtk::gdk_pixbuf::Pixbuf;
use gtk::prelude::*;
use gtk::{gdk, gio, glib, Application, ApplicationWindow, DrawingArea};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use normandy_common::draw::{self, draw_text, Align, Rgb};
use normandy_common::kde_settings::{self, KdeSettings};

/// Logical height, the same as Plasma's bottom panel (`thickness=40` in plasmashellrc).
pub const HEIGHT: i32 = 40;

// The login screen's colours (/usr/share/sddm/themes/mass-effect-1, Main.qml `pal` for ME1, GlassFloor.qml).
const MENU_BLUE: Rgb = Rgb(0x31, 0x99, 0xc6); // pal.unselected / pal.line
const MENU_ORANGE: Rgb = Rgb(0xff, 0x91, 0x42); // pal.selected / pal.accent
const CLOCK_WHITE: Rgb = Rgb(0xff, 0xff, 0xff);
const DATE_BLUE_GREY: Rgb = Rgb(0x9a, 0xcb, 0xcb); // pal.help
// Plasma recolours symbolic icons with the colour scheme's text colour: Citadel's `ink` (theme/gen_theme.py).
const THEME_INK: Rgb = Rgb(0xcc, 0xff, 0xff);

// Plasma's system tray (plasma-workspace 6.8.2, applets/systemtray/qml/main.qml) with its default settings
// (scaleIconsToFit off, iconSpacing 2): each icon is Kirigami.Units.iconSizes.smallMedium (22) in a cell of
// smallMedium + smallSpacing (4) x iconSpacing (2) = 30; the expander arrow uses the same icon size.
const TRAY_ICON: f64 = 22.0;
const TRAY_STEP: f64 = 30.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    fn cx(&self) -> f64 {
        self.x + self.w / 2.0
    }
    fn cy(&self) -> f64 {
        self.y + self.h / 2.0
    }
}

/// Where everything goes on a bar `width` wide, measured from the user's Plasma panel (logical px at scale 2).
#[derive(Debug, PartialEq)]
pub struct Layout {
    pub launcher: Rect,
    /// x of each orange separator line.
    pub separators: Vec<f64>,
    /// One cell per virtual desktop, in KWin's order, laid out in `rows` rows like the pager.
    pub desktops: Vec<Rect>,
    pub pin: Rect,
    pub title_button: Rect,
    /// One slot per tray icon, left to right.
    pub tray: Vec<Rect>,
    pub clock: Rect,
    pub bell: Rect,
}

pub fn layout(width: f64, desktops: usize, rows: usize, tray_count: usize) -> Layout {
    let h = HEIGHT as f64;
    let rows = rows.clamp(1, 2);
    let columns = desktops.div_ceil(rows).max(1);
    // Measured on the user's Plasma panel (screenshot at scale 2, halved): the desktop Pager's cells are 24x15 on a
    // 25-px step across and 16 down, starting at x 89. The column at x 60-84 before it is Plasma's Activity Pager
    // (activities, not desktops): its space is left free here.
    let (cell_w, cell_step, cell_h) = (24.0, 25.0, if rows == 1 { 31.0 } else { 15.0 });
    let pager_x = 89.0;
    let desktops = (0..desktops)
        // KWin fills the grid row by row: with 6 desktops in 2 rows, 1 2 3 on top and 4 5 6 below.
        .map(|i| Rect { x: pager_x + (i % columns) as f64 * cell_step, y: 4.0 + (i / columns) as f64 * 16.0, w: cell_w, h: cell_h })
        .collect::<Vec<_>>();
    let pager_end = pager_x + (columns as f64 - 1.0) * cell_step + cell_w;
    // Offsets measured pixel by pixel against Plasma's panel (scratch/align.py): pin centre 183.75, title button
    // 237.75, separators at 49.25 / 209.25 / first tray slot - 16.75.
    let pin = Rect { x: pager_end + 8.25, y: 8.0, w: 24.0, h: 24.0 };
    let title_button = Rect { x: pin.x + 54.75, y: 8.0, w: 24.0, h: 24.0 };

    let bell = Rect { x: width - 43.0, y: 6.0, w: 28.0, h: 28.0 };
    let clock = Rect { x: width - 157.0, y: 0.0, w: 104.0, h };
    // The tray's last slot (the "show hidden icons" arrow) is centred 172 px from the right edge.
    let tray_end = width - 154.0;
    let mut tray = (0..tray_count)
        .map(|i| Rect { x: tray_end - (tray_count - i) as f64 * TRAY_STEP, y: 6.0, w: TRAY_STEP, h: 28.0 })
        .collect::<Vec<_>>();
    // The last slot is Plasma's expander arrow, its own item beside the icon grid: measured 2.25 px further left.
    if let Some(arrow) = tray.last_mut() {
        arrow.x -= 2.25;
    }
    let tray_start = tray.first().map_or(tray_end, |r| r.x);
    Layout {
        launcher: Rect { x: 10.0, y: 6.0, w: 28.0, h: 28.0 },
        separators: vec![49.25, pin.x + 38.25, tray_start - 16.75],
        desktops,
        pin,
        title_button,
        tray,
        clock,
        bell,
    }
}

/// What the pointer is over, for the hover highlight and clicks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Launcher,
    Desktop(usize),
    Pin,
    TitleButton,
    Tray(usize),
    Clock,
    Bell,
}

pub fn hit_at(l: &Layout, x: f64, y: f64) -> Option<Hit> {
    if l.launcher.contains(x, y) {
        return Some(Hit::Launcher);
    }
    if let Some(i) = l.desktops.iter().position(|r| r.contains(x, y)) {
        return Some(Hit::Desktop(i));
    }
    if l.pin.contains(x, y) {
        return Some(Hit::Pin);
    }
    if l.title_button.contains(x, y) {
        return Some(Hit::TitleButton);
    }
    if let Some(i) = l.tray.iter().position(|r| r.contains(x, y)) {
        return Some(Hit::Tray(i));
    }
    if l.clock.contains(x, y) {
        return Some(Hit::Clock);
    }
    if l.bell.contains(x, y) {
        return Some(Hit::Bell);
    }
    None
}

/// KWin's virtual desktops (org.kde.KWin.VirtualDesktopManager): their ids in order, how many rows the pager shows,
/// and which one is current. Kept current from KWin's change signals.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Desktops {
    pub ids: Vec<String>,
    pub rows: usize,
    pub current: String,
}

impl Desktops {
    pub fn current_index(&self) -> Option<usize> {
        self.ids.iter().position(|id| *id == self.current)
    }
}

const KWIN: &str = "org.kde.KWin";
const VDM_PATH: &str = "/VirtualDesktopManager";
const VDM_IFACE: &str = "org.kde.KWin.VirtualDesktopManager";

/// State shared by every monitor's bar.
pub struct PanelBar {
    pub visible: Cell<bool>,
    /// Outputs (connector names) that have an application window on the current desktop, from the KWin script's
    /// report. None until the first report: the bar then stays opaque.
    busy_outputs: RefCell<Option<HashSet<String>>>,
    desktops: RefCell<Desktops>,
    /// Icon name + pixel size -> the icon from the current icon theme (None: the theme has no such icon).
    icons: RefCell<HashMap<(String, i32), Option<Pixbuf>>>,
    /// KDE's System Settings choices the bar follows (kde_settings.rs), re-read when their files change.
    settings: RefCell<KdeSettings>,
    /// The bar's own icon theme object, set to KDE's icon theme (so the HUD's other windows are not affected).
    icon_theme: gtk::IconTheme,
    _settings_monitors: RefCell<Vec<gio::FileMonitor>>,
    connection: Option<gio::DBusConnection>,
    /// The system bus (UPower, power-profiles-daemon), for the battery tooltip.
    system: Option<gio::DBusConnection>,
    on_change: Box<dyn Fn()>,
    _subs: RefCell<Vec<gio::SignalSubscription>>,
}

impl PanelBar {
    pub fn new(on_change: impl Fn() + 'static) -> Rc<Self> {
        let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok();
        let settings = kde_settings::load();
        // Named right away: asking a new, unnamed IconTheme for its name crashes in the gtk4-rs binding (GTK returns
        // NULL where the binding expects a string), so the name is never read back, only compared in `apply_settings`.
        let icon_theme = gtk::IconTheme::new();
        icon_theme.set_theme_name(Some(&settings.icon_theme));
        let bar = Rc::new(Self {
            visible: Cell::new(false),
            busy_outputs: RefCell::new(None),
            desktops: RefCell::new(Desktops::default()),
            icons: RefCell::new(HashMap::new()),
            settings: RefCell::new(settings),
            icon_theme,
            _settings_monitors: RefCell::new(Vec::new()),
            connection,
            system: gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).ok(),
            on_change: Box::new(on_change),
            _subs: RefCell::new(Vec::new()),
        });
        bar.watch_desktops();
        let weak = Rc::downgrade(&bar);
        *bar._settings_monitors.borrow_mut() = kde_settings::watch(move || {
            if let Some(bar) = weak.upgrade() {
                bar.apply_settings(kde_settings::load());
                (bar.on_change)();
            }
        });
        bar
    }

    fn apply_settings(&self, new: KdeSettings) {
        if self.settings.borrow().icon_theme != new.icon_theme {
            self.icon_theme.set_theme_name(Some(&new.icon_theme));
            self.icons.borrow_mut().clear();
        }
        *self.settings.borrow_mut() = new;
    }

    fn font(&self) -> String {
        self.settings.borrow().font_family.clone()
    }

    /// Which outputs have an application window on the current desktop (from the KWin report, kwin_report.rs).
    pub fn set_busy_outputs(&self, outputs: HashSet<String>) {
        *self.busy_outputs.borrow_mut() = Some(outputs);
        (self.on_change)();
    }

    fn transparent_on(&self, connector: Option<&str>) -> bool {
        match (&*self.busy_outputs.borrow(), connector) {
            (Some(busy), Some(c)) => !busy.contains(c),
            _ => false,
        }
    }

    fn watch_desktops(self: &Rc<Self>) {
        let Some(conn) = self.connection.clone() else { return };
        let weak = Rc::downgrade(self);
        let refresh = move || {
            let Some(bar) = weak.upgrade() else { return };
            bar.read_desktops();
        };
        refresh();
        let mut subs = Vec::new();
        for member in ["currentChanged", "countChanged", "rowsChanged", "desktopDataChanged"] {
            let refresh = refresh.clone();
            subs.push(conn.subscribe_to_signal(
                Some(KWIN),
                Some(VDM_IFACE),
                Some(member),
                Some(VDM_PATH),
                None,
                gio::DBusSignalFlags::NONE,
                move |_| refresh(),
            ));
        }
        *self._subs.borrow_mut() = subs;
    }

    fn read_desktops(self: &Rc<Self>) {
        let Some(conn) = self.connection.clone() else { return };
        let weak = Rc::downgrade(self);
        conn.call(
            Some(KWIN),
            VDM_PATH,
            "org.freedesktop.DBus.Properties",
            "GetAll",
            Some(&(VDM_IFACE,).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            2000,
            gio::Cancellable::NONE,
            move |result| {
                let (Some(bar), Ok(reply)) = (weak.upgrade(), result) else { return };
                let props = glib::VariantDict::new(Some(&reply.child_value(0)));
                let mut d = Desktops::default();
                if let Some(list) = props.lookup_value("desktops", None) {
                    let mut entries: Vec<(u32, String)> = (0..list.n_children())
                        .filter_map(|i| {
                            let e = list.child_value(i);
                            Some((e.child_value(0).get::<u32>()?, e.child_value(1).get::<String>()?))
                        })
                        .collect();
                    entries.sort();
                    d.ids = entries.into_iter().map(|(_, id)| id).collect();
                }
                d.rows = props.lookup_value("rows", None).and_then(|v| v.get::<u32>()).unwrap_or(1) as usize;
                d.current = props.lookup_value("current", None).and_then(|v| v.get::<String>()).unwrap_or_default();
                *bar.desktops.borrow_mut() = d;
                (bar.on_change)();
            },
        );
    }

    fn switch_desktop(&self, index: usize) {
        let (Some(conn), Some(id)) = (self.connection.as_ref(), self.desktops.borrow().ids.get(index).cloned()) else {
            return;
        };
        conn.call(
            Some(KWIN),
            VDM_PATH,
            "org.freedesktop.DBus.Properties",
            "Set",
            Some(&(VDM_IFACE, "current", id.to_variant()).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            2000,
            gio::Cancellable::NONE,
            |_| {},
        );
    }

    fn run_menu_action(&self, action: MenuAction) {
        match action {
            MenuAction::Settings(module) => {
                // Started detached; wait_async reaps it when the settings window is closed.
                match gio::Subprocess::newv(&[std::ffi::OsStr::new("kcmshell6"), std::ffi::OsStr::new(module)], gio::SubprocessFlags::NONE) {
                    Ok(child) => child.wait_async(gio::Cancellable::NONE, |_| {}),
                    Err(e) => eprintln!("normandy-hud: could not start kcmshell6 {module}: {e}"),
                }
            }
            MenuAction::AddDesktop => {
                let count = self.desktops.borrow().ids.len() as u32;
                self.call_vdm("createDesktop", (count, format!("Desktop {}", count + 1)).to_variant());
            }
            MenuAction::RemoveDesktop => {
                // Plasma's pager removes the last desktop.
                if let Some(id) = self.desktops.borrow().ids.last().cloned() {
                    if self.desktops.borrow().ids.len() > 1 {
                        self.call_vdm("removeDesktop", (id,).to_variant());
                    }
                }
            }
        }
    }

    fn call_vdm(&self, method: &str, args: glib::Variant) {
        let Some(conn) = self.connection.as_ref() else { return };
        conn.call(Some(KWIN), VDM_PATH, VDM_IFACE, method, Some(&args), None, gio::DBusCallFlags::NONE, 2000, gio::Cancellable::NONE, |_| {});
    }

    /// Reads the battery tooltip's data from UPower and power-profiles-daemon, then calls `done` (on the main loop).
    fn fetch_battery(&self, done: impl FnOnce(BatteryInfo) + 'static) {
        let Some(sys) = self.system.clone() else { return };
        let get_all = |conn: &gio::DBusConnection, name: &str, path: &str, iface: &str, then: Box<dyn FnOnce(Option<glib::VariantDict>)>| {
            conn.call(
                Some(name),
                path,
                "org.freedesktop.DBus.Properties",
                "GetAll",
                Some(&(iface,).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                2000,
                gio::Cancellable::NONE,
                move |result| then(result.ok().map(|r| glib::VariantDict::new(Some(&r.child_value(0))))),
            );
        };
        let sys2 = sys.clone();
        get_all(&sys, "org.freedesktop.UPower", "/org/freedesktop/UPower/devices/DisplayDevice", "org.freedesktop.UPower.Device",
            Box::new(move |device| {
                let mut b = BatteryInfo::default();
                if let Some(d) = device {
                    b.present = d.lookup_value("IsPresent", None).and_then(|v| v.get::<bool>()).unwrap_or(false);
                    b.percent = d.lookup_value("Percentage", None).and_then(|v| v.get::<f64>()).unwrap_or(-1.0);
                    b.state = d.lookup_value("State", None).and_then(|v| v.get::<u32>()).unwrap_or(0);
                    b.time_to_empty = d.lookup_value("TimeToEmpty", None).and_then(|v| v.get::<i64>()).unwrap_or(0);
                    b.time_to_full = d.lookup_value("TimeToFull", None).and_then(|v| v.get::<i64>()).unwrap_or(0);
                }
                let sys3 = sys2.clone();
                get_all(&sys2, "org.freedesktop.UPower", "/org/freedesktop/UPower", "org.freedesktop.UPower",
                    Box::new(move |upower| {
                        b.plugged_in = !upower
                            .and_then(|d| d.lookup_value("OnBattery", None))
                            .and_then(|v| v.get::<bool>())
                            .unwrap_or(false);
                        get_all(&sys3, "org.freedesktop.UPower.PowerProfiles", "/org/freedesktop/UPower/PowerProfiles",
                            "org.freedesktop.UPower.PowerProfiles",
                            Box::new(move |ppd| {
                                if let Some(d) = ppd {
                                    b.profile = d.lookup_value("ActiveProfile", None).and_then(|v| v.get::<String>());
                                    b.profile_holds = d.lookup_value("ActiveProfileHolds", None).map_or(0, |v| v.n_children());
                                }
                                done(b);
                            }));
                    }));
            }));
    }

    /// `name` from KDE's icon theme (System Settings > Icons; YAMIS-Citadel here, inherited themes included, the same
    /// lookup Plasma's tray does), rendered at `px` device pixels. Cached.
    fn icon(&self, name: &str, px: i32) -> Option<Pixbuf> {
        let key = (name.to_string(), px);
        if let Some(hit) = self.icons.borrow().get(&key) {
            return hit.clone();
        }
        let theme = &self.icon_theme;
        let loaded = (|| {
            if !theme.has_icon(name) {
                return None;
            }
            let paintable = theme.lookup_icon(name, &[], px, 1, gtk::TextDirection::None, gtk::IconLookupFlags::empty());
            let path = paintable.file()?.path()?;
            Pixbuf::from_file_at_size(path, px, px).ok()
        })();
        self.icons.borrow_mut().insert(key, loaded.clone());
        loaded
    }
}


/// The tray icons of Plasma's own applets, in the order the user's panel shows them (Panel Colorizer's list:
/// volume, Bluetooth, brightness, networks, battery, then the "show hidden icons" arrow). Display only in step 1.
fn builtin_tray_icons(audio: &normandy_common::audio::Audio) -> Vec<(String, Option<String>)> {
    let volume = match audio.volume() {
        Some(v) if v.muted || v.level <= 0.0 => "audio-volume-muted-symbolic",
        Some(v) if v.level < 0.34 => "audio-volume-low-symbolic",
        Some(v) if v.level < 0.67 => "audio-volume-medium-symbolic",
        Some(_) => "audio-volume-high-symbolic",
        None => "audio-volume-muted-symbolic",
    };
    let battery = read_battery_percent();
    let battery_icon = match battery {
        Some(p) => format!("battery-{:03}-symbolic", ((p + 5) / 10 * 10).min(100)),
        None => "battery-full-symbolic".to_string(),
    };
    vec![
        (volume.to_string(), None),
        ("network-bluetooth-symbolic".to_string(), None),
        ("brightness-high-symbolic".to_string(), None),
        // The plain "connected" icon Plasma shows now; following the real connection state is the network step.
        ("network-wired-activated-symbolic".to_string(), None),
        (battery_icon, battery.map(|p| format!("{p}%"))),
        ("arrow-up".to_string(), None),
    ]
}

/// What a right-click menu entry does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuAction {
    /// Open a System Settings page on its own (`kcmshell6 <module>`), as Plasma's "Configure..." entries do.
    Settings(&'static str),
    /// The pager's "Add Virtual Desktop" / "Remove Virtual Desktop" (KWin's createDesktop / removeDesktop).
    AddDesktop,
    RemoveDesktop,
}

/// The right-click menu for what was clicked: Plasma's entries for the same applet, pointing at the same System Settings
/// pages (those stay with KWin and System Settings, not plasmashell). `tray_icon` is the clicked tray item's icon name.
pub fn menu_for(hit: Hit, tray_icon: Option<&str>) -> Vec<(&'static str, MenuAction)> {
    use MenuAction::*;
    match hit {
        Hit::Desktop(_) => vec![
            ("Add Virtual Desktop", AddDesktop),
            ("Remove Virtual Desktop", RemoveDesktop),
            ("Configure Virtual Desktops...", Settings("kcm_kwin_virtualdesktops")),
        ],
        Hit::Clock => vec![
            ("Adjust Date and Time...", Settings("kcm_clock")),
            ("Set Time Format...", Settings("kcm_regionandlang")),
        ],
        Hit::Bell => vec![("Configure Notifications...", Settings("kcm_notifications"))],
        Hit::Tray(_) => match tray_icon.unwrap_or("") {
            n if n.starts_with("audio-volume") => vec![("Configure Audio Devices...", Settings("kcm_pulseaudio"))],
            n if n.contains("bluetooth") => vec![("Configure Bluetooth...", Settings("kcm_bluetooth"))],
            n if n.starts_with("brightness") => vec![
                ("Configure Night Light...", Settings("kcm_nightlight")),
                ("Configure Display...", Settings("kcm_kscreen")),
            ],
            n if n.starts_with("network") => vec![("Configure Network Connections...", Settings("kcm_networkmanagement"))],
            n if n.starts_with("battery") => vec![("Configure Energy Saving...", Settings("kcm_powerdevilprofilesconfig"))],
            _ => Vec::new(),
        },
        Hit::Launcher | Hit::Pin | Hit::TitleButton => Vec::new(),
    }
}

/// What the battery tooltip needs: UPower's DisplayDevice (the combined laptop battery), whether the machine runs on
/// battery, and power-profiles-daemon's state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BatteryInfo {
    /// UPower `IsPresent`.
    pub present: bool,
    pub percent: f64,
    /// UPower `State`: 1 charging, 2 discharging, 3 empty, 4 fully charged, 5 pending charge, 6 pending discharge.
    pub state: u32,
    /// UPower's `OnBattery` (inverted: plugged in = not on battery).
    pub plugged_in: bool,
    /// Seconds, from `TimeToEmpty` / `TimeToFull` (0 when unknown).
    pub time_to_empty: i64,
    pub time_to_full: i64,
    /// power-profiles-daemon `ActiveProfile` ("performance", "balanced", "power-saver"); None without the daemon.
    pub profile: Option<String>,
    /// How many applications hold a profile (`ActiveProfileHolds`).
    pub profile_holds: usize,
}

const UPOWER_CHARGING: u32 = 1;
const UPOWER_DISCHARGING: u32 = 2;
const UPOWER_FULLY_CHARGED: u32 = 4;
const UPOWER_PENDING_CHARGE: u32 = 5; // Plasma's BatteryControlModel::NoCharge

/// "H:MM", as KCoreAddons' formatDuration with HideSeconds.
fn format_duration(seconds: i64) -> String {
    let minutes = seconds.max(0) / 60;
    format!("{}:{:02}", minutes / 60, minutes % 60)
}

/// Plasma's battery tooltip, text for text: powerdevil `applets/batterymonitor/main.qml` (Plasma 6.8)
/// `toolTipMainText` and `toolTipSubText` (lines below the main one, joined by newlines). The bar holds no sleep
/// inhibition yet, so the inhibition line is always the "disable" one.
pub fn battery_tooltip_text(b: &BatteryInfo) -> (String, String) {
    let fully_charged = b.plugged_in && b.state == UPOWER_FULLY_CHARGED;
    let percent = b.percent.round() as i64;
    let main = if !b.present {
        "Power and Battery".to_string()
    } else if fully_charged {
        "Fully Charged".to_string()
    } else if percent < 0 {
        "Battery level unknown".to_string()
    } else if b.plugged_in && b.state == UPOWER_PENDING_CHARGE {
        format!("Battery at {percent}%, not Charging")
    } else if b.plugged_in && b.state == UPOWER_DISCHARGING {
        format!("Battery at {percent}%, plugged in but still discharging")
    } else if b.plugged_in && b.state == UPOWER_CHARGING {
        format!("Battery at {percent}%, Charging")
    } else {
        format!("Battery at {percent}%")
    };

    let mut parts: Vec<String> = Vec::new();
    if b.plugged_in && b.state == UPOWER_DISCHARGING {
        parts.push("The power supply is not powerful enough to charge the battery".into());
    }
    if !b.present {
        parts.push("No Batteries Available".into());
    } else {
        let remaining = if b.state == UPOWER_CHARGING { b.time_to_full } else { b.time_to_empty };
        if remaining > 0 {
            if b.state == UPOWER_FULLY_CHARGED {
                // nothing
            } else if b.plugged_in && b.state == UPOWER_CHARGING {
                parts.push(format!("{} until fully charged", format_duration(remaining)));
            } else {
                parts.push(format!("{} remaining", format_duration(remaining)));
            }
        } else if b.state == UPOWER_PENDING_CHARGE && !fully_charged {
            parts.push("Not charging".into());
        }
    }
    parts.push("Middle-click to disable automatic sleep and screen locking".into());
    match b.profile.as_deref() {
        Some("performance") if b.profile_holds > 0 => parts.push(if b.profile_holds == 1 {
            "An application has requested activating Performance mode".into()
        } else {
            format!("{} applications have requested activating Performance mode", b.profile_holds)
        }),
        Some("performance") => parts.push("System is in Performance mode; scroll to change".into()),
        Some("power-saver") if b.profile_holds > 0 => parts.push(if b.profile_holds == 1 {
            "An application has requested activating Power Save mode".into()
        } else {
            format!("{} applications have requested activating Power Save mode", b.profile_holds)
        }),
        Some("power-saver") => parts.push("System is in Power Save mode; scroll to change".into()),
        Some("balanced") => parts.push("System is in Balanced Power mode; scroll to change".into()),
        _ => {}
    }
    (main, parts.join("\n"))
}

/// The battery icon for a given state (the tooltip's 32-px icon, the same name family as the tray's).
fn builtin_tray_icons_battery_name(b: &BatteryInfo) -> String {
    let level = ((b.percent.max(0.0) as u32 + 5) / 10 * 10).min(100);
    let charging = if b.plugged_in && b.state == UPOWER_CHARGING { "-charging" } else { "" };
    format!("battery-{level:03}{charging}-symbolic")
}

/// The laptop battery's charge in percent, from sysfs (BAT0/BAT1/...). None without a battery.
fn read_battery_percent() -> Option<u32> {
    std::fs::read_dir("/sys/class/power_supply").ok()?.flatten().find_map(|entry| {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("BAT") {
            return None;
        }
        std::fs::read_to_string(entry.path().join("capacity")).ok()?.trim().parse().ok()
    })
}

/// Creates one monitor's bar window (hidden unless the bar is switched on).
pub fn create_window(
    app: &Application,
    monitor: Option<&gdk::Monitor>,
    bar: Rc<PanelBar>,
    audio: Rc<normandy_common::audio::Audio>,
) -> DrawingArea {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("Normandy Panel")
        .decorated(false)
        .resizable(true) // stretched by the Left+Right anchors; see create_bar_window in main.rs
        .default_width(1)
        .default_height(HEIGHT)
        .build();
    window.add_css_class("normandy");
    window.init_layer_shell();
    window.set_monitor(monitor);
    window.set_namespace(Some("normandy-panel-bar"));
    // Over Plasma's own panel while both exist, so the two can be compared by toggling.
    window.set_layer(Layer::Overlay);
    window.set_keyboard_mode(KeyboardMode::None);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Left, true);
    window.set_anchor(Edge::Right, true);
    window.set_exclusive_zone(-1);

    let connector = monitor.and_then(|m| m.connector()).map(|c| c.to_string());
    let hover: Rc<Cell<Option<Hit>>> = Rc::new(Cell::new(None));

    let area = DrawingArea::new();
    area.add_css_class("normandy-area");
    area.set_content_height(HEIGHT);
    {
        let (bar, audio, hover, connector) = (Rc::clone(&bar), Rc::clone(&audio), Rc::clone(&hover), connector.clone());
        area.set_draw_func(move |area, cr, width, _height| {
            // The widget's scale, not cairo's: GTK records this drawing on a scale-1 surface and replays it at the
            // output's scale, so images must be built at full resolution here (see `blit`).
            let scale = area.scale_factor().max(1) as f64;
            draw(cr, width.max(1) as f64, scale, &bar, &audio, hover.get(), bar.transparent_on(connector.as_deref()));
        });
    }

    let current_layout = {
        let (bar, audio) = (Rc::clone(&bar), Rc::clone(&audio));
        move |area: &DrawingArea| {
            let d = bar.desktops.borrow();
            layout(area.width() as f64, d.ids.len(), d.rows, builtin_tray_icons(&audio).len())
        }
    };

    // The tooltip: its own small layer window above the bar, shown after Kirigami's tooltip delay.
    let tip: Rc<RefCell<Option<Tip>>> = Rc::new(RefCell::new(None));
    let tip_window = ApplicationWindow::builder().application(app).title("Normandy Panel Tooltip").decorated(false).build();
    tip_window.add_css_class("normandy");
    tip_window.init_layer_shell();
    tip_window.set_monitor(monitor);
    tip_window.set_namespace(Some("normandy-panel-tooltip"));
    tip_window.set_layer(Layer::Overlay);
    tip_window.set_keyboard_mode(KeyboardMode::None);
    tip_window.set_anchor(Edge::Bottom, true);
    tip_window.set_anchor(Edge::Left, true);
    tip_window.set_exclusive_zone(-1);
    tip_window.set_margin(Edge::Bottom, HEIGHT + 4);
    let tip_area = DrawingArea::new();
    tip_area.add_css_class("normandy-area");
    {
        let (tip, bar) = (Rc::clone(&tip), Rc::clone(&bar));
        tip_area.set_draw_func(move |area, cr, _w, _h| {
            if let Some(t) = tip.borrow().as_ref() {
                let scale = area.scale_factor().max(1) as f64;
                let icon = bar.icon(&t.icon, (TIP_ICON * scale).round() as i32);
                draw_tip(cr, t, icon.as_ref(), scale);
            }
        });
    }
    tip_window.set_child(Some(&tip_area));
    tip_window.set_can_target(false);
    window.connect_destroy({
        let tip_window = tip_window.clone();
        move |_| tip_window.destroy()
    });
    let tip_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    let hide_tip = {
        let (tip_window, tip_timer) = (tip_window.clone(), Rc::clone(&tip_timer));
        move || {
            if let Some(id) = tip_timer.borrow_mut().take() {
                id.remove();
            }
            tip_window.set_visible(false);
        }
    };

    let motion = gtk::EventControllerMotion::new();
    {
        let (hover, current_layout, hide_tip) = (Rc::clone(&hover), current_layout.clone(), hide_tip.clone());
        let (bar, audio, tip, tip_window, tip_area, tip_timer) =
            (Rc::clone(&bar), Rc::clone(&audio), Rc::clone(&tip), tip_window.clone(), tip_area.clone(), Rc::clone(&tip_timer));
        motion.connect_motion(move |controller, x, y| {
            let Some(area) = controller.widget().and_then(|w| w.downcast::<DrawingArea>().ok()) else { return };
            let l = current_layout(&area);
            let hit = hit_at(&l, x, y);
            if hit == hover.get() {
                return;
            }
            hover.set(hit);
            area.queue_draw();
            hide_tip();
            // Only the battery has a tooltip so far.
            let battery = builtin_tray_icons(&audio).iter().position(|(name, _)| name.starts_with("battery"));
            let (Some(Hit::Tray(i)), Some(b)) = (hit, battery) else { return };
            if i != b {
                return;
            }
            let slot_cx = l.tray[i].cx();
            let bar_width = area.width() as f64;
            let (bar, tip, tip_window, tip_area, timer_slot) =
                (Rc::clone(&bar), Rc::clone(&tip), tip_window.clone(), tip_area.clone(), Rc::clone(&tip_timer));
            // System Settings > General Behavior > animation speed scales the delay (0 = immediate).
            let delay = (TIP_DELAY_MS * bar.settings.borrow().animation_factor).round() as u64;
            let id = glib::timeout_add_local_once(std::time::Duration::from_millis(delay), move || {
                timer_slot.borrow_mut().take();
                let for_font = Rc::clone(&bar);
                bar.fetch_battery(move |info| {
                    let (main, sub) = battery_tooltip_text(&info);
                    let icon = builtin_tray_icons_battery_name(&info);
                    let (font, pt) = (for_font.font(), for_font.settings.borrow().font_pt);
                    let t = build_tip(&icon, &main, &sub, &font, pt);
                    let left = (slot_cx - t.w / 2.0).clamp(4.0, (bar_width - t.w - 4.0).max(4.0));
                    tip_area.set_content_width(t.w as i32);
                    tip_area.set_content_height(t.h as i32);
                    tip_window.set_default_size(t.w as i32, t.h as i32);
                    tip_window.set_margin(Edge::Left, left.round() as i32);
                    *tip.borrow_mut() = Some(t);
                    tip_area.queue_draw();
                    tip_window.set_visible(true);
                });
            });
            *tip_timer.borrow_mut() = Some(id);
        });
    }
    {
        let (hover, hide_tip) = (Rc::clone(&hover), hide_tip.clone());
        motion.connect_leave(move |controller| {
            hover.set(None);
            hide_tip();
            if let Some(area) = controller.widget() {
                area.queue_draw();
            }
        });
    }
    area.add_controller(motion);

    // The right-click menu: its own small layer window above the clicked item. It takes the keyboard while open
    // (Escape closes it) and closes when it loses focus (a click anywhere else), or after an entry is picked.
    let menu: Rc<RefCell<Vec<(&'static str, MenuAction)>>> = Rc::new(RefCell::new(Vec::new()));
    let menu_hover: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));
    let menu_window = ApplicationWindow::builder().application(app).title("Normandy Panel Menu").decorated(false).build();
    menu_window.add_css_class("normandy");
    menu_window.init_layer_shell();
    menu_window.set_monitor(monitor);
    menu_window.set_namespace(Some("normandy-panel-menu"));
    menu_window.set_layer(Layer::Overlay);
    menu_window.set_keyboard_mode(KeyboardMode::OnDemand);
    menu_window.set_anchor(Edge::Bottom, true);
    menu_window.set_anchor(Edge::Left, true);
    menu_window.set_exclusive_zone(-1);
    menu_window.set_margin(Edge::Bottom, HEIGHT + 4);
    let menu_area = DrawingArea::new();
    menu_area.add_css_class("normandy-area");
    {
        let (menu, menu_hover, bar) = (Rc::clone(&menu), Rc::clone(&menu_hover), Rc::clone(&bar));
        menu_area.set_draw_func(move |_area, cr, w, h| {
            draw_menu(cr, w as f64, h as f64, &menu.borrow(), menu_hover.get(), &bar);
        });
    }
    {
        let motion = gtk::EventControllerMotion::new();
        let (menu, menu_hover) = (Rc::clone(&menu), Rc::clone(&menu_hover));
        motion.connect_motion(move |controller, _x, y| {
            let row = menu_row_at(y, menu.borrow().len());
            if row != menu_hover.get() {
                menu_hover.set(row);
                if let Some(w) = controller.widget() {
                    w.queue_draw();
                }
            }
        });
        menu_area.add_controller(motion);
    }
    {
        let pick = gtk::GestureClick::new();
        let (menu, bar, menu_window) = (Rc::clone(&menu), Rc::clone(&bar), menu_window.clone());
        pick.connect_released(move |_gesture, _n, _x, y| {
            let chosen = menu_row_at(y, menu.borrow().len()).map(|i| menu.borrow()[i].1);
            menu_window.set_visible(false);
            if let Some(action) = chosen {
                bar.run_menu_action(action);
            }
        });
        menu_area.add_controller(pick);
    }
    {
        let keys = gtk::EventControllerKey::new();
        let to_close = menu_window.clone();
        keys.connect_key_pressed(move |_c, key, _code, _mods| {
            if key == gdk::Key::Escape {
                to_close.set_visible(false);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        menu_window.add_controller(keys);
    }
    menu_window.connect_is_active_notify(|w| {
        if !w.is_active() {
            w.set_visible(false);
        }
    });
    menu_window.set_child(Some(&menu_area));
    window.connect_destroy({
        let menu_window = menu_window.clone();
        move |_| menu_window.destroy()
    });

    let click = gtk::GestureClick::new();
    click.set_button(0);
    {
        let (bar, audio, hide_tip) = (Rc::clone(&bar), Rc::clone(&audio), hide_tip.clone());
        click.connect_released(move |gesture, _n, x, y| {
            let Some(area) = gesture.widget().and_then(|w| w.downcast::<DrawingArea>().ok()) else { return };
            let l = current_layout(&area);
            let hit = hit_at(&l, x, y);
            match (gesture.current_button(), hit) {
                (1, Some(Hit::Desktop(i))) => bar.switch_desktop(i),
                (3, Some(hit)) => {
                    let tray = builtin_tray_icons(&audio);
                    let tray_icon = match hit {
                        Hit::Tray(i) => tray.get(i).map(|(name, _)| name.as_str()),
                        _ => None,
                    };
                    let entries = menu_for(hit, tray_icon);
                    if entries.is_empty() {
                        return;
                    }
                    hide_tip();
                    let (w, h) = menu_size(&entries, &bar.font(), bar.settings.borrow().font_pt);
                    let anchor_cx = match hit {
                        Hit::Desktop(i) => l.desktops[i].cx(),
                        Hit::Tray(i) => l.tray[i].cx(),
                        Hit::Clock => l.clock.cx(),
                        Hit::Bell => l.bell.cx(),
                        _ => x,
                    };
                    let left = (anchor_cx - w / 2.0).clamp(4.0, (area.width() as f64 - w - 4.0).max(4.0));
                    *menu.borrow_mut() = entries;
                    menu_hover.set(None);
                    menu_area.set_content_width(w as i32);
                    menu_area.set_content_height(h as i32);
                    menu_window.set_default_size(w as i32, h as i32);
                    menu_window.set_margin(Edge::Left, left.round() as i32);
                    menu_area.queue_draw();
                    menu_window.set_visible(true);
                }
                _ => {}
            }
        });
    }
    area.add_controller(click);

    window.set_child(Some(&area));
    window.present();
    window.set_visible(bar.visible.get());
    area
}

fn draw(cr: &Context, width: f64, scale: f64, bar: &PanelBar, audio: &normandy_common::audio::Audio, hover: Option<Hit>, transparent: bool) {
    let desktops = bar.desktops.borrow().clone();
    let font = bar.font();
    let font = font.as_str();
    let use_24h = bar.settings.borrow().use_24h;
    let tray = builtin_tray_icons(audio);
    let l = layout(width, desktops.ids.len(), desktops.rows, tray.len());
    let px = |logical: f64| (logical * scale).round() as i32;

    if !transparent {
        draw_glass_floor(cr, width, HEIGHT as f64);
    }

    for &x in &l.separators {
        draw::set_source(cr, MENU_ORANGE, 0.9);
        cr.set_line_width(3.0);
        cr.move_to(x, 10.0);
        cr.line_to(x, HEIGHT as f64 - 11.0);
        let _ = cr.stroke();
    }

    // Hover: the login menu's selection band behind whatever the pointer is over.
    let hovered_rect = match hover {
        Some(Hit::Launcher) => Some(l.launcher),
        Some(Hit::Desktop(i)) => l.desktops.get(i).copied(),
        Some(Hit::Pin) => Some(l.pin),
        Some(Hit::TitleButton) => Some(l.title_button),
        Some(Hit::Tray(i)) => l.tray.get(i).copied(),
        Some(Hit::Clock) => Some(l.clock),
        Some(Hit::Bell) => Some(l.bell),
        None => None,
    };
    if let Some(r) = hovered_rect {
        draw_highlight(cr, r);
    }

    let icon = |name: &str, r: Rect, size: f64| {
        if let Some(pixbuf) = bar.icon(name, px(size)) {
            blit(cr, &pixbuf, Rect { x: r.cx() - size / 2.0, y: r.cy() - size / 2.0, w: size, h: size }, 1.0, scale);
        }
    };
    icon("systems-alliance", l.launcher, 32.0);
    // The pin applet (org.kde.olib.pinpanel, CompactRepresentation.qml) shows window-pin-symbolic while unpinned.
    // These breeze symbolic icons carry wide built-in padding, so their boxes are sized to give Plasma's measured glyph
    // sizes (pin 22, title button 13, bell 22 px), not the applets' nominal icon sizes.
    if let Some(pixbuf) = bar.icon("window-pin-symbolic", px(30.0)) {
        draw_tinted(cr, &pixbuf, l.pin, 30.0, THEME_INK, scale);
    }
    // Breeze's symbolic icons (this one comes from breeze-dark, which YAMIS-Citadel inherits) are drawn in a dark
    // default colour that Plasma recolours; draw its shape filled with the menu's light text colour instead.
    if let Some(pixbuf) = bar.icon("window-maximize-symbolic", px(26.0)) {
        draw_tinted(cr, &pixbuf, l.title_button, 26.0, THEME_INK, scale);
    }
    icon("notification-inactive-symbolic", l.bell, 36.0);
    for ((name, _), r) in tray.iter().zip(&l.tray) {
        icon(name, *r, TRAY_ICON);
    }
    // The battery's percentage in a small outlined pill over the lower half of the icon, like Plasma's.
    for ((_, label), r) in tray.iter().zip(&l.tray) {
        if let Some(label) = label {
            let w = draw::measure_text_width(cr, label, font, 8.5);
            let (x, y, h) = (r.cx() - w / 2.0, r.cy() + 1.0, 11.0);
            rounded_rect(cr, x, y, w, h, 5.0);
            cr.set_source_rgba(0.02, 0.05, 0.10, 0.75);
            let _ = cr.fill_preserve();
            draw::set_source(cr, MENU_BLUE, 0.9);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
            draw_text(cr, label, r.cx(), y + 1.0, 8.5, Align::Center, font, CLOCK_WHITE, 1.0);
        }
    }

    // Pager: the current desktop on the orange band with orange text, the others in the menu's blue.
    let current = desktops.current_index();
    for (i, r) in l.desktops.iter().enumerate() {
        let selected = Some(i) == current;
        if selected {
            draw_highlight(cr, *r);
        }
        // Each cell's thin outline, as Plasma's pager draws it (in the login menu's blue); the highlighted cell keeps the
        // highlight's own orange edge instead.
        if !selected {
        draw::set_source(cr, MENU_BLUE, 0.7);
        cr.set_line_width(1.0);
        cr.rectangle(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0);
        let _ = cr.stroke();
        }
        // light text on the highlight, as in Kvantum's menus ([MenuItem] text.focus.color)
        let color = if selected { THEME_INK } else { MENU_BLUE };
        draw_text(cr, &(i + 1).to_string(), r.cx(), r.y + (r.h - 11.0) / 2.0, 11.0, Align::Center, font, color, 1.0);
    }

    // The clock's frame, Plasma's shape (top corners cut, open at the screen edge) in the login menu's blue.
    draw_clock_frame(cr, l.clock);

    // Clock: white time over the blue-grey date, like the login screen's clock.
    if let Ok(now) = glib::DateTime::now_local() {
        // 12 or 24 hours from System Settings > Region & Language (kde_settings::locale_uses_24h).
        let time_format = if use_24h { "%H:%M" } else { "%l:%M %p" };
        let time = now.format(time_format).map(|s| s.trim().to_string()).unwrap_or_default();
        let date = now.format("%d/%m/%y").map(|s| s.to_string()).unwrap_or_default();
        // Plasma's clock text is centred 5 px right of its frame's centre (measured).
        let cx = l.clock.cx() + 5.0;
        draw_text(cr, &time, cx, 7.0, 17.5, Align::Center, font, CLOCK_WHITE, 1.0);
        draw_text(cr, &date, cx, 25.0, 14.0, Align::Center, font, DATE_BLUE_GREY, 1.0);
    }
}

/// The login screen's glass floor (GlassFloor.qml) flattened to a strip: dark navy, a blue glow growing toward the
/// bottom, and the metallic rim along the top edge, brightest in the middle.
fn draw_glass_floor(cr: &Context, w: f64, h: f64) {
    cr.rectangle(0.0, 0.0, w, h);
    cr.set_source_rgba(2.0 / 255.0, 8.0 / 255.0, 28.0 / 255.0, 0.78);
    let _ = cr.fill();

    let glow = LinearGradient::new(0.0, 0.0, 0.0, h);
    glow.add_color_stop_rgba(0.0, 80.0 / 255.0, 140.0 / 255.0, 225.0 / 255.0, 0.10);
    glow.add_color_stop_rgba(0.55, 70.0 / 255.0, 145.0 / 255.0, 235.0 / 255.0, 0.26);
    glow.add_color_stop_rgba(1.0, 60.0 / 255.0, 150.0 / 255.0, 255.0 / 255.0, 0.42);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.set_source(&glow);
    let _ = cr.fill();

    let rim = LinearGradient::new(0.0, 0.0, w, 0.0);
    rim.add_color_stop_rgba(0.0, 150.0 / 255.0, 185.0 / 255.0, 230.0 / 255.0, 0.20);
    rim.add_color_stop_rgba(0.5, 190.0 / 255.0, 215.0 / 255.0, 245.0 / 255.0, 0.55);
    rim.add_color_stop_rgba(1.0, 150.0 / 255.0, 185.0 / 255.0, 230.0 / 255.0, 0.25);
    cr.set_line_width(2.0);
    cr.move_to(0.0, 1.0);
    cr.line_to(w, 1.0);
    let _ = cr.set_source(&rim);
    let _ = cr.stroke();
}

// The right-click menu, in the login screen's style: dark glass with the metallic rim, rows in the menu's blue, the
// hovered row in orange on the highlight band.
const MENU_ROW: f64 = 26.0;
/// Kvantum's [Menu] frame is 14 px on every side; the rows sit inside it (less the cut, which only touches corners).
const MENU_PAD: f64 = 8.0;
/// The size of the cut corners (Kvantum's tooltip corner pieces, 14 px).
const MENU_CUT: f64 = 14.0;
/// Points to logical pixels (Qt's 96-dpi convention: 1 pt = 4/3 px).
fn pt_px(pt: f64) -> f64 {
    pt * 4.0 / 3.0
}

fn menu_size(entries: &[(&'static str, MenuAction)], font: &str, pt: f64) -> (f64, f64) {
    let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 1, 1).expect("1x1 surface");
    let cr = Context::new(&surface).expect("context");
    let text_w = entries.iter().map(|(label, _)| draw::measure_text_width(&cr, label, font, pt_px(pt))).fold(0.0, f64::max);
    ((text_w + 2.0 * MENU_PAD + 24.0).ceil(), (entries.len() as f64 * MENU_ROW + 2.0 * MENU_PAD).ceil())
}

fn draw_menu(cr: &Context, w: f64, h: f64, entries: &[(&'static str, MenuAction)], hovered: Option<usize>, bar: &PanelBar) {
    let (font, size) = (bar.font(), pt_px(bar.settings.borrow().font_pt));
    // The shape of the theme's Qt menus (active Kvantum theme MassEffectCitadel-KvFlat: [Menu] draws its "tooltip"
    // frame): top-left and bottom-right corners cut by a 14-px diagonal with nothing beyond it, and a 1-px #1F5C7C
    // border. Filled with the login screen's glass instead of Kvantum's navy, as you asked.
    let cut = MENU_CUT;
    let path = |cr: &Context| {
        cr.new_path();
        cr.move_to(cut, 0.5);
        cr.line_to(w - 0.5, 0.5);
        cr.line_to(w - 0.5, h - cut);
        cr.line_to(w - cut, h - 0.5);
        cr.line_to(0.5, h - 0.5);
        cr.line_to(0.5, cut);
        cr.close_path();
    };
    path(cr);
    cr.set_source_rgba(2.0 / 255.0, 8.0 / 255.0, 28.0 / 255.0, 0.92);
    let _ = cr.fill();
    let glow = LinearGradient::new(0.0, 0.0, 0.0, h);
    glow.add_color_stop_rgba(0.0, 80.0 / 255.0, 140.0 / 255.0, 225.0 / 255.0, 0.10);
    glow.add_color_stop_rgba(1.0, 60.0 / 255.0, 150.0 / 255.0, 255.0 / 255.0, 0.30);
    path(cr);
    let _ = cr.set_source(&glow);
    let _ = cr.fill();
    path(cr);
    cr.set_source_rgb(0x1F as f64 / 255.0, 0x5C as f64 / 255.0, 0x7C as f64 / 255.0);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
    for (i, (label, _)) in entries.iter().enumerate() {
        let row = Rect { x: 6.0, y: MENU_PAD + i as f64 * MENU_ROW, w: w - 12.0, h: MENU_ROW };
        let selected = hovered == Some(i);
        if selected {
            draw_highlight(cr, row);
        }
        // light text on the highlight, as in Kvantum's menus ([MenuItem] text.focus.color)
        let color = if selected { THEME_INK } else { MENU_BLUE };
        draw_text(cr, label, MENU_PAD + 10.0, row.y + (MENU_ROW - size) / 2.0, size, Align::Left, &font, color, 1.0);
    }
}

fn menu_row_at(y: f64, count: usize) -> Option<usize> {
    let i = ((y - MENU_PAD) / MENU_ROW).floor();
    (i >= 0.0 && (i as usize) < count).then_some(i as usize)
}

// Plasma's default tooltip (libplasma 6.8 DefaultToolTip.qml) at the user's font (kdeglobals: Slider 10 pt):
// largeSpacing 8 around, a 32-px (iconSizes.medium) icon, gridUnit (~18) between icon and text, text at most
// 20 gridUnits wide; the main line a level-3 heading (1.15 x 10 pt, normal weight), the lines below at 0.75 opacity.
const TIP_PAD: f64 = 8.0;
const TIP_ICON: f64 = 32.0;
const TIP_GAP: f64 = 18.0;
const TIP_TEXT_MAX: f64 = 360.0;
const TIP_HEADING_LINE: f64 = 21.0;
const TIP_BODY_LINE: f64 = 18.0;
/// Kirigami.Units.toolTipDelay, at normal animation speed.
const TIP_DELAY_MS: f64 = 700.0;

/// What a tooltip shows: icon name, main line, lines below (already wrapped), and its size.
#[derive(Clone, Debug, Default)]
struct Tip {
    icon: String,
    font: String,
    heading_px: f64,
    body_px: f64,
    main: String,
    lines: Vec<String>,
    w: f64,
    h: f64,
}

/// Wraps `text` (paragraphs separated by newlines) into lines no wider than `max` at `size` px.
fn wrap_lines(cr: &Context, text: &str, font: &str, size: f64, max: f64) -> Vec<String> {
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && draw::measure_text_width(cr, &candidate, font, size) > max {
                out.push(std::mem::take(&mut line));
                line = word.to_string();
            } else {
                line = candidate;
            }
        }
        if !line.is_empty() {
            out.push(line);
        }
    }
    out
}

/// `font` / `pt`: KDE's UI font; the heading is a level-3 Kirigami heading (1.15 x the font's size).
fn build_tip(icon: &str, main: &str, sub: &str, font: &str, pt: f64) -> Tip {
    let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 1, 1).expect("1x1 surface");
    let cr = Context::new(&surface).expect("context");
    let (heading_px, body_px) = (pt_px(pt * 1.15), pt_px(pt));
    let lines = wrap_lines(&cr, sub, font, body_px, TIP_TEXT_MAX);
    let text_w = lines
        .iter()
        .map(|l| draw::measure_text_width(&cr, l, font, body_px))
        .fold(draw::measure_text_width(&cr, main, font, heading_px), f64::max)
        .min(TIP_TEXT_MAX);
    let text_h = TIP_HEADING_LINE + lines.len() as f64 * TIP_BODY_LINE;
    Tip {
        icon: icon.to_string(),
        font: font.to_string(),
        heading_px,
        body_px,
        main: main.to_string(),
        lines,
        w: (TIP_PAD * 2.0 + TIP_ICON + TIP_GAP + text_w).ceil(),
        h: (TIP_PAD * 2.0 + text_h.max(TIP_ICON)).ceil(),
    }
}

/// Plasma's tooltip frame in the user's Plasma style (theme/gen_plasma_style.py, widgets/tooltip): all four corners cut
/// (chamfer 8, a visible cut of ~6.5), the taskbar's blue gradient at 90 %, a 2-px border at 85 %.
fn draw_tip(cr: &Context, tip: &Tip, icon: Option<&Pixbuf>, scale: f64) {
    let (w, h, cut) = (tip.w, tip.h, 6.5);
    let (x0, y0, x1, y1) = (1.0, 1.0, w - 1.0, h - 1.0);
    cr.new_path();
    cr.move_to(x0 + cut, y0);
    cr.line_to(x1 - cut, y0);
    cr.line_to(x1, y0 + cut);
    cr.line_to(x1, y1 - cut);
    cr.line_to(x1 - cut, y1);
    cr.line_to(x0 + cut, y1);
    cr.line_to(x0, y1 - cut);
    cr.line_to(x0, y0 + cut);
    cr.close_path();
    let fill = LinearGradient::new(0.0, 0.0, 0.0, h);
    fill.add_color_stop_rgba(0.0, 4.0 / 255.0, 38.0 / 255.0, 89.0 / 255.0, 0.9);
    fill.add_color_stop_rgba(1.0, 4.0 / 255.0, 67.0 / 255.0, 137.0 / 255.0, 0.9);
    let _ = cr.set_source(&fill);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(56.0 / 255.0, 140.0 / 255.0, 182.0 / 255.0, 0.85);
    cr.set_line_width(2.0);
    let _ = cr.stroke();

    let text_h = TIP_HEADING_LINE + tip.lines.len() as f64 * TIP_BODY_LINE;
    let content_h = text_h.max(TIP_ICON);
    if let Some(pixbuf) = icon {
        let r = Rect { x: TIP_PAD, y: TIP_PAD + (content_h - TIP_ICON) / 2.0, w: TIP_ICON, h: TIP_ICON };
        blit(cr, pixbuf, r, 1.0, scale);
    }
    let x = TIP_PAD + TIP_ICON + TIP_GAP;
    let mut y = TIP_PAD + (content_h - text_h) / 2.0;
    draw_text(cr, &tip.main, x, y + 2.0, tip.heading_px, Align::Left, &tip.font, THEME_INK, 1.0);
    y += TIP_HEADING_LINE;
    for line in &tip.lines {
        draw_text(cr, line, x, y + 2.0, tip.body_px, Align::Left, &tip.font, THEME_INK, 0.75);
        y += TIP_BODY_LINE;
    }
}

/// The clock's frame: measured on Plasma's panel (x width-158.5 to width-53.5, top corners cut by 5), a 2-px line in
/// the login menu's blue over a faint dark fill, open along the bottom screen edge.
fn draw_clock_frame(cr: &Context, r: Rect) {
    let (x0, x1, top, bottom, cut) = (r.x - 2.25, r.x + r.w + 0.75, 1.5, HEIGHT as f64 + 1.0, 5.0);
    cr.new_path();
    cr.move_to(x0, bottom);
    cr.line_to(x0, top + cut);
    cr.line_to(x0 + cut, top);
    cr.line_to(x1 - cut, top);
    cr.line_to(x1, top + cut);
    cr.line_to(x1, bottom);
    cr.set_source_rgba(0.02, 0.06, 0.14, 0.35);
    let _ = cr.fill_preserve();
    draw::set_source(cr, MENU_BLUE, 0.9);
    cr.set_line_width(2.0);
    let _ = cr.stroke();
}

fn rounded_rect(cr: &Context, x: f64, y: f64, w: f64, h: f64, radius: f64) {
    let r = radius.min(w / 2.0).min(h / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -std::f64::consts::FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
    cr.arc(x + r, y + r, r, std::f64::consts::PI, 3.0 * std::f64::consts::FRAC_PI_2);
    cr.close_path();
}

/// Draws `pixbuf` into `r` at full output resolution: resampled to `r` x `scale` device pixels (cached) and marked
/// with that scale, so when GTK replays this frame at the output's scale the image keeps all its pixels. (The HUD's
/// `draw_scaled_pixbuf` asks cairo for the scale, which is 1 inside a GTK4 draw function, so its images come out at
/// half resolution on a scale-2 screen.)
fn blit(cr: &Context, pixbuf: &Pixbuf, r: Rect, alpha: f64, scale: f64) {
    let (pw, ph) = ((r.w * scale).round().max(1.0) as i32, (r.h * scale).round().max(1.0) as i32);
    let Some(surface) = draw::scaled_surface(pixbuf, pw, ph) else { return };
    surface.set_device_scale(scale, scale);
    let _ = cr.save();
    let _ = cr.set_source_surface(&surface, r.x, r.y);
    let _ = cr.paint_with_alpha(alpha);
    let _ = cr.restore();
}

/// Draws `pixbuf`'s shape (its alpha) centred in `r`, filled with `color`: how symbolic icons get recoloured.
fn draw_tinted(cr: &Context, pixbuf: &Pixbuf, r: Rect, size: f64, color: Rgb, scale: f64) {
    let px = (size * scale).round() as i32;
    let Some(surface) = draw::scaled_surface(pixbuf, px, px) else {
        return;
    };
    surface.set_device_scale(scale, scale);
    draw::set_source(cr, color, 1.0);
    let _ = cr.mask_surface(&surface, r.cx() - size / 2.0, r.cy() - size / 2.0);
}

/// The highlight of the theme's Qt menus, copied from the active Kvantum theme (MassEffectCitadel-KvFlat, [MenuItem]
/// draws the "button" element; a highlighted item is its toggled state): a vertical gradient #744A2C -> #533D32, a
/// 1-px #FF9241 border with slightly rounded corners, opaque. Colours checked against a screenshot of a Kvantum menu.
fn draw_highlight(cr: &Context, r: Rect) {
    let (x, y, w, h) = (r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0);
    rounded_rect(cr, x, y, w, h, 2.0);
    let fill = LinearGradient::new(0.0, r.y, 0.0, r.y + r.h);
    fill.add_color_stop_rgb(0.0, 0x74 as f64 / 255.0, 0x4A as f64 / 255.0, 0x2C as f64 / 255.0);
    fill.add_color_stop_rgb(1.0, 0x53 as f64 / 255.0, 0x3D as f64 / 255.0, 0x32 as f64 / 255.0);
    let _ = cr.set_source(&fill);
    let _ = cr.fill_preserve();
    draw::set_source(cr, MENU_ORANGE, 1.0);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_matches_the_plasma_panel() {
        let l = layout(1280.0, 6, 2, 6);
        assert_eq!(l.desktops.len(), 6);
        assert_eq!((l.desktops[0].x, l.desktops[3].x), (89.0, 89.0), "1 above 4 in the first column");
        assert_eq!((l.desktops[0].y, l.desktops[3].y), (4.0, 20.0), "4 5 6 on the second row");
        assert_eq!((l.desktops[1].x, l.desktops[1].y), (114.0, 4.0), "2 right of 1 on the first row");
        // centres measured on the Plasma panel (scratch/align.py, halved): launcher 23.75, pin 183.75, title button
        // 237.75, expander arrow 1108.5, bell 1250.75 (all within a quarter pixel here)
        assert_eq!(l.launcher.cx(), 24.0);
        assert_eq!(l.pin.cx(), 183.25);
        assert_eq!(l.title_button.cx(), 238.0);
        assert_eq!(l.tray.last().unwrap().cx(), 1108.75);
        assert_eq!(l.bell.cx(), 1251.0);
        assert!(l.tray.last().unwrap().x + TRAY_STEP <= l.clock.x + 3.0, "tray icons stop at the clock frame (Plasma's arrow slot reaches 3 px into it)");
        assert!(l.tray.windows(2).all(|p| p[0].x < p[1].x), "tray left to right");
        assert_eq!(hit_at(&l, 90.0, 6.0), Some(Hit::Desktop(0)));
        assert_eq!(hit_at(&l, 90.0, 30.0), Some(Hit::Desktop(3)), "below 1 is 4");
        assert_eq!(hit_at(&l, 70.0, 20.0), None, "the activity pager's column is left free");
        assert_eq!(hit_at(&l, 1250.0, 20.0), Some(Hit::Bell));
        assert_eq!(hit_at(&l, 640.0, 20.0), None, "the empty middle");
    }

    #[test]
    fn the_battery_tooltip_says_what_plasma_says() {
        let on_battery = BatteryInfo {
            present: true,
            percent: 82.0,
            state: UPOWER_DISCHARGING,
            time_to_empty: 2 * 3600 + 5 * 60 + 40,
            profile: Some("balanced".into()),
            ..Default::default()
        };
        assert_eq!(
            battery_tooltip_text(&on_battery),
            (
                "Battery at 82%".to_string(),
                "2:05 remaining\nMiddle-click to disable automatic sleep and screen locking\nSystem is in Balanced Power mode; scroll to change".to_string()
            )
        );
        let charging = BatteryInfo { plugged_in: true, state: UPOWER_CHARGING, time_to_full: 45 * 60, ..on_battery.clone() };
        let (main, sub) = battery_tooltip_text(&charging);
        assert_eq!(main, "Battery at 82%, Charging");
        assert!(sub.starts_with("0:45 until fully charged\n"));
        let full = BatteryInfo { plugged_in: true, state: UPOWER_FULLY_CHARGED, percent: 100.0, ..on_battery.clone() };
        assert_eq!(battery_tooltip_text(&full).0, "Fully Charged");
        assert!(!battery_tooltip_text(&full).1.contains("remaining"), "no time when full");
        let stuck = BatteryInfo { plugged_in: true, state: UPOWER_PENDING_CHARGE, time_to_empty: 0, ..on_battery.clone() };
        assert_eq!(battery_tooltip_text(&stuck).0, "Battery at 82%, not Charging");
        assert!(battery_tooltip_text(&stuck).1.starts_with("Not charging\n"));
        let weak_charger = BatteryInfo { plugged_in: true, state: UPOWER_DISCHARGING, ..on_battery.clone() };
        assert_eq!(battery_tooltip_text(&weak_charger).0, "Battery at 82%, plugged in but still discharging");
        assert!(battery_tooltip_text(&weak_charger).1.starts_with("The power supply is not powerful enough"));
        let held = BatteryInfo { profile: Some("performance".into()), profile_holds: 2, ..on_battery };
        assert!(battery_tooltip_text(&held).1.ends_with("2 applications have requested activating Performance mode"));
    }

    /// Renders a sample battery tooltip at scale 2 (no icon: the icon theme needs a display) to
    /// scratch/tooltip-preview.png.   cargo test --release tooltip_preview -- --ignored
    #[test]
    #[ignore]
    fn tooltip_preview() {
        let info = BatteryInfo {
            present: true,
            percent: 82.0,
            state: UPOWER_DISCHARGING,
            time_to_empty: 3 * 3600 + 12 * 60,
            profile: Some("balanced".into()),
            ..Default::default()
        };
        let (main, sub) = battery_tooltip_text(&info);
        let tip = build_tip("battery-080-symbolic", &main, &sub, "Slider", 10.0);
        let surface =
            gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, (tip.w * 2.0) as i32, (tip.h * 2.0) as i32).unwrap();
        surface.set_device_scale(2.0, 2.0);
        {
            let cr = Context::new(&surface).unwrap();
            cr.set_source_rgb(0.03, 0.04, 0.10); // a dark backdrop, so the 90 % fill reads as on screen
            let _ = cr.paint();
            draw_tip(&cr, &tip, None, 2.0);
        }
        let (w, h) = ((tip.w * 2.0) as i32, (tip.h * 2.0) as i32);
        let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, w, h).expect("surface to pixbuf");
        pixbuf.savev(concat!(env!("CARGO_MANIFEST_DIR"), "/scratch/tooltip-preview.png"), "png", &[]).unwrap();
    }

    #[test]
    fn right_click_menus_point_at_the_same_settings_pages_as_plasma() {
        let settings = |hit, icon| -> Vec<&'static str> {
            menu_for(hit, icon)
                .into_iter()
                .filter_map(|(_, a)| if let MenuAction::Settings(m) = a { Some(m) } else { None })
                .collect()
        };
        assert_eq!(settings(Hit::Desktop(2), None), vec!["kcm_kwin_virtualdesktops"]);
        assert_eq!(menu_for(Hit::Desktop(0), None)[0].1, MenuAction::AddDesktop);
        assert_eq!(settings(Hit::Tray(0), Some("audio-volume-muted-symbolic")), vec!["kcm_pulseaudio"]);
        assert_eq!(settings(Hit::Tray(1), Some("network-bluetooth-symbolic")), vec!["kcm_bluetooth"]);
        assert_eq!(settings(Hit::Tray(2), Some("brightness-high-symbolic")), vec!["kcm_nightlight", "kcm_kscreen"]);
        assert_eq!(settings(Hit::Tray(3), Some("network-wired-activated-symbolic")), vec!["kcm_networkmanagement"]);
        assert_eq!(settings(Hit::Tray(4), Some("battery-080-symbolic")), vec!["kcm_powerdevilprofilesconfig"]);
        assert!(menu_for(Hit::Tray(5), Some("arrow-up")).is_empty(), "the expander has no menu");
        assert_eq!(settings(Hit::Clock, None), vec!["kcm_clock", "kcm_regionandlang"]);
        assert_eq!(settings(Hit::Bell, None), vec!["kcm_notifications"]);
        assert_eq!((menu_row_at(MENU_PAD + 1.0, 3), menu_row_at(MENU_PAD + 2.5 * MENU_ROW, 3), menu_row_at(0.0, 3)), (Some(0), Some(2), None));
    }

    #[test]
    fn a_single_row_pager_puts_desktops_side_by_side() {
        let l = layout(1280.0, 3, 1, 0);
        assert!(l.desktops.iter().all(|r| r.y == 4.0));
        assert_eq!(l.desktops[2].x, 89.0 + 2.0 * 25.0);
    }
}
