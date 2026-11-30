# Plan: more panels (Step 2), live checks (Step 3), system tray

Written 2026-11-21 from a read-only look at the code and the owner's Plasma config (planning agent; saved by the
main session). Nothing is built from this until the owner answers the decisions (D1-D18) and approves each step.
Stop for review after every step. The wlroots task backend stays PLANNED, NOT DONE and is not scheduled.

## 0. Facts the plan rests on

- **C1 libdbusmenu-lxqt is already installed** (0.5.0-1.1, LGPL-2.0-or-later, `/usr/lib/cmake/dbusmenu-lxqt/`):
  `DBusMenuImporter(service, path, …)`, `menu()`, `updateMenu()`, signals `menuUpdated` / `menuReadyToBeShown`,
  virtual `createMenu(parent)` and `iconForName(name)`. Only CMake linking is new.
- **C2 "laptop" and "2nd screen" are Plasma screen indexes**, not connectors. Screen 0 = highest-priority output
  (`kwinoutputconfig.json`). Laptop alone: screen 0 = eDP-1 (359, 421, 424; 473 and 515 absent). Docked: screen 0 =
  the external (359, 421, 424), screen 1 = the laptop (473 top bar, 515 dock). Bind panels to the output order
  (`kde_output_order_v1` v1, advertised by KWin), not connector names.
- **C3 421 and 515 differ:** 421 = Kickoff, tasks; 515 = tasks, Pin Panel; different launchers, alignment, length.
- **C4 visibility enum:** 0 Normal, 1 AutoHide, 2 DodgeWindows, 3 WindowsGoBelow. Plasma has no "hidden" flag, so
  "the twin is hidden" is our own key (D3).
- **C5 today's panel vs Plasma:** `panel/src/lib.rs:215` puts 359 on every monitor (Plasma: screen 0 only);
  `panel/src/bar.rs:1028` draws `%d/%m/%y` (Plasma `d/M/yy`). Tray is display-only built-ins (`bar.rs:473`: volume,
  Bluetooth, brightness, network, battery + %, expander), no SNI items; pin and title button drawn but inert
  (`bar.rs:505`); no task manager yet.
- **C6 Step 1 gaps** (`menu/src/tasks.cpp`, `common/src/tasks/mod.rs`): no `is_maximized`, `is_fullscreen`,
  `generic_name`; no view options `groupingAppIdBlacklist`, `groupingLauncherUrlBlacklist`, `filterByRegion` +
  region, `filterMinimized`; screen geometry fixed at `OpenView` (`tasks.cpp:180`, stale on hot-plug); no Move / Keep
  Above / Mute. Minimise-animation geometry is a blocking unknown (`requestPublishDelegateGeometry` publishes relative
  to the helper's own Qt surface): spike A11.

### Plasma panels (from plasmashellrc / appletsrc)

| Panel | Screen | Edge | Thickness | Length | Align / offset | Visibility | Floating |
|---|---|---|---|---|---|---|---|
| 359 main (our `panel/`) | 0 | bottom | 40 | fill | centre | Dodge | no |
| 421 dock | 0 | right | 36 | custom 226-339 | top, offset 127 | Dodge | yes |
| 515 dock | 1 | right | 36 | fit content | centre | Dodge | yes |
| 473 top bar | 1 | top | 30 | fill | centre | Normal (reserves space) | no |
| 424 clock | 0 | bottom | 40 | custom 89-106 | right, offset 53 | WindowsGoBelow | no |

424 sits exactly over 359's clock frame (W-159 … W-53): the clock that stays when 359 dodges away.

Applets (in order):
- **359:** kickoff (`systems-alliance`), separator, activity pager, pager, Pin Panel, separator, Application Title
  Bar (max button), tettegouche, spacer, icontasks (no launchers, current screen only, no minimise on click), spacer,
  separator, panel colorizer, margin, systray (`shownItems=battery`), margin, digital clock (`d/M/yy`, zones Riyadh /
  Local / KL), notifications, margin.
- **421:** kickoff; icontasks (grouped, `groupingAppIdBlacklist=steam_app_431960`, current screen, wheel =
  AdjustVolume, launchers: file manager, browser, Konsole, zapfast, Vesktop, ytm-rs, mpv).
- **515:** icontasks (same keys; launchers: System Settings, file manager, browser, Konsole, a Brave app, Teams for
  Linux, Vesktop); Pin Panel (pinned = WindowsGoBelow, unpinned = Dodge).
- **473:** kickoff, separator, Title Bar (icon + title, fill, max 440, not filtered by screen), separator, spacer,
  icontasks (4 launchers), spacer, separator, margin, KdeControlStation (EXCLUDED), systray, margin, clock
  (`dd/M/yy` beside the time), notifications, Title Bar (min / max / close), margin.
- **424:** digital clock (`d/M/yy`).

Application Title Bar (GPL-3.0+, behaviour reference only, no code copied) and Pin Panel (MIT) defaults are in the
planning agent's report: title = GenericAppName, double-click maximise, middle close, wheel max/min, drag-move on
maximised; Pin toggles the host panel between unpinned and pinned visibility.

## Part A: Step 2 — the panels and widgets

**Done means:** one `normandy-panel` process draws 359 (screen 0 only, D7), the right dock on every screen, the top
bar on screen 1 and the 424 clock on screen 0. Each new panel is off by default; switched on, it matches its twin
(edge, size, alignment, floating gap, visibility). Widgets work live (task manager, launcher button, Title Bar, Pin,
separators). Hot-plug adds/removes panels within a second. Every step ends with headless `cargo test` green, plus
ignored render tests writing PNGs to `scratch/panels/`.

**Config** `~/.config/normandy-shell/panels.conf` (KConfig-style, `kde_settings::parse_kconfig`, live-reloaded):
groups `[main]`, `[right-dock]`, `[top-bar]`, `[bottom-clock]` with `enabled = off | compare | on`, `screens`,
`visibility`, `pinned_visibility`, `length`, `align`, `offset`, `floating`. `compare` = Overlay layer, zone -1,
always shown, lying over the still-visible twin for screenshots; `on` = twin hidden, real zone and visibility.
Runtime state (pins, pinned) goes to `panel-state.conf`, written by the program. appletsrc is never read at run time
or written.

| Step | Size | What |
|---|---|---|
| A1 | M | Split `bar.rs` into `paint.rs` (drawing helpers) and `icons.rs` (icon cache); 359's measured layout untouched; existing tests and renders unchanged. |
| A2 | M | Task service gaps (C++ + Rust): new row keys, view options (blacklists, filterMinimized, region filter), screen geometry recomputed on hot-plug, `RequestMove` / `ToggleKeepAbove`; README; tests on parsing and options. |
| A3 | S | Output order (`kde_output_order_v1` via the existing raw Wayland reader) → Plasma screen indexes; GDK order fallback; tests on a hand-built event buffer. |
| A4 | M | Generic panel shell: `defs.rs` (PanelDef / WidgetDef presets), `config.rs`, `strip.rs` (pure strip layout: fill / fit / custom, align, offset), `panel.rs` (layer-shell instance per definition × output; zone = thickness only when `on` + Normal, else -1). Tests: each twin's geometry, config parsing, instance planning, zone rule table. |
| A6 | S | Simple widgets: launcher button (ToggleFrom on any edge), separators, margins, spacers, clock (`ClockCfg`: `d/M/yy`, `dd/M/yy` beside time), bell. |
| A5 | M | Visibility state machine (dodge / autohide / below; 200 ms edge dwell, 500 ms hide, KDE animation factor), dodge via a region-filtered task view, Pin widget persisted. |
| A7 | L | Task manager widget: shared TaskSource, one view per instance, pure `cells()` and `click_action()`; ME1 drawing (hover orange, active cyan, running ticks, attention pulse); launchers persisted. |
| A9 | M | Application Title Bar widget: `pick_active`, icon / title / min / max / close, deactivated state, mouse actions. |
| A8 | M | Task right-click menu (Plasma 6.8 subset): jump-list actions, New Window, Move to Desktop, Pin/Unpin, More (Max / Min / Keep Above), Close; via `menu_client`. |
| A10 | M | Make 359's pin and Max button live, add its task region, screen 0 only (D7). |
| A11 | S/M | Spike: minimise-animation icon geometry (helper anchor surface → Plasma window-management protocol from Rust → none). Report before building further. |
| A12 | S | Docs (roadmap, menu README, learning notes, safe-to-delete). |

Order: A0 → A1 → A2 → A3 → A4 → A6 → A5 → A7 → A9 → A8 → A10 → A11 → A12.

**Folded in from the replaceable-parts audit (owner, 2026-11-22; docs/audit-replaceable-parts.md, docs/roadmap.md):**
- **A1** also moves the panel's colours into one shared palette / theme preset (X-6: `theme.conf`, defaults in code,
  overridable), instead of the panel's own copy.
- **A4** reads its panel definitions from `panel.conf` (PNL-1: height, applets, order, icons, per panel) with the
  presets as documented defaults (D4 becomes "presets in code, every key overridable"); the panel subscribes to the
  window report as a documented broadcast interface (X-3 / TAB-2) instead of being one of watch.js's named sinks;
  and it registers through one `Module` trait / component registry shared with `normandy-host`, the HUD and
  `normandy` (X-5 / HOST-1).

- **Status A1: built 2026-11-22.** `panel/src/bar.rs` (1668 lines) split into `bar.rs` (layout, hit-testing, state,
  D-Bus wiring, the bar's `draw` composition, which still strokes the separators itself; 1366 lines with its tests),
  `paint.rs` (glass floor, selection bar, idle cell, clock frame + clock text, pill, `blit` / `draw_tinted`, the tooltip's `Tip`,
  `build_tip`, `draw_tip`; 310) and `icons.rs` (`IconCache`: KDE's icon theme in the bar's own `gtk::IconTheme` and the
  pixbuf cache; 51). X-6 palette: `common/src/theme.rs` (`Palette`, 29 `[Colors]` keys, defaults = the old literals,
  overridable from `$XDG_CONFIG_HOME/normandy-shell/theme.conf`, bad lines ignored with a log line; keys documented in
  theme/README.md "Shell palette: theme.conf"). The panel reads it once at start (no live reload). Every colour literal
  in the panel's drawing now comes from it (the test-only preview backdrop stays a literal). Proof: the four preview
  PNGs (`me1_preview`: clock, highlight, tip; `tooltip_preview`) are byte-identical before / after the split and after
  the palette (`scratch/panel-backup/a1/compare.py`). Not render-covered: the glass floor, separators, pill and icon
  tints (`draw` needs a display); their arithmetic is the same division as before and a test pins every default.
  `tooltip_preview` now writes `scratch/panel-me1/tooltip-preview.png` (it failed on a missing `panel/scratch/`).
- **Follow-ups (X-6, not done in A1): switch the other copies of the palette to `theme::Palette`.** Line numbers as of
  2026-11-22: HUD `src/lib.rs:166-171` (`MEDIA_*` colours), `:514-521` (`COLOR_BAR`, `COLOR_FONT`, `COLOR_ROUND`,
  `COLOR_DARK`, `COLOR_DOWNLOAD`), `src/style_me1.rs:24-43` (ME1 style constants) plus literals at `:500`, `:504`,
  `:617-619`, `:816`; tab bar `tab-indicator/src/lib.rs:53-56` (`COLOR_*`, under edit by another session, lines may
  move); notification cards `notify/src/card.rs:66-81` (`C_*`, `M_*`) plus `:499-501`; launcher
  `launcher/src/view.rs:41-52` (`TEXT_*`, `BTN_TEXT*`) plus `hex(...)` / `set_source_rgb` literals (e.g. `:2841`,
  `:2977`, not checked one by one). Not palette copies (checked): the `set_source_rgb` literals in
  `launcher/src/lib.rs:5070`-`:6011` are test-only preview backdrops (`#[ignore]` render tests), and
  `desktop/src/surface.rs:557-576` is a white debug outline and a black / white label shadow, so the audit's "4 in
  desktop" can drop out of X-6 unless the desktop gets a themed look. Many are the same colours under other names (e.g. `label`
  #99cccc = `style_me1::LABEL` = `card::M_LABEL`; `hover_outline` #ff9c5b = `style_me1::HOVER` = `card::M_HOVER` =
  `COLOR_DOWNLOAD`; `pill_track` / `pill_rim` = `TRACK` / `TRACK_RIM` = `M_TRACK` / `M_TRACK_RIM`; `icon_ink` #ccffff =
  `COLOR_FONT` = `C_FONT`), so the next step should first name the shared roles, then add each crate's own keys.
  Also open: live reload of theme.conf, a system fallback (`$XDG_CONFIG_DIRS`) and presets (audit 17.2 / 17.3).

- **Status A2: built 2026-11-22.** normandy-menu (`menu/src/tasks.{h,cpp}`): row keys `generic_name`, `is_maximized`,
  `is_fullscreen`, `is_keep_above`; options `groupingAppIdBlacklist`, `groupingLauncherUrlBlacklist`,
  `filterMinimized`, `filterByRegion` + `region` (ai, relative to the view's output); new `UpdateView` (options in
  place), `ToggleKeepAbove`, `RequestMove`; screen / region geometry recomputed on output add / remove / move.
  Rust: `Task`, `ViewOptions` (+ `RegionFilter`, `Rect`, `changes_since`), `TaskAction::{ToggleKeepAbove, Move}`,
  `TaskSource::update_view`; `group::group_by_app_except` (blacklists). README updated. Live probe: new keys present on
  real windows, `UpdateView` region change 5 → 0 rows. Hot-plug path not exercised live (no monitor to plug).
- **Status A3: built 2026-11-29, awaiting your review.** `common/src/tasks/registry.rs` binds `kde_output_order_v1` (`bind_request`,
  `parse_order_event`, `output_order`; the protocol file is kept in `docs/protocols/kde-output-order-v1.xml`, events `output(string)` = 0 and `done`
  = 1, request `destroy` = 0) on a connection of its own and reads the first list; `common/src/screens.rs`: `plasma_order(&gdk)` (KWin's order for
  the monitors GDK has, then GDK-only ones; GDK's order when KWin gives none), `screen_index`, `gdk_connectors`; dev tool
  `cargo run --release -p normandy-common --bin print_screens`. Tests: the wire format and a fake compositor over a socket pair with hand-built
  bytes (the list, no such global, no list), and the merge rules. **Live (read-only, 2026-11-29): KWin advertises it and answers `["eDP-1"]`;
  only one screen is connected, so the two-monitor order (external = screen 0) is not yet seen.**
- **Status A4: built 2026-11-29, awaiting your review.** `panel/src/defs.rs` (PanelDef, enums, the four presets: `main` 359, `right-dock`
  421/515, `top-bar` 473, `bottom-clock` 424), `config.rs` (`~/.config/normandy-shell/panels.conf` over the presets, reuses `parse_kconfig`; keys
  `enabled screens edge thickness length align offset floating visibility`), `strip.rs` (pure geometry + layer-shell anchors/margins + the zone
  rule), `panel.rs` (`plan`: definitions × Plasma screen numbers from A3; `create_window`: empty ME1 glass layer window), wired into
  `lib.rs::sync_monitors`. **Behaviour change (D7): the main bar is now on screen 0 only.** Other panels are `off` by default. Geometry tests
  assert the rectangles measured in KWin (359 = 0,760 1280x40; 421 = 1228,127 52x322; 424 = 1121,760 106x40). **Not done / not seen:** the new panels'
  windows were not run live (default config makes none); `panels.conf` is read at start and on monitor changes, not watched; for `main` only
  `enabled` and `screens` take effect until A10 (`bar.rs` still places its own window); the 8 px floating gap *along* the length is unverified.
- **Status A6a: built 2026-11-29, awaiting your review** (plan: `docs/plan-a6-widgets.md`). `panel/src/layout.rs` (pure, one axis:
  `Metrics`, `natural`, `content_len`, `place`, `hit`, `rect`, `launcher_anchor`), `panel/src/clockcfg.rs` (`ClockCfg`, `DatePos`, Qt-style
  `format_date`), `defs.rs` `WidgetDef::Clock(ClockCfg)` with 473 `[Launcher, Separator, Spacer, Separator, Margin 8, Clock(dd/M/yy beside),
  Bell, Margin 8]` and 424 `[Clock(d/M/yy below)]`. Nothing draws them yet (A6b); no visible change. 9 new tests (424's 89-106 clamp and
  1121 place, the right dock top to bottom inside its 8 px gap, spacers sharing the leftover, short strips, hit edges, launcher points).
- **Status A6b: built 2026-11-29, awaiting your review and a live look.** `panel/src/widgets.rs` (new: `metrics` with the clock's measured
  text, `draw_widgets`: launcher icon, separators, the clock below (424, the main bar's `draw_clock_text`) or beside (473), the bell copied
  from bar.rs until A10, hover on launcher / clock / bell), `panel/src/panel.rs` (`create_window` gets the `PanelBar`, sizes a Content panel
  to its content, lays slots out at the window's real length, motion + click: launcher `toggle_launcher_from`, bell left = history, middle =
  do not disturb; a clock subscribes to the shared tick and unsubscribes on destroy; `global_rect` takes the real content length),
  `bar.rs` (visibility only, and `toggle_launcher` now calls `toggle_launcher_from`), `lib.rs` (`Running::redraw` also redraws the other
  panels). 53 panel tests. **Not seen on screen yet.**
- **Status A6c: built 2026-11-29, not seen on screen yet.** The main bar's date is `d/M/yy` (via `widgets::clock_texts`, the same formatter
  as the new panels). One clock per screen (owner): `bar::clock_covered_outputs` finds screens where another enabled panel on the main
  bar's edge carries a Clock widget (the clock panel 424 over 359; no id is hardcoded), `sync_monitors` passes them to
  `PanelBar::set_clock_covered`, and the main bar there draws no clock frame, text or clock hover. The clock cell still opens the calendar
  if clicked. 54 panel tests.
- **Status A7 model half: built 2026-11-22** (no drawing, no widget): `common/src/tasks/view.rs` (`shared_source`,
  `TaskView` = one view per widget instance, closed on drop) and `common/src/tasks/cells.rs` (`cells`, `click_action`,
  `wheel_action`, `Behaviour`, `RowShape::{Merged, Flat}`), tests with 359 / 421 / 515 / 473 fixtures from appletsrc.
  Note: appletsrc has `minimizeActiveTaskOnClick=false` on ALL four panels (docks too), and the docks also have
  `showOnlyCurrentDesktop=false`, `wheelSkipMinimized=false`, `groupedTaskVisualization=1`; 359 / 473 keep Plasma's
  defaults (wheel = None). Group click = the textual window list (D8) on all four (Plasma: cycle on 359 / 473,
  tooltip previews on the docks). Open: `io.github.terminus_star.NormandyTasks` has no D-Bus activation file.

### A0 (S): one shared clock for the HUD and the panel (owner, 2026-11-22)
The owner: "the clocks are shared between the hud and the panel, so they dont redraw multiple times seperately".
- **Today:** two separate 1 s timers. The panel's (`panel/src/lib.rs:178-186`) redraws the **whole bar every second**,
  although its clock shows only `%H:%M` (`panel/src/bar.rs:1026`). The HUD's stats timer redraws its clock bar every
  second only because it shows seconds; with `clock_seconds = off` (popup.conf) its clock key changes once a minute
  (`src/lib.rs` `panel_keys`, `clock_key`).
- **What can be shared:** the HUD and the panel draw on different surfaces (and are separate processes unless
  `normandy-host` runs them as modules), so a pixel can't be drawn once for both. Shared are **the tick and the
  "shown time changed" decision**: `common/src/clock.rs`, a `ClockTick`:
  - **one glib timer per process**, armed for the next wall-clock boundary (the next second while any subscriber
    shows seconds, else the next minute + a few ms), re-armed after each fire, so it never drifts and never fires
    in between;
  - subscribers register what they show (`shows_seconds`, 12/24 h, date format) and get a callback only when **their
    displayed text** changes (the HUD's `clock_key` logic moves here and is reused);
  - in `normandy-host` the HUD and panel modules get the **same** `ClockTick` (one timer, one wakeup for both);
  - as separate programs each has its own `ClockTick`, but both fire at the **same boundary**, so their redraws land in
    the same compositor frame instead of at two random offsets;
  - also re-checked on resume from sleep and on a timezone / 12-24 h change (`kde_settings` watch), so a clock is
    never a minute stale.
- **Panel:** its 1 s timer goes; the clock rect alone is redrawn on a minute change (not the whole bar: the bar's
  other parts keep their own event-driven redraws). The HUD's clock bar uses the same subscription instead of the
  stats timer (CPU/memory panels keep their 1 s stats timer and drawn keys).
- **Tests:** pure `next_boundary(now, shows_seconds)` (59.999 s → next minute; DST and timezone jumps), subscriber
  callbacks only on text change, one timer for two subscribers in one process.
- **Saving (estimate):** the panel goes from 60 full-bar repaints a minute to 1 clock-rect repaint; the HUD's clock
  from 60 to 1 when seconds are off; timer wakeups shared in the host.
- **Status: done 2026-11-22.** `common/src/clock.rs` (`ClockTick::shared`, `ClockFace`, `next_boundary`). Resume is
  caught by logind's `PrepareForSleep(false)`, the timezone by a monitor on /etc/localtime, and 12/24 h by the
  panel's `set_face` when KDE's settings change. Deviation: the panel repaints its whole bar once a minute, not
  the clock rect alone. Each bar is one DrawingArea, and GTK 4 has no partial invalidation. With `clock_seconds` on, the
  HUD's clock tick and its stats timer are two wakeups a second, at different phases.

## Part B: Step 3 — live checks

Before: back up `plasma-org.kde.plasma.desktop-appletsrc` and `plasmashellrc`; note each twin's visibility (359
Dodge, 421 Dodge, 424 WindowsGoBelow, 473 Always Visible, 515 Dodge); never use plasmashell evaluateScript.

Per panel: (1) `enabled = compare`, paired screenshots by toggling; (2) set the twin to Auto Hide in Edit Mode
(reversible), set ours to `on`.

Checklist highlights:
- **Right dock (vs 421 / 515):** width 36 and floating gap; length / offset; icon size and spacing; launcher order;
  running and active indicators; click raise / no minimise; middle = new window; groups (D8); wheel (D10); menu
  subset; pins survive restart; dodge with a maximised window and edge reveal (incl. the docked laptop's inner edge);
  Pin toggle persisted; hot-plug moves the dock within a second.
- **Top bar (vs 473):** 30 px, workarea shrinks by exactly 30; element order; title = generic name, max 440,
  follows the active window on any screen; buttons act on this screen's active window; mouse actions; tasks of this
  screen with its 4 launchers; clock `dd/M/yy` beside the time.
- **Bottom clock (vs 424):** exactly over 359's clock frame, visible while 359 is dodged, no reserved space.
- **359 after A10:** screen 0 only, tasks in the middle, Max works, Pin toggles dodge / normal.
- **All:** menus and the launcher open on the right output; animation speed 0 makes slides instant; no panel takes
  keyboard focus; fullscreen video covers them.

Switching back: our panel `enabled = off` (or stop it); restore the twin's visibility in Edit Mode; if plasmashell
misbehaves, stop `plasma-plasmashell`, restore the two backed-up files, start it again.

## Part C: Tray

**Done means:** 359 and 473 (D14) show the SNI items registered at kded's `org.kde.StatusNotifierWatcher` next to
the built-ins. Left = Activate (or the menu when ItemIsMenu), middle = SecondaryActivate, wheel = Scroll; right =
the app's dbusmenu as a Kvantum QMenu from normandy-menu (fallback `ContextMenu`). Passive/hidden items go to an
overflow popup. Live add/remove; survives a kded restart. Our own gio host (no tokio, no Astal).

- **Status C1 + C2: built 2026-11-22.** `common/src/tray/mod.rs` (ItemAddress, TrayItem, Pixmap, Icon/IconSource,
  ToolTip, PropGroup/Groups; 9 tests), `common/src/tray/host.rs` (Host with connect/items/activate/secondary_activate/
  scroll/context_menu; refetch = one GetAll 50 ms after the first `New*` signal, `Changed` carries the groups that
  differ; 2 tests), `common/src/bin/print_tray.rs`. Live read-only run: 7 items, all loaded, Plasma's host untouched,
  our name released at exit. Not yet seen live: a property change and a kded restart. Open: Scroll delta units and
  orientation as Plasma sends them; which items lack Activate (unverified; C3 falls back to the menu on an error).

| Step | Size | What |
|---|---|---|
| C1 | M | `common/src/tray/mod.rs`: pure SNI model (addresses, TrayItem from GetAll, ARGB32 pixmaps → RGBA, tooltips); tests. |
| C2 | M | `common/src/tray/host.rs`: register a host, follow items and the watcher (re-register on kded restart), coalesced property refetch; `print_tray` dev binary. |
| C3 | M | `panel/src/tray_widget.rs`: built-ins + SNI merged; per-entry bar / popup / hidden in `panel-state.conf`; defaults from Plasma's shown/hidden lists. |
| C4 | M | normandy-menu `PopupDBusMenu(...)` with a `DBusMenuImporter` subclass (menu parented to the layer overlay, IconThemePath icons); Rust `popup_dbusmenu`. |
| C5 | S | xdg-activation token passed to the item before clicks (`ProvideXdgActivationToken`), from GTK (D16). |
| C6 | M | Overflow popup (ME1 layer-shell grid, D17). |
| C7 | M | Optional: built-in applets' middle-click and wheel actions (mute, Bluetooth, Night Light, Airplane Mode, power profile). |
| C8 | S | Tray on 473 and docs. |

## Decisions (recommended first)

**Answered by the owner (2026-11-21):** D1 = one process for all panels; D2 = **one shared pin list** (both right
docks get the same widgets — launcher button, tasks, pin — and the same pinned launchers; differs from Plasma's two
lists); D3 = manual `enabled = off / compare / on` key; D7 = the main bar on screen 0 only, as Plasma. The others are
still open (recommended option assumed until answered).

| # | Decision | Recommended / alternatives |
|---|---|---|
| D1 | Process model | **One process for all panels** / one per panel |
| D2 | Right-dock definition | **Shared `[launcher, tasks, pin]`, fit-centred**; DECIDED 2026-11-22: the shared pin list starts as **421's** (file manager, browser, Konsole, ZapFast, Vesktop, ytm-rs, mpv) |
| D3 | Knowing the twin is hidden | **Manual `enabled = off/compare/on`** / auto-detect via the KWin script |
| D4 | Widget lists | **Code presets; config only enabled/screens/visibility/length** / full lists in config |
| D5 | First pins | **Copy appletsrc lists into code, then our state file** / read appletsrc until ours exists |
| D6 | Task grouping | **By app as Plasma, with the steam blacklist on docks** / none |
| D7 | 359 on every monitor | **Screen 0 only, as Plasma** / all monitors (today) |
| D8 | Click on a group | **DECIDED 2026-11-22: cycle on the main bar 359 and the top bar 473 (as Plasma there); the textual window list via normandy-menu on the docks 421 / 515** |
| D9 | Title drag-to-move, task Move | **Defer** / add RequestMove + drag |
| D10 | Wheel on dock tasks | **Per-app volume via pactl** / next-previous window / nothing |
| D11 | Pin Panel | **Toggle visibility ↔ pinned visibility, persisted** / keep shown without changing the zone |
| D12 | 359 date format | **`d/M/yy` as Plasma** / keep `%d/%m/%y` |
| D13 | Clock / bell / tray on 424, 473 | **Reuse 359's widgets; tray in Part C** / leave out for now |
| D14 | Tray hosts | **359 and 473, one shared model** / only 359 |
| D15 | Tray placement defaults | **Plasma's lists copied, then per-entry state** / everything in the bar |
| D16 | Activation token | **GTK AppLaunchContext** / KF6::WindowSystem in the helper |
| D17 | Overflow popup | **Own ME1 layer-shell grid** / QMenu list |
| D18 | If the A11 spike fails | **Accept no icon geometry** / add Rust Wayland crates |

## Dependencies (owner approves each)

| Name | For | Licence | Status |
|---|---|---|---|
| libdbusmenu-lxqt 0.5.0 | C4 | LGPL-2.0-or-later | approved, installed; only linking is new |
| `kde_output_order_v1` via the raw reader | A3 | protocol | no new dependency |
| `pactl` | D10 | — | already used |
| KF6::WindowSystem | only if D16 alt | LGPL-2.0/3.0-only | installed; ask if needed |
| KF6::IconThemes | only if IconThemePath icons fail | LGPL | installed; ask if needed |
| `wayland-client` + `wayland-protocols-plasma` + `gdk4-wayland` | only if D18 alt | MIT | not added |

## Risks

R1 two panels on one edge (zones in mapping order; keep -1 for non-Normal). R2 hot-plugged monitor without a
connector yet. R3 floating gap vs exclusive zone (measure). R4 negative layer-shell margins on KWin unverified. R5
inner shared edges when docked. R6 thumbnails need PipeWire (out of scope). R7 minimise geometry may be impossible
from another process. R8 region-filter update rate while dragging. R9 SNI pixmap byte order, IconThemePath, ayatana
menus, XEmbed via xembedsniproxy. R10 menus need focus (locked session shows nothing). R11 libtaskmanager is internal:
rebuild normandy-menu after Plasma updates. R12 Plasma's auto-hidden twin still reveals underneath. R13 two SNI hosts
coexist by design.
- **Status A7 widget half: built 2026-11-30, awaiting your review and a live look** (panels agent). `panel/src/tasks_widget.rs`
  (`Tasks`: one `TaskView` per panel window, `cells()` laid out for the room the panel gives it, ME1 drawing: hover orange, active
  cyan, a tick per running app (two short ones for a group) on the screen-facing edge, a 600 ms blinking highlight for attention that
  runs only while a window wants it; click / middle / right / Shift via `click_action`, wheel via `wheel_action`, group click =
  window list via normandy-menu on docks and cycle on bars, dock wheel = `pactl` volume of the streams whose
  `application.process.id` is the window's pid). Panel kind comes from the edge (side = dock rules, top / bottom = bar rules).
  Pins: shared per panel id (D2), start as the owner's appletsrc lists (dock = 421's seven, top bar = 473's four, main none), stored in
  `panel-state.conf` `[Launchers]` (`state::{load,save}_launchers`) when the task service reports a change; the same panel on the other
  screen follows. `layout.rs` `Metrics.tasks`, `panel.rs` (`Hooks`, `refresh`: content change moves / resizes a `Content` window and
  updates the launcher's rectangle list, scroll controller, task hover / click), `widgets.rs` (`Pointer`), `icons.rs` (`get_file`),
  `defs.rs` (473 gets `Tasks` between two spacers; two separators stand where the A9 title bar will go), `hide.rs`
  (`hold_while_menu_open`: a menu opened from a panel holds it open, polled every 300 ms only while the menu is up).
  Tests: 83 panel tests (new: behaviour per kind, view options, preset pins, strip length, cell hit, cell rectangle in the floating
  gap, `pactl` stream finder, launcher persistence); clippy clean. **Not done:** tooltips on cells, the attention pulse is a blink,
  no render test (drawing needs a display), the right-click menu is A8, drag to reorder / move, minimise-animation geometry (A11).
  **Live checklist:** 1. `[right-dock] enabled = on` (twin hidden): the 7 pins show, running apps take their pin's place, extra
  windows follow; 2. the dock grows / shrinks with the task count, centred, and the launcher's click-through rectangle follows;
  3. left click activates, a click on the active window does not minimise, middle starts a new instance, Shift + click too; 4. a
  group's click shows the window list (docks) / cycles (bars), a second click closes the list; 5. the wheel over a playing app
  changes its volume (a browser may not match: its child plays the sound); 6. a window asking for attention blinks; 7. with two
  screens, only the screen's own windows show; 8. `top-bar` shows 473's four pins between the spacers; 9. kill and restart
  normandy-menu: the strip refills; 10. pins you change survive a restart (A8 adds the menu entry).
- **Status A9: built 2026-11-30, awaiting your review and a live look** (panels agent). `panel/src/titlebar.rs`: `TitleCfg`
  (`label(440)` = icon + title for the active window of ANY screen; `buttons(min, max, close)` = this screen's window), pure
  `pick_active` (first active window row, never a group / launcher), `label_text` (generic name, else name, else title), `elide`,
  `button_enabled` (from `minimizable` / `maximizable` / `closable`), `button_icon` (maximise becomes restore), `label_click`
  (double click = maximise / restore, middle = close), `label_wheel` (up = maximise, down = minimise); `TitleBar` = its own ungrouped
  `TaskView`, drawing (disabled buttons dim: the deactivated state; no window = nothing on the label) and the actions. `WidgetDef::
  TitleBar(TitleCfg)`; the top bar is now `[Launcher, Sep, Title(440), Sep, Spacer, Tasks, Spacer, Margin, Clock, Bell,
  Buttons(min max close), Margin]`. The title label's length is `min(440, room left after the task strip)`; `layout::Metrics`
  `title` / `title_button`. Tests: 89 panel tests (6 new), clippy clean. **Assumptions:** buttons are `thickness - 6` cells (24 on
  473), 14 px title text, "deactivated" = no active window (dim buttons, empty label). **Not done:** drag-to-move (D9 defers it),
  a right-click menu on the title, the 359 single maximise button (A10).
  **Live checklist:** 1. `[top-bar] enabled = on screens = 0` (or 1): the title shows the active window's generic name with its
  icon, up to 440 px, and follows focus across screens; 2. the buttons act on THIS screen's active window (min / max-restore /
  close), the maximise button turns into restore; 3. with no window active the buttons are dim and do nothing; 4. double click
  on the title maximises / restores; middle click closes; wheel up maximises, down minimises; 5. the title is cut with an
  ellipsis on a narrow panel and the task strip keeps its room.
- **Status A8: built 2026-11-30, awaiting your review and a live look** (panels agent). `panel/src/taskmenu.rs` (pure: `items`,
  `parse` / `id_of`, `parse_jump_actions`, `desktop_id`; reads the jump list from the app's .desktop file) and `tasks_widget.rs`
  (`open_menu`, `run_menu_choice`) show Plasma 6.8's task menu through `menu_client` (normandy-menu): jump-list actions, Open New
  Window, Move to Desktop (All Desktops + "Desktop N", checks), Pin / Unpin to Task Manager, More (Move, Keep Above Others, Maximize,
  Minimize, with checks), Close / Close All. A menu opened from a panel holds it open (`hide.rs::hold_while_menu_open`, A5c's
  `HoldChanged` now sent). **No C++ was needed:** every request already exists in the task service (`Pin`, `MoveToVirtualDesktop`,
  `ToggleKeepAbove`, `RequestMove`...), and a jump action is started from its .desktop `Exec` by GIO (`create_from_commandline`,
  which expands %U etc.; gio-rs has no DesktopAppInfo without the gio-unix crate, so none was added). Tests: 97 panel tests (8 new),
  clippy clean, workspace build without warnings. **Assumptions:** desktops are named "Desktop N" by KWin's order (no names read);
  jump actions have no icons (the .desktop's Icon key is not read); "Move to Activity", "Resize", recent documents are not built (no
  service request / activity statistics). **Live checklist:** 1. right-click a running window on the dock: the menu has the entries
  above; 2. a Pin of an unpinned running app adds it to the dock (and to the other screen's dock) and survives a restart, Unpin removes
  it; 3. Move to Desktop moves the window and the check follows; 4. Keep Above / Maximize / Minimize toggle and show their state; 5. a
  jump action (e.g. the browser's private window) starts; 6. Close closes, "Close All" on a group; 7. a dodging dock does not hide
  while its menu is open and hides ~0.5 s after it closes; 8. with normandy-menu not running, a right click logs once and does nothing.
- **Status A10: built 2026-11-30, awaiting your review and a live look** (panels agent). The main bar 359 (`bar.rs`, layout otherwise
  unchanged) now has: a live **Pin** (`Hit::Pin` -> `PanelVisibility::toggle_pin`; accent colour while pinned; `main` got
  `pinned_visibility = normal`, so Pin switches dodge <-> normal, i.e. reserves its 40 px; saved as `[Pinned] main.0`), a live
  **maximise button** (a `TitleBar` with `TitleCfg::buttons(false, true, false)` acting on THIS screen's active window; the icon turns
  into restore, dim when there is no window), and its **task strip** between the title button and the tray's separator
  (`Layout.tasks`, `tasks_slot`: centred, at most the room; Plasma's spacer-tasks-spacer), with the same cells, clicks, window list
  (cycle on a bar), right-click task menu and pins as the other panels (`[Launchers] main`, none to start with, as 359's appletsrc).
  The bar also gets the A5 visibility: `visibility` / `pinned_visibility` / `enabled = on` in panels.conf now work for `main` (geometry
  keys still do not); with the default `enabled = compare` it never hides and stays the overlay it was. `defs.rs` lists the three live
  widgets in `main.widgets` (documentation of what `bar.rs` makes live; `layout.rs` never lays them out). 359 stays screen 0 only (D7).
  Tests: 98 panel tests (new: tasks room + centring, layout middle), clippy clean, workspace build 0 warnings, workspace tests green.
  **Live checklist:** 1. `normandy-panel` with the default panels.conf: 359 looks as before plus the task strip in the middle (running
  windows of screen 0, no pins) and a dim maximise button when nothing is active; 2. left click activates, click on the active
  window does not minimise, middle = new instance, right = task menu; a group's click cycles; 3. the maximise button maximises /
  restores the active window and its icon follows; 4. the pin turns accent and (with `enabled = on`, Plasma's panel hidden) moves
  between dodge and always-visible, surviving a restart; 5. with `[main] enabled = on visibility = dodge` it hides when a window
  overlaps and shows at the screen edge; 6. a second screen has no 359 (D7); 7. the clock, pager, tray, bell and their menus are
  unchanged.

**Tray decisions (owner, 2026-11-30):** hybrid: our tray icons in our panel; built-in applets (volume, network, battery, Bluetooth,
brightness, keyboard layout, media, devices) open PLASMA'S OWN applet popups through our own libplasma popup host, which lives INSIDE
normandy-menu (owner chose this over a separate program; libplasma 6.8.3 + PlasmaQuick, LGPL, installed; two headers are not public API,
so a Plasma update may need a rebuild). App (SNI) icon menus through libdbusmenu-lxqt 0.5.0 (LGPL, installed; approved). Our gio SNI
host (C1/C2) stays. The OSD host (org.kde.osdService on org.kde.plasmashell) goes into normandy-menu too, off unless asked (it can only
run once plasmashell is gone). Evidence: docs/research-plasma-popups-osd.md (spike: exact placement in a private KWin, 166 MB for all 8
applets in one process).

- **Status tray step 1 (applet popup host): built 2026-11-30, awaiting your review and a live look** (tray agent). In normandy-menu:
  `menu/src/applet_popup.{h,cpp}` (`AppletPopupHost`: one resident Plasma corona, an applet is loaded on its first request and kept; a
  `PlasmaQuick::PlasmaWindow` per applet turned into a layer-shell surface, layer Top, exclusive zone -1, margins from the point),
  `menu/src/applet_placement.h` (pure point + anchor -> anchors and margins), D-Bus `menu/dbus/io.github.terminus_star.NormandyApplets.xml`
  (`ShowAppletPopup(applet, output, x, y, anchor, activation_token)`, `CloseAppletPopup`, signal `AppletPopupClosed`, object
  `/io/github/terminus_star/NormandyApplets` on `io.github.terminus_star.NormandyMenu`). CMake option `NORMANDY_APPLET_POPUPS` (ON), links Plasma, PlasmaQuick,
  KF6 Package / I18n / CoreAddons / Config. The spike's 250 ms size poll is gone: the size follows `implicit*Changed` and the
  `Layout.*` notify signals (coalesced by a 0 ms timer); an axis the applet gives no size for keeps its previous size (a fixed default made
  volume flip between 144 and 500 px). Closing: Esc, focus loss (focus on a child popup / menu of the window does not count), a second
  request for the same applet (toggle), `CloseAppletPopup`; a request within 250 ms of a focus-loss close of the same applet is ignored
  (toggle race). **Tests:** `normandy-menu-placement-test` (7 cases, ctest green); a private headless KWin (`dbus-run-session -- bash
  scratch/tray-agent/applet-test-inner.sh scratch/tray-agent/scenario-applets.sh`, output in `scratch/tray-agent/out/run3.txt`):
  volume at (1120,752) bottom -> window 368x152 at 904,600 (bottom edge exactly 752, clamped 8 px from the right edge), second request =
  window removed, battery 368x280 at 416,472 (bottom 752, centred on 600), mediacontroller and bluetooth (anchor right, x=1228, y=400 ->
  440x440 at 788,180: right edge 1228, centred on y), `clipboard` refused, PSS 31 MB at start, 116 MB with volume, 177 MB after four applets.
  **Assumptions:** the applet's settings go to `~/.config/normandy-menu-appletsrc`; `activation_token` is exported as
  `XDG_ACTIVATION_TOKEN` for children the applet starts. **Not verified:** close on focus loss and Esc (no input in the headless
  compositor), the look, applets' own context menus, real GPU memory. All eight applets were then opened one after the other in the private compositor
  (`scenario-all8.sh`, `out/run7.txt`): the `Layout.*` hints are read through a QML context that imports QtQuick.Layouts (a first version read
  them through the item's own context and got 0 for bluetooth and mediacontroller, whose files do not import Layouts; mediacontroller then
  flip-flopped between 273 and 314 px, now it is a steady 368x368 from its preferred 360x360). keyboardlayout has no hints and no popup
  (400x500 empty), so the panel's click on it switches the layout instead (`org.kde.keyboard`, `switchToNextLayout`), as in Plasma;
  devicenotifier shows 400x500 (min 324x324), as empty data gives it nothing else. **Live checklist:** 1. start a rebuilt normandy-menu, then
  `busctl --user call io.github.terminus_star.NormandyMenu /io/github/terminus_star/NormandyApplets io.github.terminus_star.NormandyApplets ShowAppletPopup ssiiss volume "" 1120 752 bottom ""`
  (use your output's real size): the Plasma volume popup sits 752 px down, centred on 1120 (clamped 8 px inside), looks like Plasma's;
  2. Esc closes it; 3. clicking another window closes it (the key unknown); 4. the same call twice toggles; 5. battery, network,
  bluetooth, brightness, mediacontroller, devicenotifier, keyboardlayout open and work (slider, lists); 6. `top`, `left`, `right` anchors
  place on the other edges; 7. `ps` shows only normandy-menu, no new process.

- **Status C3 (tray in the main bar): built 2026-11-30, awaiting your review and a live look** (tray agent). `panel/src/tray_widget.rs`
  (pure model: `Place` bar / popup / hidden, `plasma_lists` from Plasma's appletsrc for containment 359 read-only, `default_place`, `entries`
  = SNI apps sorted first then the eight applets in bar order, `item_pixbuf` = an item's icon from its file / `IconThemePath` / theme /
  best pixmap), `panel/src/state.rs` (`[Tray]` group: `parse_tray`, `load_tray`, `save_tray`, atomic like the other groups),
  `panel/src/bar.rs` (the old fixed icon list is now `PanelBar::tray_slots`: the entries placed in the bar + the arrow; the bar owns
  the gio `Host`, every item event redraws; left click on an applet = `applets::show` at the icon, left / middle on an app = Activate /
  SecondaryActivate with the click point on the output, the wheel over an app = Scroll, right click on an app = its ContextMenu until
  C4), `common/src/tray/applets.rs` (client of the host: `show`, `close`, `is_open` from the host's two signals, `popup_point` = the
  point on the panel's inner edge), `hide.rs` (`hold_while_applet_popup_open`: a dodging bar stays while a popup hangs off it).
  **Defaults** (Plasma's rules, `default_place`): in `hiddenItems` -> popup, in `shownItems` -> bar, an applet not in `extraItems` ->
  hidden, else an app shows while Active / NeedsAttention and goes to the popup while Passive, an applet shows in the bar; the owner's
  `[Tray]` choice wins; an app that NeedsAttention leaves the popup. With your appletsrc the bar keeps its measured five applets
  (volume, Bluetooth, brightness, network, battery); keyboardlayout, mediacontroller and devicenotifier are in `hiddenItems` -> popup. If
  the file is missing the same split is used (`PlasmaLists::fallback`). **Tests:** 9 new in tray_widget, 1 in state, 3 in applets
  (anchor from the surface, the popup point per edge, a late close signal); 108 panel + 174 common tests green; workspace builds with
  no warnings (except the wallpaper agent's mid-edit crate); clippy shows no `panel/` line, and the `common/` lines are old ones
  (this toolchain's new `chunks_exact` lint in tray/mod.rs, the others in files I do not own). **Private compositor:** `scratch/tray-agent/
  scenario-panel.sh` ran the new panel next to normandy-menu: no crash, the host name `org.kde.StatusNotifierHost-<pid>-1` appeared, and
  the first run used a hand-typed battery request and a panel without gtk4-layer-shell preloaded (a 1 px wide toplevel), so it proved little.
  The second run (`scenario-panel2.sh`, `out/run8.txt`) preloads `libgtk4-layer-shell.so`, uses a scratch `panels.conf` with `[main] enabled = on
  visibility = normal` (the bar is then 1280x40 at y=760 with its exclusive zone) and a panel test trigger `OpenPopup("org.kde.plasma.battery")`
  (`NORMANDY_PANEL_TEST_MENUS=1`, `bar::open_test_popup`, the left click's own code): the popup's bottom edge was exactly 760 for battery
  (368x280), volume (368x152) and networkmanagement (468x368), i.e. the exclusive zone -1 is right next to a real bar, not 720.
  **Assumptions:** the keyboard / media / device icons in the bar are `input-keyboard-symbolic`, `media-playback-start-symbolic`,
  `drive-removable-media-symbolic` (Plasma draws the layout text / the player's icon: not copied); wheel delta is 120 per notch (what
  Qt gives Plasma, unverified); only files directly in an item's `IconThemePath` are found (not its `hicolor/` tree); the arrow does
  nothing until C6; the hold while a popup is up polls every 300 ms and can release early on the very first, slow open (0.5 s).
  **Not done:** tooltips for apps, the per-entry "move to popup / hide" menu entries (C6 uses `set_tray_place`), the 473 tray (C8).
  **Live checklist:** 1. start the rebuilt normandy-menu (`menu/CMakeLists.txt`, not `menu/build`) then normandy-panel: the tray looks
  as before plus any app icons that are Active (Plasma's lists decide), 2. left click on the volume / network / battery / Bluetooth /
  brightness icon opens Plasma's popup right above the icon, a second click closes it, Esc and a click elsewhere close it, 3. an app
  icon: left click = Activate (a window comes to the front and gets focus: the token), middle = SecondaryActivate, wheel = Scroll,
  right = the app's own menu, 4. add `[Tray]` / `org.kde.plasma.battery = popup` to `~/.config/normandy-shell/panel-state.conf` and
  restart: the battery icon leaves the bar, 5. `kquitapp`-style restart of kded6's tray watcher: items come back, 6. with the dodge
  mode on, the bar stays while a popup is open.

- **Status C4 + C5 (app menus, activation tokens): built 2026-11-30, awaiting your review and a live look** (tray agent). normandy-menu:
  `menu/src/dbusmenu_host.{h,cpp}` (`DBusMenuHost`: a `DBusMenuImporter` subclass of libdbusmenu-lxqt 0.5.0 whose menus are children of a
  transparent layer-shell overlay that takes the keyboard, the same dance as `MenuService`; icons from the theme, then the item's
  `IconThemePath`; one menu at a time; gives up after 2 s if the app does not answer or the compositor gives no focus; an empty menu
  closes at once), D-Bus `menu/dbus/io.github.terminus_star.NormandyDBusMenu.xml` (`ShowDBusMenu(service, path, output, x, y, icon_theme_path)`,
  `CloseDBusMenu`, signal `DBusMenuClosed`; object `/io/github/terminus_star/NormandyDBusMenu`), CMake option `NORMANDY_DBUSMENU` (ON). Because the
  menu is a plain Qt menu it has the Kvantum look of every other normandy-menu menu. Rust: `common/src/tray/dbusmenu.rs` (client:
  `show`, `is_open`), `panel/src/bar.rs` (`tray_click` shows the item's dbusmenu on a right click, and on a left click for an item that
  `ItemIsMenu`; no dbusmenu path or no normandy-menu falls back to the app's own `ContextMenu`; the menu opens at the panel's inner edge
  under / over the click), `hide.rs` (`hold_while_item_menu_open`). **C5:** `Host::provide_activation_token` sends
  `ProvideXdgActivationToken` before Activate / SecondaryActivate / the menu; the token is GDK's, asked on the PRESS (`click_token`,
  as the bell does), and the applet popup gets it too (the host exports it as `XDG_ACTIVATION_TOKEN` for children). **Tests:** a
  libdbusmenu exporter on a private bus (`scratch/tray-agent/exporter`, `scenario-dbusmenu.sh`): normandy-menu fetched the 5-entry
  menu (the overlay mapped full-screen on the private KWin, layer 9), a menu of a missing app and a bad path both answered
  `DBusMenuClosed` (after the 2 s timeout / at once), `CloseDBusMenu` unmapped the overlay. The private KWin has no input device, so
  Qt cannot create the grabbing popup there ("Failed to create grabbing popup"): **the menu itself appearing, its look and a click on an
  entry are NOT seen**, nor C5's effect (a window taking focus). `cargo` tests and clippy clean for panel/ and common/src/tray.
  **Assumptions:** `QMenu` instead of the library's own `Menu` (its crash workaround is not exported from the library); the item's
  menu is placed with the same rule as the applet popups; no tooltips yet. **Live checklist:** 1. right-click an app icon (e.g. Easy
  Effects, a Brave app, Steam): its menu appears in the Kvantum style, above the bar, with its icons; choosing an entry does what
  it says, 2. a click elsewhere or Esc closes it and a second right click opens it again, 3. a left click on an `ItemIsMenu` app opens
  the menu, 4. left click on a normal app brings its window forward WITH keyboard focus (C5), 5. an app without a dbusmenu still
  shows its own menu, 6. the dodging bar stays while the menu is up.

- **Status C6 (overflow popup): built 2026-11-30, awaiting your review and a live look** (tray agent). `panel/src/overflow.rs` (a layer-shell
  window per bar, made at start, shown on the arrow's click: the entries whose place is `Popup` as a grid, ME1 glass + the hover
  highlight; left = what the icon does in the bar, middle = SecondaryActivate, right = a normandy-menu menu with "App menu" (apps),
  "Show in the tray", "Keep in this popup", "Hide" (checked for the current one; saved with `PanelBar::set_tray_place` into
  `panel-state.conf [Tray]`); closes after a choice, on Esc and when it loses the keyboard focus (not while its right-click menu is up)),
  `tray_widget.rs` (`grid_dims`, `grid_size`, `grid_cell`, `grid_hit`: cells 36 px, 6 px air, at most 5 per row; 1 new test), `bar.rs`
  (`overflow_slots`; the arrow calls `Overflow::toggle`). **Tested:** the real bar in the private compositor (preload + `[main] enabled = on`),
  popup opened by a test hook (5 s after start, only with `NORMANDY_PANEL_TEST_MENUS`): the default three entries (keyboardlayout,
  mediacontroller, devicenotifier) gave a 120 x 48 window at x=1049, y=708 = 4 px above the 40 px bar, centred on the arrow
  (`out/run9.txt`). 109 panel tests, clippy clean for panel/ and common/src/tray. **Not seen:** the drawing, clicks, the menu, focus-loss
  close (no input in the private compositor). **Assumption:** only bottom and top bars (the anchor from `applets::anchor_name`); the keyboard
  layout entry switches the layout. **Live checklist:** 1. click the arrow: the popup shows over it with the three applets
  (or whatever Plasma's hiddenItems say), 2. a click on one opens its Plasma popup in place, 3. Esc / another window closes it, a
  second arrow click closes it, 4. right-click an app entry: its menu entry and the three places; "Show in the tray" moves it into the
  bar (and it survives a restart), "Hide" removes it from both, 5. an app that goes Passive moves into the popup by itself.

- **Status step 5 (OSD host in normandy-menu): built 2026-11-30, private bus only, awaiting your review** (tray agent). `menu/src/osd_host.{h,cpp}`
  (`OsdHost`: owns `org.kde.plasmashell`, exports `/org/kde/osdService` / `org.kde.osdService` with all 18 slots of plasmashell's class and
  the signals `osdProgress` / `osdText`; shows Plasma's INSTALLED QML module `org.kde.plasma.workspace.osd` (type `Osd`, loaded by URI through
  `PlasmaQuick::globalEngine()`, nothing copied); 1800 ms timer from the module's `timeout`; honours plasmashellrc `[OSD] Enabled` and
  `kbdLayoutChangedEnabled`; several displays touched within one OSD give a text list), `menu/src/osd_icons.h` (pure volume / microphone icon
  thresholds, 2 tests), `menu/dbus/org.kde.osdService.xml` (the interface, written from the slots: Plasma ships no XML), CMake option
  `NORMANDY_OSD_HOST` (ON). **Off unless `--osd-host` (or `NORMANDY_MENU_OSD_HOST=1`)**; **it refuses while `org.kde.plasmashell` is on the bus**
  (checked before anything is loaded or claimed, like the notify engine's guard). **Tested on a private bus + private headless KWin**
  (`scenario-osd.sh`, `scenario-osd-guard.sh`; `out/run11.txt`, `run12.txt`): the host owned the name; `volumeChanged(50)` mapped the OSD window
  (class normandy-menu, layer 8 = the OSD role, 278 x 40 at x=501, y=513: centred, its centre at 533 = 2/3 of 800, KWin's placement) and it
  was removed 1.8 s later by the timer; volume 150 / 150 (danger icon), 0 ("Audio Muted" text), brightness, keyboard brightness, screen
  brightness (with the `(iiii)` rectangle), layout, power profile, touchpad, `showText` all answered and emitted the right 10 signals;
  `hide` and an unknown method behaved; with a stand-in owning `org.kde.plasmashell` the host printed "plasmashell is on this bus: OSD host
  not started" and left the name alone. **Not seen:** the look on a real screen (no screenshots allowed), the real callers (powerdevil, KWin,
  the volume applet), multi-display text, translations (the texts are plain English: Plasma's catalog entries are not reused, only the
  module's own `%1%` string is, through the `plasmashell` domain, which the applet host now also sets, once, to the same value).
  **Assumptions:** the texts and the icon names are mine; `power-saver` / `performance` / anything else = Balanced. **Live checklist (only
  after you stop plasmashell yourself; I did not and will not):** 1. `normandy-menu --osd-host` (the owner's normal start plus the flag): the
  log says "[osd] ready", 2. the volume keys show the OSD in the centre, two thirds down, with the bar moving; mute shows "Audio Muted",
  3. brightness keys, keyboard layout switch, Do Not Disturb / profile changes show theirs, 4. starting plasmashell again while it runs
  fails cleanly (it cannot get the name), so stop this host first, 5. with the host on, `busctl --user call org.kde.plasmashell
  /org/kde/osdService org.kde.osdService volumeChanged i 40` shows one.

- **Status C7: built 2026-11-30** (code by Gemini Neon with tools from scratch/agy-tasks/c7-brief.md; reviewed and tested by the main
  session). `panel/src/applet_actions.rs` (new): pure `action_for(key, Middle | Wheel{notches, shift})` + `perform`, Plasma 6.8 semantics:
  volume middle = kmix `mute` (global, after loading kded's audioshortcutsservice), wheel = `increase/decrease_volume(_small)`; Bluetooth
  middle = toggle; brightness middle = Night Light inhibit toggle (only when enabled; cookie held on the bar's own connection), wheel =
  `AdjustBrightnessStep` (action values 0-3 assumed from powerdevil's StepAction, not live-checked); network middle = Airplane Mode
  (remembers and restores Wi-Fi / WWAN / Bluetooth); battery middle = block sleep + screen locking (two cookies), wheel = power profile
  step, clamped; media middle = PlayPause on the playing (else first) MPRIS player; keyboard layout = next layout; devices = popup.
  Cookies are released when the bar is dropped. Wired in bar.rs (middle-click arm, wheel on built-in slots) and overflow.rs. 116 panel
  tests (7 new), clippy clean. Middle acts on release, like the rest of our click handler (Plasma acts on press). **Live checklist:**
  middle-click each applet and wheel over volume / brightness / battery; check Night Light and sleep blocking end when the panel quits.

- **Status keys 1 (global shortcuts): built 2026-11-30, awaiting your review and a live check** (keys agent). `normandy-panel --shortcuts`
  (`panel/src/shortcuts.rs`, `common/src/kglobalaccel.rs` new, `tasks_widget::activate_entry` / `pick_target`). **Read from your
  kglobalshortcutsrc (read-only):** group `[plasmashell]` holds, among others: `activate application launcher` = Meta and Alt+F1,
  `activate task manager entry 1..10` (yours: 1-6 cleared, 7/8/9 = Meta+7/8/9, 10 none), `activate next/previous task manager entry`
  (Meta+Ctrl+PgDown/PgUp), `move active task to left/right`, `manage activities` (default Meta+Q, yours none), `switch to next/previous
  activity` (none; the old `next activity` = Meta+Q is a stale action no current plasmashell registers), `show dashboard` = Ctrl+F12,
  `cycle-panels` = Meta+Alt+P, plus Klipper's (`show-on-mouse-pos` = Meta+V ...) and one `activate widget N` per applet instance. The
  `[ActivityManager]` group only has `switch-to-activity-<uuid>` (none). **Design (option a, from kglobalacceld's source):** the daemon
  grabs an action's keys only while a client has marked it "present"; the keys stay stored under the component whether or not plasmashell
  runs. So the panel registers the SAME component `plasmashell` and the same action names (`doRegister`, then `setShortcutKeys` with
  SetPresent and WITHOUT NoAutoloading: the daemon keeps your stored keys, the given keys are used only for an action it has never seen)
  and acts on the broadcast signal `globalShortcutPressed(plasmashell, ...)`. No second component, so no key is held twice; nothing
  writes kglobalshortcutsrc or forces a key. **Safety:** refuses to start while `org.kde.plasmashell` is on the bus; if plasmashell
  appears later it gives every action back (`setInactive`) and ignores presses, and takes them again when it leaves; SIGTERM / quit give
  them back (a kill -9 leaves them grabbed under `plasmashell`, harmless: the next start or plasmashell's own owns them again).
  **Actions handled:** launcher = the launcher's `Toggle`; Meta+N = the task manager chosen as plasma-desktop's `Backend::dispatch...`
  does (read from master `applets/taskmanager/backend.cpp`: among managers with the active window one that shows all screens first, else
  the first; with no active window the first all-screens one, else the first), the Nth cell (pins first, as drawn) gets a left click
  (a group on a dock = its first window raised, ASSUMED); `switch to next/previous activity` = kactivitymanagerd `NextActivity` /
  `PreviousActivity`; `manage activities` (Plasma's switcher UI, which we do not have) = NextActivity as a stand-in; `show dashboard` =
  KWin `showDesktop(!showingDesktop)`. **Not done:** next/previous task entry, move task left/right, cycle-panels, the `activate widget N`
  ones (they belong to applets we do not run). **Tests:** 3 new (action-name mapping, the 15 registered actions and Plasma's default
  keys, `pick_target`), 120 panel tests green, clippy clean for panel and my common file. **Private-bus test** (kwin_wayland --virtual
  hosts its own org.kde.kglobalaccel; config redirected to a COPY of your rc; `dbus-run-session -- bash scratch/keys-agent/inner.sh
  scratch/keys-agent/scenario-keys.sh`, output `scratch/keys-agent/out/run2.txt`): refused with a fake plasmashell on the bus; with it
  away 15 actions registered, your stored keys kept (entry 7 = Meta+7, entry 1 = none); `invokeShortcut` (what a key press makes the
  daemon emit) gave 1 launcher Toggle, 2 NextActivity (next + manage), 1 PreviousActivity, 1 KWin showDesktop(true); with the fake plasmashell
  back: handed back (isActive false) and 0 Toggle; after it left again: taken again; after SIGTERM isActive false. **Not verified:** a real
  key press (the test uses invokeShortcut), Meta+N with real tasks, the launcher's own Meta key. **Live checklist (after you stop
  plasmashell yourself):** 1. `normandy-panel --shortcuts` (the log says "holding plasmashell's shortcuts (15 actions)"); 2. Meta and
  Alt+F1 toggle the launcher; 3. Meta+7/8/9 raise the 7th/8th/9th entry of the panel on the screen of the active window (pins first), a
  pinned one starts; 4. Ctrl+F12 shows / restores the desktop; 5. with a second activity, the activity keys (bind "switch to next
  activity" in System Settings if you want one) switch; 6. `busctl --user call org.kde.kglobalaccel /component/plasmashell
  org.kde.kglobalaccel.Component isActive` is true while it runs and false after you stop it; 7. start plasmashell again with the panel
  still running: the log says it gave the shortcuts back and Meta opens Plasma's launcher once, not twice.

- **Status keys 2 (clipboard history): built 2026-11-30, awaiting your review and a live check** (keys agent). `normandy-menu --clipboard`
  (or `NORMANDY_MENU_CLIPBOARD=1`): `menu/src/clipboard_host.{h,cpp}` (new: refuses while anyone owns `org.kde.klipper`, else
  `AppletPopupHost::enableClipboard()`), small additive hunks in `applet_popup.{h,cpp}` (the allow-list takes "clipboard" only after
  `enableClipboard`, which loads the applet resident at once so Klipper exists from the start), `main.cpp` (the flag + `QCoreApplication::
  setQuitLockEnabled(false)`), `CMakeLists.txt` (two sources). Loading `org.kde.plasma.clipboard` constructs Klipper in normandy-menu:
  it owns `org.kde.klipper` / `/klipper`, keeps the history file (`~/.local/share/klipper`) and registers Klipper's own global shortcuts.
  **Bug found and fixed on the way:** with Klipper loaded the menu exited with status 0 about a second after start. Cause: a KIO job
  (Klipper's mimetype check of clipboard data) holds a `QEventLoopLocker`; when the last one is released Qt quits the application on its
  own ("quit lock", on by default). Fix: `setQuitLockEnabled(false)` (the menu is a resident service). Found with an LD_PRELOAD shim, gdb
  and the Qt debug log (scratch/keys-agent/). **Shortcut component:** Klipper registers under the application name, so its keys live under
  the component `normandy-menu`, not `plasmashell` (Meta+V = `show-on-mouse-pos`, verified key code 0x10000056). Your stored Klipper keys
  under `[plasmashell]` are therefore not read; the defaults are the same as yours today (Meta+V, the rest none); keys you change later
  are stored under `normandy-menu`. If plasmashell is started while this runs it cannot get `org.kde.klipper`, so stop the menu's
  clipboard first (like the OSD host). Panel: `tray_widget::BUILTINS` has a ninth entry `org.kde.plasma.clipboard` (icon
  `klipper-symbolic`; with your appletsrc `hiddenItems` it lands in the overflow popup; the fallback list does the same), shown only
  while the owner of `org.kde.klipper` is the owner of `io.github.terminus_star.NormandyMenu` (`PanelBar::watch_clipboard`), so no dead icon without the
  flag. **Tests** (private bus + private KWin, `scratch/keys-agent/scenario-clip.sh`, output `scratch/keys-agent/out/clip3.txt`, history
  and config redirected to `scratch/keys-agent/xdg`): refused with a fake klipper owner; without the flag `clipboard` is "not one of the
  hosted applets" and the name stays free; with the flag the menu owns org.kde.klipper, `getClipboardContents` / `setClipboardContents`
  work and the old history was restored, the component `normandy_menu` is active with Meta+V, `ShowAppletPopup clipboard "Virtual-0" 640
  760 bottom` gives a 440x440 window at 420,320 (bottom edge 760, centred on 640), `invokeShortcut show-on-mouse-pos` (Meta+V) opens
  Klipper's own "Clipboard Popup" (328x408 at the mouse position), the name is free again after exit; the panel started next to it ran
  without errors. 120 panel tests, clippy clean. **Not verified:** the look of the popup, copying in a real app, the entry in the overflow
  popup on screen, Meta+V with a real key, pasting an entry. **Live checklist (after you stop plasmashell yourself):** 1. `normandy-menu
  --clipboard` (your normal start plus the flag): log says "[clipboard] ready"; 2. copy something in two apps: `busctl --user call
  org.kde.klipper /klipper org.kde.klipper.klipper getClipboardHistoryMenu` lists them; 3. Meta+V opens Klipper's popup at the mouse; 4.
  the panel's overflow popup has a clipboard icon, clicking it opens the 440x440 history above the bar, Esc closes; 5. quit and restart the
  menu: the history is still there; 6. plasmashell running + `--clipboard` = the log says it stays off.
