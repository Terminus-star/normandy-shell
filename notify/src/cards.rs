//! The notification cards (docs/plan-notifications.md step S3): one layer-shell window per card, drawn by card.rs
//! (the classic media card for every notification, M17 / M18), moved on KWin's notification spring (M1,
//! `normandy_common::spring`).
//!
//! It is a FRONTEND of the server (docs/roadmap.md "Principle: replaceable parts"): it knows the model only through
//! `frontend::Backend`, which mirrors the documented D-Bus interface; another frontend can replace it by making the
//! same calls over D-Bus. The pure parts are in `cards::layout` (which notification gets which slot, the glide, the
//! history panel's offset), `cards::timer` (the card's timer) and `cards::reply` (the reply field); this file is the
//! GTK glue around them.
//!
//! * Placement: bottom-right above the panel near the bell (M2), a stack of up to 3 growing upward (M3), newest card
//!   nearest the panel, older ones pushed up on the spring (M16), "+N" in the top card's readout for the waiting ones
//!   (M11). Critical ones first, nearest the panel (they take a slot from a full stack). On the output named by
//!   `[Cards] Output`, else the first output GDK lists (A3's output order is not done yet; GDK4 on Wayland has no
//!   "primary" output). While a history panel is open on that output (`Backend::history_panel`) every card glides
//!   left out of its way (plan section 6).
//! * The timer (section 4): runs only while shown and not held; it is held while the pointer is over the card (M13:
//!   paused, the line frozen) and while replying (the field is focused or holds text, research 4.3); a replace (a new
//!   `updated` stamp) refills it; none for critical (M9: the rim instead) or timeout 0. The line drains toward the
//!   right (M5) and is hidden when KDE's animation speed is 0 (as KDE). Waiting cards have no timer until shown.
//!   Hand-over: `card_shown` when a card appears (the store's safety timer stops), `card_gone` when one goes without
//!   an outcome (the safety timer runs again).
//! * Clicks (research 4.5, 4.6): the X (its pocket under the readout) and a middle click anywhere = `dismiss`
//!   (reason 2, kept in history, M14); a button = its action; Configure = `settings`; the card itself = `default`
//!   (when there is one). Each action asks the compositor for an xdg-activation token first (research 1.5). Since the
//!   S4 gate a body `<a href>` opens its URL instead of the default action (http, https, mailto, file; not an
//!   x-kde-urls entry, so no `UrlOpened` and no close).
//! * Inline reply (S4, research 4.5): the Reply button (first in the row) turns the pill row into a text field; when
//!   reply is the only action the field is drawn from the start but only opens on a click. While it is open the card
//!   asks for the keyboard (`KeyboardMode::OnDemand`); Send (the button or Enter) = `Backend::reply` (the targeted
//!   NotificationReplied, then reason 3 unless resident); Escape closes it; the keyboard goes back to `None` either
//!   way. Placeholder, submit text and icon from the `x-kde-reply-*` hints. Typing is plain key events (no input
//!   method, no paste).
//! * File chips (S4, `x-kde-urls`): an icon and a name per URL in the pill row ("+N" for the rest); a click opens the
//!   URL with its default app (`gio::AppInfo::launch_default_for_uri`, with GDK's launch context so the app gets an
//!   activation token) and reports `url_opened` (reason 2 and removed, or kept when resident). The launched app is
//!   not tied to our lifetime, on purpose: it is the user's app. The card's timeout already has KDE's +5 s for URLs.
//! * No keyboard otherwise: `KeyboardMode::None` (section 5), never a shortcut. A card never takes focus when it
//!   appears.
//! * Fullscreen: no cards on the cards' output while it has a fullscreen window, except critical ones; the others
//!   wait (safety timer on). The source is the KWin window report (`UpdateWindows`, common/src/kwin_report.rs).
//!
//! * Jobs (S6): a job comes as a `Live` with `job` set and its own texts and buttons in `n`; while it runs the pill
//!   row is its progress bar ("40% · 1.2 GiB of 3.0 GiB · 12.0 MiB/s · 2 min remaining") and the buttons are Pause /
//!   Resume and Cancel; no timeout line (a running job never times out). When it finishes the SAME card changes (a
//!   new `updated` stamp refills the timer: the normal timeout after a success, none after an error) and offers Open /
//!   Open Containing Folder. Its X minimises a running job (it stays in the history). Progress ticks redraw without
//!   loading the pictures again.
//!
//! `--events` prints `CARD ...` lines (IDs only, plan R8) next to the server's event lines: `OUTPUT name`,
//! `SHOW id slot=n`,
//! `SLOTS a,b,c` (the IDs from the slot nearest the panel up), `WAITING n`, `HOLD id` / `RELEASE id` (the timer held
//! or running again), `REFILL id` (a replace), `TIMEOUT id`, `OUT id` (gone after an outcome, or no longer listed,
//! e.g. do-not-disturb came on), `GONE id` (gone without one), `CLICK id what token=yes|none`, `REFUSED id why`, `OFFSET px` (the history panel's), `REPLY id open|sent|
//! cancelled keyboard=OnDemand|None`, `FOCUS id gained|lost`, `URL id n opened|failed`, `LINK id n opened|failed|refused`.

pub mod layout;
pub mod reply;
pub mod timer;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gdk_pixbuf::{Colorspace, Pixbuf};
use gtk::prelude::*;
use gtk::{gdk, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use normandy_common::{anim, spring};

use crate::card::{self, CardArt, CardView, Footer, Fx, Hover, Style, CARD_LEFT_STRIP};
use crate::frontend::{Backend, Live};
use crate::jobs::JobInfo;
use crate::server::{now_ms, Change};
use crate::settings::CardSettings;
use crate::spec::{Image, Notification, Urgency};
use layout::{Candidate, Glide};
use reply::{Key, Outcome, ReplyField};
use timer::CardTimer;

/// The frame tick while anything moves or a line drains (about 60 per second).
const TICK: Duration = Duration::from_millis(16);
/// Pixel sizes the pictures are loaded at (the cover is 70 px, the header icon 16; loaded larger for HiDPI).
const IMAGE_PX: i32 = 256;
const ICON_PX: i32 = 96;
const CHIP_ICON_PX: i32 = 32;
/// KDE's reply defaults when the hints give none (NotificationReplyField.qml's texts and icon).
pub(crate) const REPLY_PLACEHOLDER: &str = "Type a reply\u{2026}";
pub(crate) const REPLY_SUBMIT: &str = "Send";
pub(crate) const REPLY_ICON: &str = "document-send";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// Sliding in since t (ms).
    In(u64),
    Shown,
    /// Sliding out since t; the window goes when the spring is done.
    Out(u64),
}

struct Card {
    id: u32,
    seq: u64,
    n: Notification,
    updated_ms: Option<u64>,
    /// S6: the job's progress and state when the card is a job's.
    job: Option<JobInfo>,
    window: gtk::Window,
    area: gtk::DrawingArea,
    view: Rc<RefCell<CardView>>,
    /// The action key behind each button, in `view.buttons` order; None = Reply.
    keys: Vec<Option<String>>,
    timer: CardTimer,
    phase: Phase,
    glide: Glide,
    /// The pointer is over the card.
    hovered: bool,
    reply: ReplyField,
    /// The margins and opacity last given to the window (only changes are sent to the compositor).
    placed: (i32, i32, f64),
}

impl Card {
    /// Reply is the notification's only action (KDE then shows the field directly, research 4.5).
    fn reply_only(&self) -> bool {
        reply_only(&self.n)
    }
}

fn reply_only(n: &Notification) -> bool {
    n.actions.reply.is_some() && n.actions.buttons.is_empty() && n.actions.default.is_none()
}

#[derive(Default)]
struct State {
    shown: Vec<Card>,
    leaving: Vec<Card>,
    next_seq: u64,
    waiting: u32,
    /// The IDs per slot last logged (`CARD SLOTS`).
    order: Vec<u32>,
    /// The output last logged (`CARD OUTPUT`).
    output: Option<String>,
    /// The extra right margin of every card (the history panel's width while it is open), gliding.
    offset: Option<Glide>,
}

pub struct Cards {
    backend: Rc<dyn Backend>,
    conf: CardSettings,
    /// Kirigami's `gridUnit` from the KDE font (`Width = kde` and the row heights).
    grid_unit: i32,
    log: bool,
    art: Rc<CardArt>,
    icons: gtk::IconTheme,
    state: RefCell<State>,
    sync_queued: Cell<bool>,
    ticker: RefCell<Option<glib::SourceId>>,
    _anim_watch: Vec<gtk::gio::FileMonitor>,
}

fn secs(ms: u64) -> f64 {
    ms as f64 / 1000.0
}

impl Cards {
    /// Starts the frontend on an initialised GTK: subscribes to the backend's changes and shows what is live.
    pub fn start(backend: Rc<dyn Backend>, conf: CardSettings, log: bool) -> Result<Rc<Cards>, glib::Error> {
        normandy_common::draw::load_bundled_font();
        normandy_common::draw::install_css();
        let kde = normandy_common::kde_settings::load();
        let grid_unit = card::grid_unit(&format!("{},{}", kde.font_family, kde.font_pt));
        let cards = Rc::new(Cards {
            backend,
            conf,
            grid_unit,
            log,
            art: Rc::new(CardArt::load()?),
            icons: icon_theme(),
            state: RefCell::new(State::default()),
            sync_queued: Cell::new(false),
            ticker: RefCell::new(None),
            // KDE's animation speed, kept current (System Settings > Animation speed).
            _anim_watch: anim::watch(),
        });
        let weak = Rc::downgrade(&cards);
        // Never call the backend from inside its callback: only queue a sync on the main loop.
        cards.backend.subscribe(Box::new(move |change: Change| {
            if matches!(change, Change::ToggleHistory { .. }) {
                return;
            }
            if let Some(c) = weak.upgrade() {
                c.queue_sync();
            }
        }));
        cards.queue_sync();
        Ok(cards)
    }

    fn say(&self, line: String) {
        if self.log {
            println!("{line}");
        }
    }

    fn queue_sync(self: &Rc<Self>) {
        if self.sync_queued.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(c) = weak.upgrade() {
                c.sync();
            }
        });
    }

    /// The output the cards go on: `[Cards] Output` when connected, else the first output GDK lists.
    fn monitor(&self) -> Option<gdk::Monitor> {
        let list = gdk::Display::default()?.monitors();
        let all: Vec<gdk::Monitor> = (0..list.n_items()).filter_map(|i| list.item(i).and_then(|o| o.downcast().ok())).collect();
        let named = all.iter().find(|m| !self.conf.output.is_empty() && m.connector().as_deref() == Some(self.conf.output.as_str()));
        named.or(all.first()).cloned()
    }

    /// Brings the cards in line with the model: who is live, who gets a slot, what changed.
    fn sync(self: &Rc<Self>) {
        self.sync_queued.set(false);
        let live = self.backend.live();
        let monitor = self.monitor();
        let output_h = monitor.as_ref().map_or(1080, |m| m.geometry().height());
        let output_w = monitor.as_ref().map_or(1920, |m| m.geometry().width()) as f64;
        let width = card::card_width(self.conf.width, self.grid_unit, output_w);
        let fullscreen = monitor
            .as_ref()
            .and_then(|m| m.connector())
            .is_some_and(|c| self.backend.fullscreen_outputs().iter().any(|o| o == c.as_str()));
        let (now, factor) = (now_ms(), anim::factor());
        let mut shown_calls = Vec::new();
        let mut gone_calls = Vec::new();
        {
            let mut st = self.state.borrow_mut();
            let connector = monitor.as_ref().and_then(|m| m.connector()).map(|c| c.to_string());
            if connector != st.output {
                self.say(format!("CARD OUTPUT {}", connector.as_deref().unwrap_or("none")));
                st.output = connector.clone();
            }
            // Out of the history panel's way (plan section 6).
            let offset = layout::history_offset(&self.conf, self.backend.history_panel().as_ref(), connector.as_deref().unwrap_or(""));
            match &mut st.offset {
                Some(g) if g.target() != offset as f64 => {
                    g.retarget(now, offset as f64, factor);
                    self.say(format!("CARD OFFSET {offset}"));
                }
                Some(_) => {}
                None => st.offset = Some(Glide::at(offset as f64)),
            }
            let cands: Vec<Candidate> = live
                .iter()
                .map(|l| Candidate {
                    id: l.id,
                    critical: l.n.urgency == Urgency::Critical,
                    arrived: l.created_ms,
                    card_seq: st.shown.iter().find(|c| c.id == l.id).map(|c| c.seq),
                })
                .collect();
            let plan = layout::plan(&cands, layout::capacity(&self.conf, output_h), fullscreen, st.next_seq);
            // Cards that lost their slot go: without an outcome while still live (hand the safety timer back), or
            // because the model ended them (expired, dismissed, invoked, replied, closed by the app).
            let (keep, lost): (Vec<Card>, Vec<Card>) = std::mem::take(&mut st.shown).into_iter().partition(|c| plan.slots.iter().any(|(id, _)| *id == c.id));
            st.shown = keep;
            for mut c in lost {
                if live.iter().any(|l| l.id == c.id) {
                    self.say(format!("CARD GONE {}", c.id));
                } else {
                    self.say(format!("CARD OUT {}", c.id));
                }
                // Always handed back (S5): an entry that only stopped being listed (do-not-disturb came on) is still
                // live in the store and needs its safety timer again; for one the model ended, the server arms none
                // (expired or dismissed) or refuses the unknown ID.
                gone_calls.push(c.id);
                c.timer.hold(now);
                c.phase = Phase::Out(now);
                // A leaving card never keeps the keyboard.
                c.reply = ReplyField::Closed;
                c.window.set_keyboard_mode(KeyboardMode::None);
                st.leaving.push(c);
            }
            // Updates of the cards that stay: a replace refills the timer; any change redraws.
            for c in st.shown.iter_mut() {
                let Some(l) = live.iter().find(|l| l.id == c.id) else { continue };
                if l.n != c.n || l.updated_ms != c.updated_ms || l.job != c.job {
                    if l.updated_ms != c.updated_ms {
                        c.timer.refill(now, l.card_timeout_ms);
                        self.say(format!("CARD REFILL {}", c.id));
                    }
                    // A reply action that went away (the sender left the bus) closes the field.
                    if l.n.actions.reply.is_none() && c.reply != ReplyField::Closed {
                        c.reply = ReplyField::Closed;
                        c.window.set_keyboard_mode(KeyboardMode::None);
                    }
                    // S6: a job's progress ticks keep its pictures (no icon lookup per update).
                    let same_pictures = l.n.app_icon == c.n.app_icon && l.n.desktop_entry == c.n.desktop_entry && l.n.image == c.n.image;
                    let pictures = same_pictures.then(|| {
                        let v = c.view.borrow();
                        (v.app_icon.clone(), v.image.clone())
                    });
                    c.n = l.n.clone();
                    c.updated_ms = l.updated_ms;
                    c.job = l.job.clone();
                    let (hover, waiting) = {
                        let v = c.view.borrow();
                        (v.hover, v.waiting)
                    };
                    let (view, keys) = self.view_with(l, &c.reply, pictures, width);
                    *c.view.borrow_mut() = CardView { hover, waiting, ..view };
                    c.keys = keys;
                    c.area.queue_draw();
                }
            }
            // New cards; their slots are assigned below once every height is known (the stack's pitch is per card).
            for (slot, (id, seq)) in plan.slots.iter().enumerate() {
                if st.shown.iter().any(|c| c.id == *id) {
                    continue;
                }
                let Some(l) = live.iter().find(|l| l.id == *id) else { continue };
                let Some(card) = self.new_card(l, *seq, 0.0, monitor.as_ref(), now, offset, width) else { continue };
                // N12: a card that appears plays its sound hint, as Plasma's popup does (never while Do Not Disturb is on)
                crate::sound::play_for(&l.n, self.backend.dnd().status.on);
                {
                    // Positive facts for the log: a layer surface on the compositor, its layer and keyboard mode,
                    // and whether the pictures loaded.
                    let (w, v) = (&card.window, card.view.borrow());
                    let layer = gtk4_layer_shell::is_supported() && w.is_layer_window();
                    let chips = match &v.footer {
                        Footer::Files { chips, more } => format!(" chips={}+{more}", chips.len()),
                        Footer::Reply { .. } => " reply=inviting".to_string(),
                        Footer::Job { .. } => " job=bar".to_string(),
                        _ => String::new(),
                    };
                    let chips = match &card.job {
                        Some(j) => format!("{chips} job_state={:?} buttons={}", j.state, card.keys.iter().flatten().cloned().collect::<Vec<_>>().join(",")),
                        None => chips,
                    };
                    self.say(format!(
                        "CARD SHOW {id} slot={slot} layer_surface={layer} layer={:?} keyboard={:?} image={} icon={} critical={}{chips}",
                        w.layer(),
                        w.keyboard_mode(),
                        v.image.is_some(),
                        v.app_icon.is_some(),
                        v.critical
                    ));
                }
                shown_calls.push(*id);
                st.shown.push(card);
                st.next_seq = st.next_seq.max(seq + 1);
            }
            st.shown.sort_by_key(|c| plan.slots.iter().position(|(id, _)| *id == c.id));
            // The slots follow the cards' own heights (KDE's popupSpacing between them). A card whose content grew
            // resizes its window; a new one starts at its slot (its entry is the horizontal slide, not a vertical jump).
            let heights: Vec<i32> = st.shown.iter().map(|c| c.view.borrow().size.height.ceil() as i32).collect();
            let bottoms = layout::slot_bottoms(&self.conf, &heights);
            for (c, bottom) in st.shown.iter_mut().zip(&bottoms) {
                let (w, h) = {
                    let v = c.view.borrow();
                    ((v.size.width + CARD_LEFT_STRIP) as i32, v.size.height.ceil() as i32)
                };
                if c.area.content_height() != h || c.area.content_width() != w {
                    c.area.set_content_width(w);
                    c.area.set_content_height(h);
                    c.window.set_default_size(w, h);
                    c.area.queue_draw();
                }
                if matches!(c.phase, Phase::In(_)) && c.placed.0 == 0 {
                    c.glide = Glide::at(*bottom as f64);
                } else {
                    c.glide.retarget(now, *bottom as f64, factor);
                }
            }
            let order: Vec<u32> = st.shown.iter().map(|c| c.id).collect();
            if order != st.order {
                // slot 0 (nearest the panel) first
                self.say(format!("CARD SLOTS {}", order.iter().map(u32::to_string).collect::<Vec<_>>().join(",")));
                st.order = order;
            }
            // "+N" on the top card only (M11).
            let top = st.shown.len().saturating_sub(1);
            for (i, c) in st.shown.iter().enumerate() {
                let n = if i == top { plan.waiting } else { 0 };
                if c.view.borrow().waiting != n {
                    c.view.borrow_mut().waiting = n;
                    c.area.queue_draw();
                }
            }
            if st.waiting != plan.waiting {
                st.waiting = plan.waiting;
                self.say(format!("CARD WAITING {}", plan.waiting));
            }
        }
        // The hand-over, outside the borrow (each call makes the server announce changes, which queue another sync).
        for id in shown_calls {
            let _ = self.backend.card_shown(id);
        }
        for id in gone_calls {
            let _ = self.backend.card_gone(id);
        }
        self.ensure_ticking();
        self.tick();
    }

    /// The card's view (its footer from the reply state and the URLs) and the action key behind each button.
    fn view_of(&self, l: &Live, reply: &ReplyField, width: f64) -> (CardView, Vec<Option<String>>) {
        self.view_with(l, reply, None, width)
    }

    /// `view_of` with the pictures already loaded (`pictures` = app icon, image), else looked up.
    fn view_with(&self, l: &Live, reply: &ReplyField, pictures: Option<(Option<Pixbuf>, Option<Pixbuf>)>, width: f64) -> (CardView, Vec<Option<String>>) {
        let (icon, image) = pictures.unwrap_or_else(|| (app_icon(&l.n, &self.icons), picture(&l.n, &self.icons)));
        let mut view = CardView::from_notification(&l.n, icon, image);
        view.size.width = width;
        view.opacity = self.conf.opacity;
        view.level = l.card_timeout_ms.map(|_| 1.0).filter(|_| !anim::is_off());
        set_footer(&mut view, &l.n, reply, &self.icons, width);
        // S6: a running job's footer is its progress bar in the pill row (KDE hides the bar once it stopped).
        if let Some(job) = &l.job {
            view.footer = match job.fraction {
                Some(fraction) => Footer::Job { fraction, label: job.label.clone() },
                None => Footer::None,
            };
        }
        // The body's link boxes are measured from the final footer (it decides how many body rows there are).
        if let Ok(surface) = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 1, 1) {
            if let Ok(cr) = gtk::cairo::Context::new(&surface) {
                view.layout_body(&cr, self.conf.max_body_lines);
            }
        }
        card::place_footer(&mut view);
        let mut keys: Vec<Option<String>> = l.n.actions.reply.iter().map(|_| None).collect();
        keys.extend(l.n.actions.buttons.iter().map(|(k, _)| Some(k.clone())));
        (view, keys)
    }

    fn new_card(self: &Rc<Self>, l: &Live, seq: u64, bottom: f64, monitor: Option<&gdk::Monitor>, now: u64, offset: i32, width: f64) -> Option<Card> {
        monitor?;
        let reply = ReplyField::new(reply_only(&l.n));
        let (view, keys) = self.view_of(l, &reply, width);
        let (win_w, win_h) = (view.size.width + CARD_LEFT_STRIP, view.size.height);
        let view = Rc::new(RefCell::new(view));
        let window = gtk::Window::new();
        window.set_decorated(false);
        window.set_resizable(false);
        window.set_default_size(win_w as i32, win_h as i32);
        window.add_css_class("normandy");
        window.init_layer_shell();
        window.set_monitor(monitor);
        window.set_namespace(Some(&self.conf.namespace));
        // Overlay: above the windows (and so above the HUD's bottom-right widgets) while it is up. Critical ones too:
        // KDE asks KWin for its "critical notification" role (research 4.9); Overlay is the highest layer we have.
        window.set_layer(Layer::Overlay);
        // Plan section 5: never the keyboard on map; the reply field asks for OnDemand only while it is open.
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_anchor(Edge::Bottom, true);
        window.set_anchor(Edge::Right, true);
        // -1: measured from the screen edge itself, not from the panel's reserved area (as the HUD's windows), so
        // `PanelHeight` + `PanelGap` alone decide the height above the bottom edge.
        window.set_exclusive_zone(-1);
        let right = self.conf.right_margin + offset - self.slide_width(offset as f64, width).round() as i32;
        window.set_margin(Edge::Bottom, bottom.round() as i32);
        window.set_margin(Edge::Right, right);
        window.set_opacity(0.0);

        let area = gtk::DrawingArea::new();
        area.add_css_class("normandy-area");
        area.set_content_width(win_w as i32);
        area.set_content_height(win_h as i32);
        {
            let (art, view) = (Rc::clone(&self.art), Rc::clone(&view));
            area.set_draw_func(move |_, cr, _, _| {
                cr.translate(CARD_LEFT_STRIP, 0.0);
                card::draw_card(cr, &art, &view.borrow(), Style::Classic, Fx::NONE);
            });
        }
        self.connect_input(&area, &window, l.id);
        window.set_child(Some(&area));
        window.present();

        let mut timer = CardTimer::waiting(l.card_timeout_ms);
        timer.show(now);
        Some(Card {
            id: l.id,
            seq,
            n: l.n.clone(),
            updated_ms: l.updated_ms,
            job: l.job.clone(),
            window,
            area,
            view,
            keys,
            timer,
            phase: Phase::In(now),
            glide: Glide::at(bottom),
            hovered: false,
            reply,
            placed: (bottom.round() as i32, right, 0.0),
        })
    }

    /// KWin's slide distance: the window's width plus its margin to the edge (and the history offset).
    fn slide_width(&self, offset: f64, width: f64) -> f64 {
        width + CARD_LEFT_STRIP + self.conf.right_margin.max(0) as f64 + offset.max(0.0)
    }

    fn connect_input(self: &Rc<Self>, area: &gtk::DrawingArea, window: &gtk::Window, id: u32) {
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(self);
        motion.connect_enter(move |_, x, y| {
            if let Some(c) = weak.upgrade() {
                c.hover(id, Some((x, y)));
            }
        });
        let weak = Rc::downgrade(self);
        motion.connect_motion(move |_, x, y| {
            if let Some(c) = weak.upgrade() {
                c.hover(id, Some((x, y)));
            }
        });
        let weak = Rc::downgrade(self);
        motion.connect_leave(move |_| {
            if let Some(c) = weak.upgrade() {
                c.hover(id, None);
            }
        });
        area.add_controller(motion);

        let click = gtk::GestureClick::new();
        click.set_button(0);
        let weak: Weak<Cards> = Rc::downgrade(self);
        click.connect_released(move |g, _, x, y| {
            if let Some(c) = weak.upgrade() {
                c.clicked(id, g.current_button(), x - CARD_LEFT_STRIP, y);
            }
        });
        area.add_controller(click);

        // The reply field's keys (the window only has the keyboard while the field is open).
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, keyval, _, _| {
            let Some(c) = weak.upgrade() else { return glib::Propagation::Proceed };
            match key_of(keyval) {
                Some(k) => {
                    c.reply_key(id, k);
                    glib::Propagation::Stop
                }
                None => glib::Propagation::Proceed,
            }
        });
        window.add_controller(keys);
        let weak = Rc::downgrade(self);
        window.connect_is_active_notify(move |w| {
            if let Some(c) = weak.upgrade() {
                c.focus_changed(id, w.is_active());
            }
        });
    }

    /// The timer is held while the pointer is over the card or the reply field holds it; logs the transitions.
    fn update_hold(&self, c: &mut Card, now: u64) {
        let want = c.hovered || c.reply.holds_timer();
        match (want, c.timer.held()) {
            (true, false) => {
                c.timer.hold(now);
                self.say(format!("CARD HOLD {}", c.id));
            }
            (false, true) => {
                c.timer.release(now);
                self.say(format!("CARD RELEASE {}", c.id));
            }
            _ => {}
        }
    }

    /// The reply state changed: the footer, the keyboard mode, the timer.
    fn reply_changed(&self, c: &mut Card, now: u64) {
        let want = if c.reply.wants_keyboard() { KeyboardMode::OnDemand } else { KeyboardMode::None };
        if c.window.keyboard_mode() != want {
            c.window.set_keyboard_mode(want);
        }
        {
            let mut v = c.view.borrow_mut();
            let width = v.size.width;
            set_footer(&mut v, &c.n, &c.reply, &self.icons, width);
            // the footer decides the number of body rows, so the link boxes are laid out again
            if let Ok(surface) = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 1, 1) {
                if let Ok(cr) = gtk::cairo::Context::new(&surface) {
                    v.layout_body(&cr, self.conf.max_body_lines);
                }
            }
            card::place_footer(&mut v);
        }
        self.update_hold(c, now);
        c.area.queue_draw();
    }

    /// The pointer moved over the card (Some, window coordinates) or left it (None): the hover look, and the timer
    /// paused while it is over the card (M13); entering marks it read (research 4.6).
    fn hover(self: &Rc<Self>, id: u32, at: Option<(f64, f64)>) {
        let now = now_ms();
        let mut entered = false;
        {
            // try_: an input event can never arrive while the state is borrowed, but never panic if it did.
            let Ok(mut st) = self.state.try_borrow_mut() else { return };
            let Some(c) = st.shown.iter_mut().find(|c| c.id == id) else { return };
            let hit = at.map_or(Hover::None, |(x, y)| card::hit_at(&c.view.borrow(), x - CARD_LEFT_STRIP, y));
            if at.is_some() != c.hovered {
                c.hovered = at.is_some();
                entered = c.hovered;
                self.update_hold(c, now);
            }
            if c.view.borrow().hover != hit {
                c.view.borrow_mut().hover = hit;
                c.area.queue_draw();
            }
        }
        if entered {
            let _ = self.backend.mark_read(id);
        }
        self.ensure_ticking();
    }

    /// The card's window gained or lost the keyboard focus (only possible while the reply field is open).
    fn focus_changed(self: &Rc<Self>, id: u32, active: bool) {
        let Ok(mut st) = self.state.try_borrow_mut() else { return };
        let Some(c) = st.shown.iter_mut().find(|c| c.id == id) else { return };
        self.say(format!("CARD FOCUS {id} {}", if active { "gained" } else { "lost" }));
        c.reply.focus(active);
        self.update_hold(c, now_ms());
        drop(st);
        self.ensure_ticking();
    }

    /// A key for the reply field.
    fn reply_key(self: &Rc<Self>, id: u32, key: Key) {
        let outcome = {
            let Ok(mut st) = self.state.try_borrow_mut() else { return };
            let Some(c) = st.shown.iter_mut().find(|c| c.id == id) else { return };
            let only = c.reply_only();
            let outcome = c.reply.key(key, only);
            self.reply_changed(c, now_ms());
            outcome
        };
        self.reply_outcome(id, outcome);
    }

    fn reply_outcome(self: &Rc<Self>, id: u32, outcome: Outcome) {
        match outcome {
            Outcome::Nothing => {}
            Outcome::Cancelled => self.say(format!("CARD REPLY {id} cancelled keyboard=None")),
            Outcome::Send(text) => {
                self.say(format!("CARD REPLY {id} sent keyboard=None"));
                if let Err(e) = self.backend.reply(id, &text) {
                    self.say(format!("CARD REFUSED {id} {e:?}"));
                }
            }
        }
        self.ensure_ticking();
    }

    /// Opens the reply field of card `id`.
    fn open_reply(self: &Rc<Self>, id: u32) {
        let Ok(mut st) = self.state.try_borrow_mut() else { return };
        let Some(c) = st.shown.iter_mut().find(|c| c.id == id) else { return };
        c.reply.open();
        self.reply_changed(c, now_ms());
        self.say(format!("CARD REPLY {id} open keyboard={:?}", c.window.keyboard_mode()));
    }

    /// A click (released) at panel coordinates. KDE's meanings (research 4.5, 4.6).
    fn clicked(self: &Rc<Self>, id: u32, button: u32, x: f64, y: f64) {
        enum Do {
            Close,
            Invoke(String),
            OpenReply,
            Submit,
            Url(usize),
            Link(usize),
        }
        let (what, entry, display, urls, hrefs) = {
            let Ok(st) = self.state.try_borrow() else { return };
            let Some(c) = st.shown.iter().find(|c| c.id == id) else { return };
            let view = c.view.borrow();
            let hit = card::hit_at(&view, x, y);
            let replying = matches!(view.footer, Footer::Reply { .. });
            let what = match (button, hit) {
                (_, Hover::None) => return,
                (2, _) | (1, Hover::Close) => Do::Close,
                (1, Hover::Configure) => Do::Invoke("settings".to_string()),
                (1, Hover::Field) if !c.reply.is_open() => Do::OpenReply,
                (1, Hover::Field) => return,
                // with the field drawn, the one button is its submit button
                (1, Hover::Button(0)) if replying => {
                    if c.reply.is_open() {
                        Do::Submit
                    } else {
                        Do::OpenReply
                    }
                }
                (1, Hover::Button(i)) => match c.keys.get(i) {
                    Some(Some(k)) => Do::Invoke(k.clone()),
                    Some(None) => Do::OpenReply,
                    None => return,
                },
                (1, Hover::Chip(i)) => Do::Url(i),
                (1, Hover::Link(i)) => Do::Link(i),
                (1, Hover::Card) if c.n.actions.default.is_some() => Do::Invoke("default".to_string()),
                _ => return,
            };
            (what, c.n.desktop_entry.clone(), WidgetExt::display(&c.window), c.n.urls.clone(), view.body_links.hrefs.clone())
        };
        match what {
            Do::Close => {
                self.say(format!("CARD CLICK {id} close"));
                if let Err(e) = self.backend.dismiss(id) {
                    self.say(format!("CARD REFUSED {id} {e:?}"));
                }
            }
            Do::Invoke(key) => {
                // research 1.5: the token first, asked for this click (GDK uses the click's input serial).
                let token = activation_token(&display, &entry);
                self.say(format!("CARD CLICK {id} {key} token={}", if token.is_empty() { "none" } else { "yes" }));
                if let Err(e) = self.backend.invoke_action(id, &key, &token) {
                    self.say(format!("CARD REFUSED {id} {e:?}"));
                }
            }
            Do::OpenReply => self.open_reply(id),
            Do::Submit => {
                let outcome = {
                    let Ok(mut st) = self.state.try_borrow_mut() else { return };
                    let Some(c) = st.shown.iter_mut().find(|c| c.id == id) else { return };
                    let only = c.reply_only();
                    let outcome = c.reply.submit(only);
                    self.reply_changed(c, now_ms());
                    outcome
                };
                self.reply_outcome(id, outcome);
            }
            Do::Url(i) => {
                let Some(uri) = urls.get(i) else { return };
                let opened = open_uri(&display, uri);
                self.say(format!("CARD URL {id} {i} {}", if opened { "opened" } else { "failed" }));
                if opened {
                    if let Err(e) = self.backend.url_opened(id, false) {
                        self.say(format!("CARD REFUSED {id} {e:?}"));
                    }
                }
            }
            Do::Link(i) => {
                // A body link is not one of the entry's x-kde-urls, so no UrlOpened and no close: KDE's label just opens
                // it (owner, 2026-11-24). The scheme was filtered at parse time; check again before handing it to gio.
                let Some(uri) = hrefs.get(i) else { return };
                if !crate::links::scheme_allowed(uri) {
                    self.say(format!("CARD LINK {id} {i} refused"));
                    return;
                }
                let opened = open_uri(&display, uri);
                self.say(format!("CARD LINK {id} {i} {}", if opened { "opened" } else { "failed" }));
            }
        }
    }

    fn ensure_ticking(self: &Rc<Self>) {
        if self.ticker.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        let source = glib::timeout_add_local(TICK, move || {
            let Some(c) = weak.upgrade() else { return glib::ControlFlow::Break };
            if c.tick() {
                glib::ControlFlow::Continue
            } else {
                *c.ticker.borrow_mut() = None;
                glib::ControlFlow::Break
            }
        });
        *self.ticker.borrow_mut() = Some(source);
    }

    /// One frame: motion, the timers, the line. Returns whether another frame is needed.
    fn tick(self: &Rc<Self>) -> bool {
        let (now, factor) = (now_ms(), anim::factor());
        let mut timed_out = Vec::new();
        let more = {
            let mut st = self.state.borrow_mut();
            let offset = st.offset.map_or(0.0, |g| g.value(now, factor));
            let offset_moving = st.offset.is_some_and(|g| !g.settled(now, factor));
            // Cards whose time is up start leaving at once; the model is told after the borrow.
            let (done, keep): (Vec<Card>, Vec<Card>) = std::mem::take(&mut st.shown).into_iter().partition(|c| c.timer.fired(now));
            st.shown = keep;
            for mut c in done {
                timed_out.push(c.id);
                c.phase = Phase::Out(now);
                c.reply = ReplyField::Closed;
                c.window.set_keyboard_mode(KeyboardMode::None);
                st.leaving.push(c);
            }
            let line_off = anim::is_off();
            for c in st.shown.iter_mut() {
                let card_w = c.view.borrow().size.width;
                let slide_w = self.slide_width(offset, card_w);
                if let Phase::In(t0) = c.phase {
                    if spring::entry_done(secs(now.saturating_sub(t0)), slide_w, factor) {
                        c.phase = Phase::Shown;
                    }
                }
                self.place(c, now, factor, offset);
                let level = c.timer.level(now).filter(|_| !line_off);
                let old = c.view.borrow().level;
                let moved = match (old, level) {
                    (Some(a), Some(b)) => (a - b).abs() * card_w >= 0.5,
                    (a, b) => a.is_some() != b.is_some(),
                };
                if moved {
                    c.view.borrow_mut().level = level;
                    c.area.queue_draw();
                }
            }
            for c in st.leaving.iter_mut() {
                self.place(c, now, factor, offset);
            }
            let (gone, stay): (Vec<Card>, Vec<Card>) = std::mem::take(&mut st.leaving).into_iter().partition(|c| match c.phase {
                Phase::Out(t0) => {
                    let w = self.slide_width(offset, c.view.borrow().size.width);
                    spring::exit_done(secs(now.saturating_sub(t0)), w, factor)
                }
                _ => false,
            });
            st.leaving = stay;
            for c in gone {
                c.window.destroy();
            }
            offset_moving
                || !st.leaving.is_empty()
                || st.shown.iter().any(|c| matches!(c.phase, Phase::In(_)) || c.timer.running() || !c.glide.settled(now, factor))
        };
        for id in &timed_out {
            self.say(format!("CARD TIMEOUT {id}"));
            if let Err(e) = self.backend.card_timeout(*id) {
                self.say(format!("CARD REFUSED {id} {e:?}"));
            }
        }
        if !timed_out.is_empty() {
            self.queue_sync();
        }
        more || !timed_out.is_empty()
    }

    /// Puts one card's window where its phase, glide and the history offset say.
    fn place(&self, c: &mut Card, now: u64, factor: f64, offset: f64) {
        let width = self.slide_width(offset, c.view.borrow().size.width);
        let (slide, alpha) = match c.phase {
            Phase::In(t0) => spring::entry(secs(now.saturating_sub(t0)), width, factor),
            Phase::Shown => (0.0, 1.0),
            Phase::Out(t0) => spring::exit(secs(now.saturating_sub(t0)), width, factor),
        };
        let bottom = c.glide.value(now, factor).round() as i32;
        let right = self.conf.right_margin + offset.round() as i32 - slide.round() as i32;
        let alpha = (alpha * 100.0).round() / 100.0;
        if c.placed.0 != bottom {
            c.window.set_margin(Edge::Bottom, bottom);
        }
        if c.placed.1 != right {
            c.window.set_margin(Edge::Right, right);
        }
        if c.placed.2 != alpha {
            c.window.set_opacity(alpha);
        }
        c.placed = (bottom, right, alpha);
    }
}

/// The footer a card shows: the reply field while it is drawn, else its file chips, else none (KDE shows one footer,
/// research 4.5). Also sets the reply's look (inviting, the submit icon).
pub(crate) fn set_footer(view: &mut CardView, n: &Notification, reply: &ReplyField, icons: &gtk::IconTheme, width: f64) {
    view.reply_inviting = matches!(reply, ReplyField::Inviting);
    view.submit_icon = None;
    view.footer = if reply.is_drawn() {
        let or = |s: &str, d: &str| if s.is_empty() { d.to_string() } else { s.to_string() };
        let icon_name = or(&n.reply_submit_icon, REPLY_ICON);
        view.submit_icon = icon(icons, &icon_name, CHIP_ICON_PX);
        Footer::Reply { placeholder: or(&n.reply_placeholder, REPLY_PLACEHOLDER), text: reply.text().to_string(), submit: or(&n.reply_submit_text, REPLY_SUBMIT) }
    } else if !n.urls.is_empty() {
        let Ok(surface) = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 1, 1) else { return };
        let Ok(cr) = gtk::cairo::Context::new(&surface) else { return };
        card::files_footer(&cr, n.urls.iter().map(|u| file_chip(u, icons)).collect(), width, 0.0, card::FILES_H)
    } else {
        Footer::None
    };
}

/// The icon theme of KDE's settings (as the panel and the HUD).
pub(crate) fn icon_theme() -> gtk::IconTheme {
    let icons = gtk::IconTheme::new();
    icons.set_theme_name(Some(&normandy_common::kde_settings::load().icon_theme));
    icons
}

/// A key the reply field understands, from a GDK key value.
pub(crate) fn key_of(keyval: gdk::Key) -> Option<Key> {
    match keyval {
        gdk::Key::Escape => Some(Key::Escape),
        gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => Some(Key::Enter),
        gdk::Key::BackSpace => Some(Key::Backspace),
        k => k.to_unicode().filter(|c| !c.is_control()).map(Key::Char),
    }
}

/// A file chip's name and icon for one `x-kde-urls` entry: the file's name (the last part of the URL, decoded) and
/// the icon of the content type guessed from that name. Nothing is read from the file (it may be remote).
pub(crate) fn file_chip(uri: &str, icons: &gtk::IconTheme) -> (String, Option<Pixbuf>) {
    let file = gtk::gio::File::for_uri(uri);
    let name = file.basename().map(|p| p.to_string_lossy().into_owned()).filter(|s| !s.is_empty() && s != "/").unwrap_or_else(|| uri.to_string());
    let (content_type, _) = gtk::gio::content_type_guess(Some(&name), None::<&[u8]>);
    let gicon = gtk::gio::content_type_get_icon(&content_type);
    let names: Vec<String> = gicon
        .downcast_ref::<gtk::gio::ThemedIcon>()
        .map(|t| t.names().iter().map(|s| s.to_string()).collect())
        .unwrap_or_default();
    let pix = names.iter().chain(std::iter::once(&"text-x-generic".to_string())).find_map(|n| icon(icons, n, CHIP_ICON_PX));
    (name, pix)
}

/// Opens `uri` with its default app. GDK's launch context gives the app an xdg-activation token on Wayland (so it may
/// take focus). The app is the user's, not tied to our lifetime. False when nothing could open it.
pub(crate) fn open_uri(display: &gdk::Display, uri: &str) -> bool {
    let ctx = display.app_launch_context();
    match gtk::gio::AppInfo::launch_default_for_uri(uri, Some(&ctx)) {
        Ok(()) => true,
        Err(e) => {
            // The URI is not logged (plan R8: it can carry message content), only that it failed.
            eprintln!("normandy-notify: could not open a notification's URL: {}", e.message());
            false
        }
    }
}

/// An xdg-activation token from the compositor, through GDK's launch context (on Wayland it asks
/// xdg_activation_v1, with the serial of the last click), for the app's desktop entry; "" when the app has no
/// installed desktop entry or the compositor gave none. Called with no state borrowed (GDK waits for the answer).
/// Unverified: whether KWin then lets the app take focus, as the asking surface never had keyboard focus.
pub(crate) fn activation_token(display: &gdk::Display, desktop_entry: &str) -> String {
    if desktop_entry.is_empty() {
        return String::new();
    }
    // gio::AppInfo::all() lists the installed desktop entries (GDesktopAppInfo itself is in gio-unix, not a
    // dependency here); the ID of `org.kde.konsole.desktop` is that file name.
    let want = format!("{desktop_entry}.desktop");
    let Some(info) = gtk::gio::AppInfo::all().into_iter().find(|a| a.id().as_deref() == Some(want.as_str())) else { return String::new() };
    display.app_launch_context().startup_notify_id(Some(&info), &[]).map(|s| s.to_string()).unwrap_or_default()
}

/// The notification's own picture for the cover (research 2.2): raw image data, a local file, or a theme icon.
pub(crate) fn picture(n: &Notification, icons: &gtk::IconTheme) -> Option<Pixbuf> {
    match &n.image {
        Image::Raw { width, rowstride, channels, rows, data, .. } if *rows > 0 => {
            let bytes = glib::Bytes::from(&data[..]);
            Some(Pixbuf::from_bytes(&bytes, Colorspace::Rgb, *channels == 4, 8, *width, *rows, *rowstride))
        }
        Image::Path(p) => Pixbuf::from_file_at_scale(p, IMAGE_PX, IMAGE_PX, true).ok(),
        Image::IconName(name) => icon(icons, name, ICON_PX),
        _ => None,
    }
}

/// The app's icon (research 1.2 #4): `app_icon` as sent (a name or a path), else the desktop entry's name as an icon.
pub(crate) fn app_icon(n: &Notification, icons: &gtk::IconTheme) -> Option<Pixbuf> {
    let name = if n.app_icon.is_empty() { n.desktop_entry.as_str() } else { n.app_icon.as_str() };
    if let Some(path) = name.strip_prefix("file://").or(name.starts_with('/').then_some(name)) {
        return Pixbuf::from_file_at_scale(path, ICON_PX, ICON_PX, true).ok();
    }
    icon(icons, name, ICON_PX)
}

/// A theme icon at `px` (the same lookup as notify/src/preview.rs and the panel's tray).
pub(crate) fn icon(icons: &gtk::IconTheme, name: &str, px: i32) -> Option<Pixbuf> {
    if name.is_empty() || !icons.has_icon(name) {
        return None;
    }
    let paintable = icons.lookup_icon(name, &[], px, 1, gtk::TextDirection::None, gtk::IconLookupFlags::empty());
    let path = paintable.file()?.path()?;
    Pixbuf::from_file_at_size(path, px, px).ok()
}
