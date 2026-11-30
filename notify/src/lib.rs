//! normandy-notify: our notification server (docs/plan-notifications.md), and since S3 its popup cards.
//!
//! * `spec`    one `Notify` call read as KDE reads it (pure)
//! * `links`   the body's `<a href>` spans: parsing, scheme filter, wrapping and link hit boxes (pure)
//! * `model`   the store: IDs, replace, duplicates, close reasons, safety-timer deadlines (pure, given "now")
//! * `server`  the D-Bus objects (gio) and the real timers
//! * `control` our `io.github.terminus_star.NormandyNotify` object (`Dump`, test methods)
//! * `card`    S1b: the look, as pure drawing: the media card and the ME1 strip (decision M18 open: both)
//! * `motion`  S1b: ME1's entry, exit and push-up as pure functions of time and the animation factor; since S2b also
//!   the cards' final KWin spring (`kde_*`, re-exported from `normandy_common::spring`)
//! * `history` S2: KDE's history rules and our history file (format: notify/README.md)
//! * `settings` S2: our defaults in one place, overridable in notify.conf
//! * `watcher` S2: shadow mode, a client of plasmashell's watcher API (`RegisterWatcher`)
//! * `frontend` S3: the API a popup frontend uses (mirrors the D-Bus interface)
//! * `cards`   S3: our popup frontend: the card windows (layer shell), their timers and the stack; since S4 the
//!   inline-reply field (`cards::reply`) and the file chips
//! * `panel`   S4: our history frontend: the bell's history panel, grouped by app (`panel::view` is its pure part)
//! * `dnd`     S5: do not disturb: the triggers, the shared `[DoNotDisturb] Until`, the end-of-DND summary
//! * `dbus_backend` E2: the `Backend` over D-Bus for normandy-menu's notification engine (`--backend plasma`)
//! * `jobs`    S6: job progress (KDE's JobViewServer V1/V2/V3 + kuiserver): the pure model and texts in jobs.rs and
//!   `jobs::format`, the D-Bus objects in `jobs::bus`

pub mod card;
pub mod cards;
pub mod control;
pub mod dbus_backend;
pub mod dnd;
pub mod frontend;
pub mod history;
pub mod jobs;
pub mod links;
pub mod model;
pub mod motion;
pub mod panel;
pub mod plasma_control;
pub mod portal;
#[cfg(test)]
mod preview;
pub mod server;
pub mod settings;
pub mod sound;
pub mod spec;
pub mod watcher;

/// Plan F9: `[Notifications] PopupTimeout` through the KConfig cascade: the system file (`$XDG_CONFIG_DIRS`, default
/// `/etc/xdg`) first, then `~/.config` over it; KDE's default 5000 ms when neither sets it.
pub fn popup_timeout_ms() -> u32 {
    let dirs = std::env::var("XDG_CONFIG_DIRS").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/etc/xdg".into());
    let home = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("HOME").ok().map(|h| format!("{h}/.config")));
    // KConfig: earlier XDG_CONFIG_DIRS entries win over later ones, the user's file over all; read lowest first.
    let mut files: Vec<String> = dirs.split(':').rev().map(|d| format!("{d}/plasmanotifyrc")).collect();
    files.extend(home.map(|h| format!("{h}/plasmanotifyrc")));
    let mut value = spec::DEFAULT_POPUP_TIMEOUT_MS;
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        let groups = normandy_common::kde_settings::parse_kconfig(&text);
        if let Some(v) = groups.get("Notifications").and_then(|g| g.get("PopupTimeout")).and_then(|v| v.trim().parse::<u32>().ok()) {
            value = v;
        }
    }
    value
}
