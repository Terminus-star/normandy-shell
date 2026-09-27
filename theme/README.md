# Mass Effect KDE theme

Two matching themes, generated from one palette in `gen_theme.py`:

| Theme | Look | Selection | Focus |
|---|---|---|---|
| **Mass Effect Citadel** (ME1) | navy ground, cyan borders, HUD-cyan text | orange | cyan |
| **Mass Effect Omega** (ME2) | dark brown ground, bronze borders, cream text | lime | amber |

Each is a **KDE color scheme** (Plasma, window title bars, Qt apps that use the system palette),
a **Kvantum theme** (the actual widget shapes and fills in Qt apps), a **gradient icon pack**, and a
**Plasma Style** (the panel, popups, tooltips and dialogs — the "everywhere else" Kvantum can't
reach, since it only skins QWidget apps). You need the color scheme alongside Kvantum and the
Plasma Style: title bars and Plasma's own chrome take their colors from the color scheme, not
from either of the other two.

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

## Switch on

```
plasma-apply-colorscheme MassEffectCitadel
kvantummanager --set MassEffectCitadel
```

Use `MassEffectOmega` for the amber one. Restart Qt apps to see Kvantum changes.
To go back, run the same two commands with your previous color scheme and Kvantum theme
(`plasma-apply-colorscheme --list-schemes` and `~/.config/Kvantum/kvantum.kvconfig` show them).

## How the Kvantum theme is made

It is the system's **KvFlat** theme, read from `/usr/share/Kvantum/KvFlat/` when you generate and
not stored in this repo (KvFlat is GPL, by Tsu Jan; the result is derived from it). Two steps:

1. **Recolour.** KvFlat's SVG uses only neutral greys plus two blues, so greys map onto the theme's
   ground ramp, the focus blue onto the focus colour, and the selection blue onto the selection
   colour, keeping lightness so hover, pressed and disabled states keep their relative contrast.
2. **Chamfer and gradient.** The button, tool button, text field and plain-frame elements are removed
   and rebuilt under the same ids, with the top-left and bottom-right corners cut (the shape of the
   panels in the Shell Draft) and a subtle top-to-bottom gradient fill. The window background is a
   gradient tile Kvantum stretches over each window. The generator fails if any reference inside
   the SVG is left dangling. The cut is 6 px and equals the frame width (`CHAMFER`), which is what
   lets it fit Kvantum's nine-piece frame scheme.

The generator also checks contrast at both ends of every gradient and for text on every state it
rebuilt (62 checks across the two themes, all pass), and rejects the build below 4.5:1.

## Plasma Style: panel, popups, tooltips and dialogs

```
python3 theme/gen_plasma_style.py /tmp/me-style --install
plasma-apply-desktoptheme MassEffectCitadel   # or MassEffectOmega
```

This is the "Plasma Style" in System Settings > Appearance (internally called the desktoptheme) —
a fork of the system's active **Breeze** (by the KDE Visual Design Group, LGPL), read from
`/usr/share/plasma/desktoptheme/default` at generation time and never stored in this repo.

Every Breeze SVG already recolours itself through CSS classes like `.ColorScheme-Background` and
`.ColorScheme-ViewFocus`, resolved at runtime against whichever KDE color scheme is active — the
same mechanism the icon fork's `currentColor` uses. Because MassEffectCitadel/Omega already set
the Window, View and DecorationFocus colors those classes read, most of the retint happens for
free once that color scheme is active; the literal fallback hex in each file's own stylesheet is
also updated, as a defensive fallback for before Plasma substitutes the live palette.

The structural change is corner surgery on `widgets/panel-background.svg`, `widgets/tooltip.svg`
and `dialogs/background.svg` — the three files verified byte-identical in their corner shapes.
Each corner is one path of the form `M x0,y0 <2 straight legs> C <curve back to x0,y0> Z` (a
quarter-circle cap); the generator parses that shape algebraically and replaces the curve with
either a straight line back to the path's own start (top-left, bottom-right: a 45-degree
chamfer, matching Kvantum and the HUD) or a straight line through the box's 4th corner (top-right,
bottom-left: fully squared, no round and no cut). It raises immediately if any corner doesn't
match that exact shape rather than guessing at a fix. The layout hints Plasma reads for the 9-slice
margins and the blur-region mask (`hint-*`, `mask-*`) are untouched — confirmed byte-for-byte
identical to stock Breeze. `widgets/translucentbackground.svg` uses a differently authored rounded
shape and keeps it (retint and opacity only, no corner surgery — reshaping it would need the same
verification and there was no safe way to preview a wrong guess).

Those four background files also get their fill opacity lowered (0.85 to about 0.47) so more of
the desktop's blur shows behind them — see "Blur" below. `widgets/frame.svg`, `button.svg`,
`lineedit.svg` and `listitem.svg` get the same color update but keep their exact shapes: they carry
many more path variants for hover/focus/disabled states than the four background files, and
reshaping them safely needs the same corner-by-corner check done here, which wasn't done.

Verified: the corner-transform math checked algebraically for all 4 corners of `panel-background`
against the original Breeze paths, then rendered in isolation (`rsvg-convert`) to confirm the shape
is actually right, not just algebraically plausible — a chamfered triangle at top-left/bottom-right,
a full square at top-right/bottom-left. The full assembled SVG canvas was also rendered and
compared to stock Breeze's own render to confirm nothing outside the touched corners moved (the
sprite-sheet's own reference markers and annotation text are identical in both, confirming they're
present in stock Breeze already and not something this script introduced). Applied live once
(`plasma-apply-desktoptheme`), the panel picked up the new theme's colors, and was reverted to
`default` immediately after. The chamfer itself was not confirmed live: this session's bottom panel
spans the full screen width, which hides the panel's own end caps entirely (stock Breeze's rounded
corners are invisible there too, for the same reason) — a floating/shorter panel, or any popup that
uses `dialogs/background` or `tooltip` (the app launcher, notifications, tooltips), would show it.
That check was not completed in this pass: reaching a popup that shows all 4 corners on this
machine needed revealing windows on the live desktop, and doing that risked exposing whatever
else was on screen, so it was stopped short deliberately rather than pushed through.

## Blur

`kwin-effects-better-blur-dx` (2.5.1) is already installed and already the active blur effect on
this machine (`~/.config/kwinrc`: `better_blur_dxEnabled=true`, stock `blurEnabled=false`) — nothing
to turn on. It has no saved config section yet, meaning it's running on its own built-in defaults;
those are the ones already confirmed to look right (this is what produced the frosted-panel look
approved earlier), so this project doesn't touch its tuning rather than risk a regression with
no documented default values to fall back to.

What this theme contributes to blur is transparency for it to show through: the panel, tooltip,
notification/dialog and translucent-popup backgrounds all lower their fill opacity (above), and
Plasma's own panel/popup code already requests a blur region from the active desktoptheme's mask
whenever the background isn't fully opaque — confirmed directly (not assumed) in an earlier pass of
this project, by toggling the panel's own background hint between `DefaultBackground` and
`NoBackground` and finding blur present in the first case and absent in the second, with no other
setting involved. Panel Colorizer's own `blurBehind` option is a separate, unrelated switch (it
only matters if Colorizer draws its own custom-shaped background instead of the native one) and
doesn't need to be touched for this.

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

**Limit that matters:** YAMIS only contains about 38 action icons and inherits the rest from
`Papirus-Dark`, `breeze-dark` and others. Icons that come from those (toolbar glyphs such as
go-previous, document-save, the tick in a Yes button) stay flat. They use the same `currentColor`
mechanism, so the fork can be extended to them (a much larger set, under Papirus's and Breeze's own
licences), but that is not done.

## Not done yet

- **Still KvFlat's shapes:** tabs, menus, tooltips, group boxes, scrollbars, sliders, check and radio
  boxes, list rows. They are recoloured but not chamfered or gradient-filled.
- **Still Breeze's shapes, in the Plasma Style:** `frame.svg`, `button.svg`, `lineedit.svg`,
  `listitem.svg`, and `translucentbackground.svg`'s own rounded corners (see above).
- **Not confirmed live:** the Plasma Style's chamfer, on any surface where it would actually be
  visible (see above).
- **Window decorations**, **GTK apps**.
- A Look-and-Feel package that bundles all of it (color scheme, cursor, wallpaper) so one click
  applies everything. Kvantum's theme still has to be set with `kvantummanager`.
