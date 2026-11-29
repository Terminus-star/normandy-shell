//! The launcher's drawing area, with a second way to paint it for the open / close animation.
//!
//! At rest it is a plain `DrawingArea` (the cairo draw function paints the sheet). While the scroll unfolds or rolls up,
//! drawing the whole sheet with cairo on every frame costs about 11 ms of CPU at the 2x scale of this machine's 2560 x 1600
//! screen (against a 5.5 ms frame at 180 Hz), so the area paints from a CACHED TEXTURE of the sheet instead: `snapshot` is
//! overridden to append a few GSK nodes (the optional backdrop colour rect and three clipped, offset copies of the one
//! texture: the top part, the middle, the bottom part; see `view::snapshot_animated`), which the GPU draws. When there is no
//! texture yet (the first frame) the normal cairo path runs, which draws the same three slices.

use std::cell::{Cell, RefCell};

use gtk::glib;
use gtk::subclass::prelude::*;

use crate::view::{self, AnimFrame, PinDragOverlay, SpinOverlay};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct SheetArea {
        /// The frame to paint from the texture (None: paint normally).
        pub frame: Cell<Option<AnimFrame>>,
        /// The cached sheet and the `Ui::stamp` it was drawn for.
        pub texture: RefCell<Option<(gtk::gdk::Texture, u64)>>,
        /// What `snapshot` cost on the texture path (the CPU side only: building the nodes; the GPU draws them later).
        pub stats: Cell<crate::anim::Stats>,
        /// A bar emblem spins: the sheet is painted from the texture (drawn without it) and the emblem over it, turned
        /// (None: paint normally). The animation's `frame` wins over it.
        pub spin: Cell<Option<SpinOverlay>>,
        /// A pin is dragged: the sheet from the texture (drawn without the pins) and the pins' tiles over it, where they
        /// are now (None: paint normally). Wins over `spin`; the animation's `frame` wins over it.
        pub drag: RefCell<Option<PinDragOverlay>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SheetArea {
        const NAME: &'static str = "NormandySheetArea";
        type Type = super::SheetArea;
        type ParentType = gtk::DrawingArea;
    }

    impl ObjectImpl for SheetArea {}

    impl WidgetImpl for SheetArea {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if let (Some(frame), Some((texture, _))) = (self.frame.get(), self.texture.borrow().as_ref()) {
                use gtk::prelude::WidgetExt;
                let started = std::time::Instant::now();
                let obj = self.obj();
                view::snapshot_animated(snapshot, texture, (obj.width() as f64, obj.height() as f64), &frame);
                let mut stats = self.stats.get();
                stats.add(started.elapsed().as_secs_f64() * 1000.0);
                self.stats.set(stats);
                return;
            }
            if let (Some(drag), Some((texture, _))) = (self.drag.borrow().as_ref(), self.texture.borrow().as_ref()) {
                use gtk::prelude::WidgetExt;
                let obj = self.obj();
                view::snapshot_pin_drag(snapshot, texture, (obj.width() as f64, obj.height() as f64), drag);
                return;
            }
            if let (Some(spin), Some((texture, _))) = (self.spin.get(), self.texture.borrow().as_ref()) {
                use gtk::prelude::WidgetExt;
                let obj = self.obj();
                view::snapshot_spin(snapshot, texture, (obj.width() as f64, obj.height() as f64), &spin);
                return;
            }
            self.parent_snapshot(snapshot);
        }
    }

    impl DrawingAreaImpl for SheetArea {}
}

glib::wrapper! {
    pub struct SheetArea(ObjectSubclass<imp::SheetArea>) @extends gtk::DrawingArea, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl SheetArea {
    pub fn new() -> Self {
        glib::Object::new()
    }

    /// The animation frame to paint from the texture, or None for the normal paint.
    pub fn set_frame(&self, frame: Option<AnimFrame>) {
        self.imp().frame.set(frame);
    }

    /// The spinning emblems to paint over the cached sheet, or None for the normal paint.
    pub fn set_spin(&self, spin: Option<SpinOverlay>) {
        self.imp().spin.set(spin);
    }

    /// The pin drag's frame to paint over the cached sheet, or None for the normal paint.
    pub fn set_drag(&self, drag: Option<PinDragOverlay>) {
        *self.imp().drag.borrow_mut() = drag;
    }

    /// Whether a pin drag is being painted (the spin then leaves the cached texture alone).
    pub fn has_drag(&self) -> bool {
        self.imp().drag.borrow().is_some()
    }

    /// The cached sheet, with the stamp of the state it shows.
    pub fn set_texture(&self, texture: Option<(gtk::gdk::Texture, u64)>) {
        *self.imp().texture.borrow_mut() = texture;
    }

    /// The snapshot costs of the texture path since the last call.
    pub fn take_stats(&self) -> crate::anim::Stats {
        self.imp().stats.take()
    }

    /// The stamp of the cached sheet (None: there is none).
    pub fn texture_stamp(&self) -> Option<u64> {
        self.imp().texture.borrow().as_ref().map(|(_, stamp)| *stamp)
    }
}

impl Default for SheetArea {
    fn default() -> Self {
        Self::new()
    }
}
