//! The desktop-icon layer (plan: docs/plan-desktop-layer.md). It replaces Plasma's Folder View icons with our own
//! Mass Effect-styled layer while plasmashell keeps drawing the wallpaper.
//!
//! Where it stands (step D2): the folder backend (`source::gio`), the position store (`store`), the grid maths (`grid`),
//! the guard name below, and the surfaces (`surface`: one layer-shell surface per monitor, a placeholder look, clicks on
//! icons logged, empty space click-through to Plasma).

pub mod grid;
pub mod input;
pub mod menu;
pub mod model;
pub mod ops;
pub mod plasma;
pub mod settings;
pub mod source;
pub mod store;
pub mod surface;
pub mod thumbs;
pub mod view;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::gio;

/// The guard name: only one copy of the desktop runs (the same pattern as `io.github.terminus_star.NormandyLauncherService`...).
pub const SERVICE: &str = "io.github.terminus_star.NormandyDesktopService";

/// The desktop module. `start` it once; `stop` gives the name back and removes the surfaces.
pub struct DesktopModule {
    owner: RefCell<Option<gio::OwnerId>>,
    running: Cell<bool>,
    /// Called once the guard name was refused (another copy runs the desktop), so the program can quit.
    on_refused: RefCell<Option<Box<dyn Fn()>>>,
    stopped: Cell<bool>,
    /// The surfaces, built once the guard name is ours (none while another copy runs the desktop).
    desktop: RefCell<Option<Rc<surface::Desktop>>>,
}

impl DesktopModule {
    /// Asks for the guard name; once it is granted the surfaces are built from `opts`.
    pub fn start(opts: surface::Options) -> Rc<Self> {
        let module = Rc::new(Self {
            owner: RefCell::new(None),
            running: Cell::new(false),
            on_refused: RefCell::new(None),
            stopped: Cell::new(false),
            desktop: RefCell::new(None),
        });
        let (acquired, lost) = (Rc::downgrade(&module), Rc::downgrade(&module));
        let owner = gio::bus_own_name(
            gio::BusType::Session,
            SERVICE,
            gio::BusNameOwnerFlags::DO_NOT_QUEUE,
            |_connection, _name| {},
            move |_connection, _name| {
                if let Some(m) = acquired.upgrade() {
                    if m.stopped.get() || m.running.replace(true) {
                        return;
                    }
                    let desktop = surface::Desktop::open(opts.clone());
                    *m.desktop.borrow_mut() = Some(desktop);
                }
            },
            move |_connection, name| {
                let Some(m) = lost.upgrade() else { return };
                let was_running = m.running.replace(false);
                if was_running {
                    m.close_surfaces();
                    eprintln!("normandy-desktop: lost the name {name}; the desktop stopped");
                } else if !m.stopped.get() {
                    eprintln!("normandy-desktop: {name} is taken, another copy runs the desktop; staying off");
                    if let Some(f) = m.on_refused.borrow().as_ref() {
                        f();
                    }
                }
            },
        );
        *module.owner.borrow_mut() = Some(owner);
        module
    }

    /// What to do if another copy already runs the desktop (the program quits).
    pub fn on_refused(&self, f: impl Fn() + 'static) {
        *self.on_refused.borrow_mut() = Some(Box::new(f));
    }

    pub fn is_running(&self) -> bool {
        self.running.get()
    }

    /// Removes the surfaces and gives the name back.
    pub fn stop(&self) {
        self.stopped.set(true);
        self.running.set(false);
        self.close_surfaces();
        if let Some(owner) = self.owner.borrow_mut().take() {
            gio::bus_unown_name(owner);
        }
    }

    fn close_surfaces(&self) {
        let desktop = self.desktop.borrow_mut().take();
        if let Some(desktop) = desktop {
            desktop.close();
        }
    }
}

/// A new, empty folder for a test, inside the workspace's `target/` (never /tmp; nothing is deleted, `target/` goes as a
/// whole). Fresh per call, so a test never sees the files of an earlier run.
#[cfg(test)]
pub(crate) fn test_dir(tag: &str) -> std::path::PathBuf {
    let run = format!("{}-{}", std::process::id(), gtk::glib::real_time());
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/test-desktop").join(tag).join(run);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Tests that run the GLOBAL default main context (timeouts attach to it) must not overlap: one thread owns the context
/// at a time. Hold the returned guard for the whole test.
#[cfg(test)]
pub(crate) fn main_loop_guard() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
