# Plan A5: panel visibility (dodge / auto-hide / below) and the Pin widget (draft)

> **Review header (main session, 2026-11-29).** Drafted by Gemini 4 Neon (agy, read-only, files pasted into the prompt:
> `scratch/agy-tasks/a5-prompt.md`), reviewed by the main session; **not approved yet**. Checked against the code: the
> panel crate depends only on `gtk4-layer-shell` today; the launcher already uses `gdk4-wayland` (feature `wayland_crate`)
> and `wayland-client` 0.31 (`launcher/Cargo.toml:24-25`), which give GTK's own `wl_display` / `wl_surface` as
> wayland-client objects, so Option A (KWin's `kde_auto_hide_screen_edge_v1`) needs no raw FFI and nothing new in the
> workspace, only those two added to `panel/Cargo.toml` (the owner's OK per dependency). The A5a spike is still needed:
> whether KWin accepts the protocol from a gtk4-layer-shell surface is unverified. Not re-checked: the protocol XML, the
> `Task` fields. The draft follows.

# Plan A5: panel visibility (dodge / auto-hide / below) and the Pin widget

Draft plan for `docs/plan-panels-tray.md` row A5. Covers the generic panels in `panel/src/panel.rs` (`right-dock`, `top-bar`, `bottom-clock`); the main bar (`bar.rs`, 359) stays untouched until A10.

## 1. Pure visibility state machine (`panel/src/visibility.rs`, no GTK)

Effective mode: when `enabled != Enabled::On` (`Compare` / `Off`), the panel is forced `Shown`, never hides, and uses `Layer::Overlay` (for `Compare`). When `enabled == Enabled::On`, the effective visibility is `pinned_visibility` if pinned (and `Some`), else `def.visibility`, on `Layer::Top` (so fullscreen windows can cover it; live check needed).

- **Modes (`Enabled::On`):**
  - `Normal`: always `Shown`. Exclusive zone = `window_thickness.round() as i32`.
  - `Below` (`WindowsGoBelow`): always `Shown`, stays above normal windows without reserving space. Exclusive zone = `-1`.
  - `AutoHide`: hides whenever `!hovered && !held`. Exclusive zone = `-1`.
  - `Dodge`: hides whenever `overlapping && !hovered && !held`; shows immediately when `overlapping` turns `false`. Exclusive zone = `-1`.
- **Exclusive-zone rule:** generalizes `strip::exclusive_zone` to take `(enabled, effective_visibility, window_thickness)` so toggling Pin to or from `Normal` updates the zone (still only `On` + `Normal` reserves space; every other case returns `-1`).
- **States:** `Shown`, `HidePending`, `Hidden`, `RevealPending` (dwell state used by the fallback edge strip).
- **Events:**
  - `PointerEnter` / `PointerLeave` (on the panel window)
  - `EdgeActivated` (KWin unhid the surface) / `EdgeEnter` / `EdgeLeave` (fallback strip)
  - `OverlapChanged(bool)` (from the dodge task view)
  - `HoldChanged(bool)` (keeps panel open while a popup, menu, or urgent state holds it)
  - `ModeChanged { enabled, mode }` (config change or Pin toggle)
  - `TimerFired(u64)` (generation-tagged one-shot timer; stale tokens are ignored)
- **Timings & KDE animation factor:**
  - Hide delay = `500 ms`; edge dwell = `200 ms` (fallback strip). Neither scales to `0` when animations are disabled — both are human debounce delays.
  - Slide animation duration = `200 ms * animation_factor.max(0.0)` (`0` = instant). KWin's sliding-popups effect applies KDE's `AnimationDurationFactor` itself; Option B fallback uses this formula in `visibility.rs`.
- **Key transitions:**
  - Entering `Normal`, `Below`, or `Compare` -> `Shown`, cancel timer, `watch_overlap = false`.
  - `Shown` + `should_hide` -> `HidePending` + arm 500 ms timer. `PointerEnter` / `HoldChanged(true)` / `OverlapChanged(false)` in `HidePending` -> `Shown` + cancel timer. `TimerFired` -> `Hidden`.
  - `Hidden` + `OverlapChanged(false)` or `HoldChanged(true)` -> `Shown`.
  - `Hidden` + `EdgeActivated` -> `Shown`, and if `should_hide` is still true (pointer bumped edge and left before entering), arm `HidePending` (500 ms) so the panel cannot stick open.
  - `Hidden` + `EdgeEnter` (fallback) -> `RevealPending` (200 ms) -> `TimerFired` -> `Shown`; `EdgeLeave` -> `Hidden`.
- **Outputs (`Actions`):** `surface_visible: bool`, `layer`, `exclusive_zone`, `watch_overlap: bool`, `timer: Keep | Cancel | Arm(id, Duration)`.

## 2. Hiding / showing: KWin protocol vs own hide

**Option A — KWin `kde_auto_hide_screen_edge_v1` + `org_kde_kwin_slide` (recommended):**
- **Which `wl_surface`:** the realized `ApplicationWindow`'s surface (`window.surface()` via `gdk4-wayland`), after `init_layer_shell()` + `present()` so KWin already tracks it as a `LayerShellV1Window`.
- **Same connection rule:** Wayland object IDs are per-connection, so `common/src/tasks/registry.rs`'s separate connection cannot pass GTK's `wl_surface`. We must bind `kde_auto_hide_screen_edge_manager_v1` and `org_kde_kwin_slide_manager` on GTK's own `wl_display` (via `gdk4-wayland` pointer / FFI or `wayland-client` interop).
- **Why recommended:** matches Plasma's exact path (`autohidescreenedge.cpp` + `slideWindow`); KWin handles inner shared monitor edges natively (Risk R5); KWin composites the 200 ms OutCubic slide with KDE's `AnimationDurationFactor` at zero GTK draw cost; avoids unverified negative layer-shell margins (Risk R4); no extra edge-strip window.
- **Unverified (must check in spike A5a):** exact `gdk4-wayland` / `Cargo.toml` API to extract `wl_display` and `wl_surface`; binding a registry listener on GDK's `wl_display` without disturbing GDK's event dispatch; exact XML opcodes/versions of `kde_auto_hide_screen_edge_v1` and `org_kde_kwin_slide_manager`; whether KWin sends any event when unhiding or only pointer enter on the surface, and whether `deactivate()` is idempotent.

**Option B — Own hide (negative layer-shell margin + 1–2 px edge strip, fallback):**
- Hide by sliding the anchored edge margin to `-window_thickness` (or `set_visible(false)`) and map a thin transparent layer-shell strip at the edge to drive `EdgeEnter` / `EdgeLeave` (200 ms dwell).
- Uses only `gtk4-layer-shell`, works on non-KWin compositors, but hits Risks R4 (negative margins unverified on KWin) and R5 (edge strip grabs the pointer across inner shared monitor edges).
- **Boundary:** hide both behind a small `HideBackend` struct in `panel/src/edge.rs`. Start with a short A5a spike for Option A; fall back to Option B only if GDK `wl_display` interop or KWin rejects our layer surface.

## 3. Dodge overlap detection (task model region filter)

- **Already built (A2 / A7-model):** `common/src/tasks/view.rs` gives one `shared_source()` per process and an RAII `TaskView` (`open`, `set_options` via diffed `UpdateView`, `close_view` on drop). `ViewOptions` already supports `screen`, `filter_by_screen: true`, `filter_by_virtual_desktop: true`, `filter_by_activity: true`, `filter_minimized: true`, `filter_by_region: RegionFilter::Intersect`, and `region: Option<Rect>` (output-relative).
- **Wiring:** when `watch_overlap` is `true`, open a `TaskView` with `launchers: vec![]`, `filter_minimized: true`, `filter_by_screen: true`, `filter_by_region: RegionFilter::Intersect`, and `region = Some(window_rect)` (from `strip::window_rect`, rounded to `i32`). On `on_change`, feed `OverlapChanged(!view.tasks().is_empty())` into the state machine.
- **What is missing:**
  1. `panel/` does not open or update a dodge `TaskView` yet.
  2. When a `Length::Content` panel resizes (e.g. dock length changes in A7), call `view.set_options(...)` with the updated `region`.
  3. Confirm `Task` rows in a region-filtered view exclude non-window / skip-taskbar items (exact `Task` fields and `tasks.cpp` filter behavior not checked).
  4. `io.github.terminus_star.NormandyTasks` has no D-Bus activation file (Status A7): if `shared_source()` is `None`, log once, stay `Shown`, and do not poll.

## 4. Pin widget (D11)

- **Behavior:** left click toggles pinned state for panels with `pinned_visibility: Some(_)`, switching effective visibility between `def.visibility` and `pinned_visibility` (e.g. `right-dock`: `Dodge` <-> `Below`). If `pinned_visibility` is `None`, click is ignored and logged once.
- **In-memory state:** a `PinState` map held in `Running` / `PanelBar` (shared across `sync_monitors` rebuilds so hot-plug keeps pins intact).
- **Persistence:** `~/.config/normandy-shell/panel-state.conf` (KConfig format, read via `kde_settings::parse_kconfig`), group `[Pinned]`, keys `<id>.<screen> = true|false` (so external and laptop right docks can be pinned independently). Written atomically (temp file + rename) only on click, preserving all other groups for A7 launchers and C3 tray state.
- **Layout & drawing:** add `Metrics.pin` (`(thickness - 12.0).max(12.0)`, matching launcher/bell) and `natural(WidgetDef::Pin) => Size::Fixed(m.pin)` in `layout.rs`; draw pin icon in `widgets.rs` with hover orange and active/pinned cyan accent. Also parse `pinned_visibility` in `config.rs` (listed in plan, not yet in A4 status).

## 5. Idle cost (zero polling)

- **No periodic timers:** `Normal`, `Below`, and `Compare` create zero timers, zero `TaskView`s, and zero edge objects. `AutoHide` creates zero `TaskView`s.
- **On-demand `TaskView`:** opened only when `On` + `Dodge`; dropped immediately when pinned to `Below`/`Normal` or on window destroy.
- **One-shot timers only:** 500 ms hide and 200 ms dwell timers are single-shot `glib::timeout_add_local_once`, removed on cancel or destroy. Zero timers armed while stably `Shown` or `Hidden`.
- **Zero GTK animation frames with Option A:** KWin composites the slide. Option B runs a GTK tick callback only during the 200 ms slide (skipped when `animation_factor == 0.0`).
- **Disk & settings:** `panel-state.conf` read once at start, written only on Pin click; `AnimationDurationFactor` read via existing `kde_settings` watch (no polling).

## 6. Sub-steps and files in order

- **A5a — Protocol spike (no panel behavior change):** small check on `gdk4-wayland` + KWin to confirm `kde_auto_hide_screen_edge_v1` and `org_kde_kwin_slide_manager` bind and hide/show a GTK layer-shell window (and check negative margins if fallback is needed). Decide Option A vs B before A5c.
- **A5b — Pure state machine, persistence, layout, config (no GTK, no visible change):**
  1. `panel/src/visibility.rs` (new): pure state machine, timings, effective mode, layer/zone outputs.
  2. `panel/src/state.rs` (new): parse, update, and atomic save for `panel-state.conf` preserving unknown groups.
  3. `panel/src/strip.rs`: take effective visibility in `exclusive_zone` (keep clean helper).
  4. `panel/src/layout.rs`: give `WidgetDef::Pin` size `Metrics.pin`.
  5. `panel/src/config.rs`: parse `pinned_visibility` override from `panels.conf`.
  6. `panel/src/lib.rs`: add `mod visibility; mod state;`.
- **A5c — Hide backend, dodge view, Pin widget glue:**
  1. `panel/src/edge.rs` (new): `HideBackend` (Option A KWin protocols, or Option B strip fallback), one-shot timers, `TaskView` dodge wiring.
  2. `panel/src/widgets.rs`: draw `WidgetDef::Pin` (pinned / unpinned / hover) and populate `Metrics.pin`.
  3. `panel/src/panel.rs`: wire visibility controller, `Layer::Top` (`On`) vs `Layer::Overlay` (`Compare`), pointer enter/leave, Pin click + persist, `destroy` cleanup.
  4. `panel/src/lib.rs`: load `panel-state.conf` in `Running`, pass pin state to `create_window`, refresh `SetOwnPanels` when visibility changes.
  5. `docs/plan-panels-tray.md`: record A5 status and spike results.

## 7. Verification

- **Unit tests (headless `cargo test`):**
  - `visibility.rs`: full mode table (`Normal`, `Below`, `AutoHide`, `Dodge`, `Compare`) including exclusive-zone and layer outputs; `AutoHide` 500 ms hide cancelled by `PointerEnter` or `HoldChanged(true)`; `Dodge` hides only on overlap + unhovered and shows immediately on `OverlapChanged(false)`; stale timer tokens ignored; `EdgeActivated` without `PointerEnter` re-arms hide; `RevealPending` 200 ms dwell and cancel; `animation_factor` 0 vs 1 vs 2 scaling.
  - `state.rs`: missing file -> empty; round-trip `[Pinned]` booleans; preserves unrelated groups/keys; malformed lines tolerated.
  - `layout.rs`: `right-dock` `content_len` now includes Launcher + Pin; Pin hit-test.
  - `config.rs`: `pinned_visibility` parsing and invalid value handling.
  - Dodge helper with `FakeSource`: opens view with `RegionFilter::Intersect` + `filter_minimized: true`, updates region only on change, closes view when pinned away from `Dodge` or dropped.
- **Live checks only:** KWin `kde_auto_hide_screen_edge_v1` + `slideWindow` on a GTK layer-shell surface; fullscreen video covering `Layer::Top`; `Below` (424) staying visible over windows when 359 dodges; inner shared monitor edge when docked (R5); rapid window drag over dodge edge (R8); `AnimationDurationFactor = 0` instant slide; Pin surviving restart and monitor hot-plug; Plasma's auto-hidden twin not interfering (R12).

## 8. Risks, open questions, and what was not checked

- **Risks:** GDK `wl_display` FFI / event-queue conflict on Option A (mitigate via A5a spike + Option B fallback); `Layer::Top` vs fullscreen stacking in KWin; `SetOwnPanels` leaving a stale launcher cutout while a panel is hidden; `normandy-menu` not running disables Dodge silently unless logged; floating `FLOAT_GAP` vs inner rect for Dodge overlap; rapid region updates while dragging (R8).
- **Open questions (recommended first):**
  1. Pin state scope: **per `(panel_id, screen)` (`right-dock.1 = true`)** so laptop and external docks pin independently / shared per `panel_id`.
  2. Dodge overlap rect on floating panels: **full `window_rect` (includes `FLOAT_GAP`, matches Plasma)** / inner visible rect only.
  3. Initial state when starting in `AutoHide`: **start `Hidden`** (no flash at login) / start `HidePending` (500 ms).
  4. Hide backend if Option A needs raw `libwayland-client` FFI: **do the A5a spike and prefer Option A** / skip FFI and build Option B first.
  5. Update launcher `SetOwnPanels` when a panel hides/shows: **yes, omit hidden panels** / leave static.
- **Not checked:** `Cargo.toml` dependencies/features (`gdk4-wayland`, `gtk4-layer-shell`, `wayland-client`); `panel/src/{config,widgets,bar,lib}.rs`; `common/src/kde_settings.rs` (`AnimationDurationFactor` reading/watch); `common/src/tasks/registry.rs`; `Task` struct fields and `GroupMode` variants in `common/src/tasks/mod.rs`; `menu/src/tasks.cpp` coalescing and window filtering; XML protocol specs for `kde_auto_hide_screen_edge_v1` and `org_kde_kwin_slide_manager`; existing pin icon name in `bar.rs:505`.

---

**Owner, 2026-11-29:** A5a spike approved with `gdk4-wayland` 0.11 (feature `wayland_crate`) and `wayland-client` 0.31 added to
`panel/Cargo.toml` (MIT). Open questions: all as recommended (pin per panel and screen; dodge uses the full window rect; auto-hide starts
hidden; hidden panels leave the launcher click-through list).

**A5a spike run 1 (owner, 2026-11-30):** works. KWin hid our gtk4-layer-shell strip on `activate()`, the bottom edge showed it again
(pointer enter at 9.1 s and 13.6 s), `deactivate()` kept it shown. So Option A is confirmed. The owner found the animation poor; the
spike had not set `org_kde_kwin_slide` (Plasma's `slideWindow`), so KWin's sliding-popups effect likely did not slide it (inference).
Run 2 adds the slide mark (location bottom, offset 0) and a detailed strip; result pending.

**A5a spike run 2 (owner, 2026-11-30): settled.** With and without the slide mark the strip hid on `activate()` and the edge showed it;
with the mark the animation is right (KWin's slide). It stayed shown after the edge showed it, which is KWin's contract: KWin unhides
on the edge and never re-hides; the client calls `activate()` again (Plasma: 500 ms after the pointer leaves). That is the state machine's
`Hidden + EdgeActivated -> arm hide` transition. **Decision: Option A, with `org_kde_kwin_slide` set before the first show.** Next: A5b.

**Status A5b: built 2026-11-30** (code by Gemini Neon from this plan, streamed; applied, linted and tested by the main session).
New `panel/src/visibility.rs` (pure machine: Shown / HidePending / Hidden, events, `Actions` with layer, exclusive zone, hide-or-show,
dodge-view wanted, timer arm/cancel by token; `Timings` default 500 ms; Option A only) and `panel/src/state.rs` (`[Pinned]` in
`panel-state.conf`, path passed in, atomic write keeping other keys); `strip.rs` (`exclusive_zone(def, effective)` +
`exclusive_zone_for`), `layout.rs` (`Metrics.pin`, Pin sized), `config.rs` (`pinned_visibility`); `panel.rs:104` and `lib.rs` mods by
the main session. 72 panel tests (was 54), clippy clean. Nothing visible changes yet; both new modules carry a dead-code allowance until
A5c wires them. **For A5c:** KWin sends no "un-hidden" event, so `EdgeActivated` can only come from our glue (pointer enter covers the
normal case: the panel slides in under the pointer).

**Status A5c: built 2026-11-30, awaiting your review and a live look** (panels agent). New `panel/src/edge.rs` (`EdgeHide`: GTK's own
`wl_display`, a second event queue, `kde_screen_edge_manager_v1` + `org_kde_kwin_slide`, made right after `present()` as in the spike;
bound once per process, none of it without KWin's globals) and `panel/src/hide.rs` (`PanelVisibility`: the machine driven live; pointer
enter / leave from the window's motion controller, the dodge `TaskView` (screen, unminimised, `Intersect` with the FULL window rect,
reopened rect via `set_content`), one-shot glib hide timer, layer + exclusive zone applied only on change, `toggle_pin` saving
`[Pinned] <id>.<screen>` in `panel-state.conf`). `panel.rs` wires it (Pin click, enter / leave, `on_hidden`), `widgets.rs` draws the
Pin (`window-pin-symbolic`, accent colour while pinned), `lib.rs` keeps the pins and removes hidden panels from the launcher's
`SetOwnPanels` list (`refresh_own_panels`). The three Wayland crates moved to `[dependencies]`; both `#![allow(dead_code)]` are gone.
- **`EdgeActivated` is dropped** (variant, handler, and its tests rewritten as PointerEnter / PointerLeave): KWin sends no un-hidden
  event and nothing else in GTK can tell (a frame-clock probe was rejected: whether KWin withholds frame callbacks for a hidden
  surface is unverified). Consequence: if the pointer bumps the edge and leaves WITHOUT touching the panel, KWin shows it and our
  machine stays Hidden, so it is not re-hidden until the pointer has visited it once. Live check item 6.
- Assumption: panels with `enabled` = `compare` / `off` never make a protocol object and never hide (as the machine says).
- `HoldChanged` is wired in A8 (task menus); until then a menu opened from a dodging panel does not hold it open.
- Tests: 75 panel tests (3 new: dodge options for the floating dock, pin visibilities, edge / slide numbers), clippy clean.
- **Live checklist** (set `[right-dock] enabled = on` etc. in panels.conf, run `normandy-panel`; twin hidden by hand): 1. a `visibility =
  autohide` panel starts hidden, the edge slides it in (KWin's slide, right speed), leaving the pointer hides it after ~0.5 s; 2. a
  `dodge` panel hides only while a window overlaps it and shows at once when the window moves away or is minimised; 3. the Pin
  widget toggles dodge <-> below, the icon turns accent, and `~/.config/normandy-shell/panel-state.conf` has `right-dock.<screen> =
  true`; it survives a restart; 4. with the launcher open, clicks reach a shown panel and not the place of a hidden one; 5.
  `animation speed 0` makes the slide instant; 6. bump the edge without entering the panel: does it stay shown (known gap); 7.
  fullscreen video covers an `On` panel (layer Top); 8. `normal` visibility reserves the zone (work area shrinks by the thickness).
