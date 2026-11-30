//! The store: IDs, replace, the duplicate refusal, close reasons, the expired-locally state and the safety timer's
//! deadlines. Pure: every call is given "now" (milliseconds on a monotonic clock) and returns the D-Bus events the
//! server must send, in order. server.rs owns the real timers and the bus.
//!
//! KDE's server runs no timer (research 1.2); its store keeps a safety timer per notification nobody shows (research
//! 3.2), and the popup owns the visible timeout (research 4.3). This file is that store, in our own words.
//!
//! Owner override (2026-11-22, docs/plan-notifications.md M14): a close by the user (X / middle click) sends reason 2
//! as KDE, but the entry STAYS in the store, marked dismissed by user and read (KDE removes it). Only `clear` removes.

use crate::spec::{self, Image, Notification};

/// research 3.2: the store's size cap ...
pub const STORE_CAP: usize = 1000;
/// ... and how many of the oldest go at once when it is reached (no close signal).
pub const STORE_DROP: usize = 500;
/// research 1.2 #6: identical notifications closer than this are refused.
pub const DUPLICATE_WINDOW_MS: u64 = 1000;
/// research 1.2 #6: the D-Bus error a refusal answers with.
pub const ERROR_EXCESS: &str = "org.freedesktop.Notifications.Error.ExcessNotificationGeneration";

/// research 1.4: the reasons of `NotificationClosed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseReason {
    Expired = 1,
    DismissedByUser = 2,
    Revoked = 3,
}

/// What the server must send (or print), in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Added(u32),
    Replaced(u32),
    Closed { id: u32, reason: CloseReason },
    /// research 1.5: always before `ActionInvoked`. The token itself comes from the compositor: the card asks for it
    /// (cards.rs) and hands it in with the click (`Server::invoke_action`); empty when there is none.
    ActivationToken { id: u32, desktop_entry: String, token: String },
    ActionInvoked { id: u32, key: String },
    /// research 1.4: a targeted signal, to `sender` only.
    Replied { sender: String, id: u32, text: String },
}

/// research 3.2: the two meanings of "expired" in KDE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expiry {
    /// Expired locally: nothing was sent, the actions stay live.
    Soft,
    /// Reason 1 was sent, the actions were stripped.
    Hard,
}

/// What the history rules need to know about the app (research 2.4, 3.3), looked up once when the notification
/// arrives (history.rs `classify`): KDE keeps the desktop entry only when it resolves to an installed service, and a
/// notification with no such entry that is not configurable is filed under `@other`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppClass {
    /// The canonical desktop entry name, or empty when the `desktop-entry` hint named no installed service.
    pub resolved_entry: String,
    /// research 2.4: a `settings` action, a notifyrc with `Event/*` groups, or a visible service.
    pub configurable: bool,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: u32,
    pub n: Notification,
    pub created_ms: u64,
    pub updated_ms: Option<u64>,
    /// Wall-clock times (Unix ms) of creation and of the last replace: what the history file stores and what "last
    /// read" is compared with (KDE compares wall-clock times too, research 3.4). The monotonic `created_ms` /
    /// `updated_ms` above restart at boot, so they cannot be persisted.
    pub wall_ms: u64,
    pub updated_wall_ms: Option<u64>,
    pub class: AppClass,
    pub expired: Option<Expiry>,
    /// Owner override (M14): closed with X / middle click and kept.
    pub dismissed_by_user: bool,
    pub read: bool,
    /// research 3.2: re-read on every replace.
    pub added_during_dnd: bool,
    /// A card holds it: its safety timer is off (research 3.2 hand-over).
    pub on_card: bool,
    pub safety_deadline_ms: Option<u64>,
}

impl Entry {
    /// research 3.3-3.4: may a card show it (expired and dismissed ones never get one).
    pub fn card_eligible(&self) -> bool {
        self.expired.is_none() && !self.dismissed_by_user
    }
    /// research 3.4: "active" = not expired and not added during DND. Dismissed by user counts as not active.
    pub fn active(&self) -> bool {
        self.expired.is_none() && !self.added_during_dnd && !self.dismissed_by_user
    }
    /// research 4.12: counts on the bell when not active, not read, and newer than "last read". A dismissed-by-user
    /// entry never counts (owner override M14: closing marks it read; checked explicitly too).
    /// `last_read_ms` is wall-clock (Unix ms), compared with `updated_wall_ms` or `wall_ms`.
    pub fn counts_unread(&self, last_read_ms: u64) -> bool {
        !self.active() && !self.read && !self.dismissed_by_user && self.updated_wall_ms.unwrap_or(self.wall_ms) > last_read_ms
    }
}

/// research 1.2 #6: the fields compared by the duplicate refusal.
#[derive(Clone, Debug, PartialEq)]
struct DupKey {
    app_name: String,
    summary: String,
    body: String,
    desktop_entry: String,
    event_id: String,
    action_keys: Vec<String>,
    icon: String,
    urls: Vec<String>,
}

impl DupKey {
    fn of(n: &Notification) -> Self {
        let icon = match &n.image {
            Image::Path(p) | Image::IconName(p) if n.app_icon.is_empty() => p.clone(),
            _ => n.app_icon.clone(),
        };
        Self {
            app_name: n.app_name.clone(),
            summary: n.summary.clone(),
            body: n.body.clone(),
            desktop_entry: n.desktop_entry.clone(),
            event_id: n.event_id.clone(),
            action_keys: n.actions.keys(),
            icon,
            urls: n.urls.clone(),
        }
    }
}

/// Why a call was not carried out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// research 1.2 #6: answered with `ERROR_EXCESS`.
    Duplicate,
    UnknownId,
    UnknownAction,
    /// A frontend's outcome call in shadow mode, where plasmashell owns the popups (server.rs).
    ShadowMode,
    /// S6: a job's call it cannot take now (Pause while paused, Cancel after the end, no such capability).
    NotNow,
}

#[derive(Debug)]
pub struct Store {
    entries: Vec<Entry>,
    next_id: u32,
    last: Option<(DupKey, u64)>,
    /// research 3.2's 1000 / 500, overridable in notify.conf (settings.rs).
    cap: usize,
    drop: usize,
    /// IDs held by jobs (S6, jobs.rs): the frontends key notifications and jobs by one u32, so the counter skips them
    /// and a `replaces_id` naming one is treated as 0 (a new notification; KDE keeps the two in separate ID spaces).
    reserved: std::collections::HashSet<u32>,
}

impl Default for Store {
    fn default() -> Self {
        Self::with_limits(STORE_CAP, STORE_DROP)
    }
}

/// One entry read back from the history file (history.rs), put into the store by `Store::restore`.
#[derive(Clone, Debug)]
pub struct Restored {
    pub n: Notification,
    pub class: AppClass,
    pub wall_ms: u64,
    pub updated_wall_ms: Option<u64>,
    pub expired: Option<Expiry>,
    pub dismissed_by_user: bool,
    pub read: bool,
    pub added_during_dnd: bool,
}

impl Store {
    pub fn new() -> Self {
        Self::default()
    }

    /// `cap` entries at most; when it is reached the oldest `drop` go at once (both at least 1, drop at most cap).
    pub fn with_limits(cap: usize, drop: usize) -> Self {
        let cap = cap.max(1);
        Self { entries: Vec::new(), next_id: 1, last: None, cap, drop: drop.clamp(1, cap), reserved: Default::default() }
    }

    /// S6: a fresh ID from the same counter for a job, held until `release_id`.
    pub fn reserve_id(&mut self) -> u32 {
        let id = self.allocate_id(0);
        self.reserved.insert(id);
        id
    }

    /// S6: the job of this ID is gone (its number is not reused: the counter only goes up).
    pub fn release_id(&mut self, id: u32) {
        self.reserved.remove(&id);
    }

    pub fn is_reserved(&self, id: u32) -> bool {
        self.reserved.contains(&id)
    }

    /// Sets the app class of `id` (looked up by the caller, history.rs `classify`).
    pub fn set_class(&mut self, id: u32, class: AppClass) {
        if let Some(e) = self.get_mut(id) {
            e.class = class;
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn get(&self, id: u32) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    fn get_mut(&mut self, id: u32) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.id == id)
    }

    fn remove(&mut self, id: u32) {
        self.entries.retain(|e| e.id != id);
    }

    /// research 3.2: the safety timer runs for a notification no card holds, that is neither expired nor dismissed,
    /// and whose timeout is not 0.
    fn arm_safety(e: &mut Entry, now: u64) {
        e.safety_deadline_ms = if !e.on_card && e.card_eligible() { spec::safety_timeout_ms(&e.n).map(|ms| now + ms) } else { None };
    }

    /// research 1.2 #1: a replaces_id is used as given, unchecked. Otherwise the counter, which only goes up (a
    /// refused notification still used its number). Our one addition: the counter skips a number already in the
    /// store (put there by a replace or restored from the history file), so two notifications never share an ID.
    fn allocate_id(&mut self, replaces_id: u32) -> u32 {
        if replaces_id > 0 {
            return replaces_id;
        }
        while self.get(self.next_id).is_some() || self.reserved.contains(&self.next_id) {
            self.next_id = self.next_id.wrapping_add(1).max(1);
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }

    /// `notify_at` with the wall clock taken equal to `now` (for callers and tests that have one clock only).
    pub fn notify(&mut self, n: Notification, replaces_id: u32, now: u64, dnd: bool) -> Result<Event, Refusal> {
        self.notify_at(n, replaces_id, now, now, dnd)
    }

    /// research 1.2 #1, #6, #7; 3.2 add / replace. `now` is monotonic, `wall` wall-clock (Unix ms); `dnd` = the
    /// overall do-not-disturb flag now.
    pub fn notify_at(&mut self, n: Notification, replaces_id: u32, now: u64, wall: u64, dnd: bool) -> Result<Event, Refusal> {
        let replaces_id = if self.reserved.contains(&replaces_id) { 0 } else { replaces_id };
        let id = self.allocate_id(replaces_id);
        // research 1.2 #6: against the last accepted only, before the replace/add branch (so replacements too).
        let key = DupKey::of(&n);
        if let Some((last, at)) = &self.last {
            if *last == key && now.saturating_sub(*at) < DUPLICATE_WINDOW_MS {
                return Err(Refusal::Duplicate);
            }
        }
        self.last = Some((key, now));
        Ok(self.insert(id, replaces_id > 0, n, now, wall, dnd, true))
    }

    /// Shadow mode (plan S2): a notification plasmashell accepted and forwarded to us as a watcher (research 1.2 #8).
    /// The add / replace rules are the same, but there is no duplicate refusal (plasmashell already ran it, and only
    /// accepted ones are forwarded) and no safety timer (plasmashell's store owns the timing; we only observe).
    /// `replaces_id` is OUR id of the replaced entry (watcher.rs maps plasmashell's ids to ours), 0 for a new one.
    pub fn observe(&mut self, n: Notification, replaces_id: u32, now: u64, wall: u64, dnd: bool) -> Event {
        let replaces_id = if self.reserved.contains(&replaces_id) { 0 } else { replaces_id };
        let id = self.allocate_id(replaces_id);
        self.insert(id, replaces_id > 0, n, now, wall, dnd, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn insert(&mut self, id: u32, replace: bool, n: Notification, now: u64, wall: u64, dnd: bool, safety: bool) -> Event {
        if replace {
            // Owner override M14 keeps a dismissed entry that KDE would have deleted. In KDE a replace of that ID
            // would then be a NEW notification (unknown ID, research 3.2), shown again; so it is here too: the kept
            // entry is dropped and the replace continues as an add with that ID.
            if self.get(id).is_some_and(|e| e.dismissed_by_user) {
                self.remove(id);
            }
            if let Some(e) = self.get_mut(id) {
                // research 3.2 replace: overwritten in place; created, expired, dismissed and read carried over.
                e.n = n;
                e.updated_ms = Some(now);
                e.updated_wall_ms = Some(wall);
                e.added_during_dnd = dnd;
                // research 3.2 re-arms the safety timer here even under a popup (a KDE quirk); we re-arm it only when
                // no card holds the notification (plan section 4).
                if safety {
                    Self::arm_safety(e, now);
                }
                return Event::Replaced(id);
            }
            // research 3.2: an unknown ID becomes a new notification with that ID.
        }
        // research 3.2: at the cap, the oldest 500 (by default) go at once, with no close signal.
        if self.entries.len() >= self.cap {
            self.entries.drain(..self.drop.min(self.entries.len()));
        }
        // research 2.2 (`x-kde-user-action-feedback`): a confirmation of the user's own action counts as already read.
        let read = n.user_action_feedback;
        let mut e = Entry {
            id,
            n,
            created_ms: now,
            updated_ms: None,
            wall_ms: wall,
            updated_wall_ms: None,
            class: AppClass::default(),
            expired: None,
            dismissed_by_user: false,
            read,
            added_during_dnd: dnd,
            on_card: false,
            safety_deadline_ms: None,
        };
        if safety {
            Self::arm_safety(&mut e, now);
        }
        self.entries.push(e);
        Event::Added(id)
    }

    /// Puts an entry read back from the history file into the store, under a new ID of our own (it has no live ID:
    /// the server that sent it may have restarted). It is never a card again; the cap applies.
    pub fn restore(&mut self, r: Restored, now: u64) -> u32 {
        let id = self.allocate_id(0);
        if self.entries.len() >= self.cap {
            self.entries.drain(..self.drop.min(self.entries.len()));
        }
        self.entries.push(Entry {
            id,
            n: r.n,
            created_ms: now,
            updated_ms: None,
            wall_ms: r.wall_ms,
            updated_wall_ms: r.updated_wall_ms,
            class: r.class,
            // Restored = no longer on screen: an entry saved while still active comes back as expired (research 3.2:
            // what KDE's store does to every notification when its server goes away).
            expired: Some(r.expired.unwrap_or(Expiry::Hard)),
            dismissed_by_user: r.dismissed_by_user,
            read: r.read,
            added_during_dnd: r.added_during_dnd,
            on_card: false,
            safety_deadline_ms: None,
        });
        id
    }

    /// Shadow mode: plasmashell broadcast `NotificationClosed(id, reason)` for one of ours (research 1.4, 3.2).
    /// 1 = expired (kept, actions stripped); 2 = closed by the user (owner override M14: kept, dismissed and read);
    /// 3 = revoked (removed). Returns the event to report, or None when the ID is unknown or the reason invalid.
    pub fn observed_closed(&mut self, id: u32, reason: u32) -> Option<Event> {
        let reason = match reason {
            1 => CloseReason::Expired,
            2 => CloseReason::DismissedByUser,
            3 => CloseReason::Revoked,
            _ => return None,
        };
        let e = self.get_mut(id)?;
        e.on_card = false;
        e.safety_deadline_ms = None;
        match reason {
            CloseReason::Expired => {
                e.expired = Some(Expiry::Hard);
                e.n.actions = spec::Actions::default();
            }
            CloseReason::DismissedByUser => {
                e.dismissed_by_user = true;
                e.read = true;
                e.n.actions = spec::Actions::default();
            }
            CloseReason::Revoked => self.remove(id),
        }
        Some(Event::Closed { id, reason })
    }

    /// research 3.2 (losing the server name): every notification not yet expired is marked expired and loses its
    /// actions, with no D-Bus signal. Shadow mode calls it when plasmashell leaves the bus. Returns the IDs changed.
    pub fn expire_all_locally(&mut self) -> Vec<u32> {
        let mut ids = Vec::new();
        for e in self.entries.iter_mut().filter(|e| e.expired.is_none() && !e.dismissed_by_user) {
            e.expired = Some(Expiry::Hard);
            e.n.actions = spec::Actions::default();
            e.on_card = false;
            e.safety_deadline_ms = None;
            ids.push(e.id);
        }
        ids
    }

    /// research 4.9 (the end of DND, `setData(ExpiredRole)`): expired locally, with no signal; the actions stay, no
    /// card and no safety timer any more. False when the entry is unknown or not live.
    pub fn soft_expire(&mut self, id: u32) -> bool {
        let Some(e) = self.get_mut(id).filter(|e| e.card_eligible()) else { return false };
        e.expired = Some(Expiry::Soft);
        e.on_card = false;
        e.safety_deadline_ms = None;
        true
    }

    /// research 4.10: opening the history marks every row read.
    pub fn mark_all_read(&mut self) {
        for e in self.entries.iter_mut() {
            e.read = true;
        }
    }

    /// research 4.12 without the cap: the entries for which `shown` holds (the history filter, history.rs) that count
    /// as unread. The 99 cap is the bell's to draw ("99+"), so the D-Bus property carries the real number.
    pub fn unread_where(&self, last_read_ms: u64, shown: impl Fn(&Entry) -> bool) -> u32 {
        self.entries.iter().filter(|e| shown(e) && e.counts_unread(last_read_ms)).count() as u32
    }

    /// research 3.4 "expired" count: entries in the history that are not active (what KDE shows "Clear All
    /// Notifications" for, nt-main.qml). Ours includes dismissed-by-user entries (owner override M14).
    pub fn inactive_where(&self, shown: impl Fn(&Entry) -> bool) -> u32 {
        self.entries.iter().filter(|e| shown(e) && !e.active()).count() as u32
    }

    /// research 3.2 `clear(ClearExpired)`: the IDs KDE's "Clear All Notifications" removes: expired, added during
    /// DND, and (owner override M14) dismissed by user.
    pub fn clearable_ids(&self) -> Vec<u32> {
        self.entries.iter().filter(|e| !e.active()).map(|e| e.id).collect()
    }

    /// research 3.2: KDE watches the sender only for notifications with a default action, a reply or buttons.
    pub fn wants_sender_watch(n: &Notification) -> bool {
        n.actions.default.is_some() || n.actions.reply.is_some() || !n.actions.buttons.is_empty()
    }

    /// research 1.3: the app's `CloseNotification`: reason 3, removed, and the signal is sent even for an unknown ID.
    pub fn app_close(&mut self, id: u32) -> Vec<Event> {
        self.remove(id);
        vec![Event::Closed { id, reason: CloseReason::Revoked }]
    }

    /// research 4.6 (X / middle click): reason 2. Owner override M14: kept, dismissed by user and read, its actions
    /// stripped (the app has been told it is closed), no safety timer.
    pub fn user_close(&mut self, id: u32) -> Result<Vec<Event>, Refusal> {
        let e = self.get_mut(id).ok_or(Refusal::UnknownId)?;
        e.dismissed_by_user = true;
        e.read = true;
        e.on_card = false;
        e.safety_deadline_ms = None;
        e.n.actions = spec::Actions::default();
        Ok(vec![Event::Closed { id, reason: CloseReason::DismissedByUser }])
    }

    /// Clear in the history panel (owner override M14: the only way an entry leaves besides reason 3). KDE's clear
    /// sends reason 2 for every row it removes (research 3.2); we skip it only where the app was already told it is
    /// closed (hard-expired, or dismissed by user). A soft-expired one was never told, so it gets reason 2.
    pub fn clear(&mut self, id: u32) -> Result<Vec<Event>, Refusal> {
        let e = self.get(id).ok_or(Refusal::UnknownId)?;
        let told = e.dismissed_by_user || e.expired == Some(Expiry::Hard);
        self.remove(id);
        Ok(if told { Vec::new() } else { vec![Event::Closed { id, reason: CloseReason::DismissedByUser }] })
    }

    /// research 1.5, 4.6: a click on the card (`default`), a button, or Configure (`settings`). Token first, then
    /// `ActionInvoked`, then (not resident, not `settings`) reason 3 and removed.
    pub fn invoke(&mut self, id: u32, key: &str) -> Result<Vec<Event>, Refusal> {
        let e = self.get(id).ok_or(Refusal::UnknownId)?;
        if !e.n.actions.keys().iter().any(|k| k == key) {
            return Err(Refusal::UnknownAction);
        }
        let resident = e.n.resident;
        let mut events = vec![
            Event::ActivationToken { id, desktop_entry: e.n.desktop_entry.clone(), token: String::new() },
            Event::ActionInvoked { id, key: key.to_string() },
        ];
        // research 3.2 `configure`: the settings action is invoked with no close.
        if !resident && key != "settings" {
            self.remove(id);
            events.push(Event::Closed { id, reason: CloseReason::Revoked });
        }
        Ok(events)
    }

    /// research 1.5, 4.6: a reply: the targeted `NotificationReplied` (no `ActionInvoked`), then (not resident)
    /// reason 3 and removed.
    pub fn reply(&mut self, id: u32, text: &str) -> Result<Vec<Event>, Refusal> {
        let e = self.get(id).ok_or(Refusal::UnknownId)?;
        if e.n.actions.reply.is_none() {
            return Err(Refusal::UnknownAction);
        }
        let resident = e.n.resident;
        let mut events = vec![Event::Replied { sender: e.n.sender.clone(), id, text: text.to_string() }];
        if !resident {
            self.remove(id);
            events.push(Event::Closed { id, reason: CloseReason::Revoked });
        }
        Ok(events)
    }

    /// research 4.6 "URL chip opened": a frontend opened one of the notification's `x-kde-urls` itself (the app is not
    /// told which one).
    /// * From a popup: resident -> expired locally (soft: nothing sent, the entry and its actions stay); otherwise
    ///   reason 2 and removed (KDE closes it; decision M15: removed, as KDE).
    /// * From the history list KDE expires instead of closing (research 4.6, last bullet): a live entry is soft-expired
    ///   when resident, else hard-expired (reason 1, actions stripped); one already expired or dismissed is left as
    ///   it is. (Which of soft / hard KDE picks there is our reading of `FullRepresentation.qml:538-581`.)
    pub fn url_opened(&mut self, id: u32, from_history: bool) -> Result<Vec<Event>, Refusal> {
        let e = self.get_mut(id).ok_or(Refusal::UnknownId)?;
        if e.n.urls.is_empty() {
            return Err(Refusal::UnknownAction);
        }
        if !e.card_eligible() {
            // Already expired or dismissed: nothing changes (from a popup this cannot happen; no card shows it).
            return Ok(Vec::new());
        }
        e.on_card = false;
        e.safety_deadline_ms = None;
        if e.n.resident {
            e.expired = Some(Expiry::Soft);
            return Ok(Vec::new());
        }
        if from_history {
            e.expired = Some(Expiry::Hard);
            e.n.actions = spec::Actions::default();
            return Ok(vec![Event::Closed { id, reason: CloseReason::Expired }]);
        }
        self.remove(id);
        Ok(vec![Event::Closed { id, reason: CloseReason::DismissedByUser }])
    }

    /// research 1.5: `org.kde.NotificationManager.InvokeAction` (the watchers' call) only emits `ActionInvoked`: no
    /// token, no close, nothing checked.
    pub fn manager_invoke(&self, id: u32, key: &str) -> Vec<Event> {
        vec![Event::ActionInvoked { id, key: key.to_string() }]
    }

    /// research 3.2, 4.1: a card takes the notification and switches its safety timer off.
    pub fn card_shown(&mut self, id: u32) -> Result<(), Refusal> {
        let e = self.get_mut(id).filter(|e| e.card_eligible()).ok_or(Refusal::UnknownId)?;
        e.on_card = true;
        e.safety_deadline_ms = None;
        Ok(())
    }

    /// research 4.3, 4.6: the card's own timer fired. Soft (nothing sent, actions live) or hard (reason 1, actions
    /// stripped), by `spec::timeout_is_soft`.
    pub fn card_timeout(&mut self, id: u32) -> Result<Vec<Event>, Refusal> {
        let e = self.get_mut(id).filter(|e| e.on_card).ok_or(Refusal::UnknownId)?;
        e.on_card = false;
        e.safety_deadline_ms = None;
        if spec::timeout_is_soft(&e.n) {
            e.expired = Some(Expiry::Soft);
            Ok(Vec::new())
        } else {
            e.expired = Some(Expiry::Hard);
            e.n.actions = spec::Actions::default();
            Ok(vec![Event::Closed { id, reason: CloseReason::Expired }])
        }
    }

    /// research 3.2, 4.1: the card went without an outcome: the safety timer is switched back on (nothing if the
    /// notification is expired, dismissed, or its timeout is 0).
    pub fn card_gone(&mut self, id: u32, now: u64) -> Result<(), Refusal> {
        let e = self.get_mut(id).ok_or(Refusal::UnknownId)?;
        e.on_card = false;
        Self::arm_safety(e, now);
        Ok(())
    }

    /// research 3.2: the safety timer fired: always a hard expiry (reason 1), whatever actions it has. Does nothing
    /// if no timer is armed (a card holds it, it is expired, or its timeout is 0) or the deadline moved (a replace
    /// re-armed it). `force` (the test method) fires an armed timer before its deadline.
    pub fn safety_expire(&mut self, id: u32, now: u64, force: bool) -> Vec<Event> {
        let Some(e) = self.get_mut(id) else { return Vec::new() };
        if !e.safety_deadline_ms.is_some_and(|d| force || d <= now) {
            return Vec::new();
        }
        e.safety_deadline_ms = None;
        e.on_card = false;
        e.expired = Some(Expiry::Hard);
        e.n.actions = spec::Actions::default();
        vec![Event::Closed { id, reason: CloseReason::Expired }]
    }

    /// research 3.2: the sender left the bus: its notifications lose all their actions.
    pub fn sender_gone(&mut self, sender: &str) -> usize {
        let mut count = 0;
        for e in self.entries.iter_mut().filter(|e| e.n.sender == sender && e.n.actions.any()) {
            e.n.actions = spec::Actions::default();
            count += 1;
        }
        count
    }

    /// research 4.6: hovering a card, or opening the history, marks it read.
    pub fn mark_read(&mut self, id: u32) {
        if let Some(e) = self.get_mut(id) {
            e.read = true;
        }
    }

    /// research 4.12: the bell's count, capped at 99.
    pub fn unread_count(&self, last_read_ms: u64) -> u32 {
        self.unread_where(last_read_ms, |_| true).min(99)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::{parse, NotifyInput};

    fn n(summary: &str) -> Notification {
        let input = NotifyInput { sender: ":1.7".into(), app_name: "App".into(), summary: summary.into(), expire_timeout: -1, ..Default::default() };
        parse(&input, None, None, &|_| false)
    }

    fn with_actions(summary: &str, flat: &[&str]) -> Notification {
        let mut x = n(summary);
        x.actions = spec::split_actions(&flat.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        x
    }

    // research 1.2 #1
    #[test]
    fn ids_count_up_from_one_and_are_never_reused() {
        let mut s = Store::new();
        assert_eq!(s.notify(n("a"), 0, 0, false), Ok(Event::Added(1)));
        assert_eq!(s.notify(n("b"), 0, 0, false), Ok(Event::Added(2)));
        s.app_close(2);
        assert_eq!(s.notify(n("c"), 0, 0, false), Ok(Event::Added(3)));
    }

    // research 1.2 #1, 3.2 replace
    #[test]
    fn replace_keeps_created_and_flags_and_unknown_becomes_new() {
        let mut s = Store::new();
        s.notify(n("a"), 0, 10, false).unwrap();
        s.mark_read(1);
        assert_eq!(s.notify(n("a2"), 1, 5000, true), Ok(Event::Replaced(1)));
        let e = s.get(1).unwrap();
        assert_eq!((e.created_ms, e.updated_ms, e.read, e.added_during_dnd), (10, Some(5000), true, true));
        assert_eq!(e.n.summary, "a2");
        // Unknown replaces_id: a new notification with exactly that ID, not checked against the caller.
        assert_eq!(s.notify(n("x"), 42, 6000, false), Ok(Event::Added(42)));
        assert_eq!(s.entries().len(), 2);
    }

    // research 3.2 replace, 4.7
    #[test]
    fn replace_of_expired_stays_expired() {
        let mut s = Store::new();
        s.notify(n("a"), 0, 0, false).unwrap();
        s.card_shown(1).unwrap();
        s.card_timeout(1).unwrap();
        s.notify(n("a2"), 1, 5000, false).unwrap();
        let e = s.get(1).unwrap();
        assert_eq!(e.expired, Some(Expiry::Hard));
        assert!(!e.card_eligible(), "a replace of an expired notification does not bring a card back");
        assert_eq!(e.safety_deadline_ms, None);
    }

    // research 1.2 #6
    #[test]
    fn duplicate_refused_against_last_only_within_1000_ms() {
        let mut s = Store::new();
        s.notify(n("a"), 0, 0, false).unwrap();
        assert_eq!(s.notify(n("a"), 0, 999, false), Err(Refusal::Duplicate));
        // The refused one used up ID 2 (KDE counts before checking); the next accepted gets 3.
        assert_eq!(s.notify(n("a"), 0, 1000, false), Ok(Event::Added(3)), "1000 ms later is accepted");
        // Only the LAST accepted counts: a, b, a within 1 s is fine.
        s.notify(n("b"), 0, 1100, false).unwrap();
        assert!(s.notify(n("a"), 0, 1200, false).is_ok());
    }

    // research 1.2 #6
    #[test]
    fn duplicate_refusal_covers_replacements_and_compares_the_fields() {
        let mut s = Store::new();
        s.notify(n("a"), 0, 0, false).unwrap();
        assert_eq!(s.notify(n("a"), 1, 10, false), Err(Refusal::Duplicate), "a replace identical to the last is refused too");
        let mut other_url = n("a");
        other_url.urls = vec!["file:///x".into()];
        assert!(s.notify(other_url, 0, 20, false).is_ok(), "a different URL list is not a duplicate");
        let mut other_actions = with_actions("a", &["k", "K"]);
        other_actions.urls = vec!["file:///x".into()];
        assert!(s.notify(other_actions, 0, 30, false).is_ok(), "different action names are not a duplicate");
    }

    // research 3.2
    #[test]
    fn store_cap_drops_oldest_500_without_signals() {
        let mut s = Store::new();
        for i in 0..STORE_CAP {
            s.notify(n(&i.to_string()), 0, i as u64 * 2000, false).unwrap();
        }
        assert_eq!(s.entries().len(), 1000);
        s.notify(n("new"), 0, 10_000_000, false).unwrap();
        assert_eq!(s.entries().len(), 501);
        assert_eq!(s.entries()[0].id, 501);
    }

    // research 1.3
    #[test]
    fn app_close_is_reason_3_even_for_unknown_ids() {
        let mut s = Store::new();
        s.notify(n("a"), 0, 0, false).unwrap();
        assert_eq!(s.app_close(1), vec![Event::Closed { id: 1, reason: CloseReason::Revoked }]);
        assert!(s.get(1).is_none());
        assert_eq!(s.app_close(77), vec![Event::Closed { id: 77, reason: CloseReason::Revoked }]);
    }

    // research 4.6 + owner override M14
    #[test]
    fn user_close_is_reason_2_and_kept_as_dismissed() {
        let mut s = Store::new();
        s.notify(with_actions("a", &["default", "Open"]), 0, 0, false).unwrap();
        assert_eq!(s.user_close(1), Ok(vec![Event::Closed { id: 1, reason: CloseReason::DismissedByUser }]));
        let e = s.get(1).expect("owner override: stays in history");
        assert!(e.dismissed_by_user && e.read && !e.n.actions.any() && !e.card_eligible());
        assert_eq!(e.safety_deadline_ms, None);
        assert!(!e.counts_unread(0), "a dismissed entry never counts on the bell");
        assert_eq!(s.user_close(9), Err(Refusal::UnknownId));
    }

    // owner override M14 + research 3.2 (unknown ID on replace): a replace of a dismissed entry is a fresh one
    #[test]
    fn replace_of_a_dismissed_entry_is_new_and_shown_again() {
        let mut s = Store::new();
        s.notify(n("a"), 0, 0, false).unwrap();
        s.user_close(1).unwrap();
        assert_eq!(s.notify(n("a2"), 1, 5000, false), Ok(Event::Added(1)), "as KDE, where the ID no longer exists");
        let e = s.get(1).unwrap();
        assert!(!e.dismissed_by_user && !e.read && e.card_eligible());
        assert_eq!(e.created_ms, 5000);
        assert_eq!(s.entries().len(), 1);
    }

    // owner override M14: only Clear removes
    #[test]
    fn clear_removes_and_closes_unless_the_app_was_told() {
        let mut s = Store::new();
        s.notify(n("dismissed"), 0, 0, false).unwrap();
        s.notify(n("live"), 0, 2000, false).unwrap();
        s.notify(with_actions("soft", &["default", "Open"]), 0, 4000, false).unwrap();
        s.notify(n("hard"), 0, 6000, false).unwrap();
        s.user_close(1).unwrap();
        for id in [3, 4] {
            s.card_shown(id).unwrap();
            s.card_timeout(id).unwrap();
        }
        assert_eq!(s.clear(1), Ok(vec![]), "already told: reason 2 was sent by the X");
        assert_eq!(s.clear(2), Ok(vec![Event::Closed { id: 2, reason: CloseReason::DismissedByUser }]));
        assert_eq!(s.clear(3), Ok(vec![Event::Closed { id: 3, reason: CloseReason::DismissedByUser }]), "soft: never told");
        assert_eq!(s.clear(4), Ok(vec![]), "hard: reason 1 was sent");
        assert!(s.entries().is_empty());
    }

    // research 1.5, 4.6
    #[test]
    fn action_sends_token_then_invoked_then_reason_3() {
        let mut s = Store::new();
        let mut x = with_actions("a", &["default", "Open", "ok", "OK"]);
        x.desktop_entry = "org.kde.konsole".into();
        s.notify(x, 0, 0, false).unwrap();
        assert_eq!(
            s.invoke(1, "ok"),
            Ok(vec![
                Event::ActivationToken { id: 1, desktop_entry: "org.kde.konsole".into(), token: String::new() },
                Event::ActionInvoked { id: 1, key: "ok".into() },
                Event::Closed { id: 1, reason: CloseReason::Revoked },
            ])
        );
        assert!(s.get(1).is_none(), "an action removes it from history");
    }

    // research 1.5, 4.6
    #[test]
    fn resident_action_and_settings_do_not_close() {
        let mut s = Store::new();
        let mut x = with_actions("a", &["default", "Open", "settings", "Configure"]);
        x.resident = true;
        s.notify(x, 0, 0, false).unwrap();
        assert_eq!(s.invoke(1, "default").unwrap().len(), 2);
        assert!(s.get(1).is_some());
        s.notify(with_actions("b", &["settings", "Configure"]), 0, 0, false).unwrap();
        let ev = s.invoke(2, "settings").unwrap();
        assert!(!ev.iter().any(|e| matches!(e, Event::Closed { .. })), "Configure invokes settings with no close");
        assert_eq!(s.invoke(2, "nope"), Err(Refusal::UnknownAction));
        assert_eq!(s.invoke(99, "x"), Err(Refusal::UnknownId));
    }

    // research 1.5, 1.4
    #[test]
    fn reply_is_targeted_without_action_invoked_then_reason_3() {
        let mut s = Store::new();
        s.notify(with_actions("a", &["inline-reply", "Reply"]), 0, 0, false).unwrap();
        assert_eq!(
            s.reply(1, "hi"),
            Ok(vec![Event::Replied { sender: ":1.7".into(), id: 1, text: "hi".into() }, Event::Closed { id: 1, reason: CloseReason::Revoked }])
        );
        s.notify(n("b"), 0, 0, false).unwrap();
        assert_eq!(s.reply(2, "x"), Err(Refusal::UnknownAction), "no reply action, no reply");
    }

    // research 4.6 (URL chip opened) + M15
    #[test]
    fn an_opened_url_closes_with_2_or_soft_expires_when_resident() {
        let mut s = Store::new();
        let with_urls = |summary: &str, resident: bool| {
            let mut x = with_actions(summary, &["ok", "OK"]);
            x.urls = vec!["file:///a".into(), "file:///b".into()];
            x.resident = resident;
            x
        };
        s.notify(with_urls("popup", false), 0, 0, false).unwrap();
        s.card_shown(1).unwrap();
        assert_eq!(s.url_opened(1, false), Ok(vec![Event::Closed { id: 1, reason: CloseReason::DismissedByUser }]));
        assert!(s.get(1).is_none(), "M15: removed, as KDE");
        s.notify(with_urls("resident", true), 0, 2000, false).unwrap();
        assert_eq!(s.url_opened(2, false), Ok(vec![]), "resident: nothing sent");
        let e = s.get(2).unwrap();
        assert!(e.expired == Some(Expiry::Soft) && e.n.actions.any() && !e.card_eligible(), "soft, kept, the card goes");
        // From the history list: expire instead of close; an already expired one is left alone.
        s.notify(with_urls("history", false), 0, 4000, false).unwrap();
        assert_eq!(s.url_opened(3, true), Ok(vec![Event::Closed { id: 3, reason: CloseReason::Expired }]));
        assert_eq!(s.get(3).unwrap().expired, Some(Expiry::Hard));
        assert_eq!(s.url_opened(3, true), Ok(vec![]), "already expired: unchanged");
        s.notify(n("no urls"), 0, 6000, false).unwrap();
        assert_eq!(s.url_opened(4, false), Err(Refusal::UnknownAction));
        assert_eq!(s.url_opened(99, false), Err(Refusal::UnknownId));
    }

    // research 1.5
    #[test]
    fn manager_invoke_only_emits_action_invoked() {
        let mut s = Store::new();
        s.notify(with_actions("a", &["ok", "OK"]), 0, 0, false).unwrap();
        assert_eq!(s.manager_invoke(1, "ok"), vec![Event::ActionInvoked { id: 1, key: "ok".into() }]);
        assert!(s.get(1).is_some());
    }

    // research 4.6, 8.1 #8
    #[test]
    fn card_timeout_soft_with_actions_hard_without() {
        let mut s = Store::new();
        s.notify(n("plain"), 0, 0, false).unwrap();
        s.notify(with_actions("act", &["default", "Open"]), 0, 0, false).unwrap();
        let mut t = with_actions("tr", &["ok", "OK"]);
        t.transient = true;
        s.notify(t, 0, 0, false).unwrap();
        for id in 1..=3 {
            s.card_shown(id).unwrap();
        }
        assert_eq!(s.card_timeout(1), Ok(vec![Event::Closed { id: 1, reason: CloseReason::Expired }]));
        assert_eq!(s.get(1).unwrap().expired, Some(Expiry::Hard));
        assert_eq!(s.card_timeout(2), Ok(vec![]), "expired locally: nothing on D-Bus");
        let soft = s.get(2).unwrap();
        assert_eq!(soft.expired, Some(Expiry::Soft));
        assert!(soft.n.actions.any(), "a soft expiry keeps the actions live");
        assert_eq!(s.card_timeout(3), Ok(vec![Event::Closed { id: 3, reason: CloseReason::Expired }]), "transient -> hard");
        // Transient ones stay in the store (history), research 8.3 #10.
        assert!(s.get(3).is_some());
        assert_eq!(s.card_timeout(1), Err(Refusal::UnknownId), "no card holds it any more");
    }

    // research 3.2
    #[test]
    fn safety_timer_arming_and_hand_over() {
        let mut s = Store::new();
        s.notify(n("a"), 0, 1000, false).unwrap();
        assert_eq!(s.get(1).unwrap().safety_deadline_ms, Some(1000 + 180_000), "-1 -> 60 s + 120 s");
        let mut t = n("b");
        t.expire_timeout = 4000;
        s.notify(t, 0, 3000, false).unwrap();
        assert_eq!(s.get(2).unwrap().safety_deadline_ms, Some(3000 + 64_000), "60 s + the app's timeout");
        let mut z = n("c");
        z.expire_timeout = 0;
        s.notify(z, 0, 5000, false).unwrap();
        assert_eq!(s.get(3).unwrap().safety_deadline_ms, None, "timeout 0: no safety timer");
        // A card takes it: off. The card goes without outcome: on again, from then.
        s.card_shown(1).unwrap();
        assert_eq!(s.get(1).unwrap().safety_deadline_ms, None);
        s.card_gone(1, 9000).unwrap();
        assert_eq!(s.get(1).unwrap().safety_deadline_ms, Some(9000 + 180_000));
    }

    // research 3.2, 4.6
    #[test]
    fn safety_expiry_is_always_hard() {
        let mut s = Store::new();
        s.notify(with_actions("a", &["default", "Open"]), 0, 0, false).unwrap();
        assert!(s.safety_expire(1, 179_999, false).is_empty(), "not due yet");
        assert_eq!(s.safety_expire(1, 180_000, false), vec![Event::Closed { id: 1, reason: CloseReason::Expired }]);
        let e = s.get(1).unwrap();
        assert_eq!(e.expired, Some(Expiry::Hard));
        assert!(!e.n.actions.any(), "stripped even though it had actions");
        assert!(s.safety_expire(1, 999_999, true).is_empty(), "an expired one does not expire twice");
        // Forcing fires an armed timer early, but never one a card holds.
        s.notify(n("b"), 0, 0, false).unwrap();
        s.card_shown(2).unwrap();
        assert!(s.safety_expire(2, 0, true).is_empty(), "a card holds it: no timer to fire");
        s.card_gone(2, 0).unwrap();
        assert_eq!(s.safety_expire(2, 0, true), vec![Event::Closed { id: 2, reason: CloseReason::Expired }]);
    }

    // research 3.2 (the waiting-card rule, plan section 6)
    #[test]
    fn a_waiting_notification_keeps_its_safety_timer_and_a_replace_rearms_it() {
        let mut s = Store::new();
        s.notify(n("waits"), 0, 0, false).unwrap();
        s.notify(n("waits, updated"), 1, 50_000, false).unwrap();
        assert_eq!(s.get(1).unwrap().safety_deadline_ms, Some(50_000 + 180_000));
        assert!(s.safety_expire(1, 180_000, false).is_empty(), "the old deadline no longer applies");
        // Under a card a replace does not re-arm it (our small deviation from KDE's quirk).
        s.card_shown(1).unwrap();
        s.notify(n("shown, updated"), 1, 60_000, false).unwrap();
        assert_eq!(s.get(1).unwrap().safety_deadline_ms, None);
    }

    // research 3.2
    #[test]
    fn sender_gone_strips_actions() {
        let mut s = Store::new();
        s.notify(with_actions("a", &["default", "Open", "inline-reply", "Reply"]), 0, 0, false).unwrap();
        assert!(Store::wants_sender_watch(&s.get(1).unwrap().n));
        assert!(!Store::wants_sender_watch(&n("plain")));
        assert_eq!(s.sender_gone(":1.7"), 1);
        assert!(!s.get(1).unwrap().n.actions.any());
        assert_eq!(s.sender_gone(":1.99"), 0);
    }

    // research 4.12, 3.4 + owner override M14
    #[test]
    fn unread_counts_only_inactive_unread_newer_entries() {
        let mut s = Store::new();
        s.notify(n("showing"), 0, 100, false).unwrap(); // active: not counted
        s.notify(n("dnd"), 0, 200, true).unwrap(); // added during DND: counted
        s.notify(n("expired"), 0, 300, false).unwrap();
        s.card_shown(3).unwrap();
        s.card_timeout(3).unwrap(); // expired: counted
        s.notify(n("closed"), 0, 400, false).unwrap();
        s.user_close(4).unwrap(); // dismissed: never counted
        assert_eq!(s.unread_count(0), 2);
        assert_eq!(s.unread_count(250), 1, "older than last read");
        s.mark_read(3);
        assert_eq!(s.unread_count(0), 1);
    }

    // plan S2 (shadow mode): what plasmashell forwards goes in without the duplicate refusal or a safety timer.
    #[test]
    fn observe_skips_the_duplicate_refusal_and_the_safety_timer() {
        let mut s = Store::new();
        assert_eq!(s.observe(n("a"), 0, 0, 10, false), Event::Added(1));
        assert_eq!(s.observe(n("a"), 0, 1, 11, false), Event::Added(2), "plasmashell already refused duplicates");
        assert_eq!(s.get(1).unwrap().safety_deadline_ms, None, "plasmashell owns the timing");
        assert_eq!(s.observe(n("a2"), 1, 2, 12, true), Event::Replaced(1));
        let e = s.get(1).unwrap();
        assert_eq!((e.wall_ms, e.updated_wall_ms, e.added_during_dnd, e.safety_deadline_ms), (10, Some(12), true, None));
    }

    // research 1.4, 3.2 + owner override M14, seen from the watcher's side
    #[test]
    fn observed_closes_follow_the_three_reasons() {
        let mut s = Store::new();
        for summary in ["expired", "dismissed", "revoked"] {
            s.observe(with_actions(summary, &["default", "Open"]), 0, 0, 0, false);
        }
        assert_eq!(s.observed_closed(1, 1), Some(Event::Closed { id: 1, reason: CloseReason::Expired }));
        let e = s.get(1).unwrap();
        assert!(e.expired == Some(Expiry::Hard) && !e.n.actions.any() && !e.read);
        assert_eq!(s.observed_closed(2, 2), Some(Event::Closed { id: 2, reason: CloseReason::DismissedByUser }));
        assert!(s.get(2).unwrap().dismissed_by_user && s.get(2).unwrap().read, "kept, dismissed and read (M14)");
        assert_eq!(s.observed_closed(3, 3), Some(Event::Closed { id: 3, reason: CloseReason::Revoked }));
        assert!(s.get(3).is_none(), "reason 3 removes it");
        assert_eq!(s.observed_closed(3, 3), None, "unknown IDs are ignored");
        assert_eq!(s.observed_closed(1, 9), None, "an invalid reason is ignored");
    }

    // plan 7 / research 4.12: in shadow mode the count rises when plasmashell's popup expires, not when it arrives.
    #[test]
    fn unread_rises_on_expiry_and_never_counts_dismissed_ones() {
        let mut s = Store::new();
        s.observe(n("a"), 0, 0, 100, false);
        s.observe(n("b"), 0, 0, 200, false);
        assert_eq!(s.unread_where(0, |_| true), 0, "still on screen: not counted");
        s.observed_closed(1, 1);
        assert_eq!(s.unread_where(0, |_| true), 1);
        s.observed_closed(2, 2);
        assert_eq!(s.unread_where(0, |_| true), 1, "dismissed: never counted");
        assert_eq!(s.unread_where(0, |e| e.id != 1), 0, "only what the history shows counts");
        assert_eq!(s.inactive_where(|_| true), 2);
        assert_eq!(s.clearable_ids(), vec![1, 2]);
        s.mark_all_read();
        assert_eq!(s.unread_where(0, |_| true), 0);
        // KDE caps at 99 on the bell; the uncapped number is the D-Bus property's.
        let mut big = Store::new();
        for i in 0..120 {
            big.observe(n(&i.to_string()), 0, 0, 1, true);
        }
        assert_eq!((big.unread_where(0, |_| true), big.unread_count(0)), (120, 99));
    }

    // research 2.2: user-action feedback counts as read from the start.
    #[test]
    fn user_action_feedback_arrives_read() {
        let mut s = Store::new();
        let mut x = n("a");
        x.user_action_feedback = true;
        s.observe(x, 0, 0, 0, true);
        assert!(s.get(1).unwrap().read);
    }

    // research 3.2 (the server name lost), plan S2 (plasmashell restarts)
    #[test]
    fn expire_all_locally_marks_the_live_ones_expired_without_events() {
        let mut s = Store::new();
        s.observe(with_actions("live", &["default", "Open"]), 0, 0, 0, false);
        s.observe(n("dismissed"), 0, 0, 0, false);
        s.observed_closed(2, 2);
        assert_eq!(s.expire_all_locally(), vec![1]);
        assert!(s.get(1).unwrap().expired == Some(Expiry::Hard) && !s.get(1).unwrap().n.actions.any());
        assert_eq!(s.get(2).unwrap().expired, None, "a dismissed one stays as it was");
    }

    // S6: jobs take IDs from the same counter; a notification never gets or replaces one
    #[test]
    fn job_ids_are_reserved() {
        let mut s = Store::new();
        assert_eq!(s.notify(n("a"), 0, 0, false), Ok(Event::Added(1)));
        let job = s.reserve_id();
        assert_eq!(job, 2);
        assert_eq!(s.notify(n("b"), 0, 0, false), Ok(Event::Added(3)), "the counter skips the job's ID");
        assert_eq!(s.notify(n("c"), job, 2000, false), Ok(Event::Added(4)), "a replace naming a job is a new notification");
        s.release_id(job);
        assert!(!s.is_reserved(job));
        assert_eq!(s.notify(n("d"), 0, 4000, false), Ok(Event::Added(5)), "a released number is not reused");
    }

    // history file -> store; the limits come from notify.conf
    #[test]
    fn restore_takes_fresh_ids_and_the_limits_apply() {
        let mut s = Store::with_limits(4, 2);
        let r = Restored {
            n: n("old"),
            class: AppClass { resolved_entry: "org.kde.konsole".into(), configurable: true },
            wall_ms: 5,
            updated_wall_ms: None,
            expired: None,
            dismissed_by_user: false,
            read: true,
            added_during_dnd: false,
        };
        assert_eq!(s.restore(r.clone(), 0), 1);
        let e = s.get(1).unwrap();
        assert_eq!((e.expired, e.read, e.wall_ms), (Some(Expiry::Hard), true, 5), "restored = no longer on screen");
        assert_eq!(s.observe(n("new"), 0, 0, 0, false), Event::Added(2), "the counter skips restored IDs");
        s.restore(r.clone(), 0);
        s.restore(r, 0);
        assert_eq!(s.observe(n("fifth"), 0, 0, 0, false), Event::Added(5));
        assert_eq!(s.entries().iter().map(|e| e.id).collect::<Vec<_>>(), vec![3, 4, 5], "at 4, the oldest 2 went at once");
    }
}
