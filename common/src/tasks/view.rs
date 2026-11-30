//! One task VIEW per task-manager widget instance, over ONE shared [`TaskSource`] per process.
//!
//! Why: the panel process draws several task managers (359's, the right dock on every screen, the top bar), each with
//! its own options (screen, launchers, grouping). They must not each open a D-Bus client and its signal subscriptions,
//! but each needs its own libtaskmanager model in the helper (filters differ). So: [`shared_source`] gives the one
//! source of the thread, and every widget instance holds a [`TaskView`]: a unique view id on that source, its
//! options, and its close on drop (RAII: when the widget goes, e.g. on monitor unplug, the helper's model goes too).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::{Backend, Task, TaskAction, TaskSource, ViewOptions};

thread_local! {
    static SHARED: RefCell<Option<Rc<dyn TaskSource>>> = const { RefCell::new(None) };
    static NEXT_ID: Cell<u32> = const { Cell::new(1) };
}

/// The thread's task source, opened on first use ([`super::open_default`]) and then reused. None when there is no
/// backend (that is logged once by `open_default`; it is tried again on the next call).
pub fn shared_source() -> Option<Rc<dyn TaskSource>> {
    SHARED.with(|s| {
        if s.borrow().is_none() {
            *s.borrow_mut() = super::open_default().map(Rc::from);
        }
        s.borrow().clone()
    })
}

/// A view id unique on the bus: `<prefix>-<pid>-<n>`. The helper keys its models by this string, so one process's
/// views must not collide with another client's (print_tasks uses "print-tasks").
pub fn unique_view_id(prefix: &str) -> String {
    let n = NEXT_ID.with(|c| {
        let n = c.get();
        c.set(n + 1);
        n
    });
    format!("{prefix}-{}-{n}", std::process::id())
}

/// One widget instance's view. Dropping it closes the view on the source.
pub struct TaskView {
    source: Rc<dyn TaskSource>,
    id: String,
    options: RefCell<ViewOptions>,
}

impl TaskView {
    /// Opens a view with a fresh id (`prefix` names the widget, e.g. "right-dock") and calls `on_change` after each
    /// (coalesced) change of its list.
    pub fn open(source: Rc<dyn TaskSource>, prefix: &str, options: ViewOptions, on_change: Rc<dyn Fn()>) -> Self {
        let id = unique_view_id(prefix);
        source.subscribe(&id, &options, on_change);
        Self { source, id, options: RefCell::new(options) }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn backend(&self) -> Backend {
        self.source.backend()
    }

    pub fn options(&self) -> ViewOptions {
        self.options.borrow().clone()
    }

    /// New options for this view (e.g. its output moved, the region of a dodging panel, new pins). Sent in place;
    /// nothing is sent when they are equal to the current ones.
    pub fn set_options(&self, options: ViewOptions) {
        if *self.options.borrow() == options {
            return;
        }
        self.source.update_view(&self.id, &options);
        *self.options.borrow_mut() = options;
    }

    pub fn tasks(&self) -> Vec<Task> {
        self.source.tasks(&self.id)
    }

    pub fn action(&self, task_id: &str, action: TaskAction) {
        self.source.action(&self.id, task_id, action);
    }

    /// The pin list changed on the source's side (after a `TaskAction::Pin`); the view's own copy follows it.
    pub fn on_launchers_changed(self: &Rc<Self>, callback: Rc<dyn Fn(&[String])>) {
        let weak = Rc::downgrade(self);
        self.source.on_launchers_changed(
            &self.id,
            Rc::new(move |launchers: &[String]| {
                if let Some(me) = weak.upgrade() {
                    me.options.borrow_mut().launchers = launchers.to_vec();
                }
                callback(launchers);
            }),
        );
    }
}

impl Drop for TaskView {
    fn drop(&mut self) {
        self.source.close_view(&self.id);
    }
}

#[cfg(test)]
pub(crate) mod fake {
    //! An in-memory [`TaskSource`] that records every call, for tests of code that drives a source.
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    pub struct FakeSource {
        pub calls: RefCell<Vec<String>>,
        pub lists: RefCell<HashMap<String, Vec<Task>>>,
        pub changes: RefCell<HashMap<String, Rc<dyn Fn()>>>,
        pub launcher_callbacks: RefCell<HashMap<String, Rc<dyn Fn(&[String])>>>,
    }

    impl TaskSource for FakeSource {
        fn backend(&self) -> Backend {
            Backend::None
        }
        fn subscribe(&self, view: &str, options: &ViewOptions, on_change: Rc<dyn Fn()>) {
            self.calls.borrow_mut().push(format!("subscribe {view} screen={}", options.screen));
            self.changes.borrow_mut().insert(view.into(), on_change);
        }
        fn update_view(&self, view: &str, options: &ViewOptions) {
            self.calls.borrow_mut().push(format!("update {view} screen={} launchers={}", options.screen, options.launchers.len()));
        }
        fn on_launchers_changed(&self, view: &str, callback: Rc<dyn Fn(&[String])>) {
            self.launcher_callbacks.borrow_mut().insert(view.into(), callback);
        }
        fn close_view(&self, view: &str) {
            self.calls.borrow_mut().push(format!("close {view}"));
        }
        fn tasks(&self, view: &str) -> Vec<Task> {
            self.lists.borrow().get(view).cloned().unwrap_or_default()
        }
        fn action(&self, view: &str, task_id: &str, action: TaskAction) {
            self.calls.borrow_mut().push(format!("action {view} {task_id} {action:?}"));
        }
        fn activate_relative(&self, view: &str, step: i32) {
            self.calls.borrow_mut().push(format!("relative {view} {step}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::FakeSource;
    use super::*;

    fn opts(screen: &str) -> ViewOptions {
        ViewOptions { screen: screen.into(), ..ViewOptions::default() }
    }

    #[test]
    fn two_widgets_get_two_views_on_one_source() {
        let fake = Rc::new(FakeSource::default());
        let source: Rc<dyn TaskSource> = fake.clone();
        let a = TaskView::open(Rc::clone(&source), "right-dock", opts("eDP-1"), Rc::new(|| {}));
        let b = TaskView::open(Rc::clone(&source), "right-dock", opts("DP-2"), Rc::new(|| {}));
        assert_ne!(a.id(), b.id(), "same widget kind, different instances");
        assert!(a.id().starts_with("right-dock-"));
        fake.lists.borrow_mut().insert(a.id().into(), vec![Task { id: "w:1".into(), ..Task::default() }]);
        assert_eq!(a.tasks().len(), 1);
        assert!(b.tasks().is_empty(), "each view has its own list");
        let (ida, idb) = (a.id().to_string(), b.id().to_string());
        drop(a);
        let calls = fake.calls.borrow().clone();
        assert_eq!(calls, [format!("subscribe {ida} screen=eDP-1"), format!("subscribe {idb} screen=DP-2"), format!("close {ida}")]);
        drop(b);
        assert_eq!(fake.calls.borrow().last().unwrap(), &format!("close {idb}"), "dropping the widget closes its view");
    }

    #[test]
    fn options_are_sent_only_when_they_change() {
        let fake = Rc::new(FakeSource::default());
        let v = TaskView::open(fake.clone(), "top-bar", opts("eDP-1"), Rc::new(|| {}));
        v.set_options(opts("eDP-1"));
        assert_eq!(fake.calls.borrow().len(), 1, "equal options: no UpdateView");
        v.set_options(opts("HDMI-A-1"));
        assert_eq!(fake.calls.borrow()[1], format!("update {} screen=HDMI-A-1 launchers=0", v.id()));
        assert_eq!(v.options().screen, "HDMI-A-1");
    }

    #[test]
    fn actions_and_pin_changes_go_through_the_view() {
        let fake = Rc::new(FakeSource::default());
        let v = Rc::new(TaskView::open(fake.clone(), "main", opts(""), Rc::new(|| {})));
        v.action("w:1", TaskAction::ToggleKeepAbove);
        assert_eq!(fake.calls.borrow()[1], format!("action {} w:1 ToggleKeepAbove", v.id()));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let seen2 = Rc::clone(&seen);
        v.on_launchers_changed(Rc::new(move |l: &[String]| seen2.borrow_mut().extend(l.iter().cloned())));
        let cb = fake.launcher_callbacks.borrow()[v.id()].clone();
        cb(&["applications:mpv.desktop".to_string()]);
        assert_eq!(*seen.borrow(), ["applications:mpv.desktop"]);
        assert_eq!(v.options().launchers, ["applications:mpv.desktop"], "the view's copy follows the source");
    }
}
