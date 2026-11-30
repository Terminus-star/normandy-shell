# Plan A6: simple widgets for the new panels (draft, awaiting your OK)

Drafted 2026-11-29 by a Claude (Sonnet) subagent from a read-only look at panel/src/{defs,strip,panel,lib,bar,paint}.rs,
common/src/clock.rs and docs/plan-panels-tray.md; reviewed by the main session. Nothing was built. Part of docs/plan-panels-tray.md (row A6).

## 0. Facts from the code

- `panel::create_window` draws only a glass floor; `EMPTY_CONTENT = 48.0` stands in for the content length. Only 424 has `[Clock]` and the
  right dock `[Launcher, Tasks, Pin]`; nothing draws widgets yet.
- `bar.rs` owns what the widgets need inside `PanelBar` (one `Rc`, `Running.bar`): `icons`, `palette`, `settings`, the notify state (one
  D-Bus watch, `watch_notify`, whose `on_change` calls `Running::redraw`). Public already: `bell_badge`, `bell_ring`, `bell_icon`,
  `NotifyState`, `notify_state()`, `launcher_toggle_args`. Private: `toggle_notification_history`, `set_dnd`, `click_token`, `layer_surface`,
  `toggle_launcher`, `font()`.
- `Running::redraw` redraws only the main bar; the `extra` windows get no redraw and no clock tick (fixed in A6b).
- **The launcher ignores `x` / `y` in `ToggleFrom`** (`launcher/src/lib.rs:270`: kept for compatibility, unused; only the connector is used), so
  a launcher button on any edge only needs the right output.
- The bar's clock is laid out for 40 px (`draw_clock_text` y = 7 / 25, `draw_clock_frame` uses `HEIGHT`); its date is `%d/%m/%y`; D12 says
  `d/M/yy`. `ClockFace.date_format` is only used in the tick's key, so a Qt-style format string can be passed as is.
- Bar geometry to copy: launcher cell 28 wide at x 10, y 6; separator cell ~22 wide, line 3 px from y 10 to H-11; bell cell 28 x 28; clock 104 wide.

## 1. Content layout: `panel/src/layout.rs` (pure, tested, one axis, no GTK)

`Size { Fixed(f64), Flex }` (Spacer = Flex); `Metrics { thickness, edge_pad, launcher, separator, bell, clock }` (the clock's text length
measured by the glue); `Slot { index, start, len }`; `natural`, `content_len` (fixed sum + 2 x edge_pad), `place(widgets, metrics, strip_len)`,
`hit(slots, along)` (half-open), `cross(def)`, `rect(def, slot)` (swaps axes by edge, adds FLOAT_GAP across), `launcher_anchor(edge, ...)`.
`content_len` replaces `EMPTY_CONTENT` in `strip::layer`; `Length::Content { min, max }` clamps it.

Rules: fixed widgets in list order from `edge_pad`; the leftover is shared equally by the spacers; no spacer: packed at the start; a strip
shorter than its fixed widgets gives spacers 0 and clips at the end (never negative, order kept). `Margin(n)` = Fixed(n), draws nothing.
`Separator` = Fixed(22), a 3 px accent line at the cell centre, inset ~25 % of the thickness (assumption to tune). Widgets not built yet
(Tasks, Pin, TitleBar, Tray) get Fixed(0) and log once. Cell sizes for 36 / 30 px panels are scaled from the 40 px bar: assumptions to tune in
`compare` mode.

## 2. The widgets: `panel/src/widgets.rs` (GTK glue)

- **Launcher:** `systems-alliance` icon, hover highlight, left click = the bar's `ToggleFrom(x, y, output)` via a new
  `bar::toggle_launcher_from(area, point)` that `toggle_launcher` calls (the bar's behaviour and test unchanged).
- **Separator, margin, spacer:** see section 1.
- **Clock:** `WidgetDef::Clock(ClockCfg)` (new `panel/src/clockcfg.rs`): `ClockCfg { date_format, date: Below | Beside }`, a pure
  `format_date(fields, "d/M/yy")` (tested). 424: `Below`, `d/M/yy`, drawn with `paint::draw_clock_text`; 473: `Beside`, `dd/M/yy`, a new
  one-line `draw_clock_inline`. Each clock subscribes to the shared `ClockTick` and unsubscribes when its window is destroyed (no new timers).
- **Bell:** the bar's notify state, `bell_*` helpers and `draw_pill`; left click = history, middle click = do not disturb. Its ring and badge
  drawing (~25 lines in `bar::draw`) is copied for now and removed at A10 (so 359's drawing stays untouched).
- **Input:** one motion controller and one click gesture per panel; `layout::hit` finds the slot. No right-click menus in A6.

## 3. Sub-steps (each approved before editing)

- **A6a, pure layout and date format (no visible change), 4 files:** `panel/src/layout.rs` (new), `panel/src/clockcfg.rs` (new),
  `panel/src/defs.rs` (`Clock(ClockCfg)`; presets 424 `[Clock(Below, "d/M/yy")]`, 473 `[Launcher, Separator, Spacer, Separator, Margin(8),
  Clock(Beside, "dd/M/yy"), Bell, Margin(8)]`), `panel/src/lib.rs` (two `mod` lines).
- **A6b, drawing and input for the new panels, 5 files:** `panel/src/widgets.rs` (new); `panel/src/panel.rs` (`create_window` gets
  `Rc<PanelBar>`, real content length, slots, input, clock subscriptions); `panel/src/bar.rs` (visibility only, plus `toggle_launcher_from`;
  no drawing or behaviour change for 359); `panel/src/lib.rs` (pass the bar; `Running::redraw` also redraws the extra windows); docs.
- **A6c, only with your OK on D12:** 359's date becomes `d/M/yy` (05/03/26 -> 5/3/26), a visible change, so its own step.

Untouched: `strip.rs`, `config.rs`, `paint.rs`, `common/`, the HUD, the launcher, the notify service, the main bar's layout and drawing.

## 4. Tests

Pure: `format_date` (`d/M/yy` -> 5/3/26, `dd/M/yy` -> 05/3/26, MM, yyyy, literals); 424's content clamped to 89-106 (A4's 1121 / 106
rectangle); the right dock vertical and mirrored on the left; 473's spacers share the leftover equally and slots sum to the strip; short
strips never go negative; `hit` edges; `launcher_anchor` per edge with `LayerSurface::to_output`; the presets. Existing tests stay green.
Live only: the look against the Plasma twins in `compare` mode, ToggleFrom from every edge, the bell with the real service, the shared clock
tick after hot-plug, two screens, 12 / 24 h.

## 5. Risks, questions (recommended answer first), not checked

Risks: the launcher's click-through list (`panels.js` -> `SetPanels`) holds the Plasma panels' rectangles, not ours, so a click on our panel
while the launcher is open may be swallowed (not checked); the 30 / 36 px numbers are guesses; the bell drawing is duplicated until A10.

Questions:
1. 359's date to `d/M/yy` now (D12)? **Yes, as its own step A6c after A6b.**
2. Bell drawing: copy now or extract a shared `paint::draw_bell`? **Copy now, remove at A10.**
3. On 473, is the date left or right of the time? **Default time then date on one line; a screenshot of 473's clock decides.**
4. 424's look: glass floor or 359's clock-frame shape? **Frame, after a visual check; glass floor in A6.**
5. Right-click menus on clock / bell in A6? **No, a follow-up.**
6. Launcher button on right-click or scroll? **No.**

Not checked: `config.rs`, `menus.rs`, `main.rs`; the plan doc past ~line 160 except the decision table; whether `LayerSurface`'s fields are
public; the KDE font's clock widths; Plasma's real padding for 36 / 30 px panels. Nothing was compiled or run.
