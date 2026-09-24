# Mass Effect KDE theme

Two matching themes, generated from one palette in `gen_theme.py`:

| Theme | Look | Selection | Focus |
|---|---|---|---|
| **Mass Effect Citadel** (ME1) | navy ground, cyan borders, HUD-cyan text | orange | cyan |
| **Mass Effect Omega** (ME2) | dark brown ground, bronze borders, cream text | lime | amber |

Each is a **KDE color scheme** (Plasma, window title bars, Qt apps that use the system palette),
a **Kvantum theme** (the actual widget shapes and fills in Qt apps) and a **gradient icon pack**.
You need the first two together: Kvantum draws the widgets, but title bars and Plasma itself take
their colors from the color scheme.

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
- **Plasma desktop theme** (panel, widgets), **window decorations**, **GTK apps**.
- A Look-and-Feel package that bundles all of it (color scheme, cursor, wallpaper) so one click
  applies everything. Kvantum's theme still has to be set with `kvantummanager`.
