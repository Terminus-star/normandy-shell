//! The internal API a frontend uses (docs/roadmap.md "Principle: replaceable parts"). It mirrors the documented
//! D-Bus interface (dbus/io.github.terminus_star.NormandyNotify.xml) one to one, so our in-process frontends (the popup cards,
//! cards.rs, and the history panel, panel.rs) and any out-of-process frontend do the same things in the same words:
//!
//! | `Backend`            | D-Bus (`io.github.terminus_star.NormandyNotify`)                            |
//! |----------------------|----------------------------------------------------------------|
//! | `live`               | `GetNotifications`                                             |
//! | `history`            | `GetHistory`                                                   |
//! | `last_read_ms`       | the `LastRead` property                                        |
//! | `outcomes_allowed`   | the `Mode` property is "server" (in "shadow" plasmashell owns the outcomes) |
//! | `subscribe`          | the signals `NotificationAdded` / `NotificationUpdated` / `NotificationRemoved` / `HistoryToggleRequested`, and `PropertiesChanged` of `HistoryPanel` |
//! | `dismiss`            | `Dismiss(u)`                                                   |
//! | `invoke_action`      | `InvokeAction(u, s, s)`                                        |
//! | `reply`              | `Reply(u, s)`                                                  |
//! | `url_opened`         | `UrlOpened(u, b)`                                              |
//! | `card_shown`         | `CardShown(u)`                                                 |
//! | `card_timeout`       | `CardTimeout(u)`                                               |
//! | `card_gone`          | `CardGone(u)`                                                  |
//! | `mark_read`          | `MarkRead(u)`                                                  |
//! | `mark_all_read`      | `MarkAllRead()`                                                |
//! | `clear`              | `Clear(au)`                                                    |
//! | `clear_all`          | `ClearAll()`                                                   |
//! | `history_shown`      | `HistoryShown(s, i)`                                           |
//! | `history_panel`      | the `HistoryPanel` property                                    |
//! | `fullscreen_outputs` | what `UpdateWindows(s)` last reported (empty while `WhenFullscreen` is off) |
//! | `dnd`                | the `Dnd`, `DndReason`, `DndUntil` and `DndApps` properties    |
//! | `set_dnd`            | `SetDnd(b, x)`                                                 |
//! | `job_cancel`         | `JobCancel(u)` (S6)                                            |
//! | `job_suspend`        | `JobSuspend(u)`                                                |
//! | `job_resume`         | `JobResume(u)`                                                 |
//! | `job_progress`       | the `JobCount` and `JobPercent` properties                     |
//!
//! S6: `live` and `history` also list the shown jobs (a `Live` / `HistoryItem` with `job: Some(..)`; on D-Bus the
//! dictionaries with the `job_*` keys), under IDs from the notifications' own counter, announced with the same three
//! signals; their buttons are `invoke_action` keys (`suspend`, `resume`, `cancel`, `open`).
//!
//! `subscribe` also carries `Change::Dnd` (those properties' `PropertiesChanged`), and `Change::ToggleHistory` the
//! activation token of `HistoryToggleRequested(s, s)`.
//!
//! The one difference: in process, `live` and `history` hand over the parsed notification (with its decoded image),
//! which the D-Bus dictionaries do not carry.

use std::rc::Rc;

use crate::dnd::DndInfo;
use crate::jobs::JobInfo;
use crate::model::{Expiry, Refusal};
use crate::server::{Change, Server};
use crate::spec::Notification;

/// One live notification as a popup frontend needs it.
#[derive(Clone, Debug)]
pub struct Live {
    pub id: u32,
    pub n: Notification,
    /// Monotonic ms of creation, and of the last replace (None = never). A frontend restarts a shown card's timer when
    /// `updated_ms` changes (research 4.3, 4.7), and only then.
    pub created_ms: u64,
    pub updated_ms: Option<u64>,
    /// How long its card's timer runs (research 4.3); None = no timer (0, critical, a running job).
    pub card_timeout_ms: Option<u32>,
    /// S6: a job (`n` is then the job drawn as a notification: its app, KDE's title and text, its buttons): the
    /// progress bar and state. None for a notification.
    pub job: Option<JobInfo>,
}

/// One entry of the history as a history frontend needs it (the `GetHistory` dictionary's keys).
#[derive(Clone, Debug)]
pub struct HistoryItem {
    pub id: u32,
    pub n: Notification,
    /// Wall-clock Unix ms of creation and of the last replace (`created`, `updated`).
    pub wall_ms: u64,
    pub updated_wall_ms: Option<u64>,
    /// `expired` is "soft" or "hard".
    pub expired: bool,
    pub dismissed: bool,
    pub read: bool,
    /// `resolved_entry`.
    pub resolved_entry: String,
    /// KDE's "configurable" (a `settings` action, a notifyrc with events, or a visible desktop entry): the history
    /// shows a configure button for its app (the `configurable` key).
    pub configurable: bool,
    /// A running job (S6): listed first in its app's group, never folded away.
    pub job_running: bool,
    /// S6: a job's progress and state (see `Live::job`); None for a notification.
    pub job: Option<JobInfo>,
}

/// What a frontend can ask of the notification model. Every call returns at once; the model's answer comes back as
/// change signals (`subscribe`), which the frontend must handle outside the callback (queue it on the main loop).
pub trait Backend {
    fn live(&self) -> Vec<Live>;
    fn history(&self) -> Vec<HistoryItem>;
    fn last_read_ms(&self) -> u64;
    fn outcomes_allowed(&self) -> bool;
    fn subscribe(&self, f: Box<dyn Fn(Change)>);
    fn dismiss(&self, id: u32) -> Result<(), Refusal>;
    fn invoke_action(&self, id: u32, key: &str, token: &str) -> Result<(), Refusal>;
    fn reply(&self, id: u32, text: &str) -> Result<(), Refusal>;
    fn url_opened(&self, id: u32, from_history: bool) -> Result<(), Refusal>;
    fn card_shown(&self, id: u32) -> Result<(), Refusal>;
    fn card_timeout(&self, id: u32) -> Result<(), Refusal>;
    fn card_gone(&self, id: u32) -> Result<(), Refusal>;
    fn mark_read(&self, id: u32) -> Result<(), Refusal>;
    fn mark_all_read(&self);
    fn clear(&self, ids: &[u32]);
    fn clear_all(&self);
    fn history_shown(&self, output: &str, width: i32);
    fn history_panel(&self) -> Option<(String, i32)>;
    fn fullscreen_outputs(&self) -> Vec<String>;
    fn dnd(&self) -> DndInfo;
    /// Err: why it was refused (an end in the past, plasmanotifyrc not writable).
    fn set_dnd(&self, on: bool, until_unix: i64) -> Result<(), String>;
    /// S6: a job's Cancel / Pause / Resume (also reachable as `invoke_action(id, "cancel" | "suspend" | "resume")`,
    /// what the job's buttons carry). They only ask the app; the state changes when it answers.
    fn job_cancel(&self, id: u32) -> Result<(), Refusal>;
    fn job_suspend(&self, id: u32) -> Result<(), Refusal>;
    fn job_resume(&self, id: u32) -> Result<(), Refusal>;
    /// S6: (running jobs, their average percentage): the bell's `JobCount` / `JobPercent`.
    fn job_progress(&self) -> (u32, u32);
}

impl Backend for Rc<Server> {
    fn live(&self) -> Vec<Live> {
        let mut out: Vec<Live> = Server::live(self)
            .into_iter()
            .map(|e| Live { id: e.id, card_timeout_ms: self.card_timeout_ms(&e.n), created_ms: e.created_ms, updated_ms: e.updated_ms, n: e.n, job: None })
            .collect();
        out.extend(self.job_lives());
        out
    }
    fn history(&self) -> Vec<HistoryItem> {
        let mut out: Vec<HistoryItem> = Server::history(self)
            .into_iter()
            .map(|e| HistoryItem {
                id: e.id,
                wall_ms: e.wall_ms,
                updated_wall_ms: e.updated_wall_ms,
                expired: matches!(e.expired, Some(Expiry::Soft | Expiry::Hard)),
                dismissed: e.dismissed_by_user,
                read: e.read,
                configurable: e.class.configurable,
                resolved_entry: e.class.resolved_entry,
                job_running: false,
                job: None,
                n: e.n,
            })
            .collect();
        out.extend(self.job_history());
        out
    }
    fn last_read_ms(&self) -> u64 {
        Server::last_read_ms(self)
    }
    fn outcomes_allowed(&self) -> bool {
        !self.cfg.shadow
    }
    fn subscribe(&self, f: Box<dyn Fn(Change)>) {
        Server::subscribe(self, f)
    }
    fn dismiss(&self, id: u32) -> Result<(), Refusal> {
        Server::dismiss(self, id)
    }
    fn invoke_action(&self, id: u32, key: &str, token: &str) -> Result<(), Refusal> {
        Server::invoke_action(self, id, key, token)
    }
    fn reply(&self, id: u32, text: &str) -> Result<(), Refusal> {
        Server::reply(self, id, text)
    }
    fn url_opened(&self, id: u32, from_history: bool) -> Result<(), Refusal> {
        Server::url_opened(self, id, from_history)
    }
    fn card_shown(&self, id: u32) -> Result<(), Refusal> {
        Server::card_shown(self, id)
    }
    fn card_timeout(&self, id: u32) -> Result<(), Refusal> {
        Server::card_timeout(self, id)
    }
    fn card_gone(&self, id: u32) -> Result<(), Refusal> {
        Server::card_gone(self, id)
    }
    fn mark_read(&self, id: u32) -> Result<(), Refusal> {
        Server::mark_read(self, id)
    }
    fn mark_all_read(&self) {
        Server::mark_all_read(self)
    }
    fn clear(&self, ids: &[u32]) {
        Server::clear(self, ids)
    }
    fn clear_all(&self) {
        Server::clear_all(self)
    }
    fn history_shown(&self, output: &str, width: i32) {
        Server::history_shown(self, output, width)
    }
    fn history_panel(&self) -> Option<(String, i32)> {
        Server::history_panel(self)
    }
    fn fullscreen_outputs(&self) -> Vec<String> {
        Server::fullscreen_outputs(self)
    }
    fn dnd(&self) -> DndInfo {
        Server::dnd_info(self)
    }
    fn set_dnd(&self, on: bool, until_unix: i64) -> Result<(), String> {
        Server::set_dnd(self, on, until_unix)
    }
    fn job_cancel(&self, id: u32) -> Result<(), Refusal> {
        Server::job_cancel(self, id)
    }
    fn job_suspend(&self, id: u32) -> Result<(), Refusal> {
        Server::job_suspend(self, id)
    }
    fn job_resume(&self, id: u32) -> Result<(), Refusal> {
        Server::job_resume(self, id)
    }
    fn job_progress(&self) -> (u32, u32) {
        Server::job_progress(self)
    }
}
