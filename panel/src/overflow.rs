//! The tray's overflow popup (plan C6, decision D17): the entries whose place is `Popup` as a grid of icons in a small layer-shell
//! window above (or below) the bar, opened by the arrow. Plasma's "show hidden icons" popup does the same job; ours is drawn in the
//! bar's glass style. The geometry is `tray_widget::grid_*` (pure, tested); this file is the GTK window around it.
//!
//! Left click = what a click on the icon in the bar does (an applet's popup, an app's Activate); middle = SecondaryActivate; right =
//! a small menu (the app's own menu, then where the entry shows: tray / this popup / hidden, saved in `panel-state.conf`). The popup
//! closes after a choice, on Esc and when the window loses the keyboard focus (not while its right-click menu is up).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, Application, ApplicationWindow, DrawingArea};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use normandy_common::draw;
use normandy_common::menu_client::{self, MenuItem};
use normandy_common::tray::applets;

use crate::bar::{self, PanelBar, Rect, SlotIcon, SlotKind, TraySlot};
use crate::paint::{blit, draw_glass_floor, draw_highlight, Look};
use crate::tray_widget::{self, Place};

const ICON: f64 = 22.0;

pub(crate) struct Overflow {
    window: ApplicationWindow,
    area: DrawingArea,
    bar: Rc<PanelBar>,
    audio: Rc<normandy_common::audio::Audio>,
    bar_area: gtk::glib::WeakRef<DrawingArea>,
    /// The entries behind the arrow (key, slot), read when the popup opens.
    slots: RefCell<Vec<(String, TraySlot)>>,
    hover: Cell<Option<usize>>,
    /// The arrow's centre in the bar's coordinates: the popup centres on it, and an applet's popup opens there.
    arrow_cx: Cell<f64>,
    /// Set once the window has had the focus, so a focus loss is told from "not focused yet".
    was_active: Cell<bool>,
    token: RefCell<String>,
}

impl Overflow {
    pub(crate) fn new(
        app: &Application,
        monitor: Option<&gdk::Monitor>,
        bar: Rc<PanelBar>,
        audio: Rc<normandy_common::audio::Audio>,
        bar_area: &DrawingArea,
    ) -> Rc<Self> {
        let window = ApplicationWindow::builder().application(app).title("Normandy Panel Tray").decorated(false).build();
        window.add_css_class("normandy");
        window.init_layer_shell();
        window.set_monitor(monitor);
        window.set_namespace(Some("normandy-panel-tray"));
        window.set_layer(Layer::Overlay);
        window.set_keyboard_mode(KeyboardMode::OnDemand);
        window.set_exclusive_zone(-1);
        let area = DrawingArea::new();
        area.add_css_class("normandy-area");
        window.set_child(Some(&area));
        let this = Rc::new(Self {
            window,
            area,
            bar,
            audio,
            bar_area: bar_area.downgrade(),
            slots: RefCell::new(Vec::new()),
            hover: Cell::new(None),
            arrow_cx: Cell::new(0.0),
            was_active: Cell::new(false),
            token: RefCell::new(String::new()),
        });
        this.connect();
        this
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.area.set_draw_func({
            let weak = weak.clone();
            move |area, cr, w, h| {
                if let Some(me) = weak.upgrade() {
                    me.draw(area, cr, w as f64, h as f64);
                }
            }
        });
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion({
            let weak = weak.clone();
            move |_, x, y| {
                let Some(me) = weak.upgrade() else { return };
                let hit = tray_widget::grid_hit(me.slots.borrow().len(), x, y);
                if hit != me.hover.get() {
                    me.hover.set(hit);
                    me.area.queue_draw();
                }
            }
        });
        motion.connect_leave({
            let weak = weak.clone();
            move |_| {
                if let Some(me) = weak.upgrade() {
                    me.hover.set(None);
                    me.area.queue_draw();
                }
            }
        });
        self.area.add_controller(motion);

        let click = gtk::GestureClick::new();
        click.set_button(0);
        click.connect_pressed({
            let weak = weak.clone();
            move |_, _, _, _| {
                if let Some(me) = weak.upgrade() {
                    *me.token.borrow_mut() = bar::click_token(&me.area); // asked on the press, as the bar's clicks do (D16)
                }
            }
        });
        click.connect_released({
            let weak = weak.clone();
            move |gesture, _, x, y| {
                let Some(me) = weak.upgrade() else { return };
                let Some(i) = tray_widget::grid_hit(me.slots.borrow().len(), x, y) else { return };
                me.activate(i, gesture.current_button(), x, y);
            }
        });
        self.area.add_controller(click);

        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed({
            let weak = weak.clone();
            move |_, key, _, _| {
                if key == gdk::Key::Escape {
                    if let Some(me) = weak.upgrade() {
                        me.close();
                    }
                    return gtk::glib::Propagation::Stop;
                }
                gtk::glib::Propagation::Proceed
            }
        });
        self.window.add_controller(keys);

        self.window.connect_is_active_notify({
            let weak = weak.clone();
            move |w| {
                let Some(me) = weak.upgrade() else { return };
                if w.is_active() {
                    me.was_active.set(true);
                } else if me.was_active.get() && !menu_client::is_open() {
                    me.close();
                }
            }
        });
    }

    /// The window goes with the bar's.
    pub(crate) fn destroy(&self) {
        self.window.destroy();
    }

    fn close(&self) {
        self.was_active.set(false);
        self.window.set_visible(false);
    }

    /// Opens the popup over the arrow whose centre is `arrow_cx` (bar coordinates), or closes it when it is open.
    pub(crate) fn toggle(&self, arrow_cx: f64) {
        if self.window.is_visible() {
            self.close();
            return;
        }
        let Some(bar_area) = self.bar_area.upgrade() else { return };
        let Some(surface) = bar::layer_surface(&bar_area) else { return };
        *self.slots.borrow_mut() = self.bar.overflow_slots(&self.audio);
        let n = self.slots.borrow().len();
        let (w, h) = tray_widget::grid_size(n);
        self.arrow_cx.set(arrow_cx);
        self.hover.set(None);
        self.area.set_content_width(w.ceil() as i32);
        self.area.set_content_height(h.ceil() as i32);
        self.window.set_default_size(w.ceil() as i32, h.ceil() as i32);
        // beside the bar's inner edge, 4 px of air; centred on the arrow, kept 4 px inside the output
        let top = applets::anchor_name(&surface) == "top";
        self.window.set_anchor(Edge::Top, top);
        self.window.set_anchor(Edge::Bottom, !top);
        self.window.set_anchor(Edge::Left, true);
        self.window.set_margin(Edge::Top, if top { bar_area.height() + 4 } else { 0 });
        self.window.set_margin(Edge::Bottom, if top { 0 } else { bar_area.height() + 4 });
        let (ox, _) = surface.origin((bar_area.width() as f64, bar_area.height() as f64));
        let left = (ox + arrow_cx - w / 2.0).clamp(4.0, (surface.output_size.0 - w - 4.0).max(4.0));
        self.window.set_margin(Edge::Left, left.round() as i32);
        self.window.set_visible(true);
        self.window.present();
    }

    fn draw(&self, area: &DrawingArea, cr: &gtk::cairo::Context, w: f64, h: f64) {
        let pal = &self.bar.palette;
        let scale = area.scale_factor().max(1) as f64;
        draw_glass_floor(cr, w, h, pal);
        cr.rectangle(0.5, 0.5, w - 1.0, h - 1.0);
        draw::set_source(cr, pal.accent, 0.9);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        let slots = self.slots.borrow();
        for (i, (_, slot)) in slots.iter().enumerate() {
            let (x, y, cw, ch) = tray_widget::grid_cell(slots.len(), i);
            let r = Rect { x, y, w: cw, h: ch };
            if self.hover.get() == Some(i) {
                draw_highlight(cr, r, Look::Hover, pal);
            }
            let px = (ICON * scale).round() as i32;
            let pixbuf = match &slot.icon {
                SlotIcon::Name(name) => self.bar.icons.get(name, px),
                SlotIcon::Item(item) => tray_widget::item_pixbuf(&self.bar.icons, item, px, pal.icon_ink),
            };
            if let Some(pixbuf) = pixbuf {
                blit(cr, &pixbuf, Rect { x: r.cx() - ICON / 2.0, y: r.cy() - ICON / 2.0, w: ICON, h: ICON }, 1.0, scale);
            }
        }
    }

    /// A click on entry `i` (`button` 1 = left, 2 = middle, 3 = right) at (x, y) of the popup.
    fn activate(self: &Rc<Self>, i: usize, button: u32, x: f64, y: f64) {
        let Some((key, slot)) = self.slots.borrow().get(i).cloned() else { return };
        let Some(bar_area) = self.bar_area.upgrade() else { return };
        let token = self.token.borrow().clone();
        // the same point an arrow-side click would have: the bar's inner edge over the arrow
        let menu_at = bar::menu_point(&bar_area, self.arrow_cx.get());
        let click_at = bar::click_on_output(&bar_area, self.arrow_cx.get(), bar_area.height() as f64 / 2.0).unwrap_or((menu_at.x, menu_at.y));
        match (button, &slot.kind) {
            (1, SlotKind::Builtin(k)) => {
                self.close();
                if k == "org.kde.plasma.keyboardlayout" {
                    bar::switch_keyboard_layout();
                } else {
                    bar::open_applet_popup(&bar_area, k, self.arrow_cx.get(), &token);
                }
            }
            (2, SlotKind::Builtin(k)) => {
                if let Some(action) = crate::applet_actions::action_for(k, crate::applet_actions::Input::Middle) {
                    self.close();
                    if action == crate::applet_actions::AppletAction::OpenPopup {
                        bar::open_applet_popup(&bar_area, k, self.arrow_cx.get(), &token);
                    } else {
                        crate::applet_actions::perform(&self.bar, action);
                    }
                }
            }
            (b @ (1 | 2), SlotKind::Sni(address)) => {
                self.close();
                self.bar.tray_click(address, b, click_at.0, click_at.1, &token, &menu_at);
            }
            (3, _) => self.entry_menu(&key, &slot, x, y, click_at, menu_at, token),
            _ => {}
        }
    }

    /// The right-click menu of an entry: the app's own menu (apps only), then where the entry shows.
    #[allow(clippy::too_many_arguments)]
    fn entry_menu(self: &Rc<Self>, key: &str, slot: &TraySlot, x: f64, y: f64, click_at: (i32, i32), menu_at: bar::MenuPoint, token: String) {
        let Some(surface) = bar::layer_surface(&self.area) else { return };
        let current = self.bar.tray_entries().into_iter().find(|e| e.key == key).map(|e| e.place);
        let mut items = Vec::new();
        if matches!(slot.kind, SlotKind::Sni(_)) {
            items.push(MenuItem::action("app", "App menu").icon("application-menu"));
            items.push(MenuItem::separator());
        }
        let place = |id: &str, label: &str, p: Place| MenuItem::action(id, label).checked(current == Some(p));
        items.push(place("bar", "Show in the tray", Place::Bar));
        items.push(place("popup", "Keep in this popup", Place::Popup));
        items.push(place("hidden", "Hide", Place::Hidden));
        let (me, key, kind) = (Rc::clone(self), key.to_string(), slot.kind.clone());
        menu_client::popup(&self.area, &surface, x, y, &items, move |id| match (id, &kind) {
            ("app", SlotKind::Sni(address)) => {
                me.close();
                me.bar.tray_click(address, 3, click_at.0, click_at.1, &token, &menu_at);
            }
            (id, _) => {
                if let Some(p) = Place::parse(id) {
                    me.bar.set_tray_place(&key, p);
                    me.close();
                }
            }
        });
    }
}
