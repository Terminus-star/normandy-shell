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

It is the system's **KvFlat** theme recoloured, read from `/usr/share/Kvantum/KvFlat/` when you
generate, and not stored in this repo (KvFlat is GPL, by Tsu Jan; the recolour is derived from it).
KvFlat's SVG uses only neutral greys plus two blues, so the generator maps greys onto the theme's
ground ramp, the focus blue onto the focus colour, and the selection blue onto the selection colour,
keeping lightness so every hover, pressed and disabled state keeps its relative contrast.

## Not done yet

- **Chamfered corners.** The shell's signature cut-corner frame needs its own SVG elements
  (frames, buttons, inputs); KvFlat only has rounded and square shapes. This is the next step.
- **Plasma desktop theme** (panel, widgets), **window decorations**, **icons**, **GTK apps**.
- A Look-and-Feel package that bundles all of it (color scheme, cursor, wallpaper) so one click
  applies everything. Kvantum's theme still has to be set with `kvantummanager`.
