#!/usr/bin/env python3
"""Fork the system's Breeze Plasma Style into gradient, bordered Citadel and Omega variants.

    gen_plasma_style.py <out-dir>            write MassEffectCitadel/ and MassEffectOmega/
    gen_plasma_style.py <out-dir> --install  also copy into ~/.local/share/plasma/desktoptheme
    gen_plasma_style.py <out-dir> --me1      ONLY the ME1-accurate variant: Plasma style
                                             MassEffectCitadel-ME1 and colour scheme MassEffectCitadelME1
                                             (see "ME1-accurate variant" below; the two themes above are
                                             not rebuilt or touched by this flag)

This is the "Plasma Style" (System Settings > Appearance > Plasma Style, internally the
"desktoptheme" package) — the SVG-based chrome for panels, popups, tooltips and dialogs. It is a
different system from Kvantum (which only skins QWidget apps) and the KDE colour scheme (flat
palette only): this is what makes the panel, the app-launcher popup, notification popups, OSDs and
System Settings itself follow the same look as the Kvantum theme and the HUD.

Read from /usr/share/plasma/desktoptheme/default (Breeze, LGPL, by the KDE Visual Design Group) at
generation time and never stored in this repo. Every Breeze SVG already recolours itself through
CSS classes like `ColorScheme-Background` and `ColorScheme-ViewFocus`, resolved at runtime against
whichever KDE colour scheme is active (Plasma::Svg::stylesheet()) — the same mechanism the YAMIS
icon fork's `currentColor` reads. Because MassEffectCitadel/Omega (gen_theme.py) already set
DecorationFocus and the Window/View colours, most of the retint is automatic once that colour
scheme is active.

The border colour/thickness/opacity applied here (see BORDER_*) are measured directly from
assets/clock-background.png, the HUD's own clock bar art, at its native resolution — a bright
accent stroke over a much darker, translucent fill — per request, rather than invented.
"""
import colorsys
import gzip
import math
import os
import re
import shutil
import sys

from lxml import etree

from gen_theme import THEMES, color_scheme, contrast, hexs, mix, rgb
from plasma_chamfer import (ALL_CORNERS, CENTER, GAP, PIECES, _add, _poly, _q, _rect, chamfer_frame,
                            chamfer_heading, chamfer_highlights)

BREEZE = "/usr/share/plasma/desktoptheme/default/"

# Base fill opacity of these files in stock Breeze; retargeted per theme to BASE_FILL_OPACITY.
BREEZE_FILL_OPACITY = 0.85
# The fill is mostly opaque, so what ends up on screen is the fill's own colour and not whatever is
# behind it: at 0.90 the backdrop contributes 10% (it was 0.65 -> 0.75 -> 0.80; at 0.80 a popup over a
# dark terminal still came out with a red cast, (18,47,90), because the backdrop leaked 20%). It stays
# below 1 so the blur still shows (with the blur's saturation turned down, see theme/README.md
# "Blur"). The HUD widgets themselves are never edited; only the Plasma Style is tuned.
BASE_FILL_OPACITY = 0.90
# The fill gradient is the colour of the taskbar as it appears on screen, sampled from the user's
# screenshot of the desktop: (4,38,89) at the top of the panel to (4,67,137) at the bottom, a vivid
# blue with almost no red (HSV saturation ~0.96) and a touch brighter than the clock bar's own art
# ((5,28,67) -> (4,77,147)), which is why the clock bar's colours alone read too dim and, over a
# dark backdrop, too grey. An earlier version derived a duller pair from the theme's window colours
# (#09162A -> #1A4164). See fill_theme().
TASKBAR_FILL_TOP = (4, 38, 89)
TASKBAR_FILL_BOTTOM = (4, 67, 137)


def fill_theme(t):
    """A copy of theme `t` whose win_top/win_bottom are the plasma-style fill gradient's colours,
    so chamfer_frame()/style_ring_border() (which read those two keys) paint the taskbar blue.

    Citadel uses the sampled taskbar colours directly. Any other theme gets the same saturation
    and brightness at its own hue (taken from its focus colour), so Omega is an equally vivid
    orange-brown rather than a blue."""
    top, bottom = TASKBAR_FILL_TOP, TASKBAR_FILL_BOTTOM
    if t["name"] != "Citadel":
        hue = colorsys.rgb_to_hsv(*(c / 255 for c in rgb(t["focus"])))[0]

        def rehue(c):
            _, s, v = colorsys.rgb_to_hsv(*(x / 255 for x in c))
            return tuple(x * 255 for x in colorsys.hsv_to_rgb(hue, s, v))

        top, bottom = rehue(top), rehue(bottom)
    out = dict(t)
    out["win_top"], out["win_bottom"] = hexs(top), hexs(bottom)
    return out


# Same asset, same column: a 5px-thick cyan-blue stroke (avg rgb(75,138,180) over 5 rows,
# alpha 217/255 = 0.851) sits directly above that fill.
BORDER_OPACITY = 0.85
# That stroke is clearly darker than the colour scheme's bright focus colour (Citadel: 77,179,230),
# which is what the first version used and what looked too loud on screen. The border colour is
# now the focus colour mixed this far toward the scheme's `line` colour: for Citadel that gives
# (56,140,182), close to the measured (75,138,180); Omega gets the same recipe from its own colours.
BORDER_LINE_MIX = 0.45
# The clock bar's 5 native px come to ~3.7 logical px at the HUD's real scale (90/122 x 5), which
# read as too heavy on panels and popups, so frames use a thinner 2 units.
BORDER_THICKNESS = 2


def border_color(t):
    """The frame border colour: this theme's focus colour darkened toward its `line` colour."""
    return hexs(mix(rgb(t["focus"]), rgb(t["line"]), BORDER_LINE_MIX))


# Frames whose nine pieces and blur masks are redrawn with chamfered (cut) corners by
# plasma_chamfer.py, with the value being the corner piece size in SVG units (the visible cut is a
# little smaller, see plasma_chamfer._corner_shapes). Sized so the content margins Breeze already
# reserves (4 units on panels/tooltips) still clear the cut: for c=8 the cut line is x+y=6.55,
# and a content corner at (4,4) sits at x+y=8, inside the shape.
CHAMFER_SIZE = {"widgets/panel-background": 8, "widgets/tooltip": 8, "dialogs/background": 12,
                "widgets/background": 12}
# Breeze ships the same frames in four "variant sets" and Plasma picks one from the user's
# transparency/contrast settings: default dir, translucent/, opaque/ and solid/. They were previously
# left as stock Breeze, so any non-default setting showed the old rounded look. Fill opacity per set.
VARIANT_OPACITY = {"": BASE_FILL_OPACITY, "translucent/": 0.75, "opaque/": BASE_FILL_OPACITY, "solid/": 1.0}
# By request the opaque/ set (what the panel and popups use when a window is maximized) carries the
# same HUD-widget look as the default set instead of a near-solid 0.97 fill (set 0.97 here to undo).
# Breeze's opaque/ files have no mask-* pieces, so no blur was ever requested for them; they get
# masks too (see plasma_chamfer.chamfer_frame force_masks).
MASKED_VARIANTS = ("opaque/",)
CHAMFER_FILES = [f"{variant}{name}.svgz" for variant in VARIANT_OPACITY for name in CHAMFER_SIZE]
# Which corners are cut. Default is all four. dialogs/background is Plasma's popup window frame: the
# start menu, the volume/brightness OSD, the virtual-desktop-switch OSD and the notification popups
# all draw it, so they cannot differ. They cut only two opposite corners (the other two stay square,
# with an L-shaped border), and the highlights (start-menu rows, taskbar buttons) follow the same
# diagonal so the pieces inside a popup agree with the popup.
#
# TO REVERT THE CORNER SWAP: set ACTIVE_DIAGONAL = "tl-br" below, then rebuild and install
# (`gen_plasma_style.py <out-dir> --install`) and restart plasmashell. A copy of the themes as they
# were installed before the swap is in scratch/plasma68/installed-before-swap/ (copy them back
# into ~/.local/share/plasma/desktoptheme/ for an instant revert without rebuilding).
DIAGONALS = {"tl-br": ("topleft", "bottomright"), "tr-bl": ("topright", "bottomleft")}
ACTIVE_DIAGONAL = "tr-bl"
TWO_CORNERS = DIAGONALS[ACTIVE_DIAGONAL]
CHAMFER_CORNERS = {"dialogs/background": TWO_CORNERS}
# Drop shadows on the chamfered frames. A shadow that follows the cut (chamfer_shadow_corners) still
# tints the cut triangle, and Breeze's own tiles hang a straight shadow edge beside it; on a bright
# backdrop both read as "not properly transparent". So the shadow-* pieces are removed and the
# popups have no shadow (the 2-unit border carries the edge). Set True to get the cut-following
# shadows back.
FRAME_SHADOWS = False
# Highlights: the start menu's list rows (viewitem) and the taskbar buttons (tasks). These are
# prefixed 9-slices ("hover-top", "north-focus-left" ...), one per state; every state's pieces are
# replaced by chamfered ones of corner size HIGHLIGHT_SIZE. Line thickness is HIGHLIGHT_LINE.
HIGHLIGHT_SIZE = 6
HIGHLIGHT_LINE = 2
HIGHLIGHT_FILES = ["widgets/viewitem.svgz", "widgets/tasks.svgz"]
# viewitem's states are not encoded by group opacity (they sit on the paths), so they are listed:
# "selected" is a flat 0.8 fill, "selected+hover" a solid one, "hover" a faint 0.3 fill with a
# full-opacity 1-unit outline. Colour class ColorScheme-ButtonFocus, as in Breeze.
_ALL_PIECES = ("topleft", "top", "topright", "left", "center", "right", "bottomleft", "bottom", "bottomright")
VIEWITEM_SPECS = {
    "selected": {"class": "ColorScheme-ButtonFocus", "fill": 0.8, "thickness": 1, "band": {}},
    "selected+hover": {"class": "ColorScheme-ButtonFocus", "fill": 1.0, "thickness": 1, "band": {}},
    "hover": {"class": "ColorScheme-ButtonFocus", "fill": 0.3, "thickness": 1,
              "band": {p: 1.0 for p in _ALL_PIECES if p != "center"}},
}
# Content margins of the highlight prefixes. They are not cosmetic: the task manager's own code
# (read from the applet's embedded QML) derives the layout from them:
#   icon size   = row height - (frame top + bottom margins)        [horizontal panel]
#   button width (icons-only) = row height + (left + right margins) * iconSpacing
# so on a horizontal panel the top/bottom margins set how much room the icon has, and any left/right
# margin only makes the button wider than tall. On a vertical panel the roles swap.
# If a prefix has no margin hints KSvg takes them from the SIZE OF ITS PIECES: the chamfered 6-unit
# pieces gave 6 on every side instead of Breeze's 4/3 and shrank the icons, hence the explicit hints.
#
# Stock Breeze 6.8, as KSvg reports it (`scratch/plasma68/qtest/margins-run.sh`, snapshot in
# scratch/plasma68/icon-snapshot-breeze.txt): tasks 4/3/4/3 (left/top/right/bottom) on a horizontal
# panel, 3/4/3/4 on a vertical one, viewitem 5 on every side. Re-measure after a Plasma update.
BREEZE_TASKS_MARGINS_HORIZONTAL = (4, 3, 4, 3)
BREEZE_TASKS_MARGINS_VERTICAL = (3, 4, 3, 4)
VIEWITEM_MARGINS = (5, 5, 5, 5)
# By request the taskbar buttons are "tight": the biggest icon that does not touch the highlight's
# border, in a button that is as wide as it is tall. The cross-axis margin (top/bottom on a horizontal
# panel) is TASK_ICON_PAD, the border thickness (HIGHLIGHT_LINE = 2), the least that keeps the icon
# off the border; use 3 for a 1-unit gap. The along-axis margin is 0 so the button is square. Set
# TASKS_TIGHT = False to go back to Breeze's margins (smaller icons, wider buttons).
TASKS_TIGHT = True
TASK_ICON_PAD = 2
# The icon is a square, so its corners sit TASK_ICON_PAD from the button's corner on both axes; the
# diagonal border's inner edge is at (cut + 1.414 * border) = (corner size + border) along x+y, so the
# icon's corner clears it only if 2 * pad >= corner size + border. That gives TASKS_CLEAR_SIZE: 2 with
# a pad of 2 (a barely visible bevel), 4 with a pad of 3. A bigger chamfer cuts into the corners of
# icons that are full squares (seen in a render with the terminal icon; most icons have rounded or
# transparent corners and are unaffected).
# By request the taskbar keeps the full chamfer (HIGHLIGHT_SIZE) even so: the look matters more than
# a possible clipped icon corner. For a chamfer that never touches an icon use
#   TASKS_HIGHLIGHT_SIZE = TASKS_CLEAR_SIZE
TASKS_CLEAR_SIZE = max(2, 2 * TASK_ICON_PAD - HIGHLIGHT_LINE)
TASKS_HIGHLIGHT_SIZE = HIGHLIGHT_SIZE


def tasks_margins(prefix):
    vertical = prefix.startswith(("west-", "east-"))
    if not TASKS_TIGHT:
        return BREEZE_TASKS_MARGINS_VERTICAL if vertical else BREEZE_TASKS_MARGINS_HORIZONTAL
    # (left, top, right, bottom)
    return (TASK_ICON_PAD, 0, TASK_ICON_PAD, 0) if vertical else (0, TASK_ICON_PAD, 0, TASK_ICON_PAD)


def viewitem_margins(prefix):
    return VIEWITEM_MARGINS


# translucentbackground.svg is authored differently (no masks/shadows, its own shapes) and is left
# structurally alone (colour and opacity only).
RETINT_ONLY_FILES = ["widgets/translucentbackground.svgz", "widgets/frame.svgz", "widgets/button.svgz",
                      "widgets/lineedit.svgz", "widgets/listitem.svgz"]
# A second, separate border mechanism for files whose geometry isn't the 3 BORDERED_FILES' shared
# 32x32 9-slice with its own pre-existing thin edge-highlight path to widen. widgets/toolbar.svgz is
# a plain 9-slice of flat rects (center + 4 edges + 4 corners, all class="ColorScheme-Background",
# verified - no separate border geometry of its own at all), so there's nothing to widen; instead the
# whole ring (already a fixed 4px frame by construction) is recoloured to the border/accent colour
# directly, and only the center piece gets the gradient fill.
RING_BORDER_FILES = ["widgets/toolbar.svgz"]
TOOLBAR_RING_IDS = ("top", "bottom", "left", "right", "topleft", "topright", "bottomleft", "bottomright")

# widgets/plasmoidheading.svgz: the header bar (user name + search in the start menu) and the footer
# bar (Applications/Places/power buttons), rebuilt with chamfered outer corners by
# plasma_chamfer.chamfer_heading so they sit flush inside the chamfered frame. The first version
# only recoloured Breeze's rounded/square pieces with the frame's own gradient, which stacked a
# second translucent layer on the frame and left square corners poking past the diagonal border.
# One flat tint is used instead: the theme's darkest colour (`bg`) at this opacity.
HEADING_TINT_OPACITY = 0.35

def retint_stylesheet(svg_text, t):
    """Update the literal <style id="current-color-scheme"> fallback hexes to this theme's real
    values, and ADD a rule for any class this script's own edits reference that Breeze's original
    file didn't already declare. Plasma substitutes these classes at runtime from the active KDE
    colour scheme, so this is a defensive fallback (e.g. for a thumbnail rendered before the
    palette loads), not the main mechanism — the live look comes from MassEffectCitadel/Omega's
    DecorationFocus/Window colours. But it has to be a real fallback: a class used in the markup
    with no rule in this file's own stylesheet renders with browser/renderer-default `color`
    (effectively black), not "the KDE default" — verified by rendering panel-background.svg (which
    never declared `.ColorScheme-ViewFocus`, only `lineedit.svg`/`listitem.svg` do) and finding the
    border rendered black until this function started adding the missing rule."""
    subs = {
        "ColorScheme-Text": t["ink"], "ColorScheme-Background": t["panel"],
        "ColorScheme-Highlight": t["accent"], "ColorScheme-ButtonText": t["ink"],
        "ColorScheme-ButtonBackground": t["panel2"], "ColorScheme-ButtonHover": t["focus"],
        "ColorScheme-ButtonFocus": t["focus"], "ColorScheme-ViewText": t["ink"],
        "ColorScheme-ViewBackground": t["view"], "ColorScheme-ViewHover": t["focus"],
        "ColorScheme-ViewFocus": t["focus"], "ColorScheme-Frame": t["line"],
        "ColorScheme-NegativeText": t["danger"], "ColorScheme-PositiveText": t["ok"],
        "ColorScheme-NeutralText": t["warn"], "ColorScheme-ComplementaryText": t["ink"],
        "ColorScheme-ComplementaryBackground": t["bg"],
    }
    present = set(re.findall(r"\.([A-Za-z-]+)\s*\{", svg_text))

    def one(m):
        cls, rest = m.group(1), m.group(2)
        if cls not in subs:
            return m.group(0)
        val = subs[cls]
        rest = re.sub(r"color\s*:\s*#?[0-9a-fA-F]{3,6}", f"color:{val}", rest)
        rest = re.sub(r"stop-color\s*:\s*#?[0-9a-fA-F]{3,6}", f"stop-color:{val}", rest)
        return f".{cls} {{{rest}}}" if m.group(0).strip().startswith(".") else m.group(0)

    out = re.sub(r"\.([A-Za-z-]+)\s*\{([^}]*)\}", one, svg_text)

    missing = {cls for cls in subs if f'class="{cls}"' in out and cls not in present}
    if missing:
        new_rules = "".join(f".{cls} {{ color:{subs[cls]}; stop-color:{subs[cls]}; }}\n" for cls in sorted(missing))
        out, n = re.subn(r"(</style>)", new_rules + r"\1", out, count=1)
        if n != 1:
            raise SystemExit("retint_stylesheet: needed to add a rule but found no </style> to add it before")
    return out


def set_opacity(svg_text, old, new):
    """Rewrite every literal `opacity:{old}` (matched by value, since shadows/fill share no other
    marker) to `opacity:{new}`."""
    def one(m):
        v = float(m.group(1))
        return f"opacity:{new:g}" if abs(v - old) < 1e-6 else m.group(0)
    return re.sub(r"opacity:([\d.]+)", one, svg_text)


def style_ring_border(svg_text, t, path_for_errors):
    """widgets/toolbar.svgz only (see RING_BORDER_FILES). Recolours the 8 ring <rect> pieces
    (edges+corners) from class="ColorScheme-Background" to "ColorScheme-ViewFocus" (the same
    semantic border class the chamfered frames use) at BORDER_OPACITY, and gives the "center" piece the
    same gradient fill as everywhere else at BASE_FILL_OPACITY. Raises if any of the 9 expected
    pieces isn't found verbatim, rather than silently skipping one."""
    out = svg_text
    for rid in TOOLBAR_RING_IDS:
        pat = re.compile(rf'(<rect id="{rid}"[^>]*class=")ColorScheme-Background(")')
        new_out, n = pat.subn(r"\1ColorScheme-ViewFocus\2", out)
        if n != 1:
            raise SystemExit(f"{path_for_errors}: expected exactly 1 ring piece for id={rid!r}, replaced {n}")
        out = new_out
    out, n = re.subn(r'class="ColorScheme-ViewFocus"',
                     f'class="ColorScheme-ViewFocus" style="opacity:{BORDER_OPACITY:g}"', out)
    if n != len(TOOLBAR_RING_IDS):
        raise SystemExit(f"{path_for_errors}: expected to set opacity on {len(TOOLBAR_RING_IDS)} ring "
                         f"pieces, matched {n}")

    grad = (f'<linearGradient id="me-fill" x1="0" y1="0" x2="0" y2="1">'
           f'<stop offset="0" stop-color="{t["win_top"]}"/><stop offset="1" stop-color="{t["win_bottom"]}"/>'
           f'</linearGradient>')
    out, n = re.subn(r"<defs([^>]*)/>", lambda m: f"<defs{m.group(1)}>{grad}</defs>", out, count=1)
    if n != 1:
        raise SystemExit(f"{path_for_errors}: expected exactly 1 self-closing <defs/> to expand, matched {n}")
    out, n = re.subn(r'(<rect id="center"[^>]*)fill="currentColor"',
                     rf'\1fill="url(#me-fill)" style="opacity:{BASE_FILL_OPACITY:g}"', out)
    if n != 1:
        raise SystemExit(f"{path_for_errors}: expected exactly 1 center piece, replaced {n}")
    return out


def process(rel, t, path_for_errors):
    with gzip.open(BREEZE + rel, "rb") as f:
        raw = f.read()
    svg = raw.decode("utf-8")
    if rel in CHAMFER_FILES:
        first_dir = rel.split("/")[0] + "/"
        variant = first_dir if first_dir in VARIANT_OPACITY else ""  # "" = the default set
        base = rel[len(variant):-len(".svgz")]
        svg = chamfer_frame(raw, fill_theme(t), CHAMFER_SIZE[base], BORDER_THICKNESS, VARIANT_OPACITY[variant],
                            border_color(t), BORDER_OPACITY, CHAMFER_CORNERS.get(base, ALL_CORNERS),
                            force_masks=variant in MASKED_VARIANTS, shadows=FRAME_SHADOWS)
    elif rel in HIGHLIGHT_FILES:
        specs = VIEWITEM_SPECS if rel == "widgets/viewitem.svgz" else None  # None: derive from the file
        # Taskbar buttons touch each other (zero spacing in the task manager), so only they merge
        # their neighbouring borders; the start menu's rows keep full borders.
        svg = chamfer_highlights(raw, HIGHLIGHT_SIZE if specs is not None else TASKS_HIGHLIGHT_SIZE,
                                 HIGHLIGHT_LINE, specs, chamfered=TWO_CORNERS,
                                 merge_seams=specs is None,
                                 margins=viewitem_margins if specs is not None else tasks_margins)
    elif rel == "widgets/translucentbackground.svgz":
        svg = set_opacity(svg, BREEZE_FILL_OPACITY, BASE_FILL_OPACITY)
    elif rel in RING_BORDER_FILES:
        svg = style_ring_border(svg, fill_theme(t), path_for_errors)
    elif rel == "widgets/plasmoidheading.svgz":
        # the bars sit inside dialogs/background popups, so they cut the same corners it does
        svg = chamfer_heading(raw, t["bg"], HEADING_TINT_OPACITY, border_color(t), BORDER_OPACITY,
                              chamfered=CHAMFER_CORNERS["dialogs/background"])
    svg = retint_stylesheet(svg, t)
    return svg


def build(name, key, t, out_dir):
    dest = os.path.join(out_dir, name)
    if os.path.exists(dest):
        shutil.rmtree(dest)
    shutil.copytree(BREEZE, dest)
    # Files this script writes back out uncompressed (Plasma reads .svg or .svgz interchangeably;
    # keeping them uncompressed makes the fork's own diffs from Breeze readable on disk).
    chamfered = [rel for rel in CHAMFER_FILES if os.path.exists(BREEZE + rel)]  # not every variant has every frame
    touched = chamfered + HIGHLIGHT_FILES + RETINT_ONLY_FILES + RING_BORDER_FILES + ["widgets/plasmoidheading.svgz"]
    for rel in touched:
        svg = process(rel, t, rel)
        gz_path = os.path.join(dest, rel)
        svg_path = gz_path[:-1]  # .svgz -> .svg
        os.remove(gz_path)
        with open(svg_path, "w", encoding="utf-8") as f:
            f.write(svg)
    meta_path = os.path.join(dest, "metadata.json")
    meta = open(meta_path, encoding="utf-8").read()
    meta = re.sub(r'"Id"\s*:\s*"default"', f'"Id": "{name}"', meta)
    meta = re.sub(r'"Name"\s*:\s*"Breeze"', f'"Name": "{t["title"]}"', meta)
    meta = re.sub(r'"Description"\s*:\s*"[^"]*"', f'"Description": "{t["title"]}: Breeze, with chamfered gradient frames and the HUD\'s clock-bar border"', meta)
    open(meta_path, "w", encoding="utf-8").write(meta)
    # This package (the "desktoptheme") has its own optional `colors` file, in the exact same
    # [Colors:*] INI format as a KDE colour-scheme .colors file (confirmed against Breeze Dark's own
    # /usr/share/plasma/desktoptheme/breeze-dark/colors) - PlasmaCore.Theme reads it for anything
    # rendered through the Plasma theme system rather than plain KColorScheme/QPalette: Kirigami's
    # "org.kde.desktop" style (System Settings' sidebar highlight, among others) and Plasma::Dialog-
    # based popups (Dolphin's rich file-info tooltip is one - confirmed by a live, post-logout
    # screenshot showing a literal black tooltip background despite gen_theme.py's own
    # tooltip.base.color and [Colors:Tooltip] both being correct). BREEZE (the stock "default" theme
    # this package forks) has no `colors` file of its own either, and neither did this fork - meaning
    # anything routed through PlasmaCore.Theme for our OWN custom-named theme had no explicit source
    # to read and fell through to Plasma's compiled-in internal defaults instead of this project's
    # palette, which is where the black almost certainly comes from. Reusing gen_theme.py's own
    # color_scheme() output verbatim - it's already the identical format - so this package's colours
    # are guaranteed to match the KDE colour scheme exactly, not a second hand-maintained palette.
    open(os.path.join(dest, "colors"), "w", encoding="utf-8").write(color_scheme(t))
    with open(os.path.join(dest, "NOTICE-MassEffect.md"), "w", encoding="utf-8") as f:
        f.write(
            f"# {name}\n\nFork of the **Breeze** Plasma Style (`default`), by the KDE Visual "
            "Design Group, licensed LGPL (see metadata.json's own licence field; Breeze's upstream "
            "licence text is not duplicated here since none shipped with the installed copy).\n\n"
            f"Changes, made by `theme/gen_plasma_style.py` in the mass-effect-hud project:\n"
            f"- `{'`, `'.join(f.replace('.svgz', '.svg') for f in chamfered)}`: the nine frame "
            "pieces and the blur masks are redrawn by `theme/plasma_chamfer.py` with chamfered (cut) "
            "corners instead of Breeze's rounded ones. The fill is a vivid-blue vertical gradient "
            "sampled from the taskbar as it appears on screen (a matching-saturation orange-brown for "
            "Omega), solid in the top and bottom pieces and stretched in between, at opacity {:.3g} "
            "in the default set (translucent/opaque/solid sets use their own levels). The "
            "border is {:.3g} units wide at opacity {:.3g} (alpha measured from that asset) in the "
            "theme's focus colour darkened toward its line colour, to match the clock bar's edge. "
            "`hint-*` (content margins) are Breeze's, untouched; the `shadow-*` drop-shadow pieces are "
            "removed from these frames (FRAME_SHADOWS in the generator), so popups have no drop "
            "shadow and the cut corners are fully transparent.\n"
            "- `widgets/viewitem.svg` (start menu list rows) and `widgets/tasks.svg` (taskbar buttons): "
            "every highlight state's nine pieces are redrawn chamfered, keeping each state's own "
            "colour class and opacities.\n"
            "- `widgets/translucentbackground.svg`: opacity only, same target level.\n"
            "- All touched files: the `current-color-scheme` stylesheet's literal fallback colours "
            f"are updated to {t['title']}'s palette, as a fallback for the moment before Plasma "
            "substitutes the live colour scheme (`ColorScheme-*` classes) at runtime.\n"
            "- `widgets/frame.svg`, `widgets/button.svg`, `widgets/lineedit.svg`, "
            "`widgets/listitem.svg`: colours only, shapes untouched.\n"
            "- `widgets/toolbar.svg`: a plain 9-slice of flat rects (no pre-existing border geometry "
            "to widen, unlike the chamfered frames above) - the whole ring (edges+corners, already a fixed "
            "4px frame) recoloured to the border/accent colour, center piece given the same gradient "
            "fill as everywhere else.\n"
            "- `widgets/plasmoidheading.svg` (the header/footer bar at the top/bottom of some widget "
            "popups): both bars rebuilt by `theme/plasma_chamfer.py` with chamfered outer corners so "
            "they sit flush inside the chamfered frame, one flat dark tint, and a 1-unit divider in "
            "the frame's border colour.\n\n"
            "Everything else in this package is an unmodified copy of Breeze.\n".format(
                BASE_FILL_OPACITY, BORDER_THICKNESS, BORDER_OPACITY)
        )
    return dest


# =====================================================================================================
# ME1-accurate variant: Plasma style "MassEffectCitadel-ME1" + colour scheme "MassEffectCitadelME1".
#
# Built from the ORIGINAL Mass Effect 1 (Legendary Edition) UI values, measured from the game's own
# Flash movies (values live in this file; the game files are never copied into the repo). It is a
# SEPARATE variant: nothing above is changed by it and `--me1` builds only this. Rules the owner set:
#   - fills, gradients, rims and corner cuts are the game's; ME1 never rounds a corner, it cuts 45 degrees
#     on chosen corners, so every frame here is square or 45-degree cut;
#   - hover/focus is ORANGE (#DC671B body, #FF9C5B/#FF9142 hairline), selected is PALE CYAN
#     (#53AFD7 body, #93C4E3 hairline);
#   - the 4.5:1 contrast rule applies to TEXT only; a game text colour that fails is lightened just enough
#     (see ME1_TEXT_BUMPS in the build output) and the fill is never touched.
# Mapping (Plasma element -> game element):
#   widgets/panel-background, widgets/background  -> PCInventory plate (option B)
#   dialogs/background (start menu, OSDs, notifications) -> PCOptions info panel / MainMenu TitleBar (option A)
#   widgets/tooltip      -> Tutorials hint band
#   widgets/plasmoidheading -> MainMenu/PCOptions TitleBar (raised tab step + one BR cut)
#   widgets/viewitem, widgets/tasks -> selection bar / Loot-Inventory card (orange hover, cyan selected)
#   widgets/button       -> PCOptions DefaultBTN;   widgets/scrollbar -> the shared ME1 scrollbar
# Fonts (notes only, kdeglobals is not touched): fontconfig families "Biomass_jpn" (titles), "Tigensu_jpn"
# (body), "Myriad Pro+DFGGothicP-W5" (dialogs).
# =====================================================================================================
ME1_NAME = "MassEffectCitadel-ME1"
ME1_SCHEME = "MassEffectCitadelME1"
ME1_TITLE = "Mass Effect Citadel (ME1 accurate)"

# Game colours (hex) used more than once.
ME1_GROUND = "#111A2E"        # Inventory plate #243760 a0.48 over black = the opaque "window" colour
ME1_ORANGE_TEXT = "#FF9142"   # hover/selected text, toggle, slider, button hover frame
ME1_ORANGE_LINE = "#FF9C5B"   # selection-bar hairline
ME1_ORANGE_LO, ME1_ORANGE_HI = ("#753002", 0.502), ("#DC671B", 0.573)   # hover body (radial, centre -> ends)
ME1_CYAN_LO, ME1_CYAN_HI = ("#2C82BA", 0.502), ("#53AFD7", 0.573)       # selected body
ME1_CYAN_LINE = "#93C4E3"
ME1_RIM_B = ("#4471B3", 0.60)                                           # Inventory/Shop plate rim, 1 px
# Options/MainMenu rim is a 1 px radial #A3D8E4 -> #5BCCE8 a0.70; a 9-slice cannot carry a radial along
# a stroke, so the rim is the mid colour of that ramp.
ME1_RIM_A = (hexs(mix(rgb("#A3D8E4"), rgb("#5BCCE8"), 0.5)), 0.70)

# The tokens every helper above (retint_stylesheet) reads; also used for the package's `colors` file.
ME1_TOKENS = {
    "name": "Citadel-ME1", "title": ME1_TITLE, "bg": "#040D14", "panel": ME1_GROUND, "panel2": "#174868",
    "view": "#0C2434", "line": "#3199C6", "ink": "#CCFFFF", "accent": ME1_ORANGE_TEXT, "focus": ME1_ORANGE_TEXT,
    "ok": "#50E280", "danger": "#FE4E4E", "warn": "#FEDC56",
}

# Fill opacity per variant set (Plasma picks default/translucent/opaque/solid from the user's settings):
# a multiplier on every stop's alpha; None = fully opaque ("solid/").
ME1_VARIANT_ALPHA = {"": 1.0, "translucent/": 0.85, "opaque/": 1.0, "solid/": None}
ME1_FRAMES = {   # frame -> (corner piece size c, {corner: cut size}); the cut is c-1 so the rim's mitre fits
    "widgets/panel-background": (10, {k: 9 for k in ALL_CORNERS}),    # B; scaled: 37 px cuts cannot fit a 30-40 px bar
    "widgets/background": (16, {k: 15 for k in ALL_CORNERS}),         # B; plasmoid popups
    "dialogs/background": (15, {"bottomright": 14}),                  # A; the game's single 14 px BR cut
    "widgets/tooltip": (8, {}),                                       # Tutorials band: square corners
}
# The two vertical fills. A is the opaque-over-black equivalent of the Options panel
# (#0C2C41 a0.30 on top, #4AD0DF a0.22 cyan glow at the bottom -> #040D14 .. #113034 over black), held at
# 0.92 so the blur still shows. B is the Inventory plate as the owner specified it (#243760 a0.90 top,
# #3D65A0 a0.80 bottom; the game also dips to a0.48 in the middle, left out so text stays readable).
ME1_FILL_A = {"axis": "v", "stops": [(0, "#040D14", 0.92), (1, "#113034", 0.92)]}
# B, the Inventory plate's real profile (read off the crop over black): a0.90 sliver on top, the plate
# #243760 at a0.48 (= #111B2E, the ring colour), the darker inner well (#061029 .. ~(5,7,15) over black) in
# the middle, and the #3D65A0 a0.80 glow at the bottom. Each 9-slice row carries its own slice of this one
# profile (see `ref_h`), so the short top and bottom rows do not show as solid bands.
ME1_FILL_B = {"axis": "v", "stops": [(0, "#243760", 0.90), (0.09, "#243760", 0.48), (0.30, "#101B3C", 0.62),
                                     (0.70, "#061029", 0.60), (0.88, "#1E3566", 0.62), (1, "#3D65A0", 0.80)]}
ME1_FILL_TIP = {"axis": "v", "stops": [(0, "#020D44", 0.85), (1, "#020D44", 0.85)]}


def me1_over(fg, alpha, bg):
    """Composite hex `fg` at `alpha` over opaque hex `bg` (colour schemes have no alpha channel)."""
    return hexs(mix(rgb(bg), rgb(fg), alpha))


def _offset_chain(pts, d):
    """Open polyline `pts` moved by d to the right of its direction of travel (screen coordinates, y down),
    corners mitred. In the top-left corner outline (travelling up, then right) that is inward."""
    lines = []
    for (x0, y0), (x1, y1) in zip(pts, pts[1:]):
        length = math.hypot(x1 - x0, y1 - y0)
        ux, uy = (x1 - x0) / length, (y1 - y0) / length
        lines.append(((x0 - uy * d, y0 + ux * d), (ux, uy)))
    out = [lines[0][0]]
    for (p, u), (q, v) in zip(lines, lines[1:]):
        det = -u[0] * v[1] + u[1] * v[0]
        if abs(det) < 1e-9:
            out.append(q)
            continue
        s = (-(q[0] - p[0]) * v[1] + (q[1] - p[1]) * v[0]) / det
        out.append((p[0] + s * u[0], p[1] + s * u[1]))
    (x1, y1), (_, (ux, uy)) = pts[-1], lines[-1]
    out.append((x1 - uy * d, y1 + ux * d))
    return out


def _corner_outline(c, cut, step):
    """Outer boundary of a top-left c x c corner piece, from (0,c) to (c,0), plus a label per segment.
    cut >= c is a pure diagonal; `step` = (drop, lead) is the TitleBar's raised tab: the top edge sits
    `drop` lower for `lead` units, then a 45-degree ramp up."""
    if step:
        drop, lead = step
        return [(0, c), (0, drop), (lead, drop), (lead + drop, 0), (c, 0)], ["left", "top", "top", "top"]
    if cut >= c:
        return [(0, c), (c, 0)], ["diag"]
    if cut > 0:
        return [(0, c), (0, cut), (cut, 0), (c, 0)], ["left", "diag", "top"]
    return [(0, c), (0, 0), (c, 0)], ["left", "top"]


def _piece_size(name, c):
    if name in ALL_CORNERS:
        return c, c
    return {"top": (CENTER, c), "bottom": (CENTER, c), "left": (c, CENTER), "right": (c, CENTER)}.get(name, (CENTER, CENTER))


def _scaled(alpha, k):
    return 1.0 if k is None else min(1.0, alpha * k)


def _rim_style(rim):
    return (f"fill:none;stroke:{rim['color']};stroke-opacity:{rim['alpha']:g};stroke-width:{rim['w']:g};"
            "stroke-linejoin:miter;stroke-linecap:butt")


def _rim_chains(pts, labels, rim, flip_x, flip_y):
    """Stroke sub-paths (lists of points) for the enabled sides of one corner outline, inset by half the
    rim width so the stroke lies inside the piece. A chain that ends where a disabled side begins runs out
    to the piece boundary instead of stopping half a width short."""
    d = rim["w"] / 2
    ins = _offset_chain(pts, d)
    side = {"left": "right" if flip_x else "left", "top": "bottom" if flip_y else "top"}
    on = [(side["left"] in rim["edges"] or side["top"] in rim["edges"]) if lab == "diag" else side[lab] in rim["edges"]
          for lab in labels]

    def out_point(i, end):   # the outer vertex pushed in by d along segment i's normal
        (x0, y0), (x1, y1) = pts[i], pts[i + 1]
        length = math.hypot(x1 - x0, y1 - y0)
        ux, uy = (x1 - x0) / length, (y1 - y0) / length
        x, y = pts[i + 1] if end else pts[i]
        return x - uy * d, y + ux * d

    chains, i = [], 0
    while i < len(on):
        if not on[i]:
            i += 1
            continue
        j = i
        while j + 1 < len(on) and on[j + 1]:
            j += 1
        chain = ins[i:j + 2]
        if i > 0:
            chain[0] = out_point(i, False)
        if j < len(on) - 1:
            chain[-1] = out_point(j, True)
        chains.append(chain)
        i = j + 1
    return chains


def _slice_stops(stops, a, b):
    """The part of a multi-stop profile between fractions a and b, renormalised to 0..1 (colour and alpha
    interpolated linearly), so three rows of a 9-slice can each carry their share of ONE profile."""
    def at(t):
        for (o0, c0, a0), (o1, c1, a1) in zip(stops, stops[1:]):
            if t <= o1:
                f = (t - o0) / (o1 - o0)
                return hexs(mix(rgb(c0), rgb(c1), f)), a0 + (a1 - a0) * f
        return stops[-1][1], stops[-1][2]
    pts = [a] + [o for o, _, _ in stops if a < o < b] + [b]
    return [((t - a) / (b - a), *at(t)) for t in pts]


def _gradient(defs, gid, axis, stops, k):
    grad = _add(defs, "linearGradient", id=gid, x1="0", y1="0", x2="1" if axis == "h" else "0",
                y2="0" if axis == "h" else "1")
    for off, colour, alpha in stops:
        _add(grad, "stop", offset=f"{off:g}", style=f"stop-color:{colour};stop-opacity:{_scaled(alpha, k):g}")


def _emit_piece(root, gid, pos, name, c, blk, grad_id, k):
    """One 9-slice piece of block `blk` as <g id=gid>: fill, then rim, then glow."""
    g = _add(root, "g", id=gid, transform=f"translate({pos[0]:g},{pos[1]:g})")
    fill, ax = blk["fill"], blk["fill"]["axis"]
    col_left, col_right = name.endswith("left"), name.endswith("right")
    if ax == "v":
        slot = 0 if name.startswith("top") else 2 if name.startswith("bottom") else 1
    else:
        slot = 0 if col_left else 2 if col_right else 1
    caps = blk.get("caps")
    if caps and (col_left or col_right):
        paint = f"fill:{caps[0]};fill-opacity:{_scaled(caps[1], k):g};stroke:none"
    elif slot == 1:
        paint = f"fill:url(#{grad_id}{'-' + str(slot) if blk.get('ref_h') else ''});stroke:none"
    elif blk.get("ref_h") and ax == "v":
        paint = f"fill:url(#{grad_id}-{slot});stroke:none"
    else:
        _, colour, alpha = fill["stops"][0 if slot == 0 else -1]
        paint = f"fill:{colour};fill-opacity:{_scaled(alpha, k):g};stroke:none"
    rim = blk.get("rim")
    w, h = _piece_size(name, c)
    if name in ALL_CORNERS:
        flip_x, flip_y = name.endswith("right"), name.startswith("bottom")

        def mirror(points):
            return [((c - x) if flip_x else x, (c - y) if flip_y else y) for x, y in points]

        pts, labels = _corner_outline(c, blk["cuts"].get(name, 0), blk.get("steps", {}).get(name))
        _add(g, "path", d=_poly(mirror(pts + [(c, c)])), style=paint)
        if rim:
            for chain in _rim_chains(pts, labels, rim, flip_x, flip_y):
                _add(g, "path", d=_poly(mirror(chain)).replace(" Z", ""), style=_rim_style(rim))
    else:
        _add(g, "path", d=_rect(0, 0, w, h), style=paint)
        if rim and name in rim["edges"]:
            half = rim["w"] / 2
            line = {"top": f"M 0,{half:g} H {w:g}", "bottom": f"M 0,{h - half:g} H {w:g}",
                    "left": f"M {half:g},0 V {h:g}", "right": f"M {w - half:g},0 V {h:g}"}[name]
            _add(g, "path", d=line, style=_rim_style(rim))
    glow = blk.get("glow")
    if glow and rim and name.startswith(("top", "bottom")) and ("top" if name.startswith("top") else "bottom") in rim["edges"]:
        top = name.startswith("top")
        gy = 0 if top else h - glow[2]
        _add(g, "path", d=_rect(0, gy, w, glow[2]), style=f"fill:url(#me1-glow-{'down' if top else 'up'});stroke:none")
    return g


def me1_svg(raw, blocks, frame=False, masks=False, cols=6):
    """Rewrite one Breeze SVG: delete the old pieces of every block and draw the ME1 ones instead.

    blocks   list of dicts: prefix ("" for a frame's bare ids), c (corner piece size), fill, cuts {corner: size},
             steps {corner: (drop, lead)}, rim {w,color,alpha,edges}, glow (hex, alpha, depth), caps (hex, alpha),
             k (alpha multiplier, None = opaque), margins (left, top, right, bottom) or None
    frame    also: drop Breeze's notes, shadows and tile-centre hint, add hint-stretch-borders, restyle
             thick-center, and write mask-* pieces (blur region) when the source had them or `masks`
    All shadow-* elements go for every file (as for the other chamfered frames: FRAME_SHADOWS = False)."""
    root = etree.fromstring(raw)
    ident = lambda b, name: f"{b['prefix']}-{name}" if b["prefix"] else name  # noqa: E731
    gone = {ident(b, p) for b in blocks for p in PIECES}
    had_masks = False
    for el in list(root.iter()):
        i = el.get("id") or ""
        style = el.get("style") or ""
        drop = i in gone or i.startswith("shadow-")
        if frame:
            had_masks = had_masks or i.startswith("mask-")
            drop = drop or i.startswith("mask-") or i == "hint-tile-center" or el.tag == _q("text") or "fill:#ffff00" in style
        if drop and el.getparent() is not None:
            el.getparent().remove(el)
    if root.get("viewBox"):
        w0, h0 = (float(v) for v in root.get("viewBox").split()[2:4])
    else:
        w0, h0 = float(str(root.get("width")).replace("px", "")), float(str(root.get("height")).replace("px", ""))
    defs = root.find(_q("defs"))
    if defs is None:
        defs = etree.Element(_q("defs"))
        root.insert(0, defs)
    glows = [b["glow"] for b in blocks if b.get("glow")]
    if glows:
        for way, (y1, y2) in (("down", ("0", "1")), ("up", ("1", "0"))):
            gr = _add(defs, "linearGradient", id=f"me1-glow-{way}", x1="0", y1=y1, x2="0", y2=y2)
            _add(gr, "stop", offset="0", style=f"stop-color:{glows[0][0]};stop-opacity:{glows[0][1]:g}")
            _add(gr, "stop", offset="1", style=f"stop-color:{glows[0][0]};stop-opacity:0")

    x, y, row_h = w0 + GAP, 0.0, 0.0
    max_x = max_y = 0.0
    first_grad = None
    for n, b in enumerate(blocks):
        c, k = b["c"], b["k"]
        size = 2 * c + CENTER
        if n and n % cols == 0:
            x, y, row_h = w0 + GAP, y + row_h + GAP, 0.0
        grad_id = f"me1-fill-{n}"
        if b.get("ref_h"):   # one gradient per row: top / middle / bottom slice of the same profile
            fr = c / b["ref_h"]
            for slot, (lo_f, hi_f) in enumerate(((0, fr), (fr, 1 - fr), (1 - fr, 1))):
                _gradient(defs, f"{grad_id}-{slot}", "v", _slice_stops(b["fill"]["stops"], lo_f, hi_f), k)
            first_grad = first_grad or (f"{grad_id}-1", b["fill"], k)
        else:
            _gradient(defs, grad_id, b["fill"]["axis"], b["fill"]["stops"], k)
            first_grad = first_grad or (grad_id, b["fill"], k)
        offs = {"topleft": (0, 0), "top": (c, 0), "topright": (c + CENTER, 0), "left": (0, c), "center": (c, c),
                "right": (c + CENTER, c), "bottomleft": (0, c + CENTER), "bottom": (c, c + CENTER),
                "bottomright": (c + CENTER, c + CENTER)}
        for name in PIECES:
            _emit_piece(root, ident(b, name), (x + offs[name][0], y + offs[name][1]), name, c, b, grad_id, k)
        if b.get("margins"):
            hint_ids = {ident(b, f"hint-{s}-margin") for s in ("left", "top", "right", "bottom")}
            for el in list(root.iter()):   # replace Breeze's own hints for this prefix, do not just add
                if el.get("id") in hint_ids:
                    el.getparent().remove(el)
            for side, amount in zip(("left", "top", "right", "bottom"), b["margins"]):
                v = max(amount, 1e-6)      # KSvg drops a 0 margin; a near-zero rect reads as 0
                _add(root, "rect", id=ident(b, f"hint-{side}-margin"), x="0", y="0", width=f"{v:g}", height=f"{v:g}",
                     style="fill:#ff00ff")
        max_x, max_y = max(max_x, x + size), max(max_y, y + size)
        x, row_h = x + size + GAP, max(row_h, size)

    if frame:
        b = blocks[0]
        if not any(el.get("id") == "hint-stretch-borders" for el in root.iter()):
            _add(root, "rect", id="hint-stretch-borders", x="0", y="0", width="5", height="5", style="fill:#008000")
        for el in root.iter(_q("rect")):
            if el.get("id") == "thick-center":     # the fallback when the panel is too thin for the 9-slice
                el.set("style", f"fill:url(#{first_grad[0]});stroke:none")
                el.attrib.pop("class", None)
        if had_masks or masks:
            c, cuts = b["c"], b["cuts"]
            for name in PIECES:
                ox, oy = {"topleft": (0, 0), "top": (c, 0), "topright": (c + CENTER, 0), "left": (0, c), "center": (c, c),
                          "right": (c + CENTER, c), "bottomleft": (0, c + CENTER), "bottom": (c, c + CENTER),
                          "bottomright": (c + CENTER, c + CENTER)}[name]
                if name in ALL_CORNERS:
                    cut = cuts.get(name, 0)
                    pts, _ = _corner_outline(c, min(c, cut + 1) if cut else 0, None)
                    fl_x, fl_y = name.endswith("right"), name.startswith("bottom")
                    pts = [((c - px) if fl_x else px, (c - py) if fl_y else py) for px, py in pts + [(c, c)]]
                    d = _poly([(x + ox + px, y + oy + py) for px, py in pts])
                else:
                    w, h = _piece_size(name, c)
                    d = _rect(x + ox, y + oy, w, h)
                _add(root, "path", id=f"mask-{name}", d=d)
            max_x, max_y = max(max_x, x + 2 * c + CENTER), max(max_y, y + 2 * c + CENTER)

    new_w, new_h = max(max_x, w0), max(max_y, h0)
    if root.get("viewBox"):
        root.set("viewBox", f"0 0 {new_w:g} {new_h:g}")
    if root.get("width"):
        root.set("width", f"{new_w:g}")
        root.set("height", f"{new_h:g}")
    return etree.tostring(root, xml_declaration=True, encoding="UTF-8").decode("utf-8")


def _symmetric(lo, hi):
    """The radial's centre colour (lo) in the middle, its end colour (hi) towards both ends: the game's
    ellipse is far wider than the shape, so along a row it is a horizontal ramp. A 9-slice carries it as
    solid end columns + a stretched middle."""
    return {"axis": "h", "stops": [(0, hi[0], hi[1]), (0.25, lo[0], lo[1]), (0.75, lo[0], lo[1]), (1, hi[0], hi[1])]}


def _flat(stops_hex):
    return {"axis": "v", "stops": [(0, stops_hex[0], stops_hex[1]), (1, stops_hex[0], stops_hex[1])]}


def me1_blocks(rel):
    """Blocks for one built file (rel is the .svgz path inside the Breeze package). Returns (blocks, frame)."""
    first = rel.split("/")[0] + "/"
    variant = first if first in ME1_VARIANT_ALPHA else ""
    base = rel[len(variant):-len(".svgz")]
    k = ME1_VARIANT_ALPHA[variant]
    sides = {"top", "bottom", "left", "right"}
    if base in ME1_FRAMES:
        c, cuts = ME1_FRAMES[base]
        if base == "dialogs/background":
            fill, rim = ME1_FILL_A, {"w": 1, "color": ME1_RIM_A[0], "alpha": ME1_RIM_A[1], "edges": sides}
        elif base == "widgets/tooltip":
            fill = ME1_FILL_TIP    # 1 px #A5D7DE a0.85 top and bottom lines, #6379D6 a0.10 glow ~7 px; no side lines
            rim = {"w": 1, "color": "#A5D7DE", "alpha": 0.85, "edges": {"top", "bottom"}}
        else:
            fill, rim = ME1_FILL_B, {"w": 1, "color": ME1_RIM_B[0], "alpha": ME1_RIM_B[1], "edges": sides}
        # ref_h: the height each row's slice of the profile is cut for (a 40 unit bar, a 120 unit popup/dialog)
        blk = {"prefix": "", "c": c, "fill": fill, "cuts": cuts, "rim": rim, "k": k,
               "ref_h": {"widgets/panel-background": 40, "widgets/background": 120, "dialogs/background": 110,
                         "widgets/tooltip": 28}[base]}
        if base == "widgets/tooltip":
            blk["glow"] = ("#6379D6", 0.10, 7)
        return [blk], True
    # The DefaultBTN hover is two layers: an opaque outer plate (#DD7F3D, `r*.148+217 g*.148+123 b*.148+56`)
    # with the translucent radial body on top. Over black the crop reads (169,90,36) in the middle and
    # (210,112,45) towards the ends, so the body is composited over #DD7F3D, not over the dark ground.
    over = lambda spec: me1_over(spec[0], spec[1], "#DD7F3D")  # noqa: E731
    hover_body = _symmetric((over(ME1_ORANGE_LO), 1.0), (over(ME1_ORANGE_HI), 1.0))   # opaque: drawn over `normal`
    if rel == "widgets/plasmoidheading.svgz":
        rim = {"w": 1, "color": ME1_RIM_A[0], "alpha": ME1_RIM_A[1], "edges": sides}
        # the TitleBar's teal ramp, dark top -> lighter bottom (crop over black: (6,19,25) .. (16,47,51)).
        # Each of the three rows carries its slice of the one ramp (ref_h), so the short top/bottom rows
        # (14 of ~36 units) do not band.
        title = {"axis": "v", "stops": [(0, "#061319", 1.0), (1, "#102F33", 1.0)]}
        # header = the TitleBar: raised tab step (5 down over 8, then a 45-degree ramp) + one 14 px BR cut;
        # footer = the same plate without the step.
        return [dict(prefix="header", c=14, fill=title, cuts={"bottomright": 14}, steps={"topleft": (5, 8)}, rim=rim, k=1.0, ref_h=36),
                dict(prefix="footer", c=14, fill=title, cuts={"bottomright": 14}, rim=rim, k=1.0, ref_h=36)], False
    cut2 = {corner: 9 for corner in TWO_CORNERS}   # selection bars: two opposite 45-degree cuts (Options: TR + BL)
    if rel == "widgets/viewitem.svgz":
        hover = dict(c=10, fill=_symmetric(ME1_ORANGE_LO, ME1_ORANGE_HI), cuts=cut2,
                     rim={"w": 1, "color": ME1_ORANGE_LINE, "alpha": 1.0, "edges": sides}, k=1.0, margins=VIEWITEM_MARGINS)
        sel = dict(hover, fill=_symmetric(ME1_CYAN_LO, ME1_CYAN_HI),
                   rim={"w": 1, "color": ME1_CYAN_LINE, "alpha": 1.0, "edges": sides})
        return [dict(sel, prefix="selected"), dict(hover, prefix="selected+hover"), dict(hover, prefix="hover")], False
    if rel == "widgets/tasks.svgz":
        out = []
        cut = {corner: HIGHLIGHT_SIZE - 1 for corner in TWO_CORNERS}
        for orient in ("", "north-", "west-", "east-"):
            for state in ("normal", "hover", "focus", "attention", "minimized", "progress"):
                if f"{orient}{state}" not in TASKS_PREFIXES:
                    continue
                if state == "hover":
                    fill, line = _symmetric(ME1_ORANGE_LO, ME1_ORANGE_HI), (ME1_ORANGE_LINE, 1.0)
                elif state == "attention":
                    fill, line = _symmetric(ME1_ORANGE_LO, ME1_ORANGE_HI), ("#FEDC56", 1.0)
                elif state == "focus":
                    fill, line = _symmetric(ME1_CYAN_LO, ME1_CYAN_HI), (ME1_CYAN_LINE, 1.0)
                elif state == "progress":
                    fill, line = _flat(("#50E280", 0.31)), ("#50E280", 0.61)
                elif state == "minimized":
                    fill, line = _symmetric(("#174868", 0.30), ("#226E8F", 0.35)), None
                else:   # normal: the idle row body and its 1 px #3199C6 outline
                    fill, line = _symmetric(("#174868", 0.502), ("#226E8F", 0.573)), ("#3199C6", 0.5)
                rim = {"w": 1, "color": line[0], "alpha": line[1], "edges": sides} if line else None
                out.append(dict(prefix=f"{orient}{state}", c=HIGHLIGHT_SIZE, fill=fill, cuts=cut, rim=rim, k=1.0,
                                margins=tasks_margins(f"{orient}{state}")))
        return out, False
    if rel == "widgets/button.svgz":
        body = _symmetric(("#184A6B", 1.0), ("#237193", 1.0))
        pressed = _symmetric(("#1E5B84", 1.0), ("#2B8AB3", 1.0))
        line = lambda colour: {"w": 1, "color": colour, "alpha": 1.0, "edges": sides}  # noqa: E731
        clear = _flat(("#000000", 0.0))
        blk = lambda prefix, fill, rim, caps=None: dict(prefix=prefix, c=6, fill=fill, cuts={}, rim=rim, caps=caps, k=1.0)  # noqa: E731
        return [blk("normal", body, line("#3199C6")),
                blk("hover", hover_body, {"w": 2, "color": "#DC8547", "alpha": 1.0, "edges": sides}, (ME1_ORANGE_TEXT, 1.0)),   # the game's solid orange caps
                blk("focus", clear, line(ME1_ORANGE_TEXT)),
                blk("pressed", pressed, line("#3199C6")),
                blk("toolbutton-hover", hover_body, {"w": 2, "color": "#DC8547", "alpha": 1.0, "edges": sides}),
                blk("toolbutton-focus", clear, line(ME1_ORANGE_TEXT)),
                blk("toolbutton-pressed", pressed, line("#3199C6"))], False
    if rel == "widgets/scrollbar.svgz":
        track = dict(c=6, fill=_flat(("#36598D", 1.0)), cuts={k_: 6 for k_ in ALL_CORNERS}, rim=None, k=1.0)  # pointed ends
        thumb = dict(c=3, cuts={}, rim=None, k=1.0)
        return [dict(track, prefix="background-vertical"), dict(track, prefix="background-horizontal"),
                dict(thumb, prefix="slider", fill=_flat(("#66CCFF", 0.729))),
                dict(thumb, prefix="mouseover-slider", fill=_flat(("#FFA800", 0.83)))], False
    raise KeyError(rel)


TASKS_PREFIXES = {f"{o}{s}" for o in ("", "north-", "west-", "east-") for s in ("normal", "hover", "focus", "attention", "minimized", "progress")}
# Plain Breeze files that only get the new fallback colours (their shapes are not redrawn): see README.
ME1_RETINT_ONLY = ["widgets/translucentbackground.svgz", "widgets/frame.svgz", "widgets/lineedit.svgz",
                    "widgets/listitem.svgz", "widgets/toolbar.svgz"]


def me1_bump(fg_hex, bgs, label, log, unresolved, floor=4.5):
    """Lighten text colour `fg_hex` toward white by the least amount that reaches `floor` against every
    background in `bgs`. Text only: the background is never touched. If even white fails it is reported."""
    def worst(c):
        return min(contrast(c, rgb(b)) for b in bgs)
    if worst(rgb(fg_hex)) >= floor:
        return fg_hex
    if worst((255, 255, 255)) < floor:
        unresolved.append((label, fg_hex, worst(rgb(fg_hex))))
        return fg_hex
    for step in range(1, 101):
        new = hexs(mix(rgb(fg_hex), (255, 255, 255), step / 100))
        if worst(rgb(new)) >= floor:
            log.append((label, fg_hex, new, worst(rgb(fg_hex)), worst(rgb(new))))
            return new
    raise AssertionError("unreachable")


def me1_color_scheme():
    """The KDE colour scheme `MassEffectCitadelME1`: returns (text, bumps, unresolved).

    Every translucent game fill is composited over the scheme's own ground first (a .colors file has no
    alpha). Selection is the PALE CYAN family (#2C82BA a0.502 .. #53AFD7 a0.573 over the ground) and the
    decoration colours (focus/hover) are the ORANGE ones, per the owner's rule hover/focus orange,
    selected cyan. Text colours that fail 4.5:1 on their section's backgrounds are lightened (bumps)."""
    ground = ME1_GROUND
    sel_lo, sel_hi = me1_over(*ME1_CYAN_LO, ground), me1_over(*ME1_CYAN_HI, ground)
    sel_mid = hexs(mix(rgb(sel_lo), rgb(sel_hi), 0.5))
    bumps, unresolved = [], []

    def rows(name, bg, alt, fg, inactive, active, focus, hover, extra_bgs=(), check_alt=True, **kw):
        bgs = [bg, *([alt] if check_alt else []), *extra_bgs]
        txt = {"ForegroundNormal": fg, "ForegroundInactive": inactive, "ForegroundActive": active,
               "ForegroundLink": kw.get("link", "#66CCFF"), "ForegroundVisited": kw.get("vis", ME1_CYAN_LINE),
               "ForegroundNegative": kw.get("neg", "#FE4E4E"), "ForegroundNeutral": kw.get("neu", "#FEDC56"),
               "ForegroundPositive": kw.get("pos", "#50E280")}
        txt = {key: me1_bump(v, bgs, f"{name} {key}", bumps, unresolved) for key, v in txt.items()}
        allrows = {"BackgroundAlternate": alt, "BackgroundNormal": bg, "DecorationFocus": focus,
                   "DecorationHover": hover, **txt}
        body = "\n".join(f"{key}={','.join(str(v) for v in rgb(val))}" for key, val in sorted(allrows.items()))
        return f"[{name}]\n{body}\n"

    O, OL = ME1_ORANGE_TEXT, ME1_ORANGE_LINE
    out = [
        # Disabled: the game greys art and text with colour*0.27+74; #666666 is its disabled text. KDE fades
        # foreground toward `Color` by ColorAmount, so this lands near #666666. Disabled text is exempt from 4.5:1.
        "[ColorEffects:Disabled]\nColor=102,102,102\nColorAmount=0.75\nColorEffect=2\nContrastAmount=0\n"
        "ContrastEffect=0\nIntensityAmount=0\nIntensityEffect=0\n",
        "[ColorEffects:Inactive]\nChangeSelectionColor=true\nColor=112,111,110\nColorAmount=0.025\n"
        "ColorEffect=2\nContrastAmount=0.1\nContrastEffect=2\nEnable=false\nIntensityAmount=0\nIntensityEffect=0\n",
        # Button: DefaultBTN body #174868 -> #226E8F, label #FFFFFF, hover/focus orange
        # (text is checked against the body #174868 only: #226E8F is the button's lighter end, which text never sits on alone)
        rows("Colors:Button", "#174868", "#226E8F", "#FFFFFF", "#99CCCC", O, O, OL, check_alt=False),
        rows("Colors:Complementary", "#040D14", "#113034", "#CCFFFF", "#99CCCC", O, O, OL),
        # Header: TitleBar plate (#113034 over black), title #CCFFFF; inactive = the dark end
        rows("Colors:Header", "#113034", "#040D14", "#CCFFFF", "#99CCCC", O, O, OL),
        rows("Colors:Header][Inactive", "#040D14", "#040D14", "#99CCCC", "#99CCCC", O, O, OL),
        # Selection: pale cyan body, text #99FFFF (game selected-row text); all status text takes the same
        rows("Colors:Selection", sel_mid, sel_lo, "#99FFFF", "#99FFFF", O, O, OL, extra_bgs=(sel_hi,),
             link="#99FFFF", vis="#99FFFF", neg="#99FFFF", neu="#99FFFF", pos="#99FFFF"),
        # Tooltip: Tutorials band #020D44 / #050E3E, text #8CDBDC
        rows("Colors:Tooltip", "#020D44", "#050E3E", "#8CDBDC", "#99CCCC", O, O, OL),
        rows("Colors:View", "#0C2434", "#133F52", "#CCFFFF", "#99CCCC", O, O, OL),
        rows("Colors:Window", ground, "#202F54", "#CCFFFF", "#99CCCC", O, O, OL),
        f"[General]\nColorScheme={ME1_SCHEME}\nName={ME1_TITLE}\nTintFactor=0.05\nTitlebarIsAccentColored=false\n"
        "shadeSortColumn=true\n",
        "[KDE]\ncontrast=4\n",
        f"[WM]\nactiveBackground={','.join(map(str, rgb('#113034')))}\nactiveBlend={','.join(map(str, rgb('#040D14')))}\n"
        f"activeForeground={','.join(map(str, rgb('#CCFFFF')))}\ninactiveBackground={','.join(map(str, rgb('#040D14')))}\n"
        f"inactiveBlend={','.join(map(str, rgb('#040D14')))}\ninactiveForeground={','.join(map(str, rgb('#99CCCC')))}\n",
    ]
    return "\n".join(out), bumps, unresolved


def me1_backdrop_report():
    """Text contrast of the translucent plates over black / mid grey / white, so the assumption is visible."""
    lines = []
    for label, (hexc, alpha), text in (("panel top (B)", ("#243760", 0.90), "#CCFFFF"), ("panel plate (B)", ("#243760", 0.48), "#CCFFFF"),
                                       ("panel well (B)", ("#061029", 0.60), "#CCFFFF"), ("panel bottom (B)", ("#3D65A0", 0.80), "#CCFFFF"),
                                       ("dialog top (A)", ("#040D14", 0.92), "#CCFFFF"), ("dialog bottom (A)", ("#113034", 0.92), "#CCFFFF"),
                                       ("tooltip", ("#020D44", 0.85), "#8CDBDC")):
        cells = []
        for name, back in (("black", "#000000"), ("grey", "#808080"), ("white", "#FFFFFF")):
            comp = me1_over(hexc, alpha, back)
            cells.append(f"{name}: {contrast(rgb(text), rgb(comp)):.1f}")
        lines.append(f"  {label:20s} text {text}  " + "  ".join(cells))
    return lines


def build_me1(out_dir):
    dest = os.path.join(out_dir, ME1_NAME)
    if os.path.exists(dest):
        shutil.rmtree(dest)
    shutil.copytree(BREEZE, dest)
    scheme, bumps, unresolved = me1_color_scheme()
    frames = [f"{v}{b}.svgz" for v in ME1_VARIANT_ALPHA for b in ME1_FRAMES]
    frames = [rel for rel in frames if os.path.exists(BREEZE + rel)]
    others = ["widgets/plasmoidheading.svgz", "widgets/viewitem.svgz", "widgets/tasks.svgz", "widgets/button.svgz",
              "widgets/scrollbar.svgz"]
    for rel in frames + others + ME1_RETINT_ONLY:
        with gzip.open(BREEZE + rel, "rb") as f:
            raw = f.read()
        if rel in ME1_RETINT_ONLY:
            svg = raw.decode("utf-8")
            if rel == "widgets/translucentbackground.svgz":
                svg = set_opacity(svg, BREEZE_FILL_OPACITY, BASE_FILL_OPACITY)
        else:
            blocks, frame = me1_blocks(rel)
            # Breeze's opaque/ frames have no blur masks; give them one like the other chamfered themes do
            svg = me1_svg(raw, blocks, frame=frame, masks=rel.startswith("opaque/"))
        svg = retint_stylesheet(svg, ME1_TOKENS)
        os.remove(os.path.join(dest, rel))
        with open(os.path.join(dest, rel[:-1]), "w", encoding="utf-8") as f:
            f.write(svg)
    meta_path = os.path.join(dest, "metadata.json")
    meta = open(meta_path, encoding="utf-8").read()
    meta = re.sub(r'"Id"\s*:\s*"default"', f'"Id": "{ME1_NAME}"', meta)
    meta = re.sub(r'"Name"\s*:\s*"Breeze"', f'"Name": "{ME1_TITLE}"', meta)
    meta = re.sub(r'"Description"\s*:\s*"[^"]*"', f'"Description": "{ME1_TITLE}: Breeze, with frames redrawn from the original Mass Effect 1 UI values"', meta)
    open(meta_path, "w", encoding="utf-8").write(meta)
    open(os.path.join(dest, "colors"), "w", encoding="utf-8").write(scheme)   # same file the colour scheme is
    with open(os.path.join(dest, "NOTICE-MassEffect.md"), "w", encoding="utf-8") as f:
        f.write(f"# {ME1_NAME}\n\nFork of the **Breeze** Plasma Style (`default`), by the KDE Visual Design Group, LGPL. "
                "Changes by `theme/gen_plasma_style.py --me1`: panel, popup, tooltip, title-bar, list-highlight, "
                "taskbar-button, button and scrollbar pieces redrawn with square or 45-degree-cut corners, fills "
                "and rims from the original Mass Effect 1 UI (values only, no game files). Everything else is Breeze.\n")
    return dest, scheme, bumps, unresolved


def main_me1(out):
    dest, scheme, bumps, unresolved = build_me1(out)
    cs_dir = os.path.join(out, "color-schemes")
    os.makedirs(cs_dir, exist_ok=True)
    cs_path = os.path.join(cs_dir, f"{ME1_SCHEME}.colors")
    open(cs_path, "w", encoding="utf-8").write(scheme)
    print(f"{ME1_NAME}: built at {dest}\n{ME1_SCHEME}: written to {cs_path}")
    print("text bumps (game colour -> lightened, contrast before -> after):")
    for label, old, new, before, after in bumps:
        print(f"  {label}: {old} -> {new}  ({before:.2f} -> {after:.2f})")
    for label, old, ratio in unresolved:
        print(f"  UNRESOLVED (white fails too): {label}: {old} ({ratio:.2f})")
    print("text contrast of the translucent plates over different backdrops (assumption: a dark/mid backdrop):")
    print("\n".join(me1_backdrop_report()))
    if "--install" in sys.argv:   # NOT exercised by the author: see theme/README.md
        home = os.path.expanduser("~/.local/share")
        for src, dst in ((dest, os.path.join(home, "plasma/desktoptheme", ME1_NAME)),):
            os.makedirs(os.path.dirname(dst), exist_ok=True)
            if os.path.exists(dst):
                shutil.rmtree(dst)
            shutil.copytree(src, dst)
            print(f"   installed -> {dst} (nothing activated)")
        os.makedirs(os.path.join(home, "color-schemes"), exist_ok=True)
        shutil.copy(cs_path, os.path.join(home, "color-schemes", f"{ME1_SCHEME}.colors"))
        print(f"   installed -> {home}/color-schemes/{ME1_SCHEME}.colors (nothing activated)")


def main():
    out = sys.argv[1]
    if "--me1" in sys.argv:
        main_me1(out)
        return
    for key, t in THEMES.items():
        name = "MassEffect" + t["name"]
        dest = build(name, key, t, out)
        print(f"{name}: built at {dest}")
        if "--install" in sys.argv:
            home = os.path.expanduser("~/.local/share/plasma/desktoptheme")
            os.makedirs(home, exist_ok=True)
            target = os.path.join(home, name)
            if os.path.exists(target):
                shutil.rmtree(target)
            shutil.copytree(dest, target)
            print(f"   installed -> {target} (nothing activated)")


if __name__ == "__main__":
    main()
