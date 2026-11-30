# Research: ME1-style KWin window decorations

Status: research + mockups only (2026-11-20). Nothing installed, no KWin/Plasma config touched.
Versions checked on this machine: kwin 6.8.2-2.1, kdecoration 6.8.2-1.1, aurorae 6.8.2-1.1, breeze 6.8.2-1.1,
plasma-desktop 6.8.2-1.1. Klassy is NOT installed. Source read from KDE/aurorae and KDE/breeze at branch Plasma/6.8
and the installed headers/QML under /usr.

PRIVATE note: the candidate images below are the owner's extracted game files (scratch/, never committed). The mockups
are drawn from numbers only (hex stops, cut sizes), no game bitmap is embedded in them.

## 1. Candidates from the extracted ME1 UI

Contact sheet (LOOKED at it): `scratch/decor-research/candidates.png` (script: `scratch/decor-research/contact_sheet.py`).
All paths are under `scratch/me-ui-extract/survey/`; values from `survey.md` section 3.

| Role | Best candidate | Path | Key values |
|---|---|---|---|
| Title bar | PCOptions `TitleBar` (and MainMenu `TitleBar`, same look, 800x67) | `PCOptions/crops/title_bar_panel.png`, `MainMenu/crops/title_bar.png` | vertical gradient top #0c2c41 a0.30 -> bottom #4ad0df a0.22-0.25 (over black: #040D14 -> #113034), 1 px rim radial #a3d8e4 -> #5bcce8 a0.70, BR cut 12.7-14, raised tab step 4-6.5 px with a 45 deg ramp at ~20 % of the width, title Biomass_jpn 22-30 #ccffff |
| Title bar (tab variant) | Codex big tab | `PC_Codex/crops/tab_normal.png`, `tab_selected.png` | TL lead-in slant 27, #2e95c0 -> #184867, selected opaque #54899b -> #92b9c2 |
| Border / frame (simple) | Options info panel, Codex list panel rim | `PCOptions/crops/info_panel.png`, `PC_Codex/crops/list_panel_rim.png` | same gradient + 1 px rim; Codex L-rail #285471 a0.8 |
| Border / frame (octagon) | Inventory plate (all four corners cut ~37, notched sides) | `PCInventory/crops/panel_list_frame.png`, `panel_top_pair_frame.png` | rim 1 px #4471b3 a0.60, fill #243760 a0.48 (= #111A2E over black) |
| Dialog frame | MessageBox octagon | `WindowPop/crops/msgbox_composite.png`, `msgbox_frame_texture.png` | all 4 corners cut 23.6, 1.5 px #9ae1e3 outline + 8 px glow, scanline body |
| Close button | The game's "back" button (angled lead-in slash, BL cut, return glyph) | `PC_Codex/crops/exit_button_normal.png` + `exit_button_hover.png`, `MainMenu/crops/back_button_{normal,hover,selected}.png`, `PCOptions/crops/back_button_normal.png` | body #184867 a0.85 -> #257a9e a0.65, band #246997 -> #84c6e1; hover #ba4a01 -> #fe944e with band #ff9900 -> #fedc56; selected #54899b -> #92b9c2 |
| Min / max / restore | Options `DefaultBTN` (square, caps) or Inventory panel-strip button | `PCOptions/crops/button_default_{normal,hover}.png`, `PCInventory/crops/panel_strip_button_{normal,hover}.png` | radial #174868 -> #226e8f, 1 px #3199c6; hover #753002 -> #dc671b + #ff9142; selected #54899b -> #92b9c2 |
| Toggle buttons (keep above, all desktops) | pressed/selected state of the same button | as above | pale cyan = on |
| Scroll bar (for reference, not a deco element) | Options/Codex scrollbar | `PCOptions/crops/scrollbar_normal.png`, `scroll_thumb.png` | track #36598d, ends cut 6, thumb #66ccff a0.729 |
| Selection bar (reference) | MainMenu selection bar | `MainMenu/crops/selection_bar.png` | TL+BR 15 cut, #753002 -> #dc671b, 1 px #ff9c5b |

Fonts: Biomass_jpn is installed (`fc-list` finds it), so mockups use it for the caption. No game closeable "window" with
min/max exists, so min/max glyphs are ours (square, same stroke weight as the return glyph).

## 2. KWin decoration options in Plasma 6.8

Key facts found in the source (Plasma/6.8):

- Aurorae in 6.8 ships TWO plugins: `org.kde.kwin.aurorae` (v1: QML themes) and `org.kde.kwin.aurorae.v2` (SVG themes,
  theme id prefix `__aurorae__svg__`, listed by `v2/decorationthemeprovider.cpp`, needs a `metadata.desktop`).
- v1 (`v1/renderer.cpp`): every decorated window gets its own `QQuickWindow` + `QQuickRenderControl`, its own
  `QOpenGLContext`, an offscreen surface, an FBO, and the frame is read back with `fbo->toImage()` (GPU -> CPU copy)
  whenever it changes. That is the "Aurorae is heavy" reputation.
- v2 (`v2/decoration.cpp`): the SVG theme is painted with `KSvg::FrameSvg::paintFrame` straight into the
  `QPainter` that KDecoration3 hands to `paint()`. No QML, no per-window GL context. So SVG Aurorae themes should be
  cheap in 6.8. I read this from source and did NOT measure it; measure RSS/CPU with 20 windows before trusting it.
- KDecoration3 API (`/usr/include/KDecoration3/kdecoration3/decoration.h`): `paint(QPainter*, QRectF)` (CPU painter),
  `setBorders`, `setBlurRegion(QRegion)` (arbitrary region), `setShadow`, `setOpaque`, and `setBorderRadius(BorderRadius)`
  which only knows ROUND radii (4 corner radii, no chamfer).

### (a) Aurorae SVG theme (v2)

Doc: https://develop.kde.org/docs/plasma/aurorae/ ; source `v1/lib/themeconfig.cpp`, `v2/decoration*.cpp`.

Files in `~/.local/share/aurorae/themes/<Name>/`: `<Name>rc`, `metadata.desktop`, `decoration.svg` (or .svgz), and one SVG per
button: `close, minimize, maximize, restore, alldesktops, keepabove, keepbelow, shade, help, appmenu` (appmenu optional
since Plasma 6.3; the window "menu" button cannot be an SVG, it draws the app icon).

- `decoration.svg`: 9-slice frames by element-id prefix. Prefix `decoration` = active, `decoration-inactive`,
  `decoration-opaque[-inactive]` (compositing off), `decoration-maximized[-inactive][-opaque]` (centre only). Each prefix
  needs `-topleft -top -topright -left -center -right -bottomleft -bottom -bottomright`. Also `innerborder[-inactive]`
  (frame drawn inside the borders around the client, not when maximized) and `mask` (the blur region).
- Buttons: each SVG needs a `center` element per state prefix: `active` (required), `inactive`, `hover`,
  `hover-inactive`, `pressed`, `pressed-inactive`, `deactivated`, `deactivated-inactive`. Toggle buttons stay in `pressed`
  while on. Missing states fall back to `active`.
- `<Name>rc`: `[General]` TitleAlignment, TitleVerticalAlignment, Animation (ms), ActiveTextColor, InactiveTextColor,
  text shadow keys, Shadow, DecorationPosition, Left/RightButtons; `[Layout]` Border{Left,Right,Top,Bottom}, TitleEdge*
  (+Maximized variants), TitleBorderLeft/Right, TitleHeight, ButtonWidth (+ per-button), ButtonHeight, ButtonSpacing,
  ButtonMarginTop, ExplicitButtonSpacer, Padding{Left,Right,Top,Bottom}. Layout values are multiplied by
  `primaryScreen logicalDotsPerInch / 96` (`v2/decorationtheme.cpp:86-90`); on Wayland that is normally 1 even at
  scale 2 (KWin then scales the SVG via `setDevicePixelRatio(window()->scale())`), but verify on the laptop.
- Angled corners: yes. The `topleft`/`bottomright` corner elements are plain SVG shapes, so 45 deg cuts are just
  polygons. Transparency: yes (alpha in the SVG; opaque variants are for compositing off). Blur: only if a `mask`
  element exists, and v2 turns its shape into the blur region (`updateBlur`), so a chamfered mask works.
  Shadow: derived from the `Padding` area of the frame (`updateShadow`), so a shadow means a padded transparent margin.
- Limits: 9-slice only, so no raised-tab step in the top edge (a stretched `top` element is uniform), no
  per-window or per-scheme colours (colours are baked into the SVG), caption font = the user's global window-title font
  (so Biomass_jpn would have to be set as that global font), caption colours only via `ActiveTextColor/InactiveTextColor`
  in the rc. I saw no hover fade in v2's button code (state swap); v1/QML themes fade with `Animation`.
- Hover/pressed/inactive for every button = just more `<g id="hover-center">` style elements in the button SVG.

### (b) Native KDecoration3 C++ plugin (fork-shaped like Breeze)

Source model: `breeze/kdecoration/` (breezedecoration.cpp, breezebutton.cpp, ~2.5k lines).

- Draw anything with `QPainter` in `paint()`: arbitrary `QPainterPath` (chamfers, the raised-tab step, glow, scanlines),
  colours read from the active colour scheme (`[WM]` block, already generated by gen_theme.py) or computed per window,
  Biomass font loaded explicitly, hover/pressed animation via `QVariantAnimation` (Breeze does this for active/inactive,
  `m_animation`), custom shadow via `DecorationShadow` (Breeze builds its own), `setBlurRegion(QRegion)` with a chamfered
  region, `setOpaque` for maximized. Still painted on the CPU into a per-window image (cheap, like v2).
- Cost: a C++/CMake/Qt6 project built against kdecoration + KF6 headers (dependency/licence review needed: KDecoration is
  LGPL, Breeze GPL-2+; a Breeze-derived plugin is GPL-2+). Breaks on KDecoration ABI bumps (6.x -> 6.y), needs rebuild per
  Plasma update. The repo is otherwise Rust + generators, so this adds a toolchain.
- Cannot do: chamfer the CLIENT's own corners (BorderRadius is round-only, see gotcha below).

### (c) Klassy / Breeze-style config-only

Breeze deco (installed) already recolours from `[WM]`; Klassy (AUR, not installed) adds button shapes/colours, outlines
and shadows but keeps rounded corners; neither can produce chamfers or the game's button shapes. Zero extra code but the
look stays "Breeze with colours": only the colour/title-font part of the ME1 pass. Good as the interim, not as the goal.

### Cost summary

| | Memory/CPU per window | Pixel-exact ME1 shapes | Extra build |
|---|---|---|---|
| Aurorae SVG (v2 plugin) | one QPainter image + cached SVG renders (expected small; unmeasured) | corners, bands, gradients yes; tab-step, per-scheme colours no | none (generated SVG + 2 text files) |
| Aurorae QML (v1) | QQuickWindow + GL context + FBO + readback per window (heavy) | yes, but heavy | none, avoid |
| Native plugin | one QPainter image, same class as Breeze | everything | C++ plugin per Plasma release |
| Breeze/Klassy | lowest | no (rounded) | none |

## 3. Mockups (cairo from the game's numbers, LOOKED at each, iterated once)

- `scratch/decor-research/mockup-1-states.png` (1x) and `mockup-1-states@2x.png` (2x): active vs inactive, hovered
  maximize, hovered close, pressed close + toggled button.
- `scratch/decor-research/mockup-2-buttons.png` (2x): state matrix normal / hover / pressed-or-toggled, active and inactive,
  for min, max, restore, close.
- `scratch/decor-research/mockup-3-maximized.png` (2x): maximized active (close hovered) and inactive: flat title, no side
  borders, no cuts.
- Generator: `scratch/decor-research/mockups.py` (`python3 -I`, pycairo 1.29.2).

Iteration notes: maximized caption moved left (it floated with the normal window's 20 % tab offset); sheet header shortened.

IMPORTANT gotcha shown honestly by the mockups: they cut the BR corner by 14, but in real KWin the client window is a
square rectangle inset by the border. With 4 px borders the client's BR corner (at w-4,h-4) lies 6 px outside a 14 px
45 deg cut and would poke out of the chamfer (my mockup clips the content, KWin cannot: BorderRadius is round-only).
Fix options: (1) cut only the corners that sit over the title bar (TL, TR), keep bottom square; (2) cut bottom corners
by at most 2 x border (8 px with 4 px borders); (3) borders >= 7 px for a 14 cut (heavy frame). Recommend (1)+(2).
Also contrast: white glyph on the hover orange body is about 3.5-4:1 (graphic, not text); decide if you want #FFF
(game-exact) or a dark glyph (>7:1).

## 4. Recommendation

Phase 1: generated Aurorae SVG theme "NormandyME1" (v2 plugin), built by a new `theme/gen_aurorae.py` at install time
(same pipeline as gen_theme.py), because: no C++ toolchain, no per-Plasma rebuild, cheap in 6.8 (QPainter path),
supports chamfered corners, translucency, blur mask, inactive/hover/pressed states and the maximized variant, all of
which the owner asked for. Phase 2 only if Phase 1 is not enough: a Breeze-derived native plugin for the raised-tab
step, per-scheme colours, hover fades and Biomass caption without a global font change.

Elements to produce (all generated from our own code, no game bitmaps):
1. `decoration.svg`: prefixes `decoration`, `decoration-inactive`, `decoration-maximized`, `decoration-maximized-inactive`
   (9 elements each, maximized only `center`), `decoration-opaque` + inactive (fallback for compositing off), `mask`,
   `innerborder` + inactive (the 1 px rim around the client).
2. 8 button SVGs: `close, minimize, maximize, restore, alldesktops, keepabove, keepbelow, shade` (+ `help`, `appmenu`)
   each with `active, inactive, hover, hover-inactive, pressed, pressed-inactive, deactivated` centres
   (~10 files x 7 states).
3. `NormandyME1rc` (borders 4, TitleHeight ~30, ButtonHeight 22, button widths 28 / close 46, TitleEdge, Padding for the
   shadow, text colours #CCFFFF / #99CCCC) and `metadata.desktop`.
4. Colour-scheme `[WM]` is NOT used by Aurorae; keep Breeze as the fallback for other themes.
5. Install step in the theme install script copies to `~/.local/share/aurorae/themes/` (owner runs it; selecting it in
   System Settings is the owner's action).

Effort: Phase 1 about 1.5-2 focused days (generator ~1 day, button state matrix + testing on scale 1/2 and maximized
~0.5-1 day); Phase 2 about 3-5 days plus ongoing rebuilds.

## 5. Licensing

- The ME1 art is private game content: never committed, never shipped. Ship generator code only; the theme's SVGs are
  produced at install time from our own code using the palette numbers (same as the HUD/launcher art pipeline). The
  hex values and cut sizes are measurements, not bitmaps. Check with the owner whether re-using the angled "back button"
  silhouette is acceptable for a public repo (it is the game's most recognisable UI shape); a distinct angle/ratio is a safe variant.
- Aurorae theme format: files are ours, no KDE code copied. A native plugin derived from Breeze would be GPL-2.0-or-later
  and link LGPL KDecoration; confirm repo licence compatibility before Phase 2.
- Fonts: Biomass_jpn stays privately installed, never shipped; the theme must not require it (fallback to the user's font).
- No new dependency is added by this research. Phase 1 needs none (SVG as text; no cairo needed at runtime).

## 6. Open questions for the owner

1. Corner policy: cut only the top corners (TL, TR) and keep bottom corners square (safest), or cut the bottom corners by
   8 px with 4 px borders, or accept 7 px borders for a bigger cut?
2. Is the raised-tab step on the title bar worth Phase 2 (native plugin), or drop it in Phase 1?
3. Close button: reuse the game's angled "back" silhouette with a cross, or the actual return-arrow glyph (reads as "back",
   might confuse)?
4. Caption font: set Biomass_jpn as the global window-title font in System Settings (global change, owner action), or keep
   the UI font (Aurorae cannot choose a font itself)?
5. Opacity: game panels are ~0.2-0.3 alpha over a dimmed scene (blur on, needs the `mask`); current theme is ~0.9. Which?
6. Hover glyph colour on orange: white (game-exact, ~3.5-4:1) or dark (4.5:1+ rule)?
7. Window shadow: needs a transparent padding margin (affects maximize/tiling geometry slightly); acceptable?
8. Measure first? Install the generated theme on one session and compare RSS/CPU against Breeze with ~20 windows
   before committing to Phase 1 (I did not measure anything).
