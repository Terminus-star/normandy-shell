# Research: how KDE's notification server and popups actually work (plasma-workspace 6.8.3)

Written 2026-11-22 for `docs/plan-notifications.md`. Research only. Everything below is in our own words, with
file:line pointers into KDE's sources. normandy-shell is Apache-2.0; plasma-workspace is GPL/LGPL, so **no KDE code is
copied here or anywhere in the repo**. Short identifiers (class, role and setting names) are named so you can look
them up.

**Sources.** Installed: `plasma-workspace 6.8.3-1.1` and `knotifications 6.32.0-1.1` (`pacman -Q`). Read through
`gh api repos/KDE/<repo>/contents/<path>?ref=<tag>` at tags `v6.8.3` and `v6.32.0`. The local copies are in
`scratch/kde-notify-research/` (untracked: never `git add`). Also read: `/etc/xdg/plasmanotifyrc`,
`~/.config/plasmanotifyrc` and `/usr/share/dbus-1/services/org.kde.plasma.Notifications.service` (all read-only).
Nothing was called on plasmashell's D-Bus objects.

**Path prefixes used below**
- `lnm/` = `plasma-workspace/libnotificationmanager/`
- `app/` = `plasma-workspace/applets/notifications/`
- `kn/` = `knotifications/src/`
- `shell/main.cpp` = `plasma-workspace/shell/main.cpp`
- A bare line range like `(147)` refers to the file named most recently in the same bullet. Where that could be
  unclear, the file is named again.

**Legend:** *(verified)* I read it in the code at the cited lines. *(unverified)* I inferred it, or it lives outside
the files I read. *(quirk)* The code does this, but it looks accidental.

---

## 0. The pipeline in one picture

```
app --Notify--> ServerPrivate (lnm/server_p.cpp)            ID, Notification object, 1-s duplicate refusal
                  | Qt signal notificationAdded / Replaced / Removed (lnm/server.h:190-203)
                  v
            NotificationsModel (one per process)             the store: a plain list + safety timers
                  |                                           + sender watcher + 50 ms batched removal
          Notifications proxy (lnm/notifications.cpp)        filter -> sort -> [group] -> limit
            /                         \
  popupNotificationsModel        historyModel
  (app/global/Globals.qml)       (app/main.qml)
       | Instantiator                  | ListView in the bell's popup (app/FullRepresentation.qml)
       v
  NotificationPopup windows (app/NotificationPopup.qml)      the popup timer, hover, clicks
       | close() / expire() / invokeAction() / reply()
       v
  Server::closeNotification -> D-Bus NotificationClosed(id, reason)
  Server::invokeAction      -> ActivationToken, ActionInvoked, maybe CloseNotification
```

The server half and the model half run in the same process (plasmashell) and talk through Qt signals. The popup
half is QML on top of the same model. So "the server" and "the popups" are not separate programs in KDE.

---

## 1. The server: `ServerPrivate` (lnm/server_p.cpp, lnm/server.cpp)

### 1.1 Registration (F2, F3)
- plasmashell tells the library it is the "D-Bus master" by setting an application property *(verified)*:
  `shell/main.cpp:187-188`, read back by `Utils::isDBusMaster` (`lnm/utils.cpp:130-133`).
- The master registers `org.freedesktop.Notifications` with **replace existing + do not allow replacement**. Any
  other process that links the library (for example `plasmawindowed`) registers with **do not queue + allow
  replacement**, and listens for losing the name (`lnm/server_p.cpp:92-109`) *(verified)*.
- If registration fails, `init()` returns false and is never retried. Its only caller is the `NotificationsModel`
  constructor (`lnm/notificationsmodel.cpp:47`), and that model is a process-wide singleton
  (`lnm/notificationsmodel.cpp:16-25`) *(verified)*.
  - Whether Qt's "replace existing" also implies "do not queue" (so plasmashell fails at once rather than waiting in
    the queue) is Qt behaviour, not shown here *(unverified; T0 still checks it)*.
- The job names `org.kde.JobViewServer` and `org.kde.kuiserver` follow the same master rule
  (`lnm/jobsmodel_p.cpp:120-167`) *(verified)*.
- **F3 is confirmed.** The session service file starts `plasma_waitforname org.freedesktop.Notifications` when
  nobody owns the name (`/usr/share/dbus-1/services/org.kde.plasma.Notifications.service:2-3`) *(verified)*.
- If `[Notifications] ListenForBroadcasts` is set in plasmashellrc (default off), it also listens for system-bus
  broadcast notifications (`lnm/server_p.cpp:115-127, 307-342`) *(verified; we can skip it)*.

### 1.2 `Notify`, step by step (`lnm/server_p.cpp:135-264`). All of it runs synchronously, inside the D-Bus call.
1. **ID** (144-155). If `replaces_id > 0`, that number is used as the ID **without checking that it exists or
   belongs to the caller**. Otherwise a counter that starts at 1 and only goes up (wrap-around guard against the
   portal ID range at 150-152). IDs are never reused within a session.
2. **Builds a `Notification`**, setting these in order:
   - the sender's bus name (158);
   - summary and body: the body is trimmed and sanitised, and the raw text is kept too (159-160,
     `lnm/notification.cpp:665-669`);
   - `app_name` (161);
   - the actions (163; see 2.3);
   - the app's `expire_timeout`, stored as given (165);
   - `wasAddedDuringInhibition = <the server's current inhibited flag>` (166).
3. **Hints** are parsed next and can override the app name (169; section 2).
4. **`app_icon`** (171-179). If an image hint was decoded, `app_icon` becomes the *application* icon. Otherwise it
   becomes the *notification* icon, which can be a path, a `file://` URL or a theme icon name.
5. **Identity fallbacks** (181-218). Only when the desktop entry or the app name is still empty, it asks the bus for
   the sender's PID (a blocking `GetConnectionUnixProcessID`), then:
   - reads `/proc/<pid>/root/.flatpak-info` or `BAMF_DESKTOP_FILE_HINT` for a desktop entry
     (`lnm/utils.cpp:69-107`);
   - takes the app name from that desktop entry's service;
   - as the last resort, takes the process name.
6. **Duplicate refusal** (220-231). The new notification is compared **only with the last accepted one**
   (`m_lastNotification`, `lnm/server_p.h:129`). It is refused if all of these are equal: app name, summary, body,
   desktop entry, event ID, action names, icon and URLs, **and** it was created less than 1000 ms later.
   - A refusal is a D-Bus **error reply** `org.freedesktop.Notifications.Error.ExcessNotificationGeneration`, not a
     silent 0.
   - It runs **before** the replace/add branch, so a replacement identical to the last notification within 1 s is
     refused too.
7. **Remember it as the last one** (233), then emit the Qt signal `notificationReplaced(replaces_id, n)` or
   `notificationAdded(n)` (235-240). A replace also stamps `updated = now` (236, `lnm/notification.cpp:635-638`).
8. **Watchers** (242-261). For each bus name that called `RegisterWatcher`, a fire-and-forget method call
   `org.kde.NotificationWatcher.Notify` to `/NotificationWatcher` carries the ID, the resolved app name, the
   replaces ID, the application icon, the summary, the **raw** body, the actions, the hints and the timeout.
9. Return the ID.

The server itself **runs no timer**. Timers live in the model (section 3.2) and in the popups (section 4.3).

### 1.3 `CloseNotification(id)` (`lnm/server_p.cpp:266-278`)
- It forwards the close to every watcher, then calls `Server::closeNotification(id, Revoked)`, which:
  - emits the Qt `notificationRemoved` signal;
  - **always** emits the D-Bus `NotificationClosed(id, 3)`, even for an unknown ID (`lnm/server.cpp:67-71`)
    *(verified)*. The spec says an unknown ID should get an error; KDE sends the signal and no error.

### 1.4 Signals and the three reasons
- The reason enum: Expired = 1, DismissedByUser = 2, Revoked = 3 (`lnm/server.h:69-73`).
- `NotificationClosed`, `ActionInvoked` and `ActivationToken` are ordinary **broadcast** signals
  (`lnm/server_p.h:67-74`).
- `NotificationReplied` is sent as a **targeted** signal to the sender's bus name only (`lnm/server_p.cpp:359-368`).
- Who sends which reason is in section 4.6.

### 1.5 Invoking actions and replying (`lnm/server.cpp:73-104`)
- `Server::invokeAction` does this:
  1. On Wayland, it first asks the compositor for an xdg-activation token for the app's desktop entry. This is
     asynchronous (`KWaylandExtras::xdgActivationToken`).
  2. It then emits **`ActivationToken(id, token)` first, then `ActionInvoked(id, key)`**.
  3. If the caller asked for "close", it then calls the **`CloseNotification` method body** (78-98). That method
     is a plain member, not a signal (`lnm/server_p.h:52`), so the app receives **`NotificationClosed(id, 3)`**
     (Revoked), not 2.
  - On X11 it sends a startup ID instead of a token (88-98).
- `Server::reply` sends the targeted `NotificationReplied(id, text)` and, with "close", the same
  `CloseNotification` → reason 3 (`lnm/server_p.cpp:359-373`). A reply sends **no** `ActionInvoked`.
- `org.kde.NotificationManager.InvokeAction(id, key)` (the call watchers make) only emits `ActionInvoked`: no token
  and no close (`lnm/server_p.cpp:552-555`).

### 1.6 Capabilities and server information (`lnm/server_p.cpp:280-305`)
- Capabilities:
  - `body`, `body-hyperlinks`, `body-markup`, `body-images`
  - `icon-static`, `actions`, `persistence`
  - `inline-reply`, `sound`
  - `x-kde-urls`, `x-kde-origin-name`, `x-kde-display-appname`
  - `inhibitions`
- Server information: ("Plasma", "KDE", version, spec **"1.2"**).
- **F1 is confirmed** from the interface XMLs (`lnm/dbus/org.freedesktop.Notifications.xml:4-59`,
  `lnm/dbus/org.kde.notificationmanager.xml:4-6`). There is no `ListInhibitors`; it is commented out at `:63`.

### 1.7 Inhibitions (the app-side "do not disturb" request)
- `Inhibit(desktop_entry, reason, hints)` (`lnm/server_p.cpp:375-424`):
  - resolves a display name from the desktop entry, or from the sender's process name when the entry is empty;
  - refuses with InvalidArgs if it still has no name;
  - watches the sender's bus name and returns a cookie that only counts up.
- `UnInhibit(cookie)` (484-503) removes one inhibition. When the sender drops off the bus, all its cookies are
  released (450-464).
- The `Inhibited` property is **not** "an app is inhibiting". It mirrors the overall do-not-disturb flag that the
  applet writes into `Server.inhibited` (`app/global/Globals.qml:38`), and changes are announced with
  `PropertiesChanged` (`lnm/server_p.cpp:466-482, 510-521`).

### 1.8 Watchers (`lnm/server_p.cpp:542-550`, `lnm/watchednotificationsmodel.cpp`)
- `RegisterWatcher` adds the caller's bus name, and it is removed automatically when that name leaves the bus
  (`lnm/server_p.cpp:41-45`).
- The client side (`WatchedNotificationsModel`):
  - exports `/NotificationWatcher` (`lnm/watchednotificationsmodel.cpp:58`) and learns about closes from the
    broadcast `NotificationClosed` (54-57, 114-117);
  - invokes actions through `InvokeAction` (142-152);
  - **cannot reply** (154-160 is a TODO).
- Nothing in the desktop applet uses watchers. Who does (Plasma Mobile or others) is outside these files
  *(unverified)*.

---

## 2. The `Notification` object (lnm/notification.cpp, lnm/notification_p.h)

### 2.1 Defaults (`lnm/notification_p.h:47-107`)
- urgency Normal, timeout -1
- not read, not expired, not dismissed, not resident, not transient
- `wasAddedDuringInhibition` false

### 2.2 Hints parsed (`processFdoHints`, `lnm/notification.cpp:387-484`)

| Hint | Field / effect | Lines |
|---|---|---|
| `x-kde-appname` | `notifyRcName` (which `.notifyrc` the app's events live in) | 391 |
| `desktop-entry` | resolved through KService: exact name, then lower-case, then a renamed Flatpak (`X-Flatpak-RenamedFrom`), then a Snap instance name (299-345). The service gives the canonical entry, the app name, the app icon and "configurable" (not `NoDisplay`). The notifyrc's `[Global] IconName` can override the icon. The service name replaces `app_name` only when the event is the default component (`plasma_workspace`) or `app_name` is empty | 393, 347-385 |
| `x-kde-display-appname` | overrides the app name (KDE Connect: the phone app's name) | 397-400 |
| `x-kde-origin-name` | `originName`, shown after the app name as "App · Origin" (`app/components/HeadingButtons.qml:27`) | 402 |
| `x-kde-eventId` | `eventId` (used by Configure) | 404 |
| `urgency` (byte 0/1/2) | Low / Normal / Critical. **Critical forces timeout = 0** (556-567) | 407-421 |
| `resident`, `transient` | bools | 423-424 |
| `x-kde-user-action-feedback` | marks it read, and lets it past the urgency and DND filters (section 3.3) | 426-430 |
| `x-kde-urls` | list of URLs (file chips / thumbnails) | 432 |
| `x-kde-reply-placeholder-text`, `-submit-button-text`, `-submit-button-icon-name` | reply field texts | 434-436 |
| `category` | stored, only shown through a role | 438 |
| `image-data` > `image_data` > `icon_data` | decoded raw image. It is refused if either side is 2048 or more, and only 8-bit RGB/RGBA is accepted (161-232). It is then scaled down to at most **256 x 256** (234-244, 294-297) and kept in a shared cache keyed by ID, not in the hints | 443-465, 480-483 |
| `image-path` > `image_path` | absolute path or `file://` URL loaded as an image; **remote URLs refused**; anything else becomes a theme icon name (257-286) | 467-476 |
| `sound-file`, `sound-name`, `suppress-sound` | not parsed here; read later by the popup (section 4.8) | `lnm/notifications.cpp:1044-1103` |

- All hints are also kept as raw `hints`, minus the image data (478-483).
- **`x-kde-skipGrouping`** is sent by KNotification (`kn/notifybypopup.cpp:277`), but **nothing in 6.8.3 reads it**
  *(verified by grep)*.

### 2.3 Actions (`setActions`, `lnm/notification.cpp:770-812`)
- The flat list is read in pairs. An odd-length list is rejected and leaves no actions at all (772-775).
- The first `default` becomes the default action; it is not a button.
- The first `settings` becomes the Configure action; it is not a button.
- The first `inline-reply` becomes the reply action.
- Everything else, in order, becomes the button list.
- The default action's label is exposed only for KDE apps (those with a non-default notifyrc). For other apps the UI
  picks its own label (759-768).

### 2.4 Computed
- **configurable** = has a `settings` action, OR the notifyrc has `Event/*` groups, OR the desktop entry is a
  visible service (844-847, 361-376).
- **dismissable** (the "minimise" button) = resident **and** timeout 0 (`lnm/abstractnotificationsmodel.cpp:452-453`).
- **closable** is always true for notifications (`lnm/abstractnotificationsmodel.cpp:415-416`).

### 2.5 Body sanitising (`lnm/notification.cpp:62-159`), described rather than copied
- Newlines become line breaks, runs of whitespace collapse to one, and repeated breaks collapse to one.
- Stray `&`, `<` and `>` are escaped.
- The result is parsed as XML and **only these tags are kept**: b, i, u, a (href only), img (src only when it is a
  local, non-empty file under 40 MB; alt kept), br, table, tr, td.
- `&apos;` becomes a plain apostrophe.

---

## 3. The models

### 3.1 The proxy stack (`lnm/notifications.cpp:168-284`)
- The source models are joined into one table: notifications, portal notifications and jobs (only when `showJobs`).
- That table then passes through, in order:
  1. a **filter** (urgency, black/white lists, expired, dismissed, DND);
  2. a **sort**;
  3. *only when grouping is on*: a grouping model (a tree per app), a collapsing model (at most N children per group)
     and a flattener back into a list;
  4. a **row limit**.
- This layering is Qt plumbing. What matters for us is the result each instance produces (3.4).

### 3.2 The store: `AbstractNotificationsModel` / `NotificationsModel`
- **Memory only, 1000 entries.** When the 1000th arrives, the **oldest 500 are dropped at once**, with no close
  signal to the apps (`lnm/abstractnotificationsmodel.cpp:32, 99-115`).
- **Add** (117-133):
  - arms the safety timer;
  - for notifications **with actions** (default, reply or buttons), **watches the sender's bus name**;
  - appends a row.
- **Sender gone** (60-90). When that bus name disappears, every notification from it **loses all its actions**
  (default, buttons, reply, settings), because nobody is listening any more.
- **Replace** (136-164):
  - An unknown ID is treated as a new notification with that ID (140-145).
  - Otherwise the row is overwritten in place, carrying over `created`, `expired`, `dismissed` and `read`. So
    **replacing an already expired notification updates it silently in the history and does not bring the popup
    back** (156; the popup model hides expired rows).
  - `wasAddedDuringInhibition` is re-read from the current DND state (159).
  - The safety timer is re-armed (147).
- **Removed** (166-212):
  - Reason 1 (Expired): the row **stays** and is marked expired, its actions are stripped, and it remains in the
    history.
  - Reasons 2 and 3: the row is queued for removal and taken out in one batch **50 ms later** (40-55, 201-211).
    The comment says this is to survive apps that close many at once. **A closed notification is gone from the
    history too.**
- **The safety timer** (`setupNotificationTimeout`, 214-238). For timeout 0 there is no timer. Otherwise a
  single-shot timer of **60 s + (the app's timeout, or 120 s when it was -1)** calls `expire(id)`, which sends
  `NotificationClosed(id, 1)` (`lnm/notificationsmodel.cpp:50-55`).
  - This is **not** the popup timer. It is a fallback for notifications nobody is showing: DND, popup blacklist,
    over the popup limit, or no applet at all.
  - The popup switches it off (`stopTimeout`) when it takes over, and back on (`startTimeout`, which does nothing
    if the row is expired or the timeout is 0) when the popup goes away (`lnm/abstractnotificationsmodel.cpp:516-535`;
    `app/global/Globals.qml:717, 729`).
  - A replace re-arms it (147) even while a popup is showing *(quirk)*. The popup does not switch it off again, so
    a long-lived, often-updated popup could in theory be hard-expired by the safety timer.
- **`expire(id)`** = close with reason 1. **`close(id)`** = close with reason 2 (`lnm/notificationsmodel.cpp:50-62`).
- **`setData`** may change only: read, expired (locally, **without** any D-Bus signal), wasAddedDuringInhibition and
  dismissed (`lnm/abstractnotificationsmodel.cpp:459-500`).
  - So "expired" has two meanings in KDE:
    - **hard**: reason 1 is sent to the app;
    - **soft**: only the flag is set, the app is not told, and the actions stay live.
- **`clear(ClearExpired)`** = `close()` (reason 2) on every row that is expired or was added during DND (537-552).
  An already hard-expired row therefore gets a **second** `NotificationClosed`, this time with reason 2.
- **`configure(id)`** (`lnm/notificationsmodel.cpp:112-136`). If the notification has a `settings` action, it
  invokes it with **no close**. Otherwise it launches `systemsettings kcm_notifications --args "--desktop-entry …
  --notifyrc … --event-id …"`, passing an activation token on Wayland (`lnm/abstractnotificationsmodel.cpp:579-609`).
- **Losing the D-Bus name** runs the reason-1 removal path locally on every notification: each is marked expired
  and its actions are stripped, but no D-Bus signal is sent (`lnm/notificationsmodel.cpp:38-46`).

### 3.3 Filter rules (`lnm/notificationfilterproxymodel.cpp:154-231`), in this order
1. An expired row is hidden unless `showExpired` is set; a dismissed row is hidden unless `showDismissed` is set.
2. A row with no desktop entry and not configurable is filed under the fake entry **`@other`** (170-178).
3. **Blacklists win** over whitelists: a desktop entry or a notifyrc name on a blacklist is hidden. The check is
   skipped **per row** when `ignoreBlacklistDuringInhibition` is set **and the row was added during DND** (180).
   That is the row's own flag, not "DND is on now".
4. A **whitelist** match → shown (whitelists are used only for "show popups in DND").
5. `x-kde-user-action-feedback` → shown.
6. An urgency not in `urgencies` → hidden. This check is skipped for the same rows as in step 3.
7. With `showAddedDuringInhibition` off, rows added during DND whose urgency is not allowed are hidden.

The filter's defaults (`lnm/notificationfilterproxymodel_p.h:66-70`): all urgencies, showExpired and showDismissed
false, **showAddedDuringInhibition true, ignoreBlacklistDuringInhibition true**. The popup instance sets neither of
the last two to false except `showAddedDuringInhibition`. So *(quirk)* a row that arrived during DND also bypasses
the **popup** blacklist, and step 7 is what still keeps it from popping up.

### 3.4 Popup instance vs history instance

| Property | Popup (`app/global/Globals.qml:429-463`) | History (`app/main.qml:174-200`) |
|---|---|---|
| showExpired / showDismissed | false / false | true / true |
| showAddedDuringInhibition | false | default = true |
| showJobs | `[Jobs] InNotifications` | same |
| blacklists | the **popup** lists (apps / services with `ShowPopups=false`) | the **history** lists (`ShowInHistory=false`) |
| whitelists | while DND: apps / services with `ShowPopupsInDndMode=true` | none |
| ignoreBlacklistDuringInhibition | default = true (quirk, see 3.3) | **true**, set explicitly: rows that arrived during DND appear even from history-blacklisted apps |
| urgencies | Critical (unless DND and `CriticalInDndMode=false`); Normal when not DND; Low when not DND and `LowPriorityPopups` | Critical + Normal; Low when `LowPriorityHistory` |
| sort | by type and urgency, **ascending** | by date |
| groupMode | **GroupDisabled** | GroupApplicationsFlat, groupLimit **2**, expandUnread |
| limit | ceil(available screen height / (4 grid units)) | none |

- **Sort order of the popups** (`lnm/notificationsortproxymodel.cpp:19, 52-105`):
  1. critical first;
  2. then jobs;
  3. then normal;
  4. then low.
  - Within each class, **oldest first** (by `created`, which a replace keeps). Row 0 is the one nearest the panel
    (4.2).
- **History grouping.** A group is one app name + desktop entry + origin name
  (`lnm/notificationgroupingproxymodel.cpp:23-35`). A collapsed group shows its **newest 2**, plus every unread one
  newer than "last read", plus running jobs (`lnm/notificationgroupcollapsingproxymodel.cpp:188-224`).
- **Counts** are computed after the filter and before the limit (`lnm/notifications.cpp:286-364`):
  - "active" = not expired and not added during DND;
  - "expired" = the rest;
  - "unread" = not active, not read, and newer than "last read".
  - *(quirk)*: line 310 tests the running `active` counter instead of the row's own state, so unread rows are only
    counted until the first active row has been seen.

---

## 4. The popups (`app/global/Globals.qml`, `app/NotificationPopup.qml`, `app/delegates/DelegatePopup.qml`)

### 4.1 Creation
- A QML **Instantiator** over the popup model creates **one window per row** (`app/global/Globals.qml:482-733`).
  There is no cycling and no merging: every row the model lets through gets its own popup.
- When a popup is created (687-718):
  - During DND, it clears its own `wasAddedDuringInhibition` so it is not counted again in the DND summary.
  - It registers a desktop entry without a notifyrc as a "Seen" app, so it shows up in System Settings. That is the
    `Seen=true` lines in your plasmanotifyrc.
  - If there is no default action, it looks for an open window of that app in the task model to use as a
    fallback default action. *(quirk/unverified)*: it then sets `hasDefaultAction` through the model, but the
    model's `setData` does not accept that role (`lnm/abstractnotificationsmodel.cpp:468-493`), so whether the click
    target really turns on is doubtful.
  - It switches the model's safety timer off (717).
- When the object is added (720-724), it repositions all popups, shows the new one and **plays its sound hint**.
  *(quirk)*: it sets `visible = true` **after** repositioning, which can undo the 80 % cut (4.2) for that new popup
  until the next reposition.
- When it is removed (725-732), it switches the safety timer back on and repositions after 250 ms.

### 4.2 Placement and how many
- Where:
  - `PopupPosition` (default `CloseToWidget`) picks the corner. CloseToWidget follows the bell's panel edge, and its
    left/right half (`app/global/Globals.qml:79-125, 339-364`).
  - The area is the bell's screen minus panels; with CloseToWidget in a horizontal panel, it is also clipped to the
    panel's width (`app/global/Globals.qml:127-155`).
- Stacking (`app/global/Globals.qml:366-413`):
  - Popups start **2 grid units** from the edge and are spaced 1 grid unit apart (centred positions use less).
  - Width is 18 grid units (22 when centred) (185-189), and can grow up to 3x for wide content
    (`app/NotificationPopup.qml:24-28`).
  - **Row 0 sits next to the edge and later rows stack away from it.** So at the bottom-right, the oldest (or a
    critical one) is nearest the panel and the newest is on top.
- An open Plasma dialog (for example the history popup) makes the stack **move out of its way** rather than close
  (169-179, 395-407; `app/notificationapplet.cpp:56-69`).
- How many. There are **two different kinds of waiting**:
  - **Over the model limit** (about 15 on a 1080 p screen; my arithmetic, not measured). These rows have **no popup
    object at all**, so they stay on the store's **safety timer** (3.2). If they wait long enough (about 3 min for a
    default timeout), they are **hard-expired** (reason 1) without ever being shown.
  - **Cut by the 80 % rule.** Beyond the first popup, any popup that would go past 80 % of the screen height is made
    invisible (`app/global/Globals.qml:415-425`). These are already instantiated, so the safety timer has been
    switched off (717), and their own timer does not run while invisible (`app/NotificationPopup.qml:159-161`).
    They have **no timer at all** until they become visible, and then they get the full timeout.
  - **There is no "+N" indicator anywhere.** The waiting ones simply appear when room frees up.

### 4.3 The timer (who owns it: the popup)
- The popup's own timer is `app/NotificationPopup.qml:155-184`. Its length is `effectiveTimeout` (41-50):
  - app timeout **-1** → `defaultTimeout` = `PopupTimeout` (5000 ms), **plus 5000 ms when the notification has
    `x-kde-urls`** (`app/global/Globals.qml:538`);
  - for a running job with `PermanentPopups=false`: the same default (540-543);
  - otherwise the app's own milliseconds, **unclamped**;
  - 0 (also forced for critical, 2.2) → no timer.
- The timer **runs only while all of these hold** (158-176):
  - the popup is visible;
  - the pointer is **not** over it;
  - the interval is greater than 0;
  - no drag, menu or file-drag-over is in progress;
  - you are not replying while the popup is focused or the field holds text.
- **This is a stop, not a pause.** A QML Timer that stops and starts again starts from its **full** interval, and
  the progress animation restarts from full as well (186-193). So leaving the pointer on a popup and moving it away
  gives you the whole timeout again *(verified from the code; it relies on QML Timer semantics)*.
- **Update**: when the notification's time changes (a replace stamps `updated`), a running timer restarts from full
  (209-214).
- When the timer fires: a job popup with a dismiss timeout is "minimised" to the history (`dismissed = true`).
  Anything else raises `expired`, handled in 4.6.

### 4.4 The timeout line
- A **2 px bar across the top** of the popup (`app/delegates/DelegatePopup.qml:55-83`).
- Its width is remaining / total, **anchored left**, so it **empties toward the left edge**. It is drawn in the
  theme's highlight colour.
- It is hidden when:
  - the notification is critical: a **4 px vertical bar on the left** in the "neutral" colour is shown instead
    (85-98);
  - `ShowPopupTimeout=false`;
  - animations are off (the animation needs a long-duration unit > 1, `app/NotificationPopup.qml:192`).
- While the pointer is over the popup, the total passed down is 0 (215), so **the bar disappears during hover**.
- There is no seconds readout. The header's "ago" label is empty in a popup for the first minute
  (`app/components/HeadingButtons.qml:68-95`).

### 4.5 What the parts of a popup do
- **Header**: the app name (· origin), the "ago" text, then Configure (if configurable), Minimise (if dismissable
  and `PermanentPopups`) and Close (`app/components/HeadingButtons.qml:144-193`).
- **Click on the popup or the body**, with a default action → the default action (`app/NotificationPopup.qml:132-150,
  219-223`; `app/delegates/DelegatePopup.qml:140-144`). **Middle click** → close. Dragging a file over it for 250 ms
  → the default action (80-119). Swipe-to-dismiss works only in tablet mode (`app/DraggableDelegate.qml:27-28`).
- **Footer**, only one of (`app/components/FooterLoader.qml:27-36`):
  - job controls;
  - URL thumbnails (they include the actions);
  - the action row.
- **Action row** (`app/components/ActionContainer.qml:51-108`): **all** buttons in one row, with no cap of 3. A
  Reply button comes first when there is a reply action. If reply is the only action, the reply field is shown
  directly.
- **Reply field** (`app/components/NotificationReplyField.qml`): uses the placeholder and submit hints; Enter or
  Send replies.
- **Focus**: the window never takes focus except while replying, or after a mouse press until the pointer leaves
  (clipboard copy on Wayland) (`app/NotificationPopup.qml:53, 60-77`; `app/notificationwindow.cpp:15-16, 31-41`).

### 4.6 Popup events → model calls → what the app receives

| User / timer event | Call (`app/global/Globals.qml`) | D-Bus to the app | History afterwards |
|---|---|---|---|
| timeout, **no actions, or `transient`**, not resident | `expire` (681) | `NotificationClosed(id, 1)` | kept, marked expired, actions stripped |
| timeout, **has actions and not transient, or resident** | expired flag set locally (674-679) | **nothing** | kept, actions still live |
| Close button / middle click / swipe | `close` (591; `app/NotificationPopup.qml:130`) | `NotificationClosed(id, 2)` | **removed** |
| default action (not resident) | invoke with close (634-635) | `ActivationToken`, `ActionInvoked(id,"default")`, `NotificationClosed(id, 3)` | removed |
| a button (not resident) | invoke with close (637-640) | `ActivationToken`, `ActionInvoked(id,key)`, `NotificationClosed(id, 3)` | removed |
| reply sent (not resident) | `reply` with close (641-644) | targeted `NotificationReplied(id,text)`, `NotificationClosed(id, 3)` | removed |
| same three while **resident** | no close | the action / reply signal only | stays |
| URL chip opened | opens it locally; the app is not told (645-653) | non-resident: `NotificationClosed(id, 2)`; resident: nothing (soft expire) | removed / kept |
| file action (trash/delete always close) | 654-661 | 2, or nothing | removed / kept |
| Configure | 593 → 3.2 | `ActionInvoked(id,"settings")` with no close, or System Settings opens | unchanged |
| Minimise (resident persistent, or jobs) | `dismissed = true` (592) | nothing | hidden from popups, listed in the history |
| hover | `read = true` (672) | nothing | counts as seen |

- **"Has actions"** here means the popup's `hasSomeActions` (`app/global/Globals.qml:528`): a default action, any
  button, a `settings` label or a reply action. So a notification whose only action is `default` is
  **soft**-expired.
- An expiry by the store's **safety timer** (3.2) is always **hard** (reason 1), whatever actions the notification
  has.
- In the history list the same calls are used. Opening a URL there soft- or hard-expires instead of closing
  (`app/FullRepresentation.qml:538-581`).

### 4.7 Replaced or updated while showing
- The row changes in place, and the window and its position stay (the sort key `created` is kept).
- The texts update, and a running timer restarts from full (4.3).
- If the notification had already expired, the replace does **not** bring a popup back (3.2).

### 4.8 Sound
- **Plasma does play sounds.** When a popup is created it plays `sound-file` / `sound-name` through libcanberra, in
  the `[Sounds] Theme` from kdeglobals, unless `suppress-sound` is set (`lnm/notifications.cpp:1044-1103`;
  `app/global/Globals.qml:723`). This is why it advertises `sound`.
- KNotification apps play their own sound and do not send `sound-name` unless they set the hint themselves
  (`kn/notifybypopup.cpp:64-71`).
- In DND the applet mutes PulseAudio's notification stream and unmutes it afterwards only if it was the one that
  muted it (`app/global/Globals.qml:45-68`).

### 4.9 Do not disturb, fullscreen, critical
- **DND is on** when any of these hold (`app/global/Globals.qml:275-302`):
  - `[DoNotDisturb] Until` is in the future;
  - **any** app holds an `Inhibit`;
  - `WhenFullscreen` (default true) **and the focused window is fullscreen**. This is global, not per monitor
    (`lnm/fullscreentracker.cpp:50-61`);
  - `WhenScreensMirrored` (default true) and the screens are mirrored.
  - `WhenScreenSharing` exists in the kcfg (`lnm/kcfg/donotdisturbsettings.kcfg:17`), but `Globals.qml` does not
    use it *(unverified elsewhere)*.
- **In DND**, popups are limited to:
  - critical ones (if `CriticalInDndMode`, default true);
  - apps with `ShowPopupsInDndMode` (Spectacle and PowerDevil by default);
  - user-action feedback.
- **When DND ends** (`app/global/Globals.qml:33-43`):
  - It writes `Server.inhibited = false` first.
  - It then soft-expires the rows that arrived during DND, so they do not pop up late. It skips rows that are
    already expired, already read, or below the threshold (Low when `LowPriorityHistory`, otherwise Normal)
    (`lnm/notifications.cpp:958-975`).
  - If it soft-expired any, it sends **one** transient summary notification of its own. The summary tells the user
    how many arrived during DND, and its action opens the history (976-1004).
  - *(quirk, inferred)*: with `LowPriorityHistory=false` (the default), a **low** row from DND is not soft-expired.
    It still carries its "added during DND" flag, which bypasses the urgency filter (3.3). So after DND it can pop
    up late, unless the safety timer has already expired it.
- **Above fullscreen windows**: a popup asks for the compositor role "critical notification" when it is critical,
  **or when it is normal and DND-on-fullscreen is switched off** (`app/global/Globals.qml:533`;
  `app/notificationwindow.cpp:48-64`). That this role means "stack above fullscreen windows" is KWin's side
  *(unverified here)*.

### 4.10 When the history (the bell's popup) opens
- The popups **stay** and move out of the way (4.2).
- Every row is marked read (`app/FullRepresentation.qml:51-63`).
- The DND summary notification is closed (`app/main.qml:144-147`).
- On closing the history, "last read" is set to now and the groups collapse (148-150).

### 4.12 The bell's unread count
- The bell shows `unreadNotificationsCount` from the **history** model, capped at 99 (`app/main.qml:27, 153-161`).
- "Unread" counts only rows that are **not active**: expired, or added during DND (`lnm/notifications.cpp:302-320`).
  A notification still up as a popup does not count yet, so **the count rises when the popup expires, not when it
  arrives**. The tooltip subtracts active popups for the same reason (`app/main.qml:79-84`).
- It falls when rows are marked read: on hover over a popup, or when the history opens. It also falls when "last
  read" moves forward as the history closes.

### 4.11 The slide animation
- The window has the plasma-shell role `notification` (`app/notificationwindow.cpp:15`). The slide-in is KWin's
  "Sliding notifications" effect acting on that role, not code in the applet *(unverified: the effect is not in
  these files)*.
- Moving a popup when another leaves is a plain position change (`app/global/Globals.qml:385-409`).

---

## 5. Settings the popup path actually reads (`lnm/settings.cpp`, `lnm/kcfg/*.kcfg`, file `plasmanotifyrc`)

| Key | Default | Read by |
|---|---|---|
| `[Notifications] PopupTimeout` | 5000 (`notificationsettings.kcfg:30`) | the popup timer (4.3) |
| `[Notifications] ShowPopupTimeout` | true (:33) | the timeout bar (4.4) |
| `[Notifications] PopupPosition` | CloseToWidget (:18) | placement (4.2) |
| `[Notifications] LowPriorityPopups` | true (:12) | popup urgencies |
| `[Notifications] LowPriorityHistory` | false (:15); **yours is true** | history urgencies, DND summary |
| `[Notifications] CriticalInDndMode` | true (:9) | popup urgencies in DND |
| `[DoNotDisturb] Until`, `WhenFullscreen`, `WhenScreensMirrored`, `NotificationSoundsMuted` | empty, true, true, false (`donotdisturbsettings.kcfg:9-25`) | DND (4.9) |
| `[Jobs] InNotifications`, `PermanentPopups` | true, true (`jobsettings.kcfg:9-12`) | jobs (6) |
| `[Applications][<desktop entry>]` and `[Services][<notifyrc>]`: `ShowPopups`, `ShowPopupsInDndMode`, `ShowInHistory` | true, false, true (`behaviorsettings.kcfg:11-17`) | the black/white lists (`lnm/settings.cpp:79-88, 491-519`) |

- **The file cascades.** `/etc/xdg/plasmanotifyrc` (shipped by plasma-workspace; source `lnm/plasmanotifyrc`) sets,
  before your own file:
  - `ShowPopupsInDndMode=true` for Spectacle and PowerDevil;
  - `ShowInHistory=false` for vlc, Klipper, DrKonqi, **`@other`**, and the `libnotificationmanager` service (the
    DND summary).
- So **by default, a notification with no desktop entry that is not configurable (a bare `notify-send`) never
  reaches the history.**
- Your `~/.config/plasmanotifyrc` adds Discover with `ShowPopups=false` and `ShowInHistory=false`,
  `LowPriorityHistory=true`, and the "Seen" lines.
- `Settings` watches the file live (`lnm/settings.cpp:291-339`).

---

## 6. Jobs (file copies and similar)

- A job is a **row in the same models** (the jobs model joined in when `showJobs`), not an fdo notification.
- The same popup Instantiator shows it, with a job footer (pause, cancel; on finish, "Open" and "Open Containing
  Folder"; `app/components/JobItem.qml:67-94, 153-160`).
- **Request.** `requestView` creates a job and a per-job D-Bus object `/org/kde/notificationmanager/jobs/JobView_<n>`
  with the V2 and V3 interfaces (`lnm/job_p.cpp:32-38`; `lnm/jobsmodel_p.cpp:211-387`).
  - A job only appears after **500 ms** (so very short jobs never show), or after 50 ms with the `immediate` hint
    (315-322).
  - The `transient` hint is honoured (324-326).
  - Calling `kuiserver`'s `registerService` returns an error; it is defunct (173-178).
- **Running.** The timeout is 0, so the popup stays, and it is not closable, only minimisable
  (`lnm/jobsmodel.cpp:126-140`). With `PermanentPopups=false` it minimises itself after the default timeout
  (`app/global/Globals.qml:540-543`).
- **Finished** (`lnm/job_p.cpp:298-318, 436-451`). The **same row** changes state and its "updated" stamp, and it is
  un-minimised, so the popup comes back or its timer restarts.
  - On success it becomes timeout -1 (normal timeout, then soft expiry into the history).
  - On error it stays timeout 0 (persistent).
  - **A cancelled job, or a transient job that succeeded, is removed silently.**
- **Cancel.** It asks the app, and force-finishes the job as cancelled after 2 s if the app does not answer
  (267-287).
- **App gone.** Every unfinished job of that app is marked failed ("owner died"), with an error text saying the app
  closed unexpectedly (`lnm/jobsmodel_p.cpp:476-491`).
- **Side effect.** It broadcasts the overall progress per app as a Unity `LauncherEntry` signal for task managers
  (424-462).
- Jobs are always "read" (`lnm/jobsmodel.cpp:146-147`).

---

## 7. KNotification (the client most KDE apps use), only what changes the server's job (`kn/notifybypopup.cpp`)

- **It asks for capabilities once per app process and caches them for the process's whole life**
  (`m_dbusServiceCapCacheDirty`: 30, 51-56, 344-360). Nothing in this file resets the cache. I read only the
  `.cpp`, not the header or the rest of KNotification *(unverified beyond this file)*.
  - So an app started while plasmashell owned the name keeps believing Plasma's capabilities after we take over,
    and the other way round.
- It sends actions only if `actions` is advertised (232-263), and reply only if `inline-reply` is advertised or the
  app chose the "regular action" fallback (243-247).
- It **strips rich text from the body unless `body-markup` is advertised** (220-222).
- **Timeout**: `Persistent` → 0, otherwise **always -1**. KNotification never sends its own milliseconds (322-324).
- **Urgency**: default → no hint; low → 0; normal and high → 1; critical → 2 (290-310).
- **Hints**: `x-kde-appname`, `x-kde-eventId`, `x-kde-skipGrouping`, `desktop-entry`, its own hints, and `image_data`
  from a pixmap (265-320).
- **On `NotificationClosed`**: only reason **2** makes it fully close the KNotification (and stop its sound); other
  reasons only mark the popup finished (135-155).
- **`ActionInvoked` with key `inline-reply`**: treated as "reply requested, no text" (125-127).
- **`ActivationToken`**: forwarded to the app (103-114). It must arrive **before** `ActionInvoked`, which is the
  order the server uses.
- **Updates** (`KNotification::update`) send `Notify` with the old ID as `replaces_id`. If the notification is
  already closed, no update is sent (74-77, 196-205).

---

## 8. What our server and popups need, and what we can skip

### 8.1 Essential, because KDE does it and apps depend on it
1. The fdo interface as in 1.6, with our name in `GetServerInformation`. Advertise the same capability set as Plasma
   (8.2 says why): body, body-hyperlinks, body-markup, body-images, icon-static, actions, persistence, inline-reply,
   sound, x-kde-urls, x-kde-origin-name, x-kde-display-appname, inhibitions.
2. **IDs**: a counter that only goes up from 1. A `replaces_id` is taken verbatim; an unknown one becomes a new
   notification with that ID.
3. **Duplicate refusal**: against the **last accepted** notification only, on the 8 fields, under 1000 ms, answered
   with the `ExcessNotificationGeneration` D-Bus error, and applied to replacements too.
4. **Hint parsing** as in 2.2, the actions split as in 2.3, body sanitising to the same tag set (2.5), image limits
   (refuse 2048 or more, scale to 256, local files only), and **critical forces timeout 0**.
5. **Identity**: the desktop entry through the same lookup chain, `x-kde-display-appname` overriding, then PID
   fallbacks (Flatpak info, BAMF, process name). The app icon comes from the desktop entry, or from `app_icon` when
   an image is present.
6. **Two timers, two owners**:
   - the **card** owns the visible timeout (4.3);
   - the **store** keeps a **safety timer** of 60 s + (timeout or 120 s), armed for every notification no card is
     showing, which hard-expires it with reason 1.
   - Hand over exactly as KDE does: stop it when a card takes the notification, re-arm it when the card goes without
     an outcome.
7. **Timeout length**: -1 → `PopupTimeout` (+5 s when `x-kde-urls`); >0 → as sent; 0 or critical → none.
   **Hover = stop and restart from full**, not a pause. An update restarts it from full.
8. **Timeout outcome** of the card's timer:
   - **soft-expire** (no D-Bus, keep live actions) when resident, or when it has any action (default, button,
     settings or reply) and is not transient;
   - otherwise **hard-expire** (reason 1, strip actions).
   - A safety-timer expiry is always hard.
9. **Close reasons**:
   - X / middle click → **2**, and remove it from history;
   - action, default action or reply on a non-resident notification → `ActivationToken` → `ActionInvoked` (or the
     targeted `NotificationReplied`) → **3**, removed;
   - app `CloseNotification` → **3**, removed (and send the signal even for an unknown ID).
10. **The activation token**: obtain an xdg-activation token for the app's desktop entry **before** emitting
    `ActionInvoked`.
11. **Watch the sender's bus name** for notifications with actions, and **strip their actions when it leaves**.
12. **A replace keeps** created / expired / dismissed / read. A replace of an expired one does **not** re-show a
    card.
13. **One card per notification**, ordered critical → job → normal → low, oldest nearest the slot. The newest wait
    when space runs out. KDE has two kinds of waiting (4.2):
    - past the model limit: on the safety timer, so they can be hard-expired unseen;
    - past the 80 % cut: no timer at all until shown.
    For our max-3 queue we must **choose one**. Recommended: the second (no timer until shown, then the full
    timeout), with the safety timer as the backstop for very long waits. That combination is our choice, not KDE's
    exact behaviour.
14. **Filters** from plasmanotifyrc **including `/etc/xdg`** (the KConfig cascade), the `@other` rule, popup and
    history black lists, DND whitelists, low-priority switches and `CriticalInDndMode`.
15. **DND** = Until, OR any `Inhibit`, OR focused fullscreen (when `WhenFullscreen`), OR mirrored screens (when
    `WhenScreensMirrored`). Tag each notification with "added during DND". At the end of DND, soft-expire the tagged
    rows that are unread, not expired and at or above the history threshold, and send one summary if there were
    any. Do **not** copy the low-urgency late-popup quirk (4.9).
16. **`Inhibit` / `UnInhibit`**, with cookies and sender watching, plus the `Inhibited` property.
17. **Sound**: play `sound-name` / `sound-file` when a card is created, unless `suppress-sound`. KDE also calls this
    for cards shown during DND (critical ones, whitelisted apps); they are silent only because the applet mutes the
    notification stream (4.8). We can simply skip the sound when DND is on.
18. **Configure**: invoke the `settings` action, else `systemsettings kcm_notifications --args …` with a token.
19. **Memory cap**: 1000, dropping the oldest 500 at once with no close signal (our on-disk history is our own
    addition; see 8.3).

### 8.2 Things KDE has that we can skip
- **All the proxy-model layering** (concatenate, filter, sort, group, collapse, flatten, limit), `mapFromModel`, and
  the two `Notifications` instances. We need one store plus two pure selection functions: "which rows get cards"
  and "which rows are history".
- **History grouping machinery**: replace it with a plain group-by (app name + desktop entry + origin).
- **Serving watchers** (`RegisterWatcher` and the watcher calls): only needed if something on this machine registers
  as a watcher. Nothing in the desktop applet does *(unverified: check with `busctl --user` monitoring before
  building it)*. We still need the **client** side for S2 shadow mode.
- **System-bus broadcast notifications** (off by default).
- **The 50 ms batched removal**: a Qt-model performance workaround. Remove at once.
- **The default-action fallback through the task model**: doubtful even in KDE (4.1 quirk). Skip unless it proves
  useful.
- **Registering "Seen" apps** in plasmanotifyrc: only needed for System Settings' app list. We are read-only on
  that file (N7 aside), so skip it.
- **Mobile, tablet swipe, file-drag-to-activate, the 3x width growth and thumbnails**: not needed for a fixed
  300 x 130 card.
- **The Unity LauncherEntry broadcast for jobs**: only if our task bar wants per-app job progress.
- **`x-kde-skipGrouping`**: KDE ignores it too.

### 8.3 Corrections to `docs/plan-notifications.md`
1. **§4, timer owner.** The card's timer is right, but add the store's **safety timer** (60 s + timeout, or 3 min
   for -1) for notifications without a card (DND, blacklisted, waiting), and the stop/start hand-over (8.1 #6).
2. **§4, "Pauses while the pointer is over the card".** KDE **stops** the timer and starts it again **from full**
   when the pointer leaves, and **hides** the bar during hover. Also drop "restarts at full after a click or reply
   input": KDE only holds the timer while the reply field is focused or holds text, and restarts it on an
   **update** (replace).
3. **§4, total.** Add **+5 s when `x-kde-urls`** is present. App timeouts are not clamped.
   - §3 / §4 critical "line stays full": KDE **hides the line** for critical and shows a vertical neutral-coloured
     bar instead. M9's amber left rim is, by chance, the KDE equivalent.
   - M5: KDE's line empties **toward the left**.
   - M6: KDE shows **no** seconds readout.
4. **§3 and §8.1, close reasons.**
   - X = 2 is right, but in KDE **a closed notification also leaves the history** (§7 must not keep it).
   - An action, default action or reply sends **reason 3**, preceded by `ActivationToken` → `ActionInvoked` (or a
     targeted `NotificationReplied`); not 2.
   - A timeout sends 1 **only** when there are no actions (or it is transient); with actions **nothing** is sent and
     the actions stay live in history.
5. **M4 "slides out and is gone (history keeps it)".** True for timeouts. Clicks and actions remove it from
   history too (see 4).
6. **§6 stack order.** KDE puts the **oldest** (and any critical) **nearest the panel** and the newest farthest.
   The plan has newest at the bottom. Either follow KDE, or keep M3 as a deliberate deviation.
7. **§6 "+N" in the top card.** KDE has no overflow indicator. The waiting notifications just appear when room
   frees (limit ≈ screen height / 4 grid units, then an 80 % screen-fill cut). Max 3 is our own choice. The "+N"
   readout is an addition, not KDE behaviour (owner's call).
8. **§6 "Bursts … may later merge into one card".** KDE never merges or groups popups (GroupDisabled). Drop it, as
   the owner's "no redundant logic" note asks.
9. **§3 "Up to 3 actions, a 4th+ in a right-click menu".** KDE shows **all** buttons in one row (Reply first). The
   card only has 3 button slots, so the cap is a layout decision; say so, and note KDE has no overflow menu.
   `settings` → the Configure button, and `default` → a click on the card (as the plan has).
10. **§7 history filters.**
    - Remove "not `transient`". In 6.8.3 transient only changes the timeout outcome (hard-expire); transient
      notifications **are** kept in history.
    - Add the **`@other` rule**: non-configurable notifications without a desktop entry are not in history by
      default, through `/etc/xdg/plasmanotifyrc`.
    - Low urgency in history only with `LowPriorityHistory` (as planned).
    - Rows that **arrived during DND** bypass the history blacklist and the urgency filter (per row, not "while DND
      is on").
11. **§7 history panel "latest 3, +N more".** KDE shows the newest **2** per group, plus unread ones, plus running
    jobs.
12. **§7 / §5 DND and fullscreen.** KDE's fullscreen rule is **global** ("focused window is fullscreen", when
    `WhenFullscreen`), and it is a DND trigger. The plan's per-monitor "fullscreen mpv" rule is a deviation. Also:
    - add mirrored screens;
    - add the **end-of-DND summary**, and the soft-expiry of the unread DND-era rows at or above the history
      threshold;
    - whitelist apps with `ShowPopupsInDndMode`;
    - add `x-kde-user-action-feedback`.
13. **§8.1 F2.** Confirmed (`lnm/server_p.cpp:92-109`, `shell/main.cpp:187-188`, single `init`). Add that a
    non-master instance **allows replacement**, so B0 (`plasmawindowed`) would be replaced by a later plasmashell.
    Whether a queued request applies is still for T0.
14. **§8.1 F3.** Confirmed by the service file.
15. **§8.1 F5/F6.** Add these hints:
    - `x-kde-user-action-feedback`;
    - `image_path`;
    - `x-kde-reply-submit-button-icon-name`;
    - `sound-name` / `sound-file` / `suppress-sound`.
    `x-kde-skipGrouping` is ignored by KDE. **R1 and "capabilities grow with the steps" need care**: KNotification
    caches the capability list for the app's whole life, so an app started under a smaller list keeps it until it
    restarts, and without `body-markup` it strips formatting. Recommend advertising the final list from the first
    live takeover, and growing capabilities only in private-bus tests.
16. **§8.1 F9.** Read the KConfig **cascade** (`/etc/xdg/plasmanotifyrc`, then `~/.config`) and the kcfg defaults,
    not just the user file.
17. **§8.1 F10/F11.**
    - JobView **V2 and V3** only (V1 is a TODO in KDE);
    - kuiserver's `registerService` is defunct;
    - jobs appear after 500 ms (50 ms with `immediate`);
    - finished = the same card changing state, not a new notification;
    - a cancelled or transient-success job is removed silently.
18. **§8.2 `model.rs` "1-s duplicate refusal".** Specify "against the last accepted only, D-Bus error, replacements
    included".
19. **§8.2 `GetServerInformation`.** Plasma reports spec "1.2"; "1.3" is fine, but nothing in KDE depends on it.
20. **N12 (sounds).** KDE's server **does** play `sound-name` / `sound-file` (canberra) when a popup is created, and
    advertises `sound`. "Not handled now" is a deviation; if we advertise `sound` we should play them.
21. **§9 S2 "bell count rises with notify-send".** A bare `notify-send` is `@other`, so it is not in KDE's history
    by default. Use `notify-send -h string:desktop-entry:<a real app>` for that check. Note also that a KDE
    soft-expiry sends no `NotificationClosed`, so shadow mode cannot see it.
22. **§7 "Plasma keeps no history on disk … 1000 entries".** Correct. The cap drops the oldest **500** at once.
23. **§7 bell count.** KDE's unread count excludes notifications still showing as popups. It rises when a popup
    expires (or for anything that arrived during DND), not on arrival. It falls on hover, when the history opens,
    and when "last read" moves on as it closes. It is capped at 99 (4.12). S2's "bell count rises with
    `notify-send`" therefore rises only after the popup times out, and only for a non-`@other` sender (item 21).
24. **§6 waiting cards.** Pick one of KDE's two waiting behaviours (8.1 #13) and write it down. The plan says
    nothing about timers for queued notifications.

### 8.4 Still unverified
- Whether plasmashell's name request fails at once or queues behind ours (Qt flag semantics; T0).
- Who registers as a watcher on this machine.
- Whether the task-model default-action fallback works (4.1 quirk).
- KWin's slide effect parameters (not in these files).
- How `WhenScreenSharing` is consumed.
- The portal backend's registration (`portal_p.cpp` not read; F12 stays as written).
