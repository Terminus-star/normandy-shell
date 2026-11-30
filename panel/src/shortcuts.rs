//! The global shortcuts plasmashell owns, taken over while plasmashell is NOT running (`normandy-panel --shortcuts`).
//!
//! How (decided from kglobalacceld's sources, docs/plan-panels-tray.md "Status keys 1"): kglobalacceld keeps an action's keys
//! in kglobalshortcutsrc under its component, here `plasmashell`, and grabs them only while some client has marked the action
//! "present". When plasmashell quits, its actions go inactive and the keys fall through to the application in focus. This
//! module registers the SAME component and action names (the daemon finds the stored actions, so the owner's own choices, such
//! as "Meta+1 cleared, Meta+7 kept", stay exactly as they are) and marks them present, then reacts to the broadcast signal
//! `globalShortcutPressed(plasmashell, action, ..)`. No second component, so no key is ever held twice; nothing here writes
//! kglobalshortcutsrc or changes a key (`kglobalaccel::register` never forces keys).
//!
//! Safety rules: it refuses to start while `org.kde.plasmashell` is on the bus; if plasmashell appears later it gives the keys
//! back and ignores presses (plasmashell registers the same actions and handles them itself), and when it goes away again it
//! takes them again. A clean exit gives the keys back; a crash leaves them grabbed under `plasmashell`, which is harmless: the
//! next start, or plasmashell's, owns them again.
//!
//! What a press does: launcher = the launcher's own `Toggle`; Meta+1..0 = `tasks_widget::activate_entry`; the activity keys
//! = kactivitymanagerd's `NextActivity` / `PreviousActivity`; "show dashboard" (Show Desktop) = KWin's `showDesktop`.
//! "manage activities" opens Plasma's own switcher UI, which we do not have: it walks to the next activity (a stand-in).
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use normandy_common::{activities, kglobalaccel};

/// Plasma's own component name in kglobalshortcutsrc.
const COMPONENT: &str = "plasmashell";
const COMPONENT_FRIENDLY: &str = "plasmashell";
/// plasmashell's name. In the takeover our normandy-menu owns it too (its OSD host serves /org/kde/osdService under it), so an
/// owner counts as plasmashell only when it is not normandy-menu (`is_plasmashell`).
const PLASMASHELL: &str = "org.kde.plasmashell";
const MENU: &str = "io.github.terminus_star.NormandyMenu";

/// The unique name owning `name`, None when nobody owns it.
fn name_owner(bus: &gio::DBusConnection, name: &str) -> Option<String> {
    bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "GetNameOwner",
        Some(&(name,).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        1000,
        gio::Cancellable::NONE,
    )
    .ok()
    .and_then(|v| v.get::<(String,)>())
    .map(|(owner,)| owner)
}

/// True when `owner` (a unique name holding org.kde.plasmashell) is the real plasmashell, not our own normandy-menu.
fn is_plasmashell(bus: &gio::DBusConnection, owner: &str) -> bool {
    !same_owner(owner, name_owner(bus, MENU).as_deref())
}

fn same_owner(owner: &str, menu_owner: Option<&str>) -> bool {
    menu_owner == Some(owner)
}
const LAUNCHER: &str = "io.github.terminus_star.NormandyLauncher";
const LAUNCHER_PATH: &str = "/io/github/terminus_star/NormandyLauncher/Control";
const LAUNCHER_IFACE: &str = "io.github.terminus_star.NormandyLauncher.Control";
const CALL_TIMEOUT_MS: i32 = 3000;

// Qt's key codes: modifiers (Qt::Modifier) and keys (Qt::Key).
const META: i32 = 0x1000_0000;
const ALT: i32 = 0x0800_0000;
const CTRL: i32 = 0x0400_0000;
const KEY_META: i32 = 0x0100_0022;
const KEY_F1: i32 = 0x0100_0030;
const KEY_F12: i32 = 0x0100_003b;
const KEY_Q: i32 = 0x51;
const KEY_0: i32 = 0x30;

/// What a press asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Launcher,
    /// Activate task manager entry N; the index starts at 0 (entry 1).
    Entry(usize),
    NextActivity,
    PreviousActivity,
    /// "manage activities", Plasma's switcher; here a walk to the next activity.
    ActivitySwitcher,
    ToggleDesktop,
}

/// The press an action name of the `plasmashell` component stands for, None for every other action.
pub fn press_for(action: &str) -> Option<Press> {
    match action {
        "activate application launcher" => Some(Press::Launcher),
        "switch to next activity" => Some(Press::NextActivity),
        "switch to previous activity" => Some(Press::PreviousActivity),
        "manage activities" => Some(Press::ActivitySwitcher),
        "show dashboard" => Some(Press::ToggleDesktop),
        _ => {
            let n: usize = action.strip_prefix("activate task manager entry ")?.parse().ok()?;
            (1..=10).contains(&n).then(|| Press::Entry(n - 1))
        }
    }
}

/// Every action taken over: (name, friendly name, Plasma's default keys). The names and friendly names are the ones plasmashell
/// registers (shell/shellcorona.cpp, applets/taskmanager/backend.cpp), so the daemon recognises them and writes nothing new;
/// the keys are only used for an action the daemon has never seen.
fn actions() -> Vec<(String, String, Vec<i32>)> {
    let mut list: Vec<(String, String, Vec<i32>)> = vec![
        ("activate application launcher".into(), "Activate Application Launcher".into(), vec![KEY_META, ALT | KEY_F1]),
        ("manage activities".into(), "Show Activity Switcher".into(), vec![META | KEY_Q]),
        ("switch to previous activity".into(), "Switch to Previous Activity".into(), vec![]),
        ("switch to next activity".into(), "Switch to Next Activity".into(), vec![]),
        ("show dashboard".into(), "Show Desktop".into(), vec![CTRL | KEY_F12]),
    ];
    for n in 1..=10 {
        // entry 10 is Meta+0 in Plasma's numbering of keys, but has no default key
        let keys = if n < 10 { vec![META | (KEY_0 + n)] } else { vec![] };
        list.push((format!("activate task manager entry {n}"), format!("Activate Task Manager Entry {n}"), keys));
    }
    list
}

/// The running shortcuts. Dropping it does not release the keys: call `release`.
pub struct Shortcuts {
    bus: gio::DBusConnection,
    ids: Vec<(Vec<String>, Vec<i32>)>,
    /// True while we hold the keys (plasmashell is away).
    held: Rc<Cell<bool>>,
    sub: RefCell<Option<gio::SignalSubscription>>,
    unwatch: RefCell<Option<Box<dyn FnOnce()>>>,
}

impl Shortcuts {
    /// Err (with the reason) when plasmashell is on the bus or the bus cannot be reached; nothing is registered then.
    pub fn start() -> Result<Rc<Shortcuts>, String> {
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).map_err(|e| format!("no session bus: {e}"))?;
        if name_owner(&bus, PLASMASHELL).is_some_and(|owner| is_plasmashell(&bus, &owner)) {
            return Err(format!("{PLASMASHELL} is on the bus: plasmashell holds these shortcuts, so --shortcuts stays off"));
        }
        let ids = actions()
            .into_iter()
            .map(|(name, friendly, keys)| (kglobalaccel::action_id(COMPONENT, COMPONENT_FRIENDLY, &name, &friendly), keys))
            .collect();
        let held = Rc::new(Cell::new(false));
        let me = Rc::new(Shortcuts { bus: bus.clone(), ids, held: Rc::clone(&held), sub: RefCell::new(None), unwatch: RefCell::new(None) });
        let weak_bus = bus.clone();
        let sub = kglobalaccel::listen(&bus, COMPONENT, move |action| {
            // plasmashell's own presses (it came back) are not ours to answer
            if held.get() {
                if let Some(press) = press_for(action) {
                    perform(&weak_bus, press);
                }
            }
        });
        *me.sub.borrow_mut() = Some(sub);
        // The watch calls `vanished` at once when plasmashell is not there, which is how the keys are taken the first time.
        let (on_back, on_gone) = (Rc::downgrade(&me), Rc::downgrade(&me));
        let id = gio::bus_watch_name_on_connection(
            &bus,
            PLASMASHELL,
            gio::BusNameWatcherFlags::NONE,
            move |c, _n, owner| {
                let Some(s) = on_back.upgrade() else { return };
                if is_plasmashell(&c, owner) {
                    eprintln!("normandy-panel: plasmashell is back, giving its shortcuts back");
                    s.release();
                } else {
                    s.take(); // our own OSD host (normandy-menu) holds the name in the takeover: not plasmashell
                }
            },
            move |_c, _n| {
                if let Some(s) = on_gone.upgrade() {
                    s.take();
                }
            },
        );
        *me.unwatch.borrow_mut() = Some(Box::new(move || gio::bus_unwatch_name(id)));
        Ok(me)
    }

    /// Registers every action and starts answering presses.
    fn take(&self) {
        if self.held.replace(true) {
            return;
        }
        let failed = self.ids.iter().filter(|(id, keys)| kglobalaccel::register(&self.bus, id, keys).is_err()).count();
        if failed > 0 {
            eprintln!("normandy-panel: {failed} shortcut(s) could not be registered with org.kde.kglobalaccel");
        }
        eprintln!("normandy-panel: holding plasmashell's shortcuts ({} actions)", self.ids.len());
    }

    /// Gives every key back and stops answering presses.
    pub fn release(&self) {
        if !self.held.replace(false) {
            return;
        }
        for (id, _) in &self.ids {
            kglobalaccel::set_inactive(&self.bus, id);
        }
    }

    /// A clean exit: the keys back, the watch off.
    pub fn stop(&self) {
        self.release();
        self.sub.borrow_mut().take();
        if let Some(unwatch) = self.unwatch.borrow_mut().take() {
            unwatch();
        }
    }
}

/// A fire-and-forget call; a failure is only logged (a missing service must not stop the other keys).
fn send(bus: &gio::DBusConnection, name: &str, path: &str, iface: &str, method: &str, params: Option<glib::Variant>) {
    let what = format!("{name} {method}");
    bus.call(
        Some(name),
        path,
        iface,
        method,
        params.as_ref(),
        None,
        gio::DBusCallFlags::NONE,
        CALL_TIMEOUT_MS,
        gio::Cancellable::NONE,
        move |result| {
            if let Err(e) = result {
                eprintln!("normandy-panel: shortcut call {what} failed: {e}");
            }
        },
    );
}

fn perform(bus: &gio::DBusConnection, press: Press) {
    match press {
        Press::Launcher => send(bus, LAUNCHER, LAUNCHER_PATH, LAUNCHER_IFACE, "Toggle", None),
        Press::Entry(i) => {
            crate::tasks_widget::activate_entry(i);
        }
        Press::NextActivity | Press::ActivitySwitcher => send(bus, activities::SERVICE, activities::PATH, activities::INTERFACE, "NextActivity", None),
        Press::PreviousActivity => send(bus, activities::SERVICE, activities::PATH, activities::INTERFACE, "PreviousActivity", None),
        Press::ToggleDesktop => {
            // org.kde.KWin /KWin: the property `showingDesktop`, the method `showDesktop(b)`
            let bus2 = bus.clone();
            bus.call(
                Some("org.kde.KWin"),
                "/KWin",
                "org.freedesktop.DBus.Properties",
                "Get",
                Some(&("org.kde.KWin", "showingDesktop").to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                CALL_TIMEOUT_MS,
                gio::Cancellable::NONE,
                move |result| {
                    let showing = result.ok().and_then(|v| v.get::<(glib::Variant,)>()).and_then(|(v,)| v.get::<bool>()).unwrap_or(false);
                    send(&bus2, "org.kde.KWin", "/KWin", "org.kde.KWin", "showDesktop", Some((!showing,).to_variant()));
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_own_osd_host_on_the_plasmashell_name_is_not_plasmashell() {
        // the takeover: normandy-menu (:1.42) owns both io.github.terminus_star.NormandyMenu and org.kde.plasmashell
        assert!(same_owner(":1.42", Some(":1.42")));
        // the real plasmashell, with or without our menu running
        assert!(!same_owner(":1.7", Some(":1.42")));
        assert!(!same_owner(":1.7", None));
    }

    #[test]
    fn plasmas_action_names_map_to_presses() {
        assert_eq!(press_for("activate application launcher"), Some(Press::Launcher));
        assert_eq!(press_for("activate task manager entry 1"), Some(Press::Entry(0)));
        assert_eq!(press_for("activate task manager entry 9"), Some(Press::Entry(8)));
        assert_eq!(press_for("activate task manager entry 10"), Some(Press::Entry(9)));
        assert_eq!(press_for("activate task manager entry 11"), None);
        assert_eq!(press_for("activate task manager entry 0"), None);
        assert_eq!(press_for("activate task manager entry x"), None);
        assert_eq!(press_for("switch to next activity"), Some(Press::NextActivity));
        assert_eq!(press_for("switch to previous activity"), Some(Press::PreviousActivity));
        assert_eq!(press_for("manage activities"), Some(Press::ActivitySwitcher));
        assert_eq!(press_for("show dashboard"), Some(Press::ToggleDesktop));
        assert_eq!(press_for("cycle-panels"), None, "not taken over");
        assert_eq!(press_for("show-on-mouse-pos"), None, "Klipper's, handled by the clipboard applet");
    }

    #[test]
    fn every_registered_action_is_one_we_answer_and_the_defaults_are_plasmas() {
        let list = actions();
        assert_eq!(list.len(), 15);
        for (name, friendly, _) in &list {
            assert!(press_for(name).is_some(), "{name} is registered but a press of it does nothing");
            assert!(!friendly.is_empty());
        }
        let keys_of = |n: &str| list.iter().find(|a| a.0 == n).unwrap().2.clone();
        // as in the owner's kglobalshortcutsrc defaults: "Meta\tAlt+F1", Meta+1 ... Meta+9, none for 10
        assert_eq!(keys_of("activate application launcher"), vec![0x0100_0022, 0x0900_0030]);
        assert_eq!(keys_of("activate task manager entry 1"), vec![0x1000_0031]);
        assert_eq!(keys_of("activate task manager entry 9"), vec![0x1000_0039]);
        assert!(keys_of("activate task manager entry 10").is_empty());
        assert_eq!(keys_of("manage activities"), vec![0x1000_0051]);
        assert_eq!(keys_of("show dashboard"), vec![0x0500_003b]);
    }
}
