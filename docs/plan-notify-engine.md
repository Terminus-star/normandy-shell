# Plan E1 + E2: Plasma's notification engine in normandy-menu (draft, awaiting your OK)

Drafted 2026-11-29 by Gemini 4 Neon (agy, high effort) from the files it was given in the prompt (the Backend trait, the spike, the
libnotificationmanager headers, parts of docs/plan-notifications.md and notify/tests/private_bus.rs); it had no tools and changed
nothing. Reviewed by the main session: its claims about `Notifications::clear` (only `ClearExpired`) and the model's `invokeAction` /
`configure` (no activation token) were checked against the installed headers. Its own "not checked" list (section 5) stands. Notes from
the review: the CMake target is `PW::LibNotificationManager` (used by the spike); normandy-menu already owns `io.github.terminus_star.NormandyMenu`.


## 1. E1: Plasma notification engine in `normandy-menu`

### Startup gate and `_plasma_dbus_master`
- The engine stays **off by default**.
- Start it only when an explicit CLI flag `--notify-engine` or env var `NORMANDY_MENU_NOTIFY_ENGINE=1` is set.
- Set `qApp->setProperty("_plasma_dbus_master", true)` **only** when an additional explicit takeover flag (`--notify-takeover` / `NORMANDY_MENU_NOTIFY_TAKEOVER=1`) is set, **before** calling `Server::self().init()`.
- Without `--notify-takeover`, refuse to start if `org.kde.plasmashell` is on the session bus (same guard as `menu/src/notify_spike.cpp`), so tests on a private bus never touch a live Plasma session.
- Actual takeover of plasmashell is out of scope here.

### Objects created inside `normandy-menu`
Create a dedicated controller `NotifyEngine : QObject` owning:
1. `NotificationManager::Server::self()` — call `init()` once to claim `org.freedesktop.Notifications`; watch `validChanged`, `serviceOwnershipLost`, `inhibitedByApplicationChanged`, `inhibitionApplicationsChanged`.
2. `NotificationManager::Settings` (`live = true`) — reads/writes `plasmanotifyrc` via KConfig (popup timeout, DND `until`, app/service blacklists and DND whitelists, low-priority flags, job settings, mirrored/fullscreen/screensharing flags). `DoNotDisturbSettings` is only needed directly if checking `isUntilImmutable()` (assumption: `Settings` wraps the rest of `DoNotDisturbSettings`).
3. Two `NotificationManager::Notifications` proxy models (initialized outside QML via `QQmlParserStatus::classBegin()` -> configure -> `componentComplete()`, as in `notify_spike.cpp`), both with `groupMode = GroupDisabled`, `limit = 0`, `showNotifications = true`, `showJobs = settings->jobsInNotifications()`:
   - `m_liveModel`: `showExpired = false`, `showDismissed = false`, filtered by `popupBlacklisted*` and `lowPriorityPopups` (switched to DND `urgencies` + `doNotDisturbPopupWhitelisted*` while DND is active).
   - `m_historyModel`: `showExpired = true`, `showDismissed = true`, `showAddedDuringInhibition = true`, `ignoreBlacklistDuringInhibition = true`, filtered by `historyBlacklisted*` and `lowPriorityHistory`.
4. ID map (`u32 <-> (TypeRole, rawId / QPersistentModelIndex)`): notifications keep their `uint` ID; jobs get synthetic disjoint `u32` IDs (e.g. `0x8000_0000 | jobId`) because `Notifications::IdRole` mixes `uint` notification IDs and job sources.
5. `m_dismissedHistory` (in-memory overlay for M14) and `m_historyPanel` (`QString output, int width`) + `m_fullscreenOutputs` (`QStringList`).
6. DND coordinator: computes effective DND from `Settings` (`until > now`, `notificationsInhibitedByApplication`, `inhibitNotificationsWhenFullscreen && fullscreenFocused`, `inhibitNotificationsWhenScreensMirrored && screensMirrored`, screen-sharing state) + a `QTimer` for `until` expiry, updates `Server::self().setInhibited(active)`, updates `m_liveModel` filters, and calls `m_historyModel->showInhibitionSummary(...)` when DND ends.

### D-Bus interface: `io.github.terminus_star.NormandyNotifications`
Exported on `/io/github/terminus_star/NormandyNotifications` (claiming well-known name `io.github.terminus_star.NormandyNotifications` on the session bus, or via `normandy-menu`'s existing bus name — exact existing name not checked).

**Item dictionary (`a{sv}`)** keys: `id: u`, `summary: s`, `body: s`, `app_name: s`, `app_icon: s`, `icon: s`, `has_image: b`, `desktop_entry: s`, `category: s`, `urgency: y`, `timeout: i`, `card_timeout_ms: i` (`-1` = `None`, computed from `TimeoutRole`, `Settings::popupTimeout()`, +5000 ms if `UrlsRole` non-empty and timeout `-1`, `-1` for critical or running job with `permanentJobPopups()`), `resident: b`, `transient: b`, `user_action_feedback: b`, `actions: a(ss)`, `has_default_action: b`, `default_action_label: s`, `has_reply: b`, `reply_label: s`, `reply_placeholder: s`, `reply_submit_text: s`, `reply_submit_icon: s`, `urls: as`, `wall_ms: t`, `updated_wall_ms: t` (`0` = never); history adds `expired: b`, `dismissed: b`, `read: b`, `resolved_entry: s`, `configurable: b`, `configure_label: s`, `job_running: b`; jobs add `is_job: b` and `job_*` fields from `Job` (`JobDetailsRole`).

| `Backend` method | D-Bus member & signature | `libnotificationmanager` call(s) | Library gap? |
|---|---|---|---|
| `live()` | `GetLive() -> aa{sv}` | Iterate `m_liveModel` rows (`data(idx, role)` + `JobDetailsRole`) | Unified `u32` IDs and `card_timeout_ms` computed in E1 |
| *(image fetch)* | `GetImage(u id) -> (i w, i h, ay rgba)` | `ImageRole` (`QImage` -> `RGBA8888`) | D-Bus dicts omit pixels; separate call avoids bloat |
| `history()` | `GetHistory() -> aa{sv}` | Iterate `m_historyModel` + merge `m_dismissedHistory` | **Gap:** M14 dismissed entries are dropped by KDE |
| `last_read_ms()` | Prop `LastReadMs: t` | `m_historyModel->lastRead()` | None |
| `outcomes_allowed()` | Prop `OutcomesAllowed: b` | `Server::self().isValid()` | None |
| `dismiss(id)` | `Dismiss(u id)` | Snapshot to `m_dismissedHistory`, then `m_historyModel->close(idx)` (for running job: hide via `DismissedRole`) | **Gap:** `close()` deletes from KDE store (see M14) |
| `invoke_action(id, key, token)` | `InvokeAction(u id, s key, s token)` | Notification: `Server::self().invokeAction(rawId, key, token, behavior, nullptr)`; `"settings"`: `m_historyModel->configure(idx)`; Job: `suspendJob`/`resumeJob`/`killJob` | **Gap:** `Notifications::invokeAction` takes no token (use `Server::invokeAction`); `configure()` takes no token; job `"open"` has no library call (use `Job::effectiveDestUrl()`) |
| `reply(id, text)` | `Reply(u id, s text)` | `m_historyModel->reply(idx, text, behavior)` | None |
| `url_opened(id, from_history)` | `UrlOpened(u id, b from_history)` | *(none)* | **Gap:** no library call; E1 marks read and soft-expires/dismisses if `!from_history` |
| `card_shown(id)` | `CardShown(u id)` | `m_liveModel->stopTimeout(idx)` | None |
| `card_timeout(id)` | `CardTimeout(u id)` | Hard: `m_liveModel->expire(idx)`; Soft: hide popup keeping actions | **Gap (not checked):** verify if `expire()` does soft-expiry or needs `DismissedRole` |
| `card_gone(id)` | `CardGone(u id)` | `m_liveModel->startTimeout(idx)` | None |
| `mark_read(id)` | `MarkRead(u id)` | `m_historyModel->setData(idx, true, ReadRole)` + `m_dismissedHistory` | **Not checked:** whether `ReadRole` is writable via `setData` (fallback: E1 read set) |
| `mark_all_read()` | `MarkAllRead()` | Set `ReadRole` on all rows, `setLastRead(now)`, `hideInhibitionSummary()` | No single library call to mark all rows read |
| `clear(ids)` | `Clear(au ids)` | Drop from `m_dismissedHistory`; `m_historyModel->close(idx)` per ID | **Gap:** `Notifications::clear()` only accepts `ClearExpired` |
| `clear_all()` | `ClearAll()` | Clear `m_dismissedHistory`, `clear(ClearExpired)`, then `close(idx)` on remaining rows | **Gap:** `ClearFlags` has no `ClearAll` |
| `history_shown(out, w)` | `HistoryShown(s output, i width)` | Open: `hideInhibitionSummary()`; Close: `setLastRead(now)` | **Gap:** panel geometry stored in E1 |
| `history_panel()` | Prop `HistoryPanel: (si)` | Read `m_historyPanel` | **Gap:** stored in E1 |
| `fullscreen_outputs()` | Prop `FullscreenOutputs: as` | Read `m_fullscreenOutputs` (and feed `Settings::setFullscreenFocused`) | **Gap:** `Settings` only tracks global bool `fullscreenFocused` |
| `dnd()` | `GetDnd() -> (b on, s reason, x until, as apps, as reasons)` | `Settings`: `notificationsInhibitedUntil`, `notificationsInhibitedByApplication`, `notificationInhibitionApplications/Reasons`, `screensMirrored`, `fullscreenFocused` | Computed composite struct in E1 |
| `set_dnd(on, until)` | `SetDnd(b on, x until_unix)` | `setNotificationsInhibitedUntil` / `resetNotificationsInhibitedUntil`, `revokeApplicationInhibitions`, `setScreensMirrored(false)`, `setFullscreenFocused(false)`, `save()` | Returns D-Bus error string on past time / immutable / save failure |
| `job_cancel(id)` | `JobCancel(u id)` | `m_historyModel->killJob(idx)` | None |
| `job_suspend(id)` | `JobSuspend(u id)` | `m_historyModel->suspendJob(idx)` | None |
| `job_resume(id)` | `JobResume(u id)` | `m_historyModel->resumeJob(idx)` | None |
| `job_progress()` | Prop `JobProgress: (uu)` | `(m_historyModel->activeJobsCount(), m_historyModel->jobsPercentage())` | None |

**D-Bus signals (mapping to `Backend::subscribe(Change)`):**
- `NotificationAdded(u id)` — emitted on model `rowsInserted`.
- `NotificationUpdated(u id)` — emitted on model `dataChanged` or M14 dismiss transition.
- `NotificationRemoved(u id, u reason)` — emitted on `rowsAboutToBeRemoved` (`1` expired, `2` dismissed, `3` revoked, `4` cleared; suppressed when moved to `m_dismissedHistory`).
- `DndChanged()` — emitted when effective DND, `until`, or inhibiting apps change.
- `HistoryToggleRequested(s token)` — emitted on `m_historyModel->showNotificationsRequested()` (empty token) or an external `ToggleHistory(s token)` call.
- `HistoryPanelChanged(s output, i width)` — emitted by `HistoryShown`.
- `JobProgressChanged(u count, u percent)` — emitted on `activeJobsCountChanged` / `jobsPercentageChanged`.
- `LastReadChanged(t ms)` — emitted on `m_historyModel->lastReadChanged`.
- `FullscreenChanged(as outputs)` — emitted when fullscreen outputs change.

## 2. E2: Rust `Backend` over D-Bus

### Module and state model
- New file: `notify/src/dbus_backend.rs` defining `pub struct DbusBackend` implementing `Backend`.
- Wire a backend selector flag/env in `notify/src/main.rs` / `lib.rs` (exact entry point not checked), keeping `Rc<Server>` as the default until takeover.
- Uses `gio::DBusConnection` (already used in `notify/tests/private_bus.rs`; `notify/Cargo.toml` dependencies not checked).
- Holds a local `RefCell<Cache>` (live vec, history vec, cached RGBA images keyed by `(id, updated_wall_ms)`, DND info, job progress, last_read, history_panel, fullscreen_outputs, `outcomes_allowed`) plus the N4 `history.rs` store.
- Tracks local monotonic `created_ms` / `updated_ms` per ID whenever `wall_ms` / `updated_wall_ms` first appears or changes, so `cards.rs` sees monotonic timestamps without cross-process clock coupling.
- All read methods (`live`, `history`, `dnd`, etc.) return immediately from the cache. Mutating methods call D-Bus synchronously with a short timeout (e.g. 2 s) so `Result` returns at once.

### Mapping D-Bus signals to `Change`
- `subscribe(f)` appends `f` to `RefCell<Vec<Box<dyn Fn(Change)>>>`.
- One `gio::SignalSubscription` on `/io/github/terminus_star/NormandyNotifications` refreshes the affected cache slice and dispatches to subscribers:
  - `NotificationAdded(id)` / `NotificationUpdated(id)` -> refresh live/history (+ `GetImage` if `has_image` changed), update N4 disk history, emit the corresponding `Change` added/updated variant.
  - `NotificationRemoved(id, reason)` -> drop from cache, delete from N4 disk history if `reason` is `3` (revoked) or `4` (cleared), emit `Change` removed variant.
  - `DndChanged()` -> call `GetDnd()`, emit `Change::Dnd`.
  - `HistoryToggleRequested(token)` -> emit `Change::ToggleHistory(token)`.
  - `HistoryPanelChanged`, `JobProgressChanged`, `LastReadChanged`, `FullscreenChanged` -> update cache and emit corresponding `Change` variants (exact variant names in `notify/src/server.rs` not checked).
- Watch `NameOwnerChanged` for `io.github.terminus_star.NormandyNotifications`: if the owner vanishes, set `outcomes_allowed = false` and notify subscribers; on re-appearance, re-sync full state.

### Mapping D-Bus errors to `Refusal`
- E1 returns typed D-Bus errors under `io.github.terminus_star.NormandyNotifications.Error.*`:
  - `.NotFound`, `.Expired`, `.NotAllowed`, `.InvalidAction`, `.Unsupported` -> mapped 1:1 to `Refusal` variants in `DbusBackend::map_err(&glib::Error)` (exact `Refusal` variants in `notify/src/model.rs` not checked).
  - Any transport/timeout `glib::Error` maps to the unavailable/not-allowed `Refusal` variant and logs a warning.
- `set_dnd` returns `Err(err.message().to_string())` directly from the D-Bus error reply.

### Running frontend tests on a private bus
- Reuse the harness pattern from `notify/tests/private_bus.rs` (`dbus-daemon --session --nofork --print-address=1`, socket in `CARGO_TARGET_TMPDIR`, `PR_SET_PDEATHSIG` + `Drop` guard).
- Add a new `#[ignore]` integration test `notify/tests/dbus_backend_private_bus.rs`:
  1. Spawn private `dbus-daemon`.
  2. Spawn `normandy-menu --notify-engine` with `DBUS_SESSION_BUS_ADDRESS=<private>`, `XDG_CONFIG_HOME` and `XDG_STATE_HOME` pointed at temp dirs inside `CARGO_TARGET_TMPDIR`, and `QT_QPA_PLATFORM=offscreen` (assumption: verify `normandy-menu` starts headless with `offscreen`).
  3. Wait for `org.freedesktop.Notifications` and `io.github.terminus_star.NormandyNotifications` on the private bus.
  4. Construct `DbusBackend::connect(private_conn, temp_state_dir)` — never opens the real session bus.
  5. Drive notifications via `org.freedesktop.Notifications.Notify` on the private bus and run the existing frontend test assertions parameterized over `Rc<dyn Backend>` (other files in `notify/tests/` were not checked).

## 3. Where owner's additions (N4, M13, M14, M11) live

- **N4 (history saved to disk, 0600, 30 days, no images)** -> **E2 (`notify/src/dbus_backend.rs`, reusing `notify/src/history.rs`)**.
  - On startup, `DbusBackend` loads `$XDG_STATE_HOME/normandy-shell/notifications.hist` as expired entries with disjoint IDs and merges them into `history()`. Signals upsert new/updated entries, persist read flags, and delete entries on reason 3 (revoked) or `Clear`/`ClearAll`. Avoids rewriting `history.rs` in C++.
- **M13 (hover pauses timer with line frozen)** -> **Frontend (`notify/src/cards.rs`), unchanged**.
  - `cards.rs` calls `card_shown(id)` -> E1 calls `stopTimeout(idx)`. While shown, `cards.rs` owns the countdown and frozen line; only when its timer hits zero does it call `card_timeout(id)`.
- **M14 (X close keeps entry in history as dismissed)** -> **E1 (`menu/src/notify_engine.cpp`)**, persisted by N4 in E2.
  - On `Dismiss(id)` for a notification, E1 snapshots the row (`dismissed = true`, `read = true`, actions cleared) into `m_dismissedHistory` before calling `m_historyModel->close(idx)`. The app still gets `NotificationClosed(id, 2)`, and E1 emits `NotificationUpdated(id)` instead of `NotificationRemoved`. Only `Clear`/`ClearAll` removes it.
- **M11 ("+N" waiting count)** -> **Frontend (`notify/src/cards.rs`), unchanged**.
  - E1's `m_liveModel` has `limit = 0`, so `live()` returns all live notifications. `cards.rs` shows 3 cards and displays `live.len() - 3`. Waiting cards (4th+) never call `card_shown`, so KDE's safety timer stays armed in E1.

## 4. Files to create or change (in order) and what stays untouched

1. `dbus/io.github.terminus_star.NormandyNotifications.xml` *(create)* — D-Bus introspection contract for E1/E2.
2. `menu/src/notify_engine.h` & `menu/src/notify_engine.cpp` *(create)* — `NotifyEngine` wrapping `libnotificationmanager` and exporting `io.github.terminus_star.NormandyNotifications`.
3. `menu/CMakeLists.txt` *(edit)* — compile `notify_engine.cpp` and link `Plasma::NotificationManager` (or existing spike target; exact CMake target name not checked).
4. `menu/src/main.cpp` *(edit)* — parse `--notify-engine` / `--notify-takeover` (and env vars), set `_plasma_dbus_master` only on takeover, start `NotifyEngine` only when requested (exact file name not checked).
5. `notify/src/dbus_backend.rs` *(create)* — `DbusBackend` implementing `Backend`, signal->`Change` dispatch, error->`Refusal` mapping, image cache, N4 `history.rs` merge.
6. `notify/src/lib.rs` & `notify/src/main.rs` *(edit)* — expose `dbus_backend` and add backend selection flag (exact wiring not checked).
7. `notify/tests/dbus_backend_private_bus.rs` *(create)* — private-bus round-trip and frontend tests against `normandy-menu --notify-engine` + `DbusBackend`.

**Stays untouched:**
- `notify/src/frontend.rs` (`Backend` trait stays unchanged, unless a small helper is needed after checking `Change`/`Refusal`).
- `notify/src/cards.rs`, `notify/src/panel.rs` (M13, M11, card art, springs, history UI).
- `notify/src/server.rs`, `model.rs`, `spec.rs`, `dnd.rs`, `jobs*.rs`, `history.rs` (existing Rust engine stays working as the default backend during E1+E2).
- `panel/src/bar.rs`, `panel/src/menus.rs` (bell and panel menu, unless bell talks directly to `NormandyNotify` — not checked).
- `menu/src/notify_spike.cpp` (can remain or be retired after E1 passes).

## 5. Risks, open questions, and what was NOT checked

### Risks & open questions to verify live with the owner
1. **`Notifications::expire(idx)` soft vs hard expiry:** Does KDE's `expire()` keep actions for resident/actionable non-transient notifications, or does it always send `CloseReason::Expired` and strip actions? If the latter, E1 must use `DismissedRole` for soft expiry.
2. **`ReadRole` and `DismissedRole` writability:** Header only explicitly documents `IsGroupExpandedRole` as writable in `setData()`. Verify whether `setData(idx, true, ReadRole)` and `setData(idx, true, DismissedRole)` work on both notifications and jobs.
3. **`Notifications::close(idx)` on jobs vs notifications:** Verify `close(idx)` on a running job removes/hides without killing, vs `DismissedRole` for M14 dismiss of a running job card.
4. **DND end behavior & low-urgency quirk:** Verify whether `m_historyModel->showInhibitionSummary(...)` matches `plan-notifications.md` §7 without triggering KDE's low-urgency late-popup quirk.
5. **Fullscreen source:** `Settings::fullscreenFocused` requires someone to detect focused fullscreen windows. Confirm whether `normandy-menu`'s existing `libtaskmanager` feeds this directly or via an `UpdateWindows` D-Bus method.
6. **Headless `normandy-menu` in tests:** Verify `normandy-menu --notify-engine` starts cleanly under `QT_QPA_PLATFORM=offscreen` without crashing in `libtaskmanager`/Wayland setup.
7. **Bell integration (`panel/`):** If the bell reads unread count from `io.github.terminus_star.NormandyNotify` rather than in-process `Backend`, confirm whether `normandy-notify` still exports `io.github.terminus_star.NormandyNotify` when backed by `DbusBackend` (so N4 disk history is included in bell unread count).

### Explicit list of what was NOT checked
- `notify/src/server.rs` (`Change` enum variants, `url_opened` exact semantics).
- `notify/src/model.rs` (`Refusal` enum variants).
- `notify/src/spec.rs`, `notify/src/dnd.rs`, `notify/src/jobs.rs`, `notify/src/history.rs` (exact struct fields and `history.rs` API).
- `notify/src/cards.rs`, `notify/src/panel.rs`, `notify/src/lib.rs`, `notify/src/main.rs`, `notify/Cargo.toml`.
- `notify/tests/*` beyond the first 90 lines of `notify/tests/private_bus.rs`.
- `dbus/io.github.terminus_star.NormandyNotify.xml`.
- `menu/CMakeLists.txt` and `menu/src/*` besides `notify_spike.cpp` (bus name, CLI parser, Wayland/Qt startup).
- `panel/src/bar.rs` and `panel/src/menus.rs`.
- `libnotificationmanager` `.cpp` implementation (only the provided public headers were read).

---

## Status E1: built 2026-11-29 (by a Claude Sonnet subagent), reviewed, awaiting your OK for E2

`menu/dbus/io.github.terminus_star.NormandyNotifications.xml`, `menu/src/notify_engine.{h,cpp}`, `menu/CMakeLists.txt` (option `NORMANDY_NOTIFY_ENGINE`, OFF),
`menu/src/main.cpp` (`--notify-engine`, `--notify-takeover`). Off in two layers (build option, run flag); refuses where plasmashell is on the bus
unless `--notify-takeover`. Tested only on a private bus (`scratch/notify-e1/smoke.sh`, `guard.sh`); the main session reran the smoke test
(exit 0, same results) and checked: no process left behind, the session's notification server is still plasmashell, the default build has no
notificationmanager linked. Answers to section 5: `expire()` is always a hard expiry (soft expiry = `setData(DismissedRole)`, which works);
`ReadRole` and `DismissedRole` are writable; `close()` on a running job does not kill it (hidden with DismissedRole); DND's end summary card
comes back as low urgency whatever is asked (Plasma's quirk); the engine runs headless under `QT_QPA_PLATFORM=offscreen`. Added beyond the
table: `SetFullscreenOutputs(as)` (the fullscreen feeder) and `ToggleHistory(s)`. Not run: `InvokeAction "settings"` and a job's `"open"`.
Found: Plasma's `/etc/xdg/plasmanotifyrc` keeps notifications without a desktop-entry hint out of history (`[@other] ShowInHistory=false`).

## Status E2: built 2026-11-29 (Claude Sonnet subagent), reviewed and rerun by the main session

`notify/src/dbus_backend.rs` (new): `DbusBackend` implements `Backend` over `io.github.terminus_star.NormandyNotifications` (cache refreshed by signals,
writes with NO_AUTO_START and a 2 s timeout, D-Bus errors mapped to `Refusal`, images via `GetImage`, N4 disk history mirrored through
`history.rs`); `notify/src/main.rs`: `--backend rust|plasma` / `NORMANDY_NOTIFY_BACKEND`, `rust` stays the default; ignored test
`notify/tests/dbus_backend_private_bus.rs` against the E1 engine on a private bus with no service directories. Rerun: 151 unit tests pass, the
integration test passes ("all checks passed; changes seen: 45", 1.2 s), nothing left running, the session notification server is still
plasmashell. Open: `--backend plasma` never run with GTK; in that mode nothing owns the bell's `io.github.terminus_star.NormandyNotify` and nothing feeds
`SetFullscreenOutputs` (risk 7); every change re-reads both lists synchronously (an unresponsive engine stalls the UI up to 2 s).

## Status E2 follow-ups, S4 reply, S7, S8 (plasma route): built 2026-11-30 (Claude Sonnet subagent), tested on private buses, awaiting your live check

**Built.** (1) `normandy-notify` defaults to `--backend plasma`; `--backend rust` stays (its private-bus tests pass `--backend rust`);
CMake `NORMANDY_NOTIFY_ENGINE` defaults ON (the engine still starts only with `--notify-engine`). (2a) `plasma_control.rs` serves
`io.github.terminus_star.NormandyNotify` from the `DbusBackend`, so the bell, its count, the DND toggle and the history toggle work unchanged; (2b)
`UpdateWindows` -> `SetFullscreenOutputs`, `UpdateFocus` -> the new `SetFullscreenFocused`; (2c) `DbusBackend` is asynchronous (first
read in `connect`, then coalesced `call_future` reads and fire-and-return writes; refusals in `errors()`); (2d) the new
`SetScreensMirrored` fed from GDK's monitors (`dnd::watch_screens_with`). (3) sounds: the engine passes `sound_name`, `sound_file`,
`suppress_sound` (from `HintsRole`); the cards play them with libcanberra as before (no new library). (4) the history panel's inline
reply (`panel.rs`, `view.rs`). (5) S7 (see below). (6) `normandy notify on|off|status [--dry-run] [--rust]`, the two
units, the way back.

**Assumptions taken.** The engine's `SetFullscreenOutputs` no longer sets the DND trigger; the DND "fullscreen" reason is the new
`SetFullscreenFocused(b)` (Plasma and the Rust engine use the focused window). The library's `Settings::setFullscreenFocused` /
`setScreensMirrored` did nothing in this process (their guard is a global flag), so the engine keeps both booleans itself. A write
returns `Ok` at once and a refusal arrives later (an old test asserted it at the call; it now waits for `errors()`). The fullscreen
outputs the engine reports are empty while `[DoNotDisturb] WhenFullscreen` is off. Flatpak: the engine's own portal backend is the
route; our `portal.rs` backend is only a spare (routing xdg-desktop-portal to it needs root or `XDG_DESKTOP_PORTAL_DIR`: see notify/README.md).

**Found and fixed on the way.** (a) The library's `BodyRole` is wrapped as `<?xml version="1.0"?><html>...</html>`: every body
showed it in plasma mode (the E1/E2 tests only looked at summaries); the engine now hands over the markup itself. (b) Items the history
rules leave out (`ShowInHistory=false`: a bare `notify-send`, vlc, klipper) were only in the live model, but `InvokeAction`, `Dismiss`,
`Reply`, `UrlOpened`, `MarkRead` looked in the history model only, so a card's buttons and X did nothing for them; the engine now
falls back to the live model. (c) Portal notifications' library IDs have the top bit set, which is our job range: they get
`0x20000000 | low 29 bits`. (d) A list read in flight when an entry is removed must not mirror it back into the history file.

**Not checked.** The library's `ActionInvoked` back to a Flatpak app (nothing was emitted on the private bus after our
`InvokeAction`; no real xdg-desktop-portal ran). `InvokeAction "settings"`. The history panel's reply field in GTK (no display was
used): only its pure parts are unit-tested. `normandy notify on` / `off` themselves were never run (only `--dry-run` and `status` on
a private bus). T0b (Plasma's own popups through plasmawindowed as the emergency stopgap) needs you present: still open.

**Live checklist (plasma route; the owner runs it, with no file copy running).** Restart the apps you test after the switch
(KNotification caches the capability list per process, F7).
1. `normandy notify status` shows the engine (`normandy-menu`) owning `org.freedesktop.Notifications`, the two job names and
   `io.github.terminus_star.NormandyNotifications`, and `normandy-notify` owning `io.github.terminus_star.NormandyNotify`.
2. `notify-send` (all urgencies, `-t 0`, replace with `-r`, transient `-h boolean:transient:true`): cards in the media look, KDE's
   timer rules; `-h string:sound-name:message-new-instant` plays, `-h boolean:suppress-sound:true` does not, and nothing plays in DND.
3. A bare `notify-send` (no desktop-entry) is NOT in the history (`plasmanotifyrc` `@other`), yet its card's X and its action buttons
   work (`notify-send -A act=Do ...` needs libnotify 0.8: `ActionInvoked` reaches the sender).
4. A Dolphin copy with Cancel: the job card, the bell's ring and count; Pause / Resume / Cancel.
5. Konsole's notification action raises its window (activation token); KDE Connect inline reply from the CARD and from the HISTORY
   PANEL (the Reply button there opens a field; Send reaches only the sender).
6. Configure opens System Settings > Notifications for the app; DND from our bell and from Plasma's agree; a critical card survives
   DND; the bell's count follows MarkAllRead; closing the history moves "last read".
7. Fullscreen: a fullscreen window turns DND on (`fullscreen` reason) and popups keep off its output; mirrored screens turn it on.
8. Chromium / Electron notifications; a Flatpak app's notification (plasma's `plasmanotify` name is the engine's: card shows;
   action buttons and the app being told are NOT yet seen: the library showed no `ActionInvoked` after our `InvokeAction` on a private bus).
9. History survives a restart of `normandy-notify` (the file) but not of the engine (its own memory, then the file's entries show
   as saved ones).
10. `normandy notify off` brings Plasma's popups back within seconds, removes our files, and a plain `normandy-menu` runs again.
