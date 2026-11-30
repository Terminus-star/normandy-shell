//! A5a spike (docs/plan-a5-visibility.md): does KWin auto-hide OUR gtk4-layer-shell panel through `kde_screen_edge_manager_v1`,
//! the way plasmashell's auto-hide panels do (shell/autohidescreenedge.cpp)? Not part of the panel; run by hand, owner present:
//!
//!   cargo run --release -p normandy-panel --example autohide_spike
//!
//! What it does, then exits by itself after 25 s (nothing left running):
//!   0 s  a 40 px orange test strip appears along the bottom of the first screen (layer Top, namespace `normandy-spike`);
//!   3 s  `activate()`: KWin should hide it (slid out by its sliding-popups effect);
//!        push the pointer against the bottom edge: KWin should show it again; moving away should NOT hide it (we would
//!        call activate() again, like Plasma; the spike only logs pointer enter / leave);
//!  18 s  `deactivate()`: it should be shown and stay;
//!  25 s  quit.
//! Everything is logged to stderr with the time.

use std::time::Instant;

use gdk4_wayland::prelude::*;
use gtk::prelude::*;
use gtk4_layer_shell::{Edge, Layer, LayerShell};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{delegate_noop, Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols_plasma::slide::client::{org_kde_kwin_slide::OrgKdeKwinSlide, org_kde_kwin_slide_manager::OrgKdeKwinSlideManager};
use wayland_protocols_plasma::screen_edge::v1::client::{
    kde_auto_hide_screen_edge_v1::KdeAutoHideScreenEdgeV1,
    kde_screen_edge_manager_v1::{Border, KdeScreenEdgeManagerV1},
};

struct State;
impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(State: ignore KdeScreenEdgeManagerV1);
delegate_noop!(State: ignore KdeAutoHideScreenEdgeV1);
delegate_noop!(State: ignore OrgKdeKwinSlideManager);
delegate_noop!(State: ignore OrgKdeKwinSlide);

fn main() {
    let start = Instant::now();
    let log = move |what: &str| eprintln!("[spike {:5.2} s] {what}", start.elapsed().as_secs_f64());
    let app = gtk::Application::builder().application_id("io.github.terminus_star.NormandyAutohideSpike").build();
    app.connect_activate(move |app| {
        let window = gtk::ApplicationWindow::builder().application(app).title("Normandy auto-hide spike").build();
        window.init_layer_shell();
        window.set_layer(Layer::Top);
        window.set_namespace(Some("normandy-spike"));
        window.set_anchor(Edge::Bottom, true);
        window.set_anchor(Edge::Left, true);
        window.set_anchor(Edge::Right, true);
        window.set_exclusive_zone(-1);
        window.set_default_size(1, 40);
        let area = gtk::DrawingArea::new();
        area.set_content_height(40);
        // detail to judge the motion by: a dark-to-orange gradient, a bright top edge, ticks every 40 px and a label
        area.set_draw_func(|_, cr, w, h| {
            let (w, h) = (w as f64, h as f64);
            let g = gtk::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
            g.add_color_stop_rgb(0.0, 1.0, 0.55, 0.15);
            g.add_color_stop_rgb(1.0, 0.25, 0.08, 0.02);
            let _ = cr.set_source(&g);
            cr.rectangle(0.0, 0.0, w, h);
            let _ = cr.fill();
            cr.set_source_rgb(1.0, 0.85, 0.5);
            cr.rectangle(0.0, 0.0, w, 2.0);
            let _ = cr.fill();
            cr.set_line_width(1.0);
            let mut x = 0.5;
            while x < w {
                cr.move_to(x, 2.0);
                cr.line_to(x, if (x as i64 / 40) % 5 == 0 { h * 0.6 } else { h * 0.3 });
                x += 40.0;
            }
            let _ = cr.stroke();
            cr.select_font_face("Sans", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Bold);
            cr.set_font_size(16.0);
            cr.move_to(w / 2.0 - 120.0, h * 0.75);
            let _ = cr.show_text("NORMANDY AUTO-HIDE SPIKE");
        });
        let motion = gtk::EventControllerMotion::new();
        motion.connect_enter(move |_, _, _| log("pointer entered the strip"));
        motion.connect_leave(move |_| log("pointer left the strip"));
        area.add_controller(motion);
        window.set_child(Some(&area));
        window.present();
        log("strip presented");

        // GTK's own connection (a second event queue on it, as launcher/src/blur.rs) and the strip's own wl_surface
        let Some(display) = gtk::prelude::WidgetExt::display(&window).downcast::<gdk4_wayland::WaylandDisplay>().ok() else {
            log("not a Wayland display: nothing to test");
            return;
        };
        let Some(backend) = display.wl_display().and_then(|d| d.backend().upgrade()) else {
            log("GDK has no wl_display");
            return;
        };
        let conn = Connection::from_backend(backend);
        let Some(surface) = gtk::prelude::NativeExt::surface(&window).and_then(|s| s.downcast::<gdk4_wayland::WaylandSurface>().ok()).and_then(|s| s.wl_surface())
        else {
            log("the strip has no wl_surface");
            return;
        };
        let (globals, queue) = match registry_queue_init::<State>(&conn) {
            Ok(v) => v,
            Err(e) => return log(&format!("cannot read the globals: {e}")),
        };
        let manager = match globals.bind::<KdeScreenEdgeManagerV1, _, _>(&queue.handle(), 1..=1, ()) {
            Ok(m) => m,
            Err(e) => return log(&format!("KWin offers no kde_screen_edge_manager_v1: {e}")),
        };
        let edge = manager.get_auto_hide_screen_edge(Border::Bottom, &surface, &queue.handle(), ());
        log("got kde_auto_hide_screen_edge_v1 for the strip's surface (bottom border)");
        // Plasma's KWindowEffects::slideWindow(edge): marks the surface for KWin's sliding-popups effect (location bottom = 3,
        // offset 0 = from the screen edge). It is double-buffered surface state, so GTK's next frame commit applies it.
        // NORMANDY_SPIKE_SLIDE=0 leaves the slide mark out (run 1's behaviour), to compare the two
        let want_slide = std::env::var("NORMANDY_SPIKE_SLIDE").map_or(true, |v| v != "0");
        let slide = match globals.bind::<OrgKdeKwinSlideManager, _, _>(&queue.handle(), 1..=1, ()) {
            Ok(_) if !want_slide => {
                log("slide mark left out (NORMANDY_SPIKE_SLIDE=0)");
                None
            }
            Ok(slides) => {
                let slide = slides.create(&surface, &queue.handle(), ());
                slide.set_location(3);
                slide.set_offset(0);
                slide.commit();
                area.queue_draw();
                log("slide mark set (bottom edge), as plasmashell does for its panels");
                Some((slides, slide))
            }
            Err(e) => {
                log(&format!("KWin offers no org_kde_kwin_slide_manager: {e}"));
                None
            }
        };
        let _ = conn.flush();

        let keep = std::rc::Rc::new((conn, queue, manager, edge, slide));
        let k = keep.clone();
        glib::timeout_add_seconds_local_once(3, move || {
            k.3.activate();
            let _ = k.0.flush();
            log("activate(): KWin should hide the strip now; push the pointer to the bottom edge to show it");
        });
        let k = keep.clone();
        glib::timeout_add_seconds_local_once(18, move || {
            k.3.deactivate();
            let _ = k.0.flush();
            log("deactivate(): the strip should be shown and stay");
        });
        let app = app.clone();
        glib::timeout_add_seconds_local_once(25, move || {
            keep.3.destroy();
            keep.2.destroy();
            let _ = keep.0.flush();
            log("done, quitting");
            app.quit();
        });
    });
    app.run_with_args::<&str>(&[]);
}
