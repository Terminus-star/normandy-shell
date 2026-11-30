//! The visible part: one transparent gtk4-layer-shell surface per GDK monitor that has a connector name (plan D2, D6, D7):
//!
//! - `Layer::Bottom`: above plasmashell's desktop (a LayerShellQt surface on the Background layer), below windows;
//! - all four edges anchored and exclusive zone 0: the compositor sizes it to the output minus the panels' reserved
//!   space (so the grid comes from the DrawingArea's allocation, never from `monitor.geometry()`);
//! - `KeyboardMode::OnDemand`: the keyboard comes to us only when the user clicks one of our icons;
//! - the namespace from the options (default `normandy-desktop`; the live check kept it, F4).
//!
//! The window's child is a `gtk::Overlay` holding a `DrawingArea` and, while one is being edited, the rename `gtk::Entry`.
//! The items go on the PRIMARY surface only: the first monitor in GDK's order (an approximation of Plasma's screen 0;
//! D12 brings the real output order). The other surfaces stay empty and fully click-through.
//!
//! What the surface does with the pure parts: the cell grid is Plasma's (`grid::CellMetrics`, from the Folder View settings
//! of `settings`); `compute_layout` is the one pure function that turns items + settings + stored positions into cell
//! rectangles; `input::State` decides what clicks and keys mean and hands back `Command`s that `run_commands` executes.
//! In this gio (read-only) mode only Open, drag-move and the selection do anything; everything that would change a file
//! says "file service not running" (plan D19: no writes except through KIO).
//!
//! Input region: with `empty_space = plasma` (the default) only the icons' cells take input, so a click on empty desktop
//! space falls through to plasmashell; with `ours` (or `--whole-input`) the whole surface does. While an icon is dragged
//! the whole surface takes input, so the pointer is followed outside the cells.
//!
//! The pure parts (`diff_monitors`, `primary_of`, `compute_layout`, `validate_name`) are unit-tested; the GTK part is
//! checked live (docs/plan-desktop-layer.md, D2 and D7 checklists).

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use gtk::cairo::{self, Context};
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use normandy_common::icons::Icons;
use normandy_common::kde_settings::{self, KdeSettings};

use crate::grid::{self, CellMetrics, FillOrder};
use crate::input::{self, Button, Command, Key, Mods};
use crate::model::{Item, Source};
use crate::plasma;
use crate::settings::{self, DesktopSettings, EmptySpace};
use crate::source::gio::GioSource;
use crate::store::{Pos, Positions, ProfileKey, Store};
use crate::view::{self, CellLook, CellState, FRect};

/// What the surfaces need (main.rs builds it from the command line; everything else comes from `desktop.conf`).
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// The folder to show (absolute). `~/Desktop` only with `enabled = on` (main.rs).
    pub folder: PathBuf,
    /// The position file (our own; written when an icon is moved or an import ran).
    pub state: PathBuf,
    /// The layer-shell namespace (KWin maps some names to window types).
    pub namespace: String,
    /// Debug: the whole surface takes input (empty-space clicks reach us, not Plasma), like `empty_space = ours`.
    pub whole_input: bool,
    /// Run the one-time import of Plasma's icon positions (only for the real desktop folder; never in `test` mode).
    pub import: bool,
}

pub const DEFAULT_NAMESPACE: &str = "normandy-desktop";

/// Kirigami's `smallSpacing`.
const SMALL_SPACING: i32 = 4;

// ---------------------------------------------------------------------------------------------------------------------
// Pure parts

/// What `diff_monitors` says to do with the surfaces.
#[derive(Debug, PartialEq)]
pub struct MonitorDiff<K> {
    /// Monitors that have a connector and no surface yet: build one.
    pub add: Vec<K>,
    /// Surfaces whose monitor is gone: destroy them.
    pub remove: Vec<K>,
    /// Monitors without a connector name yet (just plugged in, GDK fills it in later) and without a surface: wait for
    /// their `notify::connector`, then diff again.
    pub pending: Vec<K>,
}

/// `have` = the monitors that have a surface; `present` = GDK's monitor list in its order, each with "has a connector".
/// A monitor that already has a surface keeps it even if its connector were to vanish (only removal destroys).
pub fn diff_monitors<K: PartialEq + Clone>(have: &[K], present: &[(K, bool)]) -> MonitorDiff<K> {
    let remove = have.iter().filter(|h| !present.iter().any(|(p, _)| p == *h)).cloned().collect();
    let mut add = Vec::new();
    let mut pending = Vec::new();
    for (monitor, has_connector) in present {
        if have.contains(monitor) {
            continue;
        }
        if *has_connector {
            add.push(monitor.clone());
        } else {
            pending.push(monitor.clone());
        }
    }
    MonitorDiff { add, remove, pending }
}

/// The surface that carries the items: the first monitor, in GDK's order, that has a surface (Plasma's screen 0 until
/// D12 reads the real output order). When it goes away, the next one takes the items over.
pub fn primary_of<K: PartialEq + Clone>(order: &[K], have: &[K]) -> Option<K> {
    order.iter().find(|k| have.contains(k)).cloned()
}



/// A Plasma containment the settings follow: (its id, its `[General]` keys).
type Containment = (u32, std::collections::HashMap<String, String>);

/// Where everything is on one surface.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub metrics: Option<CellMetrics>,
    pub look: CellLook,
    /// Per item (same index as the item list).
    pub cells: Vec<FRect>,
    pub labels: Vec<FRect>,
    /// The grid cell of each item (rounded), for the keyboard.
    pub grid: Vec<(i32, i32)>,
    /// The position of each item in cell units (fractional with snap off).
    pub places: Vec<Pos>,
}

/// Items + settings + stored positions -> cell rectangles for a surface `w` x `h` px. A sorted desktop
/// (`sortMode >= 0`) ignores the stored positions; a manual one places the stored ones and flows the rest. Nothing is
/// written: computed placements are never stored (plan D7).
#[allow(clippy::too_many_arguments)]
pub fn compute_layout(items: &[Item], icons: &settings::Icons, snap: bool, positions: &Positions, grid_unit: i32, font_px: f64, w: i32, h: i32) -> Layout {
    let metrics = CellMetrics::plasma(icons.icon_size, icons.label_width, icons.text_lines, grid_unit, SMALL_SPACING, w, h);
    let look = CellLook { icon_px: icons.icon_size, text_lines: icons.text_lines, grid_unit, small_spacing: SMALL_SPACING, font_px };
    let fill = FillOrder { arrangement: icons.arrangement, rtl: icons.rtl };
    let places = if icons.sort_mode >= 0 {
        grid::layout_sorted(&grid::sort_order(items, icons.sort_mode, icons.sort_desc, icons.sort_dirs_first), metrics.grid(), fill)
    } else {
        let names: Vec<String> = items.iter().map(|i| i.file_name.clone()).collect();
        grid::layout(&names, positions, metrics.grid(), snap, fill)
    };
    let (cw, ch) = (metrics.w as f64, metrics.h as f64);
    let cells: Vec<FRect> = places.iter().map(|&(c, r)| FRect::new(c * cw, r * ch, cw, ch)).collect();
    let labels = cells.iter().map(|c| view::label_rect(*c, &look)).collect();
    let grid_cells = places.iter().map(|&p| grid::cell_of(p)).collect();
    Layout { metrics: Some(metrics), look, cells, labels, grid: grid_cells, places }
}

/// The position profile of Plasma screen `screen` in `activity` (D7, D12): each pair keeps its own positions.
pub fn profile_key(activity: &str, screen: u32) -> ProfileKey {
    ProfileKey { activity: activity.to_string(), screen }
}

/// A new name for a rename: not empty, no `/`, not `.` or `..`.
pub fn validate_name(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty() {
        Err("the name is empty")
    } else if name.contains('/') {
        Err("a name cannot contain /")
    } else if name == "." || name == ".." {
        Err("that name is reserved")
    } else {
        Ok(())
    }
}

/// Where a drag by `delta` px puts the items `moved`: each keeps its offset, and with `snap` lands on the nearest cell no
/// other icon holds (`grid::drop_at`). Returns (item index, new position) and records them in `positions`.
pub fn apply_move(layout: &Layout, items: &[Item], moved: &[usize], delta: (f64, f64), snap: bool, positions: &mut Positions) -> Vec<(usize, Pos)> {
    let Some(m) = layout.metrics else { return Vec::new() };
    let grid = m.grid();
    let mut others: HashSet<(i32, i32)> = (0..items.len()).filter(|i| !moved.contains(i)).filter_map(|i| layout.grid.get(i).copied()).collect();
    let mut out = Vec::new();
    for &i in moved {
        let (Some(&(c, r)), Some(item)) = (layout.places.get(i), items.get(i)) else { continue };
        let target = (c + delta.0 / m.w as f64, r + delta.1 / m.h as f64);
        let to = grid::drop_at(positions, &item.file_name, target, &others, grid, snap);
        others.insert(grid::cell_of(to));
        out.push((i, to));
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------------
// The GTK part

/// The running surfaces. `open` builds them; `close` removes every surface and stops the folder watch.
pub struct Desktop {
    shared: Rc<Shared>,
}

struct Shared {
    state: RefCell<State>,
    /// A relayout / a monitor sync / a settings reload is queued on idle (coalesced; never run from inside a GTK signal).
    relayout_queued: Cell<bool>,
    sync_queued: Cell<bool>,
    reload_queued: Cell<bool>,
}

struct State {
    opts: Options,
    conf: DesktopSettings,
    kde: KdeSettings,
    /// The Plasma containment the settings follow: (id, its `[General]` keys).
    containment: Option<Containment>,
    store: Store,
    /// The current activity's id (empty without kactivitymanagerd) and the profile it gives screen 0.
    activity: String,
    profile: ProfileKey,
    positions: Positions,
    items: Vec<Item>,
    /// In GDK's monitor order: the first one carries the items.
    surfaces: Vec<Surface>,
    /// Monitors waiting for a connector name, with their `notify::connector` handler.
    pending: Vec<(gdk::Monitor, glib::SignalHandlerId)>,
    monitors: Option<(gio::ListModel, glib::SignalHandlerId)>,
    /// Keeps the folder watch alive (dropped on close).
    source: Option<Box<dyn Any>>,
    /// The `desktop.conf` / appletsrc / kdeglobals watches.
    watchers: Vec<gio::FileMonitor>,
    activity_watch: Option<normandy_common::activities::Watch>,
    /// The files helper's client (None in read-only gio mode) and where created items go (D10, D11).
    files: Option<Rc<crate::ops::FilesClient>>,
    placements: Rc<crate::ops::Pending>,
    created_watch: Option<gio::SignalSubscription>,
    menu_watch: Option<gio::SignalSubscription>,
    /// The items the open menu is for, and the request counter.
    menu_items: Vec<usize>,
    menu_request: u32,
    icons: Rc<Icons>,
    input: input::State,
    /// The rename entry on show: (item file name, the entry).
    rename: Option<(String, gtk::Entry)>,
    /// The item list the selection indices refer to (to follow names when the list changes).
    names: Vec<String>,
    import_tried: bool,
    closed: bool,
}

struct Surface {
    monitor: gdk::Monitor,
    connector: String,
    window: gtk::Window,
    overlay: gtk::Overlay,
    area: gtk::DrawingArea,
    /// Where this surface's items are (empty on every surface but the primary one).
    layout: Layout,
    /// What the last log line said about this surface (logged again only when it changes).
    logged: String,
}

impl State {
    fn empty_ours(&self) -> bool {
        self.opts.whole_input || self.conf.general.empty_space == EmptySpace::Ours
    }

    fn input_cfg(&self) -> input::Cfg {
        input::Cfg {
            single_click: self.kde.single_click,
            double_click_ms: self.kde.double_click_ms as u64,
            locked: self.conf.icons.locked,
            rename_inline: self.conf.icons.rename_inline,
            empty_ours: self.empty_ours(),
            drag_threshold: 8.0,
        }
    }

    /// (the font's line height = Kirigami's gridUnit, the font's size in px) for the KDE UI font.
    fn font_metrics(&self, area: &gtk::DrawingArea) -> (i32, f64) {
        let dpi = if self.kde.font_dpi > 0.0 { self.kde.font_dpi } else { 96.0 };
        let font_px = self.kde.font_pt * dpi / 72.0;
        let mut desc = gtk::pango::FontDescription::new();
        desc.set_family(&self.kde.font_family);
        desc.set_absolute_size(font_px * gtk::pango::SCALE as f64);
        let m = area.pango_context().metrics(Some(&desc), None);
        let height = (m.ascent() + m.descent()) as f64 / gtk::pango::SCALE as f64;
        // no usable metrics: Noto Sans is about 1.36 times its size high
        let unit = if height >= 4.0 { height.round() } else { (font_px * 1.36).round() };
        (unit as i32, font_px)
    }
}

/// The settings now: `desktop.conf` over the matching Plasma containment (Plasma screen 0 and the current `activity`), the
/// KDE settings, and which containment that was.
fn read_settings(activity: &str) -> (DesktopSettings, KdeSettings, Option<Containment>) {
    let applets = plasma::read_appletsrc().map(|t| plasma::containments(&t)).unwrap_or_default();
    let containment = plasma::containment_for(&applets, 0, activity).map(|c| (c.id, c.general.clone()));
    let conf = DesktopSettings::resolve(&settings::load_conf(), containment.as_ref().map(|(_, g)| g));
    (conf, kde_settings::load(), containment)
}

impl Desktop {
    /// Starts watching the folder and puts a surface on every monitor (now and when one is plugged in later).
    pub fn open(opts: Options) -> Rc<Desktop> {
        normandy_common::draw::install_css();
        let activity = normandy_common::activities::current().unwrap_or_default();
        let (conf, kde, containment) = read_settings(&activity);
        let store = Store::load(&opts.state);
        let profile = profile_key(&activity, 0);
        let positions = store.profile(&profile);
        eprintln!(
            "normandy-desktop: folder {}, positions read from {} ({} stored), namespace {:?}, icons {} px, sort {}, input {}",
            opts.folder.display(),
            opts.state.display(),
            positions.len(),
            opts.namespace,
            conf.icons.icon_size,
            if conf.icons.sort_mode >= 0 { "by mode" } else { "manual" },
            if opts.whole_input || conf.general.empty_space == EmptySpace::Ours { "WHOLE surface" } else { "icons only (empty space goes to Plasma)" }
        );
        let folder = opts.folder.clone();
        let icons = normandy_common::icons::shared(&kde.icon_theme);
        let shared = Rc::new(Shared {
            state: RefCell::new(State {
                opts,
                conf,
                kde,
                containment,
                store,
                activity,
                profile,
                positions,
                items: Vec::new(),
                surfaces: Vec::new(),
                pending: Vec::new(),
                monitors: None,
                source: None,
                watchers: Vec::new(),
                activity_watch: None,
                files: None,
                placements: Rc::new(crate::ops::Pending::default()),
                created_watch: None,
                menu_watch: None,
                menu_items: Vec::new(),
                menu_request: 0,
                icons,
                input: input::State::default(),
                rename: None,
                names: Vec::new(),
                import_tried: false,
                closed: false,
            }),
            relayout_queued: Cell::new(false),
            sync_queued: Cell::new(false),
            reload_queued: Cell::new(false),
        });

        if let Some(display) = gdk::Display::default() {
            let list = display.monitors();
            let weak = Rc::downgrade(&shared);
            let id = list.connect_items_changed(move |_, _, _, _| queue_sync(&weak));
            shared.state.borrow_mut().monitors = Some((list, id));
        }
        // settings: our desktop.conf and Plasma's appletsrc, and KDE's own (single click, fonts, icon theme)
        let (w1, w2) = (Rc::downgrade(&shared), Rc::downgrade(&shared));
        let mut watchers = settings::watch(move || queue_reload(&w1));
        watchers.extend(kde_settings::watch(move || queue_reload(&w2)));
        shared.state.borrow_mut().watchers = watchers;
        // an activity switch swaps the profile and the settings (no new listing: the folder is the same)
        let w3 = Rc::downgrade(&shared);
        let activity_watch = normandy_common::activities::watch(move |id| {
            let Some(shared) = w3.upgrade() else { return };
            if let Ok(mut st) = shared.state.try_borrow_mut() {
                if st.activity != id {
                    eprintln!("normandy-desktop: activity switched");
                    st.profile = profile_key(&id, 0);
                    st.positions = st.store.profile(&st.profile);
                    st.activity = id;
                }
            }
            queue_reload(&w3);
        });
        shared.state.borrow_mut().activity_watch = activity_watch;

        // `open` calls back at once with the first list (no borrow is held here, so the callback may borrow)
        let weak = Rc::downgrade(&shared);
        // the KIO helper when it answers (backend auto / kio), else the read-only gio listing
        let pref = shared.state.borrow().conf.general.backend;
        let backend = normandy_common::files::select_backend(pref, pref != normandy_common::files::Backend::Gio && crate::source::kio::helper_answers());
        eprintln!("normandy-desktop: listing backend: {}", if backend == normandy_common::files::Backend::Kio { "kio (normandy-files)" } else { "gio (read-only)" });
        let source: Box<dyn Source> = if backend == normandy_common::files::Backend::Kio {
            shared.state.borrow_mut().files = crate::ops::FilesClient::new().map(Rc::new);
            watch_created(&shared);
            let st = shared.state.borrow();
            Box::new(crate::source::kio::KioSource {
                url: gio::File::for_path(&folder).uri().to_string(),
                options: normandy_common::files::OpenOptions {
                    show_hidden: st.conf.icons.show_hidden,
                    previews: st.conf.icons.previews,
                    preview_plugins: st.conf.icons.preview_plugins.clone(),
                    thumb_px: st.conf.icons.icon_size * 2,
                    sort_mode: -1,
                    sort_desc: false,
                    dirs_first: true,
                },
            })
        } else {
            Box::new(GioSource)
        };
        let source = source.open(
            &folder,
            Box::new(move |items, renames| {
                let Some(shared) = weak.upgrade() else { return };
                {
                    let mut st = shared.state.borrow_mut();
                    if st.closed {
                        return;
                    }
                    // a rename keeps the icon's place
                    for (old, new) in renames {
                        st.positions.rename(old, new);
                    }
                    st.items = items.to_vec();
                    let new_names: Vec<String> = st.items.iter().map(|i| i.file_name.clone()).collect();
                    let old_names = std::mem::replace(&mut st.names, new_names.clone());
                    st.input.remap(&old_names, &new_names);
                    eprintln!("normandy-desktop: {} items in the folder", st.items.len());
                }
                queue_relayout(&Rc::downgrade(&shared));
            }),
        );
        shared.state.borrow_mut().source = Some(source);
        sync_monitors(&shared);
        Rc::new(Desktop { shared })
    }

    /// Removes every surface, disconnects every handler and stops the folder watch. Safe to call twice.
    pub fn close(&self) {
        let mut st = self.shared.state.borrow_mut();
        if st.closed {
            return;
        }
        st.closed = true;
        st.source = None;
        st.watchers.clear();
        for (monitor, id) in st.pending.drain(..) {
            monitor.disconnect(id);
        }
        if let Some((list, id)) = st.monitors.take() {
            list.disconnect(id);
        }
        let surfaces: Vec<Surface> = std::mem::take(&mut st.surfaces);
        drop(st);
        // destroyed outside the borrow: destroy() may run handlers synchronously
        for s in surfaces {
            s.window.destroy();
        }
        eprintln!("normandy-desktop: surfaces closed");
    }
}

fn queue_sync(weak: &Weak<Shared>) {
    let Some(shared) = weak.upgrade() else { return };
    if shared.sync_queued.replace(true) {
        return;
    }
    let weak = weak.clone();
    glib::idle_add_local_once(move || {
        if let Some(shared) = weak.upgrade() {
            shared.sync_queued.set(false);
            sync_monitors(&shared);
        }
    });
}

fn queue_relayout(weak: &Weak<Shared>) {
    let Some(shared) = weak.upgrade() else { return };
    if shared.relayout_queued.replace(true) {
        return;
    }
    let weak = weak.clone();
    glib::idle_add_local_once(move || {
        if let Some(shared) = weak.upgrade() {
            shared.relayout_queued.set(false);
            relayout(&shared);
        }
    });
}

fn queue_reload(weak: &Weak<Shared>) {
    let Some(shared) = weak.upgrade() else { return };
    if shared.reload_queued.replace(true) {
        return;
    }
    let weak = weak.clone();
    glib::idle_add_local_once(move || {
        if let Some(shared) = weak.upgrade() {
            shared.reload_queued.set(false);
            reload_settings(&shared);
        }
    });
}

/// `desktop.conf`, the appletsrc or kdeglobals changed: resolve again and lay out again.
fn reload_settings(shared: &Rc<Shared>) {
    let activity = shared.state.try_borrow().map(|st| st.activity.clone()).unwrap_or_default();
    let (conf, kde, containment) = read_settings(&activity);
    {
        let Ok(mut st) = shared.state.try_borrow_mut() else {
            queue_reload(&Rc::downgrade(shared));
            return;
        };
        if st.closed {
            return;
        }
        if conf != st.conf || kde != st.kde {
            eprintln!("normandy-desktop: settings changed; laying out again");
        }
        st.icons = normandy_common::icons::shared(&kde.icon_theme);
        st.conf = conf;
        st.kde = kde;
        st.containment = containment;
    }
    queue_relayout(&Rc::downgrade(shared));
}

/// GDK's monitors in order, each with "has a connector".
fn present_monitors() -> Vec<(gdk::Monitor, bool)> {
    let Some(display) = gdk::Display::default() else { return Vec::new() };
    let list = display.monitors();
    (0..list.n_items())
        .filter_map(|i| list.item(i).and_downcast::<gdk::Monitor>())
        .map(|m| {
            let has = m.connector().is_some_and(|c| !c.is_empty());
            (m, has)
        })
        .collect()
}

/// One surface per monitor with a connector: new ones get a surface, gone ones lose theirs, connector-less ones are
/// watched until GDK names them (the panel's `sync_monitors`, plus that wait).
fn sync_monitors(shared: &Rc<Shared>) {
    let present = present_monitors();
    let (diff, removed) = {
        let Ok(mut st) = shared.state.try_borrow_mut() else {
            queue_sync(&Rc::downgrade(shared));
            return;
        };
        if st.closed {
            return;
        }
        let have: Vec<gdk::Monitor> = st.surfaces.iter().map(|s| s.monitor.clone()).collect();
        let diff = diff_monitors(&have, &present);
        let (gone, kept): (Vec<Surface>, Vec<Surface>) = st.surfaces.drain(..).partition(|s| diff.remove.contains(&s.monitor));
        st.surfaces = kept;
        // stop waiting for monitors that got their connector or went away; start waiting for new connector-less ones
        let (still, done): (Vec<_>, Vec<_>) = st.pending.drain(..).partition(|(m, _)| diff.pending.contains(m));
        for (m, id) in done {
            m.disconnect(id);
        }
        st.pending = still;
        for m in &diff.pending {
            if !st.pending.iter().any(|(p, _)| p == m) {
                eprintln!("normandy-desktop: a monitor has no connector name yet; waiting for it");
                let weak = Rc::downgrade(shared);
                let id = m.connect_connector_notify(move |_| queue_sync(&weak));
                st.pending.push((m.clone(), id));
            }
        }
        (diff, gone)
    };
    for s in removed {
        eprintln!("normandy-desktop: monitor {} went away; its surface is removed", s.connector);
        s.window.destroy();
    }
    // built outside the borrow: present() can run GTK handlers synchronously
    let opts = shared.state.borrow().opts.clone();
    let new: Vec<Surface> = diff.add.iter().map(|m| new_surface(shared, m, &opts)).collect();
    {
        let mut st = shared.state.borrow_mut();
        st.surfaces.extend(new);
        // Plasma's screen order (KWin's kde_output_order_v1, GDK's order as the fallback): surface 0 = Plasma screen 0, which
        // carries the items; docking an external screen that KWin puts first moves them there, as in Plasma
        let order = normandy_common::screens::plasma_order(&normandy_common::screens::gdk_connectors());
        st.surfaces.sort_by_key(|s| normandy_common::screens::screen_index(&order, &s.connector).unwrap_or(usize::MAX));
    }
    queue_relayout(&Rc::downgrade(shared));
}

fn new_surface(shared: &Rc<Shared>, monitor: &gdk::Monitor, opts: &Options) -> Surface {
    let connector = monitor.connector().map(|c| c.to_string()).unwrap_or_default();
    let window = gtk::Window::new();
    window.set_title(Some("Normandy Desktop"));
    // `normandy` = the shared transparent-window CSS (common::draw::install_css); no decorations, so GTK never sets an
    // input region of its own for client-side shadows
    window.add_css_class("normandy");
    window.set_decorated(false);
    window.init_layer_shell();
    window.set_namespace(Some(&opts.namespace));
    window.set_layer(Layer::Bottom);
    for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
        window.set_anchor(edge, true);
    }
    window.set_exclusive_zone(0);
    window.set_keyboard_mode(KeyboardMode::OnDemand);
    window.set_monitor(Some(monitor));

    let area = gtk::DrawingArea::new();
    area.add_css_class("normandy-area");
    area.set_hexpand(true);
    area.set_vexpand(true);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&area));
    window.set_child(Some(&overlay));

    let weak = Rc::downgrade(shared);
    area.set_draw_func(move |area, cr, _w, _h| {
        let Some(shared) = weak.upgrade() else { return };
        // never nested in our own borrows (GTK draws from the frame clock); if it ever were, skip this frame
        let Ok(st) = shared.state.try_borrow() else { return };
        draw(&st, area, cr);
    });
    // a new size (first allocation, output change, a panel's reserved space): new grid and input region
    let weak = Rc::downgrade(shared);
    area.connect_resize(move |_, _, _| queue_relayout(&weak));
    // the region needs the GdkSurface, which exists from the map on
    let weak = Rc::downgrade(shared);
    window.connect_map(move |_| queue_relayout(&weak));

    // pointer: every button, motion, leaving
    let click = gtk::GestureClick::new();
    click.set_button(0);
    let (weak, me) = (Rc::downgrade(shared), area.clone());
    click.connect_pressed(move |g, _n, x, y| {
        let button = match g.current_button() {
            1 => Button::Primary,
            2 => Button::Middle,
            3 => Button::Secondary,
            _ => return,
        };
        let mods = mods_of(g.current_event_state());
        input_event(&weak, &me, move |st, cfg, geo| st.on_press(cfg, geo, button, x, y, mods));
    });
    let (weak, me) = (Rc::downgrade(shared), area.clone());
    click.connect_released(move |g, _n, x, y| {
        let t = g.current_event_time() as u64;
        input_event(&weak, &me, move |st, cfg, geo| st.on_release(cfg, geo, x, y, t));
    });
    area.add_controller(click);

    // files dropped from Dolphin or another program (D11); a drop of our own icons is a move (the state machine)
    let target = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY | gdk::DragAction::MOVE | gdk::DragAction::LINK);
    let (weak, me) = (Rc::downgrade(shared), area.clone());
    target.connect_drop(move |t, value, x, y| handle_drop(&weak, &me, value, x, y, t.current_drop().map(|d| d.actions())));
    area.add_controller(target);

    let motion = gtk::EventControllerMotion::new();
    let (weak, me) = (Rc::downgrade(shared), area.clone());
    // a drag-move that leaves the surface becomes a real drag-and-drop out (D11): the selection as files for Dolphin
    motion.connect_leave(move |c| begin_drag_out(&weak, &me, c.current_event_device()));
    let (weak, me) = (Rc::downgrade(shared), area.clone());
    motion.connect_motion(move |_, x, y| input_event(&weak, &me, move |st, cfg, geo| st.on_motion(cfg, geo, x, y)));
    let (weak, me) = (Rc::downgrade(shared), area.clone());
    motion.connect_leave(move |_| input_event(&weak, &me, |st, _, _| st.on_leave()));
    area.add_controller(motion);

    let keys = gtk::EventControllerKey::new();
    let (weak, me) = (Rc::downgrade(shared), area.clone());
    keys.connect_key_pressed(move |_, keyval, _code, state| {
        let Some(key) = key_of(keyval) else { return glib::Propagation::Proceed };
        // while the rename entry is open the keys are the entry's (arrows, Delete, Ctrl+A ...)
        if weak.upgrade().is_some_and(|s| s.state.try_borrow().is_ok_and(|st| st.rename.is_some())) {
            return glib::Propagation::Proceed;
        }
        let mods = mods_of(state);
        input_event(&weak, &me, move |st, _, geo| st.on_key(geo, key, mods));
        glib::Propagation::Stop
    });
    window.add_controller(keys);
    let (weak, me) = (Rc::downgrade(shared), area.clone());
    window.connect_is_active_notify(move |w| {
        eprintln!("normandy-desktop: keyboard focus {}", if w.is_active() { "IN" } else { "OUT" });
        if !w.is_active() {
            input_event(&weak, &me, |st, _, _| st.on_focus_out());
        }
    });

    window.present();
    eprintln!("normandy-desktop: surface on {connector} (layer Bottom, namespace {:?})", opts.namespace);
    Surface { monitor: monitor.clone(), connector, window, overlay, area, layout: Layout::default(), logged: String::new() }
}

/// A drop of files on the desktop (D11): onto a folder or launcher icon, or onto the desktop itself, KIO's own drop menu
/// (Copy / Move / Link, its plugins) decides, through the helper's `Drop`; the drop cell is remembered so the new icon
/// appears where it was dropped. In read-only gio mode nothing is done.
fn handle_drop(weak: &Weak<Shared>, area: &gtk::DrawingArea, value: &glib::Value, x: f64, y: f64, actions: Option<gdk::DragAction>) -> bool {
    let Some(shared) = weak.upgrade() else { return false };
    let Ok(list) = value.get::<gdk::FileList>() else { return false };
    let urls: Vec<String> = list.files().iter().map(|f| f.uri().to_string()).collect();
    let (client, placements, dest, cell) = {
        let Ok(st) = shared.state.try_borrow() else { return false };
        let Some(s) = st.surfaces.first().filter(|s| s.area == *area) else { return false };
        let hit = s.layout.cells.iter().rposition(|c| c.contains(x, y));
        let target = match hit.and_then(|i| st.items.get(i)) {
            None => crate::ops::Target::Empty,
            Some(it) if it.is_dir => crate::ops::Target::Folder,
            Some(it) if it.file_name.ends_with(".desktop") => crate::ops::Target::Launcher,
            Some(_) => crate::ops::Target::File,
        };
        let dest = match (crate::ops::drop_meaning(false, target), hit.and_then(|i| st.items.get(i))) {
            (crate::ops::DropMeaning::IntoFolder | crate::ops::DropMeaning::OpenWith, Some(it)) => gio::File::for_path(&it.path).uri().to_string(),
            (crate::ops::DropMeaning::OntoDesktop, _) => gio::File::for_path(&st.opts.folder).uri().to_string(),
            _ => return false,
        };
        let cell = s.layout.metrics.map(|m| (x / m.w as f64, y / m.h as f64)).map(|(c, r)| (c.floor(), r.floor()));
        (st.files.clone(), st.placements.clone(), dest, cell.filter(|_| target == crate::ops::Target::Empty))
    };
    let Some(client) = client else {
        eprintln!("normandy-desktop: drop: file service not running (read-only gio mode; D19)");
        return false;
    };
    let args = glib::Variant::tuple_from_iter([
        "desktop".to_variant(),
        urls.to_variant(),
        dest.to_variant(),
        (x as i32).to_variant(),
        (y as i32).to_variant(),
        "".to_variant(),
        0u32.to_variant(),
        actions.map(|a| a.bits()).unwrap_or(1).to_variant(),
    ]);
    client.call("Drop", args, move |reply| {
        if let (Some(job), Some(cell)) = (reply.and_then(|r| r.get::<(String,)>()).map(|(j,)| j), cell) {
            placements.expect(&job, cell);
        }
    });
    true
}

/// The pointer left the surface while an icon was dragged: start a real drag with the selected files (uri-list and
/// `FileList`, no cut marker), and end our own drag-move. Best effort: a layer surface that is not the pointer's focus
/// any more may refuse (checked live, D11).
fn begin_drag_out(weak: &Weak<Shared>, area: &gtk::DrawingArea, device: Option<gdk::Device>) {
    let Some(shared) = weak.upgrade() else { return };
    let uris = {
        let Ok(st) = shared.state.try_borrow() else { return };
        if !st.input.is_dragging() || st.surfaces.first().map(|s| &s.area) != Some(area) {
            return;
        }
        st.input.selected().iter().filter_map(|&i| st.items.get(i)).map(|it| gio::File::for_path(&it.path).uri().to_string()).collect::<Vec<_>>()
    };
    let (Some(device), Some(surface)) = (device, area.native().and_then(|n| n.surface())) else { return };
    let files: Vec<gio::File> = uris.iter().map(|u| gio::File::for_uri(u)).collect();
    let list = gdk::FileList::from_array(&files);
    let providers = [
        gdk::ContentProvider::for_value(&list.to_value()),
        gdk::ContentProvider::for_bytes(crate::ops::MIME_URI_LIST, &glib::Bytes::from_owned(uris.iter().map(|u| format!("{u}\r\n")).collect::<String>().into_bytes())),
    ];
    let content = gdk::ContentProvider::new_union(&providers);
    if gdk::Drag::begin(&surface, &device, &content, gdk::DragAction::COPY | gdk::DragAction::MOVE | gdk::DragAction::LINK, 0.0, 0.0).is_some() {
        eprintln!("normandy-desktop: drag out started with {} file(s)", uris.len());
        input_event(weak, area, |st, _, _| st.on_focus_out());
    }
}

fn mods_of(state: gdk::ModifierType) -> Mods {
    Mods { ctrl: state.contains(gdk::ModifierType::CONTROL_MASK), shift: state.contains(gdk::ModifierType::SHIFT_MASK), alt: state.contains(gdk::ModifierType::ALT_MASK) }
}

fn key_of(key: gdk::Key) -> Option<Key> {
    Some(match key {
        gdk::Key::Up => Key::Up,
        gdk::Key::Down => Key::Down,
        gdk::Key::Left => Key::Left,
        gdk::Key::Right => Key::Right,
        gdk::Key::Home => Key::Home,
        gdk::Key::End => Key::End,
        gdk::Key::Return | gdk::Key::KP_Enter => Key::Return,
        gdk::Key::F2 => Key::F2,
        gdk::Key::F5 => Key::F5,
        gdk::Key::Delete | gdk::Key::KP_Delete => Key::Delete,
        gdk::Key::Escape => Key::Escape,
        other => Key::Char(other.to_unicode()?),
    })
}

/// Runs one input event on the primary surface (the first; the others hold no items): `f` gets the state machine, the
/// rules and where the items are, and returns the commands, which are executed after the borrow is released.
fn input_event(weak: &Weak<Shared>, area: &gtk::DrawingArea, f: impl FnOnce(&mut input::State, &input::Cfg, &input::Geo) -> Vec<Command>) {
    let Some(shared) = weak.upgrade() else { return };
    let cmds = {
        let Ok(mut st) = shared.state.try_borrow_mut() else { return };
        let st = &mut *st;
        if st.closed {
            return;
        }
        if st.surfaces.first().map(|s| &s.area) != Some(area) {
            return;
        }
        let cfg = st.input_cfg();
        let layout = &st.surfaces[0].layout;
        let geo = input::Geo { cells: &layout.cells, labels: &layout.labels, grid: &layout.grid };
        let cmds = f(&mut st.input, &cfg, &geo);
        // a drag follows the pointer outside the cells: the whole surface takes input while it lasts
        let dragging = st.input.is_dragging();
        let (w, ours) = (st.surfaces[0].window.clone(), st.empty_ours());
        apply_region(&w, &st.surfaces[0].layout, ours || dragging);
        cmds
    };
    run_commands(&shared, cmds);
}

/// Executes what the state machine asked for. In this read-only mode a command that would change a file only says so.
fn run_commands(shared: &Rc<Shared>, cmds: Vec<Command>) {
    for cmd in cmds {
        match cmd {
            Command::Redraw => redraw(shared),
            Command::Open(idx) => {
                let (client, rows): (_, Vec<(String, String)>) = {
                    let st = shared.state.borrow();
                    (st.files.clone(), idx.iter().filter_map(|&i| st.items.get(i)).map(|it| (it.path.clone(), it.file_name.clone())).collect())
                };
                if let Some(client) = client {
                    let token = gdk::Display::default().and_then(|d| d.app_launch_context().startup_notify_id(None::<&gio::AppInfo>, &[])).map(|t| t.to_string()).unwrap_or_default();
                    let urls: Vec<String> = rows.iter().map(|(p, _)| gio::File::for_path(p).uri().to_string()).collect();
                    client.open(&urls, &token);
                } else {
                    for (path, file_name) in rows {
                        open_item(&path, &file_name);
                    }
                }
            }
            Command::Move { items, delta, .. } => do_move(shared, &items, delta),
            Command::Rename(i) => start_rename(shared, i),
            Command::Menu { items, at } => popup_menu(shared, items, at),
            Command::Trash(ref idx) | Command::Delete(ref idx) | Command::Copy(ref idx) | Command::Cut(ref idx) | Command::Properties(ref idx) => {
                let (client, uris) = uris_of(shared, idx);
                let Some(client) = client else { return not_running(&cmd) };
                match cmd {
                    Command::Trash(_) => client.simple("Trash", &uris),
                    Command::Delete(_) => client.simple("Delete", &uris),
                    Command::Properties(_) => client.properties(&uris),
                    Command::Copy(_) => set_clipboard(&uris, false),
                    _ => set_clipboard(&uris, true),
                }
            }
            Command::Paste => paste(shared),
            Command::Undo => match shared.state.borrow().files.clone() {
                Some(c) => c.undo(),
                None => not_running(&cmd),
            },
            Command::Refresh => eprintln!("normandy-desktop: refresh: the folder is watched; nothing to do"),
        }
    }
}

fn not_running(cmd: &Command) {
    eprintln!("normandy-desktop: {cmd:?}: file service not running (read-only gio mode; D19)");
}

/// Right click: the helper shows the real KDE menu (D9). The clipboard's URLs go along (they decide whether Paste is
/// enabled; the Wayland clipboard is only readable here, while we hold the focus the right click gave us).
fn popup_menu(shared: &Rc<Shared>, idx: Vec<usize>, at: (f64, f64)) {
    let Some(client) = shared.state.borrow().files.clone() else { return eprintln!("normandy-desktop: menu: file service not running (read-only gio mode; D19)") };
    let Some(display) = gdk::Display::default() else { return };
    let weak = Rc::downgrade(shared);
    read_mimes(display.clipboard(), vec![crate::ops::MIME_URI_LIST], Default::default(), Box::new(move |got| {
        let Some(shared) = weak.upgrade() else { return };
        let clip = crate::ops::parse_clipboard(&|m| got.get(m).cloned()).map(|(u, _)| u).unwrap_or_default();
        let (uris, connector, folder, extras, request) = {
            let Ok(mut st) = shared.state.try_borrow_mut() else { return };
            st.menu_items = idx.clone();
            st.menu_request += 1;
            let uris: Vec<String> = idx.iter().filter_map(|&i| st.items.get(i)).map(|it| gio::File::for_path(&it.path).uri().to_string()).collect();
            let connector = st.surfaces.first().map(|s| s.connector.clone()).unwrap_or_default();
            (uris, connector, gio::File::for_path(&st.opts.folder).uri().to_string(), crate::menu::extras_json(&st.conf.icons), format!("menu{}", st.menu_request))
        };
        let ctx = glib::VariantDict::new(None);
        ctx.insert("clipboard_urls", clip);
        ctx.insert("clipboard_cut", false);
        ctx.insert("trash_link", false);
        ctx.insert("folder_url", folder);
        let args = glib::Variant::tuple_from_iter([
            request.to_variant(),
            "desktop".to_variant(),
            uris.to_variant(),
            (at.0 as i32).to_variant(),
            (at.1 as i32).to_variant(),
            connector.to_variant(),
            extras.to_variant(),
            ctx.end(),
        ]);
        client.call("PopupMenu", args, |_| {});
    }));
}

/// A menu entry that only the desktop can do (the helper reported its id): the commands go through `run_commands`, the
/// settings are written to `desktop.conf` (the watch re-resolves them), the settings modules are started.
fn on_menu_activated(shared: &Rc<Shared>, id: &str) {
    use crate::menu::Action;
    let idx = shared.state.borrow().menu_items.clone();
    match crate::menu::dispatch(id) {
        Action::Cut => run_commands(shared, vec![Command::Cut(idx)]),
        Action::Copy => run_commands(shared, vec![Command::Copy(idx)]),
        Action::Paste => run_commands(shared, vec![Command::Paste]),
        Action::Rename => idx.first().into_iter().for_each(|&i| start_rename(shared, i)),
        Action::Trash => run_commands(shared, vec![Command::Trash(idx)]),
        Action::Delete => run_commands(shared, vec![Command::Delete(idx)]),
        Action::Properties => run_commands(shared, vec![Command::Properties(idx)]),
        Action::Undo => run_commands(shared, vec![Command::Undo]),
        Action::EmptyTrash => {
            if let Some(c) = shared.state.borrow().files.clone() {
                c.call("EmptyTrash", glib::Variant::tuple_from_iter(Vec::<glib::Variant>::new()), |_| {});
            }
        }
        Action::SetIcons(key, value) => save_icons_key(key, &value),
        Action::ToggleIcons(key) => {
            let st = shared.state.borrow();
            let now = match key {
                "sortDesc" => st.conf.icons.sort_desc,
                "sortDirsFirst" => st.conf.icons.sort_dirs_first,
                "previews" => st.conf.icons.previews,
                _ => st.conf.icons.locked,
            };
            save_icons_key(key, if now { "false" } else { "true" });
        }
        Action::Spawn(argv) => match std::process::Command::new(&argv[0]).args(&argv[1..]).spawn() {
            Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
            Err(e) => eprintln!("normandy-desktop: could not start {}: {e}", argv[0]),
        },
        Action::Unknown => eprintln!("normandy-desktop: unknown menu entry {id:?}"),
    }
}

fn save_icons_key(key: &str, value: &str) {
    if let Err(e) = settings::save_key("Icons", key, value) {
        eprintln!("normandy-desktop: could not save desktop.conf: {e}");
    }
}

/// The helper's client and the `file://` URIs of items `idx`.
fn uris_of(shared: &Rc<Shared>, idx: &[usize]) -> (Option<Rc<crate::ops::FilesClient>>, Vec<String>) {
    let st = shared.state.borrow();
    (st.files.clone(), idx.iter().filter_map(|&i| st.items.get(i)).map(|it| gio::File::for_path(&it.path).uri().to_string()).collect())
}

/// Puts `uris` on the Wayland clipboard in every format Dolphin and KIO use (`ops::clipboard_formats`). The `desktop:/`
/// list is the same `file://` URLs for now (the helper resolves both).
fn set_clipboard(uris: &[String], cut: bool) {
    let Some(display) = gdk::Display::default() else { return };
    let providers: Vec<gdk::ContentProvider> =
        crate::ops::clipboard_formats(uris, uris, cut, true).into_iter().map(|(m, b)| gdk::ContentProvider::for_bytes(&m, &glib::Bytes::from_owned(b))).collect();
    if let Err(e) = display.clipboard().set_content(Some(&gdk::ContentProvider::new_union(&providers))) {
        eprintln!("normandy-desktop: could not set the clipboard: {e}");
    }
}

/// Reads `mimes` of the clipboard one after another into a map, then calls `done`.
fn read_mimes(clip: gdk::Clipboard, mimes: Vec<&'static str>, got: std::collections::HashMap<String, Vec<u8>>, done: Box<dyn FnOnce(std::collections::HashMap<String, Vec<u8>>)>) {
    let mut rest = mimes;
    let Some(mime) = rest.pop() else { return done(got) };
    let c2 = clip.clone();
    clip.read_async(&[mime], glib::Priority::DEFAULT, gio::Cancellable::NONE, move |r| {
        let next = move |mut got: std::collections::HashMap<String, Vec<u8>>, bytes: Option<Vec<u8>>| {
            if let Some(b) = bytes {
                got.insert(mime.to_string(), b);
            }
            read_mimes(c2, rest, got, done);
        };
        match r {
            Ok((stream, _)) => stream.read_bytes_async(1 << 20, glib::Priority::DEFAULT, gio::Cancellable::NONE, move |b| next(got, b.ok().map(|b| b.to_vec()))),
            Err(_) => next(got, None),
        }
    });
}

/// Paste: read the clipboard (uri-list, cut marker, the GTK format), and let KIO paste into the desktop folder.
fn paste(shared: &Rc<Shared>) {
    let (Some(display), Some(client)) = (gdk::Display::default(), shared.state.borrow().files.clone()) else { return not_running(&Command::Paste) };
    let dest = gio::File::for_path(&shared.state.borrow().opts.folder).uri().to_string();
    read_mimes(
        display.clipboard(),
        vec![crate::ops::MIME_GNOME, crate::ops::MIME_CUT, crate::ops::MIME_URI_LIST],
        Default::default(),
        Box::new(move |got| {
            let Some((urls, cut)) = crate::ops::parse_clipboard(&|m| got.get(m).cloned()) else { return eprintln!("normandy-desktop: paste: nothing to paste") };
            client.paste(&urls, cut, &dest, |_| {});
        }),
    );
}

/// Items a job created (`ItemsCreated`) take the cell of the drop that made them.
fn watch_created(shared: &Rc<Shared>) {
    let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
    let weak = Rc::downgrade(shared);
    let sub = conn.subscribe_to_signal(
        Some(normandy_common::files::SERVICE),
        Some(normandy_common::files::INTERFACE),
        Some("ItemsCreated"),
        Some(normandy_common::files::PATH),
        None,
        gio::DBusSignalFlags::NONE,
        move |s| {
            let (Some(shared), Some((job, _view, urls))) = (weak.upgrade(), s.parameters.get::<(String, String, Vec<String>)>()) else { return };
            {
                let Ok(mut st) = shared.state.try_borrow_mut() else { return };
                let st = &mut *st;
                let cols = st.surfaces.first().and_then(|s| s.layout.metrics).map(|m| m.cols).unwrap_or(1);
                let Some(places) = st.placements.take(&job, urls.len(), cols) else { return };
                for (url, place) in urls.iter().zip(places) {
                    if let Some(name) = gio::File::for_uri(url).basename().map(|b| b.to_string_lossy().into_owned()) {
                        st.positions.set(&name, place);
                    }
                }
                st.store.set_profile(&st.profile, st.positions.clone());
                if let Err(e) = st.store.save(&st.opts.state) {
                    eprintln!("normandy-desktop: could not save {}: {e}", st.opts.state.display());
                }
            }
            queue_relayout(&Rc::downgrade(&shared));
        },
    );
    shared.state.borrow_mut().created_watch = Some(sub);
    let weak = Rc::downgrade(shared);
    let menu = conn.subscribe_to_signal(
        Some(normandy_common::files::SERVICE),
        Some(normandy_common::files::INTERFACE),
        Some("MenuActivated"),
        Some(normandy_common::files::PATH),
        None,
        gio::DBusSignalFlags::NONE,
        move |s| {
            if let (Some(shared), Some((_request, id))) = (weak.upgrade(), s.parameters.get::<(String, String)>()) {
                on_menu_activated(&shared, &id);
            }
        },
    );
    shared.state.borrow_mut().menu_watch = Some(menu);
}

fn redraw(shared: &Rc<Shared>) {
    if let Ok(st) = shared.state.try_borrow() {
        for s in &st.surfaces {
            s.area.queue_draw();
        }
    }
}

/// Opens a file the way a double click does without KIO (gio-rs has no DesktopAppInfo without an extra crate): a
/// `.desktop` launcher goes through `xdg-open`, which on KDE runs KIO's own launcher logic (trust rules, TryExec);
/// anything else goes to the default application for its type. KIO's `OpenUrlJob` replaces both in D10. The
/// `xdg-open` child exits as soon as it has handed the launcher over, so nothing long-lived is spawned.
fn open_item(path: &str, file_name: &str) {
    let ctx = gdk::Display::default().map(|d| d.app_launch_context());
    let result = if file_name.ends_with(".desktop") {
        std::process::Command::new("xdg-open").arg(path).spawn().map(|mut c| drop(std::thread::spawn(move || c.wait()))).map_err(|e| e.to_string())
    } else {
        gio::AppInfo::launch_default_for_uri(&gio::File::for_path(path).uri(), ctx.as_ref()).map_err(|e| e.to_string())
    };
    match result {
        Ok(()) => eprintln!("normandy-desktop: opened {file_name:?}"),
        Err(e) => eprintln!("normandy-desktop: could not open {file_name:?}: {e}"),
    }
}

/// A drag ended: the moved items take their new places (stored in our state file). On a sorted desktop the first drag
/// switches `sortMode` to -1 (Plasma's `setUnsortedModeOnDrop`) after every icon was given the place it has now, so
/// nothing jumps.
fn do_move(shared: &Rc<Shared>, moved: &[usize], delta: (f64, f64)) {
    {
        let Ok(mut st) = shared.state.try_borrow_mut() else { return };
        let st = &mut *st;
        let Some(layout) = st.surfaces.first().map(|s| s.layout.clone()) else { return };
        let snap = st.conf.general.snap;
        if st.conf.icons.sort_mode >= 0 {
            for (item, place) in st.items.iter().zip(&layout.places) {
                st.positions.set(&item.file_name, *place);
            }
            st.conf.icons.sort_mode = -1;
            match settings::save_key("Icons", "sortMode", "-1") {
                Ok(()) => eprintln!("normandy-desktop: a drag on a sorted desktop: sortMode set to -1 (manual) in desktop.conf"),
                Err(e) => eprintln!("normandy-desktop: could not save desktop.conf: {e}"),
            }
        }
        let placed = apply_move(&layout, &st.items, moved, delta, snap, &mut st.positions);
        eprintln!("normandy-desktop: moved {} item(s)", placed.len());
        st.store.set_profile(&st.profile, st.positions.clone());
        if let Err(e) = st.store.save(&st.opts.state) {
            eprintln!("normandy-desktop: could not save {}: {e}", st.opts.state.display());
        }
    }
    queue_relayout(&Rc::downgrade(shared));
}

/// Puts a `gtk::Entry` over the label of item `i`. Enter commits (here: says the file service is not running, because
/// renaming goes through KIO only), Escape cancels.
fn start_rename(shared: &Rc<Shared>, i: usize) {
    let (entry, overlay) = {
        let Ok(mut st) = shared.state.try_borrow_mut() else { return };
        if st.rename.is_some() {
            return;
        }
        let (Some(item), Some(surface)) = (st.items.get(i).cloned(), st.surfaces.first()) else { return };
        let Some(label) = surface.layout.labels.get(i).copied() else { return };
        let entry = gtk::Entry::new();
        entry.set_text(&item.name);
        entry.set_halign(gtk::Align::Start);
        entry.set_valign(gtk::Align::Start);
        entry.set_margin_start(label.x as i32);
        entry.set_margin_top(label.y as i32);
        entry.set_width_request(label.w as i32);
        let overlay = surface.overlay.clone();
        st.rename = Some((item.file_name.clone(), entry.clone()));
        (entry, overlay)
    };
    overlay.add_overlay(&entry);
    entry.grab_focus();
    entry.select_region(0, -1);
    let (weak, e2, o2) = (Rc::downgrade(shared), entry.clone(), overlay.clone());
    entry.connect_activate(move |e| {
        let text = e.text().to_string();
        match validate_name(&text) {
            Ok(()) => {
                let target = weak.upgrade().and_then(|sh| {
                    let st = sh.state.borrow();
                    let name = st.rename.as_ref()?.0.clone();
                    let item = st.items.iter().find(|i| i.file_name == name)?;
                    Some((st.files.clone(), gio::File::for_path(&item.path).uri().to_string()))
                });
                match target {
                    Some((Some(client), url)) => client.rename(&url, &text),
                    _ => eprintln!("normandy-desktop: rename to {text:?}: file service not running (read-only gio mode; D19)"),
                }
                end_rename(&weak, &o2, &e2);
            }
            Err(why) => eprintln!("normandy-desktop: rename: {why}"),
        }
    });
    let keys = gtk::EventControllerKey::new();
    let (weak, e2, o2) = (Rc::downgrade(shared), entry.clone(), overlay);
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape {
            end_rename(&weak, &o2, &e2);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    entry.add_controller(keys);
}

fn end_rename(weak: &Weak<Shared>, overlay: &gtk::Overlay, entry: &gtk::Entry) {
    overlay.remove_overlay(entry);
    if let Some(shared) = weak.upgrade() {
        if let Ok(mut st) = shared.state.try_borrow_mut() {
            st.rename = None;
        }
        if let Some(window) = overlay.root().and_then(|r| r.downcast::<gtk::Window>().ok()) {
            GtkWindowExt::set_focus(&window, gtk::Widget::NONE);
        }
    }
}

/// New grid, places, icons and input region for every surface, then a redraw.
fn relayout(shared: &Rc<Shared>) {
    let Ok(mut st) = shared.state.try_borrow_mut() else {
        queue_relayout(&Rc::downgrade(shared));
        return;
    };
    if st.closed {
        return;
    }
    let st = &mut *st;
    let ours = st.empty_ours();
    // the surfaces are kept in GDK's monitor order (sync_monitors), so the first one is `primary_of`'s pick
    for index in 0..st.surfaces.len() {
        let primary = index == 0;
        let (w, h) = (st.surfaces[index].area.width(), st.surfaces[index].area.height());
        if w <= 0 || h <= 0 {
            // not allocated yet: the resize handler comes back
            st.surfaces[index].layout = Layout::default();
            continue;
        }
        let (unit, font_px) = st.font_metrics(&st.surfaces[index].area);
        let layout = if primary {
            compute_layout(&st.items, &st.conf.icons, st.conf.general.snap, &st.positions, unit, font_px, w, h)
        } else {
            Layout::default()
        };
        if primary && st.opts.import && !st.import_tried && !st.items.is_empty() {
            st.import_tried = true;
            let monitor = st.surfaces[index].monitor.geometry();
            try_import(st, &layout, &monitor);
            // the imported places count from now on
            let layout = compute_layout(&st.items, &st.conf.icons, st.conf.general.snap, &st.positions, unit, font_px, w, h);
            st.surfaces[index].layout = layout;
        } else {
            st.surfaces[index].layout = layout;
        }
        let s = &mut st.surfaces[index];
        apply_region(&s.window, &s.layout, ours || (primary && st.input.is_dragging()));
        let (cols, rows) = s.layout.metrics.map(|m| (m.cols, m.rows)).unwrap_or((0, 0));
        let line = format!("surface {}: {w}x{h} px, grid {cols}x{rows} cells, {} items{}", s.connector, s.layout.cells.len(), if primary { " (primary)" } else { "" });
        if line != s.logged {
            eprintln!("normandy-desktop: {line}");
            s.logged = line;
        }
        s.area.queue_draw();
    }
}

/// The one-time import of Plasma's positions for this containment (counts only are logged: the lists are the owner's).
fn try_import(st: &mut State, layout: &Layout, monitor: &gdk::Rectangle) {
    let Some((id, general)) = st.containment.clone() else { return };
    if st.store.is_imported(id) || !st.conf.general.follow_plasma {
        return;
    }
    let grids = general.get("positions").map(|v| plasma::parse_positions(v)).unwrap_or_default();
    let want = layout.metrics.map(|m| if st.conf.icons.arrangement == grid::Arrangement::Rows { m.cols } else { m.rows }).unwrap_or(1);
    let res = format!("{}x{}", monitor.width(), monitor.height());
    let picked = plasma::pick_grid(&grids, &res, general.get("lastResolution").map(String::as_str), want);
    let existing: HashSet<String> = st.items.iter().map(|i| i.file_name.clone()).collect();
    let imported = picked.map(|g| plasma::import(g, st.conf.icons.arrangement, &existing)).unwrap_or_default();
    eprintln!("normandy-desktop: import of containment {id}: {} resolutions, {} positions imported", grids.len(), imported.len());
    for item in &st.items {
        if let Some(p) = imported.get(&item.file_name) {
            st.positions.set(&item.file_name, p);
        }
    }
    st.store.mark_imported(id);
    st.store.set_profile(&st.profile, st.positions.clone());
    if let Err(e) = st.store.save(&st.opts.state) {
        eprintln!("normandy-desktop: could not save {}: {e}", st.opts.state.display());
    }
}

/// Hands the input region to the GdkSurface (the launcher's call, launcher/src/lib.rs `update_input_region`): the items'
/// cells, or the whole surface with `whole`.
fn apply_region(window: &gtk::Window, layout: &Layout, whole: bool) {
    let Some(surface) = window.surface() else { return };
    match input::region_rects(&layout.cells, whole) {
        None => surface.set_input_region(None),
        Some(rects) => {
            let rects: Vec<cairo::RectangleInt> = rects.iter().map(|r| cairo::RectangleInt::new(r.x.floor() as i32, r.y.floor() as i32, r.w.ceil() as i32 + 1, r.h.ceil() as i32 + 1)).collect();
            // an empty list makes an empty region: nothing takes input (all clicks pass through)
            surface.set_input_region(Some(&cairo::Region::create_rectangles(&rects)));
        }
    }
}

/// The cells, the selection card, the rubber band and, while dragging, the selection following the pointer.
fn draw(st: &State, area: &gtk::DrawingArea, cr: &Context) {
    let Some(s) = st.surfaces.iter().find(|s| s.area == *area) else { return };
    let scale = area.scale_factor().max(1) as f64;
    let font = st.kde.font_family.as_str();
    let drag = st.input.drag_delta();
    let pressed = st.input.pressed_item();
    let mut lifted = Vec::new();
    for (i, item) in st.items.iter().enumerate().take(s.layout.cells.len()) {
        let selected = st.input.selection.contains(&i);
        if drag.is_some() && selected {
            lifted.push(i);
            continue;
        }
        let state = CellState { hovered: st.input.hover == Some(i), pressed: pressed == Some(i), selected };
        view::draw_cell(cr, s.layout.cells[i], &s.layout.look, item, state, &st.icons, font, st.conf.general.labels, scale);
    }
    if let Some((dx, dy)) = drag {
        let _ = cr.save();
        cr.push_group();
        for i in lifted {
            let c = s.layout.cells[i];
            let state = CellState { hovered: false, pressed: false, selected: true };
            view::draw_cell(cr, FRect::new(c.x + dx, c.y + dy, c.w, c.h), &s.layout.look, &st.items[i], state, &st.icons, font, st.conf.general.labels, scale);
        }
        let _ = cr.pop_group_to_source();
        let _ = cr.paint_with_alpha(0.85);
        let _ = cr.restore();
    }
    if let Some(band) = st.input.band {
        view::draw_rubber_band(cr, band);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Icons as IconSettings;

    fn present(list: &[(&'static str, bool)]) -> Vec<(&'static str, bool)> {
        list.to_vec()
    }

    #[test]
    fn monitors_are_added_and_removed() {
        // start: two monitors with connectors, no surfaces
        let d = diff_monitors::<&str>(&[], &present(&[("eDP-1", true), ("DP-1", true)]));
        assert_eq!(d, MonitorDiff { add: vec!["eDP-1", "DP-1"], remove: vec![], pending: vec![] });
        // unplug DP-1
        let d = diff_monitors(&["eDP-1", "DP-1"], &present(&[("eDP-1", true)]));
        assert_eq!(d, MonitorDiff { add: vec![], remove: vec!["DP-1"], pending: vec![] });
        // nothing changed: nothing to do
        let d = diff_monitors(&["eDP-1"], &present(&[("eDP-1", true)]));
        assert_eq!(d, MonitorDiff { add: vec![], remove: vec![], pending: vec![] });
    }

    #[test]
    fn a_connector_that_appears_later_waits_then_gets_a_surface() {
        // just plugged in: GDK lists it, but without a connector name yet
        let d = diff_monitors(&["eDP-1"], &present(&[("eDP-1", true), ("HDMI-A-1", false)]));
        assert_eq!(d, MonitorDiff { add: vec![], remove: vec![], pending: vec!["HDMI-A-1"] });
        // the connector arrived
        let d = diff_monitors(&["eDP-1"], &present(&[("eDP-1", true), ("HDMI-A-1", true)]));
        assert_eq!(d, MonitorDiff { add: vec!["HDMI-A-1"], remove: vec![], pending: vec![] });
        // unplugged again before the connector came: neither added nor removed, and no longer pending
        let d = diff_monitors(&["eDP-1"], &present(&[("eDP-1", true)]));
        assert_eq!(d, MonitorDiff { add: vec![], remove: vec![], pending: vec![] });
        // a monitor that HAS a surface keeps it even without a connector
        let d = diff_monitors(&["eDP-1"], &present(&[("eDP-1", false)]));
        assert_eq!(d, MonitorDiff { add: vec![], remove: vec![], pending: vec![] });
    }

    #[test]
    fn the_first_monitor_carries_the_items_and_hands_them_over() {
        let order = ["DP-1", "eDP-1"];
        assert_eq!(primary_of(&order, &["eDP-1", "DP-1"]), Some("DP-1"));
        // the first one is gone (removed from the order and from the surfaces): the next takes over
        assert_eq!(primary_of(&["eDP-1"], &["eDP-1"]), Some("eDP-1"));
        // the first one has no surface yet (waiting for its connector): the next carries them meanwhile
        assert_eq!(primary_of(&order, &["eDP-1"]), Some("eDP-1"));
        assert_eq!(primary_of::<&str>(&order, &[]), None);
    }


    fn item(name: &str) -> Item {
        Item { name: name.into(), file_name: name.into(), ..Item::default() }
    }

    fn items(n: usize) -> Vec<Item> {
        (0..n).map(|i| item(&format!("f{i}"))).collect()
    }

    /// 32 px icons (index 1), manual, like the owner's 358.
    fn manual32() -> IconSettings {
        IconSettings { icon_size: 32, sort_mode: -1, ..IconSettings::default() }
    }

    #[test]
    fn a_manual_layout_flows_rows_into_plasma_cells() {
        let l = compute_layout(&items(15), &manual32(), true, &Positions::default(), 18, 13.0, 1280, 800);
        let m = l.metrics.unwrap();
        assert_eq!((m.cols, m.rows, m.w, m.h), (13, 10, 98, 80));
        // Rows: the first 13 fill the first row, the 14th starts the second
        assert_eq!(l.grid[0], (0, 0));
        assert_eq!(l.grid[12], (12, 0));
        assert_eq!(l.grid[13], (0, 1));
        assert_eq!(l.cells[13], FRect::new(0.0, 80.0, 98.0, 80.0));
        assert_eq!(l.cells.len(), 15);
        assert_eq!(l.labels.len(), 15);
        assert!(l.cells.iter().all(|c| c.x + c.w <= 1280.0 + 1e-9 && c.y + c.h <= 800.0 + 1e-9));
    }

    #[test]
    fn stored_places_are_kept_and_sorted_mode_ignores_them() {
        let mut stored = Positions::default();
        stored.set("f1", (5.0, 3.0));
        let l = compute_layout(&items(3), &manual32(), true, &stored, 18, 13.0, 1280, 800);
        assert_eq!(l.grid[1], (5, 3));
        assert_eq!(l.grid[0], (0, 0));
        assert_eq!(l.grid[2], (1, 0), "the next free cell after f0's");
        // a sorted desktop: by name, the stored place is ignored
        let sorted = IconSettings { sort_mode: 0, ..manual32() };
        let l = compute_layout(&items(3), &sorted, true, &stored, 18, 13.0, 1280, 800);
        assert_eq!(l.grid, [(0, 0), (1, 0), (2, 0)]);
    }

    #[test]
    fn nothing_to_lay_out_before_the_first_size() {
        let l = compute_layout(&items(2), &manual32(), true, &Positions::default(), 18, 13.0, 0, 0);
        assert_eq!(l.metrics.map(|m| (m.cols, m.rows)), Some((1, 1)));
        assert_eq!(l.cells.len(), 2, "both stack on the single cell, never lost");
    }

    #[test]
    fn a_drag_moves_items_by_the_same_offset_and_snaps() {
        let its = items(3);
        let l = compute_layout(&its, &manual32(), true, &Positions::default(), 18, 13.0, 1280, 800);
        let mut pos = Positions::default();
        // f0 and f1 dragged 2 cells right and 1 down (98 x 80 px per cell); a few px off snaps back
        let moved = apply_move(&l, &its, &[0, 1], (2.0 * 98.0 + 5.0, 80.0 - 4.0), true, &mut pos);
        assert_eq!(moved, [(0, (2.0, 1.0)), (1, (3.0, 1.0))]);
        assert_eq!(pos.get("f0"), Some((2.0, 1.0)));
        assert_eq!(pos.get("f2"), None, "an item that was not dragged is not stored");
        // dropped on f2's cell (2, 0): the nearest free cell instead
        let moved = apply_move(&l, &its, &[0], (2.0 * 98.0, 0.0), true, &mut pos);
        assert_ne!(moved[0].1, (2.0, 0.0));
        // without snap the place stays fractional
        let mut pos = Positions::default();
        let moved = apply_move(&l, &its, &[0], (49.0, 0.0), false, &mut pos);
        assert_eq!(moved[0].1, (0.5, 0.0));
    }

    #[test]
    fn rename_names_are_checked() {
        assert!(validate_name("notes.txt").is_ok());
        assert!(validate_name("日本語 name").is_ok());
        for bad in ["", "   ", "a/b", ".", ".."] {
            assert!(validate_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_activity_switch_swaps_profiles_and_keeps_both() {
        let mut store = Store::default();
        let (default_act, study) = (profile_key("aaaa-default", 0), profile_key("bbbb-study", 0));
        let mut p = Positions::default();
        p.set("f0", (3.0, 2.0));
        store.set_profile(&default_act, p.clone());
        // switching to an activity with nothing stored: an empty profile, the other one untouched
        assert!(store.profile(&study).is_empty());
        let mut q = Positions::default();
        q.set("f0", (1.0, 1.0));
        store.set_profile(&study, q.clone());
        assert_eq!(store.profile(&default_act), p);
        assert_eq!(store.profile(&study), q);
        // another screen of the same activity is a third profile
        assert!(store.profile(&profile_key("aaaa-default", 1)).is_empty());
        // and the file keeps all of them
        let again = Store::parse(&store.serialize());
        assert_eq!((again.profile(&default_act), again.profile(&study)), (p, q));
    }

    #[test]
    fn the_containment_follows_screen_and_activity() {
        let text = "[Containments][1]\nplugin=org.kde.plasma.folder\nlastScreen=0\nactivityId=a\n\n[Containments][2]\nplugin=org.kde.plasma.folder\nlastScreen=0\nactivityId=b\n\n[Containments][3]\nplugin=org.kde.plasma.folder\nlastScreen=1\nactivityId=a\n";
        let all = plasma::containments(text);
        let pick = |screen, act: &str| plasma::containment_for(&all, screen, act).map(|c| c.id);
        // laptop alone: screen 0 in each activity
        assert_eq!((pick(0, "a"), pick(0, "b")), (Some(1), Some(2)));
        // docked: the external screen is Plasma screen 0 and takes screen 0's containment, whatever its connector is
        let order = normandy_common::screens::reconcile(Some(vec!["DP-2".into(), "eDP-1".into()]), &["eDP-1".to_string(), "DP-2".to_string()]);
        assert_eq!(normandy_common::screens::screen_index(&order, "DP-2"), Some(0));
        assert_eq!(pick(normandy_common::screens::screen_index(&order, "eDP-1").unwrap() as i32, "a"), Some(3));
    }

    #[test]
    fn a_smaller_screen_clamps_the_places_but_never_changes_the_store() {
        let mut stored = Positions::default();
        stored.set("f0", (12.0, 9.0));
        let before = stored.clone();
        let small = compute_layout(&items(1), &manual32(), true, &stored, 18, 13.0, 400, 300);
        let m = small.metrics.unwrap();
        assert_eq!(small.grid[0], (m.cols - 1, m.rows - 1), "clamped onto the last cell");
        assert_eq!(stored, before, "what is shown is computed, the stored place is the owner's");
        // back on the big screen the icon is where it was left
        assert_eq!(compute_layout(&items(1), &manual32(), true, &stored, 18, 13.0, 1280, 800).grid[0], (12, 9));
    }
}
