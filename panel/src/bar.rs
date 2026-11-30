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

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use gtk::cairo::Context;
use gtk::prelude::*;
use gtk::{gdk, gio, glib, Application, ApplicationWindow, DrawingArea};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use normandy_common::draw::{self, draw_text, Align};
use normandy_common::kde_settings::{self, KdeSettings};
use normandy_common::menu_client;
use normandy_common::theme::{self, Palette};
use normandy_common::tray::host::{Host, Orientation};
use normandy_common::tray::{applets, dbusmenu, ItemAddress, TrayItem};

use crate::defs::PanelDef;
use crate::hide::PanelVisibility;
use crate::icons::IconCache;
use crate::layout::Slot;
use crate::menus::{self, Action, Applet};
use crate::overflow::Overflow;
use crate::state::PinState;
use crate::tasks_widget::Tasks;
use crate::titlebar::TitleBar;
use crate::tray_widget::{self, Kind, Place, PlasmaLists};
use crate::paint::{
    blit, build_tip, draw_clock_frame, draw_clock_text, draw_glass_floor, draw_highlight, draw_idle_cell, draw_pill,
    draw_tinted, draw_tip, Look, Tip, TIP_DELAY_MS, TIP_ICON,
};

/// Logical height, the same as Plasma's bottom panel (`thickness=40` in plasmashellrc).
pub const HEIGHT: i32 = 40;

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
    pub(crate) fn cx(&self) -> f64 {
        self.x + self.w / 2.0
    }
    pub(crate) fn cy(&self) -> f64 {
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
    /// The room for the task strip: between the title button and the tray's separator (Plasma: a spacer, the task manager, a
    /// spacer, so the strip is centred in it, see `tasks_slot`).
    pub tasks: Rect,
}

/// Where the task strip lies in its `region`: `natural` px long at most, centred.
pub fn tasks_slot(region: Rect, natural: f64) -> Slot {
    let len = natural.min(region.w).max(0.0);
    Slot { index: 0, start: region.x + (region.w - len) / 2.0, len }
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
    // 8 px of air on each side of the strip, as the panel's margins
    let tasks_x = title_button.x + title_button.w + 8.0;
    let tasks = Rect { x: tasks_x, y: 0.0, w: (tray_start - 16.75 - 8.0 - tasks_x).max(0.0), h };
    Layout {
        launcher: Rect { x: 10.0, y: 6.0, w: 28.0, h: 28.0 },
        separators: vec![49.25, pin.x + 38.25, tray_start - 16.75],
        desktops,
        pin,
        title_button,
        tray,
        clock,
        bell,
        tasks,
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
    /// The task strip's room (which cell is `Tasks::cell_at`'s business).
    Tasks,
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
    if l.tasks.contains(x, y) {
        return Some(Hit::Tasks);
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

/// The notification service's public D-Bus interface (notify/dbus/io.github.terminus_star.NormandyNotify.xml). The bar talks to
/// it over the bus only, so any program that serves that interface under this name works here.
const NOTIFY_NAME: &str = "io.github.terminus_star.NormandyNotify";
const NOTIFY_PATH: &str = "/io/github/terminus_star/NormandyNotify";
const NOTIFY_IFACE: &str = "io.github.terminus_star.NormandyNotify";
/// Klipper's name (whoever is the clipboard manager owns it) and the menu service's: the same owner means `normandy-menu --clipboard`.
const KLIPPER_NAME: &str = "org.kde.klipper";
const MENU_NAME: &str = "io.github.terminus_star.NormandyMenu";

/// What the bell shows while the notification service runs: its `UnreadCount`, `ExpiredCount`, (S5) `Dnd` and (S6)
/// `JobCount` / `JobPercent` properties.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NotifyState {
    pub unread: u32,
    pub expired: u32,
    pub dnd: bool,
    /// S6: running file copies and similar, and their average percentage (0 .. 100).
    pub jobs: u32,
    pub job_percent: u32,
}

/// The text of the bell's pill: the unread count, "99+" above 99 (KDE caps its bell at 99), none at 0 or without the
/// service (`None`: the bell then looks as it always did). None in do-not-disturb too: Plasma's bell then shows only
/// its DND icon (CompactRepresentation.qml: the "do not disturb" state comes before the "unread" one). S6: while jobs
/// run, their count (Plasma's "active process" state comes before both).
pub fn bell_badge(state: Option<NotifyState>) -> Option<String> {
    match state {
        Some(s) if s.jobs > 0 => Some(s.jobs.to_string()),
        Some(s) if s.dnd => None,
        Some(s) if s.unread > 99 => Some("99+".to_string()),
        Some(s) if s.unread > 0 => Some(s.unread.to_string()),
        _ => None,
    }
}

/// S6: the bell's progress ring while jobs run (Plasma draws a pie chart of `jobsPercentage` around the bell,
/// CompactRepresentation.qml): the part done, 0 .. 1; None without running jobs.
pub fn bell_ring(state: Option<NotifyState>) -> Option<f64> {
    state.filter(|s| s.jobs > 0).map(|s| s.job_percent.min(100) as f64 / 100.0)
}

/// The bell's icon: Plasma's `notifications-disabled-symbolic` (its CompactRepresentation's `dndIcon`; YAMIS-Citadel
/// and Papirus have it) while do-not-disturb is on, else the plain bell.
pub fn bell_icon(state: Option<NotifyState>) -> &'static str {
    if state.is_some_and(|s| s.dnd) {
        "notifications-disabled-symbolic"
    } else {
        "notification-inactive-symbolic"
    }
}

/// An xdg-activation token for the bell's click, from GDK's app launch context (on Wayland it asks KWin, with the
/// serial of the last press); "" when there is none. The history panel uses it to get the keyboard focus
/// (`ToggleHistoryWithToken`). Asked on the press, while KWin still sees the button down.
pub(crate) fn click_token(area: &DrawingArea) -> String {
    area.display().app_launch_context().startup_notify_id(None::<&gio::AppInfo>, &[]).map(|s| s.to_string()).unwrap_or_default()
}

/// State shared by every monitor's bar.
pub struct PanelBar {
    pub visible: Cell<bool>,
    /// Outputs (connector names) that have an application window on the current desktop, from the KWin script's
    /// report. None until the first report: the bar then stays opaque.
    busy_outputs: RefCell<Option<HashSet<String>>>,
    /// Outputs where another panel with its own clock lies on the main bar's edge (424 over 359): the bar draws no clock there.
    clock_covered: RefCell<HashSet<String>>,
    desktops: RefCell<Desktops>,
    /// KDE's icon theme in the bar's own theme object, and the icons drawn from it (icons.rs). Shared with the other panels'
    /// widgets (widgets.rs), as are `settings` and `palette`.
    pub(crate) icons: IconCache,
    /// KDE's System Settings choices the bar follows (kde_settings.rs), re-read when their files change.
    pub(crate) settings: RefCell<KdeSettings>,
    /// The shared palette (common/src/theme.rs): the defaults, or theme.conf's colours. Read once at start.
    pub(crate) palette: Palette,
    _settings_monitors: RefCell<Vec<gio::FileMonitor>>,
    pub(crate) connection: Option<gio::DBusConnection>,
    /// The system bus (UPower, power-profiles-daemon), for the battery tooltip and applet actions.
    pub(crate) system: Option<gio::DBusConnection>,
    /// C7: inhibition cookies (Night Light, sleep/screen-lock) and Airplane Mode's saved radio states.
    pub(crate) applet_state: Rc<crate::applet_actions::AppletState>,
    on_change: Box<dyn Fn()>,
    _subs: RefCell<Vec<gio::SignalSubscription>>,
    /// The notification service's counts; None while its name is not on the bus.
    notify: Cell<Option<NotifyState>>,
    /// Its PropertiesChanged subscription, while it is there.
    notify_subs: RefCell<Vec<gio::SignalSubscription>>,
    /// Ends the watch on its name (gio's watcher id kept inside a closure, as notify/src/server.rs does).
    notify_unwatch: RefCell<Option<Box<dyn FnOnce()>>>,
    /// C3: the StatusNotifierItem host (None without a session bus); its events redraw the bars.
    tray: RefCell<Option<Host>>,
    /// Plasma's own tray settings for this panel (read-only; the defaults of `tray_widget::default_place`).
    plasma_lists: PlasmaLists,
    /// The owner's per-entry choices (`[Tray]` in panel-state.conf), re-read when a choice is saved.
    tray_places: RefCell<BTreeMap<String, String>>,
    /// True while normandy-menu is the clipboard manager (it owns `org.kde.klipper`, `--clipboard`): only then the tray has the
    /// clipboard entry, whose popup the menu's applet host opens. Kept up to date by `watch_clipboard`.
    clipboard_here: Cell<bool>,
    clipboard_unwatch: RefCell<Vec<Box<dyn FnOnce()>>>,
}

impl Drop for PanelBar {
    fn drop(&mut self) {
        crate::applet_actions::release_inhibitions(self);
        if let Some(unwatch) = self.notify_unwatch.borrow_mut().take() {
            unwatch();
        }
        for unwatch in self.clipboard_unwatch.borrow_mut().drain(..) {
            unwatch();
        }
    }
}

impl PanelBar {
    pub fn new(on_change: impl Fn() + 'static) -> Rc<Self> {
        let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok();
        let settings = kde_settings::load();
        // The theme's name is never read back from the theme object, only compared in `apply_settings` (icons.rs).
        let icons = IconCache::new(&settings.icon_theme);
        let bar = Rc::new(Self {
            visible: Cell::new(false),
            busy_outputs: RefCell::new(None),
            clock_covered: RefCell::new(HashSet::new()),
            desktops: RefCell::new(Desktops::default()),
            icons,
            settings: RefCell::new(settings),
            palette: theme::load("normandy-panel"),
            _settings_monitors: RefCell::new(Vec::new()),
            connection,
            system: gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).ok(),
            applet_state: Rc::new(crate::applet_actions::AppletState::default()),
            on_change: Box::new(on_change),
            _subs: RefCell::new(Vec::new()),
            notify: Cell::new(None),
            notify_subs: RefCell::new(Vec::new()),
            notify_unwatch: RefCell::new(None),
            tray: RefCell::new(None),
            plasma_lists: tray_widget::load_plasma_lists(&glib::user_config_dir().join("plasma-org.kde.plasma.desktop-appletsrc"), TRAY_CONTAINMENT)
                .unwrap_or_else(PlasmaLists::fallback),
            tray_places: RefCell::new(crate::state::load_tray(&crate::hide::state_path())),
            clipboard_here: Cell::new(false),
            clipboard_unwatch: RefCell::new(Vec::new()),
        });
        bar.watch_tray();
        bar.watch_clipboard();
        bar.watch_desktops();
        bar.watch_notify();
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
            self.icons.set_theme(&new.icon_theme);
        }
        *self.settings.borrow_mut() = new;
    }

    pub(crate) fn font(&self) -> String {
        self.settings.borrow().font_family.clone()
    }

    /// The virtual desktops' ids in KWin's order (the task menu's "Move to Desktop").
    pub(crate) fn desktop_ids(&self) -> Vec<String> {
        self.desktops.borrow().ids.clone()
    }

    /// What the bar's clock shows (see `draw`): hours and minutes, 12 or 24 h from KDE's locale, and the date.
    pub fn clock_face(&self) -> normandy_common::clock::ClockFace {
        normandy_common::clock::ClockFace {
            shows_seconds: false,
            use_24h: self.settings.borrow().use_24h,
            date_format: "%d/%m/%y".into(),
        }
    }

    /// Which outputs have an application window on the current desktop (from the KWin report, kwin_report.rs).
    pub fn set_busy_outputs(&self, outputs: HashSet<String>) {
        *self.busy_outputs.borrow_mut() = Some(outputs);
        (self.on_change)();
    }

    /// Which outputs' main bars leave their clock out (`clock_covered_outputs`); redraws only when that changes.
    pub(crate) fn set_clock_covered(&self, outputs: HashSet<String>) {
        if *self.clock_covered.borrow() != outputs {
            *self.clock_covered.borrow_mut() = outputs;
            (self.on_change)();
        }
    }

    fn clock_covered_on(&self, connector: Option<&str>) -> bool {
        connector.is_some_and(|c| self.clock_covered.borrow().contains(c))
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

    /// What a chosen right-click menu entry does (the entries are in menus.rs).
    fn run_menu_action(&self, action: Action) {
        match action {
            // Started detached; menus::spawn reaps it when the settings window is closed.
            Action::Settings(module) => menus::spawn(&["kcmshell6", &module]),
            Action::InfoCenter(module) => menus::spawn(&["kinfocenter", &module]),
            Action::AddDesktop => {
                let count = self.desktops.borrow().ids.len() as u32;
                self.call_vdm("createDesktop", (count, format!("Desktop {}", count + 1)).to_variant());
            }
            Action::RemoveDesktop => {
                // Plasma's pager removes the last desktop.
                if let Some(id) = self.desktops.borrow().ids.last().cloned() {
                    if self.desktops.borrow().ids.len() > 1 {
                        self.call_vdm("removeDesktop", (id,).to_variant());
                    }
                }
            }
            Action::MuteAll { sources, mute } => menus::mute_all(sources, mute),
            Action::Wifi(on) => {
                if let Some(sys) = self.system.as_ref() {
                    menus::set_network_radio(sys, "WirelessEnabled", on);
                }
            }
            Action::Wwan(on) => {
                if let Some(sys) = self.system.as_ref() {
                    menus::set_network_radio(sys, "WwanEnabled", on);
                }
            }
            Action::LoginPage => {
                if let Some(sys) = self.system.as_ref() {
                    menus::open_login_page(sys);
                }
            }
            Action::Bluetooth(on) => {
                if let Some(sys) = self.system.as_ref() {
                    menus::set_bluetooth(sys, on);
                }
            }
            Action::PairDevice => menus::spawn(&["bluedevil-wizard"]),
            // The menu process is a different Wayland client, so the copy has to happen here.
            Action::Copy(text) => menus::copy_text(&text),
            Action::ClearNotifications => self.call_notify("ClearAll", None),
            Action::Dnd(on) => self.set_dnd(on),
        }
    }

    /// `SetDnd(on, 0)`: on = until switched off (Plasma's middle click), off = Plasma's switch-off.
    pub(crate) fn set_dnd(&self, on: bool) {
        self.call_notify("SetDnd", Some((on, 0i64).to_variant()));
    }

    fn call_vdm(&self, method: &str, args: glib::Variant) {
        let Some(conn) = self.connection.as_ref() else { return };
        conn.call(Some(KWIN), VDM_PATH, VDM_IFACE, method, Some(&args), None, gio::DBusCallFlags::NONE, 2000, gio::Cancellable::NONE, |_| {});
    }

    /// The notification service's counts (None while it is not on the bus).
    pub fn notify_state(&self) -> Option<NotifyState> {
        self.notify.get()
    }

    /// Watches the notification service's name: when it appears, reads its counts and follows their
    /// PropertiesChanged; when it goes, the bell is plain again.
    fn watch_notify(self: &Rc<Self>) {
        let Some(conn) = self.connection.clone() else { return };
        let (appeared, vanished) = (Rc::downgrade(self), Rc::downgrade(self));
        let id = gio::bus_watch_name_on_connection(
            &conn,
            NOTIFY_NAME,
            gio::BusNameWatcherFlags::NONE,
            move |conn, _name, owner| {
                if let Some(bar) = appeared.upgrade() {
                    bar.notify_appeared(&conn, owner);
                }
            },
            move |_conn, _name| {
                let Some(bar) = vanished.upgrade() else { return };
                bar.notify_subs.borrow_mut().clear();
                if bar.notify.replace(None).is_some() {
                    (bar.on_change)();
                }
            },
        );
        *self.notify_unwatch.borrow_mut() = Some(Box::new(move || gio::bus_unwatch_name(id)));
    }

    fn notify_appeared(self: &Rc<Self>, conn: &gio::DBusConnection, owner: &str) {
        let weak = Rc::downgrade(self);
        let sub = conn.subscribe_to_signal(
            Some(owner),
            Some("org.freedesktop.DBus.Properties"),
            Some("PropertiesChanged"),
            Some(NOTIFY_PATH),
            Some(NOTIFY_IFACE),
            gio::DBusSignalFlags::NONE,
            move |s| {
                let Some(bar) = weak.upgrade() else { return };
                let changed = glib::VariantDict::new(Some(&s.parameters.child_value(1)));
                let mut state = bar.notify.get().unwrap_or_default();
                if let Some(n) = changed.lookup_value("UnreadCount", None).and_then(|v| v.get::<u32>()) {
                    state.unread = n;
                }
                if let Some(n) = changed.lookup_value("ExpiredCount", None).and_then(|v| v.get::<u32>()) {
                    state.expired = n;
                }
                if let Some(b) = changed.lookup_value("Dnd", None).and_then(|v| v.get::<bool>()) {
                    state.dnd = b;
                }
                if let Some(n) = changed.lookup_value("JobCount", None).and_then(|v| v.get::<u32>()) {
                    state.jobs = n;
                }
                if let Some(n) = changed.lookup_value("JobPercent", None).and_then(|v| v.get::<u32>()) {
                    state.job_percent = n;
                }
                bar.notify.set(Some(state));
                (bar.on_change)();
            },
        );
        *self.notify_subs.borrow_mut() = vec![sub];
        let weak = Rc::downgrade(self);
        conn.call(
            Some(owner),
            NOTIFY_PATH,
            "org.freedesktop.DBus.Properties",
            "GetAll",
            Some(&(NOTIFY_IFACE,).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            2000,
            gio::Cancellable::NONE,
            move |result| {
                let Some(bar) = weak.upgrade() else { return };
                // An older service without these properties still counts as present (counts 0).
                let props = result.ok().map(|r| glib::VariantDict::new(Some(&r.child_value(0))));
                let get = |name: &str| props.as_ref().and_then(|p| p.lookup_value(name, None)).and_then(|v| v.get::<u32>()).unwrap_or(0);
                let dnd = props.as_ref().and_then(|p| p.lookup_value("Dnd", None)).and_then(|v| v.get::<bool>()).unwrap_or(false);
                bar.notify.set(Some(NotifyState {
                    unread: get("UnreadCount"),
                    expired: get("ExpiredCount"),
                    dnd,
                    jobs: get("JobCount"),
                    job_percent: get("JobPercent"),
                }));
                (bar.on_change)();
            },
        );
    }

    /// A fire-and-forget call to the notification service (only while it is on the bus).
    fn call_notify(&self, method: &str, args: Option<glib::Variant>) {
        let (Some(conn), Some(_)) = (self.connection.as_ref(), self.notify.get()) else { return };
        conn.call(
            Some(NOTIFY_NAME),
            NOTIFY_PATH,
            NOTIFY_IFACE,
            method,
            args.as_ref(),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            3000,
            gio::Cancellable::NONE,
            |_| {},
        );
    }

    /// Left click on the bell: `ToggleHistoryWithToken(output, token)` (the history panel is the service's, S4; the
    /// click's activation token lets it take the keyboard focus, S5). A service without that method (older than S5)
    /// gets the plain `ToggleHistory(output)` instead.
    pub(crate) fn toggle_notification_history(&self, output: &str, token: &str) {
        let (Some(conn), Some(_)) = (self.connection.as_ref(), self.notify.get()) else { return };
        let (conn2, output2) = (conn.clone(), output.to_string());
        conn.call(
            Some(NOTIFY_NAME),
            NOTIFY_PATH,
            NOTIFY_IFACE,
            "ToggleHistoryWithToken",
            Some(&(output, token).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            3000,
            gio::Cancellable::NONE,
            move |reply| {
                let unknown = reply.as_ref().err().and_then(gio::DBusError::remote_error).is_some_and(|e| e == "org.freedesktop.DBus.Error.UnknownMethod");
                if unknown {
                    conn2.call(Some(NOTIFY_NAME), NOTIFY_PATH, NOTIFY_IFACE, "ToggleHistory", Some(&(output2,).to_variant()), None, gio::DBusCallFlags::NO_AUTO_START, 3000, gio::Cancellable::NONE, |_| {});
                }
            },
        );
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
}


/// Plasma's containment id of the main bar 359, whose system tray settings seed our tray's defaults (the top bar's is 473).
const TRAY_CONTAINMENT: u32 = 359;

/// What a tray slot draws.
#[derive(Clone)]
pub(crate) enum SlotIcon {
    /// A theme icon name (the built-in applets and the arrow).
    Name(String),
    /// An app's StatusNotifierItem: its own icon, drawn by `tray_widget::item_pixbuf`.
    Item(Rc<TrayItem>),
}

/// What a click on a tray slot does.
#[derive(Clone)]
pub(crate) enum SlotKind {
    /// One of Plasma's applets (its plugin id): the left click opens its popup through normandy-menu.
    Builtin(String),
    Sni(ItemAddress),
    /// The "show hidden icons" arrow (the overflow popup, C6).
    Arrow,
}

#[derive(Clone)]
pub(crate) struct TraySlot {
    pub icon: SlotIcon,
    /// The battery's percentage, in the small pill over the icon.
    pub label: Option<String>,
    pub kind: SlotKind,
}

impl TraySlot {
    /// The icon name, for the built-in applets and the arrow (the right-click menu and the tooltip look at it).
    fn name(&self) -> Option<&str> {
        match &self.icon {
            SlotIcon::Name(n) => Some(n),
            SlotIcon::Item(_) => None,
        }
    }
}

/// The tray icon of one of Plasma's applets, with the label it carries. The first five are the measured bar (Panel Colorizer's
/// order: volume, Bluetooth, brightness, networks, battery); the other three only show when the owner puts them in the bar.
fn builtin_slot(key: &str, audio: &normandy_common::audio::Audio) -> Option<TraySlot> {
    let (name, label) = match key {
        "org.kde.plasma.volume" => (
            match audio.volume() {
                Some(v) if v.muted || v.level <= 0.0 => "audio-volume-muted-symbolic",
                Some(v) if v.level < 0.34 => "audio-volume-low-symbolic",
                Some(v) if v.level < 0.67 => "audio-volume-medium-symbolic",
                Some(_) => "audio-volume-high-symbolic",
                None => "audio-volume-muted-symbolic",
            }
            .to_string(),
            None,
        ),
        "org.kde.plasma.bluetooth" => ("network-bluetooth-symbolic".to_string(), None),
        "org.kde.plasma.brightness" => ("brightness-high-symbolic".to_string(), None),
        // The plain "connected" icon Plasma shows now; following the real connection state is the network step.
        "org.kde.plasma.networkmanagement" => ("network-wired-activated-symbolic".to_string(), None),
        "org.kde.plasma.battery" => {
            let battery = read_battery_percent();
            let icon = match battery {
                Some(p) => format!("battery-{:03}-symbolic", ((p + 5) / 10 * 10).min(100)),
                None => "battery-full-symbolic".to_string(),
            };
            (icon, battery.map(|p| format!("{p}%")))
        }
        "org.kde.plasma.keyboardlayout" => ("input-keyboard-symbolic".to_string(), None),
        "org.kde.plasma.mediacontroller" => ("media-playback-start-symbolic".to_string(), None),
        "org.kde.plasma.devicenotifier" => ("drive-removable-media-symbolic".to_string(), None),
        tray_widget::CLIPBOARD => ("klipper-symbolic".to_string(), None),
        _ => return None,
    };
    Some(TraySlot { icon: SlotIcon::Name(name), label, kind: SlotKind::Builtin(key.to_string()) })
}

impl PanelBar {
    /// Starts the StatusNotifierItem host; every event (an item came, went or changed) redraws the bars. Without a session bus
    /// there is no host and the tray shows the built-in applets only.
    fn watch_tray(self: &Rc<Self>) {
        let Some(host) = Host::new() else { return };
        let weak = Rc::downgrade(self);
        host.connect(move |_| {
            if let Some(bar) = weak.upgrade() {
                (bar.on_change)();
            }
        });
        *self.tray.borrow_mut() = Some(host);
    }

    /// Follows who owns `org.kde.klipper`: `clipboard_here` is true while that is the same program as the menu service
    /// (`io.github.terminus_star.NormandyMenu`), i.e. `normandy-menu --clipboard` runs. Checked again whenever either name changes owner.
    fn watch_clipboard(self: &Rc<Self>) {
        let Some(conn) = self.connection.clone() else { return };
        for name in [KLIPPER_NAME, MENU_NAME] {
            let (weak, weak2) = (Rc::downgrade(self), Rc::downgrade(self));
            let id = gio::bus_watch_name_on_connection(
                &conn,
                name,
                gio::BusNameWatcherFlags::NONE,
                move |_c, _n, _owner| {
                    if let Some(bar) = weak.upgrade() {
                        bar.check_clipboard();
                    }
                },
                move |_c, _n| {
                    if let Some(bar) = weak2.upgrade() {
                        bar.check_clipboard();
                    }
                },
            );
            self.clipboard_unwatch.borrow_mut().push(Box::new(move || gio::bus_unwatch_name(id)));
        }
    }

    fn check_clipboard(&self) {
        let Some(conn) = self.connection.as_ref() else { return };
        let owner = |name: &str| {
            conn.call_sync(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "GetNameOwner",
                Some(&(name,).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                1000,
                gio::Cancellable::NONE,
            )
            .ok()
            .and_then(|v| v.get::<(String,)>())
            .map(|(o,)| o)
        };
        let here = matches!((owner(KLIPPER_NAME), owner(MENU_NAME)), (Some(k), Some(m)) if k == m);
        if self.clipboard_here.replace(here) != here {
            (self.on_change)();
        }
    }

    /// The tray's entries (apps and applets, every place) in order, with where each shows (tray_widget.rs). The clipboard entry is
    /// left out unless normandy-menu is the clipboard manager (`clipboard_here`).
    pub(crate) fn tray_entries(&self) -> Vec<tray_widget::Entry> {
        let items = self.tray.borrow().as_ref().map(Host::items).unwrap_or_default();
        let mut entries = tray_widget::entries(&items, Some(&self.plasma_lists), &self.tray_places.borrow());
        entries.retain(|e| e.key != tray_widget::CLIPBOARD || self.clipboard_here.get());
        entries
    }

    /// The slot of one entry: its icon, label and what a click does (None for an item that went away since the entries were read).
    fn slot_for(entry: tray_widget::Entry, items: &[(ItemAddress, Rc<TrayItem>)], audio: &normandy_common::audio::Audio) -> Option<TraySlot> {
        match entry.kind {
            Kind::Builtin => builtin_slot(&entry.key, audio),
            Kind::Sni(address) => {
                let item = items.iter().find(|(a, _)| *a == address).map(|(_, i)| Rc::clone(i))?;
                Some(TraySlot { icon: SlotIcon::Item(item), label: None, kind: SlotKind::Sni(address) })
            }
        }
    }

    /// The slots of the entries shown at `place`, in order.
    fn slots_at(&self, place: Place, audio: &normandy_common::audio::Audio) -> Vec<TraySlot> {
        let items = self.tray.borrow().as_ref().map(Host::items).unwrap_or_default();
        self.tray_entries().into_iter().filter(|e| e.place == place).filter_map(|e| Self::slot_for(e, &items, audio)).collect()
    }

    /// The slots of the bar's tray, left to right: the entries whose place is the bar, then the "show hidden icons" arrow.
    pub(crate) fn tray_slots(&self, audio: &normandy_common::audio::Audio) -> Vec<TraySlot> {
        let mut slots = self.slots_at(Place::Bar, audio);
        slots.push(TraySlot { icon: SlotIcon::Name("arrow-up".to_string()), label: None, kind: SlotKind::Arrow });
        slots
    }

    /// The slots behind the arrow (the overflow popup, C6), with the entry key each came from.
    pub(crate) fn overflow_slots(&self, audio: &normandy_common::audio::Audio) -> Vec<(String, TraySlot)> {
        let items = self.tray.borrow().as_ref().map(Host::items).unwrap_or_default();
        self.tray_entries()
            .into_iter()
            .filter(|e| e.place == Place::Popup)
            .filter_map(|e| Some((e.key.clone(), Self::slot_for(e, &items, audio)?)))
            .collect()
    }

    /// Saves where one entry shows (panel-state.conf `[Tray]`) and redraws.
    pub(crate) fn set_tray_place(&self, key: &str, place: Place) {
        if let Err(e) = crate::state::save_tray(&crate::hide::state_path(), key, place.as_str()) {
            eprintln!("normandy-panel: cannot save the tray place of {key}: {e}");
            return;
        }
        self.tray_places.borrow_mut().insert(key.to_string(), place.as_str().to_string());
        (self.on_change)();
    }

    /// A click on an SNI slot: left = Activate (the menu for an item that only has one), middle = SecondaryActivate. The point
    /// is the click on the output, as Plasma sends it. `token` is an xdg-activation token for the click (D16): handed to the item
    /// first so a window it opens may take focus; an item that does not know the method is not an error.
    pub(crate) fn tray_click(&self, address: &ItemAddress, button: u32, x: i32, y: i32, token: &str, menu: &MenuPoint) -> bool {
        let tray = self.tray.borrow();
        let Some(host) = tray.as_ref() else { return false };
        let Some(item) = host.item(address) else { return false };
        host.provide_activation_token(address, token);
        let log = |what: &'static str| move |r: Result<(), glib::Error>| {
            if let Err(e) = r {
                eprintln!("tray: {what} failed: {e}");
            }
        };
        // C4: an item with a dbusmenu gets it drawn by normandy-menu in the shell's style; one without asks the app (ContextMenu)
        let menu_wanted = button == 3 || (button == 1 && item.item_is_menu);
        if menu_wanted {
            if let Some(path) = &item.menu {
                if dbusmenu::show(&address.service, path, &menu.output, menu.x, menu.y, &item.icon_theme_path) {
                    return true;
                }
            }
            host.context_menu(address, x, y, log("ContextMenu"));
            return false;
        }
        match button {
            1 => host.activate(address, x, y, log("Activate")),
            2 => host.secondary_activate(address, x, y, log("SecondaryActivate")),
            _ => {}
        }
        false
    }

    /// The wheel over an SNI slot (`dy` > 0 scrolls down).
    pub(crate) fn tray_scroll(&self, address: &ItemAddress, dy: f64) {
        let delta = (dy * 120.0).round() as i32; // Plasma sends the wheel's 120-per-notch units
        if delta == 0 {
            return;
        }
        if let Some(host) = self.tray.borrow().as_ref() {
            host.scroll(address, delta, Orientation::Vertical, |_| {});
        }
    }
}

/// Which applet's right-click menu (menus.rs) a click lands on. `tray_icon` is the clicked tray item's icon name.
/// None for the launcher button, the pin and title buttons, and the tray's "show hidden icons" arrow (no menu).
pub fn applet_for(hit: Hit, tray_icon: Option<&str>) -> Option<Applet> {
    match hit {
        Hit::Desktop(_) => Some(Applet::Pager),
        Hit::Clock => Some(Applet::Clock),
        Hit::Bell => Some(Applet::Notifications),
        Hit::Tray(_) => tray_icon.and_then(Applet::from_tray_icon),
        Hit::Launcher | Hit::Pin | Hit::TitleButton | Hit::Tasks => None,
    }
}

/// KWin's keyboard layout daemon (`org.kde.keyboard`, `/Layouts`): the next layout.
pub(crate) fn switch_keyboard_layout() {
    if let Ok(connection) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        connection.call(Some("org.kde.keyboard"), "/Layouts", "org.kde.KeyboardLayouts", "switchToNextLayout", None, None, gio::DBusCallFlags::NONE, 2000, gio::Cancellable::NONE, |_| {});
    }
}

/// Where an item's menu goes: the point on the panel's inner edge below / above the click (`applets::popup_point`) and the output.
pub(crate) struct MenuPoint {
    pub x: i32,
    pub y: i32,
    pub output: String,
}

pub(crate) fn menu_point(area: &DrawingArea, x: f64) -> MenuPoint {
    let Some(surface) = layer_surface(area) else { return MenuPoint { x: 0, y: 0, output: String::new() } };
    let Some(root) = area.root() else { return MenuPoint { x: 0, y: 0, output: surface.output_name } };
    let (w, h) = (root.upcast_ref::<gtk::Widget>().width() as f64, root.upcast_ref::<gtk::Widget>().height() as f64);
    let (px, py, _) = applets::popup_point(&surface, (w, h), (x, h / 2.0));
    MenuPoint { x: px, y: py, output: surface.output_name }
}

/// A point of the bar (widget-local) on the output, in output-logical pixels: where Plasma's tray tells an item the click was.
pub(crate) fn click_on_output(area: &DrawingArea, x: f64, y: f64) -> Option<(i32, i32)> {
    let surface = layer_surface(area)?;
    let root = area.root()?;
    let root: &gtk::Widget = root.upcast_ref();
    let p = area.compute_point(root, &gtk::graphene::Point::new(x as f32, y as f32))?;
    Some(surface.to_output((root.width() as f64, root.height() as f64), (p.x() as f64, p.y() as f64)))
}

/// Opens the popup of Plasma's applet `key` above (or below, for a top bar) the tray slot whose centre is `slot_cx` (bar-local
/// x), through normandy-menu's applet host. `token` is the click's activation token.
pub(crate) fn open_applet_popup(area: &DrawingArea, key: &str, slot_cx: f64, token: &str) {
    let Some(surface) = layer_surface(area) else { return };
    let Some(root) = area.root() else { return };
    let size = (root.upcast_ref::<gtk::Widget>().width() as f64, root.upcast_ref::<gtk::Widget>().height() as f64);
    let (x, y, anchor) = applets::popup_point(&surface, size, (slot_cx, size.1 / 2.0));
    applets::show(key, &surface.output_name, x, y, anchor, token);
}

/// The bar's layer-shell window as the compositor places it, for `menu_client` (it turns a click position in the bar
/// into the output point the menu service wants). None until the window is on a monitor.
pub(crate) fn layer_surface(area: &DrawingArea) -> Option<menu_client::LayerSurface> {
    let window = area.root()?.downcast::<gtk::Window>().ok()?;
    // The monitor the bar was created for; without one, the compositor put it on the first output.
    let monitor = window.monitor().or_else(|| {
        let monitors = gdk::Display::default()?.monitors();
        monitors.item(0)?.downcast::<gdk::Monitor>().ok()
    })?;
    let geometry = monitor.geometry();
    Some(menu_client::LayerSurface {
        anchor_left: window.is_anchor(Edge::Left),
        anchor_right: window.is_anchor(Edge::Right),
        anchor_top: window.is_anchor(Edge::Top),
        anchor_bottom: window.is_anchor(Edge::Bottom),
        margin_left: window.margin(Edge::Left),
        margin_right: window.margin(Edge::Right),
        margin_top: window.margin(Edge::Top),
        margin_bottom: window.margin(Edge::Bottom),
        output_name: monitor.connector().map(|c| c.to_string()).unwrap_or_default(),
        output_size: (geometry.width() as f64, geometry.height() as f64),
    })
}

/// The arguments of the launcher's `ToggleFrom(x, y, output)`: the point on the output (output-logical px, as the menu
/// service gets them) where the start button meets the bar's top edge, i.e. (button centre, bar top), and the output's
/// connector. The launcher unfolds from the line at that y. (The bar's top edge, not the button rect's own top at y = 6.)
/// Only the test uses it now: `toggle_launcher` passes the same point, (button centre, 0), to `toggle_launcher_from`.
#[cfg(test)]
pub fn launcher_toggle_args(surface: &menu_client::LayerSurface, bar_size: (f64, f64), launcher: Rect) -> (i32, i32, String) {
    let (x, y) = surface.to_output(bar_size, (launcher.cx(), 0.0));
    (x, y, surface.output_name.clone())
}

/// Left click on the start button: asks the running launcher (io.github.terminus_star.NormandyLauncher) to toggle, unfolding from the
/// button. Asynchronous and fire-and-forget; if the launcher is not on the bus this is logged once.
fn toggle_launcher(area: &DrawingArea, launcher: Rect) {
    toggle_launcher_from(area, (launcher.cx(), 0.0));
}

/// `toggle_launcher` from any point of a panel window (`point` in the window's own coordinates): the other panels' launcher
/// buttons (widgets.rs) pass the middle of their screen-facing side. The launcher only uses the output today.
pub(crate) fn toggle_launcher_from(area: &DrawingArea, point: (f64, f64)) {
    thread_local! {
        static WARNED: Cell<bool> = const { Cell::new(false) };
    }
    let Some(surface) = layer_surface(area) else { return };
    let Some(root) = area.root() else { return };
    let size = (root.width() as f64, root.height() as f64);
    let (x, y) = surface.to_output(size, point);
    let output = surface.output_name.clone();
    let Ok(connection) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
    connection.call(
        Some("io.github.terminus_star.NormandyLauncher"),
        "/io/github/terminus_star/NormandyLauncher/Control",
        "io.github.terminus_star.NormandyLauncher.Control",
        "ToggleFrom",
        Some(&(x, y, output.as_str()).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        3000,
        gio::Cancellable::NONE,
        |reply| {
            if let Err(e) = reply {
                if !WARNED.with(|w| w.replace(true)) {
                    eprintln!("normandy-panel: the launcher is not available ({e}); the start button does nothing until it runs");
                }
            }
        },
    );
}

/// Opens the right-click menu of `applet` at the point (`x`, `y`) of `area`. The one code path of a real right click
/// and of the test trigger (lib.rs `OpenMenu`). The menu's state (muted devices, radios...) is read first, so the
/// menu appears a few milliseconds after the click. `request_id` is a `menu_client::reserve_id()` when the caller
/// needs to know the id beforehand.
pub fn open_menu(bar: &Rc<PanelBar>, area: &DrawingArea, applet: Applet, x: f64, y: f64, request_id: Option<String>) {
    let (bar, area) = (Rc::clone(bar), area.clone());
    glib::spawn_future_local(async move {
        let state = menus::BarState {
            desktops: bar.desktops.borrow().ids.len(),
            use_24h: bar.settings.borrow().use_24h,
            notifications_expired: bar.notify.get().map(|s| s.expired),
            notifications_dnd: bar.notify.get().map(|s| s.dnd),
        };
        let items = menus::items_for(applet, bar.system.as_ref(), &state).await;
        let Some(surface) = layer_surface(&area) else { return };
        let on_choice = {
            let bar = Rc::clone(&bar);
            move |id: &str| {
                if let Some(action) = Action::parse(id) {
                    bar.run_menu_action(action);
                }
            }
        };
        match request_id.or_else(menu_client::reserve_id) {
            Some(id) => menu_client::popup_as(id, &area, &surface, x, y, &items, on_choice),
            None => eprintln!("normandy-panel: no session bus, no menu"),
        }
    });
}

/// TEST ONLY (lib.rs registers it when NORMANDY_PANEL_TEST_MENUS is set): opens the menu of the applet called `name`
/// (menus::Applet::ALL) by the same `open_menu` a right click calls, at the middle of that applet's slot, and returns
/// the request id so the caller can close the menu again with the service's Close.
pub fn open_test_menu(bar: &Rc<PanelBar>, area: &DrawingArea, audio: &normandy_common::audio::Audio, name: &str) -> Result<String, String> {
    let applet = Applet::from_name(name).ok_or_else(|| format!("unknown applet {name:?}"))?;
    let (l, tray) = {
        let d = bar.desktops.borrow();
        let tray = bar.tray_slots(audio);
        (layout(area.width() as f64, d.ids.len(), d.rows, tray.len()), tray)
    };
    let slot = match applet {
        Applet::Pager => l.desktops.first().copied(),
        Applet::Clock => Some(l.clock),
        Applet::Notifications => Some(l.bell),
        _ => tray.iter().position(|t| t.name().and_then(Applet::from_tray_icon) == Some(applet)).and_then(|i| l.tray.get(i).copied()),
    }
    .ok_or_else(|| format!("no {name} slot in the bar"))?;
    let id = menu_client::reserve_id().ok_or("no session bus")?;
    open_menu(bar, area, applet, slot.cx(), slot.cy(), Some(id.clone()));
    Ok(id)
}

/// TEST ONLY (the same trigger as `open_test_menu`): does what a left click on the tray icon of the applet `key` (its plugin id)
/// does, at the middle of its slot, through `open_applet_popup`.
pub fn open_test_popup(bar: &Rc<PanelBar>, area: &DrawingArea, audio: &normandy_common::audio::Audio, key: &str) -> Result<(), String> {
    let slots = bar.tray_slots(audio);
    let i = slots.iter().position(|t| matches!(&t.kind, SlotKind::Builtin(k) if k == key)).ok_or_else(|| format!("no {key} slot in the bar"))?;
    let l = current_bar_layout(bar, area, audio);
    open_applet_popup(area, key, l.tray[i].cx(), "");
    Ok(())
}

fn current_bar_layout(bar: &PanelBar, area: &DrawingArea, audio: &normandy_common::audio::Audio) -> Layout {
    let d = bar.desktops.borrow();
    layout(area.width() as f64, d.ids.len(), d.rows, bar.tray_slots(audio).len())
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
    live: Live,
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
    // Compare: over Plasma's own panel while both exist, so the two can be compared by toggling. The real panel (On) sits
    // where Plasma's panels do, under fullscreen windows.
    window.set_layer(if live.def.enabled == crate::defs::Enabled::On { Layer::Top } else { Layer::Overlay });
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

    // A10: the live widgets of the main bar. The task strip and the maximise button need the task service (and a monitor with a
    // connector to filter by); the visibility (hide.rs) is made after the window is presented.
    let vis: Rc<OnceCell<Rc<PanelVisibility>>> = Rc::default();
    let task_hover: Rc<Cell<Option<usize>>> = Rc::default();
    let redraw: Rc<dyn Fn()> = {
        let weak = area.downgrade();
        Rc::new(move || {
            if let Some(area) = weak.upgrade() {
                area.queue_draw();
            }
        })
    };
    let tasks: Option<Rc<Tasks>> = connector
        .as_deref()
        .filter(|_| live.def.widgets.contains(&crate::defs::WidgetDef::Tasks))
        .and_then(|c| Tasks::new(&live.def, c, Rc::clone(&redraw)));
    let title: Option<Rc<TitleBar>> = connector.as_deref().and_then(|c| {
        live.def.widgets.iter().enumerate().find_map(|(i, w)| match w {
            crate::defs::WidgetDef::TitleBar(cfg) => TitleBar::new(&live.def, i, cfg, c, Rc::clone(&redraw)).map(Rc::new),
            _ => None,
        })
    });
    {
        let (bar, audio, hover, connector) = (Rc::clone(&bar), Rc::clone(&audio), Rc::clone(&hover), connector.clone());
        let (vis, task_hover, tasks, title) = (Rc::clone(&vis), Rc::clone(&task_hover), tasks.clone(), title.clone());
        area.set_draw_func(move |area, cr, width, _height| {
            // The widget's scale, not cairo's: GTK records this drawing on a scale-1 surface and replays it at the
            // output's scale, so images must be built at full resolution here (see `blit`).
            let scale = area.scale_factor().max(1) as f64;
            let c = connector.as_deref();
            let extras = Extras {
                tasks: tasks.as_deref(),
                task_hover: task_hover.get(),
                pinned: vis.get().is_some_and(|v| v.is_pinned()),
                title: title.as_deref(),
            };
            draw(cr, width.max(1) as f64, scale, &bar, &audio, hover.get(), bar.transparent_on(c), bar.clock_covered_on(c), &extras);
        });
    }
    // which task cell lies under a point of the bar
    let task_cell_at = {
        let (tasks, current_layout_for_cells) = (tasks.clone(), (Rc::clone(&bar), Rc::clone(&audio)));
        move |area: &DrawingArea, x: f64, y: f64| -> Option<usize> {
            let tasks = tasks.as_ref()?;
            let (bar, audio) = &current_layout_for_cells;
            let d = bar.desktops.borrow();
            let l = layout(area.width() as f64, d.ids.len(), d.rows, bar.tray_slots(audio).len());
            if hit_at(&l, x, y) != Some(Hit::Tasks) {
                return None;
            }
            tasks.cell_at(x - tasks_slot(l.tasks, tasks.natural_len()).start)
        }
    };
    let task_cell_at = Rc::new(task_cell_at);

    let current_layout = {
        let (bar, audio) = (Rc::clone(&bar), Rc::clone(&audio));
        move |area: &DrawingArea| {
            let d = bar.desktops.borrow();
            layout(area.width() as f64, d.ids.len(), d.rows, bar.tray_slots(&audio).len())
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
                let icon = bar.icons.get(&t.icon, (TIP_ICON * scale).round() as i32);
                draw_tip(cr, t, icon.as_ref(), scale, &bar.palette);
            }
        });
    }
    tip_window.set_child(Some(&tip_area));
    tip_window.set_can_target(false);
    window.connect_destroy({
        let tip_window = tip_window.clone();
        move |_| tip_window.destroy()
    });
    // C6: the overflow popup behind the tray's arrow (overflow.rs); its window is made now and shown on the arrow's click.
    let overflow = Overflow::new(app, monitor, Rc::clone(&bar), Rc::clone(&audio), &area);
    window.connect_destroy({
        let overflow = Rc::clone(&overflow);
        move |_| overflow.destroy()
    });
    // TEST ONLY (NORMANDY_PANEL_TEST_MENUS, see lib.rs): a click on the arrow 5 s after the bar is made, so a headless run can look at the popup
    if std::env::var_os(crate::TEST_ENV).is_some() {
        let overflow = Rc::clone(&overflow);
        glib::timeout_add_local_once(std::time::Duration::from_secs(5), move || overflow.toggle(1109.0));
    }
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
        let (task_hover, task_cell_at) = (Rc::clone(&task_hover), Rc::clone(&task_cell_at));
        motion.connect_motion(move |controller, x, y| {
            let Some(area) = controller.widget().and_then(|w| w.downcast::<DrawingArea>().ok()) else { return };
            let l = current_layout(&area);
            let hit = hit_at(&l, x, y);
            let cell = task_cell_at(&area, x, y);
            if hit == hover.get() && cell == task_hover.get() {
                return;
            }
            hover.set(hit);
            task_hover.set(cell);
            area.queue_draw();
            hide_tip();
            // No tooltip while a right-click menu has the pointer.
            if menu_client::is_open() {
                return;
            }
            // Only the battery has a tooltip so far.
            let battery = bar.tray_slots(&audio).iter().position(|t| matches!(&t.kind, SlotKind::Builtin(k) if k == "org.kde.plasma.battery"));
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
                    let pt = for_font.settings.borrow().font_pt;
                    let family = for_font.font();
                    let t = build_tip(&icon, &main, &sub, &family, pt);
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
        let vis = Rc::clone(&vis);
        motion.connect_enter(move |_, _, _| {
            if let Some(v) = vis.get() {
                v.pointer(true);
            }
        });
    }
    {
        let (hover, hide_tip, task_hover, vis) = (Rc::clone(&hover), hide_tip.clone(), Rc::clone(&task_hover), Rc::clone(&vis));
        motion.connect_leave(move |controller| {
            hover.set(None);
            task_hover.set(None);
            if let Some(v) = vis.get() {
                v.pointer(false);
            }
            hide_tip();
            if let Some(area) = controller.widget() {
                area.queue_draw();
            }
        });
    }
    area.add_controller(motion);

    // The right-click menu is drawn by the Qt menu service (normandy-menu), see `open_menu`.
    let click = gtk::GestureClick::new();
    click.set_button(0);
    // S5: the bell's activation token, asked on the press (KWin checks the press serial) and used on the release.
    let bell_token: Rc<RefCell<Option<String>>> = Rc::default();
    {
        let (bar, bell_token, current_layout) = (Rc::clone(&bar), Rc::clone(&bell_token), current_layout.clone());
        click.connect_pressed(move |gesture, _n, x, y| {
            let Some(area) = gesture.widget().and_then(|w| w.downcast::<DrawingArea>().ok()) else { return };
            let hit = hit_at(&current_layout(&area), x, y);
            let on_bell = gesture.current_button() == 1 && hit == Some(Hit::Bell);
            // the bell's token (S5) and the tray's (C5: for an app's item, or the applet's own launches)
            let wanted = (on_bell && bar.notify_state().is_some()) || matches!(hit, Some(Hit::Tray(_)));
            *bell_token.borrow_mut() = wanted.then(|| click_token(&area));
        });
    }
    {
        let (bar, audio, hide_tip) = (Rc::clone(&bar), Rc::clone(&audio), hide_tip.clone());
        let (vis, tasks, title, task_cell_at, overflow) = (Rc::clone(&vis), tasks.clone(), title.clone(), Rc::clone(&task_cell_at), Rc::clone(&overflow));
        click.connect_released(move |gesture, _n, x, y| {
            let Some(area) = gesture.widget().and_then(|w| w.downcast::<DrawingArea>().ok()) else { return };
            let l = current_layout(&area);
            let hit = hit_at(&l, x, y);
            let token = bell_token.borrow_mut().take().unwrap_or_default();
            match (gesture.current_button(), hit) {
                (1, Some(Hit::Desktop(i))) => bar.switch_desktop(i),
                (1, Some(Hit::Launcher)) => toggle_launcher(&area, l.launcher),
                // A10: the pin switches the bar between its visibility and its pinned one (hide.rs, saved in panel-state.conf)
                (1, Some(Hit::Pin)) => {
                    if let Some(v) = vis.get() {
                        v.toggle_pin();
                        area.queue_draw();
                    }
                }
                // A10: the maximise button acts on this screen's active window
                (1, Some(Hit::TitleButton)) => {
                    if let Some(t) = &title {
                        t.press(1, 1, Some(0));
                    }
                }
                // A10: the task strip (its right click is the task menu, not an applet's)
                (_, Some(Hit::Tasks)) => {
                    if let (Some(t), Some(cell)) = (&tasks, task_cell_at(&area, x, y)) {
                        if t.click(cell, gesture, &area, (x, y), &bar.desktop_ids()) {
                            if let Some(v) = vis.get() {
                                v.hold_while_menu_open();
                            }
                        }
                    }
                }
                // C3: a tray icon. An applet's left click opens Plasma's own popup (normandy-menu hosts it); an app's item gets
                // Activate (left) or SecondaryActivate (middle) with the click's point on the output.
                (b @ (1 | 2), Some(Hit::Tray(i))) => {
                    let slots = bar.tray_slots(&audio);
                    let Some(slot) = slots.get(i) else { return };
                    hide_tip();
                    match (&slot.kind, b) {
                        // the keyboard layout applet has no popup (its "full representation" is the switcher): a click switches, as in Plasma
                        (SlotKind::Builtin(key), 1) if key == "org.kde.plasma.keyboardlayout" => switch_keyboard_layout(),
                        (SlotKind::Builtin(key), 1) => {
                            if let Some(v) = vis.get() {
                                v.hold_while_applet_popup_open();
                            }
                            open_applet_popup(&area, key, l.tray[i].cx(), &token);
                        }
                        // C7: middle click on a built-in applet
                        (SlotKind::Builtin(key), 2) => {
                            if let Some(action) = crate::applet_actions::action_for(key, crate::applet_actions::Input::Middle) {
                                if action == crate::applet_actions::AppletAction::OpenPopup {
                                    if let Some(v) = vis.get() {
                                        v.hold_while_applet_popup_open();
                                    }
                                    open_applet_popup(&area, key, l.tray[i].cx(), &token);
                                } else {
                                    crate::applet_actions::perform(&bar, action);
                                }
                            }
                        }
                        (SlotKind::Sni(address), _) => {
                            if let Some((px, py)) = click_on_output(&area, x, y) {
                                if bar.tray_click(address, b, px, py, &token, &menu_point(&area, x)) {
                                    if let Some(v) = vis.get() {
                                        v.hold_while_item_menu_open();
                                    }
                                }
                            }
                        }
                        (SlotKind::Arrow, 1) => overflow.toggle(l.tray[i].cx()),
                        _ => {}
                    }
                }
                // Only while the notification service runs; without it a left click does nothing, as before.
                (1, Some(Hit::Bell)) => {
                    let output = layer_surface(&area).map(|s| s.output_name).unwrap_or_default();
                    bar.toggle_notification_history(&output, &token);
                }
                // S5, Plasma's bell: a middle click toggles do-not-disturb (on = until switched off).
                (2, Some(Hit::Bell)) => {
                    if let Some(s) = bar.notify_state() {
                        bar.set_dnd(!s.dnd);
                    }
                }
                (3, Some(hit)) => {
                    let tray = bar.tray_slots(&audio);
                    let slot = match hit {
                        Hit::Tray(i) => tray.get(i),
                        _ => None,
                    };
                    // an app's item: its own menu (C4 draws the dbusmenu in our style; until then the item's ContextMenu)
                    if let Some(SlotKind::Sni(address)) = slot.map(|t| &t.kind) {
                        if let Some((px, py)) = click_on_output(&area, x, y) {
                            if bar.tray_click(address, 3, px, py, &token, &menu_point(&area, x)) {
                                if let Some(v) = vis.get() {
                                    v.hold_while_item_menu_open();
                                }
                            }
                        }
                        return;
                    }
                    let tray_icon = slot.and_then(TraySlot::name);
                    let Some(applet) = applet_for(hit, tray_icon) else { return };
                    hide_tip();
                    // The Qt menu service draws it (menu/); the same function the test trigger calls.
                    open_menu(&bar, &area, applet, x, y, None);
                }
                _ => {}
            }
        });
    }
    area.add_controller(click);

    // C3 / C7: the wheel over an app's tray icon is Scroll(delta, "vertical") on the item; over a built-in applet with a wheel
    // action (volume, brightness, battery power profile) it runs that action, otherwise the event propagates.
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    {
        let (bar, audio, hover) = (Rc::clone(&bar), Rc::clone(&audio), Rc::clone(&hover));
        scroll.connect_scroll(move |ctl, _dx, dy| {
            let Some(Hit::Tray(i)) = hover.get() else { return glib::Propagation::Proceed };
            match bar.tray_slots(&audio).get(i).map(|t| &t.kind) {
                Some(SlotKind::Sni(address)) => {
                    bar.tray_scroll(address, dy);
                    glib::Propagation::Stop
                }
                Some(SlotKind::Builtin(key)) => {
                    let notches = -(dy.round() as i32);
                    let shift = ctl.current_event_state().contains(gdk::ModifierType::SHIFT_MASK);
                    let Some(action) = crate::applet_actions::action_for(key, crate::applet_actions::Input::Wheel { notches, shift }) else {
                        return glib::Propagation::Proceed;
                    };
                    crate::applet_actions::perform(&bar, action);
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
    }
    area.add_controller(scroll);

    window.set_child(Some(&area));
    window.present();
    window.set_visible(bar.visible.get());
    let size = monitor.map_or((0.0, 0.0), |m| (m.geometry().width() as f64, m.geometry().height() as f64));
    let _ = vis.set(PanelVisibility::new(&window, &live.def, live.screen, connector.as_deref().unwrap_or_default(), size, 0.0, live.pins, live.on_hidden));
    area
}

/// What the main bar needs to be a live panel (A10): its definition, its Plasma screen number, the shared pins and who to tell
/// when it slides out or in.
pub struct Live {
    pub def: Rc<PanelDef>,
    pub screen: usize,
    pub pins: Rc<RefCell<PinState>>,
    pub on_hidden: Box<dyn Fn(bool)>,
}

/// What `draw` takes from the live widgets of the main bar.
struct Extras<'a> {
    tasks: Option<&'a Tasks>,
    /// the task cell under the pointer
    task_hover: Option<usize>,
    /// the pin is on
    pinned: bool,
    /// the maximise button's widget (its window gives the icon and whether the button is dim)
    title: Option<&'a TitleBar>,
}

/// The main bar's outputs where another panel on the same edge carries a Clock widget (the clock panel 424 over 359), so one
/// clock shows there, not a second one hidden behind it.
pub(crate) fn clock_covered_outputs(wanted: &[crate::panel::Instance]) -> HashSet<String> {
    let has_clock = |d: &crate::defs::PanelDef| d.widgets.iter().any(|w| matches!(w, crate::defs::WidgetDef::Clock(_)));
    wanted
        .iter()
        .filter(|main| main.def.id == crate::defs::MAIN)
        .filter(|main| {
            wanted.iter().any(|o| {
                o.def.id != crate::defs::MAIN && o.connector == main.connector && o.def.edge == main.def.edge && has_clock(&o.def)
            })
        })
        .map(|main| main.connector.clone())
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn draw(
    cr: &Context,
    width: f64,
    scale: f64,
    bar: &PanelBar,
    audio: &normandy_common::audio::Audio,
    hover: Option<Hit>,
    transparent: bool,
    clock_covered: bool,
    extras: &Extras,
) {
    let desktops = bar.desktops.borrow().clone();
    let font = bar.font();
    let font = font.as_str();
    let tray = bar.tray_slots(audio);
    let l = layout(width, desktops.ids.len(), desktops.rows, tray.len());
    let px = |logical: f64| (logical * scale).round() as i32;
    let pal = &bar.palette;

    if !transparent {
        draw_glass_floor(cr, width, HEIGHT as f64, pal);
    }

    for &x in &l.separators {
        draw::set_source(cr, pal.accent, 0.9);
        cr.set_line_width(3.0);
        cr.move_to(x, 10.0);
        cr.line_to(x, HEIGHT as f64 - 11.0);
        let _ = cr.stroke();
    }

    // Hover: the game's orange selection bar behind whatever the pointer is over (the pager's cells draw their own below).
    let hovered_rect = match hover {
        Some(Hit::Launcher) => Some(l.launcher),
        Some(Hit::Desktop(_)) => None,
        Some(Hit::Pin) => Some(l.pin),
        Some(Hit::TitleButton) => Some(l.title_button),
        Some(Hit::Tray(i)) => l.tray.get(i).copied(),
        Some(Hit::Clock) if !clock_covered => Some(l.clock),
        Some(Hit::Clock) => None,
        Some(Hit::Bell) => Some(l.bell),
        Some(Hit::Tasks) | None => None,
    };
    if let Some(r) = hovered_rect {
        draw_highlight(cr, r, Look::Hover, pal);
    }

    let icon = |name: &str, r: Rect, size: f64| {
        if let Some(pixbuf) = bar.icons.get(name, px(size)) {
            blit(cr, &pixbuf, Rect { x: r.cx() - size / 2.0, y: r.cy() - size / 2.0, w: size, h: size }, 1.0, scale);
        }
    };
    icon("systems-alliance", l.launcher, 32.0);
    // The pin applet (org.kde.olib.pinpanel, CompactRepresentation.qml) shows window-pin-symbolic while unpinned.
    // These breeze symbolic icons carry wide built-in padding, so their boxes are sized to give Plasma's measured glyph
    // sizes (pin 22, title button 13, bell 22 px), not the applets' nominal icon sizes.
    if let Some(pixbuf) = bar.icons.get("window-pin-symbolic", px(30.0)) {
        draw_tinted(cr, &pixbuf, l.pin, 30.0, if extras.pinned { pal.accent } else { pal.icon_ink }, scale);
    }
    // Breeze's symbolic icons (this one comes from breeze-dark, which YAMIS-Citadel inherits) are drawn in a dark
    // default colour that Plasma recolours; draw its shape filled with the menu's light text colour instead.
    // A10: restore while the window is maximised; dim when there is no window (or it cannot be maximised): the deactivated state
    let active = extras.title.and_then(|t| t.active());
    let enabled = extras.title.is_none() || crate::titlebar::button_enabled(active.as_ref(), crate::titlebar::TitleButton::Maximize);
    if let Some(pixbuf) = bar.icons.get(crate::titlebar::button_icon(crate::titlebar::TitleButton::Maximize, active.as_ref()), px(26.0)) {
        cr.push_group();
        draw_tinted(cr, &pixbuf, l.title_button, 26.0, pal.icon_ink, scale);
        let _ = cr.pop_group_to_source();
        let _ = cr.paint_with_alpha(if enabled { 1.0 } else { 0.35 });
    }
    // A10: the task strip, centred between the title button and the tray
    if let Some(tasks) = extras.tasks {
        let slot = tasks_slot(l.tasks, tasks.natural_len());
        tasks.lay_out(slot.len);
        tasks.draw(cr, &slot, bar, extras.task_hover, scale);
    }
    icon(bell_icon(bar.notify_state()), l.bell, 36.0);
    for (slot, r) in tray.iter().zip(&l.tray) {
        match &slot.icon {
            SlotIcon::Name(name) => icon(name, *r, TRAY_ICON),
            SlotIcon::Item(item) => {
                if let Some(pixbuf) = tray_widget::item_pixbuf(&bar.icons, item, px(TRAY_ICON), pal.icon_ink) {
                    blit(cr, &pixbuf, Rect { x: r.cx() - TRAY_ICON / 2.0, y: r.cy() - TRAY_ICON / 2.0, w: TRAY_ICON, h: TRAY_ICON }, 1.0, scale);
                }
            }
        }
    }
    // The battery's percentage in a small outlined pill over the lower half of the icon, like Plasma's.
    for (slot, r) in tray.iter().zip(&l.tray) {
        if let Some(label) = &slot.label {
            draw_pill(cr, label, r, font, pal);
        }
    }
    // The bell's unread count in the same pill, only while the notification service runs (KDE's count, research
    // 4.12 in docs/research-kde-notifications.md).
    // S6: while jobs run, a thin ring around the bell: the faint track, the part done from the top, clockwise.
    if let Some(done) = bell_ring(bar.notify_state()) {
        let (cx, cy, r) = (l.bell.cx(), l.bell.cy(), l.bell.w / 2.0 - 1.0);
        let _ = cr.save();
        cr.set_line_width(2.0);
        cr.new_sub_path();
        cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
        draw::set_source(cr, pal.pill_track, 0.6);
        let _ = cr.stroke();
        if done > 0.0 {
            let top = -std::f64::consts::FRAC_PI_2;
            cr.new_sub_path();
            cr.arc(cx, cy, r, top, top + done * std::f64::consts::TAU);
            draw::set_source(cr, pal.clock_text, 1.0);
            let _ = cr.stroke();
        }
        let _ = cr.restore();
    }
    if let Some(badge) = bell_badge(bar.notify_state()) {
        draw_pill(cr, &badge, &l.bell, font, pal);
    }

    // Pager, by the game's selection rule: hover is the orange bar, the current desktop the pale cyan one (hover wins over
    // it, as on the launcher's tabs), the others the idle category tab.
    let current = desktops.current_index();
    for (i, r) in l.desktops.iter().enumerate() {
        let look = if hover == Some(Hit::Desktop(i)) {
            Some(Look::Hover)
        } else if Some(i) == current {
            Some(Look::Selected)
        } else {
            None
        };
        match look {
            Some(look) => draw_highlight(cr, *r, look, pal),
            None => draw_idle_cell(cr, *r, pal),
        }
        let color = match look {
            Some(Look::Hover) => pal.pager_hover_text,
            Some(Look::Selected) => pal.selected_text,
            None => pal.pager_text,
        };
        draw_text(cr, &(i + 1).to_string(), r.cx(), r.y + (r.h - 11.0) / 2.0, 11.0, Align::Center, font, color, 1.0);
    }

    if clock_covered {
        return;
    }
    // The clock's frame, Plasma's shape (top corners cut, open at the screen edge) in the login menu's blue.
    draw_clock_frame(cr, l.clock, pal);

    // Clock: white time over the blue-grey date (Plasma's d/M/yy), like the login screen's clock; 12 or 24 hours from KDE.
    let (time, date) = crate::widgets::clock_texts(bar, &crate::clockcfg::ClockCfg::new("d/M/yy", crate::clockcfg::DatePos::Below));
    draw_clock_text(cr, l.clock, &time, &date, font, pal);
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
        assert_eq!(hit_at(&l, 640.0, 20.0), Some(Hit::Tasks), "the middle is the task strip's room (A10)");
        // the strip's room lies between the title button and the tray's separator, with 8 px of air each side
        assert_eq!(l.tasks.x, l.title_button.x + l.title_button.w + 8.0);
        assert_eq!(l.tasks.x + l.tasks.w, l.separators[2] - 8.0);
        assert!(l.tasks.w > 400.0, "wide on a 1280 px panel");
    }

    #[test]
    fn the_task_strip_is_centred_in_its_room_and_never_longer_than_it() {
        let room = Rect { x: 100.0, y: 0.0, w: 600.0, h: 40.0 };
        let s = tasks_slot(room, 200.0);
        assert_eq!((s.start, s.len), (300.0, 200.0), "centred");
        let s = tasks_slot(room, 900.0);
        assert_eq!((s.start, s.len), (100.0, 600.0), "cut to the room");
        assert_eq!(tasks_slot(room, 0.0).len, 0.0);
    }

    #[test]
    fn the_main_bar_leaves_its_clock_to_a_clock_panel_on_its_edge() {
        use crate::defs::{presets, Enabled, Screens};
        let mut defs = presets();
        for d in &mut defs {
            d.enabled = Enabled::On;
            d.screens = Screens::All;
        }
        let order = ["eDP-1".to_string(), "DP-2".to_string()];
        let covered = clock_covered_outputs(&crate::panel::plan(&defs, &order));
        assert_eq!(covered, HashSet::from(["eDP-1".to_string(), "DP-2".to_string()]), "bottom-clock is on the main bar's edge");
        // only the top bar (also a clock, but on the other edge): both main bars keep their clocks
        defs.iter_mut().filter(|d| d.id == "bottom-clock").for_each(|d| d.enabled = Enabled::Off);
        assert!(clock_covered_outputs(&crate::panel::plan(&defs, &order)).is_empty());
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
    /// scratch/panel-me1/tooltip-preview.png (the repository's scratch/, as me1_preview).
    ///   cargo test --release -p normandy-panel tooltip_preview -- --ignored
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
            // the defaults, never theme.conf: the preview must not depend on the user's file
            draw_tip(&cr, &tip, None, 2.0, &Palette::default());
        }
        let (w, h) = ((tip.w * 2.0) as i32, (tip.h * 2.0) as i32);
        let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, w, h).expect("surface to pixbuf");
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/panel-me1");
        std::fs::create_dir_all(&dir).unwrap();
        pixbuf.savev(dir.join("tooltip-preview.png"), "png", &[]).unwrap();
    }

    #[test]
    fn the_bells_pill_shows_the_unread_count_only_with_the_service() {
        assert_eq!(bell_badge(None), None, "no service: the bell as it always was");
        assert_eq!(bell_badge(Some(NotifyState { unread: 0, expired: 3, dnd: false, ..Default::default() })), None, "nothing unread: no pill");
        assert_eq!(bell_badge(Some(NotifyState { unread: 7, expired: 7, dnd: false, ..Default::default() })).as_deref(), Some("7"));
        assert_eq!(bell_badge(Some(NotifyState { unread: 99, expired: 0, dnd: false, ..Default::default() })).as_deref(), Some("99"));
        assert_eq!(bell_badge(Some(NotifyState { unread: 100, expired: 0, dnd: false, ..Default::default() })).as_deref(), Some("99+"), "KDE caps at 99");
    }

    // S5: Plasma's DND bell: notifications-disabled-symbolic and no count (its DND state comes before "unread")
    #[test]
    fn the_bell_looks_disabled_in_do_not_disturb() {
        assert_eq!(bell_icon(None), "notification-inactive-symbolic", "no service: the plain bell");
        assert_eq!(bell_icon(Some(NotifyState { unread: 3, expired: 3, dnd: false, ..Default::default() })), "notification-inactive-symbolic");
        let dnd = Some(NotifyState { unread: 3, expired: 3, dnd: true, ..Default::default() });
        assert_eq!(bell_icon(dnd), "notifications-disabled-symbolic");
        assert_eq!(bell_badge(dnd), None, "no pill while do-not-disturb is on");
    }

    // S6: Plasma's "active process" bell (CompactRepresentation.qml): a ring of the jobs' average percentage and the
    // jobs' count in the pill, before the DND and unread states
    #[test]
    fn the_bell_shows_running_jobs_as_a_ring_and_a_count() {
        assert_eq!(bell_ring(None), None);
        assert_eq!(bell_ring(Some(NotifyState { unread: 4, ..Default::default() })), None, "no jobs: no ring");
        let jobs = Some(NotifyState { unread: 4, dnd: true, jobs: 2, job_percent: 40, ..Default::default() });
        assert_eq!(bell_ring(jobs), Some(0.4));
        assert_eq!(bell_badge(jobs).as_deref(), Some("2"), "the jobs' count, even in do-not-disturb");
        assert_eq!(bell_ring(Some(NotifyState { jobs: 1, job_percent: 250, ..Default::default() })), Some(1.0), "capped");
        assert_eq!(bell_ring(Some(NotifyState { jobs: 1, job_percent: 0, ..Default::default() })), Some(0.0), "a ring with nothing done yet");
    }

    #[test]
    fn right_clicks_open_the_menu_of_the_applet_under_the_pointer() {
        // the tray as builtin_tray_icons lists it: volume, Bluetooth, brightness, network, battery, expander arrow
        let tray = ["audio-volume-high-symbolic", "network-bluetooth-symbolic", "brightness-high-symbolic", "network-wired-activated-symbolic", "battery-080-symbolic", "arrow-up"];
        let expected = [Some(Applet::Volume), Some(Applet::Bluetooth), Some(Applet::Brightness), Some(Applet::Network), Some(Applet::Battery), None];
        for (i, (icon, want)) in tray.iter().zip(expected).enumerate() {
            assert_eq!(applet_for(Hit::Tray(i), Some(icon)), want, "{icon}");
        }
        assert_eq!(applet_for(Hit::Desktop(2), None), Some(Applet::Pager));
        assert_eq!(applet_for(Hit::Clock, None), Some(Applet::Clock));
        assert_eq!(applet_for(Hit::Bell, None), Some(Applet::Notifications));
        for hit in [Hit::Launcher, Hit::Pin, Hit::TitleButton] {
            assert_eq!(applet_for(hit, None), None, "{hit:?} has no menu");
        }
        // and the point a right click gives is what the menu service gets: the bar anchored bottom + left + right on a
        // 1280x800 output, a click on the bell
        let l = layout(1280.0, 6, 2, tray.len());
        let Some(Hit::Bell) = hit_at(&l, 1250.0, 20.0) else { panic!("the bell is under the pointer") };
        let surface = menu_client::LayerSurface {
            anchor_left: true,
            anchor_right: true,
            anchor_top: false,
            anchor_bottom: true,
            margin_left: 0,
            margin_right: 0,
            margin_top: 0,
            margin_bottom: 0,
            output_name: "eDP-1".into(),
            output_size: (1280.0, 800.0),
        };
        assert_eq!(surface.to_output((1280.0, HEIGHT as f64), (1250.0, 20.0)), (1250, 780));
    }

    #[test]
    fn a_left_click_on_the_start_button_toggles_the_launcher_from_the_bar_top_at_its_centre() {
        let surface = menu_client::LayerSurface {
            anchor_left: true,
            anchor_right: true,
            anchor_top: false,
            anchor_bottom: true,
            margin_left: 0,
            margin_right: 0,
            margin_top: 0,
            margin_bottom: 0,
            output_name: "eDP-1".into(),
            output_size: (1280.0, 800.0),
        };
        let l = layout(1280.0, 6, 2, 6);
        assert_eq!(hit_at(&l, l.launcher.cx(), l.launcher.cy()), Some(Hit::Launcher));
        // the owner's sample call: ShowFrom 24 760 eDP-1
        assert_eq!(launcher_toggle_args(&surface, (1280.0, HEIGHT as f64), l.launcher), (24, 760, "eDP-1".to_string()));
    }

    /// Saves `draw` (run on a scale-2 surface of `w` x `h` logical px over `backdrop`) to scratch/panel-me1/<name>.png.
    fn save_preview(name: &str, w: f64, h: f64, backdrop: (f64, f64, f64), draw: impl Fn(&Context)) {
        let (pw, ph) = ((w * 2.0) as i32, (h * 2.0) as i32);
        let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, pw, ph).unwrap();
        surface.set_device_scale(2.0, 2.0);
        {
            let cr = Context::new(&surface).unwrap();
            cr.set_source_rgb(backdrop.0, backdrop.1, backdrop.2);
            let _ = cr.paint();
            draw(&cr);
        }
        let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, pw, ph).expect("surface to pixbuf");
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/panel-me1");
        std::fs::create_dir_all(&dir).unwrap();
        pixbuf.savev(dir.join(format!("{name}.png")), "png", &[]).unwrap();
    }

    /// Renders the ME1 pieces off-screen at scale 2 to scratch/panel-me1/{highlight,tip,clock}.png.
    ///   cargo test --release -p normandy-panel me1_preview -- --ignored --test-threads=1
    #[test]
    #[ignore]
    fn me1_preview() {
        // the defaults, never theme.conf: the previews must not depend on the user's file
        let pal = &Palette::default();
        let glass = (2.0 / 255.0 * 0.78 + 0.1 * 0.22, 8.0 / 255.0 * 0.78 + 0.1 * 0.22, 28.0 / 255.0 * 0.78 + 0.12 * 0.22);
        // the pager's three states, a 28-px launcher button hovered, and the 104 x 40 clock hovered
        let cell = |x: f64| Rect { x, y: 12.0, w: 24.0, h: 15.0 };
        save_preview("highlight", 330.0, 44.0, glass, |cr| {
            let font = "Slider";
            draw_idle_cell(cr, cell(10.0), pal);
            draw_text(cr, "1", cell(10.0).cx(), 12.0 + 2.0, 11.0, Align::Center, font, pal.pager_text, 1.0);
            draw_highlight(cr, cell(40.0), Look::Selected, pal);
            draw_text(cr, "2", cell(40.0).cx(), 12.0 + 2.0, 11.0, Align::Center, font, pal.selected_text, 1.0);
            draw_highlight(cr, cell(70.0), Look::Hover, pal);
            draw_text(cr, "3", cell(70.0).cx(), 12.0 + 2.0, 11.0, Align::Center, font, pal.pager_hover_text, 1.0);
            draw_highlight(cr, Rect { x: 110.0, y: 8.0, w: 28.0, h: 28.0 }, Look::Hover, pal);
            draw_highlight(cr, Rect { x: 150.0, y: 8.0, w: 28.0, h: 28.0 }, Look::Selected, pal);
            draw_highlight(cr, Rect { x: 200.0, y: 2.0, w: 104.0, h: 40.0 }, Look::Hover, pal);
        });
        // task buttons (40 x 36): left pair the game's half-height cut (the old task strip), right pair Plasma's taskbar cut
        save_preview("task-cut", 200.0, 44.0, glass, |cr| {
            let b = |x: f64| Rect { x, y: 4.0, w: 40.0, h: 36.0 };
            draw_highlight(cr, b(8.0), Look::Selected, pal);
            draw_highlight(cr, b(52.0), Look::Hover, pal);
            crate::paint::draw_highlight_cut(cr, b(108.0), Look::Selected, pal, crate::paint::PLASMA_TASK_CUT);
            crate::paint::draw_highlight_cut(cr, b(152.0), Look::Hover, pal, crate::paint::PLASMA_TASK_CUT);
        });
        // the battery tooltip (no icon: the icon theme needs a display)
        let info = BatteryInfo { present: true, percent: 82.0, state: UPOWER_DISCHARGING, time_to_empty: 3 * 3600 + 12 * 60, profile: Some("balanced".into()), ..Default::default() };
        let (main, sub) = battery_tooltip_text(&info);
        let tip = build_tip("battery-080-symbolic", &main, &sub, "Slider", 10.0);
        save_preview("tip", tip.w, tip.h, (0.03, 0.04, 0.10), |cr| draw_tip(cr, &tip, None, 2.0, pal));
        // the clock: its frame, the time over the date, both in the KDE font (Slider here)
        let clock = Rect { x: 20.0, y: 0.0, w: 104.0, h: HEIGHT as f64 };
        save_preview("clock", 150.0, HEIGHT as f64, glass, |cr| {
            draw_clock_frame(cr, clock, pal);
            // the same helper the bar's `draw` uses
            draw_clock_text(cr, clock, "12:34 PM", "20/11/26", "Slider", pal);
        });
    }

    #[test]
    fn a_single_row_pager_puts_desktops_side_by_side() {
        let l = layout(1280.0, 3, 1, 0);
        assert!(l.desktops.iter().all(|r| r.y == 4.0));
        assert_eq!(l.desktops[2].x, 89.0 + 2.0 * 25.0);
    }
}
