# Mass Effect KDE theme

Two matching themes, generated from one palette in `gen_theme.py`:

| Theme | Look | Selection | Focus |
|---|---|---|---|
| **Mass Effect Citadel** (ME1) | navy ground, cyan borders, HUD-cyan text | orange | cyan |
| **Mass Effect Omega** (ME2) | dark brown ground, bronze borders, cream text | lime | amber |

Each is a **KDE color scheme** (Plasma, window title bars, Qt apps that use the system palette),
a **Kvantum theme** (the actual widget shapes and fills in Qt apps), a **gradient icon pack**, a
**Plasma Style** (the panel, popups, tooltips and dialogs — the "everywhere else" Kvantum can't
reach, since it only skins QWidget apps), and a **GTK3/GTK4 theme** (GIMP, Firefox, most GNOME apps).
You need the color scheme alongside Kvantum and the Plasma Style: title bars and Plasma's own chrome
take their colors from the color scheme, not from either of the other two.

Citadel's text is `#CCFFFF`, the same light cyan the HUD widgets use (`COLOR_FONT` in
`src/main.rs`), not white; the light end of its icon gradient and Kvantum grey ramp follow it. The
HUD's green value colour (`#52E280`) is already the theme's positive colour. Omega's text is a warm
cream, since cyan text would clash with its brown ground.

## Install

```
python3 theme/gen_theme.py /tmp/me-theme --install
```

This writes to `~/.local/share/color-schemes/` and `~/.config/Kvantum/` and prints the contrast
ratio of every text pair (all pass 4.5:1). It does not switch anything on. The icons are a second
command, see below.

The Kvantum theme is generated from **two bases** (see `BASES` in `gen_theme.py`): the primary one
is KvSimplicityDark (`MassEffectCitadel`/`MassEffectOmega`), and the original KvFlat-based version
is kept alongside it, not replaced, under a `-KvFlat` suffix (`MassEffectCitadel-KvFlat`/
`MassEffectOmega-KvFlat`) — both fully reproducible from source, both installed every time you run
the command above.

## Switch on

```
plasma-apply-colorscheme MassEffectCitadel
kvantummanager --set MassEffectCitadel
```

Use `MassEffectOmega` for the amber one, or add `-KvFlat` to either name for the original
KvFlat-based version instead. Restart Qt apps to see Kvantum changes.
To go back, run the same two commands with your previous color scheme and Kvantum theme
(`plasma-apply-colorscheme --list-schemes` and `~/.config/Kvantum/kvantum.kvconfig` show them).

## How the Kvantum theme is made

The primary base is the system's **KvSimplicityDark** theme; the original **KvFlat** base is kept
alongside it (`-KvFlat` suffix), not replaced — see `BASES` in `gen_theme.py`. Both are read from
`/usr/share/Kvantum/` when you generate and not stored in this repo (both GPL, by Tsu Jan; the
result is derived from them). KvSimplicityDark became the primary one after tracing an indent
complaint all the way into Kvantum's own C++ (`SE_LineEditContents`, see below) and confirming it's
an engine-level cap unrelated to the base theme, present in every Kvantum theme including totally
untouched ones — the switch happened anyway, for KvSimplicityDark's own translucency/blur `[Hacks]`
set and because its `dialog`/`window` elements already had (inconsistent) gradients of their own to
build on. Two steps, run once per base:

1. **Recolour.** The SVG uses mostly neutral greys plus one blue family (62 distinct hex values,
   more than KvFlat's much smaller palette), so greys map onto the theme's ground ramp and the blue
   family onto focus/selection by hue band, keeping lightness so hover, pressed and disabled states
   keep their relative contrast.
2. **Chamfer and gradient.** The button, tool button, text field and plain-frame elements are removed
   and rebuilt under the same ids, with the top-left and bottom-right corners cut (the shape of the
   panels in the Shell Draft) and a subtle top-to-bottom gradient fill. `window-normal`/`dialog-normal`
   (KvSimplicityDark's own flat window fill and its separate, differently-sourced dialog gradient) are
   removed and rebuilt the same way, as one consistent gradient tile Kvantum stretches over each —
   `[WindowTranslucent]`/`[DialogTranslucent]` already point `interior.element` at exactly those ids,
   so no kvconfig change is needed there. The generator fails if any reference inside the SVG is left
   dangling. The cut is 6 px (`CHAMFER`) — see below for why that number barely matters any more.

The kvconfig's declared `frame.*` width doesn't have to match `CHAMFER`: Kvantum always stretches a
piece's SVG art to whatever `frame.*` says (confirmed against its own `rendering.cpp` — `renderElement()`
scales to the passed bounds regardless of the piece's native size), so the two are independent knobs —
and since the whole corner box is always chamfered edge to edge, the *declared* `frame.*` is what
actually controls the chamfer's visual size too, not `CHAMFER`. The one hard constraint: `frame.top`,
`bottom`, `left` and `right` must be equal on all four sides for a given family, or the corner gets
stretched non-uniformly and the 45° cut warps into some other angle — confirmed live after an earlier
asymmetric version (bigger `frame.left/right` than `frame.top/bottom`) made every chamfered corner in
the theme look distorted. So `frame.*` stays uniform everywhere, at each section's own true stock
number (identical between both bases: confirmed line by line, KvFlat and KvSimplicityDark use the
same `PanelButtonCommand`/`GenericFrame`/`IndicatorSpinBox` numbers) plus a small `CHAMFER_BUMP`
(currently 1, applied equally to all four sides — "a slightly bigger chamfer"):
`PanelButtonCommand`/`IndicatorSpinBox` 3→4, `GenericFrame` 4→5.
The separate horizontal-only inset some fields wanted lives entirely in `text.margin.left/right`
instead (`PanelButtonCommand` 3→5, `LineEdit` 2→4) — text position has no corner geometry to distort,
so it's free to differ from `top`/`bottom` without any of the above risk.

**Kvantum engine limitation, patched separately from the theme:** genuinely editable, fixed-width
fields (`minimumWidth() == maximumWidth()`, true of most spin-box numeric entries) hit a hardcoded
cap in Kvantum's own `SE_LineEditContents`: `lspec.left = qMin(lspec.left, 2)`, unconditionally,
regardless of any `text.margin.left` a theme declares — confirmed directly in Kvantum's C++ source
and confirmed live by testing a from-scratch Kvantum reset and multiple untouched themes, all
showing the identical cap. Not a bug: [tsujan/Kvantum#647](https://github.com/tsujan/Kvantum/issues/647)
and [#721](https://github.com/tsujan/Kvantum/issues/721) confirm it's a deliberate defensive
workaround (added in commit `d4f501d4`, Jan 2015) for apps — notably KDE's own QML/Qt Quick Settings
dialogs — that hard-code too-small widget sizes; no `.kvconfig` key disables it. The read-only
combo-box dropdowns aren't affected (different code path, `CE_ComboBoxLabel`/`renderLabel`, which
does respect the theme's frame/label spec).

`theme/kvantum-lineedit-indent.patch` disables that specific cap in Kvantum's own source (not this
project's generator output — Kvantum itself). Verified with an isolated Qt6 test harness comparing
`style()->subElementRect(SE_LineEditContents, ...)` on an artificially fixed-width `QLineEdit`
between the system's unpatched plugin and a patched build of the same theme: **x=5 unpatched,
x=8 patched**. Trade-off: this removes a safety margin, so an app whose available space genuinely
is too small could now show overflow/clipped text there instead of Kvantum shrinking defensively -
nothing like that was observed in testing here, but it hasn't been exhaustively checked. Build and
install as a user-local override (no system files touched, nothing needs root):

```
git clone https://github.com/tsujan/Kvantum path/to/kvantum-src
cd path/to/kvantum-src
git apply /path/to/theme/kvantum-lineedit-indent.patch
cmake -S Kvantum -B build -DCMAKE_BUILD_TYPE=Release
cmake --build build -j$(nproc)
mkdir -p ~/.local/share/kvantum-patched/plugins/styles
cp build/style/libkvantum.so ~/.local/share/kvantum-patched/plugins/styles/
```

Then export `QT_PLUGIN_PATH=~/.local/share/kvantum-patched/plugins:$QT_PLUGIN_PATH` for whichever
scope you want this to apply to (a single app's launch, or session-wide via
`~/.config/plasma-workspace/env/`) — Qt searches `QT_PLUGIN_PATH` entries before its compiled-in
default, so this shadows the system plugin without ever touching `/usr/lib/qt6/plugins/`.

The generator also checks contrast at both ends of every gradient and for text on every state it
rebuilt (62 checks across the two themes, all pass), and rejects the build below 4.5:1.

### `apply-global-theme.sh`

```
theme/apply-global-theme.sh ME-Citadel|YoRHaOS
```

KDE's own `lookandfeeltool -a <theme>` only propagates a fixed list of component types from a Global
Theme's `contents/defaults` (colour scheme, icons, cursor, splash, widget style, window decoration) —
confirmed empirically: after `lookandfeeltool -a YoRHaOS`, `LookAndFeelPackage` switches in `kdeglobals`
but `font=` and Panel Colorizer's deeply-nested `presetAutoloading` (governing whether the blank-desktop
panel state is transparent or opaque) both stay untouched, even though both are declared in the theme's
own `contents/defaults`. This script does what `lookandfeeltool` doesn't: writes the font keys via
`kwriteconfig6` and the Panel Colorizer preset via Plasma scripting, in addition to calling
`lookandfeeltool -a` for everything it does handle correctly. Use it instead of System Settings'
Global Theme page to switch between the two themes with fonts and panel transparency actually
following along.

## Plasma Style: panel, popups, tooltips and dialogs

```
python3 theme/gen_plasma_style.py /tmp/me-style --install
plasma-apply-desktoptheme MassEffectCitadel   # or MassEffectOmega
systemctl --user restart plasma-plasmashell   # after RE-installing over a theme that is in use
```

Reinstalling replaces the theme's files under a running plasmashell, which keeps its own cached
copy of the SVGs and their element rectangles; the result can be missing or mismatched pieces
(for example start-menu highlights that vanish) until the shell is restarted.

This is the "Plasma Style" in System Settings > Appearance (internally called the desktoptheme) —
a fork of the system's active **Breeze** (by the KDE Visual Design Group, LGPL), read from
`/usr/share/plasma/desktoptheme/default` at generation time and never stored in this repo.

Every Breeze SVG already recolours itself through CSS classes like `.ColorScheme-Background` and
`.ColorScheme-ViewFocus`, resolved at runtime against whichever KDE color scheme is active — the
same mechanism the icon fork's `currentColor` uses. Because MassEffectCitadel/Omega already set
the Window, View and DecorationFocus colors those classes read, most of the retint happens for
free once that color scheme is active; the literal fallback hex in each file's own stylesheet is
also updated, as a defensive fallback for before Plasma substitutes the live palette.

**Chamfered frames (redesigned for Plasma 6.8).** The panel, tooltip, dialog and
`widgets/background` frames are no longer Breeze's rounded shapes with a retinted fill: their nine
9-slice pieces are redrawn from scratch by `theme/plasma_chamfer.py` with cut corners, matching the
Kvantum theme and the HUD. Sizes are in `CHAMFER_SIZE` in `gen_plasma_style.py` (corner piece 8
units for panel/tooltip, 12 for dialogs). Details:

- **Shape.** Each corner piece is a hexagonal border band plus a pentagonal fill. The cut is
  `c - 0.414 * thickness`, which makes the band's inner edge land exactly on the piece boundary, so
  the diagonal border has the same thickness as the straight edges and meets them with a clean mitre.
- **Which corners.** Panels, tooltips and `widgets/background` are cut on all four corners.
  `dialogs/background` (Plasma's popup window frame: the start menu, the volume/brightness OSD, the
  virtual-desktop-switch OSD and the notification popups) is cut on only two opposite corners, the
  other two stay square with an L-shaped border. The diagonal is one switch, `ACTIVE_DIAGONAL` in
  `gen_plasma_style.py`: currently **`"tr-bl"` (top-right and bottom-left)**; the blur masks, the
  header and footer bars, and the highlights (start-menu rows, taskbar buttons) all follow it.
  **To revert to the earlier top-left/bottom-right**: set `ACTIVE_DIAGONAL = "tl-br"`, rebuild and
  install (`gen_plasma_style.py <out-dir> --install`) and restart plasmashell; or, with no rebuild, copy
  `scratch/plasma68/installed-before-swap/MassEffect{Citadel,Omega}` back over the two directories in
  `~/.local/share/plasma/desktoptheme/`. The Kvantum theme (Qt apps' buttons and menus, built by
  `gen_theme.py`) is a separate generator and still cuts top-left/bottom-right.
- **Gradient fill.** The top row of pieces is solid `win_top`, the bottom row solid `win_bottom`,
  and `left`/`center`/`right` carry the top-to-bottom gradient (same tokens as the Kvantum window
  gradient). Breeze's `hint-tile-center` marker is removed and `hint-stretch-borders` added:
  tiling a gradient piece would repeat it every few units down a tall popup, stretching runs it
  once. Base opacity is **0.90** (it was 0.65, 0.75, then 0.80): at 0.80 a popup over a dark
  terminal still came out with a red cast, (18,47,90), because the backdrop leaked 20%; at 0.90 the
  fill's own colour is what you see. It stays below 1 so the blur still shows. The gradient colours
  are the **taskbar's colour as it appears on screen**, sampled from the user's screenshot: a vivid
  blue with almost no red (HSV saturation ~0.96) from (4,38,89) at the top of the panel to (4,67,137)
  at the bottom (`fill_theme()`; Citadel `#042659 → #044389`). That is a touch brighter than the
  clock bar's art ((5,28,67) → (4,77,147), the previous reference), which on its own read too dim.
  Omega gets the same saturation and brightness at its own hue (`#592D04 → #894504`). Checked by
  rendering a frame over a dark and a light backdrop and sampling its mid colour: (8,52,110) and
  (18,62,120) against the taskbar's ~(4,57,121). The HUD widgets themselves are never edited.
- **Border.** **2 units** wide at **opacity 0.85** (alpha measured from the clock bar, 217/255).
  The first version used the clock bar's 3.7-unit stroke in the scheme's bright focus colour, which
  looked too heavy and too loud live. The colour is now a fixed hex, the focus colour mixed 45%
  toward the scheme's `line` colour (`border_color()`): (56,140,182) for Citadel against the clock
  bar's measured (75,138,180). It no longer follows the scheme live (it is baked in at generation).
- **Blur masks.** The `mask-*` pieces get the same chamfered silhouette, cut 1 unit deeper than the
  visible shape (Breeze does the same: the SVG edge is antialiased, the mask is not).
- **Variant sets.** Breeze ships the frames four times (default, `translucent/`, `opaque/`,
  `solid/`) and Plasma picks one from the user's transparency and contrast settings. Earlier
  versions only styled the default set, so any other setting showed stock Breeze. All four are
  now chamfered, with fill opacity 0.90 / 0.75 / 0.90 / 1.0. The `opaque/` set (what the panel and
  popups use when a window is maximized) carries the same HUD-widget gradient and level as the
  default set by request, instead of a near-solid 0.97, and has blur masks added (Breeze's own
  `opaque/` frames have none, so Plasma never requested blur for them). Whether Plasma then asks
  KWin to blur in "opaque" mode is unverified. (`opaque/widgets/background` does not
  exist in Breeze.)
- **Shadows: removed (switch `FRAME_SHADOWS`).** Plasma builds the drop shadow from 8 tiles and KWin
  anchors each at its outer edge. Breeze's corner tiles are `margin + 6` square, built around a small
  rounded corner, so with a chamfer about 11 units deep the shadow kept following the original
  rectangle: a straight dark edge hung beside the cut (seen in a live screenshot of the OSD on a
  bright video; the cut triangle itself was see-through). A first fix rebuilt the cut corners' tiles
  to follow the cut (`chamfer_shadow_corners()`: thin black layers, the shape grown by 1..10 units with
  the shape cut out, stacked to Breeze's own falloff 0.2, 0.1, 0.05, 0.025, 0), but that put a shadow
  tint inside the cut triangle, which still read as not properly transparent. So the chamfered frames
  now carry **no `shadow-*` elements at all** (`FRAME_SHADOWS = False`) and Plasma draws no drop
  shadow; the 2-unit border carries the edge. Set `FRAME_SHADOWS = True` to get the cut-following
  shadows back (the corners that stay square keep Breeze's tile, squared off by
  `square_shadow_corners()`).
- **Notification popups.** They are Plasma windows like the OSDs and the start menu (the applet's
  `NotificationPopup` is a `PlasmaQuick::PlasmaWindow`), so they draw the same `dialogs/background`
  frame and share its corner choice. The Plasma Style cannot give notifications a different
  chamfer from the other popups; `ACTIVE_DIAGONAL` flips all of them together.
- **Untouched.** `hint-*` (content margins) and `thick-*` stay Breeze's, so layout is unchanged.
  The new pieces sit in canvas space to the right of Breeze's old content (the old pieces are
  deleted), so nothing overlaps; the canvas just grows.
- **Highlights (start menu and taskbar).** `widgets/viewitem.svg` (list rows: selected, hover,
  selected+hover) and `widgets/tasks.svg` (taskbar buttons: normal, hover, focus, attention,
  minimized, progress, in all four panel orientations) get the same chamfered pieces
  (`chamfer_highlights()`, corner 6, line 2; start-menu outlines 1), cut on only two corners,
  the same diagonal as the popups (`ACTIVE_DIAGONAL`, now top-right and bottom-left; see "Which
  corners"), with the other two square (an L-shaped border). Colour classes and opacities
  are Breeze's own. For `tasks`, Breeze marks a state's accent line with a higher group opacity
  on one side's pieces (`north-` = bottom, `west-` = right, `east-` = left). That strongest
  opacity is applied as a border band around the whole outline (all four edges and corners), so
  the highlight is a closed chamfered outline instead of a single line; the faint fill is
  unchanged, and `minimized` (no line in Breeze) stays borderless.
  **Merged seams (taskbar only).** The task manager lays its buttons out with zero spacing (the
  applet's grid has `spacing: 0`; the gap you may expect comes from the frame's own margins), so two
  neighbours' borders touch and used to add up to a double-thick line, as a screenshot with two
  open tasks showed. A theme cannot know which button has a neighbour (a state is picked only by
  button state and panel edge), so each button's border on the sides where neighbours sit is
  **half** as thick (`SEAM_SHARE = 0.5` in `plasma_chamfer.py`): two of them make one seam of normal
  thickness, like tabs sharing an edge. For a horizontal panel (no prefix or `north-`) that is the
  left and right border; for the `west-`/`east-` prefixes of a vertical panel it is top and bottom.
  The cost: the first and last button have an outer side half as thick as their other borders. The
  start menu's rows are not merged. Checked through KSvg with focus/attention/hover buttons placed
  edge to edge, old against new; not yet seen on the live taskbar.
  **Icon size / content margins.** The task manager subtracts the button frame's margins from the panel
  thickness to get the icon size, so those margins must stay what stock Breeze gives. A prefix with no
  `<prefix>-hint-*-margin` rects gets its margins from the *size of its pieces*, which is what happened
  here: only Breeze's `normal` prefix has hints, so every other prefix (all of the `north-`, `west-`,
  `east-` ones, which are the ones a top or side panel uses, plus `focus`, `hover`, `attention`,
  `minimized`, `progress`) fell from Breeze's 4/3 to 6 on every side with the 6-unit chamfered pieces,
  and the icons on a top panel shrank by 6 units. Fixed by writing explicit hint rects for every
  replaced prefix with Breeze's values (`TASKS_MARGINS_*`, `VIEWITEM_MARGINS` in `gen_plasma_style.py`):
  tasks 4/3/4/3 (left/top/right/bottom) for a horizontal panel, 3/4/3/4 for a vertical one, start menu
  rows 5 on every side. Verified by measuring what KSvg reports for all 24 task prefixes in Breeze and in
  the rebuilt file: identical (`scratch/plasma68/icon-snapshot-*.txt`; `scratch/plasma68/qtest/margins-run.sh
  FILE prefix,prefix,...` repeats the measurement, e.g. after a Plasma update). The panel, tooltip and dialog
  frames were never affected (their hints are kept). On this machine the top panel (id 473, 30 px, the
  internal display: Plasma screen 1, `eDP-1`) is the one that uses the `north-` prefixes.
  **Tight taskbar buttons (by request).** Reading the task manager's own code (its QML is embedded in the
  applet's plugin) gives the exact rules for a horizontal panel: icon size = row height - (frame top +
  bottom margins); button width (icons only) = row height + (left + right margins) x `iconSpacing`. So the
  top/bottom margin is the room around the icon, and any left/right margin only makes the button wider than
  tall (Breeze's 4/3/4/3 gives a button 8 wider than the row is tall). The buttons are now: top/bottom margin
  `TASK_ICON_PAD` = 2 (the border thickness: the least that keeps the icon off the border, so the icon is 2
  units bigger than with Breeze's 3) and left/right margin 0 (the button is as wide as it is tall); on a
  vertical panel the roles swap. The bottom panel's `normal` prefix, which had Breeze's own hints (4 on every
  side), is replaced too, so its icons grow by 4. A real-icon render showed the catch: a square icon's corner
  sits `TASK_ICON_PAD` from the button's corner on both axes and the diagonal border's inner edge is at
  (corner size + border) along x+y, so the icon clears it only if 2 x pad >= corner size + border; a 6-unit
  chamfer cut into the terminal icon. Clearing it would need a taskbar chamfer of only
  `TASKS_CLEAR_SIZE` = 2 (a barely visible bevel; a pad of 3 gives a 4-unit chamfer but icons only as big as
  Breeze's). **By request the full 6-unit chamfer is kept** (`TASKS_HIGHLIGHT_SIZE = HIGHLIGHT_SIZE`), so an icon
  that is a full square (the terminal icon) touches the diagonal border at its two cut corners, while icons with
  rounded or transparent corners (the file manager's) are unaffected. Set `TASKS_HIGHLIGHT_SIZE =
  TASKS_CLEAR_SIZE` for a chamfer that never touches an icon. `TASKS_TIGHT = False` restores Breeze's margins.
  Checked by measuring all 24 prefixes through KSvg and by a layout emulation with real icons; not yet seen on
  the live panels, and the emulation assumes the icon is centred in an icons-only button.

`widgets/translucentbackground.svg` gets the opacity drop only (different authoring, no masks or
shadows). `widgets/frame.svg`, `button.svg`, `lineedit.svg` and `listitem.svg` get the retint only,
no border or gradient — they carry many path variants for hover/focus/disabled states and would
need a per-file check. `widgets/toolbar.svg` keeps its earlier recolouring (not chamfered).

**Header and footer bars** (`widgets/plasmoidheading.svg`: the user name/search row and the
Applications/Places/power row of the start menu, and similar bars in other popups) are rebuilt by
`chamfer_heading()`. Plasma lays them inside the popup's content rectangle, 4 units in from the
frame, so Breeze's square/rounded corners could not follow the frame's diagonal border: they poked
past it or filled the cut. Now the header's top corners and the footer's bottom corners are cut along
the full diagonal of their 6-unit corner box, which runs parallel to the frame's inner border edge. The
fill is one flat tint (theme `bg` at 0.35) rather than the frame gradient again, which had stacked a
second translucent layer and restarted its gradient inside each bar; the divider is 1 unit in the
frame's border colour. Checked in KSvg with a mock popup (frame + header + footer).

Verified: all 9 pieces, 9 masks (where the source had masks), shadows and hints present in the
built files; then each of the 15 frames was assembled into a stretched 9-slice preview PNG with
`rsvg-convert` (pieces placed with `<use>` and per-piece scale transforms, which mimics
FrameSvg's stretching) and the border, mitres and gradient checked by eye on dark and light
backdrops. That is a simulation: it has not been checked in a live Plasma session yet, and
`--install` has not been run for this redesign — see "Not done yet".

## Blur

`kwin-effects-better-blur-dx` is the active blur effect (`~/.config/kwinrc`:
`better_blur_dxEnabled=true`, stock `blurEnabled=false`). **KWin loads effect plugins built for its own
exact version**: after the Plasma 6.8 update the old build was refused (`journalctl --user -b
_COMM=kwin_wayland -g rebuilt`) until it was rebuilt (2.6.0 or newer), and a plugin that failed to
load is not retried by itself, so check `qdbus6 org.kde.KWin /Effects
org.kde.kwin.Effects.isEffectLoaded better_blur_dx` and, if false, `loadEffect better_blur_dx`.

Its settings (`[Effect-better-blur-dx]` in kwinrc) are `BlurStrength`, `Brightness`, `Contrast`,
`Saturation`, `NoiseStrength`, `CornerRadius` and refraction options; there is **no tint or hue control**.
To keep translucent surfaces on-palette instead of showing the backdrop's own colours, two things
work together: the Plasma Style's blue fill gradient at 0.90 (above) and `Saturation=0.25` here, which
turns the blurred backdrop mostly grey so the fill's blue is the dominant hue. The value was chosen
without a documented range (the package ships no schema; the slider is labelled None to Strong), so
treat 0.25 as a starting point: adjust it in System Settings > Window Management > Desktop Effects >
Better Blur DX, or delete the `Saturation` line to return to the built-in default. The whole file
as it was before is in `scratch/plasma68/kwinrc.backup-before-saturation` (scratch, not committed).

What this theme contributes to blur is transparency for it to show through: the panel, tooltip,
notification/dialog and translucent-popup backgrounds all lower their fill opacity (above), and
Plasma's own panel/popup code already requests a blur region from the active desktoptheme's mask
whenever the background isn't fully opaque — confirmed directly (not assumed) in an earlier pass of
this project, by toggling the panel's own background hint between `DefaultBackground` and
`NoBackground` and finding blur present in the first case and absent in the second, with no other
setting involved. Panel Colorizer's own `blurBehind` option is a separate, unrelated switch (it
only matters if Colorizer draws its own custom-shaped background instead of the native one) and
doesn't need to be touched for this.

The panel's own tint level — separate from both the Plasma Style's SVG opacity and KWin's blur
tuning — is set by Panel Colorizer's `nativePanel.background.opacity`, which multiplies whatever
the active desktoptheme draws. `~/.config/panel-colorizer/presets/ME-Panel-Glass/settings.json`
(applied for a visible, non-maximized window — the "Glass" state) had this at `0`, which is full
transparency and masks the Plasma Style's own tint entirely regardless of what the SVG says; it's
then `0.65` (chosen to match the Plasma Style's old 0.65), and is now `1`. Because this value
multiplies the SVG's own alpha, `0.65` made the panel's effective fill 0.90 x 0.65 = ~0.59, lighter
than the popups (0.90); at `1` the Glass panel is exactly the style's 0.90, the same as
`ME-Panel-Opaque` (already `1`). The two presets are now equivalent in tint; `ME-Panel-Clear`
(blank desktop, fully transparent) is untouched. The Glass preset's previous version is in
`scratch/plasma68/ME-Panel-Glass.settings.backup.json` (scratch, not committed). Panel Colorizer
re-reads a preset when it is applied, so restart plasmashell (or reapply the preset) to see it.

The HUD widgets' own PNG backgrounds are **not** edited and stay as they are; the aim is only that the
translucent-plus-blurred surfaces of the Plasma shell (panel, popups, tooltips, OSDs) land on a
saturated blue like the clock bar's. (A first attempt scaled the HUD art's alpha; that was reverted
with `git checkout`, and the unused adjusted copies in `scratch/plasma68/hud-assets/` can be
deleted.) Every blurred window also gets the `Saturation` setting above, since that is a property
of the blur effect. Konsole and the Kvantum art have no transparency (Konsole `Opacity=1`; every
Kvantum fill is opaque), so there was nothing to change there.

## Icons: YAMIS Citadel and YAMIS Omega

```
python3 theme/gen_icons.py /tmp/me-icons --install
```

A fork of the installed **YAMIS** icon pack (by Dirn, GPL-3.0, read from
`~/.local/share/icons/YAMIS` and not stored in this repo; the forks keep its LICENSE, Authors and
changelog and add a NOTICE). YAMIS icons are one flat colour, every shape filled or stroked with
`currentColor`. Here each such fill and stroke becomes **one vertical gradient per icon**: light at
the top, the palette colour at the bottom (Citadel `#CCFFFF` to `#4DB3E6`, Omega cream to amber),
with the few accent-class parts in orange or lime.

The gradient is defined in the icon's own coordinate space and each shape gets a copy whose
`gradientTransform` cancels the shape's own transforms. A plain per-shape gradient would make
horizontal lines vanish (zero-height box) and give every small shape its own gradient. All 3,842
icons that use `currentColor` were converted with no shape needing a fallback; the 38 that carry
their own colours (app logos) are untouched. Checked on all of them, both variants: XML parses,
QtSvg accepts every file, no `currentColor` paint left, alpha coverage within 2% of the original
(so nothing stopped painting), and all 1,944 symlinks intact. Rendered in QtSvg and librsvg the
result is the same. 7 icons already had a dangling clip-path reference in YAMIS itself.

Select **YAMIS Citadel** or **YAMIS Omega** in System Settings > Icons. They are for dark
surfaces.

### App icons YAMIS doesn't cover: `theme/icon-additions/`

A few apps used on this machine (MATLAB, Euro Office Lite, Cloudflare One Client, OpenSnitch, Claude
Desktop, DistroShelf, SOLIDWORKS, AngrySearch, Persepolis, Ghidra, ideaMaker, LTspice, Ludusavi, Teams for Linux, Waydroid Helper, HP Device Manager, Nextcloud, Solaar) had no YAMIS icon at all, so their desktop entries fell back to their raw
multi-colour brand icons instead of YAMIS's flat style. `theme/icon-additions/` holds hand-built
replacements, redrawn (not auto-traced) in YAMIS's own flat `currentColor` convention, split across
two directories that mirror YAMIS's own layout: `apps/scalable/` for window/taskbar/app-menu icons
(`Context=Applications`, matches each app's `Icon=` `.desktop` key) and `status/scalable/` for
system-tray/status glyphs (`Context=Status`, matching YAMIS's own `status/scalable/` — e.g.
`state-connected.svg`, `firewall-applet-panic.svg`). `build_additions_theme()` declares both
directories in the generated `YAMIS-MassEffect-Apps/index.theme`; `YAMIS-Citadel`/`YAMIS-Omega` need
no change since they copy YAMIS's own `index.theme`, which already lists `status/scalable`.

- `matlab.svg` (apps) — MATLAB's flame mark, from the Papirus icon theme, background tile removed and
  the mark rescaled to fill the canvas (measured via alpha-bbox at high-res render, not hand-parsed
  from the curve data — matched against the ~8% margin convention measured across a dozen real YAMIS
  icons).
- `euro-office-lite.svg` (apps) — Euro Office Lite's "EO" mark, measured directly from hicolor's
  raster icon: exact vertex/circle coordinates recovered via connected-component labelling and
  convex-hull simplification of the actual PNG pixels, not eyeballed. Background tile removed, mark
  rescaled.
- `zero-trust-orange.svg` (apps) — Cloudflare One Client's *app* icon (the mark `Icon=zero-trust-orange`
  in `com.cloudflare.WarpTaskbar.desktop`/`com.cloudflare.warp.desktop` resolves to). Upstream YAMIS
  gained its own icon for this after the installed copy here predates it, so this is upstream's own
  file, used verbatim.
- `opensnitch-ui.svg` (apps) and `opensnitch-tray.svg` (status) — OpenSnitch's cloud-with-arrows mark.
  Both are copies of the Papirus icon theme's own `16x16/panel/opensnitch-tray.svg` (already flat
  `currentColor`, the two arrows already cut through the cloud as negative space via its own path
  geometry — not rebuilt by hand), just with `width`/`height` changed from 16 to 64. `opensnitch-ui`
  resolves normally for the window/taskbar icon via `Icon=opensnitch-ui` in OpenSnitch's `.desktop`
  entry. **The live tray glyph itself cannot be intercepted this way**: reading `service.py`'s
  `_setup_icons()`/`_setup_tray()` shows the installed opensnitch-ui (PyQt) build always loads a raw
  `QPixmap` from its own bundled `res/icon-white.svg`/`icon-off.png`/etc. by direct file path, never
  through `QIcon.fromTheme()` — no icon-theme filename reaches it, regardless of directory or name.
- `com.ranfdev.DistroShelf-symbolic.svg` (apps) — DistroShelf's own symbolic mark, copied from
  `hicolor/symbolic/apps/com.ranfdev.DistroShelf-symbolic.svg` as shipped by its Flatpak
  (`com.ranfdev.DistroShelf`), with its fill swapped from a literal `#2e3436` to `currentColor` and
  geometry otherwise untouched. This is the exact `Icon=` name in this machine's *active*
  `~/.local/share/applications/com.ranfdev.DistroShelf.desktop` override (a user-level override that
  takes priority over the Flatpak's own exported `.desktop`, which uses the non-symbolic
  `Icon=com.ranfdev.DistroShelf` instead).
- `claude-desktop.svg` (apps) and `claude-tray.svg` (status) — Claude Desktop's 12-point asterisk
  mark. No vector source exists anywhere in the installed package (checked the Papirus theme and
  every bundled SVG under `resources/ion-dist/` — all onboarding/illustration art, not the logo
  itself), so this was measured from the raster asset's own pixel data: `resources/icon.png`
  (512×512) thresholded on channel values to isolate the cream mark from the orange background,
  traced with Moore-neighbour boundary tracing (8-connectivity; confirmed a single simply-connected
  blob with no interior holes first), then simplified with Douglas-Peucker (epsilon 2.5px in the
  512px source) down to 75 vertices — not eyeballed. `resources/TrayIconLinux(-Dark).png` (64×64) was
  checked separately and is the same mark at the same aspect ratio (bbox exactly square in both
  rasters), so one traced path serves both files. **The live tray glyph cannot be intercepted this
  way either**: `strings`-ing `resources/app.asar` shows Claude Desktop's own Electron code picks its
  tray file by literal bundled filename (`TrayIconLinux.png` or `TrayIconLinux-Dark.png`, chosen by
  GNOME/dark-theme detection, not by any XDG icon name) and loads it by direct path. `claude-desktop`
  under `apps/scalable` *does* correctly override the window/taskbar icon, since `Icon=claude-desktop`
  in the `.desktop` entry is a real hicolor-style theme lookup (confirmed resolving against the
  installed `YAMIS-Citadel` via `QIcon.fromTheme()`).
- `cloudflare-warp-connected.svg` / `cloudflare-warp-disconnected.svg` (status) — the real Cloudflare
  WARP tray cloud mark, distinct from `zero-trust-orange.svg` above (that one is the *app* icon, not
  the tray glyph). Found by querying the live `warp-taskbar` process's own StatusNotifierItem
  properties directly over D-Bus:
  `busctl --user get-property com.cloudflare.WarpTaskbar /org/ayatana/NotificationItem/<id>
  org.kde.StatusNotifierItem IconName`, which returned the literal absolute path
  `/usr/lib/warp/data/flutter_assets/assets/tray_icons/pngs/disconnected.png` — not a theme name at
  all. This confirms the running Flutter app sets its tray icon by direct file path, exactly like
  OpenSnitch and Claude Desktop above, so **neither of these two files can intercept the live tray
  either** — this is a real, verified characteristic of all three apps on this machine, not an
  oversight in this repo's approach. The geometry itself is real vector data, not raster-traced
  despite the tray assets shipping mainly as PNG/ICO: `cloudflare-warp-bin` also ships true vector
  PDFs of each tray state at `.../assets/tray_icons/pdfs/{connected,disconnected,attention,
  attention_disconnected}.pdf`; `pdftocairo -svg` on `connected.pdf` and `disconnected.pdf` recovers
  their exact Bézier path data, used verbatim here inside a `translate()/scale()` sized to match this
  repo's own `zero-trust-orange.svg` margin convention for a wide, full-bleed cloud silhouette (~3%
  left/right margin, vertically centred — measured off `zero-trust-orange.svg` itself via the same
  alpha-bbox technique as `matlab.svg`, rather than reusing the generic ~8% figure that fits a
  taller/squarer mark). `attention.pdf`/`attention_disconnected.pdf` (the same cloud plus a red
  exclamation badge) exist too but weren't converted — a faithful version would need the badge on its
  own `class="ColorScheme-Highlight"` so it takes the accent gradient separately from the cloud body,
  which wasn't done here.
- `solidworks-2022.svg` (apps) — SOLIDWORKS 2022's own application icon: a red cube with a white
  "SW" and a "2022" badge. The name is the `Icon=` key of `~/.local/share/applications/solidworks-2022.desktop`
  (so the theme now supplies the launcher's icon; the PNGs the launcher export put in `hicolor/` stay
  as the fallback for themes without it). The artwork is icon group 11, the first icon resource of
  `SLDWORKS.exe`: the app runs under Wine and ships no icon file, so it was read out of the exe.
  Done twice as a cross-check, with `scratch/solidworks-icon/extract_pe_icons.py` (a small PE
  resource-tree reader, standard library only: type → id → language, then the `.ico` header
  rebuilt from `RT_GROUP_ICON` + `RT_ICON`) and with icoutils' `wrestool --extract --type=14`: the
  same nine groups come out, the `.ico` directories and every image byte match (icoutils only
  appends a short trailer after the images), and the 256 px frame has 0 differing pixels against
  both (`magick compare -metric AE`) and against the installed
  `hicolor/256x256/apps/solidworks-2022.png`. Redrawn from that frame, not copied. Colour mapping,
  as requested: **red = the dynamic colour, white = transparent** (the "SW" letters are real
  holes). The whole icon is ONE shape at full strength, so the generated gradient runs unbroken
  across the icon; the cube's three faces (originally top `#EA2629`, left `#B82025`, right
  `#540404`) are no longer told apart by tone but by a transparent **Y** cut along the cube's three
  inner edges: two arms up to the top face's side corners and a stem down, 1.6 icon units wide,
  taken out of the side faces so the top face keeps its size. The "2022" is **filled** with
  `currentColor`, kept smaller than the cube (55% of its width, about 28 icon units; `YEAR_SHARE`
  in the script, a starting guess for legibility, not a measured limit: readable at 64 px, not at
  16–22 px) and **right-aligned** with the cube's right edge at the bottom margin, so it hangs off
  the cube's lower-right corner like the original badge; its **border is transparent**, a 1.3-unit
  ring around the digits cut out of the cube behind. The cube stays near full size (scale ~0.92);
  the script would shrink it if the "S" and "W" came within one unit of that ring (with a
  full-width year it had to go down to ~0.7, which is why that was changed). The part of the right face the old badge
  covered is recovered by mirroring the (fully visible) left half about the cube's axis. All done as
  black/white masks on a 1024 px canvas (16 px per icon unit) by
  `scratch/solidworks-icon/make_icon.py`: min = AND, max = OR, "A minus B" = min(A, not B), a round
  `Dilate` gives the Y and the border their constant width, an `Open` drops anti-aliasing specks
  (a pale fringe round the "S" fooled the top-face threshold, and a stray pixel above the "0" became
  a dot once it got its own border); then one `potrace` trace, transform baked into the
  coordinates, 8% margin as for the other additions. Rendered through the generated Citadel (blue)
  and Omega (amber) gradients. The "2022" is part of the shape, so it is stale for another
  SolidWorks version. The launcher declares `StartupWMClass=steam_proton`, which is what should tie
  the running window to this entry (and so to this icon in the taskbar); not checked, SolidWorks
  was not running when this was written, so the window's real class is unconfirmed.
- `angrysearch.svg`, `com.github.persepolisdm.persepolis.svg`, `ghidra.svg`, `ideamaker.svg`,
  `ltspice.svg` (apps) — five more, each named after the `Icon=` key of its launcher, all built by
  `scratch/new-app-icons/make_apps.py` (helpers shared with the SolidWorks script), rendered
  through the generated Citadel/Omega gradients before installing. The convention is the pack's
  own: background tile dropped, the mark in `currentColor`, tones as `fill-opacity`, 8% margin.
  - **AngrySearch** — *inverted*, as asked: the app's own svg is a black plate with four soft red
    glowing dots in its lower left; here the **plate** is the mark and the four dots are
    **transparent** rounded-square holes cut through it (one path, even-odd). *Redrawn*, not traced:
    dot size and positions measured on that svg rendered at 700 px (dots ~118 px wide, centres at
    x 147 / 369, y 335 / 552), plate filling the content box with a soft corner radius (the
    original plate is sharp).
  - **Persepolis** — upstream's own five cuneiform wedge paths (white on a red circle in
    `hicolor/scalable/apps/`), circle/shadow/rim dropped, the group's `scale(2)` baked into the
    numbers, refitted. (First attempt was off: a path's first `m` is *absolute*, I had treated it as
    relative and three of the five wedges came out shifted.) Stock YAMIS only had the tray glyph.
  - **Ghidra** — the dragon, traced with `potrace` from the 256 px png (no vector ships). White
    tile and dark ring are dropped by colour (red/orange/brown vs neutral); red/brown body at full
    strength, the orange stripe and the binary digits at 0.55 under it.
  - **ideaMaker** — the red hexagon traced from the 128 px png; the light "i" is a transparent hole,
    the dark inner panel 0.6, the brighter rim 1.0. **Its launcher uses an absolute file path as
    `Icon=`** (`~/AppImages/.icons/ideamaker`), which no icon theme can intercept: the
    icon is in the packs but only shows once that line says `Icon=ideamaker`.
  - **LTspice** — the "LT" mark and its triangle outline, traced from `/usr/share/pixmaps/ltspice.png`
    (256 px) as one shape.
  - **Ludusavi** (`com.github.mtkennerly.ludusavi.svg`) — its own mark: a square frame with four
    dots, an L-shaped bracket and two dots. The Flatpak's vector icon (drawn in Krita) is already
    one flat colour (`#ff6daf`), so it is neither traced nor redrawn: shapes kept exactly as drawn
    (own transforms and strokes included), pink → `currentColor` as attributes (which `gen_icons.py`
    turns into a gradient, strokes too), the `id`s dropped (two shapes both had `shape0`), and only
    the viewBox changed so the mark, measured from a render, is centred with the 8% margin. Script:
    `scratch/new-app-icons/make_ludusavi.py`. Stock YAMIS and Papirus have nothing for it.
  - **Teams for Linux** (`appimagekit-teams-for-linux.svg`) — a tile with a "T" and two people, built
    from a flat orange-pink 256 px logo the user supplied as the base (it replaced a pink variant
    from an earlier image). Named after the `Icon=` of
    `com.github.IsmaelMartinez.teams_for_linux.desktop`; stock YAMIS has Teams icons only under
    `teams-for-linux` / `com.github.IsmaelMartinez.teams_for_linux`, not this key (Papirus has it).
    The base has **real transparency**: the "T" and the gaps between the shapes are empty in its
    alpha channel (the lattice an image viewer shows is a ~1% alpha watermark, far below the 50%
    threshold), so the alpha channel is the mask. **Monotone**, like the global YAMIS style: one
    shape at full-strength `currentColor`, so the Citadel/Omega gradient runs across the whole
    logo. No tones, and no extra thickening of the gaps: the base's own gaps and "T" are already as
    wide as the earlier version after it had been eroded by 12 px. Same raster pipeline as the other
    raster-sourced icons (blurred mask, `potrace`, fitted to the 8% margin); script:
    `scratch/new-app-icons/make_teams2.py` (the earlier pink build, `make_teams.py`, is kept in
    scratch: it cut each shape out by flood fill, added the "T" hole by hand, and had a `GAP_GROW`
    erosion for thicker gaps). Source is 256 px, so edges are slightly soft.
  - **Waydroid Helper, HP Device Manager, Nextcloud, Solaar** — four more, built by
    `scratch/new-app-icons/make_four.py` (white = transparent, one shape each):
    - `com.jaoushingan.WaydroidHelper.svg` — the robot head from a 1024 px render of the app's own
      261 KB svg (stock YAMIS has only a generic `waydroid.svg`): purple dome + antennae over a dark
      lower half, the white "H" a hole. Monotone has no tone to tell dome from lower half, so a thin
      transparent line separates them (each part eroded 8 px of the 1024 px canvas, so they end 1
      unit apart; the same erosion thickens the "H"), with the fit enlarged first to keep the size.
    - `hplip.svg` — the HP logo as a plain disc with the slanted "hp" transparent (chrome shading and
      gloss dropped), from `hp_logo.png` (256 px). **`hplip.desktop` uses an absolute path as
      `Icon=`** (`/usr/share/hplip/data/images/128x128/hp_logo.png`), so a theme can't supply it
      until that line says `Icon=hplip`.
    - `nextcloud_desktop.svg` — the app's disc with its three white rings transparent, from the
      512 px png the AppImage launcher uses. Stock YAMIS already has `nextcloud.svg` (the rings
      alone); this is the disc version under the AppImage icon's name. **Same absolute-path caveat**:
      `nextcloud_desktop.desktop` needs `Icon=nextcloud_desktop` (or YAMIS's own `Icon=nextcloud`).
    - `solaar.svg` — reused as drawn from `hicolor/scalable/apps/solaar.svg`: upstream's rounded frame
      and six-spoke star are one path, the same teal either way, told apart only by a dark outline.
      With an even-odd fill the frame is the filled shape and the **star is a transparent hole**,
      while upstream's separate centre circle stays as a **solid disc** inside it (the core is ringed
      by a gap, like a sun); outlines dropped, only the viewBox changed (centred, 8% margin).
  Tracing rasters here: the mask is blurred slightly (`-blur 0x2.5`) and thresholded before `potrace`
  (`--turdsize 25 --alphamax 1.2 --opttolerance 1.0`), because tracing the raw upscale made 70–90 KB
  files out of staircase edges; the results are 13–23 KB, still bigger than the hand-built ones
  (1–4 KB).

`gen_icons.py`'s `build()` walks `icon-additions/` as a second source after the installed YAMIS copy,
so `YAMIS-Citadel`/`YAMIS-Omega` gradient-colour every file above the same as everything else
(verified: all 10 show up in the `converted` count, not `untouched`, and each name resolves via
`QIcon.fromTheme()` against the installed `YAMIS-Citadel` theme). They're also installed as a
separate small `YAMIS-MassEffect-Apps` theme that does `Inherits=YAMIS` in its `index.theme` instead
of copying it — select it for the stock YAMIS look everywhere else, plus these icons, still tracking
the live KDE colour scheme like the rest of YAMIS (`build_additions_theme()`).

**Tray icons in general, on this machine:** every status-icon-shaped app checked while building this
list (OpenSnitch, Claude Desktop, Cloudflare WARP) turned out to set its live system-tray glyph by a
direct bundled file path rather than an XDG icon-theme name, so `status/scalable/` overrides only
help apps that genuinely do a themed lookup for their tray icon (confirmed working in general via the
pre-existing `state-connected.svg`-style icons YAMIS/Papirus already ship) — none of the three checked
here are such an app. The files are still included because they're correct, real, properly-sourced
YAMIS-style conversions of the actual glyphs, useful if any of these apps changes how it loads its
tray icon, or for any app that does support themed status icons.

`matlab.svg` and `euro-office-lite.svg` (not Cloudflare, already covered by upstream) were prepared as
a real contribution back to upstream YAMIS on Bitbucket. The first attempt stopped at credentials: SSH
push works for git operations, but forking and opening a PR are account actions. A retry through the
user's logged-in Bitbucket session found the actual blocker: Bitbucket Cloud refuses the fork with
**"Forking to a different workspace is not allowed"**, because Atlassian deprecated cross-workspace
forks (new forks only inside the parent repository's workspace, effective 1 July 2026 after a delay from
27 February, per Atlassian's "Fork a repository" page). That is a server-side rule, so no CLI or API
route changes it: an outside contributor can no longer open a fork-based PR on Bitbucket at all, and
upstream has no issue tracker either. What is prepared instead (in `scratch/`, not in this repo's
tracked files): a one-commit patch of nine icons made to upstream's monochrome convention (the two that
use opacity tones in the packs, Ghidra and ideaMaker, as flat one-tone versions) and a draft message to
the maintainer. Nothing was sent.

**Limit that matters:** YAMIS only contains about 38 action icons and inherits the rest from
`Papirus-Dark`, `breeze-dark` and others. Icons that come from those (toolbar glyphs such as
go-previous, document-save, the tick in a Yes button) stay flat. They use the same `currentColor`
mechanism, so the fork can be extended to them (a much larger set, under Papirus's and Breeze's own
licences), but that is not done.

## GTK apps: MassEffectCitadel-gtk and MassEffectOmega-gtk

```
python3 theme/gen_gtk.py /tmp/me-gtk --install
```

KDE Plasma desktops routinely run GTK3 and GTK4 apps (Firefox, GIMP, most GNOME apps) alongside
Kvantum-skinned Qt ones, and until now nothing in this palette suite touched them — this was the
last item on the "Not done yet" list below.

A fork of the installed **Breeze-Dark** GTK theme, by the KDE Visual Design Group (LGPL), read from
`/usr/share/themes/Breeze-Dark` at generation time and not stored in this repo — the same base and
licence `gen_plasma_style.py` already forks for the Plasma Style, so the desktop's Qt and GTK chrome
speak the same design language. Breeze-Dark ships genuine **gtk-3.0 and gtk-4.0** stylesheets (not
one symlinked to the other), and both centralise their entire palette through **`@define-color`** at
the top of the file: 78 literal swatches (solid hex or `rgba()`), aliased by ~90 GTK-API-named colours
that the 4000+ lines of selectors below them reference exclusively by `@variable` — confirmed, not
assumed (see below). That means this recolour does **not** need KvFlat's hue-banding guess
(`make_mapper` in `gen_theme.py`) across an anonymous sea of hex values: Breeze's own variable *names*
already carry the semantic role (`theme_bg_color`, `warning_color`, `theme_selected_bg_color`, ...),
so `gen_gtk.py`'s `ROLES` table maps each of the 78 raw swatches to a palette token **by name**, once,
and the alias layer plus the rest of the stylesheet pick up the new palette for free.

Two literal hex values were found escaping the `@define-color` block into the stylesheet body itself
— `color: #da4453;` in a notebook-tab hover rule, and `mix(#fcfcfc,#202326,0.1)` in a sidebar-header
separator rule, both in gtk-3.0 and gtk-4.0 — duplicates of values already covered by named tokens
(`error_color` / `theme_fg_color` + `theme_bg_color`). Fixed by two exact, count-checked
substitutions (`fix_body_literals`), not a blanket hex sweep. Every other `mix()`/`shade()`/`alpha()`
call in the body was checked and takes only `@variable` arguments or the `currentColor` CSS keyword
(which resolves to the element's own already-themed `color:`, not a literal); the handful of bare
`white`/`black` literals left in the body are the colour-picker's own swatch-overlay text and the
print-dialog paper background — both intentionally palette-independent, same as
`print_paper_backdrop_breeze` itself, and confirmed unrelated by reading each one's selector.

The GTK **headerbar/CSD titlebar fill** (`theme_titlebar_background_breeze`/`_backdrop`) is mapped to
`bg`/`panel` rather than the generic window-background pair, matching `gen_theme.py`'s own KDE `[WM]`
section (`activeBackground=bg`, `inactiveBackground=panel`) exactly — so a GTK app's client-side
titlebar reads as the same colour as a Qt app's KWin-drawn one, not a shade Breeze happened to pick on
its own. The single Breeze blue used for both "selected" and "hover/focus ring" is split the same way
the rest of this project already splits it: selection fills (`theme_selected_bg_color` and its
variants) go to `accent`, hover/focus rings and fills go to `focus`, mirroring KDE's own
`Colors:Selection` vs `DecorationFocus`. Text drawn *on* those fills (`theme_selected_fg_color`,
`theme_button_foreground_active`) picks whichever of `ink`/`on_accent` actually contrasts against
that specific fill (computed per theme, not assumed) — checked: `on_accent` wins by ≥6.7:1 in all 4
cases (both themes, both fills). Disabled-widget text reuses `gen_theme.py`'s own
`disabled.text.color` formula (`mix(muted, panel, 0.45)`) rather than a separate hand-picked value, so
Kvantum and GTK dim disabled text the same amount.

`--install` also calls `sync_user_colors_css()`, which rewrites `~/.config/gtk-{3,4}.0/colors.css`
from the *active* MassEffect*-gtk theme's own `@define-color` block (only the theme currently named
in `~/.config/gtk-3.0/settings.ini`; the other stays untouched until you switch to it and rerun
`--install`). This isn't cosmetic: KDE's `colorreload-gtk-module` owns `gtk.css → colors.css` as a
live "recolour GTK to match the current Plasma colour scheme" mechanism, and loads `colors.css` at
`GTK_STYLE_PROVIDER_PRIORITY_USER` (800) - strictly above any theme's own `gtk.css` at
`PRIORITY_THEME` (200). That means whatever `colorreload` last wrote there silently outranks
`gtk-theme-name`'s actual selection for every `@define-color` name the two files share, regardless
of what settings.ini or `gsettings` say - confirmed by forcing a different `GTK_THEME` in a real
`Gtk.OffscreenWindow` render and finding it still rendered the *old* `colors.css` content, then
flipping `colors.css`'s content alone (settings.ini untouched) and watching the rendered pixels
follow it exactly. `sync_user_colors_css()` never overwrites a `gtk.css` that already has unrelated
rules in it - it only appends the `@import 'colors.css'` line if that import isn't already present.

Not touched: raster `assets/` (arrow/scrollbar glyphs) are copied unchanged — most of Breeze-Dark's
chrome icons are `-gtk-recolor()`'d SVGs that already follow `@theme_text_color_breeze` etc. at
runtime, but a few are plain PNGs with baked-in neutral grey, left alone like this suite already
leaves borders grey rather than accent-coloured everywhere else. `gtk-2.0` is not built (end-of-life,
out of scope). **GTK4 apps built on libadwaita** (GNOME Text Editor, Settings, most new GNOME apps)
mostly ignore `gtk-4.0/gtk.css` and draw from libadwaita's own named colours instead — a limitation of
libadwaita itself, inherited unchanged from Breeze-Dark (which has the exact same gap), not something
this fork can reach without a separate libadwaita override layer.

Verified: the generator's own contrast pass (14 text/fill pairs per theme, all ≥4.5:1 except the
intentionally-dim disabled-text pair, checked against a 1.5:1 sanity floor instead) and a coverage
check that every one of the 78 literal swatches was matched and remapped (fails loudly otherwise, the
same discipline `chamfer_svg` and `add_border` use elsewhere in this project). Both generated
`gtk-3.0/gtk.css` and `gtk-4.0/gtk.css` are then diffed against each other post-recolour and confirmed
to have identical `@define-color` blocks (their Breeze-Dark sources were already confirmed
byte-identical). Beyond that: gtk-3.0's CSS was loaded through a real `Gtk.CssProvider`
(PyGObject) with zero `parsing-error` signals, then actually applied to a `Gtk.OffscreenWindow` —
GTK's own fully in-memory, never-shown-on-any-real-screen window type — containing a label, a
suggested-action button and a text entry built from scratch for this check (no user data), rendered
to a PNG and pixel-sampled. First attempt at this gave a false pass: this machine already has a
live `~/.config/gtk-3.0/gtk.css` → `colors.css` override (KDE's own GTK-sync from whatever Plasma
colour scheme is currently active) loaded at `GTK_STYLE_PROVIDER_PRIORITY_USER`, which silently beat
the test's `PRIORITY_APPLICATION` provider regardless of what CSS was actually loaded — caught by
re-testing with a deliberately unrelated placeholder CSS file and finding the *same* rendered pixel
came back regardless. Fixed by giving the verification-only provider a priority above `USER` (an
in-memory setting scoped to that one throwaway process; nothing on disk was touched), after which
Citadel and Omega rendered distinctly correct (window corner pixel exactly `#0B1A2E` / exactly
`#24140A`, matching each theme's `panel` token bit-for-bit) and visually correct (navy/cyan vs.
brown/amber, screenshots not included here). gtk-4.0 was **not** pixel-rendered this way — GTK4 has
no `Gtk.OffscreenWindow` equivalent, and standing up a real headless X server (Xvfb, not installed on
this machine) to render one was judged out of scope for this pass — so gtk-4.0's correctness rests on
the CSS-parses-cleanly check plus the identical-@define-color-block check against the pixel-verified
gtk-3.0 output, not an independent render of its own.

## Not done yet

- **Still KvFlat's shapes:** group boxes, scrollbars, sliders, check and radio boxes, list rows.
  They are recoloured but not chamfered or gradient-filled (tabs, menus/combo popups and tooltips
  were - see the Kvantum section above for the `[Tab]`/`[Menu]`/`combo_menu`/`tooltip.base.color`
  fixes that brought KvFlat up to Simplicity's level).
- **Still flat, in the Plasma Style:** `frame.svg`, `button.svg`, `lineedit.svg`, `listitem.svg`,
  and `translucentbackground.svg` — retinted only, no gradient or border (see above).
- **Not confirmed live:** the Plasma Style's gradient and border were verified by isolated
  per-piece render and pixel math (see above), not by applying the theme on the live desktop.
- **GTK4 apps on libadwaita** and **gtk-4.0 not pixel-rendered** (CSS-parse + identical-block
  checked against the pixel-verified gtk-3.0 output instead — see above). GTK4 apps built on
  libadwaita (GNOME Text Editor, Settings, most new GNOME apps) mostly ignore gtk-4.0/gtk.css
  regardless - a libadwaita limitation inherited unchanged from Breeze-Dark, not something this
  fork can reach without a separate libadwaita override layer.
- **Window decorations**.
- A Look-and-Feel package that bundles all of it (color scheme, cursor, wallpaper) so one click
  applies everything. Kvantum's theme still has to be set with `kvantummanager`.
