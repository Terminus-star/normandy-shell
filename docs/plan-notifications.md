# Plan: notification server (`normandy-notify`)

Written 2026-11-22; revised the same day against `docs/research-kde-notifications.md` (its corrections 8.3 #1-24 are
applied in the body below; section references like "research 4.3" point into that file). A plan only: nothing is
built until the owner answers the decisions (section 10) and approves each step, with a review after every step.
Sources: the code of this repo (file:line as of today), plasma-workspace 6.8.3 and knotifications 6.32.0 read through
`gh api` (ideas only, never copied), the freedesktop Desktop Notifications spec 1.3, live `busctl --user`.

**Owner's correction (2026-11-22, later):** the media widget is **inspiration only**, because the two are similar;
reuse only what is relevant, not everything. **No arrow keys and no cycling**: each notification is its own card.
Base the logic on how KDE's notification backend and its popups actually work, and build nothing KDE wouldn't use
(docs/research-kde-notifications.md). The plan below follows this note.

**Owner's brief (2026-11-22):** notifications reuse the **media widget's pop-up**, its look and its motion when
play/pause brings it up: the same blank panel art that sits under the media and network widgets, the KDE animation
setting in force now, and the **timeout shown in the thin line along the top of the widget** (the line that shows
the system volume in the media widget today). Motion later decided as KWin's notification spring (M1).

**Licence:** our shipped code copies nothing from KDE (normandy-shell is Apache-2.0, plasma-workspace GPL/LGPL). The
owner's stopgap rule (2026-11-22) allows a verbatim, never-committed local copy of Plasma code; that is route B2
(section 2), not the recommendation.

**Where we deviate from KDE on purpose** (each is also in section 10): the media-card look (section 3), at most 3
cards (M3), the card's own motion (M1), an on-disk history file (N4), and two **owner overrides** (2026-11-22):
**hover pauses** the timeout (section 4) and **close keeps the entry in history** (sections 7, 8.2). Everything else
follows KDE's behaviour.

---

## 1. What "the media pop-up" is today (facts the look and motion rest on)

### 1.1 The panel art ("the blank SVG")
- It is a **PNG, not an SVG**: `assets/media-background.png`, 300 x 130, the same size and frame as
  `assets/network-background.png` (`src/lib.rs:82-101`). Loaded in `Assets::load_with` (`src/lib.rs:322-340`).
- With `style = me1` in `~/.config/normandy-shell/popup.conf`, a private higher-resolution render of the game's art in
  `$XDG_DATA_HOME/normandy-shell/me1-art/media-background.png` wins when present (never in the repo,
  `src/lib.rs:324-331`); otherwise the repo PNG. Your config says `style = classic` today.
- The window is the art plus a 6 px strip on its left (`MEDIA_LEFT_STRIP`, `src/lib.rs:102-107`) for the vertical
  player-volume slider; everything is drawn in panel coordinates (x 0 = the art's left edge).

### 1.2 The line along the top (system volume today)
`src/lib.rs:3116-3138`:
- a **2 px line across the whole width** (x -1 .. 300, y 4), colour `COLOR_FONT` at alpha 150/255, **filled from the
  right** in proportion to the level (`fill_from_right`);
- **eight short stepped lines** under the top-right corner (x 255 + 2i, y 6 + i, width 45 - 2i, 1 px), each filling
  in turn over the last stretch of the level (`STEP_MAX` 15 .. 10.33 percent): the skin's widening band;
- the readout **"n%"** right-aligned at (296, 6.25) in the dark band (`MEDIA_VOLUME_TEXT_X/Y`), amber
  (`MEDIA_ICON_AMBER` #FFA828), brighter under the pointer; click = mute (`MEDIA_VOLUME_RECT` 248,0,52,16).

### 1.3 The motion on play/pause
- A pause (detected by `PauseWatch`, `src/popup.rs:126-178`) calls `popup_start(popup::Style::Sddm)`
  (`src/lib.rs:2028-2067`). **So the play/pause motion is the `Sddm` slide, not KWin's spring**:
  the Mass Effect login menu's eased steps 0.23, 0.44, 0.61, 0.75, 0.86, 0.94, 0.98, 1 over 8 frames at 30 fps,
  coming in one whole width from the display's right edge, fully opaque; out over 6 frames with a 46.5 px slide and
  fade (`src/popup.rs:9-26, 220-236`).
- KWin's real "Sliding notifications" motion also exists, as `popup::Style::Kde` (critically damped springs,
  constants 900 and 2000, about 0.27 s, `src/popup.rs:14-17, 35-41, 238-271`), but play/pause does not use it.
- Both are scaled by **KDE's global animation speed** (`Tuning::scaled(anim::factor())`, `src/lib.rs:2077-2079`;
  `common/src/anim.rs`): factor 0 = no motion, it just appears and goes. On top, `popup.conf` tunes them:
  yours is `slow_in=1.0`, `slow_out=1.6`, `hold=2.0` (`src/popup.rs:46-108`).
- **How it moves on screen** (`src/lib.rs:2118-2142`): the layer-shell window is anchored top-right
  (`src/lib.rs:2775-2781`); each frame sets a **negative right margin** = the slide offset, the window opacity = the
  fade, and switches the layer **Bottom -> Overlay** while it is up (above windows) and back after.
- Phases (`src/popup.rs:186-199`): `In` (slide in over windows) -> `Hold` (counting down; any input restarts it) ->
  `Out` (slide out) -> `Back` (slide in again under the windows, so the desktop widget looks as if it never left) ->
  `Return` (a key during Out/Back glides it back up).
- While it is up the HUD **takes the arrow keys** as global shortcuts (`mediakeys::arrows_on`, `src/lib.rs:2143-2145`)
  and a monitor covered by a **fullscreen mpv stays quiet** (`fullscreen_mpv_displays`, `src/lib.rs:2120-2134`).
  Neither is carried over to notifications (sections 5 and 7).

---

## 2. Routes (recommendation A)

| Route | What runs | Copied code | Verdict |
|---|---|---|---|
| **A: our own Rust server** `normandy-notify` | gio for the server; GTK4 + layer-shell for the cards, with the HUD's art and KWin's spring | none | **the product** |
| B0: `plasmawindowed org.kde.plasma.notifications` | Plasma's installed applet, outside plasmashell | none | **emergency stopgap only** (spike once, T0b). As a non-master instance it registers the name **allowing replacement**, so a plasmashell started later takes the name from it (research 1.1) |
| B1: Qt helper linking the installed libnotificationmanager (LGPL) | Plasma's server model, our UI | none (linked) | in reserve |
| B2: Plasma's applet copied into untracked `scratch/plasma-borrowed/` | Plasma's exact UI | GPL, local only | advised against (Plasma look, the opposite of this brief) |

The brief (our media-card look) settles it further: only A gives it.

---

## 3. The card: a notification drawn as the media widget

One notification = one card: **the media panel art, drawn exactly like the media widget in the current HUD style**,
with its slots filled by the notification. Positions are the media widget's own constants, so both look like one
family. This look is our deliberate deviation from Plasma's popup; what the parts **do** follows KDE (research 4.5,
4.6).

**2026-11-24 (owner, final): the card now follows KDE's size.** It is no longer a fixed 300 x 130: the width is
KDE's `popupWidth` (`gridUnit * 18` for a corner popup; `gridUnit` is `ceil` of the KDE font's Pango line height.
Review 2026-11-24: `card::grid_unit` first measured with `pango::Context::new()`, which has no font map, so it
always got 0 and fell back to `GRID_UNIT_DEFAULT` 17; since 2026-11-25 it uses `pangocairo`'s font map and really
measures 17 for Slider 10, so the 306 px is a measurement now) or `[Cards] Width = <px>`, capped by the screen and
three popup widths; the height is KDE's fixed rows (header 23, actions 26, reply 30, files 128, job 26, dialog padding
4) plus the **real laid-out heights of the summary (up to 3 lines) and the body (up to `[Cards] MaxBodyLines` = 8)**,
never under the art's 74 px (before 2026-11-25 the text rows were KDE's fixed 18 and 17 px per line, which let text
overflow the card). The bitmap art is nine-sliced (only the middle stretches; corners, rim, top line and X pocket stay
natural), the top line is width-parametrised, and the stack uses each card's own height plus `Spacing`.
`notify/README.md` has the full KDE-row mapping and the config keys.

**2026-11-25 (owner): text through Pango, opaque cards, no frame round the icon, KDE's icon and text layout.** All
text on the cards and the history panel is drawn with `normandy_common::text::Text` (new dependency `pangocairo`,
MIT, approved for notifications only): Arabic is shaped and right-to-left, spaces and baselines are right. The art's
interior (alpha 191) is made opaque with its shape kept; `[Cards] Opacity` (default 1) multiplies the fills. The
square outline around the icon is gone and the icon is KDE's 48 px with the text wrapping beside it. Details:
`notify/README.md` ("Text drawing").

| Media widget slot (today) | Coordinates (`src/lib.rs`) | Notification |
|---|---|---|
| Header strip: player name (fitted into 150 px from x 28) and presence dot | 28 .. 178, y ~10-18; dot (184, 14.3) | **App name** (identity order in section 8.2), followed by " · origin" when `x-kde-origin-name` is set (as KDE's header). The dot is **not used**: a KDE popup shows no read marker (hovering it marks it read, research 4.6) |
| Player selector arrows `<` `>` | (4, 4.3, 20, 20) and (190, 4.3, 20, 20) | **not used** (owner: no cycling; each notification is its own card) |
| Tab buttons sleep / X | (212, 4.3, 16, 20), (230, 4.3, 16, 20) | **X = close**: the card goes and the app gets reason 2 (as KDE); the entry **stays in history**, marked dismissed and read (**owner override, differs from KDE: KDE deletes a closed notification from the history, research 3.2, 4.6**). Sleep slot = **Configure** when the notification is configurable (decision M8) |
| **Top line** (volume, fills from the right) | y 4, x -1 .. 300, 2 px | **Timeout, draining** (section 4); frozen at its level during hover (owner override), hidden for critical |
| Eight stepped lines | x 255.., y 6..13 | the **last stretch** of the timeout, emptying one by one (drawn only if the line drains toward that corner, M5) |
| "n%" readout | right-aligned at (296, 6.25) | **nothing** (decision M6: KDE shows no seconds readout and no count) |
| Title and artist rows | the track text rows of `draw_media` (~`src/lib.rs:3040-3100`, exact y to be read in S1b) | **Summary** (title font) and **body** (2-3 lines, ellipsised), the body already sanitised to KDE's tag set (section 8.2): b, i, u, a (links underlined amber), br; img and table drawn as their text |
| Album cover, frame included | (218, 48, 74, 74) | **Image** (`image-data` / `image-path`, section 8.2), else the **app icon** |
| Progress pill: loop, <<, bar, >>, shuffle | pill x 12 .. 214, y 82 .. 100; bar 63 .. 163 | **One** footer, as KDE's (research 4.5): **job progress** (bar + "x of y"), or **file chips** (`x-kde-urls`), or nothing; the **inline-reply field** opens here when Reply is pressed (or directly, when reply is the only action) |
| Prev / Play / Next buttons | (25,105,61,18), (90,105,59,18), (153,105,61,18) | **The action buttons**, labels in the button font, **Reply first** when there is a reply action (KDE's order). KDE shows **all** buttons in one row and has no overflow menu; so do we (owner, M12): with more than 3 the buttons narrow to share the row, labels ellipsised |
| Vertical player-volume slider (left strip) | x -3 .. 0, y 26 .. 90 | **Urgency rim** for critical only (decision M9): KDE shows a 4 px vertical bar in the "neutral" colour on the left of a critical popup instead of the timeout line, so the rim is KDE's equivalent |

- **Clicks, as KDE's** (research 4.5, 4.6): a click on the card or its body runs the **default action** (`default`
  key; it is never a button); **middle click = close** (reason 2, the entry stays in history as with X); `settings` is never a button, it is the Configure
  slot.
- **Styles:** follows the HUD's `style = classic|me1` (read from the same `popup.conf` line, `HudStyle::load`), so
  me1 uses the private hi-res art and `style_me1.rs`'s drawing; classic the repo PNG.
- **Critical** (urgency 2): the same card; **no timeout and no line** (KDE forces timeout 0 and hides the bar), the
  left rim instead; it stays until closed or acted on.
- **Hover:** like the media widget: controls light amber (`MEDIA_ICON_AMBER`), pressed `MEDIA_ICON_PRESSED`. Hovering
  also marks the notification **read** and **pauses** its timer, the line frozen at its level (section 4, owner
  override).
- **Text only, no actions:** the button row stays empty (the art's button sprites not drawn), like a player that
  cannot do Prev/Next (`MEDIA_DISABLED_ALPHA` is for disabled, empty is cleaner; decision M10).

## 4. The timeout: two timers, two owners

KDE's server runs **no timer at all** (research 1.2). Two other parts own one each, and we copy that split
(research 3.2, 4.3, 8.1 #6):

- **The card's timer** (in `cards.rs`) is the visible timeout. Its length (research 4.3):
  - app timeout **-1** -> `PopupTimeout` from plasmanotifyrc (5000 ms default, read through the KConfig cascade, see
    F9), **plus 5000 ms when the notification has `x-kde-urls`**;
  - **> 0** -> the app's milliseconds, **not clamped**;
  - **0, or critical** (critical forces timeout 0) -> **no timer and no line**;
  - a running job with `PermanentPopups=false` -> the same default (S6).
- It **counts down only while all of these hold**: the card is shown; the pointer is **not** over it; its length is
  > 0; no menu is open; you are not replying (the reply field is focused or holds text).
- **Hover pauses** (**owner override, differs from KDE**: KDE *stops* the timer, restarts it **from full** when the
  pointer leaves, and **hides** the line during hover, research 4.3-4.4). Ours keeps the remaining time and
  **continues from there** when the pointer leaves; the line **stays visible, frozen** at its level while paused. The
  same pause applies to the other holds above (menu, replying).
- A **replace** (`replaces_id`) that updates a shown card **refills it to full** (as KDE). A click elsewhere on the
  card does **not** refill it.
- **What happens when it fires** (research 4.6, 8.1 #8):
  - **expired locally ("soft")**: nothing is sent on D-Bus, the card goes, the notification stays in history **with
    its actions live**. This is the outcome when it is `resident`, or when it has **any** action (default, a button,
    `settings` or reply) and is **not** `transient`;
  - otherwise **expired ("hard")**: `NotificationClosed(id, 1)`, its actions are stripped, it stays in history.
- **The store's safety timer** (in `model.rs` / `server.rs`): for every notification **no card is showing** (DND,
  popup-blacklisted, waiting beyond the 3 cards, headless runs, or no card process at all) a single-shot timer of
  **60 s + the app's timeout, or 60 s + 120 s when it was -1**; none for timeout 0. When it fires it **hard**-expires
  the notification (reason 1) whatever actions it has.
  - **Hand-over, as KDE's:** a card that takes the notification switches the safety timer **off**; when the card goes
    without an outcome (e.g. the history opened over it) it is switched back **on** (nothing happens if the
    notification is already expired or its timeout is 0).
  - A replace re-arms the safety timer even while a card shows it (KDE quirk, research 3.2). We keep it re-armed only
    when no card holds the notification (a small, safe deviation: the card's own timer covers the shown case).
- **The line** (`level = remaining / total`) is drawn with the volume line's code (`fill_from_right` and the eight
  steps with `STEP_MAX`), mirrored if needed. **Direction is open (decision M5): KDE's line empties toward the
  left** (anchored left); our volume line empties toward the right.
- The line is **hidden** for critical, when `ShowPopupTimeout=false`, and when KDE's animation speed is 0 (KDE hides
  its bar when animations are off). During hover it stays, frozen (owner override above).
- **No seconds readout** (decision M6, as KDE).
- Redrawn at the frame clock only while a card is up (cheap: one line; the card's art is cached like the HUD's).

## 5. Motion: KWin's spring, shared from the HUD

- **Code move (no behaviour change for the HUD), just before S3** (step S2b, **done 2026-11-22**): only what the
  cards use moved, to `common/src/spring.rs`: `Style::Kde`'s spring maths (constants, `spring_remaining`, entry / exit
  / push for a width and KDE's animation factor, the done-checks, with their tests). `Frame` and `Tuning` stayed in
  `src/popup.rs` after all: they are the HUD state machine's own types (`overlay` / `up`, popup.conf) and the cards
  use neither. **Not** `PauseWatch` or `is_pause_shortcut` (they watch the media player) and **not** the `Sddm` slide
  (play/pause only); they stay in `src/popup.rs`. The HUD's tests pass unchanged after the move.
- **The art helpers** (`fill_from_right`, `draw_text`, the background loading, the volume-line drawing) are needed
  first by S1b's card drawing, so they move to `common/src/hud_art.rs` at the start of S1b, the same way (HUD tests
  unchanged).
- **Each card is its own layer-shell window**, anchored bottom-right (section 6), moved the same way as the media
  window: negative right margin = offset, opacity = fade, layer Overlay while up.
- **Motion = KWin's notification spring, `Style::Kde`** (owner, 2026-11-22, decision M1): slide in from the right
  edge with a critically damped spring (constant 900) while the opacity follows a stiffer one (2000), about 0.27 s,
  no overshoot; the same in reverse on the way out. Scaled by KDE's animation speed (0 = instant). The media widget
  keeps its play/pause slide (`Sddm`).
- **Phases for a card** (its own small enum in `cards.rs`, not the HUD's `Phase`): `In` -> `Shown` (the card's timer
  of section 4) -> `Out` -> **gone**. No `Back` (a notification has no resting place under the windows; M4) and no
  `Return` (in KDE the popup window is simply gone once it closes).
- **Tuning:** the slide stretches `slow_in` / `slow_out` are read from `popup.conf` like the HUD, so a change there
  changes both (decision M7; alternative: own lines in `notify.conf`).
- **Never the arrow keys:** unlike the media pop-up, a card does **not** take global shortcuts or keyboard focus
  (`KeyboardMode::None`): taking Left/Right would break typing in the app you're in. As KDE's popup, the keyboard is
  asked for only while replying (`KeyboardMode::OnDemand`, as `launcher/src/lib.rs:329`, given back after Send / Esc)
  and after a mouse press until the pointer leaves (so text can be copied).
- **Fullscreen:** not a card rule any more. KDE treats a fullscreen focused window as a **do-not-disturb trigger**
  (section 7). Critical cards go above fullscreen windows (Overlay layer; KDE asks KWin for its "critical
  notification" role).

## 6. Placement and several notifications

- **Slot (owner, 2026-11-22, M2): bottom-right, just above the panel, near the bell** (Plasma's own
  `CloseToWidget` place), on screen 0 by Plasma's order. Anchored Bottom + Right; the bottom margin clears the 40 px
  bar like the HUD's bottom windows (`BAR_HEIGHT + 12`, `src/lib.rs:2440-2446`); exact numbers checked in S3 against
  the panel's real height. The HUD's lower-right windows (`src/lib.rs:2440`) sit in that corner too: S3 checks the
  overlap (cards are on the Overlay layer while up, so they cover them; decide then whether to offset).
- **Several at once (owner, M3): a stack of up to 3 cards** growing **upward** from the slot, each with its own
  spring slide and timer. The 3 is **our** choice (KDE's limit is about screen height / 4 grid units, then an 80 %
  screen-fill cut).
- **Order (owner, 2026-11-22, M16: like ME1, overrides KDE's):** the **newest sits nearest the panel** (next to the
  bell) and each new card pushes the older ones **up** (ME1: 38.4 stage px over 0.3 s, docs/research-me-notifications.md);
  critical ones still go first. KDE's own order (oldest nearest the panel, research 3.4) is not used.
- **Waiting cards** (the 4th and later): they **wait unseen**, as KDE's: **no card timer until shown**, then the full
  timeout; meanwhile the store's **safety timer** stays armed as the backstop, so a very long wait hard-expires the
  notification (reason 1) without it ever showing. KDE has two waiting behaviours (research 4.2); this combination
  is our choice for a 3-card cap (research 8.1 #13). A **"+N" in the top card's readout** counts the waiting ones (owner, M11; our addition, KDE has none).
- When a card leaves, the ones above move down to close the gap (in KDE a plain position change; S3 decides whether
  our cards glide with the spring).
- **Every notification gets its own card**: no merging of bursts and no grouping on screen (KDE: `GroupDisabled`).
- **A replace while shown** updates the card in place (same position), restarts its timer; a replace of an
  **expired** notification updates it silently in history and does **not** bring a card back.
- **When the history opens**, the cards stay and move out of its way (as KDE's).
- **After the timeout (owner, M4):** the card slides out and is gone. A timeout keeps it in history (soft or hard,
  section 4); a close (X, middle click) keeps it too, marked dismissed (owner override; KDE removes it); an action /
  reply or the app's own `CloseNotification` removes it, as KDE (section 8.2).

## 7. History, the bell and DND

- **The store** (in memory, as KDE's): at most **1000** notifications; when the 1000th arrives the **oldest 500 are
  dropped at once**, with no close signal to the apps. Plasma keeps no history on disk.
- **Our addition (N4):** a file `$XDG_STATE_HOME/normandy-shell/notifications.hist` (0600) that mirrors what the
  history shows, so it survives a restart; app, time, summary, body, urgency, URLs, read flag; no images (N11); 30
  days. A notification removed from the history (reason 3, or Clear) is removed from the file too.
- **Close keeps the entry** (**owner override, differs from KDE**: KDE removes a notification closed with reason 2
  from its store and history, research 3.2): X / middle click set **dismissed-by-user** (and read) in our store; the
  app still gets reason 2. Only **Clear** in the history panel (Clear all, or one group / entry) removes entries.
- **What the history shows** (KDE's history instance, research 3.3-3.4, 5):
  - every notification still in the store: active, expired (soft or hard), minimised, and **dismissed by user**
    (owner override); those removed by reason 3 or Clear are gone;
  - **not** those blacklisted with `ShowInHistory=false`, read through the **KConfig cascade**:
    `/etc/xdg/plasmanotifyrc` sets it for vlc, Klipper, DrKonqi, the `libnotificationmanager` service (the DND
    summary) and **`@other`**; your file adds Discover;
  - **`@other`** = a notification with no desktop entry that is not configurable. So a bare `notify-send` **never
    reaches the history** by default;
  - urgencies Critical and Normal; Low only with `LowPriorityHistory` (yours is true);
  - **transient** notifications **are kept** (transient only changes the timeout outcome to hard);
  - a notification that **arrived during DND** bypasses the history blacklist and the urgency filter (its own flag,
    not "DND is on now").
- **History panel:** opened from the bell; **NOT the card art** (owner, 2026-11-22: "keep it simple as is with
  kde's default"): a plain KDE-like list in the user's KDE colours and font — a header with the Do-not-disturb switch
  and a clear-all button, then per app: icon, name, relative time, configure and close buttons, bold summary, body,
  image, KDE's indented entries and thin separators, a scrollbar — in its own module so it is replaceable; grouped by app (app name +
  desktop entry + origin). A collapsed group shows its **newest 2**, plus every unread one newer than "last read",
  plus running jobs; the rest behind the group's expand control. Live actions while the sender is still connected.
  Opening it marks every row read and closes the DND summary; closing it sets "last read" to now and collapses the
  groups. Header: DND toggle (1 h / until tomorrow / off) and Clear all.
- **Bell** (`panel/src/bar.rs:116, :171, :503, :975`): KDE's **unread** count in the battery-style pill, capped at
  99, and a DND glyph. Unread = in the history, **not active** (expired, or arrived during DND), not read, newer than
  "last read"; a **dismissed-by-user** entry never counts (closing it marks it read). So it **rises when a card expires, not when it arrives**, and falls on hover, when the history opens,
  and when "last read" moves on as it closes (we count each row's own state, not KDE's counter quirk). Left click
  opens the history; its menu (`panel/src/menus.rs:259-262`) gains "Clear All Notifications" and "Do not disturb"
  while our service runs.
- **DND is on** when any of these hold (research 4.9):
  - manual: `[DoNotDisturb] Until` in the future (shared with Plasma, N7);
  - **any** app holds an `Inhibit`;
  - `WhenFullscreen` (default true) and the **focused window is fullscreen**: global, not per monitor (needs the
    window report; panels plan A2);
  - `WhenScreensMirrored` (default true) and the screens are mirrored.
  The `Inhibited` property mirrors this overall flag.
- **In DND** only these get cards: critical (when `CriticalInDndMode`, default true), apps whitelisted with
  `ShowPopupsInDndMode` (`/etc/xdg` sets Spectacle and PowerDevil), and `x-kde-user-action-feedback` ones. Every
  notification is tagged "added during DND" when it arrives (a replace re-reads the flag).
- **When DND ends:** set `Inhibited` false first; then soft-expire the tagged notifications that are unread, not
  expired and at or above the history threshold (Low when `LowPriorityHistory`, else Normal), so they do not pop up
  late; if there were any, send **one** transient summary notification ("n notifications while in Do not disturb")
  whose action opens the history. We do not copy KDE's low-urgency late-popup quirk.
- **Card filters outside DND** (KDE's popup instance): Normal and Critical; Low only with `LowPriorityPopups`
  (default true); apps or services with `ShowPopups=false` get no card (your Discover); expired and minimised ones
  never get one.

## 8. The server (D-Bus)

### 8.1 Facts
- **F1** plasmashell owns `org.freedesktop.Notifications`, `org.kde.JobViewServer`, `org.kde.kuiserver` and the
  portal backend `org.freedesktop.impl.portal.desktop.plasmanotify`. Its fdo object offers `Notify`,
  `CloseNotification`, `GetCapabilities`, `GetServerInformation`, the KDE extensions `Inhibit` / `UnInhibit` /
  `Inhibited`, the signals `NotificationClosed`, `ActionInvoked`, `ActivationToken`, `NotificationReplied`, and
  `org.kde.NotificationManager` (`InvokeAction`, `RegisterWatcher`, `UnRegisterWatcher`). Confirmed from the interface
  XMLs (research 1.6); there is no `ListInhibitors`.
- **F2** (confirmed, research 1.1) plasmashell registers these names as the "D-Bus master": replace-existing +
  do-not-allow-replacement (`lnm/server_p.cpp:92-109`, `shell/main.cpp:187-188`), in a single `init()` that is never
  retried. So we cannot get the names while it runs; if we own them *without* allowing replacement, a plasmashell
  started after us fails only its notification part. A **non-master** instance (e.g. `plasmawindowed`, B0) registers
  **allowing replacement**, so a later plasmashell replaces it. Whether plasmashell's request fails at once or queues
  behind ours is Qt flag behaviour, still for T0.
- **F3** (confirmed by `/usr/share/dbus-1/services/org.kde.plasma.Notifications.service`) a `Notify` sent while
  nobody owns the name is D-Bus-activated into `plasma_waitforname` (waits for plasmashell): keep switch-over gaps
  short. This holds on a private `dbus-run-session` bus too, so tests wait for our name before the first `Notify`.
- **F5/F6** the hints KDE reads (research 2.2): `x-kde-appname`, `desktop-entry`, `x-kde-display-appname`,
  `x-kde-origin-name`, `x-kde-eventId`, `urgency` (critical = timeout 0), `resident`, `transient`,
  `x-kde-user-action-feedback`, `x-kde-urls`, `x-kde-reply-placeholder-text`, `x-kde-reply-submit-button-text`,
  `x-kde-reply-submit-button-icon-name`, `category`, images (`image-data` > `image_data` > `icon_data` >
  `image-path` > `image_path`), and for the card `sound-file` / `sound-name` / `suppress-sound`. Special actions
  `default`, `settings`, `inline-reply`. `x-kde-skipGrouping` is sent by KNotification but ignored by KDE; we ignore
  it too.
- **F7 capabilities** (research 1.6, 7): **KNotification asks once per app process and caches the answer for the
  process's life.** So we advertise **Plasma's list from the first live takeover**: body, body-hyperlinks,
  body-markup, body-images, icon-static, actions, persistence, inline-reply, x-kde-urls, x-kde-origin-name,
  x-kde-display-appname, inhibitions. (Without `body-markup` KNotification strips formatting; without `actions` it
  sends no actions.) A smaller list is only ever used in private-bus tests. **2026-11-24 (owner):** `body-hyperlinks`
  is advertised again (the card and the history panel open body links), and `sound` is removed: sounds are not built,
  and without the capability KNotification apps play their own event sounds.
- **F9** Plasma's per-app and DND settings live in `plasmanotifyrc`, read as the **KConfig cascade**
  (`/etc/xdg/plasmanotifyrc`, then `~/.config/plasmanotifyrc`) over the kcfg defaults (research 5); read-only for us
  except `Until` (N7).
- **F10/F11** job progress (research 6): `org.kde.JobViewServer` **V2 and V3** only (V1 is a TODO in KDE);
  `kuiserver`'s `registerService` is defunct (returns an error); a job appears only after **500 ms** (50 ms with the
  `immediate` hint); `transient` honoured; a finished job is the **same card changing state** (success -> normal
  timeout, error -> persistent), and a **cancelled or transient-success job is removed silently**; Cancel
  force-finishes after 2 s if the app does not answer; an app that leaves fails its unfinished jobs. Without these
  names, KIO apps fall back to their own progress dialogs, so copy progress is never lost, only plainer.
- **F12** Flatpak notifications come through the portal backend, not `Notify`.

### 8.2 The rules the server follows (KDE's, research 1-3)
- **IDs:** a counter from 1 that only goes up; never reused in a session. A `replaces_id > 0` is used **as given**,
  without checking that it exists or belongs to the caller; an **unknown** one becomes a new notification with that
  ID.
- **Replace:** the stored notification is overwritten in place and keeps its creation time, expired, minimised and
  read flags; `updated` = now; "added during DND" is re-read. A replace of an expired notification updates history
  only (no card). A replace of a **dismissed-by-user** entry (kept only because of owner override M14) is treated as
  KDE would see it, an unknown ID: the kept entry is dropped and a **new** notification with that ID is shown (so a
  fixed-ID sender such as `notify-send -r 42` is not silenced by one X).
- **Duplicate refusal:** compared with the **last accepted notification only**. Refused when app name, summary, body,
  desktop entry, event ID, action names, icon and URLs are all equal **and** it came less than **1000 ms** later;
  answered with the D-Bus error **`org.freedesktop.Notifications.Error.ExcessNotificationGeneration`** (not a silent
  0). Checked before the replace/add branch, so **replacements are refused too**.
- **Hints** as F5, **actions** in pairs (an odd-length list gives no actions at all): the first `default` is the
  click, the first `settings` the Configure button, the first `inline-reply` the reply action; the rest, in order,
  are buttons.
- **Body sanitising** (research 2.5): newlines become `<br/>`, whitespace runs collapse, repeated breaks collapse,
  stray `&` `<` `>` are escaped; only b, i, u, a (href only), img (src only for a local file under 40 MB; alt kept),
  br, table, tr, td survive; `&apos;` becomes `'`. The raw body is kept too.
- **Images** (research 2.2): raw image data refused when either side is 2048 or more, or not 8-bit RGB/RGBA, and
  scaled to at most 256 x 256; `image-path` loads local paths or `file://` only (remote URLs refused), anything else
  is a theme icon name.
- **Identity order** (research 1.2 #5, 2.2): `x-kde-display-appname` wins; else `app_name`; the desktop entry's name
  replaces `app_name` only when that is empty (or the event is the default `plasma_workspace` one); last, the PID
  fallbacks (`/proc/<pid>/root/.flatpak-info`, `BAMF_DESKTOP_FILE_HINT`, the process name). The app icon comes from
  the desktop entry, or from `app_icon` when an image hint was decoded.
- **Close reasons** (Expired 1, DismissedByUser 2, Revoked 3; research 1.4-1.5, 4.6):

  | Event | Sent to the app, in order | History |
  |---|---|---|
  | card timeout, no actions or `transient` (and not resident) | `NotificationClosed(id, 1)` | kept, expired, actions stripped |
  | card timeout, has actions and not transient, or resident | **nothing** ("expired locally") | kept, actions live |
  | safety timer | `NotificationClosed(id, 1)`, always | kept, expired, actions stripped |
  | X, middle click | `NotificationClosed(id, 2)` | **kept, dismissed by user, read** (owner override; KDE removes it) |
  | Clear (history panel) | `NotificationClosed(id, 2)` unless the app was already told (dismissed by user, or hard-expired); so a live or soft-expired one gets 2 (KDE's clear sends 2 for every row it removes) | removed |
  | default action or a button (not resident) | `ActivationToken(id, token)`, `ActionInvoked(id, key)`, `NotificationClosed(id, 3)` | removed |
  | reply sent (not resident) | targeted `NotificationReplied(id, text)` to the sender only, `NotificationClosed(id, 3)`; **no** `ActionInvoked` | removed |
  | the same while resident | the action / reply signal only | stays |
  | the app's `CloseNotification(id)` | `NotificationClosed(id, 3)`, **even for an unknown ID** (no error) | removed |
  | `org.kde.NotificationManager.InvokeAction(id, key)` (watchers) | `ActionInvoked(id, key)` only: no token, no close | unchanged |
  | URL chip opened | non-resident: `NotificationClosed(id, 2)`; resident: nothing | removed / kept |
  | Configure | `ActionInvoked(id, "settings")` with no close, or System Settings opens | unchanged |

- **The activation token** comes **before** `ActionInvoked` (KNotification relies on the order): an xdg-activation
  token for the app's desktop entry, asked from the compositor by the card process.
- **Sender watch:** for notifications with actions, the sender's bus name is watched; when it leaves, they **lose
  all their actions**.
- **`Inhibit(desktop_entry, reason, hints)`** returns a cookie that only counts up (InvalidArgs when no name can be
  found); `UnInhibit(cookie)` removes one; all of a sender's cookies go when it leaves the bus.
- **`GetServerInformation`** = ("Normandy", "normandy-shell", version, "1.3"). Plasma says "1.2"; nothing in KDE
  depends on it.

### 8.3 Process and files
- **A separate process** `normandy-notify` (crate `notify/`), not inside the HUD, though it draws like the HUD
  (decision N2): the HUD is restarted often, and a restart must never drop live notifications or free the fdo name
  (F2/F3). The shared art and motion come through `common/`. Later it can be hosted by `normandy-host`.
- The binary owns **one** name, given by `--bus-name` (default `io.github.terminus_star.NormandyNotify.Test`), requested with
  do-not-queue and without allowing replacement; it **refuses** `org.freedesktop.Notifications` unless
  `--takeover` is given, and exits if the name is taken or its bus connection closes. The guard name
  `io.github.terminus_star.NormandyNotifyService` comes with the takeover tools (S8).
- Control interface `io.github.terminus_star.NormandyNotify` at `/io/github/terminus_star/NormandyNotify` (`Dump` from S1a; later
  `UnreadCount`, `Dnd`, `ToggleHistory`, `SetDnd`, `ClearAll`, `ClearApp`); test-only methods behind
  `NORMANDY_NOTIFY_TEST`, as `panel/src/lib.rs:26-28`, on their own interface `io.github.terminus_star.NormandyNotify.Test`.
- `notify/src/`: `spec.rs` (hints, images, markup, timeouts, identity; pure), `model.rs` (the store: IDs, replace,
  duplicate refusal, close reasons, expired-locally state, safety-timer deadlines, the 1000/500 cap; pure, given
  "now"), `server.rs` (the fdo + KDE objects, gio, the real timers), `control.rs`, `history.rs`, `dnd.rs`, `jobs.rs`,
  `portal.rs`, `watcher.rs` (shadow-mode client), `card.rs` (the media-card drawing of section 3, using
  `common::hud_art`), `cards.rs` (windows, the 3 slots, the waiting rule, the shared `common::popup` spring),
  `main.rs`.
- **Headless (`--headless`)**: no windows; prints one line per event to stdout (`ADD id`, `REPLACE id`,
  `CLOSE id reason`, `ACTION id key`, `REPLY id`), for tests only. No message text outside these test runs (R8).

## 9. Steps

| Step | Size | What | Done when |
|---|---|---|---|
| **S1a** headless server | M | `notify/` crate (lib `normandy_notify`, bin `normandy-notify`), no windows: `spec.rs`, `model.rs`, `server.rs` (fdo `Notify` / `CloseNotification` / `GetCapabilities` / `GetServerInformation` / `Inhibit` / `UnInhibit` / `Inhibited` and the signals; KDE `InvokeAction`), `control.rs` (`Dump`; test methods), `main.rs` (`--bus-name`, `--takeover`, `--headless`). The rules of 8.2 and section 4's timeout rule and safety timer; the full capability list (F7) | unit tests (no bus) for every rule, each citing its research section; an `#[ignore]` private-bus test (own `dbus-daemon`, real name on that bus, gio client); `scripts/notify-private-bus.sh` (`dbus-run-session`, `notify-send` / `gdbus`); the real session bus untouched |
| **S1b** the card, as PNGs (**built 2026-11-22, awaiting your review**: `common/src/hud_art.rs`, `notify/src/card.rs` with both shapes for M18, `notify/src/motion.rs`, previews from `cargo test --release -p normandy-notify render_previews -- --ignored` in `scratch/notify/`; file chips not drawn yet) | M | first the art helpers to `common/src/hud_art.rs` (HUD unchanged); then `card.rs`: section 3 in both styles. `#[ignore]` render tests write `scratch/notify/*.png`: plain; with image and 3 actions; long body; the timeout line at 100 / 60 / 10 / 3 % (both directions until M5 is answered); the line frozen on hover; critical with the rim; reply field; job at 40 %; file chips | you review the PNGs next to the media widget |
| **T0** spikes (with you present) | S | (a) F2's open question (fail or queue) on a private bus, then once live; (b) B0 `plasmawindowed` as the emergency stopgap | a written report in this doc |
| **S2** shadow mode (**built 2026-11-22, awaiting your review**: `normandy-notify --shadow`, `notify/src/watcher.rs`, `history.rs`, `settings.rs`, the interface in `notify/dbus/io.github.terminus_star.NormandyNotify.xml`, formats in `notify/README.md`, the bell's pill and "Clear All Notifications" in the panel; private-bus test `notify/tests/shadow_bus.rs`; live run `scratch/notify-s2-live.sh`: count 0 -> 1 after Plasma's popup expired, RegisterWatcher / UnRegisterWatcher seen, plasmashell untouched) | M | on the real bus, plasmashell still the server: watch notifications through `RegisterWatcher`, fill history, serve the bell count; Plasma's popups still show | the bell count rises **after** Plasma's popup times out, for `notify-send -h string:desktop-entry:<a real app>` (a bare `notify-send` is `@other`, never in history); note that a soft expiry sends nothing, so shadow mode cannot see it |
| **S2b** shared motion (**done 2026-11-22**: `common/src/spring.rs`, one copy; the HUD's `Style::Kde` and `notify/src/motion.rs`'s `kde_*` (re-exports) use it; `Frame` / `Tuning` stayed in the HUD, the cards use neither; HUD tests unchanged and green, the classic preview's 595 PNGs pixel-identical before / after, HUD restarted) | S | `Style::Kde`'s spring maths to `common/src/spring.rs` (not `PauseWatch`, not `Sddm`, not `Frame` / `Tuning`) | HUD tests unchanged and green; HUD restarted by absolute path and moves the same |
| **S3** live cards (**built 2026-11-22, awaiting your live check**: `notify/src/cards.rs` (GTK glue) with the pure `cards/layout.rs` (slots, capacity per output, the plan of who shows, the glide) and `cards/timer.rs` (the card timer); `notify/src/frontend.rs` (`Backend`, the frontend API mirroring the D-Bus methods); new public methods `Dismiss`, `InvokeAction(u,s,s)`, `CardShown`, `CardTimeout`, `CardGone`, `MarkRead`, `UpdateWindows` and the `card_timeout` key in `dbus/io.github.terminus_star.NormandyNotify.xml`; `[Cards]` keys in notify.conf; `card::hit_at`; demo `scratch/notify-s3-demo.sh` on a private bus with the real display. Deviations: fullscreen made a card rule (the task's), fed by `UpdateWindows` but not wired to the KWin script yet; the Reply button and the reply field wait for S4; a critical card jumps the queue but does not push a shown card off; namespace `notification` by default, as the HUD's pop-up (`[Cards] Namespace`; whether KWin's own sliding effect stacks on our spring is unverified)) | M | `cards.rs`: windows in the bottom-right slot, KWin's spring (M1), the card timer of section 4 (hover pauses with the line frozen, continues on leave; a replace refills), the safety-timer hand-over, click / middle click / X / actions, the stack of 3 in KDE's order (M3), the waiting rule; shown live through the private-bus trick or in shadow mode with `compare` | your live check: the media card's look, KDE's slide, no focus stolen, animation speed 0 = instant |
| **S4** history panel, reply, URLs, critical (**built 2026-11-22, awaiting your live check**: the history panel `notify/src/panel.rs` + pure `panel/view.rs` in KDE's plain look (owner's change the same day), the reply field `cards/reply.rs`, file chips in `card.rs`, critical cards take a slot from a full stack; new public `Reply(u,s)`, `UrlOpened(u,b)`, `Clear(au)`, `HistoryShown(s,i)`, properties `HistoryPanel`, `LastRead`, key `configurable`, `[HistoryPanel] Namespace`; S3 gaps: plasmanotifyrc `ShowPopups` / `LowPriorityPopups` applied to `GetNotifications` (`ShowPopupsInDndMode` read for S5), watch.js pushes to `io.github.terminus_star.NormandyNotify` (checked live: `window_reports=4`), the history saved on every exit path (test kills the bus first). Demo `scratch/notify-s4-demo.sh`. **Not done from this row:** sounds (N12), watcher forwarding, the inline reply from the history panel; clickable links came back 2026-11-24 (when `body-hyperlinks` was advertised again, per F7), and `sound` is no longer advertised (2026-11-24: not built, so apps play their own event sounds). The DND switch in the panel header is drawn but inert (S5)) | M | grouped history from the bell (newest 2 + unread + jobs), the bell's unread rule, inline reply (OnDemand keyboard), file chips (+5 s timeout), critical cards, sounds (N12), the activation token, watcher forwarding | private-bus test: a reply reaches only the sender |
| **S5** DND and Inhibit (**built 2026-11-22, awaiting your live check**: `notify/src/dnd.rs`: manual `[DoNotDisturb] Until` read AND written in KConfig's local DateTime with every other byte of plasmanotifyrc kept, plus KConfig's `ConfigChanged` on `/plasmanotifyrc` (what Plasma's KConfigWatcher reloads on; captured from `kwriteconfig6 --notify`); app Inhibit cookies released when the caller leaves; screen sharing = xdg-desktop-portal-kde's own Inhibit (it reads `WhenScreenSharing` itself), labelled `sharing`; focused-window-fullscreen via a new `UpdateFocus(b)` push in watch.js (active after the tab bar reloads the script); mirrored screens from GDK's monitors (one area containing another, libnotificationmanager's `QRect::contains`); Plasma's switch-off (`revokeInhibitions`); the popup rule in DND (critical with `CriticalInDndMode`, `ShowPopupsInDndMode`, feedback); the end-of-DND soft expiry and one Plasma summary card; a gio FileMonitor on the cascade (history rules re-read too). Interface: `Dnd`, `DndReason`, `DndUntil`, `DndApps`, `SetDnd(b,x)`, `UpdateFocus(b)`, `ToggleHistoryWithToken(s,s)`, `HistoryToggleRequested(s,s)`. History panel: the switch works with Plasma's durations as rows (`common/src/dnd_menu.rs`, from the applet's QML: 1 h, 4 h, this evening 20:00, tomorrow 06:00, Monday 06:00 on Fri/Sat, until manually disabled) and Plasma's reason text. Bell: `notifications-disabled-symbolic`, no pill in DND, a "Do not disturb" toggle in its menu and a middle click (Plasma's bell has no menu row; its middle click is this toggle). Focus fix: the bell's press asks for an activation token and `ToggleHistoryWithToken` hands it to the panel's `present()` (the activation with it is seen in the Wayland trace; that KWin then focuses the panel needs a real click: a D-Bus-only open leaves even the launcher unfocused). Deviation: a card up when DND ends (a critical one) stays and is not counted (KDE expires it unless hovered). Not done: sounds stay unbuilt (N12), so nothing to mute; `NotificationSoundsMuted` is Plasma's own memory flag, not a switch. Demo `scratch/notify-s5-demo.sh`) | M | `dnd.rs`: the four triggers, the DND whitelist, the "added during DND" tag, the end-of-DND soft expiry and summary; `plasmanotifyrc` cascade watch; bell DND glyph and menu rows | table tests; an inhibiting client killed -> inhibition ends |
| **S6** jobs (**critical, required before S8**, owner 2026-11-22; **built 2026-11-22, awaiting your live check**: `notify/src/jobs.rs` (pure: update keys, V2 setters, the state machine, KDE's texts), `jobs/format.rs` (KFormat sizes, speed, time left), `jobs/bus.rs` (`/JobViewServer` with JobViewServer V1 + V2 + kuiserver; per-job `/io/github/terminus_star/NormandyNotify/jobs/<id>` with JobView, JobViewV2, JobViewV3); the names `org.kde.JobViewServer` + `org.kde.kuiserver` only with `--takeover`; job IDs from the notifications' counter (reserved, never replaced); the card (pill row = bar, Pause / Resume + Cancel, no line while running, the X minimises, finished = the same card with Open / Open Containing Folder), the history panel (running jobs on top of their group with the bar), the bell's ring + count; interface: the `job_*` keys, `JobCancel`, `JobSuspend`, `JobResume`, `JobCount`, `JobPercent`, mirrored on `Backend`; `[Jobs] InNotifications` / `PermanentPopups` read. Checked on a private bus with a REAL KIO copy (`scratch/notify-s6-kio.sh`: kioclient as Dolphin; requestView V2, V3 updates, finish; a second copy paused, resumed and cancelled through our methods). Demo `scratch/notify-s6-demo.sh`. Deviations: the X on a FINISHED job keeps it in the history (M14; KDE removes it); a finished one-file job offers only KDE's main button (no "More Options" menu); no Places names in the texts ("~/Docs", not "Documents/Docs"); jobs are not in the history file; no Unity `LauncherEntry` progress for task managers. Still to do: the Dolphin copy live after S8) | M | JobViewServer V2/V3 + kuiserver, the 500 ms delay, the progress card (the pill row as the bar), Pause / Cancel as the buttons, finished = same card | a scripted job client on a private bus; then a Dolphin copy live |
| **S7** portal | S/M | the portal Notification backend (N9) | private-bus calls; one Flatpak live |
| **S8** takeover tools | S | `normandy notify on|off|status`, `systemd/normandy-notify.service`, the guard name, section 11's procedure, the live checklist | the checklist below |
| **S9** docs | S | roadmap, learning notes, safe-to-delete | — |

Order: S1a -> S1b -> T0 -> S2 -> S2b -> S3 -> S4 -> S5 -> S6 -> S7 -> S8 -> S9. Nothing touches plasmashell before
S8.

**Required before the takeover (owner, 2026-11-22):** T0, S2b, S3, S4, S5 **and S6** must all be done before S8
switches plasmashell's notifications off. **S6 (file-copy / job progress) is critical** (owner): the takeover must
not fall back to KIO's own progress dialogs, so our job cards replace Plasma's from the first day. S7 (Flatpak
notifications) may follow the switch if T0 shows plasmashell keeps its portal backend while it runs; otherwise it
joins this list too. Working order (owner chose notifications before the panels): A1 finishes, then S2b -> S3 ->
S4 -> S5 -> S6, then T0 + S8 with the owner present.

**Status 2026-11-30 (plasma route, owner: "go ahead with the plasma engine ... full notification steps in one go"):** S4's inline reply
from the history panel is built (`panel.rs`: a Reply button, a text field, Send); S7 is answered by the engine itself (libnotificationmanager serves
`org.freedesktop.impl.portal.desktop.plasmanotify`; our own backend `notify/src/portal.rs` is a tested spare that nothing routes to: xdg-desktop-portal 1.22 reads
`.portal` files only from `/usr/share/xdg-desktop-portal/portals` or `$XDG_DESKTOP_PORTAL_DIR`, so N9's user override cannot work without root); S8 is `normandy notify on|off|status [--dry-run]` with `systemd/normandy-notify-engine.service` and
`normandy-notify-frontend.service`; N12 sounds work on the plasma route (the engine passes the hints, the cards play them). Details,
assumptions and what was NOT seen: `docs/plan-notify-engine.md` ("Status E2 follow-ups"). The Rust route's tools are unchanged
(`--rust`). T0b is still open.

**Live checklist (S8):** notify-send (all urgencies, `-t 0`, replace, transient); a Dolphin copy with Cancel;
Konsole's notification action raises its window (activation token); KDE Connect inline reply; Chromium / Electron;
a Flatpak app; Configure opens System Settings > Notifications; DND from our bell and from Plasma's agree; a critical
card survives DND; history survives a reboot; `normandy notify off` brings Plasma's back within seconds. Restart the
apps you test after the takeover (F7: they cache capabilities).

## 10. Decisions for you (recommended first)

**Look and motion:**

| # | Decision | Recommended / alternatives |
|---|---|---|
| M1 | Motion | **DECIDED 2026-11-22 (final, after the classic preview in scratch/notify/classic/): KWin's notification spring** (`Style::Kde`: slide spring omega 30, fade spring omega sqrt(2000), critically damped, ~0.27-0.29 s, no overshoot; exit = the same slide in reverse; older cards glide on the same spring), scaled by KDE's animation speed. Code: `common/src/spring.rs` (S2b; shared with the HUD), re-exported as `notify/src/motion.rs` `kde_entry` / `kde_exit` / `kde_push`. Replaces the ME1 motion chosen earlier the same day; the game-derived motions are not used for now |
| M16 | Stack order | **DECIDED 2026-11-22: newest nearest the panel, older pushed up**; critical still first |
| M17 | Colours | **DECIDED 2026-11-22 (final): the classic card's own colours** (the media widget's look, `card::Style::Classic`); the me1 card style and ME1 cyan are not used for now |
| M18 | Shape | **DECIDED 2026-11-22 (final): the classic media card for EVERY notification** (drawn on the media widget's own background, assets/media-background.png; `card-classic-*` / stack-card-classic.png previews). The ME1 strip and every game-sourced look are not used for now (owner: "dont use the game's notifications yet"). Note for S3: check the classic button labels at 4-5 buttons (card-classic-five-actions.png) |
| M2 | Slot | **DECIDED: bottom-right above the panel, near the bell** |
| M3 | Several at once | **DECIDED: a stack of up to 3 cards (growing upward)**; order: see M16 (newest nearest the panel) |
| M4 | After the timeout | **DECIDED: leaves and is gone** (history keeps it after a timeout; an action removes it, as KDE); it leaves with M1's spring slide-out to the right |
| M13 | Hover | **DECIDED (owner override, 2026-11-22): pauses, line frozen, continues when the pointer leaves** (KDE: restart from full, line hidden) |
| M14 | Close (X / middle click) | **DECIDED (owner override, 2026-11-22): reason 2 to the app, entry stays in history as dismissed; only Clear removes** (KDE: removed) |
| M5 | Drain direction of the top line | **DECIDED 2026-11-22, flipped the same day by the owner: toward the RIGHT, like the media widget's volume line** (`Anchor::Right`; the stepped lines at the top right empty last). Earlier choice: toward the left, as KDE |
| M6 | Readout at the top right | **Nothing, as KDE** / seconds left ("5s") |
| M7 | Slide speed settings | **Shared with the HUD in `popup.conf`** / own lines in `notify.conf` |
| M8 | The sleep-button slot | **Configure, as KDE's header button** (shown only when configurable) / mute this app (our addition, not KDE) / nothing |
| M9 | The left strip | **Rim for critical only** (KDE's critical bar; colour amber or KDE's neutral) / unused |
| M10 | No actions | **Empty button row** / dimmed Prev/Play/Next sprites |
| M11 | Notifications beyond the 3 cards | **DECIDED 2026-11-22: a "+N" in the top card's readout** (our addition; KDE has none); they still wait unseen until a card leaves |
| M12 | A 4th+ action (KDE shows all in one row, no overflow menu) | **DECIDED 2026-11-22: all buttons in the row, narrower to fit** (like KDE: nothing in a menu); labels ellipsised when needed |
| M15 | Which other endings keep the history entry (besides X, M14) | **DECIDED 2026-11-22 (owner left it unselected): none, as KDE**: an action, a reply, a URL chip and the app's own close remove it |

**Server:**

| # | Decision | Recommended / alternatives |
|---|---|---|
| N1 | Route | **A, with B0 spiked as the emergency stopgap, B1 in reserve** / B1 / B0 only / B2 |
| N2 | Process | **Separate `normandy-notify`** / inside the HUD / inside the panel |
| N3 | Takeover | **Own the names without allowing replacement** (way back = stop ours, restart plasmashell) / allow replacement |
| N4 | History on disk (our addition; KDE keeps it in memory only) | **Our own line format, 30 days, mirroring the 1000-entry store** / rusqlite (already used by the launcher) / JSON + serde / memory only, as KDE |
| N7 | Manual DND | **Shared with Plasma's `[DoNotDisturb] Until`** / ours only |
| N9 | Flatpak (portal) route | **User override `~/.config/xdg-desktop-portal/kde-portals.conf` -> our own backend** / take the `plasmanotify` name |
| N10 | Clicking a stored entry whose app has quit | **Nothing, as KDE** (its actions were stripped when the sender left) / start or raise the app (our addition) |
| N11 | Images in history | **Not stored** / cached PNGs |
| N12 | Notification sounds | **Play `sound-name` / `sound-file` when a card is created, unless `suppress-sound` or DND, as KDE** (**built 2026-11-29, awaiting your listen**: `notify/src/sound.rs`, libcanberra called directly (owner's choice; LGPL-2.1, the library KDE and GTK already load), theme from kdeglobals `[Sounds] Theme` (`ocean` when unset), played when a card appears, never under DND or with `suppress-sound`, a remote `sound-file` refused; `sound` is advertised again, so apps send hints to us instead of playing their own) / not handled |
| N13 | D-Bus activation override | **None at first (systemd unit)** / a user service file |
| N16 | Config file | **`~/.config/normandy-shell/notify.conf`** (position, max cards, history days) / Plasma's file only |

## 11. Switch-over and the way back

- **Switch-over (S8):** check the owners (`normandy notify status`); stop `plasma-plasmashell.service` for a moment;
  start `normandy-notify --takeover`; start plasmashell again (its notification part then fails, everything else
  comes back; hide its notification applet). Do it with no file copy running.
- **Way back:** `normandy notify off` = stop ours, restart plasmashell (it only registers at start), remove any
  portal / service-file override. Our history file stays, unused.
- **Plasmashell gone for good and ours broken:** `plasmawindowed org.kde.plasma.notifications` (B0, spiked in T0b;
  a later plasmashell replaces it, F2).
- **Crash safety:** systemd restarts ours (`Restart=on-failure`); messages in the gap go to D-Bus activation (F3).

## 12. Risks

- **R1** KNotification caches capabilities per app process (F7): an app started before the takeover keeps Plasma's
  list (or ours, the other way round) until it restarts. Mitigation: advertise the full list from the first takeover;
  restart test apps after switching.
- **R2** whether plasmashell's name request fails at once or queues behind ours is read from code only (F2): T0
  checks it before any takeover.
- **R3** a card is 300 x 130: long bodies are cut to 2-3 lines (the full text is in history); some notifications
  carry more (KDE Connect messages): check in S1b's PNGs whether a taller variant of the art is needed (decision then).
- **R4** the art's licence: `assets/media-background.png` comes from the Rainmeter skin the HUD was derived from and is
  already shipped in the repo; reusing it here changes nothing, but its licence has not been re-checked (unverified).
  The me1 renders stay private as they are.
- **R5** moving code to `common/` touches the HUD (S1b's art helpers, S2b's spring): each is a pure move with the
  HUD's tests as the guard.
- **R6** the media pop-up grabs the arrow keys; cards must not (section 5): a test checks no shortcut is held.
- **R7** inline reply focus on a layer surface (launcher precedent `lib.rs:329`); a reply goes to the sender only.
- **R8** privacy: history holds message text: 0600, no content in logs outside `--headless` test runs.
- **R9** the watcher API used in shadow mode is internal to Plasma and may change; shadow mode is temporary.
- **R10** Flatpak notifications stop when plasmashell stops unless N9 is in place.
- **R11** `scratch/` is not git-ignored: anything put there (e.g. B2) could be added by a careless `git add -A`.
- **R12** a waiting notification (4th+) can be hard-expired by the safety timer before it is ever shown (section 6),
  as in KDE; with 3 cards this is likelier than with KDE's ~15.

## 13. Dependencies

Route A adds none: gtk4, glib/gio, gdk-pixbuf, gtk4-layer-shell, libc and `normandy-common` are all in the workspace
(S1a uses only gio/glib, libc and `normandy-common`). Asked separately if ever needed: rusqlite for N4's alternative
(MIT, already in the workspace), a sound player for N12 (libcanberra through a binding, or `canberra-gtk-play`),
LibNotificationManager for B1 (LGPL).
