//! The history panel (docs/plan-notifications.md section 7, step S4): the bell's popup, a plain list of the history
//! grouped by app, in **KDE's own plain look** (owner, 2026-11-22: not the media cards' look), coloured from the
//! user's KDE colour scheme (kdeglobals `[Colors:Window]`, `[Colors:Button]`, `[Colors:Selection]`)
//! and drawn in the KDE font. Nothing of card.rs is used: the panel is its own replaceable part.
//!
//! It is a FRONTEND of the server, like the cards (docs/roadmap.md "Principle: replaceable parts"): it knows the model
//! only through `frontend::Backend` (mirroring the documented D-Bus interface), opens on `ToggleHistory(output)`
//! (`Change::ToggleHistory`, the `HistoryToggleRequested` signal) and reports itself with `history_shown` (the
//! `HistoryPanel` property), which makes the popup cards move out of its way. The pure parts are in `panel::view`
//! (grouping, rows, geometry, hits, the toggle rule, the "ago" label).
//!
//! * Where: a layer-shell window anchored bottom-right, just above the panel near the bell (the cards' `PanelHeight`
//!   + `PanelGap` and `RightMargin`), on the output `ToggleHistory` named (else `[Cards] Output`, else the first one
//!   GDK lists). A rounded rectangle in the window colour with a 1 px border; as tall as its content, at most the
//!   output's height above the panel; the wheel scrolls it and a scrollbar shows when it overflows.
//! * Header: the "Do not disturb" switch on the left and the clear-all icon button (`edit-clear-history`) on the
//!   right = `ClearAll` (KDE's: everything not live). The switch (S5) is Plasma's: while off a click opens the
//!   durations menu (rows drawn over the list, `normandy_common::dnd_menu`: "For 1 hour" … "Until manually
//!   disabled"), choosing one is `set_dnd(true, until)`; while on a click is `set_dnd(false, 0)` (Plasma's
//!   `revokeInhibitions`). While on, Plasma's reason text sits under it ("Automatically ends: …", "While <app> is
//!   active (<reason>)", "Screens are mirrored", "Fullscreen app is focused").
//! * Focus (S5 fix): on `present()` GTK activates the new surface with a token it asks KWin for itself, and KWin
//!   refuses it ("not-granted-666", seen in the Wayland trace of scratch/notify-s5/focus-spike.sh): this process had
//!   no input. So the bell asks for a token with its click and sends `ToggleHistoryWithToken(output, token)`; the
//!   panel hands it to GTK (`set_startup_id`) before `present()`, and GTK activates the surface with it too (seen in
//!   the trace). That KWin then gives the focus is expected, not shown: no click could be injected, and a D-Bus-only
//!   open (no click) leaves even the launcher without focus. `HISTORY OPEN … token=granted|refused|none` tells.
//! * One section per app (research 3.4), newest first: the app's icon, name (· origin) and the relative time of its
//!   newest entry, a configure button when the app is configurable, and a close button (clear the whole group). Its
//!   entries are indented behind a thin vertical line: the summary in bold, the body wrapped, the image scaled, the
//!   files (`x-kde-urls`, icon and name; a click opens one with the default app), and the live action buttons while
//!   the sender is connected (a soft-expired entry keeps them; none in shadow mode, where plasmashell owns the
//!   outcomes). Each entry has its own close button (clear that entry; also a middle click); a click elsewhere on
//!   it runs its default action. KDE's collapsed-group rule (newest 2 + unread + jobs), "+N more" / "Show less".
//! * Jobs (S6): a running job sits at the top of its app's group with a progress bar under its text and Pause /
//!   Resume / Cancel; a finished one is an entry like a notification (KDE's "Copying (Finished)" and its text, Open /
//!   Open Containing Folder after a success). Clear does nothing to a running job (KDE: not closable).
//!   Thin separators between the groups.
//! * Read (research 4.10): opening marks the rows it shows read (`mark_read`, so the bell's count falls), expanding
//!   a group marks the newly shown ones; closing moves "last read" to now (`mark_all_read`) and folds the groups.
//! * Closing: Escape, a second `ToggleHistory`, or the focus going to another window (a click outside). The window
//!   asks for the keyboard (`KeyboardMode::OnDemand`) only while open: it is destroyed when it closes. A
//!   `ToggleHistory` right after a focus-loss close is the same bell click and is ignored (`view::toggle`).
//! * Inline reply (S4, 2026-11-30): an entry whose app offers a reply gets a Reply button (first, as on the cards); it
//!   turns into a text field above one Send button (the cards' `ReplyField` state machine: typing, Backspace, Enter
//!   sends, Escape cancels the field first and closes the panel the second time). `Backend::reply`, so only the sender
//!   hears it (`NotificationReplied`) and the entry goes. The panel already has the keyboard (OnDemand); like the
//!   cards, typing is plain key events (no input method).
//! * Rich text (b, i, u and links) is drawn through Pango since 2026-11-25; body links are clickable since the S4 gate.
//!
//! `--events` prints `HISTORY ...` lines (IDs and counts only, plan R8): `OPEN output groups=n rows=n marked=n
//! keyboard=..`, `CLOSE why`, `TOGGLE ignored`, `FOCUS gained|lost`, `CLICK what`, `URL id n opened|failed`,
//! `REFUSED id why`.

pub mod view;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gdk_pixbuf::Pixbuf;
use gtk::cairo::Context;
use gtk::prelude::*;
use gtk::{gdk, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use normandy_common::dnd_menu;
use normandy_common::draw::{draw_scaled_pixbuf, Align};
use normandy_common::kde_settings;
use normandy_common::text::{self, Text, TextStyle};

use crate::cards::reply::{Key as ReplyKey, Outcome as ReplyOutcome, ReplyField};
use crate::cards::{activation_token, app_icon, file_chip, icon, icon_theme, open_uri, picture, REPLY_PLACEHOLDER, REPLY_SUBMIT};
use crate::frontend::{Backend, HistoryItem};
use crate::links;
use crate::server::{now_ms, wall_ms, Change};
use crate::settings::{CardSettings, HistoryPanelSettings};
use view::{EntryGeom, GroupKey, Hit, Metrics, Placed, Row, PANEL_W};

/// Room kept free above the panel's top edge (from the output's top).
const TOP_ROOM: i32 = 24;
/// Body lines shown per entry at most (the rest ends in "…").
const MAX_BODY_LINES: usize = 8;
/// The tallest an entry's image is drawn.
const IMAGE_MAX_H: f64 = 140.0;
const ICON_PX: i32 = 32;
const RADIUS: f64 = 6.0;
/// The "action keys" of the two buttons the panel adds itself (an app's own keys never look like this: they have no colon).
const REPLY_OPEN_KEY: &str = "panel:reply";
const REPLY_SEND_KEY: &str = "panel:send";

// ---- the KDE colours and font ----

/// A colour of the KDE scheme (common's `draw::Rgb` has no Debug / PartialEq, which the tests need).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

fn set_source(cr: &Context, Rgb(r, g, b): Rgb, alpha: f64) {
    normandy_common::draw::set_source(cr, normandy_common::draw::Rgb(r, g, b), alpha);
}

/// The colours the panel uses, from the KDE colour scheme in kdeglobals (Breeze's values when a key is missing).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    /// `[Colors:Window] BackgroundNormal`: the panel's ground.
    pub window: Rgb,
    /// `[Colors:Window] ForegroundNormal`: text.
    pub text: Rgb,
    /// `[Colors:Window] ForegroundInactive`: the time, the switch's label, the thin lines.
    pub inactive: Rgb,
    /// `[Colors:Button] BackgroundNormal` / `ForegroundNormal`: the action buttons.
    pub button: Rgb,
    pub button_text: Rgb,
    /// `[Colors:Selection] BackgroundNormal`: hover, "+N more", the scrollbar.
    pub selection: Rgb,
}

impl Default for Colors {
    /// Breeze (light), KDE's default scheme.
    fn default() -> Self {
        Colors {
            window: Rgb(239, 240, 241),
            text: Rgb(35, 38, 39),
            inactive: Rgb(112, 125, 138),
            button: Rgb(252, 252, 252),
            button_text: Rgb(35, 38, 39),
            selection: Rgb(61, 174, 233),
        }
    }
}

/// "r,g,b" (KConfig's colour format) -> Rgb.
fn kde_rgb(v: &str) -> Option<Rgb> {
    let parts: Vec<u8> = v.split(',').map(|p| p.trim().parse::<u8>()).collect::<Result<_, _>>().ok()?;
    match parts[..] {
        [r, g, b] | [r, g, b, _] => Some(Rgb(r, g, b)),
        _ => None,
    }
}

impl Colors {
    /// The colours from kdeglobals texts, lowest priority first (the KConfig cascade: `/etc/xdg`, then the user's).
    pub fn from_texts(texts: &[String]) -> Self {
        let mut c = Colors::default();
        for text in texts {
            let g = kde_settings::parse_kconfig(text);
            let get = |group: &str, key: &str| g.get(group).and_then(|k| k.get(key)).and_then(|v| kde_rgb(v));
            let slots: [(&mut Rgb, &str, &str); 6] = [
                (&mut c.window, "Colors:Window", "BackgroundNormal"),
                (&mut c.text, "Colors:Window", "ForegroundNormal"),
                (&mut c.inactive, "Colors:Window", "ForegroundInactive"),
                (&mut c.button, "Colors:Button", "BackgroundNormal"),
                (&mut c.button_text, "Colors:Button", "ForegroundNormal"),
                (&mut c.selection, "Colors:Selection", "BackgroundNormal"),
            ];
            for (slot, group, key) in slots {
                if let Some(v) = get(group, key) {
                    *slot = v;
                }
            }
        }
        c
    }

    pub fn load() -> Self {
        let dirs = std::env::var("XDG_CONFIG_DIRS").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/etc/xdg".into());
        let mut files: Vec<std::path::PathBuf> = dirs.split(':').rev().map(|d| std::path::PathBuf::from(d).join("kdeglobals")).collect();
        files.push(glib::user_config_dir().join("kdeglobals"));
        let texts: Vec<String> = files.iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect();
        Self::from_texts(&texts)
    }
}

/// The KDE font (System Settings > Fonts, "General") in pixels: point size x dpi / 72 (96 dpi unless forced).
#[derive(Clone, Debug)]
struct Font {
    family: String,
    px: f64,
    small_px: f64,
}

impl Font {
    fn load() -> Self {
        let k = kde_settings::load();
        let dpi = if k.font_dpi > 0.0 { k.font_dpi } else { 96.0 };
        Font { family: k.font_family, px: k.font_pt * dpi / 72.0, small_px: k.small_pt * dpi / 72.0 }
    }
}

// ---- text, in the KDE font, shaped by Pango ----

/// The panel's own Rgb as `common::draw`'s (the text helper takes the latter).
fn common_rgb(Rgb(r, g, b): Rgb) -> normandy_common::draw::Rgb {
    normandy_common::draw::Rgb(r, g, b)
}

/// `s`'s advance width in the KDE font at `px` (Pango: spaces at run edges count, fallback fonts are included).
fn text_w(cr: &Context, font: &Font, px: f64, bold: bool, s: &str) -> f64 {
    Text::new(cr, &text::escape(s), &font.family, px, TextStyle { bold, ..Default::default() }, 4096.0).one_line().width()
}

/// One line of the KDE font at `px`, in logical pixels.
fn line_h(cr: &Context, font: &Font, px: f64) -> f64 {
    Text::new(cr, &text::escape("Mg"), &font.family, px, TextStyle::default(), 4096.0).line_height().max(1.0)
}

/// `s` drawn with its line's top at `y`, ellipsised to `max_w`; returns the drawn width.
#[allow(clippy::too_many_arguments)]
fn text(cr: &Context, font: &Font, px: f64, bold: bool, s: &str, x: f64, y: f64, max_w: f64, color: Rgb, alpha: f64) -> f64 {
    let t = Text::new(cr, &text::escape(s), &font.family, px, TextStyle { bold, ..Default::default() }, max_w).one_line();
    t.draw(cr, x, y, Some(Align::Left), common_rgb(color), alpha);
    t.width()
}

/// `s` broken at words into lines no wider than `w`, at most `max` (the last one ellipsised when cut).
fn wrap(cr: &Context, font: &Font, px: f64, s: &str, w: f64, max: usize) -> Vec<String> {
    let t = Text::new(cr, &text::escape(s), &font.family, px, TextStyle::default(), w).capped(max);
    let mut lines = t.line_texts();
    if t.is_ellipsized() {
        if let Some(last) = lines.last_mut() {
            while !last.is_empty() && text_w(cr, font, px, false, &format!("{last}\u{2026}")) > w {
                last.pop();
            }
            last.push('\u{2026}');
        }
    }
    lines
}

// ---- what is drawn ----

/// One shown entry, ready to draw.
struct EntryView {
    summary: String,
    /// The body's Pango layout (markup with its b/i/u styles and link spans), capped to `MAX_BODY_LINES`.
    body: Text,
    /// The body links' URLs, indexed by `links::Piece::link`.
    hrefs: Vec<String>,
    image: Option<Pixbuf>,
    files: Vec<(String, Option<Pixbuf>)>,
    buttons: Vec<String>,
    /// S4: the open reply field: (placeholder, what was typed).
    reply: Option<(String, String)>,
    /// S6: a running job's bar (0..1) and its label ("40% · 1.2 GiB of 3.0 GiB · …").
    progress: Option<(f64, String)>,
    geom: EntryGeom,
}

/// One group's header, ready to draw.
struct GroupView {
    icon: Option<Pixbuf>,
    name: String,
    ago: String,
    configurable: bool,
}

/// What the draw function needs (kept apart from the state, so drawing never borrows it).
#[derive(Default)]
struct Picture {
    rows: Vec<Placed>,
    groups: Vec<view::Group>,
    group_views: Vec<GroupView>,
    entries: HashMap<u32, EntryView>,
    clear_icon: Option<Pixbuf>,
    configure_icon: Option<Pixbuf>,
    scroll: f64,
    view_h: f64,
    hover: Hit,
    colors: Colors,
    font: Option<Font>,
    /// Do not disturb (S5): the switch's state, the reason text's lines, the header's height, and the durations
    /// menu's labels while it is open (empty: closed).
    dnd_on: bool,
    dnd_lines: Vec<String>,
    header_h: f64,
    menu: Vec<String>,
}

impl Picture {
    fn geoms(&self) -> HashMap<u32, EntryGeom> {
        self.entries.iter().map(|(id, e)| (*id, e.geom.clone())).collect()
    }
    fn hit(&self, x: f64, y: f64) -> Hit {
        let conf: Vec<bool> = self.group_views.iter().map(|g| g.configurable).collect();
        view::hit(&self.rows, &self.geoms(), &|gi| conf.get(gi).copied().unwrap_or(false), x, y + self.scroll)
    }
}

struct Open {
    window: gtk::Window,
    area: gtk::DrawingArea,
    output: String,
    max_h: i32,
    /// The IDs that were unread and newer than "last read" when the panel opened (view.rs: fresh is judged then).
    fresh: HashSet<u32>,
    expanded: HashSet<GroupKey>,
    items: Vec<HistoryItem>,
    /// The action key behind each button of each shown entry.
    keys: HashMap<u32, Vec<String>>,
    had_focus: bool,
    /// The durations menu while it is open: Plasma's choices, worked out when it opened.
    dnd_menu: Option<Vec<dnd_menu::Choice>>,
    /// S4: the entry whose reply field is open, and the field's state.
    reply: Option<(u32, ReplyField)>,
}

pub struct HistoryPanel {
    backend: Rc<dyn Backend>,
    cards_conf: CardSettings,
    conf: HistoryPanelSettings,
    log: bool,
    icons: gtk::IconTheme,
    open: RefCell<Option<Open>>,
    picture: Rc<RefCell<Picture>>,
    /// When the panel last closed by losing the focus (monotonic ms), for the toggle-bounce rule.
    focus_closed_at: Cell<Option<u64>>,
    sync_queued: Cell<bool>,
}

impl HistoryPanel {
    /// Starts the frontend on an initialised GTK: it waits for `ToggleHistory`.
    pub fn start(backend: Rc<dyn Backend>, cards_conf: CardSettings, conf: HistoryPanelSettings, log: bool) -> Result<Rc<Self>, glib::Error> {
        // The shared CSS (a transparent `.normandy` window, so the rounded corners show) and fonts; in shadow mode no
        // cards run to install them.
        normandy_common::draw::load_bundled_font();
        normandy_common::draw::install_css();
        let panel = Rc::new(HistoryPanel {
            backend,
            cards_conf,
            conf,
            log,
            icons: icon_theme(),
            open: RefCell::new(None),
            picture: Rc::new(RefCell::new(Picture::default())),
            focus_closed_at: Cell::new(None),
            sync_queued: Cell::new(false),
        });
        let weak = Rc::downgrade(&panel);
        // Never call the backend from inside its callback: queue the work on the main loop.
        panel.backend.subscribe(Box::new(move |change: Change| {
            let Some(p) = weak.upgrade() else { return };
            match change {
                Change::ToggleHistory { output, token } => {
                    let weak = Rc::downgrade(&p);
                    glib::idle_add_local_once(move || {
                        if let Some(p) = weak.upgrade() {
                            p.toggle(&output, &token);
                        }
                    });
                }
                Change::Added(_) | Change::Updated(_) | Change::Removed(_) | Change::Dnd => p.queue_sync(),
                _ => {}
            }
        }));
        Ok(panel)
    }

    fn say(&self, line: String) {
        if self.log {
            println!("{line}");
        }
    }

    fn queue_sync(self: &Rc<Self>) {
        if self.open.borrow().is_none() || self.sync_queued.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(p) = weak.upgrade() {
                p.sync_queued.set(false);
                p.sync();
            }
        });
    }

    /// `ToggleHistory(output)` / `ToggleHistoryWithToken(output, token)` (token "" = none).
    pub fn toggle(self: &Rc<Self>, output: &str, token: &str) {
        let ago = self.focus_closed_at.get().map(|t| now_ms().saturating_sub(t));
        // Read first: a borrow in the match itself would last into the arms, which borrow `open` mutably.
        let is_open = self.open.borrow().is_some();
        match view::toggle(is_open, ago) {
            view::Toggle::Close => self.close("toggle"),
            view::Toggle::Ignore => self.say("HISTORY TOGGLE ignored (it just closed on focus loss)".to_string()),
            view::Toggle::Open => self.open(output, token),
        }
    }

    /// The monitor named `output`, else `[Cards] Output`, else the first GDK lists.
    fn monitor(&self, output: &str) -> Option<gdk::Monitor> {
        let list = gdk::Display::default()?.monitors();
        let all: Vec<gdk::Monitor> = (0..list.n_items()).filter_map(|i| list.item(i).and_then(|o| o.downcast().ok())).collect();
        let by = |name: &str| all.iter().find(|m| !name.is_empty() && m.connector().as_deref() == Some(name)).cloned();
        by(output).or_else(|| by(&self.cards_conf.output)).or_else(|| all.first().cloned())
    }

    fn open(self: &Rc<Self>, output: &str, token: &str) {
        let Some(monitor) = self.monitor(output) else {
            self.say("HISTORY OPEN refused (no output)".to_string());
            return;
        };
        let connector = monitor.connector().map(|c| c.to_string()).unwrap_or_default();
        let bottom = self.cards_conf.panel_height + self.cards_conf.panel_gap;
        let max_h = (monitor.geometry().height() - bottom - TOP_ROOM).max(100);

        let window = gtk::Window::new();
        window.set_decorated(false);
        window.set_resizable(false);
        window.add_css_class("normandy");
        window.init_layer_shell();
        window.set_monitor(Some(&monitor));
        window.set_namespace(Some(&self.conf.namespace));
        window.set_layer(Layer::Overlay);
        // The keyboard only while open (it is destroyed when it closes): Escape. OnDemand, not Exclusive: the focus
        // must be able to leave, which is how a click outside closes it (as the launcher). The focus is meant to come
        // with the bell's activation token (module comment, "Focus").
        window.set_keyboard_mode(KeyboardMode::OnDemand);
        window.set_anchor(Edge::Bottom, true);
        window.set_anchor(Edge::Right, true);
        window.set_exclusive_zone(-1);
        window.set_margin(Edge::Bottom, bottom);
        window.set_margin(Edge::Right, self.cards_conf.right_margin);

        let area = gtk::DrawingArea::new();
        area.set_content_width(PANEL_W as i32);
        {
            let pic = Rc::clone(&self.picture);
            area.set_draw_func(move |_, cr, _, h| draw(cr, &pic.borrow(), h as f64));
        }
        self.connect_input(&area, &window);
        window.set_child(Some(&area));

        // Read the KDE colours and font at every open (a change in System Settings shows the next time).
        {
            let mut pic = self.picture.borrow_mut();
            *pic = Picture { colors: Colors::load(), font: Some(Font::load()), ..Picture::default() };
            pic.clear_icon = icon(&self.icons, "edit-clear-history", ICON_PX);
            pic.configure_icon = icon(&self.icons, "configure", ICON_PX);
        }
        let items = self.backend.history();
        let last_read = self.backend.last_read_ms();
        let fresh: HashSet<u32> =
            items.iter().filter(|it| view::is_fresh(it.read, it.updated_wall_ms.unwrap_or(it.wall_ms), last_read)).map(|it| it.id).collect();
        *self.open.borrow_mut() = Some(Open {
            window: window.clone(),
            area,
            output: connector.clone(),
            max_h,
            fresh,
            expanded: HashSet::new(),
            items,
            keys: HashMap::new(),
            had_focus: false,
            dnd_menu: None,
            reply: None,
        });
        let marked = self.sync();
        // The click's activation token: GTK's present() then activates the new surface with it
        // (gdk_toplevel_focus uses the startup id instead of asking KWin for a token of its own, which KWin refuses).
        // The Wayland trace (scratch/notify-s5/focus-spike.sh with a token) shows GTK's map still activating once with a
        // token of its own ("not-granted-666", refused) and then, in the same flush, with this one. That KWin's refusal
        // leaves the granted token usable is inferred (its refusal answer is a constant), not checked with a real click.
        if !token.is_empty() {
            window.set_startup_id(token);
        }
        window.present();
        // Without a token: if the focus has not come after a moment, ask again in two steps, None then OnDemand, so
        // the compositor sees a real change (the launcher's way back from a menu, launcher/src/lib.rs `menu_closed`).
        // (S4's attempt; the Wayland trace shows GTK's own token is refused, so this rarely helps.)
        if token.is_empty() {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || {
                let Some(p) = weak.upgrade() else { return };
                let Some(w) = p.open.borrow().as_ref().map(|o| o.window.clone()) else { return };
                if w.is_active() {
                    return;
                }
                p.say("HISTORY FOCUS asked again".to_string());
                w.set_keyboard_mode(KeyboardMode::None);
                glib::timeout_add_local_once(std::time::Duration::from_millis(30), move || {
                    if w.is_visible() {
                        w.set_keyboard_mode(KeyboardMode::OnDemand);
                        w.present();
                    }
                });
            });
        }
        self.backend.history_shown(&connector, PANEL_W as i32);
        let (groups, rows) = {
            let pic = self.picture.borrow();
            (pic.groups.len(), pic.rows.len())
        };
        self.say(format!(
            "HISTORY OPEN {connector} groups={groups} rows={rows} marked={marked} keyboard={:?} token={}",
            window.keyboard_mode(),
            // KWin answers a refused request with a "not-granted-…" token (seen in the Wayland trace).
            match token {
                "" => "none",
                t if t.starts_with("not-granted") => "refused",
                _ => "granted",
            }
        ));
    }

    fn close(self: &Rc<Self>, why: &str) {
        let Some(open) = self.open.borrow_mut().take() else { return };
        open.window.destroy();
        self.backend.history_shown(&open.output, 0);
        // research 4.10: closing moves "last read" to now (and the groups fold: `expanded` goes with `open`).
        self.backend.mark_all_read();
        *self.picture.borrow_mut() = Picture::default();
        self.focus_closed_at.set((why == "focus").then(now_ms));
        self.say(format!("HISTORY CLOSE {why}"));
    }

    /// Rebuilds the content from the backend; marks the rows newly shown read. Returns how many were marked.
    fn sync(self: &Rc<Self>) -> usize {
        let to_mark: Vec<u32> = {
            let mut guard = self.open.borrow_mut();
            let Some(open) = guard.as_mut() else { return 0 };
            open.items = self.backend.history();
            let last_read = self.backend.last_read_ms();
            let items: Vec<view::Item> = open
                .items
                .iter()
                .map(|it| {
                    let time = it.updated_wall_ms.unwrap_or(it.wall_ms);
                    view::Item {
                        id: it.id,
                        key: (it.n.app_name.clone(), it.n.desktop_entry.clone(), it.n.origin_name.clone()),
                        time,
                        read: it.read,
                        fresh: open.fresh.contains(&it.id) || view::is_fresh(it.read, time, last_read),
                        job_running: it.job_running,
                    }
                })
                .collect();
            let groups = view::groups(&items, &open.expanded);
            let shown_before: HashSet<u32> = self.picture.borrow().groups.iter().flat_map(|g| g.shown.iter().copied()).collect();
            let to_mark: Vec<u32> = view::to_mark_read(&groups, &items).into_iter().filter(|id| !shown_before.contains(id)).collect();

            // Measure and build what is drawn.
            let Ok(surface) = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 1, 1) else { return 0 };
            let Ok(cr) = Context::new(&surface) else { return 0 };
            let font = self.picture.borrow().font.clone().unwrap_or_else(Font::load);
            let allowed = self.backend.outcomes_allowed();
            let text_w_max = view::entry_text_w();
            let link_colour = {
                let c = self.picture.borrow().colors;
                (c.selection.0, c.selection.1, c.selection.2)
            };
            let mut entries = HashMap::new();
            open.keys.clear();
            // an entry that is gone (sent, cleared, its app left) takes its open field with it
            if open.reply.as_ref().is_some_and(|(rid, _)| !open.items.iter().any(|it| it.id == *rid)) {
                open.reply = None;
            }
            for it in open.items.iter().filter(|it| groups.iter().any(|g| g.shown.contains(&it.id))) {
                let spans = links::parse(&it.n.body);
                let markup = links::markup(&spans, link_colour);
                let body = Text::new(&cr, &markup, &font.family, font.px, TextStyle::default(), text_w_max).capped(MAX_BODY_LINES);
                let body_lh = body.line_height();
                let (hrefs, ranges) = links::link_targets(&spans);
                let link_boxes = body.link_boxes(&ranges);
                let image = picture(&it.n, &self.icons);
                let image_size = image.as_ref().map_or((0.0, 0.0), |p| {
                    let (w, h) = (p.width().max(1) as f64, p.height().max(1) as f64);
                    let k = (text_w_max / w).min(IMAGE_MAX_H / h).min(1.0);
                    (h * k, w * k)
                });
                let files: Vec<(String, Option<Pixbuf>)> = it.n.urls.iter().map(|u| file_chip(u, &self.icons)).collect();
                // The live buttons; none in shadow mode. S6: a job's are Pause / Resume / Cancel while it runs, Open after a
                // success. S4: Reply first when the app offers one; with its field open only the Send button (as on the cards).
                let replying = open.reply.as_ref().filter(|(rid, f)| *rid == it.id && f.is_open());
                let (mut buttons, mut keys): (Vec<String>, Vec<String>) =
                    if allowed { it.n.actions.buttons.iter().map(|(k, l)| (l.clone(), k.clone())).unzip() } else { (Vec::new(), Vec::new()) };
                if allowed && it.job.is_none() {
                    if let Some(label) = &it.n.actions.reply {
                        if replying.is_some() {
                            let send = if it.n.reply_submit_text.is_empty() { REPLY_SUBMIT } else { &it.n.reply_submit_text };
                            (buttons, keys) = (vec![send.to_string()], vec![REPLY_SEND_KEY.to_string()]);
                        } else {
                            buttons.insert(0, if label.is_empty() { "Reply".to_string() } else { label.clone() });
                            keys.insert(0, REPLY_OPEN_KEY.to_string());
                        }
                    }
                }
                let reply = replying.map(|(_, f)| {
                    (if it.n.reply_placeholder.is_empty() { REPLY_PLACEHOLDER.to_string() } else { it.n.reply_placeholder.clone() }, f.text().to_string())
                });
                // S6: a running job's progress bar, under its text (KDE's history shows the same JobItem as the popup).
                let progress = it.job.as_ref().and_then(|j| j.fraction.map(|f| (f, j.label.clone())));
                let mut geom = view::entry_geom(&Metrics {
                    line_h: body_lh,
                    has_summary: !it.n.summary.is_empty(),
                    body_lines: body.lines(),
                    image: image_size,
                    urls: files.len(),
                    buttons: buttons.len(),
                    progress: progress.is_some(),
                    reply: reply.is_some(),
                });
                let body_y = geom.body_y;
                geom.links = link_boxes
                    .iter()
                    .map(|b| (((view::ENTRY_X + b.x, body_y + b.y, b.width, b.height)), b.link))
                    .collect();
                open.keys.insert(it.id, keys);
                entries.insert(
                    it.id,
                    EntryView { summary: it.n.summary.clone(), body, hrefs, image, files, buttons, reply, progress, geom },
                );
            }
            let now = wall_ms();
            let use_24h = kde_settings::load().use_24h;
            let local = |ms: u64| {
                glib::DateTime::from_unix_local(ms as i64 / 1000)
                    .map(|d| (d.year(), d.month() as u32, d.day_of_month() as u32, d.hour() as u32, d.minute() as u32))
                    .unwrap_or((0, 0, 0, 0, 0))
            };
            let group_views: Vec<GroupView> = groups
                .iter()
                .map(|g| {
                    let newest = g.ids.first().and_then(|id| open.items.iter().find(|it| it.id == *id));
                    let (app, _, origin) = &g.key;
                    GroupView {
                        icon: newest.and_then(|it| app_icon(&it.n, &self.icons)),
                        name: if origin.is_empty() { app.clone() } else { format!("{app} \u{b7} {origin}") },
                        ago: newest.map(|it| view::ago_label(now, it.updated_wall_ms.unwrap_or(it.wall_ms), use_24h, &local)).unwrap_or_default(),
                        configurable: newest.is_some_and(|it| it.configurable) && (allowed || newest.is_some_and(|it| it.n.actions.settings.is_none())),
                    }
                })
                .collect();
            // S5: the switch's state and Plasma's reason text under it (up to 3 lines, in the small font).
            let info = self.backend.dnd();
            let has = |r: crate::dnd::Reason| info.status.reasons.contains(&r);
            let ends = |u: i64| view::relative_end(now, (u.max(0) as u64) * 1000, use_24h, &local);
            let label = view::dnd_label(info.status.on, info.status.until_unix, &info.apps, has(crate::dnd::Reason::Mirrored), has(crate::dnd::Reason::Fullscreen), &ends);
            let small = font.small_px.max(font.px * 0.85);
            let dnd_lines = if label.is_empty() { Vec::new() } else { wrap(&cr, &font, small, &label, view::DND_LABEL_W, 3) };
            let header_h = view::header_height(dnd_lines.len(), line_h(&cr, &font, small));
            let menu: Vec<String> = open.dnd_menu.as_ref().map(|m| m.iter().map(|c| c.label.to_string()).collect()).unwrap_or_default();
            let geoms: HashMap<u32, EntryGeom> = entries.iter().map(|(id, e): (&u32, &EntryView)| (*id, e.geom.clone())).collect();
            let rows = view::rows(&groups, &geoms, header_h);
            let content_h = view::content_height(&rows);
            // An open durations menu may reach below a short list: the window grows to hold it.
            let menu_bottom = if menu.is_empty() { 0.0 } else { (|(_, y, _, h): view::Rect| y + h + 6.0)(view::dnd_menu_frame(menu.len())) };
            let h = (content_h.max(menu_bottom).ceil() as i32).min(open.max_h);
            open.area.set_content_height(h);
            open.window.set_default_size(PANEL_W as i32, h);
            let mut pic = self.picture.borrow_mut();
            pic.dnd_on = info.status.on;
            pic.dnd_lines = dnd_lines;
            pic.header_h = header_h;
            pic.menu = menu;
            pic.view_h = h as f64;
            pic.scroll = view::clamp_scroll(pic.scroll, content_h, h as f64);
            pic.rows = rows;
            pic.groups = groups;
            pic.group_views = group_views;
            pic.entries = entries;
            pic.hover = Hit::None;
            open.area.queue_draw();
            to_mark
        };
        for id in &to_mark {
            let _ = self.backend.mark_read(*id);
        }
        to_mark.len()
    }

    fn connect_input(self: &Rc<Self>, area: &gtk::DrawingArea, window: &gtk::Window) {
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(self);
        motion.connect_motion(move |_, x, y| {
            if let Some(p) = weak.upgrade() {
                p.hover(Some((x, y)));
            }
        });
        let weak = Rc::downgrade(self);
        motion.connect_leave(move |_| {
            if let Some(p) = weak.upgrade() {
                p.hover(None);
            }
        });
        area.add_controller(motion);

        let click = gtk::GestureClick::new();
        click.set_button(0);
        let weak = Rc::downgrade(self);
        click.connect_released(move |g, _, x, y| {
            if let Some(p) = weak.upgrade() {
                p.clicked(g.current_button(), x, y);
            }
        });
        area.add_controller(click);

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let weak = Rc::downgrade(self);
        scroll.connect_scroll(move |_, _, dy| {
            if let Some(p) = weak.upgrade() {
                p.scroll(dy);
            }
            glib::Propagation::Stop
        });
        area.add_controller(scroll);

        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, keyval, _, state| {
            let Some(p) = weak.upgrade() else { return glib::Propagation::Proceed };
            // An open reply field takes the keys first (Escape cancels the field, not the panel).
            let ctrl = state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::META_MASK);
            let key = match keyval {
                gdk::Key::Escape => Some(ReplyKey::Escape),
                gdk::Key::Return | gdk::Key::KP_Enter => Some(ReplyKey::Enter),
                gdk::Key::BackSpace => Some(ReplyKey::Backspace),
                k if !ctrl => k.to_unicode().map(ReplyKey::Char),
                _ => None,
            };
            if let Some(key) = key {
                if p.reply_key(key) {
                    return glib::Propagation::Stop;
                }
            }
            if keyval != gdk::Key::Escape {
                return glib::Propagation::Proceed;
            }
            // Escape closes the durations menu first, as a menu does.
            if !p.close_dnd_menu() {
                p.close("escape");
            }
            glib::Propagation::Stop
        });
        window.add_controller(keys);

        // Like the launcher: the focus going to another window (a click outside) closes it.
        let weak = Rc::downgrade(self);
        window.connect_is_active_notify(move |w| {
            let Some(p) = weak.upgrade() else { return };
            let active = w.is_active();
            p.say(format!("HISTORY FOCUS {}", if active { "gained" } else { "lost" }));
            let had = {
                let mut guard = p.open.borrow_mut();
                let Some(open) = guard.as_mut() else { return };
                let had = open.had_focus;
                open.had_focus |= active;
                had
            };
            if !active && had {
                let weak = Rc::downgrade(&p);
                glib::idle_add_local_once(move || {
                    if let Some(p) = weak.upgrade() {
                        p.close("focus");
                    }
                });
            }
        });
    }

    fn area(&self) -> Option<gtk::DrawingArea> {
        self.open.try_borrow().ok()?.as_ref().map(|o| o.area.clone())
    }

    fn scroll(&self, dy: f64) {
        let Some(area) = self.area() else { return };
        // KDE's wheel step: WheelScrollLines (3) x 20 px per notch (common/src/kde_settings.rs).
        let step = kde_settings::load().wheel_scroll_lines * 20.0;
        let mut pic = self.picture.borrow_mut();
        let content_h = view::content_height(&pic.rows);
        pic.scroll = view::clamp_scroll(pic.scroll + dy * step, content_h, pic.view_h);
        area.queue_draw();
    }

    /// Closes the durations menu; false when it was not open.
    fn close_dnd_menu(self: &Rc<Self>) -> bool {
        let was = self.open.borrow_mut().as_mut().and_then(|o| o.dnd_menu.take()).is_some();
        if was {
            self.say("HISTORY DND menu closed".to_string());
            self.sync();
        }
        was
    }

    fn hover(&self, at: Option<(f64, f64)>) {
        let Some(area) = self.area() else { return };
        let mut pic = self.picture.borrow_mut();
        let menu_hit = |pic: &Picture, x: f64, y: f64| view::dnd_menu_hit(pic.menu.len(), x, y + pic.scroll).map(Hit::DndChoice);
        let hit = at.map_or(Hit::None, |(x, y)| if pic.menu.is_empty() { pic.hit(x, y) } else { menu_hit(&pic, x, y).unwrap_or(Hit::None) });
        if pic.hover != hit {
            pic.hover = hit;
            area.queue_draw();
        }
    }

    fn clicked(self: &Rc<Self>, button: u32, x: f64, y: f64) {
        // An open durations menu takes the click: a row chooses, anywhere else closes it (as a menu does).
        let (menu_n, scroll) = {
            let pic = self.picture.borrow();
            (pic.menu.len(), pic.scroll)
        };
        if menu_n > 0 {
            let row = if button == 1 { view::dnd_menu_hit(menu_n, x, y + scroll) } else { None };
            let menu = self.open.borrow_mut().as_mut().and_then(|o| o.dnd_menu.take()).unwrap_or_default();
            match row.and_then(|i| menu.get(i)) {
                Some(choice) => {
                    self.say(format!("HISTORY CLICK dnd-choice {:?} until={}", choice.label, choice.until_unix));
                    if let Err(e) = self.backend.set_dnd(true, choice.until_unix) {
                        eprintln!("normandy-notify: do not disturb not switched on: {e}");
                    }
                }
                None => self.say("HISTORY DND menu closed".to_string()),
            }
            self.sync();
            return;
        }
        let (hit, group_ids, group_key, newest) = {
            let pic = self.picture.borrow();
            let hit = pic.hit(x, y);
            let gi = match hit {
                Hit::GroupClose(gi) | Hit::GroupConfigure(gi) | Hit::Expand(gi) | Hit::Collapse(gi) => Some(gi),
                _ => None,
            };
            let g = gi.and_then(|gi| pic.groups.get(gi));
            (hit, g.map(|g| g.ids.clone()).unwrap_or_default(), g.map(|g| g.key.clone()), g.and_then(|g| g.ids.first().copied()))
        };
        // A middle click on an entry clears it, as KDE's close.
        let hit = match (button, hit) {
            (2, Hit::Entry(id) | Hit::Button(id, _) | Hit::Url(id, _) | Hit::Link(id, _)) => Hit::EntryClose(id),
            (1, h) | (2, h @ Hit::EntryClose(_)) => h,
            _ => return,
        };
        match hit {
            Hit::None => {}
            Hit::ClearAll => {
                self.say("HISTORY CLICK clear-all".to_string());
                self.backend.clear_all();
            }
            Hit::Dnd => match view::switch_click(self.backend.dnd().status.on) {
                view::SwitchClick::TurnOff => {
                    self.say("HISTORY CLICK dnd off".to_string());
                    if let Err(e) = self.backend.set_dnd(false, 0) {
                        eprintln!("normandy-notify: do not disturb not switched off: {e}");
                    }
                }
                view::SwitchClick::OpenMenu => {
                    // Plasma works the choices out from the moment its menu opens.
                    let choices = glib::DateTime::now_local().map(|now| dnd_menu::choices(&now)).unwrap_or_default();
                    self.say(format!("HISTORY CLICK dnd menu n={}", choices.len()));
                    if let Some(o) = self.open.borrow_mut().as_mut() {
                        o.dnd_menu = Some(choices);
                    }
                    self.sync();
                }
            },
            Hit::DndChoice(_) | Hit::Reply(_) => {}
            Hit::GroupClose(_) => {
                self.say(format!("HISTORY CLICK clear-group n={}", group_ids.len()));
                self.backend.clear(&group_ids);
            }
            Hit::GroupConfigure(_) => {
                if let Some(id) = newest {
                    self.configure(id);
                }
            }
            Hit::Expand(_) | Hit::Collapse(_) => {
                let expand = matches!(hit, Hit::Expand(_));
                if let (Some(key), Some(open)) = (group_key, self.open.borrow_mut().as_mut()) {
                    if expand {
                        open.expanded.insert(key);
                    } else {
                        open.expanded.remove(&key);
                    }
                }
                self.say(format!("HISTORY CLICK {}", if expand { "expand" } else { "collapse" }));
                self.sync();
            }
            Hit::EntryClose(id) => {
                self.say(format!("HISTORY CLICK {id} clear"));
                self.backend.clear(&[id]);
            }
            Hit::Button(id, i) => {
                let key = self.open.borrow().as_ref().and_then(|o| o.keys.get(&id).and_then(|k| k.get(i).cloned()));
                if let Some(key) = key {
                    self.invoke(id, &key);
                }
            }
            Hit::Entry(id) => {
                let has_default = self.open.borrow().as_ref().and_then(|o| o.items.iter().find(|it| it.id == id).map(|it| it.n.actions.default.is_some()));
                if has_default == Some(true) && self.backend.outcomes_allowed() {
                    self.invoke(id, "default");
                }
            }
            Hit::Url(id, i) => {
                if !self.backend.outcomes_allowed() {
                    return;
                }
                let Some((display, uri)) = self.open.borrow().as_ref().and_then(|o| {
                    let uri = o.items.iter().find(|it| it.id == id).and_then(|it| it.n.urls.get(i).cloned())?;
                    Some((WidgetExt::display(&o.window), uri))
                }) else {
                    return;
                };
                let opened = open_uri(&display, &uri);
                self.say(format!("HISTORY URL {id} {i} {}", if opened { "opened" } else { "failed" }));
                if opened {
                    if let Err(e) = self.backend.url_opened(id, true) {
                        self.say(format!("HISTORY REFUSED {id} {e:?}"));
                    }
                }
            }
            Hit::Link(id, i) => {
                // S4 gate: a body link opens its URL, not the entry's default action; not an x-kde-urls entry, so no
                // UrlOpened and nothing is cleared (owner, 2026-11-24).
                let Some((display, uri)) = self.open.borrow().as_ref().and_then(|o| {
                    let pic = self.picture.borrow();
                    let uri = pic.entries.get(&id).and_then(|e| e.hrefs.get(i).cloned())?;
                    Some((WidgetExt::display(&o.window), uri))
                }) else {
                    return;
                };
                if !links::scheme_allowed(&uri) {
                    self.say(format!("HISTORY LINK {id} {i} refused"));
                    return;
                }
                let opened = open_uri(&display, &uri);
                self.say(format!("HISTORY LINK {id} {i} {}", if opened { "opened" } else { "failed" }));
            }
        }
    }

    /// A key for the open reply field; false when none is open (the key is then not ours). Enter sends, Escape cancels.
    fn reply_key(self: &Rc<Self>, key: ReplyKey) -> bool {
        let outcome = {
            let mut guard = self.open.borrow_mut();
            let Some((id, field)) = guard.as_mut().and_then(|o| o.reply.as_mut()) else { return false };
            if !field.is_open() {
                return false;
            }
            (*id, field.key(key, false))
        };
        self.reply_outcome(outcome.0, outcome.1);
        true
    }

    /// What the field answered: send the text, or close the field; then redraw (the typed text is part of the entry's view).
    fn reply_outcome(self: &Rc<Self>, id: u32, outcome: ReplyOutcome) {
        match outcome {
            ReplyOutcome::Nothing => {}
            ReplyOutcome::Send(text) => {
                if let Some(o) = self.open.borrow_mut().as_mut() {
                    o.reply = None;
                }
                // (the text itself is never logged: plan R8)
                self.say(format!("HISTORY REPLY {id} sent"));
                if let Err(e) = self.backend.reply(id, &text) {
                    self.say(format!("HISTORY REFUSED {id} {e:?}"));
                }
            }
            ReplyOutcome::Cancelled => {
                if let Some(o) = self.open.borrow_mut().as_mut() {
                    o.reply = None;
                }
                self.say(format!("HISTORY REPLY {id} cancelled"));
            }
        }
        self.sync();
    }

    /// The Reply button: the field opens on that entry (a field open elsewhere closes). The Send button: send what was typed.
    fn reply_button(self: &Rc<Self>, id: u32, key: &str) {
        if key == REPLY_OPEN_KEY {
            if let Some(o) = self.open.borrow_mut().as_mut() {
                let mut field = ReplyField::new(false);
                field.open();
                field.focus(true);
                o.reply = Some((id, field));
            }
            self.say(format!("HISTORY REPLY {id} open"));
            self.sync();
        } else {
            let outcome = self.open.borrow_mut().as_mut().and_then(|o| o.reply.as_mut()).filter(|(rid, _)| *rid == id).map(|(_, f)| f.submit(false));
            if let Some(outcome) = outcome {
                self.reply_outcome(id, outcome);
            }
        }
    }

    fn invoke(self: &Rc<Self>, id: u32, key: &str) {
        if key == REPLY_OPEN_KEY || key == REPLY_SEND_KEY {
            return self.reply_button(id, key);
        }
        let Some((display, entry)) = self.open.borrow().as_ref().and_then(|o| {
            let it = o.items.iter().find(|it| it.id == id)?;
            Some((WidgetExt::display(&o.window), it.n.desktop_entry.clone()))
        }) else {
            return;
        };
        let token = activation_token(&display, &entry);
        self.say(format!("HISTORY CLICK {id} {key} token={}", if token.is_empty() { "none" } else { "yes" }));
        if let Err(e) = self.backend.invoke_action(id, key, &token) {
            self.say(format!("HISTORY REFUSED {id} {e:?}"));
        }
    }

    /// The configure button (research 3.2 `configure`): the app's own `settings` action when it has one, else KDE's
    /// notification settings for that app (`systemsettings kcm_notifications --args "--desktop-entry <entry>"`),
    /// started with GDK's launch context (an activation token on Wayland). The settings app is not tied to our
    /// lifetime, on purpose: it is the user's window.
    fn configure(self: &Rc<Self>, id: u32) {
        let Some((display, has_settings, entry)) = self.open.borrow().as_ref().and_then(|o| {
            let it = o.items.iter().find(|it| it.id == id)?;
            let entry = if it.resolved_entry.is_empty() { it.n.desktop_entry.clone() } else { it.resolved_entry.clone() };
            Some((WidgetExt::display(&o.window), it.n.actions.settings.is_some(), entry))
        }) else {
            return;
        };
        if has_settings && self.backend.outcomes_allowed() {
            self.invoke(id, "settings");
            return;
        }
        let mut cmd = "systemsettings kcm_notifications".to_string();
        if !entry.is_empty() {
            let args = format!("--desktop-entry {entry}");
            cmd.push_str(&format!(" --args {}", glib::shell_quote(args).to_string_lossy()));
        }
        let launched = gtk::gio::AppInfo::create_from_commandline(&cmd, Some("System Settings"), gtk::gio::AppInfoCreateFlags::NONE)
            .and_then(|app| app.launch(&[], Some(&display.app_launch_context())));
        self.say(format!("HISTORY CLICK {id} configure {}", if launched.is_ok() { "systemsettings" } else { "failed" }));
    }
}

// ---- drawing ----

fn rounded(cr: &Context, (x, y, w, h): view::Rect, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -std::f64::consts::FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
    cr.arc(x + r, y + r, r, std::f64::consts::PI, 1.5 * std::f64::consts::PI);
    cr.close_path();
}

fn fill(cr: &Context, r: view::Rect, radius: f64, color: Rgb, alpha: f64) {
    let _ = cr.save();
    set_source(cr, color, alpha);
    rounded(cr, r, radius);
    let _ = cr.fill();
    let _ = cr.restore();
}

fn stroke(cr: &Context, (x, y, w, h): view::Rect, radius: f64, color: Rgb, alpha: f64) {
    let _ = cr.save();
    set_source(cr, color, alpha);
    cr.set_line_width(1.0);
    rounded(cr, (x + 0.5, y + 0.5, w - 1.0, h - 1.0), radius);
    let _ = cr.stroke();
    let _ = cr.restore();
}

fn fitted(cr: &Context, pix: &Pixbuf, (x, y, w, h): view::Rect) {
    let (pw, ph) = (pix.width().max(1) as f64, pix.height().max(1) as f64);
    let k = (w / pw).min(h / ph);
    draw_scaled_pixbuf(cr, pix, x + (w - pw * k) / 2.0, y + (h - ph * k) / 2.0, pw * k, ph * k);
}

/// The ✕ of a close button, in `color`.
fn cross(cr: &Context, (x, y, w, h): view::Rect, color: Rgb) {
    let (cx, cy, s) = (x + w / 2.0, y + h / 2.0, 4.0);
    let _ = cr.save();
    set_source(cr, color, 1.0);
    cr.set_line_width(1.3);
    cr.move_to(cx - s, cy - s);
    cr.line_to(cx + s, cy + s);
    cr.move_to(cx + s, cy - s);
    cr.line_to(cx - s, cy + s);
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// A flat tool button: highlighted in the selection colour while hovered.
fn hover_box(cr: &Context, r: view::Rect, hovered: bool, c: &Colors) {
    if hovered {
        fill(cr, r, 3.0, c.selection, 0.25);
        stroke(cr, r, 3.0, c.selection, 0.8);
    }
}

fn draw(cr: &Context, pic: &Picture, height: f64) {
    let Some(font) = &pic.font else { return };
    let c = &pic.colors;
    let w = PANEL_W;
    // The window: a rounded rectangle in the window colour with a 1 px border.
    fill(cr, (0.0, 0.0, w, height), RADIUS, c.window, 1.0);
    stroke(cr, (0.0, 0.0, w, height), RADIUS, c.inactive, 0.45);
    let _ = cr.save();
    rounded(cr, (1.0, 1.0, w - 2.0, height - 2.0), RADIUS);
    cr.clip();
    cr.translate(0.0, -pic.scroll);
    let (px, small) = (font.px, font.small_px.max(font.px * 0.85));
    for p in &pic.rows {
        if p.y + p.h < pic.scroll || p.y > pic.scroll + height {
            continue;
        }
        let _ = cr.save();
        cr.translate(0.0, p.y);
        match p.row {
            Row::Header => {
                // The do-not-disturb switch (a Plasma Switch: the track in the selection colour and the knob on the
                // right while on), its label, and while on the reason text under it.
                let (x, y, _, h) = view::DND_RECT;
                let track = (x, y + 3.0, 30.0, h - 6.0);
                let r = (h - 6.0) / 2.0;
                let (track_color, track_alpha) = if pic.dnd_on { (c.selection, 1.0) } else { (c.inactive, 0.35) };
                fill(cr, track, r, track_color, track_alpha);
                if pic.hover == Hit::Dnd {
                    stroke(cr, track, r, c.selection, 1.0);
                }
                let _ = cr.save();
                set_source(cr, c.button, 1.0);
                let knob_x = if pic.dnd_on { x + 30.0 - r } else { x + r };
                cr.arc(knob_x, y + h / 2.0, r - 1.5, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
                let _ = cr.restore();
                let label_color = if pic.dnd_on { c.text } else { c.inactive };
                text(cr, font, px, false, "Do not disturb", x + 38.0, y + (h - line_h(cr, font, px)) / 2.0, 110.0, label_color, 1.0);
                let lh = line_h(cr, font, small);
                for (i, line) in pic.dnd_lines.iter().enumerate() {
                    text(cr, font, small, false, line, view::DND_LABEL_X, view::HEADER_H - 6.0 + i as f64 * lh, view::DND_LABEL_W, c.inactive, 1.0);
                }
                hover_box(cr, view::CLEAR_ALL_RECT, pic.hover == Hit::ClearAll, c);
                let (cx, cy, cw, ch) = view::CLEAR_ALL_RECT;
                match &pic.clear_icon {
                    Some(icon) => fitted(cr, icon, (cx + 5.0, cy + 4.0, cw - 10.0, ch - 8.0)),
                    None => cross(cr, view::CLEAR_ALL_RECT, c.text),
                }
            }
            Row::Empty => {
                let msg = "No unread notifications";
                let tw = text_w(cr, font, px, false, msg);
                text(cr, font, px, false, msg, (w - tw) / 2.0, 20.0, w, c.inactive, 1.0);
            }
            Row::Group(gi) => {
                if let Some(gv) = pic.group_views.get(gi) {
                    draw_group(cr, pic, font, gi, gv);
                }
            }
            Row::Entry { id, .. } => {
                if let Some(e) = pic.entries.get(&id) {
                    draw_entry(cr, pic, font, id, e, p.h);
                }
            }
            Row::More(gi) | Row::Less(gi) => {
                let hovered = matches!(pic.hover, Hit::Expand(g) | Hit::Collapse(g) if g == gi);
                let label = match (p.row, pic.groups.get(gi)) {
                    (Row::More(_), Some(g)) => format!("{} more", g.hidden()),
                    _ => "Show fewer".to_string(),
                };
                let y = (p.h - line_h(cr, font, small)) / 2.0;
                let lw = text(cr, font, small, false, &label, view::ENTRY_X, y, w - view::ENTRY_X - 12.0, c.selection, 1.0);
                if hovered {
                    fill(cr, (view::ENTRY_X, y + line_h(cr, font, small) - 2.0, lw, 1.0), 0.0, c.selection, 1.0);
                }
            }
            Row::Separator => {
                if p.y + p.h < view::content_height(&pic.rows) {
                    fill(cr, (12.0, (p.h / 2.0).floor(), w - 24.0, 1.0), 0.0, c.inactive, 0.3);
                }
            }
        }
        let _ = cr.restore();
    }
    // The durations menu over everything (content coordinates, like the header it hangs from).
    if !pic.menu.is_empty() {
        let frame = view::dnd_menu_frame(pic.menu.len());
        fill(cr, (frame.0 + 2.0, frame.1 + 3.0, frame.2, frame.3), 4.0, Rgb(0, 0, 0), 0.18);
        fill(cr, frame, 4.0, c.window, 1.0);
        stroke(cr, frame, 4.0, c.inactive, 0.6);
        for (i, (label, r)) in pic.menu.iter().zip(view::dnd_menu_rects(pic.menu.len())).enumerate() {
            if pic.hover == Hit::DndChoice(i) {
                fill(cr, (r.0 + 3.0, r.1, r.2 - 6.0, r.3), 3.0, c.selection, 0.35);
            }
            text(cr, font, px, false, label, r.0 + 12.0, r.1 + (r.3 - line_h(cr, font, px)) / 2.0, r.2 - 24.0, c.text, 1.0);
        }
    }
    let _ = cr.restore();
    // The scrollbar, when the list overflows.
    if let Some((y, h)) = view::scroll_thumb(pic.scroll, view::content_height(&pic.rows), height) {
        fill(cr, (w - 7.0, y + 3.0, 4.0, h - 6.0), 2.0, c.inactive, 0.6);
    }
}

/// One group's header line: icon, name, the "ago" time, configure (when configurable), close.
fn draw_group(cr: &Context, pic: &Picture, font: &Font, gi: usize, gv: &GroupView) {
    let (c, hover, px) = (&pic.colors, pic.hover, font.px);
    let small = font.small_px.max(font.px * 0.85);
    {
                if let Some(icon) = &gv.icon {
                    fitted(cr, icon, view::GROUP_ICON_RECT);
                }
                let right_end = if gv.configurable { view::GROUP_CONFIGURE_RECT.0 } else { view::GROUP_CLOSE_RECT.0 } - 8.0;
                let y = (view::GROUP_H - line_h(cr, font, px)) / 2.0;
                let ago_w = text_w(cr, font, small, false, &gv.ago);
                let name_w = text(cr, font, px, false, &gv.name, 34.0, y, (right_end - 34.0 - ago_w - 10.0).max(20.0), c.text, 1.0);
                let ys = (view::GROUP_H - line_h(cr, font, small)) / 2.0;
                text(cr, font, small, false, &gv.ago, 34.0 + name_w + 10.0, ys, ago_w + 1.0, c.inactive, 1.0);
                if gv.configurable {
                    hover_box(cr, view::GROUP_CONFIGURE_RECT, hover == Hit::GroupConfigure(gi), c);
                    let (x, y, w2, h2) = view::GROUP_CONFIGURE_RECT;
                    if let Some(icon) = &pic.configure_icon {
                        fitted(cr, icon, (x + 4.0, y + 3.0, w2 - 8.0, h2 - 6.0));
                    }
                }
                hover_box(cr, view::GROUP_CLOSE_RECT, hover == Hit::GroupClose(gi), c);
                cross(cr, view::GROUP_CLOSE_RECT, c.text);
    }
}

/// One entry, indented behind the thin vertical line: summary (bold), body, close, image, files, buttons.
fn draw_entry(cr: &Context, pic: &Picture, font: &Font, id: u32, e: &EntryView, row_h: f64) {
    let (c, px) = (&pic.colors, font.px);
    {
                let g = &e.geom;
                // the thin vertical line on the left of a group's entries (KDE)
                fill(cr, (view::ENTRY_LINE_X, 2.0, 1.0, row_h - 4.0), 0.0, c.inactive, 0.5);
                let tw = view::entry_text_w();
                if !e.summary.is_empty() {
                    let t = Text::new(cr, &text::escape(&e.summary), &font.family, px, TextStyle { bold: true, ..Default::default() }, tw).one_line();
                    t.draw(cr, view::ENTRY_X, g.summary_y, None, common_rgb(c.text), 1.0);
                }
                // The body: one Pango layout, so mixed fonts share each line's baseline, Arabic is shaped and RTL, and
                // link spans are in the selection colour and underlined (from the markup).
                e.body.draw(cr, view::ENTRY_X, g.body_y, None, common_rgb(c.text), 0.9);
                hover_box(cr, g.close, pic.hover == Hit::EntryClose(id), c);
                cross(cr, g.close, c.inactive);
                // S6: a running job's bar: a track in the inactive colour, the done part in the selection colour, the
                // label under it (its " · " parts dropped from the end when they do not fit)
                if let (Some((fraction, label)), Some(r)) = (&e.progress, g.progress) {
                    let small = font.small_px.max(px * 0.85);
                    let track = (r.0, r.1 + 2.0, r.2, 5.0);
                    fill(cr, track, 2.5, c.inactive, 0.3);
                    fill(cr, (track.0, track.1, (track.2 * fraction.clamp(0.0, 1.0)).max(5.0), track.3), 2.5, c.selection, 1.0);
                    let mut shown = label.clone();
                    while text_w(cr, font, small, false, &shown) > r.2 && shown.contains(crate::jobs::format::SEP) {
                        shown = shown.rsplit_once(crate::jobs::format::SEP).map_or(shown.clone(), |(a, _)| a.to_string());
                    }
                    text(cr, font, small, false, &shown, r.0, r.1 + 8.0, r.2, c.inactive, 1.0);
                }
                if let (Some(img), Some(r)) = (&e.image, g.image) {
                    let _ = cr.save();
                    rounded(cr, r, 3.0);
                    cr.clip();
                    draw_scaled_pixbuf(cr, img, r.0, r.1, r.2, r.3);
                    let _ = cr.restore();
                }
                for (i, ((name, icon), r)) in e.files.iter().zip(&g.urls).enumerate() {
                    hover_box(cr, *r, pic.hover == Hit::Url(id, i), c);
                    if let Some(icon) = icon {
                        fitted(cr, icon, (r.0 + 3.0, r.1 + 3.0, r.3 - 6.0, r.3 - 6.0));
                    }
                    let y = r.1 + (r.3 - line_h(cr, font, px)) / 2.0;
                    text(cr, font, px, false, name, r.0 + r.3 + 4.0, y, r.2 - r.3 - 8.0, c.text, 1.0);
                }
                // S4: the open reply field: a plain box with the typed text (or the placeholder) and a caret
                if let (Some((placeholder, typed)), Some(r)) = (&e.reply, g.reply) {
                    fill(cr, r, 3.0, c.button, 1.0);
                    stroke(cr, r, 3.0, c.selection, 1.0);
                    let y = r.1 + (r.3 - line_h(cr, font, px)) / 2.0;
                    if typed.is_empty() {
                        text(cr, font, px, false, placeholder, r.0 + 8.0, y, r.2 - 16.0, c.inactive, 1.0);
                        fill(cr, (r.0 + 7.0, y, 1.0, line_h(cr, font, px)), 0.0, c.text, 1.0);
                    } else {
                        // the end of a long text stays visible: the visible part is the tail that fits
                        let shown: String = typed.chars().rev().scan(0.0, |w, ch| {
                            *w += text_w(cr, font, px, false, &ch.to_string());
                            (*w <= r.2 - 20.0).then_some(ch)
                        }).collect::<Vec<char>>().into_iter().rev().collect();
                        let w = text(cr, font, px, false, &shown, r.0 + 8.0, y, r.2 - 16.0, c.text, 1.0);
                        fill(cr, (r.0 + 9.0 + w, y, 1.0, line_h(cr, font, px)), 0.0, c.text, 1.0);
                    }
                }
                for (i, (label, r)) in e.buttons.iter().zip(&g.buttons).enumerate() {
                    let hovered = pic.hover == Hit::Button(id, i);
                    fill(cr, *r, 3.0, if hovered { c.selection } else { c.button }, if hovered { 0.35 } else { 1.0 });
                    stroke(cr, *r, 3.0, if hovered { c.selection } else { c.inactive }, if hovered { 1.0 } else { 0.5 });
                    let lw = text_w(cr, font, px, false, label).min(r.2 - 10.0);
                    let y = r.1 + (r.3 - line_h(cr, font, px)) / 2.0;
                    text(cr, font, px, false, label, r.0 + (r.2 - lw) / 2.0, y, r.2 - 10.0, c.button_text, 1.0);
                }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // kdeglobals' colour groups, cascaded: a later file overrides only the keys it sets
    #[test]
    fn kde_colours_from_the_cascade() {
        let system = "[Colors:Window]\nBackgroundNormal=10,20,30\nForegroundNormal=200,201,202\n".to_string();
        let user = "[Colors:Window]\nBackgroundNormal=40,50,60,255\n[Colors:Selection]\nBackgroundNormal=1,2,3\n[Colors:Button]\nBackgroundNormal=bad\n".to_string();
        let c = Colors::from_texts(&[system, user]);
        assert_eq!(c.window, Rgb(40, 50, 60), "the user's file wins; an alpha part is ignored");
        assert_eq!(c.text, Rgb(200, 201, 202), "kept from the system file");
        assert_eq!(c.selection, Rgb(1, 2, 3));
        assert_eq!(c.button, Colors::default().button, "a bad value keeps the default");
        assert_eq!(Colors::from_texts(&[]), Colors::default(), "Breeze when nothing is set");
    }

    #[test]
    fn the_body_as_plain_text() {
        assert_eq!(links::plain(&links::parse("<b>Hi</b> &amp; bye<br/>next &lt;3")), "Hi & bye\nnext <3");
    }

    /// The history panel with an Arabic entry (owner, 2026-11-24/26): shaping, RTL flow and right alignment in the
    /// panel's own draw path. `scratch/notify/history-arabic.png`.
    #[test]
    #[ignore]
    fn render_history_arabic() {
        let _ = gtk::init();
        normandy_common::draw::load_bundled_font();
        let font = Font { family: "Slider".into(), px: 13.0, small_px: 10.0 };
        let colors = Colors::default();
        let measure = Context::new(&gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 4, 4).unwrap()).unwrap();
        let body_text = "مرحبا بالعالم، هذا اختبار للنص العربي في الإشعارات";
        let spans = links::parse(body_text);
        let markup = links::markup(&spans, (colors.selection.0, colors.selection.1, colors.selection.2));
        let body = Text::new(&measure, &markup, &font.family, font.px, TextStyle::default(), view::entry_text_w()).capped(MAX_BODY_LINES);
        let (hrefs, ranges) = links::link_targets(&spans);
        let link_boxes = body.link_boxes(&ranges);
        let mut geom = view::entry_geom(&Metrics {
            line_h: body.line_height(),
            has_summary: true,
            body_lines: body.lines(),
            image: (0.0, 0.0),
            urls: 0,
            buttons: 0,
            progress: false,
            reply: false,
        });
        let body_y = geom.body_y;
        geom.links = link_boxes.iter().map(|b| ((view::ENTRY_X + b.x, body_y + b.y, b.width, b.height), b.link)).collect();
        let item = view::Item {
            id: 1,
            key: ("رسائل".into(), String::new(), String::new()),
            time: 1,
            read: true,
            fresh: false,
            job_running: false,
        };
        let groups = view::groups(&[item], &HashSet::new());
        let group_views = vec![GroupView { icon: None, name: "رسائل".into(), ago: "الآن".into(), configurable: false }];
        let mut entries = HashMap::new();
        entries.insert(
            1,
            EntryView { summary: "رسالة جديدة".into(), body, hrefs, image: None, files: Vec::new(), buttons: Vec::new(), reply: None, progress: None, geom },
        );
        let geoms: HashMap<u32, EntryGeom> = entries.iter().map(|(id, e)| (*id, e.geom.clone())).collect();
        let header_h = view::HEADER_H;
        let rows = view::rows(&groups, &geoms, header_h);
        let height = view::content_height(&rows).ceil() as i32;
        let mut pic = Picture {
            rows,
            groups,
            group_views,
            entries,
            colors,
            font: Some(font),
            header_h,
            view_h: height as f64,
            ..Default::default()
        };
        pic.hover = Hit::None;
        let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, PANEL_W as i32, height).unwrap();
        {
            let cr = Context::new(&surface).unwrap();
            draw(&cr, &pic, height as f64);
        }
        let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, PANEL_W as i32, height).unwrap();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/notify/history-arabic.png");
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).unwrap();
        }
        pixbuf.savev(&path, "png", &[]).unwrap();
        println!("{} {} x {}", path.display(), PANEL_W, height);
    }
}
