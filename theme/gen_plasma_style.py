#!/usr/bin/env python3
"""Fork the system's Breeze Plasma Style into gradient, bordered Citadel and Omega variants.

    gen_plasma_style.py <out-dir>            write MassEffectCitadel/ and MassEffectOmega/
    gen_plasma_style.py <out-dir> --install  also copy into ~/.local/share/plasma/desktoptheme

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
import os
import re
import shutil
import sys

from gen_theme import THEMES, color_scheme, hexs, mix, rgb
from plasma_chamfer import ALL_CORNERS, chamfer_frame, chamfer_heading, chamfer_highlights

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


def main():
    out = sys.argv[1]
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
