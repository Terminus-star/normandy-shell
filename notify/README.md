# normandy-notify

The notification server of normandy-shell (plan: `docs/plan-notifications.md`; KDE's behaviour it follows:
`docs/research-kde-notifications.md`). Every part below is meant to be usable on its own by other tools.

```
normandy-notify [--backend plasma|rust] [--bus-name NAME] [--takeover] [--shadow] [--headless] [--events]
```

**Two backends** (owner, 2026-11-30: the shell's route is Plasma's own notification engine). `--backend plasma` is the DEFAULT
(`NORMANDY_NOTIFY_BACKEND=rust` or `--backend rust` selects the other): this process is only the frontend (cards, history
panel, the bell's interface) of `normandy-menu --notify-engine` (libnotificationmanager, `menu/src/notify_engine.cpp`) over
`io.github.terminus_star.NormandyNotifications`; see "The Plasma route" below. `--backend rust` is the all-Rust server the rest of this file
describes; `--bus-name`, `--takeover` and `--shadow` belong to it and are refused without it.

| Mode (`--backend rust`) | What it does |
|---|---|
| (default) | Owns `--bus-name` (default `io.github.terminus_star.NormandyNotify.Test`) and serves the freedesktop interface there, **and shows the popup cards** (step S3) and **the history panel** (step S4, below) on the Wayland display in `WAYLAND_DISPLAY`. If GTK cannot start there, it serves without them. |
| `--takeover` | Allows `--bus-name org.freedesktop.Notifications` (private buses only until step S8). Since S6 it also takes KDE's job names `org.kde.JobViewServer` and `org.kde.kuiserver` (same flags; without `--takeover` they are refused, also as `--bus-name`; never with `--shadow`). Since S8 it first takes the guard name `io.github.terminus_star.NormandyNotifyService` (do-not-queue, no replacement) and exits with a clear message if that is taken, so a second copy never reaches the fdo names. Losing any of its names stops it. |
| `--shadow` | Step S2: plasmashell stays the server. We call its `org.kde.NotificationManager.RegisterWatcher`, receive every notification it accepts on our `/NotificationWatcher`, follow its `NotificationClosed` / `ActionInvoked`, and keep our own store, history file and counts under `[Service] Name` (default `io.github.terminus_star.NormandyNotify`). Nothing is sent on `/org/freedesktop/Notifications`. No cards (plasmashell shows the popups), but the history panel runs (without action buttons) unless `--headless`, so the bell opens it. Refused together with `--takeover` or the fdo name. |
| `--headless` | No cards. One stdout line per event (`ADD id`, `REPLACE id`, `CLOSE id reason`, `ACTION id key`, `REPLY id`), never message text. |
| `--events` | With the cards: the same event lines, plus the cards' `CARD ...` lines (below). For tests and demos. |

SIGTERM / SIGINT: unregister the watcher (shadow mode), write the history file, exit 0. When the bus goes away or
the name is lost the same happens, with exit code 1 (since S4; before, a bus that died first made the process abort
without saving). A run that never got its name exits 1 without writing the file (another instance owns it).

**Capabilities (`GetCapabilities`)** are Plasma's list minus `sound`: `body`, `body-hyperlinks`, `body-markup`,
`body-images`, `icon-static`, `actions`, `persistence`, `inline-reply`, `x-kde-urls`, `x-kde-origin-name`,
`x-kde-display-appname`, `inhibitions`. `body-hyperlinks` came back on 2026-11-24 with clickable body links (below);
`sound` went then, because sounds are not built and without it KNotification apps play their own event sounds.
KNotification caches this list per app process (plan F7), so a changed list is only seen by apps started afterwards.

## The Plasma route (`--backend plasma`, the default)

```
normandy-menu --notify-engine [--notify-takeover]      the model: Plasma's libnotificationmanager, the names, the rules
normandy-notify [--headless] [--events]                the frontend: cards, history panel, bell interface, portal spare
```

What the frontend owns on the session bus: `io.github.terminus_star.NormandyNotify` (`[Service] Name`; the bell, the panel's menus and the KWin
script `watch.js` use it, served by `plasma_control.rs` from the engine's lists, unchanged for them) and
`org.freedesktop.impl.portal.desktop.normandy` (a spare portal backend, below). It owns none of `org.freedesktop.Notifications`,
the job names or Plasma's portal name: those are the engine's, taken only with `--notify-takeover` (and refused while plasmashell
is on the bus without it). A second `normandy-notify` stops at once (the control name is taken).

* **The bell** (`plasma_control.rs`): `UnreadCount` / `ExpiredCount` are KDE's rules computed from the lists; `Dnd*`, `JobCount`,
  `JobPercent`, `LastRead`, `HistoryPanel`, `Mode` ("server" while the engine owns the notification name, else "shadow") follow;
  `PropertiesChanged` is sent whenever one differs from what was sent last. `ToggleHistoryWithToken(output, token)` reaches our
  own history panel with the bell's output. `SetDnd` answers with the engine's own refusal (`InvalidArgs`).
* **What the engine cannot see, fed to it**: `UpdateWindows` (the KWin script's outputs with a fullscreen window) ->
  `SetFullscreenOutputs` (popups keep clear of those outputs); `UpdateFocus` (the focused window is fullscreen) ->
  `SetFullscreenFocused` (do-not-disturb's `fullscreen` reason); GDK's monitors -> `SetScreensMirrored` (the `mirrored` reason; the
  library tracks mirroring nowhere). The library's own `Settings::setFullscreenFocused` / `setScreensMirrored` setters proved inert
  in this process (a global flag guards them), so the engine keeps these two flags itself.
* **Nothing blocks the GTK main loop** (`dbus_backend.rs`): the first read happens inside `connect`, before the loop runs; every
  later read is asynchronous and coalesced (one list read at a time, a signal during it marks it dirty and one more follows; a
  `Change` is announced after a read that started after its signal), and every write returns at once. A refusal comes back later
  and lands in `DbusBackend::errors()` and the log (`normandy-notify: InvokeAction was refused (UnknownId): ...`); only "the
  engine is not on the bus" is answered at the call (`ShadowMode`).
* **Sounds** (plan N12): the engine passes `sound-name`, `sound-file` and `suppress-sound` from the notification's hints as
  `sound_name`, `sound_file`, `suppress_sound`; the card plays them with libcanberra (`sound.rs`) unless suppressed or do-not-disturb
  is on. The engine's own `playSoundHint` is not used (one player only).
* **Reply from the history panel** (plan S4): an entry whose app offers a reply gets a Reply button (first); it opens a text field
  above one Send button (typing, Backspace, Enter sends, Escape closes the field first, the panel the second time).
  `Backend::reply` reaches only the sender. Typing is plain key events, as on the cards (no input method).
* **Flatpak (plan S7, decision N9)**: the engine serves Plasma's portal backend name `org.freedesktop.impl.portal.desktop.plasmanotify`
  itself (libnotificationmanager registers it, and `/usr/share/xdg-desktop-portal/kde-portals.conf` already points
  `org.freedesktop.impl.portal.Notification` at `plasmanotify`), so while the engine owns the names Flatpak apps' notifications reach
  it with nothing installed. Their library IDs have the top bit set (our job range): the engine gives them `0x20000000 | low 29
  bits`. Seen on a private bus: `AddNotification` shows a card, the same (app, id) replaces, `RemoveNotification` removes. NOT seen:
  the library's `ActionInvoked` to the app after our `InvokeAction` (nothing was emitted, the notification stayed): a live check with
  a real Flatpak app. N9's recommended user override CANNOT be installed by a user on this system: xdg-desktop-portal 1.22 reads
  `.portal` files only from `/usr/share/xdg-desktop-portal/portals` (or `$XDG_DESKTOP_PORTAL_DIR`), and a user `kde-portals.conf`
  replaces the system one instead of adding to it. So `portal.rs`, our own backend
  (`org.freedesktop.impl.portal.desktop.normandy`, version 1; an ordinary `Notify` for a portal notification, the engine's
  `ActionInvoked` back as the portal's; tested end to end on a private bus), is a SPARE that nothing routes to. To use it anyway
  you would copy the system `portals/` folder, add a `normandy.portal` (`DBusName=org.freedesktop.impl.portal.desktop.normandy`,
  `Interfaces=org.freedesktop.impl.portal.Notification;`, `UseIn=kde`), start xdg-desktop-portal with `XDG_DESKTOP_PORTAL_DIR` set
  to it, and copy `kde-portals.conf` to `~/.config/xdg-desktop-portal/` with `Notification=normandy`. Not done, not tested.
* **A body** from the engine is the markup itself (b, i, u, a, img, br); the library's `<?xml ...?><html>` wrapper is removed there.
* **History the engine does not keep** (`plasmanotifyrc` `ShowInHistory=false`, e.g. a bare `notify-send`): such a notification
  is only in the live model; the engine finds it there for `InvokeAction`, `Dismiss`, `Reply`, `UrlOpened` and `MarkRead`.

Switching a session to this route and back: `normandy notify on|off|status` (control/README.md, systemd/README.md).

## The cards (step S3)

One layer-shell window per notification, drawn as the HUD media widget's classic card (`src/card.rs`), on the
Overlay layer, never taking the keyboard. It is a **frontend** of the server: `src/cards.rs` talks to the model only
through `src/frontend.rs`'s `Backend`, which mirrors the D-Bus frontend methods below one to one. Another frontend can
replace it: run with `--headless`, draw `GetNotifications`, and call `Dismiss`, `InvokeAction`, `CardShown`,
`CardTimeout`, `CardGone` and `MarkRead`.

- **Where:** bottom-right above the panel, near the bell. A stack of up to `[Cards] MaxCards` (3) growing upward; fewer
  when the output is too short. The newest card sits nearest the panel and pushes the older ones up on KWin's
  notification spring. Critical ones go first. The rest wait unseen, counted as "+N" in the top card's top-right
  corner, and show (with their full timeout) when a card leaves. Output: `[Cards] Output`, else the first output GDK
  lists.
- **Timeout:** the line along the top drains toward the right. Hovering a card pauses it (the line stays frozen) and
  marks it read; it continues when the pointer leaves. A replace refills it. Critical (the rim on the left instead)
  and timeout 0 have none. Hidden when KDE's animation speed is 0. On timeout the card leaves: soft (the app is told
  nothing, the actions stay live) when it has actions and is not transient, or is resident; else reason 1.
- **Clicks:** the X (top right, under the readout) or a middle click anywhere closes it (reason 2, kept in history);
  a button runs its action, Configure runs `settings`, a click elsewhere runs `default` when there is one. A click on
  a body link opens its URL instead (`http`, `https`, `mailto`, `file`; `gio::AppInfo::launch_default_for_uri` with
  the launch context's activation token) and does not run the default action; a body link is not an `x-kde-urls`
  entry, so it sends no `UrlOpened` and does not close the card. Link text is drawn underlined in the card's accent
  (amber) and in the KDE selection colour in the history panel. An xdg-activation token is asked from the compositor
  first for an action and sent as `ActivationToken`. The Reply button opens the reply field (below).
- **Fullscreen:** while the cards' output has a fullscreen window (the KWin window report, `UpdateWindows`), only
  critical cards show; the others wait (on the safety timer). Since S4 the tab indicator's KWin script
  (`tab-indicator/kwin-script/watch.js`) pushes its report to `io.github.terminus_star.NormandyNotify` too (so only to the
  instance on that name: shadow mode, or later the real service; never to a private-bus test). KWin's `callDBus` has no
  "do not auto-start" flag: it is safe only because no D-Bus `.service` file exists for that name (keep it so, or the
  push would start us; S8). Since S5 this hide is off while `[DoNotDisturb] WhenFullscreen` is false (Plasma's popups
  then go above fullscreen windows); with it true, a FOCUSED fullscreen window switches do-not-disturb on (below).
- **`CARD` lines** (`--events`): `OUTPUT name`, `SHOW id slot=n`, `SLOTS a,b,c` (from the slot nearest the panel up),
  `WAITING n`, `HOLD id` / `RELEASE id` (hover), `REFILL id`, `TIMEOUT id`, `OUT id` (gone after an outcome, or no
  longer listed, e.g. do-not-disturb came on), `GONE id` (gone without one); both hand the safety timer back (S5), `CLICK id what token=yes|none`, `REFUSED id why`; since S4
  `OFFSET px`, `REPLY id open|sent|cancelled keyboard=..`, `FOCUS id gained|lost`, `URL id n opened|failed`,
  `LINK id n opened|failed|refused`.
- **Which notifications get a card** (`GetNotifications`): live ones that Plasma's popup rules let through: not from
  an app or service with `ShowPopups=false`, low urgency only with `LowPriorityPopups` (S4). A silenced one still goes
  to the history and runs on the safety timer, as in KDE. Critical ones go first, nearest the panel, and take a slot
  from a full stack (the normal card shown last waits again).
- **Inline reply** (S4): the Reply button (first in the row) turns the pill row into a text field; when reply is the
  only action the field is drawn from the start and opens on a click. Only while it is open does the card ask for the
  keyboard (`OnDemand`); Enter / Send replies (`Reply`), Escape closes it. Placeholder, submit text and icon come from
  the `x-kde-reply-*` hints (else "Type a reply…", "Send", `document-send`). The card's timer holds while the field is
  focused or holds text. Plain key events only: no input method, no paste.
- **File chips** (S4, `x-kde-urls`): icon and name per URL on the pill row ("+N" for the rest); a click opens it with
  the default app (GDK's launch context: an activation token) and reports `UrlOpened`. The timeout has KDE's +5 s.
- **Size** (owner, 2026-11-24): KDE's notification popup width and the content's height, not a fixed 300 x 130.
  `[Cards] Width = kde` (default) computes `gridUnit * 18`, Kirigami's `popupWidth` for a corner popup; `gridUnit` is
  `ceil` of the KDE font's Pango line height (`kdeglobals [General] font`; Slider 10 gives 17, so 306 px). A number
  instead pins the width in logical px. Both are clamped to KDE's maximum: `min(screen width - 2 * (gridUnit * 2) -
  window padding, width * 3)`. The window also never gets shorter than 74 px (the art's natural top and bottom bands).
  The media art is a **bitmap**, so it is drawn as a nine-slice: 40 px left (the lower-left diagonal), 52 px right
  (readout, stepped lines, X pocket), 34 px top (top line and X pocket), 40 px bottom; only the middle stretches.
  The top line (`hud_art::draw_top_line_width`) stretches with the width and keeps its 45 px steps at the right; the
  X's 30 x 15 px pocket (`CLOSE_RECT`) stays at the right edge, and the critical rim keeps its 3 x 64 px.
  The stack uses each card's own height plus `[Cards] Spacing` between popups; the spring distances follow the slots,
  so a taller card pushes the older ones further. Hit-testing, the input region and all rows use the same computed
  size.

  Rows follow KDE's delegate (`applets/notifications/delegates/DelegatePopup.qml` and `components/`), in logical px:

  | KDE row / part | KDE value | Our row |
  |---|---|---|
  | Dialog background padding (`PlasmaWindow::padding`, Breeze) | 4 all round | 4 top and bottom (`CARD_PAD`) |
  | `PlasmoidHeading` + `NotificationHeader` | 23 | header (app name, Configure, X) |
  | `Kirigami.Heading` level 4 (`Summary`) | 18, one line | summary: a Pango layout, up to 3 lines (ellipsised), its real height |
  | Body (`Components.Body`, `textPreferredWidth = gridUnit * 18`) | gridUnit (17) per line, `maximumLineCount` 8 | body: a Pango layout, up to `[Cards] MaxBodyLines` (8) lines, its real height; the width is what is left beside the cover (the full width without one) |
  | `Components.Icon` (`iconSizes.large`) | 48 | image column (48, no frame; absent without an image) |
  | `PlasmaComponents3.ToolButton` (actions) | 26 | action row |
  | `NotificationReplyField` (`TextField` + Send) | 30 | reply pill (the Send button is our action row, 26) |
  | `ThumbnailStrip` (`iconSizes.enormous`) | 128 | file chips, one 26 px row at its top (no thumbnailer here) |
  | Job progress (`SpeedChart` text row) | 26 | job bar |
  | `Globals.popupSpacing` | 8 (`Spacing`) | gap between stacked cards |

  The fixed rows (padding, header, actions, reply, job, files) are KDE's numbers; the **text rows are not fixed any
  more**: the card's height uses the lines the summary and the body really wrap to (see "Text drawing" below), so no
  text can run out of the card. Measured by `render_card_sizes` (`scratch/notify/card-kde-*.png`, Slider 13 px, 306 px
  wide): a summary-only card is the 74 px minimum; summary + a two-line body 80; summary + an eight-line (capped)
  body 170; two lines with 3 actions 110; one line with a job 125. A row of actions adds 30 (4 + 26); a reply field
  adds 64 (4 + 30 field + 4 + 26 Send); a job adds 60 (4 + 26 bar + 4 + 26 buttons); files add 132 (4 + 128). The
  test `card::tests::the_height_is_kdes_rows` checks the fixed rows exactly and the text rows against the layout.

  **The icon and the text, as in KDE** (`components/Icon.qml`, `components/NotificationHeader.qml`, and
  `delegates/DelegatePopup.qml`'s column spans; a local copy is in `scratch/plasma-borrowed/notifications/`):

  | KDE | Ours |
  |---|---|
  | `Kirigami.Units.iconSizes.large` (48) in `Components.Icon`, `Layout.rowSpan: 2`, top-aligned, one column right of the summary/body | 48 x 48 at `(w - CARD_PAD - 48, CARD_PAD + HEADER_H + SMALL_SPACING)`, flush with the right padding, **no frame**; drawn only when the notification has its own image (`image-data` / `image-path`) |
  | `Components.Icon.visible: valid` (an image that is not the app icon): no image, no icon column | no image: nothing is drawn in the cover slot; the summary and body take the full width |
  | `Layout.columnSpan: icon.visible ? 1 : 2` | text width `w - BODY_X - CARD_PAD` without an image, `cover.x - BODY_X - SMALL_SPACING` beside it |
  | `Kirigami.Units.iconSizes.small` (16) in `NotificationHeader`, before the app name | 16 x 16 app icon at `(CARD_PAD, CARD_PAD + (HEADER_H - 16) / 2)`, then the app name (elided at the Configure slot) |
  | `Components.Summary`: `Kirigami.Heading` level 4, `maximumLineCount: 3`, elide right | summary 13 px, up to 3 Pango-wrapped lines, ellipsised |
  | `Components.Body`: `wrapMode: Text.Wrap`, `maximumLineCount` from the model, `textPreferredWidth = gridUnit * 18` | body 13 px, `WrapMode::WordChar`, capped at `[Cards] MaxBodyLines` (8), in the width left beside the image or the full width |

  The old fixed square image box, its fills, rings and stroke are gone; the art's own rim and top line stay.

- **Demo:** `scratch/notify-s4-demo.sh` (private bus, real display; see its header). The S3 one still works.

### Text drawing (Pango; owner, 2026-11-24/25)

All text on the cards and in the history panel is drawn with `normandy_common::text::Text` (module
`common/src/text.rs`, crate `pangocairo`), not Cairo's toy text calls. That fixes, as seen on a live card:
Arabic and other joining scripts are **shaped** (letters join), right-to-left paragraphs flow **right to left and
sit against the right edge** (`Text::draw(.., None, ..)` = the text's natural side), glyphs a font lacks fall back
through fontconfig, every line has **one baseline** whatever fonts it mixes, and the **spaces between words are kept**
(the old per-font-run measuring dropped the spaces at run edges: "needsyour input"). Text wraps at words and inside a
too-long word, and a line cap ends in "…". Sizes are the same logical pixels as before (a test compares 13 px with
the toy API). The body markup's `<b>`, `<i>` and `<u>` are kept as Pango markup, and link spans are drawn in the accent
colour and underlined. Link boxes (clickable body links) come from Pango's `index_to_pos`.

Pitfall worth knowing: Pango's automatic direction (`auto_dir`) already **mirrors Left and Right inside a
right-to-left paragraph**, so asking for the visual side directly flips it back (Arabic ended up on the left until
this was fixed in `Text::draw`). `common/src/text.rs` has tests that draw into a surface and check where the ink is.

Scope: only the notification surfaces. The HUD, the panel and the tab bar keep `common/src/draw.rs` and its text
helpers, pixel for pixel. The card background is **opaque**: the media art's interior is alpha 191 of 255, which let
the desktop show through, so every pixel with any alpha is made fully opaque while fully transparent pixels stay
transparent (the art's outline, rounded corners and the X pocket are unchanged). `[Cards] Opacity` (0 to 1, default
1) multiplies the background fills if you ever want a see-through card; it never touches the text.

## The history panel (step S4)

KDE's plain history look (owner, 2026-11-22: not the cards' media look), in the KDE colour scheme (kdeglobals
`[Colors:Window]`, `[Colors:Button]`, `[Colors:Selection]`) and the KDE font. Code: `src/panel.rs` (GTK) and
`src/panel/view.rs` (pure: grouping, rows, hits). It is a frontend like the cards, through `Backend` only.

- Opens on `ToggleHistory(output)` / `ToggleHistoryWithToken(output, token)` (the bell), above the bell on that
  output; closes on Escape, a second toggle, or a click outside (the focus leaving). It takes the keyboard
  (`OnDemand`) only while open. While open it reports `HistoryShown(output, 380)` and the cards move left out of its
  way.
- **Focus (S5 fix):** GTK's own activation on `present()` uses a token KWin refuses (`not-granted-666` in the Wayland
  trace of `scratch/notify-s5/focus-spike.sh`; the process had no input). So the bell asks for a token on its click's
  press and sends `ToggleHistoryWithToken`; the panel gives it to GTK (`gtk_window_set_startup_id`) before
  `present()`, and GTK activates the surface with it too (seen in the trace). That KWin grants the bell's token and
  then focuses the panel is expected, not shown: no click could be injected, and a D-Bus-only open (no click) leaves
  even the launcher without focus (`scratch/notify-s5/launcher-focus-check.sh`). `HISTORY OPEN … token=granted|
  refused|none` shows what arrived.
- Header: the "Do not disturb" switch (S5) and a clear-all button (`edit-clear-history`, `ClearAll`). Off: a click
  opens Plasma's durations as rows under the switch ("For 1 hour", "For 4 hours", "Until this evening" before 20:00,
  "Until tomorrow morning" after 06:59, "Until Monday" on Friday and Saturday, "Until manually disabled";
  `normandy_common::dnd_menu`); Escape or a click elsewhere closes them. On: a click switches it off. While on,
  Plasma's reason text sits under it: "Automatically ends: Today at 20:00", "While <app> is active (<reason>)",
  "Screens are mirrored", "Fullscreen app is focused".
- One section per app (app name + desktop entry + origin), newest first: icon, name, relative time ("Just now",
  "25 min ago", the clock time today, "Yesterday", the date), configure (when configurable: the app's `settings`
  action, else `systemsettings kcm_notifications`), close (= `Clear` the group). Entries, indented behind a thin
  line: summary in bold, body, image, files, live action buttons, a close button (`Clear` that entry). KDE's rule: a
  collapsed group shows its newest 2, the unread ones and running jobs; "N more" expands it.
- Opening it marks the rows it shows read (the bell's count falls); closing it moves "last read" to now.
- Not built: the inline reply from the history (on the cards only). Body links are clickable (since the S4 gate):
  underlined in the KDE selection colour; a click opens the URL; a middle click still clears the entry.
- `HISTORY ...` event lines with `--events` (IDs and counts only), since S5 with `token=granted|refused|none` on
  `OPEN`.

## Do not disturb (step S5)

Plasma 6.8's rules (docs/research-kde-notifications.md 4.9, and the applet's own QML read from the installed plugin).
Code: `src/dnd.rs` (pure parts tested there), the popup rule in `src/history.rs` (`shows_popup_in`).

- **On** when any trigger holds, each behind its plasmanotifyrc switch:
  - `manual`: `[DoNotDisturb] Until` in the future. **Shared with Plasma's bell (decision N7):** read from the
    cascade, written into `$XDG_CONFIG_HOME/plasmanotifyrc` by `SetDnd` (KConfig's local DateTime `Y,M,D,h,m,s`;
    every other byte of the file kept, `dnd::set_key`), then KConfig's `ConfigChanged` signal on `/plasmanotifyrc`,
    which Plasma's KConfigWatcher reloads on. The file is watched (gio FileMonitor), so Plasma's bell or System
    Settings writing it is followed, and the history rules are read again too.
  - `app`: an app's `Inhibit`; its cookies go when its unique bus name leaves.
  - `sharing`: xdg-desktop-portal-kde's `Inhibit` during a screencast (it reads `WhenScreenSharing` itself).
  - `fullscreen`: `WhenFullscreen` (default true) and the focused window fullscreen, from the KWin script's
    `UpdateFocus(b)` (tab-indicator/kwin-script/watch.js; it takes effect once the tab bar has loaded the script
    again).
  - `mirrored`: `WhenScreensMirrored` (default true) and one output's area containing another's (GDK's monitors; not
    in `--headless` runs).
- **While on:** cards only for critical ones (`[Notifications] CriticalInDndMode`, default true), apps / services
  with `ShowPopupsInDndMode` (Spectacle and PowerDevil in /etc/xdg) and user-action feedback; cards already up for
  others go (their safety timer runs again). Everything still reaches the history, tagged "added during DND".
- **Switching off** (the panel's switch, the bell's toggle, `SetDnd(false, 0)`) is Plasma's `revokeInhibitions`:
  `Until` removed, app inhibitions dropped, fullscreen and mirrored ignored until they change.
- **When it ends:** `Inhibited` false first; then the tagged entries that are unread, live, at or above the history
  threshold and not on a history black list are soft-expired, and ONE summary card follows ("Unread Notifications",
  "N notifications were received while Do Not Disturb was active.", low urgency, app "Notification Manager", button
  "Show Notifications" = open the history; hidden from the history by /etc/xdg's `libnotificationmanager` rule).
  Opening the history closes it. Two deviations from KDE: a tagged entry never gets a late card (KDE's quirk), and a
  card that is up when DND ends (a critical one) stays and is not counted (KDE expires it unless it was hovered).
  A notification whose card DND took away (from before DND) gets its card again afterwards, if its safety timer has
  not expired it (what KDE's popup filter does too, by our reading; not compared live).
- **Shadow mode:** `Dnd` follows plasmashell's `Inhibited`; the reasons are the ones we can see (else `app`).
- **Sounds:** none are played yet (plan N12). `[DoNotDisturb] NotificationSoundsMuted` is Plasma's "I muted the
  stream" memory, not a switch, so it is not read.
- `--headless` / `--events` print `DND on <reasons>` / `DND off`.
- **Demo:** `bash scratch/notify-s5-demo.sh` (private bus; a scratch COPY of your plasmanotifyrc is the one written).

## Jobs: file copies and similar (step S6)

KDE apps (through KIO's job tracker) report long operations to `org.kde.JobViewServer`; plasmashell shows them as
popups. With `--takeover` we are that server (KDE's behaviour: `docs/research-kde-notifications.md` 6; code:
`src/jobs.rs` (pure), `src/jobs/format.rs` (the numbers), `src/jobs/bus.rs` (D-Bus)).

- **The server objects** at `/JobViewServer`: `org.kde.JobViewServer` (V1, `requestView(ssi)o`),
  `org.kde.JobViewServerV2` (`requestView(sia{sv})o`, what KIO uses; the hints are the job's first update) and
  `org.kde.kuiserver` (`registerService` = NotSupported as KDE's, `requiresJobTracker` = not `[Jobs] InNotifications`
  so KIO does not ALSO open its own dialog, `registeredJobContacts` = [], `emitJobUrlsChanged`, signals
  `jobUrlsChanged(as)` and `requiresJobTrackerChanged(b)`). KIO checks the V2 interface by introspecting this object
  through the name `org.kde.kuiserver`.
- **Each job** is `/io/github/terminus_star/NormandyNotify/jobs/<id>` with `org.kde.JobViewV2` (the setters, `setError`,
  `terminate(s)`), `org.kde.JobViewV3` (`update(a{sv})`, `terminate(usa{sv})`) and an unverified extra,
  `org.kde.JobView` (V2 without `setError`; Plasma exports only V2 + V3 and no client was seen using it); the update
  keys are KDE's (`title`, `infoMessage`, `percent`, `destUrl`, `speed`, `elapsedTime`,
  `processed`/`total` + `Bytes`/`Files`/`Directories`/`Items`, `descriptionLabel1/2`, `descriptionValue1/2`,
  `suspended`; any integer type). `cancelRequested` / `suspendRequested` / `resumeRequested` go out on all three.
- **When it shows:** after 500 ms, or with the `immediate` hint after 50 ms / at once on a title (KIO always sends
  `immediate` and waits 500 ms itself). A job done before that never shows.
- **The card:** the media card with KDE's title ("Copying", "Copying (Paused)"), KDE's text ("2 of 5 files to
  ~/Documents"), the pill row as the progress bar ("40% · 1.2 GiB of 3.0 GiB · 16.0 MiB/s · 2 min remaining", parts
  dropped from the end when they do not fit), Pause / Resume and Cancel as the buttons, no timeout line while it
  runs. The X minimises a running job (no card, still in the history, back when it ends). `[Jobs]
  PermanentPopups=false` gives a running job's card the normal timeout, then it minimises.
- **The end:** the SAME card changes: success = "Copying (Finished)", the normal timeout, then the history, with
  "Open" (one file: the file) or "Open Containing Folder" (the destination; never in the trash): opening it removes
  the job; an error = "Copying (Failed)" and the error text, persistent. A cancelled job (error 1) or a transient one
  that succeeded vanishes. Cancel asks the app and ends the job as cancelled after 2 s if it does not answer. When
  the app leaves the bus, its unfinished jobs fail ("Application closed unexpectedly.", error 175).
- **The history panel:** a running job sits at the top of its app's group with the bar and Pause / Resume / Cancel;
  finished ones are entries. Clear does nothing to a running job (not closable); `ClearAll` removes finished jobs
  whose card is gone. Jobs never count as unread and are not saved in the history file (KDE keeps none either).
- **The bell:** `JobCount` / `JobPercent` (KDE's active jobs and their average percent): the Normandy panel draws a
  thin ring around the bell and the jobs' count in its pill (Plasma's "active process" bell), before DND and unread.
- **Filters:** a job is a Normal notification of its desktop entry for plasmanotifyrc's `ShowPopups` /
  `ShowInHistory` and do not disturb (no card in DND unless the app is whitelisted), never `@other`.
  `[Jobs] InNotifications=false` hides all jobs and makes `requiresJobTracker` answer true (KIO then uses its dialog).
- `--headless` / `--events` print `JOB REQUEST id v1|v2`, `JOB SHOW id`, `JOB FINISH id error=n`, `JOB REMOVE id`,
  `JOB SIGNAL id name`, `JOB OPEN id` (headless runs never launch anything for Open).
- **Demo:** `bash scratch/notify-s6-demo.sh` (private bus, cards on the real display: a scripted client with Pause /
  Resume, a Cancel, an error, then a real KIO copy as Dolphin, then the history panel). A headless real-KIO check:
  `bash scratch/notify-s6-kio.sh` (kioclient copies 20000 sparse files twice; the second copy is paused, resumed and
  cancelled through `JobSuspend` / `JobResume` / `JobCancel`). `kioclient` needs `--desktopfile`, else KIO's tracker
  refuses the job.

## The D-Bus interface

`io.github.terminus_star.NormandyNotify` at `/io/github/terminus_star/NormandyNotify`. It is defined and documented, member by member, in
[`dbus/io.github.terminus_star.NormandyNotify.xml`](dbus/io.github.terminus_star.NormandyNotify.xml). The program compiles that file in, so
the file is always what runs. Its parts:

- the model: `GetNotifications`, `GetHistory`, and the signals `NotificationAdded`, `NotificationUpdated` and
  `NotificationRemoved`. A frontend can draw notifications from these alone;
- the bell: the `UnreadCount` and `ExpiredCount` properties, announced with `PropertiesChanged`;
- the history: `ToggleHistory(s)` and since S5 `ToggleHistoryWithToken(s, s)` (the click's activation token; a second
  method because one cannot take both signatures), which emit `HistoryToggleRequested(output, activation_token)`
  (the second argument is new in S5), plus `ClearAll`, `ClearApp` and `MarkAllRead`;
- do not disturb (S5): the `Dnd` (b), `DndReason` (s, comma-separated: manual, app, sharing, fullscreen, mirrored),
  `DndUntil` (x, Unix seconds, 0 = none or "until switched off") and `DndApps` (a(ss)) properties, `SetDnd(b on, x
  until_unix)` (0 = until switched off) and `UpdateFocus(b)`. `Inhibited` on the fdo object mirrors `Dnd`;
- what a popup frontend does (S3): `Dismiss`, `InvokeAction` (with the activation token), `CardShown` /
  `CardTimeout` / `CardGone` (the hand-over with the safety timer), `MarkRead`, and the window report
  `UpdateWindows`; since S4 `Reply(u, s)` (the inline reply: the targeted `NotificationReplied`) and `UrlOpened(u, b)`.
  The outcome calls are refused in shadow mode;
- what a history frontend does (S4): `Clear(au)` (one entry or one group), `HistoryShown(s, i)` (its panel open on
  an output, so popups move aside; the `HistoryPanel` property), the `LastRead` property, and the `configurable` key;
- jobs (S6): a shown job is an entry of `GetNotifications` / `GetHistory` with the `job_*` keys (`job_state`,
  `percent`, `processed_*`, `total_*`, `speed`, `dest_url`, `effective_dest_url`, `progress_label`, ...: the XML lists
  them), announced with the same three signals; `JobCancel(u)`, `JobSuspend(u)`, `JobResume(u)` (also as
  `InvokeAction(id, "cancel" | "suspend" | "resume" | "open", token)`, the keys of its buttons), and the bell's
  `JobCount` / `JobPercent` properties;
- `Dump`, for debugging. It returns state only, never message text.

Quick look from a shell:

```
busctl --user get-property io.github.terminus_star.NormandyNotify /io/github/terminus_star/NormandyNotify io.github.terminus_star.NormandyNotify UnreadCount
busctl --user introspect io.github.terminus_star.NormandyNotify /io/github/terminus_star/NormandyNotify
```

## Settings: `~/.config/normandy-shell/notify.conf`

The file lives at `$XDG_CONFIG_HOME/normandy-shell/notify.conf`. It is KConfig style: `[Group]` lines, `Key=Value`
lines, `#` comments. Every key is optional. The defaults are in `src/settings.rs`.

| Group | Key | Default | Meaning |
|---|---|---|---|
| `Service` | `Name` | `io.github.terminus_star.NormandyNotify` | the bus name in shadow mode |
| `History` | `Enabled` | `true` | `false` = no history file at all |
| `History` | `File` | `$XDG_STATE_HOME/normandy-shell/notifications.hist` (`~/.local/state/...`) | absolute path of the history file |
| `History` | `MaxEntries` | `1000` | the store's size cap (KDE's) |
| `History` | `DropOldest` | `500` | how many of the oldest go at once when the cap is reached (KDE's); at most `MaxEntries` |
| `History` | `Days` | `30` | entries older than this are dropped from the file |
| `Cards` | `Output` | (empty) | connector name of the output the cards go on (e.g. `eDP-1`); empty = the first output GDK lists |
| `Cards` | `PanelHeight` | `40` | the panel's height in logical px ... |
| `Cards` | `PanelGap` | `12` | ... plus this gap = the bottom card's distance from the screen's bottom edge |
| `Cards` | `RightMargin` | `0` | distance from the right edge |
| `Cards` | `Spacing` | `8` | gap between stacked cards |
| `Cards` | `MaxCards` | `3` | cards shown at once (1 to 20); the rest wait, counted as "+N" |
| `Cards` | `Width` | `kde` | `kde` = KDE's `popupWidth` (`gridUnit * 18` from the KDE font, 306 px for Slider 10), or a logical-pixel number; clamped to the screen and to three popup widths |
| `Cards` | `MaxBodyLines` | `8` | the body's line cap, KDE's `maximumLineCount` (1 to 100) |
| `Cards` | `Opacity` | `1` | 0 to 1: multiplies every background fill of a card (never the text). 1 = fully opaque, the default; lower values let the desktop show through |
| `Cards` | `Timeout` | (empty) | default card timeout in ms for apps that send -1; empty = plasmanotifyrc's `PopupTimeout` (5000) |
| `HistoryPanel` | `Namespace` | `normandy-notification-history` | layer-shell namespace of the history panel (KWin: a normal window, not a notification) |
| `Cards` | `Namespace` | `notification` | layer-shell namespace (as the HUD's media pop-up). KWin makes it the window type: `notification` = a notification window (KWin's own "Sliding notifications" effect may then act on it too, on top of our spring: unverified), anything else, e.g. `normandy-notification`, = a normal window (KWin's open / close effects may play) |

Plasma's own notification settings are read too, as KDE reads them. They come from the `plasmanotifyrc` cascade:
`$XDG_CONFIG_DIRS` (default `/etc/xdg`), then `$XDG_CONFIG_HOME`. Only these are read: `[Notifications]
PopupTimeout`, `LowPriorityHistory`, `LowPriorityPopups`, and `ShowInHistory`, `ShowPopups` and `ShowPopupsInDndMode`
(the last one for step S5) under `[Applications][<entry>]` and `[Services][<notifyrc>]`, and (S6) `[Jobs]
InNotifications` and `PermanentPopups`. The history panel also reads
the KDE colour scheme and font from `kdeglobals` (the same cascade) at each opening.

## The history file

Location: `[History] File` above. Mode 0600, in a folder created with mode 0700. It is written whole: a temporary
`<file>.tmp` is written, then renamed over the old file. A file the program cannot read (for example one that does
not start with the header) is left alone and never overwritten.

It holds what KDE's history shows. A notification with no installed desktop entry that is not configurable (`@other`,
such as a bare `notify-send`) is not written. Neither is anything else `ShowInHistory=false` hides.

Text, UTF-8, one record per line:

```
# normandy-shell notification history v1
last_read<TAB><unix ms>
n<TAB><field 1><TAB>...<TAB><field 21>
```

- Line 1 is exactly the header. A later format would change the `v1`.
- `last_read`: when the history was last read (Unix milliseconds; 0 = never). Unread entries are those newer than this.
- `n` lines: one notification each, oldest first. Lines with another first field are ignored. Lines with fewer
  than 21 fields are skipped. Fields after the 21st are ignored (room for later versions).

**Escaping** (in every text field): `\` is written `\\`, tab `\t`, newline `\n`, carriage return `\r`; any other
`\x` reads back as `x`. So a record never contains a raw tab or line break. A **list** field holds its items joined by
a newline before escaping (so they appear separated by `\n`).

| # | Field | Content |
|---|---|---|
| 1 | created | wall-clock creation time, Unix ms |
| 2 | updated | time of the last replace, Unix ms; empty = never replaced |
| 3 | urgency | `0` low, `1` normal, `2` critical |
| 4 | expired | `-` not expired, `soft` (timed out, the app was not told), `hard` (the app got reason 1) |
| 5 | read | `0` / `1` |
| 6 | dismissed | `1` = closed by the user (kept; KDE would remove it) |
| 7 | added_during_dnd | `0` / `1` |
| 8 | resident | `0` / `1` |
| 9 | transient | `0` / `1` |
| 10 | configurable | `0` / `1` (KDE: a `settings` action, a notifyrc with events, or a visible desktop entry) |
| 11 | app_name | the resolved app name |
| 12 | desktop_entry | the `desktop-entry` hint as sent |
| 13 | resolved_entry | that entry when it names an installed application, else empty |
| 14 | origin_name | `x-kde-origin-name` |
| 15 | notifyrc_name | `x-kde-appname` |
| 16 | event_id | `x-kde-eventId` |
| 17 | app_icon | the icon name or path as sent (no image data is ever stored) |
| 18 | category | the category hint |
| 19 | summary | the summary |
| 20 | body | the body as sent (raw; sanitise before showing) |
| 21 | urls | list: `x-kde-urls` |

Actions are not stored: after a restart nobody is listening for them. Restored entries come back as expired.

## Tests

- `cargo test --release -p normandy-notify` runs the unit tests and the history-file test.
- The Plasma route: `NORMANDY_MENU_BIN=<an engine build of normandy-menu> cargo test --release -p normandy-notify --test
  dbus_backend_private_bus --test plasma_mode_private_bus -- --ignored --nocapture` (default binary
  `scratch/notify-agent/menu-build/normandy-menu`; build with `cmake -S menu -B <dir>` and `cmake --build <dir>`, the engine is on by
  default). The first drives `DbusBackend` against the engine (reads, writes and their refusals, the history file, jobs, DND, the
  sound hints, the fullscreen and mirrored feeders, the engine dying and coming back); the second runs the `normandy-notify`
  binary (`--headless`) and checks the bell's interface, the fullscreen reports, DND, `SetDnd`'s refusal, a second copy, SIGTERM,
  and both portal backends. Both start their own `dbus-daemon` WITHOUT service directories.
- The Rust engine's private-bus tests start the binary with `--backend rust` since the default changed.
- `cargo test --release -p normandy-notify --test private_bus --test shadow_bus -- --ignored` also runs the
  private-bus tests. These are the server round trip, the S3 / S4 frontend methods, the bus dying before the
  server and (S5) do not disturb (`tests/private_bus.rs`: SetDnd and the properties on a scratch plasmanotifyrc, the
  rules during DND, the summary, the token pass-through, an inhibitor leaving the bus, the fullscreen trigger, Plasma
  writing `Until`), (S6) jobs (`jobs_on_a_private_bus`: the names only with `--takeover`, kuiserver's answers, a
  scripted V2 / V3 client through Pause, Resume, the X, the finish, Open; a cancel answered and one forced after 2 s,
  a job too short to show, V2's setters and an error, V1, an app leaving the bus), and shadow
  mode against a fake plasmashell (`tests/shadow_bus.rs`). Each test starts its own `dbus-daemon`. Its socket and all
  XDG folders are under `target/tmp/`. (Plain `-- --ignored` also runs the preview renders, which rewrite
  `scratch/notify/`.)
