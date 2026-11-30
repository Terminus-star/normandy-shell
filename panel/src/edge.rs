//! KWin's auto-hide and slide protocols for a panel window (plan A5c, docs/plan-a5-visibility.md). Proven by the spike
//! (`examples/autohide_spike.rs`): on GTK's OWN Wayland connection (`gdk4-wayland` hands out the `wl_display`; a second event
//! queue on it, as launcher/src/blur.rs does for blur) we bind
//!   - `kde_screen_edge_manager_v1`: `activate()` on a panel's auto-hide object makes KWin hide the surface and show it again
//!     when the pointer hits the screen edge; `deactivate()` keeps it shown. KWin never hides it again by itself and sends no
//!     event when it un-hides: the panel slides in under the pointer and GTK's pointer-enter is what tells us;
//!   - `org_kde_kwin_slide_manager`: marks the surface for KWin's sliding-popups effect (Plasma's `slideWindow`), so the hide
//!     and show are the usual slide, with KDE's animation speed.
//!
//! The slide mark is double-buffered state of the surface, applied by GTK's next commit (before the first buffer, because both
//! are made right after `present()`). Without these globals (not KWin) `EdgeHide::new` is None and the panel never hides.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gdk4_wayland::prelude::*;
use gtk::prelude::*;
use gtk::ApplicationWindow;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols_plasma::screen_edge::v1::client::{
    kde_auto_hide_screen_edge_v1::KdeAutoHideScreenEdgeV1,
    kde_screen_edge_manager_v1::{Border, KdeScreenEdgeManagerV1},
};
use wayland_protocols_plasma::slide::client::{org_kde_kwin_slide::OrgKdeKwinSlide, org_kde_kwin_slide_manager::OrgKdeKwinSlideManager};

use crate::defs::PanelEdge;

/// The queue's state: none of these objects sends an event we use.
struct Idle;
impl Dispatch<WlRegistry, GlobalListContents> for Idle {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(Idle: ignore KdeScreenEdgeManagerV1);
delegate_noop!(Idle: ignore KdeAutoHideScreenEdgeV1);
delegate_noop!(Idle: ignore OrgKdeKwinSlideManager);
delegate_noop!(Idle: ignore OrgKdeKwinSlide);

/// The process's one binding of the two managers on GTK's connection.
struct Shared {
    conn: Connection,
    queue: EventQueue<Idle>,
    edges: KdeScreenEdgeManagerV1,
    slides: Option<OrgKdeKwinSlideManager>,
}

thread_local! {
    /// None until tried; then Some(None) when this compositor has no such protocol (logged once, not tried again).
    static SHARED: RefCell<Option<Option<Rc<Shared>>>> = const { RefCell::new(None) };
}

fn shared(window: &ApplicationWindow) -> Option<Rc<Shared>> {
    SHARED.with(|slot| {
        let mut slot = slot.borrow_mut();
        slot.get_or_insert_with(|| {
            let found = bind(window);
            if let Err(why) = &found {
                eprintln!("normandy-panel: no auto-hide ({why}); panels set to hide stay shown");
            }
            found.ok().map(Rc::new)
        })
        .clone()
    })
}

fn bind(window: &ApplicationWindow) -> Result<Shared, String> {
    let display = WidgetExt::display(window).downcast::<gdk4_wayland::WaylandDisplay>().map_err(|_| "not a Wayland display".to_string())?;
    let backend = display.wl_display().and_then(|d| d.backend().upgrade()).ok_or("GDK has no wl_display")?;
    let conn = Connection::from_backend(backend);
    let (globals, queue) = registry_queue_init::<Idle>(&conn).map_err(|e| format!("cannot read the Wayland globals: {e}"))?;
    let edges = globals.bind::<KdeScreenEdgeManagerV1, _, _>(&queue.handle(), 1..=1, ()).map_err(|e| format!("no kde_screen_edge_manager_v1: {e}"))?;
    let slides = globals.bind::<OrgKdeKwinSlideManager, _, _>(&queue.handle(), 1..=1, ()).ok();
    Ok(Shared { conn, queue, edges, slides })
}

/// KWin's auto-hide (and slide mark) of one panel window.
pub struct EdgeHide {
    shared: Rc<Shared>,
    edge: KdeAutoHideScreenEdgeV1,
    slide: Option<OrgKdeKwinSlide>,
    hidden: Cell<bool>,
}

fn border(edge: PanelEdge) -> Border {
    match edge {
        PanelEdge::Top => Border::Top,
        PanelEdge::Bottom => Border::Bottom,
        PanelEdge::Left => Border::Left,
        PanelEdge::Right => Border::Right,
    }
}

/// `org_kde_kwin_slide.location` of the edge the panel slides from.
fn slide_location(edge: PanelEdge) -> u32 {
    match edge {
        PanelEdge::Left => 0,
        PanelEdge::Top => 1,
        PanelEdge::Right => 2,
        PanelEdge::Bottom => 3,
    }
}

impl EdgeHide {
    /// For a window that was just `present()`ed on `edge`. Starts shown (not activated); None without the protocols.
    pub fn new(window: &ApplicationWindow, edge: PanelEdge) -> Option<EdgeHide> {
        let shared = shared(window)?;
        let surface = NativeExt::surface(window)?.downcast::<gdk4_wayland::WaylandSurface>().ok()?.wl_surface()?;
        let qh = shared.queue.handle();
        let hide = shared.edges.get_auto_hide_screen_edge(border(edge), &surface, &qh, ());
        let slide = shared.slides.as_ref().map(|slides| {
            let slide = slides.create(&surface, &qh, ());
            slide.set_location(slide_location(edge));
            slide.set_offset(0);
            slide.commit();
            slide
        });
        // the slide mark is applied by the surface's next commit: ask GTK for one
        if let Some(child) = window.child() {
            child.queue_draw();
        }
        let _ = shared.conn.flush();
        Some(EdgeHide { shared, edge: hide, slide, hidden: Cell::new(false) })
    }

    /// Hide (KWin slides the panel out; the screen edge brings it back) or keep shown. Only a change is sent.
    pub fn set_hidden(&self, hidden: bool) {
        if self.hidden.replace(hidden) == hidden {
            return;
        }
        if hidden {
            self.edge.activate();
        } else {
            self.edge.deactivate();
        }
        let _ = self.shared.conn.flush();
    }
}

impl Drop for EdgeHide {
    fn drop(&mut self) {
        self.edge.destroy();
        if let Some(slide) = &self.slide {
            slide.release();
        }
        let _ = self.shared.conn.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_edge_has_its_border_and_slide_location() {
        assert_eq!(border(PanelEdge::Bottom), Border::Bottom);
        assert_eq!(border(PanelEdge::Right), Border::Right);
        // org_kde_kwin_slide's location enum: left 0, top 1, right 2, bottom 3 (slide.xml)
        let all = [PanelEdge::Left, PanelEdge::Top, PanelEdge::Right, PanelEdge::Bottom];
        assert_eq!(all.map(slide_location), [0, 1, 2, 3]);
    }
}
