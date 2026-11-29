//! `Backing::Blur` and the game-over backdrop: asks the compositor to blur what is behind the launcher.
//!
//! GDK (GTK 4.24) already owns the `ext_background_effect_surface_v1` of every GTK window it maps, and a second one on a
//! surface is a fatal protocol error, so the blur cannot be asked for on the launcher's own surface (nor on a second GTK
//! window). Instead the blur sits on a surface that GDK never sees: a RAW layer-shell surface, made with `wayland-client` on
//! GTK's own connection (`gdk4-wayland` hands out the `wl_display`; a second event queue on it is enough, GTK keeps reading
//! the socket). It is
//!   - a full-output `zwlr_layer_surface_v1` in the Overlay layer (anchored on all four edges, exclusive zone -1, no
//!     keyboard), mapped BEFORE the launcher so it lies below it (layer-shell stacks one layer by mapping order);
//!   - given an empty input region, so every click goes to the launcher above (or the desktop through its gaps);
//!   - filled with a 1x1 fully transparent `wp_single_pixel_buffer` stretched to the output by a `wp_viewport` (no shared
//!     memory file, no big buffer);
//!   - the carrier of the blur: `ext_background_effect_manager_v1.get_background_effect(surface).set_blur_region(...)`
//!     (it needs the manager's `capabilities` event to say blur is supported), else, as a fallback, KDE's older
//!     `org_kde_kwin_blur` on the same surface.
//!
//! The blur region is double-buffered state of that surface and takes effect with its next `wl_surface.commit`, which `set`
//! makes. The region is in surface coordinates, which are the output's (the launcher is full-screen or centred in it).
//! `Blur` is made ONCE at the program's start (when `blur = on` in launcher.conf; off creates nothing) and kept: `set` maps
//! it (attach + region + commit) when the launcher is shown, `unmap` takes it off the screen when it hides. KWin closes a layer
//! surface that is given a null buffer, so `unmap` destroys the surface and makes the next one at once (its configure arrives
//! while hidden); the globals, the manager and the pixel buffer are never made again.

use gdk4_wayland::prelude::*;
use gtk::gdk;
use wayland_client::globals::{registry_queue_init, GlobalList, GlobalListContents};
use wayland_client::protocol::{wl_buffer::WlBuffer, wl_compositor::WlCompositor, wl_region::WlRegion, wl_registry::WlRegistry, wl_surface::WlSurface};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::{self, Capability, ExtBackgroundEffectManagerV1},
    ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
};
use wayland_protocols::wp::single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1;
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols_plasma::blur::client::{org_kde_kwin_blur::OrgKdeKwinBlur, org_kde_kwin_blur_manager::OrgKdeKwinBlurManager};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{self, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

/// The queue's state: what the compositor told us.
#[derive(Default)]
struct Idle {
    /// The `ext_background_effect_v1` manager said it can blur (its `capabilities` event).
    ext_can_blur: bool,
    /// The size the compositor gave the layer surface (its last `configure`, already acknowledged).
    size: Option<(i32, i32)>,
    /// How many configures arrived so far (a re-map waits for one more than at the unmap).
    configures: u64,
    /// The compositor closed the layer surface (its output went away).
    closed: bool,
}

impl Dispatch<WlRegistry, GlobalListContents> for Idle {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<ExtBackgroundEffectManagerV1, ()> for Idle {
    fn event(state: &mut Self, _: &ExtBackgroundEffectManagerV1, event: ext_background_effect_manager_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let ext_background_effect_manager_v1::Event::Capabilities { flags } = event {
            state.ext_can_blur = matches!(flags, WEnum::Value(f) if f.contains(Capability::Blur));
        }
    }
}
impl Dispatch<ZwlrLayerSurfaceV1, ()> for Idle {
    fn event(state: &mut Self, layer: &ZwlrLayerSurfaceV1, event: zwlr_layer_surface_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                layer.ack_configure(serial);
                state.size = Some((width.max(1) as i32, height.max(1) as i32));
                state.configures += 1;
            }
            zwlr_layer_surface_v1::Event::Closed => state.closed = true,
            _ => {}
        }
    }
}
delegate_noop!(Idle: ignore WlCompositor);
delegate_noop!(Idle: ignore WlRegion);
delegate_noop!(Idle: ignore WlSurface);
delegate_noop!(Idle: ignore WlBuffer);
delegate_noop!(Idle: ignore ExtBackgroundEffectSurfaceV1);
delegate_noop!(Idle: ignore OrgKdeKwinBlurManager);
delegate_noop!(Idle: ignore OrgKdeKwinBlur);
delegate_noop!(Idle: ignore ZwlrLayerShellV1);
delegate_noop!(Idle: ignore WpViewporter);
delegate_noop!(Idle: ignore WpViewport);
delegate_noop!(Idle: ignore WpSinglePixelBufferManagerV1);

/// The compositor's blur manager, and the blur object once one is made (both on the blur surface).
enum Backend {
    Ext { manager: ExtBackgroundEffectManagerV1, effect: Option<ExtBackgroundEffectSurfaceV1> },
    Kde { manager: OrgKdeKwinBlurManager, blur: Option<OrgKdeKwinBlur> },
}

/// The blur surface and what blurs it.
pub struct Blur {
    conn: Connection,
    queue: EventQueue<Idle>,
    state: Idle,
    compositor: WlCompositor,
    backend: Backend,
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: WpViewport,
    buffer: WlBuffer,
    layer_shell: ZwlrLayerShellV1,
    viewporter: WpViewporter,
    /// The size the surface was last committed for (the viewport's destination).
    applied: Option<(i32, i32)>,
    /// A buffer is attached: the surface is on screen (below the launcher).
    mapped: bool,
    /// The configure count when the current surface was made: it may be mapped once a later configure arrived.
    created_at: u64,
    /// The region asked for while the surface waited for that configure; `poll` applies it.
    pending: Option<Vec<(i32, i32, i32, i32)>>,
}

/// A fresh blur surface: empty input region, a full-output Overlay layer surface (initial commit sent, so the compositor's
/// configure follows) and its viewport.
fn make_layer(compositor: &WlCompositor, layer_shell: &ZwlrLayerShellV1, viewporter: &WpViewporter, qh: &QueueHandle<Idle>) -> (WlSurface, ZwlrLayerSurfaceV1, WpViewport) {
    let surface = compositor.create_surface(qh, ());
    // an empty input region: the blur surface never takes a click or a hover
    let none = compositor.create_region(qh, ());
    surface.set_input_region(Some(&none));
    none.destroy();
    let layer = layer_shell.get_layer_surface(&surface, None, zwlr_layer_shell_v1::Layer::Overlay, "normandy-launcher-blur".to_string(), qh, ());
    layer.set_size(0, 0); // 0 x 0 with all four edges anchored: the whole output
    layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    surface.commit(); // the initial commit without a buffer asks for the configure
    let viewport = viewporter.get_viewport(&surface, qh, ());
    (surface, layer, viewport)
}

impl Blur {
    /// Which protocol blurs (for the log).
    pub fn protocol(&self) -> &'static str {
        match self.backend {
            Backend::Ext { .. } => "ext_background_effect_v1 on a raw layer-shell surface",
            Backend::Kde { .. } => "org_kde_kwin_blur on a raw layer-shell surface",
        }
    }

    /// The size of the blur surface (the output), once the compositor has configured it. (No caller since the launcher's own
    /// surface always fills the output too: the animation made it full-screen in every mode.)
    #[allow(dead_code)]
    pub fn size(&self) -> Option<(i32, i32)> {
        self.state.size
    }

    /// Binds `ext_background_effect_manager_v1` and waits for its `capabilities`; Err when it is missing or cannot blur.
    fn bind_ext(globals: &GlobalList, queue: &mut EventQueue<Idle>, state: &mut Idle) -> Result<ExtBackgroundEffectManagerV1, String> {
        let manager = globals
            .bind::<ExtBackgroundEffectManagerV1, _, _>(&queue.handle(), 1..=1, ())
            .map_err(|_| "no ext_background_effect_manager_v1".to_string())?;
        // the capabilities event follows the bind: one round trip brings it in
        queue.roundtrip(state).map_err(|e| format!("round trip failed: {e}"))?;
        if state.ext_can_blur {
            Ok(manager)
        } else {
            Err("ext_background_effect_manager_v1 offers no blur capability".to_string())
        }
    }

    /// Makes the blur surface and maps it (so call this BEFORE presenting the launcher: it stays below). Err (with the
    /// reason) when the display is not a Wayland one or the compositor lacks a blur protocol or a protocol the surface needs.
    pub fn new(display: &gdk::Display) -> Result<Blur, String> {
        let wl_display = display
            .clone()
            .downcast::<gdk4_wayland::WaylandDisplay>()
            .map_err(|_| "the display is not a Wayland one".to_string())?
            .wl_display()
            .ok_or("GDK has no wl_display")?;
        let backend = wl_display.backend().upgrade().ok_or("the Wayland connection is gone")?;
        let conn = Connection::from_backend(backend);
        let (globals, mut queue) = registry_queue_init::<Idle>(&conn).map_err(|e| format!("cannot read the Wayland globals: {e}"))?;
        let qh = queue.handle();
        let mut state = Idle::default();
        let backend = match Blur::bind_ext(&globals, &mut queue, &mut state) {
            Ok(manager) => Backend::Ext { manager, effect: None },
            Err(ext_reason) => match globals.bind::<OrgKdeKwinBlurManager, _, _>(&qh, 1..=1, ()) {
                Ok(manager) => Backend::Kde { manager, blur: None },
                Err(_) => return Err(format!("{ext_reason}, and no org_kde_kwin_blur_manager")),
            },
        };
        let compositor = globals.bind::<WlCompositor, _, _>(&qh, 1..=4, ()).map_err(|e| format!("no wl_compositor: {e}"))?;
        let layer_shell = globals.bind::<ZwlrLayerShellV1, _, _>(&qh, 1..=4, ()).map_err(|e| format!("no zwlr_layer_shell_v1: {e}"))?;
        let viewporter = globals.bind::<WpViewporter, _, _>(&qh, 1..=1, ()).map_err(|e| format!("no wp_viewporter: {e}"))?;
        let pixel = globals
            .bind::<WpSinglePixelBufferManagerV1, _, _>(&qh, 1..=1, ())
            .map_err(|e| format!("no wp_single_pixel_buffer_manager_v1: {e}"))?;

        let (surface, layer, viewport) = make_layer(&compositor, &layer_shell, &viewporter, &qh);
        let buffer = pixel.create_u32_rgba_buffer(0, 0, 0, 0, &qh, ());

        let mut blur = Blur { conn, queue, state, compositor, backend, surface, layer, viewport, buffer, layer_shell, viewporter, applied: None, mapped: false, created_at: 0, pending: None };
        for _ in 0..5 {
            if blur.state.size.is_some() || blur.state.closed {
                break;
            }
            blur.queue.roundtrip(&mut blur.state).map_err(|e| format!("round trip failed: {e}"))?;
        }
        if blur.state.size.is_none() {
            return Err("the compositor never configured the blur surface".to_string());
        }
        // Made once, at the program's start (these round trips are not on the show path). The surface is configured but has
        // no buffer yet: it is not on screen until `set` maps it.
        Ok(blur)
    }

    /// Events the compositor sent for this queue: what GTK's own reading has already queued, plus whatever waits in the
    /// socket (read without blocking).
    fn pump(&mut self) {
        if let Some(guard) = self.queue.prepare_read() {
            let _ = guard.read();
        }
        let _ = self.queue.dispatch_pending(&mut self.state);
    }

    /// Whether the surface may be mapped now (never unmapped, or a configure arrived after the unmap).
    fn ready(&self) -> bool {
        self.state.configures > self.created_at
    }

    /// Stretches the transparent pixel over the configured size and commits (the first commit with it maps the surface).
    fn present(&mut self) {
        let Some((w, h)) = self.state.size else { return };
        self.viewport.set_destination(w, h);
        self.surface.attach(Some(&self.buffer), 0, 0);
        self.surface.damage_buffer(0, 0, 1, 1);
        self.surface.commit();
        self.applied = Some((w, h));
        self.mapped = true;
    }

    /// Takes the surface off the screen and makes the next one at once: KWin closes a layer surface that is given a null
    /// buffer, so the surface, its layer role, viewport and blur object are destroyed and made anew (their initial commit
    /// is sent now). The compositor's configure for the new one arrives while the launcher is hidden, so the next `set`
    /// only attaches the buffer. The globals, the manager and the pixel buffer are kept.
    pub fn unmap(&mut self) {
        self.pending = None;
        if !self.mapped {
            return;
        }
        match &mut self.backend {
            Backend::Ext { effect, .. } => {
                if let Some(e) = effect.take() {
                    e.destroy();
                }
            }
            Backend::Kde { blur, .. } => {
                if let Some(b) = blur.take() {
                    b.release();
                }
            }
        }
        self.viewport.destroy();
        self.layer.destroy();
        self.surface.destroy();
        let qh = self.queue.handle();
        let (surface, layer, viewport) = make_layer(&self.compositor, &self.layer_shell, &self.viewporter, &qh);
        (self.surface, self.layer, self.viewport) = (surface, layer, viewport);
        self.created_at = self.state.configures;
        self.mapped = false;
        self.applied = None;
        let _ = self.conn.flush();
    }

    /// Applies the region a `set` had to put off, once the configure has come; true when it was applied.
    pub fn poll(&mut self) -> bool {
        self.pump();
        if self.state.closed {
            self.pending = None;
            return false;
        }
        match self.pending.take() {
            Some(rects) if self.ready() => self.set(&rects),
            other => {
                self.pending = other;
                false
            }
        }
    }

    /// Blurs what is behind the union of `rects` (x, y, w, h in surface px, clipped by the compositor); replaces an earlier
    /// region. Also follows a new configure (the output changed size). Maps the surface if it is not on screen. Returns false
    /// when the surface cannot be mapped yet (it waits for the compositor's configure after an unmap; the region is kept and
    /// `poll` applies it), true once the region is committed on a mapped surface.
    pub fn set(&mut self, rects: &[(i32, i32, i32, i32)]) -> bool {
        let qh = self.queue.handle();
        self.pump();
        if self.state.closed {
            return false;
        }
        if !self.mapped && !self.ready() {
            self.pending = Some(rects.to_vec());
            return false;
        }
        if !self.mapped || self.applied != self.state.size {
            self.present();
        }
        let region = self.compositor.create_region(&qh, ());
        for &(x, y, w, h) in rects {
            region.add(x, y, w, h);
        }
        match &mut self.backend {
            Backend::Ext { manager, effect } => {
                let effect = effect.get_or_insert_with(|| manager.get_background_effect(&self.surface, &qh, ()));
                effect.set_blur_region(Some(&region));
            }
            Backend::Kde { manager, blur } => {
                let blur = blur.get_or_insert_with(|| manager.create(&self.surface, &qh, ()));
                blur.set_region(Some(&region));
                blur.commit();
            }
        }
        region.destroy();
        self.surface.commit();
        let _ = self.conn.flush();
        true
    }

    /// Takes the blur off the surface (the backing changed); the transparent surface stays mapped.
    pub fn clear(&mut self) {
        match &mut self.backend {
            Backend::Ext { effect, .. } => {
                if let Some(e) = effect.take() {
                    e.destroy(); // the region is removed on the next commit
                }
            }
            Backend::Kde { manager, blur } => {
                if let Some(b) = blur.take() {
                    manager.unset(&self.surface);
                    b.release();
                }
            }
        }
        self.surface.commit();
        let _ = self.conn.flush();
    }
}

impl Drop for Blur {
    /// Destroys everything (the blur object first, the surface last): the blur surface unmaps.
    fn drop(&mut self) {
        match &mut self.backend {
            Backend::Ext { effect, .. } => {
                if let Some(e) = effect.take() {
                    e.destroy();
                }
            }
            Backend::Kde { manager, blur } => {
                if let Some(b) = blur.take() {
                    manager.unset(&self.surface);
                    b.release();
                }
            }
        }
        self.viewport.destroy();
        self.layer.destroy();
        self.surface.destroy();
        self.buffer.destroy();
        let _ = self.conn.flush();
    }
}
