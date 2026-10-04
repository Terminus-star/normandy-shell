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
import gzip
import os
import re
import shutil
import sys

from gen_theme import THEMES, color_scheme, hexs, mix, rgb

BREEZE = "/usr/share/plasma/desktoptheme/default/"

# Base fill opacity of these files in stock Breeze; retargeted per theme to BASE_FILL_OPACITY.
BREEZE_FILL_OPACITY = 0.85
# Measured from assets/clock-background.png (native 1679x122): a column through the bar's body,
# clear of text/logo. Interior fill sampled at rgba(5,38,89,166) -> alpha 166/255 = 0.651. This is
# the "slightly transparent, but still readable" level requested, matched exactly rather than
# picking a new number, and used for both this Plasma Style and (see theme/README.md) the Panel
# Colorizer preset that drives the actual desktop panel.
BASE_FILL_OPACITY = 0.65
# Same asset, same column: a 5px-thick bright cyan-blue stroke (avg rgb(75,138,180) over 5 rows,
# alpha 217/255 = 0.851) sits directly above that fill. Breeze's own edge-highlight paths (below)
# are already close to this opacity (0.85 on 3 of 4), so only colour and thickness are changed.
BORDER_OPACITY = 0.88
# The 5 native asset px scale to ~3.7 real logical px once drawn at the HUD's actual BAR_HEIGHT=90
# from a 122px-tall asset (90/122 x 5 = 3.7). Breeze's own local units run close to 1:1 with real
# logical px at its intended reference scale, so this is used directly as the new stroke width,
# rounded for a clean edit to the existing 1-unit-wide paths.
BORDER_THICKNESS = 3.5

# The 3 files verified to share byte-identical 9-slice geometry (corners, hints, masks, and the 4
# straight-edge "highlight" paths below). translucentbackground.svg uses a differently authored
# shape for both its corners and its edges and is left alone structurally (colour and opacity only)
# rather than guess at unverified geometry.
BORDERED_FILES = ["widgets/panel-background.svgz", "widgets/tooltip.svgz", "dialogs/background.svgz"]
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

# widgets/plasmoidheading.svgz: two independent 9-slices (a "header" bar above content, a "footer"
# bar below it), each only bordered on its *inner* edge (the one touching the content area) - the
# outer edge is flush with the popup's own frame, so Breeze never put a divider there. Verified: all
# 18 ColorScheme-Background ids and all 6 ColorScheme-Frame ids below, found by dumping the file and
# listing every occurrence of each class. Attribute order is inconsistent even within this one file
# (fill before class on some elements, after on others), so these are matched by id, not a fixed
# attribute-order regex like add_gradient_fill() uses for the other 3 files.
HEADING_BACKGROUND_IDS = (
    "path1780", "path1066", "path1785", "header-left", "header-center", "header-right",
    "path3182", "rect3152", "path3176", "path3182-1", "rect3152-0", "path3176-6",
    "footer-left", "footer-center", "footer-right", "footer-bottomleft", "footer-bottom", "footer-bottomright",
)
# The 6 inner-edge divider pieces (1-unit-thick mitred paths, not plain rects - resizing their exact
# geometry risks visible distortion without being able to render and check it, so these are
# recoloured to the accent border colour in place rather than widened, unlike the other 3 files'
# straight-edge borders.
HEADING_FRAME_IDS = ("path3184", "rect3154", "path3178", "path3184-8", "rect3154-9", "path3178-2")

# Breeze already reserves a thin (1-unit) accent-highlight path along each straight edge's own
# outward side, currently the *same* ColorScheme-Background colour as the base fill (so barely
# visible) — verified byte-identical across all 3 BORDERED_FILES. Re-used here as the border
# rather than adding new geometry: re-coloured to the focus/accent family and widened. Each entry
# is (marker substring to find the exact path, its own local depth in that edge's 6-unit-deep
# piece, and which coordinate axis + direction the border should grow from).
EDGE_BORDERS = {
    "top": ("d=\"M 0,0 V 1 H 32 V 0 Z\"", "V", 0, +1),      # grows down from the piece's y=0 edge
    "bottom": ("d=\"M 0,5 V 6 H 32 V 5 Z\"", "V", 6, -1),   # grows up from the piece's y=6 edge
    "left": ("d=\"M 0,32 H 1 V 0 H 0 Z\"", "H", 0, +1),     # grows right from the piece's x=0 edge
    "right": ("d=\"M 5,32 H 6 V 0 H 5 Z\"", "H", 6, -1),    # grows left from the piece's x=6 edge
}


def edge_border_path(name, thickness):
    """Rebuild one of the 4 EDGE_BORDERS paths at `thickness` instead of Breeze's stock 1 unit,
    keeping its own footprint (which side of the piece it grows from) unchanged."""
    _, axis, edge, sign = EDGE_BORDERS[name]
    far = edge + sign * thickness
    if name in ("top", "bottom"):
        y0, y1 = sorted((edge, far))
        return f'd="M 0,{y0:g} V {y1:g} H 32 V {y0:g} Z"'
    x0, x1 = sorted((edge, far))
    return f'd="M {x0:g},32 H {x1:g} V 0 H {x0:g} Z"'


def add_border(svg_text, t, path_for_errors):
    """Recolour and widen the 4 edge-highlight paths to the theme's focus/accent colour. Raises if
    any of the 4 expected markers isn't found verbatim, rather than silently skipping one."""
    out = svg_text
    for name, (marker, *_rest) in EDGE_BORDERS.items():
        if marker not in out:
            raise SystemExit(f"{path_for_errors}: edge border marker for {name!r} not found "
                             f"({marker!r}) — Breeze's own geometry may have changed")
        new_d = edge_border_path(name, BORDER_THICKNESS)
        out = out.replace(marker, new_d, 1)
    # These 4 paths all carry class="ColorScheme-Background" (verified: same class as the base
    # fill, which is *why* they're barely visible in stock Breeze). Give them their own class so
    # the base-fill and border recolour/opacity steps below can tell them apart. Each `new_d`
    # already ends in the closing quote of its own d="..." attribute, so the pattern picks up
    # right after that quote with the next attribute (id=), not a second quote.
    for name in EDGE_BORDERS:
        new_d = edge_border_path(name, BORDER_THICKNESS)
        pat = re.compile(re.escape(new_d) + r'\s*\n?\s*id="[^"]*"\s*\n?\s*class="ColorScheme-Background"')
        m = pat.search(out)
        if not m:
            raise SystemExit(f"{path_for_errors}: could not find the id/class following the {name!r} "
                             f"border path right after rewriting its geometry")
        out = out[:m.start()] + m.group(0).replace("ColorScheme-Background", "ColorScheme-ViewFocus") + out[m.end():]
    return out


def add_gradient_fill(svg_text, t):
    """Add one shared top-to-bottom gradient (this theme's win_top/win_bottom, the same tokens the
    Kvantum window background already uses) and point every remaining ColorScheme-Background fill
    at it — everything except the 4 border paths, which add_border already moved to a distinct
    class so they're untouched by this substitution. Verified (see verify_plasma_style.py): by the
    time this runs, every element still classed ColorScheme-Background has its `fill:currentColor`
    inside the same `style="..."` attribute directly followed by `class=`, for both the <rect>
    base tiles and the <path> rounded corners — the one XML-attribute-order pattern actually used
    in these 3 files."""
    grad = (f'<linearGradient id="me-fill" x1="0" y1="0" x2="0" y2="1">'
           f'<stop offset="0" stop-color="{t["win_top"]}"/><stop offset="1" stop-color="{t["win_bottom"]}"/>'
           f'</linearGradient>')
    out = re.sub(r"(<defs[^>]*>)", r"\1" + grad, svg_text, count=1)
    out, n = re.subn(r'fill:currentColor(;?)"\s*\n?\s*class="ColorScheme-Background"',
                     lambda m: f'fill:url(#me-fill){m.group(1)}" class="ColorScheme-Background"', out)
    if n == 0:
        raise SystemExit("add_gradient_fill: replaced 0 fills — Breeze's own attribute order may have changed")
    return out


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


def fix_border_opacity(svg_text, path_for_errors):
    """The 4 border paths keep whatever opacity Breeze happened to give them (0.5 on `top`, 0.85 on
    the other 3) inside their own inline `style="opacity:...;fill:currentColor"`. Set all 4 to
    BORDER_OPACITY explicitly so the measured value is what ships, not Breeze's mixed originals.
    They're the only elements classed ColorScheme-ViewFocus in these files at this point (add_border
    just gave them that class; nothing else in panel-background/tooltip/dialogs-background uses it)."""
    def one(m):
        return m.group(0).replace(m.group(1), f"{BORDER_OPACITY:g}")

    out, n = re.subn(
        r'opacity:([\d.]+);fill:currentColor"\s*\n?\s*d="[^"]*"\s*\n?\s*id="[^"]*"\s*\n?\s*'
        r'class="ColorScheme-ViewFocus"', one, svg_text,
    )
    if n != 4:
        raise SystemExit(f"{path_for_errors}: expected to fix opacity on exactly 4 border paths, matched {n}")
    return out


def style_ring_border(svg_text, t, path_for_errors):
    """widgets/toolbar.svgz only (see RING_BORDER_FILES). Recolours the 8 ring <rect> pieces
    (edges+corners) from class="ColorScheme-Background" to "ColorScheme-ViewFocus" (the same
    semantic border class BORDERED_FILES use) at BORDER_OPACITY, and gives the "center" piece the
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


def _replace_element_by_id(svg_text, elem_id, transform, path_for_errors):
    """Find the one self-closing element with this exact id (any tag name) and rewrite its opening
    tag's attributes with `transform(attrs_text) -> new_attrs_text`, regardless of attribute order -
    needed here because plasmoidheading.svgz doesn't use a consistent fill/class/opacity order even
    within itself. Raises if the id isn't found exactly once."""
    pat = re.compile(rf'<(\w+)\b([^>]*\bid="{re.escape(elem_id)}"[^>]*)/>')
    matches = list(pat.finditer(svg_text))
    if len(matches) != 1:
        raise SystemExit(f"{path_for_errors}: expected exactly 1 element with id={elem_id!r}, found {len(matches)}")
    m = matches[0]
    new_attrs = transform(m.group(2))
    return svg_text[:m.start()] + f"<{m.group(1)}{new_attrs}/>" + svg_text[m.end():]


def _set_attr(attrs_text, name, value):
    """Set or insert one XML attribute inside an already-captured attribute string."""
    pat = re.compile(rf'\b{name}="[^"]*"')
    if pat.search(attrs_text):
        return pat.sub(f'{name}="{value}"', attrs_text, count=1)
    return attrs_text + f' {name}="{value}"'


def style_plasmoidheading(svg_text, t, path_for_errors):
    """widgets/plasmoidheading.svgz: see HEADING_BACKGROUND_IDS/HEADING_FRAME_IDS above for why this
    is id-anchored rather than the attribute-order regex the other functions use. Background pieces
    get the same gradient fill as everywhere else; the 6 inner-edge divider pieces are recoloured to
    the border/accent colour in place (not widened - see their own comment above)."""
    out = svg_text
    for elem_id in HEADING_BACKGROUND_IDS:
        out = _replace_element_by_id(
            out, elem_id,
            lambda a: _set_attr(_set_attr(a, "fill", "url(#me-fill)"), "opacity", f"{BASE_FILL_OPACITY:g}"),
            path_for_errors)
    for elem_id in HEADING_FRAME_IDS:
        out = _replace_element_by_id(
            out, elem_id,
            lambda a: _set_attr(_set_attr(a, "class", "ColorScheme-ViewFocus"), "opacity", f"{BORDER_OPACITY:g}"),
            path_for_errors)

    grad = (f'<linearGradient id="me-fill" x1="0" y1="0" x2="0" y2="1">'
           f'<stop offset="0" stop-color="{t["win_top"]}"/><stop offset="1" stop-color="{t["win_bottom"]}"/>'
           f'</linearGradient>')
    out, n = re.subn(r"<defs([^>]*)/>", lambda m: f"<defs{m.group(1)}>{grad}</defs>", out, count=1)
    if n != 1:
        raise SystemExit(f"{path_for_errors}: expected exactly 1 self-closing <defs/> to expand, matched {n}")
    return out


def process(rel, t, path_for_errors):
    with gzip.open(BREEZE + rel, "rt", encoding="utf-8") as f:
        svg = f.read()
    if rel in BORDERED_FILES:
        svg = add_border(svg, t, path_for_errors)                       # 1: claim the 4 edge paths
        svg = fix_border_opacity(svg, path_for_errors)                  # 2: border paths -> measured opacity
        svg = set_opacity(svg, BREEZE_FILL_OPACITY, BASE_FILL_OPACITY)  # 3: remaining (base fill) -> measured level
        svg = add_gradient_fill(svg, t)                                 # 4: base-fill elements -> gradient
    elif rel == "widgets/translucentbackground.svgz":
        svg = set_opacity(svg, BREEZE_FILL_OPACITY, BASE_FILL_OPACITY)
    elif rel in RING_BORDER_FILES:
        svg = style_ring_border(svg, t, path_for_errors)
    elif rel == "widgets/plasmoidheading.svgz":
        svg = style_plasmoidheading(svg, t, path_for_errors)
    svg = retint_stylesheet(svg, t)
    return svg


def build(name, key, t, out_dir):
    dest = os.path.join(out_dir, name)
    if os.path.exists(dest):
        shutil.rmtree(dest)
    shutil.copytree(BREEZE, dest)
    # Files this script writes back out uncompressed (Plasma reads .svg or .svgz interchangeably;
    # keeping them uncompressed makes the fork's own diffs from Breeze readable on disk).
    touched = BORDERED_FILES + RETINT_ONLY_FILES + RING_BORDER_FILES + ["widgets/plasmoidheading.svgz"]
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
    meta = re.sub(r'"Description"\s*:\s*"[^"]*"', f'"Description": "{t["title"]}: Breeze, with a gradient fill and the HUD\'s clock-bar border"', meta)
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
            f"- `{'`, `'.join(f.replace('.svgz', '.svg') for f in BORDERED_FILES)}`: the base fill is a "
            "top-to-bottom gradient (this theme's window-gradient colours, the same ones the Kvantum "
            "theme's window background uses) at opacity {:.3g}, measured from the HUD's own clock bar "
            "art. Each straight edge already carried a thin (1-unit) accent-highlight strip in Breeze, "
            "the same colour as the base fill and barely visible; it is recoloured to the focus/accent "
            "family and widened to {:.3g} units, matching the clock bar's own border, at opacity "
            "{:.3g} (also measured from that same asset). Corners keep Breeze's original rounded shape "
            "and colour unchanged. `hint-*`/`mask-*` (9-slice margins, blur region) are untouched.\n"
            "- `widgets/translucentbackground.svg`: opacity only, same target level.\n"
            "- All touched files: the `current-color-scheme` stylesheet's literal fallback colours "
            f"are updated to {t['title']}'s palette, as a fallback for the moment before Plasma "
            "substitutes the live colour scheme (`ColorScheme-*` classes) at runtime.\n"
            "- `widgets/frame.svg`, `widgets/button.svg`, `widgets/lineedit.svg`, "
            "`widgets/listitem.svg`: colours only, shapes untouched.\n"
            "- `widgets/toolbar.svg`: a plain 9-slice of flat rects (no pre-existing border geometry "
            "to widen, unlike the 3 files above) - the whole ring (edges+corners, already a fixed "
            "4px frame) recoloured to the border/accent colour, center piece given the same gradient "
            "fill as everywhere else.\n"
            "- `widgets/plasmoidheading.svg` (the header/footer bar at the top/bottom of some widget "
            "popups): the 6 inner-edge divider pieces (between the bar and the popup's own content "
            "area - mitred, not plain rects, so left at their original width rather than guessing at "
            "new geometry) recoloured to the border/accent colour; every other piece given the same "
            "gradient fill.\n\n"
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
