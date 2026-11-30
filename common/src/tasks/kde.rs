//! The KDE backend: a D-Bus client of `normandy-menu`'s task service (`io.github.terminus_star.NormandyTasks`, menu/README.md),
//! which runs Plasma's libtaskmanager `TasksModel` in the Qt process.
//!
//! Protocol in one paragraph: the client opens a view (OpenView), the service sends `TasksChanged(view)` when the
//! model changes (at most every 50 ms), and the client then calls GetTasks again and replaces its copy. There is no
//! diffing and no model replication: the whole list is small. Refreshes are coalesced here too: while a GetTasks is in
//! flight, further TasksChanged signals only set a "dirty" flag, and one more GetTasks follows the reply.
//! If the helper restarts, its views are gone; the bus name change is watched and every view is opened again.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use gtk::gio::{self, prelude::*};
use gtk::glib;

use super::{Backend, BusState, Task, TaskAction, TaskSource, ViewOptions};

pub const SERVICE: &str = "io.github.terminus_star.NormandyTasks";
pub const PATH: &str = "/io/github/terminus_star/NormandyTasks";
pub const INTERFACE: &str = "io.github.terminus_star.NormandyTasks";

const CALL_TIMEOUT_MS: i32 = 5000;

/// Is the helper on the session bus, or startable by D-Bus activation? (two quick synchronous bus-daemon calls)
pub fn bus_state() -> BusState {
    let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return BusState::default() };
    let ask = |method: &str, args: Option<glib::Variant>| {
        conn.call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            method,
            args.as_ref(),
            None,
            gio::DBusCallFlags::NONE,
            1000,
            gio::Cancellable::NONE,
        )
        .ok()
    };
    BusState {
        tasks_service_owned: ask("NameHasOwner", Some((SERVICE,).to_variant())).and_then(|r| r.get::<(bool,)>()).is_some_and(|(b,)| b),
        tasks_service_activatable: ask("ListActivatableNames", None).and_then(|r| r.get::<(Vec<String>,)>()).is_some_and(|(names,)| names.iter().any(|n| n == SERVICE)),
    }
}

struct ViewState {
    options: ViewOptions,
    tasks: Vec<Task>,
    on_change: Rc<dyn Fn()>,
    on_launchers: Option<Rc<dyn Fn(&[String])>>,
    in_flight: bool,
    dirty: bool,
}

struct Inner {
    connection: gio::DBusConnection,
    views: RefCell<HashMap<String, ViewState>>,
    warned: Cell<bool>,
}

pub struct KdeSource {
    inner: Rc<Inner>,
    _subs: Vec<gio::SignalSubscription>,
}

impl Inner {
    fn call(self: &Rc<Self>, method: &str, args: Option<glib::Variant>, done: impl FnOnce(&Rc<Inner>, Option<glib::Variant>) + 'static) {
        let me = Rc::clone(self);
        let name = method.to_string();
        self.connection.call(Some(SERVICE), PATH, INTERFACE, method, args.as_ref(), None, gio::DBusCallFlags::NONE, CALL_TIMEOUT_MS, gio::Cancellable::NONE, move |result| match result {
            Ok(reply) => done(&me, Some(reply)),
            Err(e) => {
                if !me.warned.replace(true) {
                    eprintln!("tasks: {SERVICE}.{name} failed ({e}); is normandy-menu running?");
                }
                done(&me, None);
            }
        });
    }

    fn open(self: &Rc<Self>, view: &str) {
        let Some(options) = self.views.borrow().get(view).map(|v| v.options.clone()) else { return };
        let view_name = view.to_string();
        // (s a{sv}): a tuple built from parts, because a Variant inside a Rust tuple would be boxed as "v"
        let args = glib::Variant::tuple_from_iter([view.to_variant(), options.to_variant()]);
        self.call("OpenView", Some(args), move |inner, reply| {
            if reply.is_some() {
                Inner::refresh(inner, &view_name);
            }
        });
    }

    /// GetTasks, with at most one call in flight per view.
    fn refresh(self: &Rc<Self>, view: &str) {
        {
            let mut views = self.views.borrow_mut();
            let Some(state) = views.get_mut(view) else { return };
            if state.in_flight {
                state.dirty = true;
                return;
            }
            state.in_flight = true;
            state.dirty = false;
        }
        let view_name = view.to_string();
        self.call("GetTasks", Some((view,).to_variant()), move |inner, reply| {
            let parsed = reply.and_then(|r| Task::list_from_variant(&r.child_value(0)));
            let (notify, again) = {
                let mut views = inner.views.borrow_mut();
                let Some(state) = views.get_mut(&view_name) else { return };
                state.in_flight = false;
                let changed = match parsed {
                    Some(list) if list != state.tasks => {
                        state.tasks = list;
                        true
                    }
                    _ => false,
                };
                (changed.then(|| Rc::clone(&state.on_change)), state.dirty)
            };
            // callbacks run with no borrow held: they may call back into the source
            if let Some(cb) = notify {
                cb();
            }
            if again {
                Inner::refresh(inner, &view_name);
            }
        });
    }
}

impl KdeSource {
    /// None without a session bus. The helper itself may start later or be activated by the first call.
    pub fn new() -> Option<Self> {
        let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
        let inner = Rc::new(Inner { connection: connection.clone(), views: RefCell::new(HashMap::new()), warned: Cell::new(false) });

        let signal = |weak: Weak<Inner>, member: &str, handle: fn(&Rc<Inner>, &glib::Variant)| {
            connection.subscribe_to_signal(Some(SERVICE), Some(INTERFACE), Some(member), Some(PATH), None, gio::DBusSignalFlags::NONE, move |s| {
                if let Some(inner) = weak.upgrade() {
                    handle(&inner, s.parameters);
                }
            })
        };
        let on_tasks = signal(Rc::downgrade(&inner), "TasksChanged", |inner, p| {
            if let Some((view,)) = p.get::<(String,)>() {
                Inner::refresh(inner, &view);
            }
        });
        let on_launchers = signal(Rc::downgrade(&inner), "LaunchersChanged", |inner, p| {
            let Some((view, launchers)) = p.get::<(String, Vec<String>)>() else { return };
            let cb = {
                let mut views = inner.views.borrow_mut();
                views.get_mut(&view).and_then(|v| {
                    v.options.launchers = launchers.clone();
                    v.on_launchers.clone()
                })
            };
            if let Some(cb) = cb {
                cb(&launchers);
            }
        });
        // The helper (re)started: its views are gone, open ours again.
        let weak = Rc::downgrade(&inner);
        let on_owner = connection.subscribe_to_signal(
            Some("org.freedesktop.DBus"),
            Some("org.freedesktop.DBus"),
            Some("NameOwnerChanged"),
            Some("/org/freedesktop/DBus"),
            Some(SERVICE),
            gio::DBusSignalFlags::NONE,
            move |s| {
                let (Some(inner), Some((_, _, new_owner))) = (weak.upgrade(), s.parameters.get::<(String, String, String)>()) else { return };
                if !new_owner.is_empty() {
                    let names: Vec<String> = inner.views.borrow().keys().cloned().collect();
                    for view in names {
                        inner.open(&view);
                    }
                }
            },
        );
        Some(Self { inner, _subs: vec![on_tasks, on_launchers, on_owner] })
    }

    fn fire_and_forget(&self, method: &str, args: glib::Variant) {
        self.inner.call(method, Some(args), |_, _| {});
    }
}

impl TaskSource for KdeSource {
    fn backend(&self) -> Backend {
        Backend::Kde
    }

    fn subscribe(&self, view: &str, options: &ViewOptions, on_change: Rc<dyn Fn()>) {
        let on_launchers = self.inner.views.borrow().get(view).and_then(|v| v.on_launchers.clone());
        self.inner.views.borrow_mut().insert(
            view.to_string(),
            ViewState { options: options.clone(), tasks: Vec::new(), on_change, on_launchers, in_flight: false, dirty: false },
        );
        self.inner.open(view);
    }

    fn update_view(&self, view: &str, options: &ViewOptions) {
        // The stored options are updated first, so a helper restart (NameOwnerChanged) re-opens with the new ones.
        let changes = {
            let mut views = self.inner.views.borrow_mut();
            let Some(state) = views.get_mut(view) else { return };
            let changes = options.changes_since(&state.options);
            state.options = options.clone();
            changes
        };
        if let Some(changes) = changes {
            self.fire_and_forget("UpdateView", glib::Variant::tuple_from_iter([view.to_variant(), changes]));
        }
    }

    fn on_launchers_changed(&self, view: &str, callback: Rc<dyn Fn(&[String])>) {
        if let Some(v) = self.inner.views.borrow_mut().get_mut(view) {
            v.on_launchers = Some(callback);
        }
    }

    fn close_view(&self, view: &str) {
        if self.inner.views.borrow_mut().remove(view).is_some() {
            self.fire_and_forget("CloseView", (view,).to_variant());
        }
    }

    fn tasks(&self, view: &str) -> Vec<Task> {
        self.inner.views.borrow().get(view).map(|v| v.tasks.clone()).unwrap_or_default()
    }

    fn action(&self, view: &str, task_id: &str, action: TaskAction) {
        match action {
            TaskAction::Activate => self.fire_and_forget("Activate", (view, task_id).to_variant()),
            TaskAction::NewInstance => self.fire_and_forget("NewInstance", (view, task_id).to_variant()),
            TaskAction::Close => self.fire_and_forget("Close", (view, task_id).to_variant()),
            TaskAction::ToggleMinimized => self.fire_and_forget("ToggleMinimized", (view, task_id).to_variant()),
            TaskAction::ToggleMaximized => self.fire_and_forget("ToggleMaximized", (view, task_id).to_variant()),
            TaskAction::ToggleKeepAbove => self.fire_and_forget("ToggleKeepAbove", (view, task_id).to_variant()),
            TaskAction::Move => self.fire_and_forget("RequestMove", (view, task_id).to_variant()),
            TaskAction::MoveToDesktop(desktop) => self.fire_and_forget("MoveToVirtualDesktop", (view, task_id, desktop).to_variant()),
            TaskAction::Pin(pin) => self.fire_and_forget("RequestPin", (view, task_id, pin).to_variant()),
        }
    }

    fn activate_relative(&self, view: &str, step: i32) {
        self.fire_and_forget(if step >= 0 { "ActivateNext" } else { "ActivatePrevious" }, (view,).to_variant());
    }
}
