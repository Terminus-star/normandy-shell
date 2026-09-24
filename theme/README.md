# Mass Effect KDE theme

Two matching themes, generated from one palette in `gen_theme.py`:

| Theme | Look | Selection | Focus |
|---|---|---|---|
| **Mass Effect Citadel** (ME1) | navy ground, cyan borders | orange | cyan |
| **Mass Effect Omega** (ME2) | dark brown ground, bronze borders | lime | amber |

Each is a **KDE color scheme** (Plasma, window title bars, Qt apps that use the system palette)
plus a **Kvantum theme** (the actual widget shapes and fills in Qt apps). You need both: Kvantum
draws the widgets, but title bars and Plasma itself take their colors from the color scheme.

## Install

```
python3 theme/gen_theme.py /tmp/me-theme --install
```

This writes to `~/.local/share/color-schemes/` and `~/.config/Kvantum/` and prints the contrast
ratio of every text pair (all pass 4.5:1). It does not switch anything on.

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

## Not done yet

- **Still KvFlat's shapes:** tabs, menus, tooltips, group boxes, scrollbars, sliders, check and radio
  boxes, list rows. They are recoloured but not chamfered or gradient-filled.
- **Plasma desktop theme** (panel, widgets), **window decorations**, **icons**, **GTK apps**.
- A Look-and-Feel package that bundles all of it (color scheme, cursor, wallpaper) so one click
  applies everything. Kvantum's theme still has to be set with `kvantummanager`.
