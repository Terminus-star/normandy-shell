#!/usr/bin/env python3
"""Fork the system's Breeze Plasma Style into chamfered Citadel and Omega variants.

    gen_plasma_style.py <out-dir>            write MassEffectCitadel/ and MassEffectOmega/
    gen_plasma_style.py <out-dir> --install  also copy into ~/.local/share/plasma/desktoptheme

This is the "Plasma Style" (System Settings > Appearance > Plasma Style, internally the
"desktoptheme" package) — the SVG-based chrome for panels, popups, tooltips and dialogs. It is a
different system from Kvantum (which only skins QWidget apps) and the KDE colour scheme (flat
palette only): this is what makes the panel, the app-launcher popup, notification popups, OSDs and
System Settings itself use the same chamfered, gradient look as the Kvantum theme and the HUD.

Read from /usr/share/plasma/desktoptheme/default (Breeze, LGPL, by the KDE Visual Design Group) at
generation time and never stored in this repo. Every Breeze SVG already recolours itself through
CSS classes like `ColorScheme-Background` and `ColorScheme-ViewFocus`, resolved at runtime against
whichever KDE colour scheme is active (Plasma::Svg::stylesheet()) — the same mechanism the YAMIS
icon fork's `currentColor` reads. Because MassEffectCitadel/Omega (gen_theme.py) already set
DecorationFocus and the Window/View colours, most of the retint is automatic once that colour
scheme is active; this script only needs to reshape the corners and adjust opacity for blur.
"""
import os
import re
import shutil
import sys

from gen_theme import THEMES, hexs, mix, rgb

BREEZE = "/usr/share/plasma/desktoptheme/default/"
CORNERS = ("topleft", "topright", "bottomleft", "bottomright")
CHAMFERED_CORNERS = ("topleft", "bottomright")  # same convention as Kvantum's CHAMFER treatment

# Files whose 4 corners are the exact "M.. H/V.. C.. Z" quarter-circle shape (verified byte-
# identical between panel-background and tooltip; dialogs/background matches up to its group
# transform). These get real corner surgery. translucentbackground.svgz uses a differently
# authored rounded-square path and is left structurally alone (recolour + opacity only) rather
# than risk a wrong shape with no way to preview it outside a live Plasma session.
CHAMFER_FILES = ["widgets/panel-background.svgz", "widgets/tooltip.svgz", "dialogs/background.svgz"]
# Files that keep their shape but get the opacity/hex treatment for consistency and, on the
# panel/popup backgrounds, more visible blur.
RETINT_ONLY_FILES = ["widgets/translucentbackground.svgz", "widgets/frame.svgz", "widgets/button.svgz",
                      "widgets/lineedit.svgz", "widgets/listitem.svgz"]
# Base fill opacity of the three chamfered files in stock Breeze; lowered per theme so the
# always-on KWin blur (see README) shows through more, i.e. "add blur alongside transparency".
BREEZE_FILL_OPACITY = 0.85


def parse_leg(cmd, arg, cur):
    x, y = cur
    c = cmd.upper()
    if c == "H":
        x = float(arg) if cmd.isupper() else x + float(arg)
    elif c == "V":
        y = float(arg) if cmd.isupper() else y + float(arg)
    else:
        raise ValueError(f"unsupported leg command {cmd!r}")
    return (x, y)


def transform_corner(d, mode):
    """d is 'M x0,y0 <leg> <leg> C/c ... Z' (two H/V legs then a curve back to the start).
    mode 'chamfer': replace the curve with a straight line to the start (45-degree cut).
    mode 'square': replace the curve with a straight line through the box's 4th corner (no cut).
    Returns the new d string, or None if d doesn't match this exact shape (caller must not guess)."""
    m = re.match(
        r"M\s*([\d.+-]+)[,\s]([\d.+-]+)\s+([HhVv])\s*([\d.+-]+)\s+([HhVv])\s*([\d.+-]+)\s+"
        r"([Cc])\s*[\d.+-]+[,\s][\d.+-]+\s+[\d.+-]+[,\s][\d.+-]+\s+([\d.+-]+)[,\s]([\d.+-]+)\s*[Zz]\s*$",
        d.strip(),
    )
    if not m:
        return None
    x0, y0 = float(m.group(1)), float(m.group(2))
    p1 = parse_leg(m.group(3), m.group(4), (x0, y0))
    p2 = parse_leg(m.group(5), m.group(6), p1)
    curve_end = (float(m.group(8)), float(m.group(9)))
    if abs(curve_end[0] - x0) > 1e-6 or abs(curve_end[1] - y0) > 1e-6:
        return None  # the curve doesn't close back to the path's own start: not this shape
    if mode == "chamfer":
        target = (x0, y0)
    else:
        cand_a, cand_b = (x0, p2[1]), (p2[0], y0)
        target = cand_a if (round(cand_a[0], 3), round(cand_a[1], 3)) != (round(p1[0], 3), round(p1[1], 3)) else cand_b
    leg1 = f"{m.group(3)} {m.group(4)}"
    leg2 = f"{m.group(5)} {m.group(6)}"
    return f"M {x0:g},{y0:g} {leg1} {leg2} L {target[0]:g},{target[1]:g} Z"


def chamfer_file(svg_text, path_for_errors):
    """Apply transform_corner to each of the 4 corner groups' single path/rect `d`. Raises with a
    clear message (never silently leaves a corner untouched) if a corner doesn't match the
    expected shape."""
    out = svg_text
    seen = set()
    for corner in CORNERS:
        pat = re.compile(r'(<g\s+[^>]*id="%s"[^>]*>.*?)(d="([^"]+)")(.*?</g>)' % re.escape(corner), re.S)
        m = pat.search(out)
        if not m:
            raise SystemExit(f"{path_for_errors}: corner group {corner!r} not found")
        mode = "chamfer" if corner in CHAMFERED_CORNERS else "square"
        new_d = transform_corner(m.group(3), mode)
        if new_d is None:
            raise SystemExit(f"{path_for_errors}: corner {corner!r} path {m.group(3)!r} "
                             f"doesn't match the expected quarter-circle shape")
        out = out[:m.start()] + m.group(1) + f'd="{new_d}"' + m.group(4) + out[m.end():]
        seen.add(corner)
    if seen != set(CORNERS):
        raise SystemExit(f"{path_for_errors}: only transformed {sorted(seen)}, expected all 4 corners")
    return out


def retint_stylesheet(svg_text, t):
    """Update the literal <style id="current-color-scheme"> fallback hexes to this theme's real
    values. Plasma substitutes these classes at runtime from the active KDE colour scheme, so this
    is a defensive fallback (e.g. for a thumbnail rendered before the palette loads), not the main
    mechanism — the live look comes from MassEffectCitadel/Omega's DecorationFocus/Window colours."""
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

    def one(m):
        cls, rest = m.group(1), m.group(2)
        if cls not in subs:
            return m.group(0)
        val = subs[cls]
        rest = re.sub(r"color\s*:\s*#?[0-9a-fA-F]{3,6}", f"color:{val}", rest)
        rest = re.sub(r"stop-color\s*:\s*#?[0-9a-fA-F]{3,6}", f"stop-color:{val}", rest)
        return f".{cls} {{{rest}}}" if m.group(0).strip().startswith(".") else m.group(0)

    return re.sub(r"\.([A-Za-z-]+)\s*\{([^}]*)\}", one, svg_text)


def lower_opacity(svg_text, factor):
    """Scale every ColorScheme-Background fill's own `opacity:0.85` (Breeze's baseline) down by
    `factor`, leaving drop-shadow gradient stops (much smaller opacities, part of the same files)
    untouched — matched by value, not by element, since shadows and fill share no other marker."""
    def one(m):
        v = float(m.group(1))
        if abs(v - BREEZE_FILL_OPACITY) < 1e-6:
            v = round(BREEZE_FILL_OPACITY * factor, 4)
        return f"opacity:{v:g}"
    return re.sub(r"opacity:([\d.]+)", one, svg_text)


def process(rel, t, glass_factor):
    import gzip
    with gzip.open(BREEZE + rel, "rt", encoding="utf-8") as f:
        svg = f.read()
    if rel in CHAMFER_FILES:
        svg = chamfer_file(svg, rel)
        svg = lower_opacity(svg, glass_factor)
    elif rel in RETINT_ONLY_FILES and rel.endswith("translucentbackground.svgz"):
        svg = lower_opacity(svg, glass_factor)
    svg = retint_stylesheet(svg, t)
    return svg


def build(name, key, t, out_dir):
    dest = os.path.join(out_dir, name)
    if os.path.exists(dest):
        shutil.rmtree(dest)
    shutil.copytree(BREEZE, dest)
    # Files this script writes back out uncompressed (Plasma reads .svg or .svgz interchangeably;
    # keeping them uncompressed makes the fork's own diffs from Breeze readable on disk).
    touched = CHAMFER_FILES + RETINT_ONLY_FILES
    for rel in touched:
        svg = process(rel, t, glass_factor=0.55)
        gz_path = os.path.join(dest, rel)
        svg_path = gz_path[:-1]  # .svgz -> .svg
        os.remove(gz_path)
        with open(svg_path, "w", encoding="utf-8") as f:
            f.write(svg)
    meta_path = os.path.join(dest, "metadata.json")
    meta = open(meta_path, encoding="utf-8").read()
    meta = re.sub(r'"Id"\s*:\s*"default"', f'"Id": "{name}"', meta)
    meta = re.sub(r'"Name"\s*:\s*"Breeze"', f'"Name": "{t["title"]}"', meta)
    meta = re.sub(r'"Description"\s*:\s*"[^"]*"', f'"Description": "{t["title"]}: Breeze, chamfered and retinted to match the Kvantum theme"', meta)
    open(meta_path, "w", encoding="utf-8").write(meta)
    with open(os.path.join(dest, "NOTICE-MassEffect.md"), "w", encoding="utf-8") as f:
        f.write(
            f"# {name}\n\nFork of the **Breeze** Plasma Style (`default`), by the KDE Visual "
            "Design Group, licensed LGPL (see metadata.json's own licence field; Breeze's upstream "
            "licence text is not duplicated here since none shipped with the installed copy).\n\n"
            f"Changes, made by `theme/gen_plasma_style.py` in the mass-effect-hud project:\n"
            f"- `{'`, `'.join(f.replace('.svgz', '.svg') for f in CHAMFER_FILES)}`: the top-left and "
            "bottom-right corners are cut to a 45-degree chamfer (matching the Kvantum theme and the "
            "HUD panels); top-right and bottom-left are squared off (no round, no cut) instead of "
            "Breeze's rounded corners. The corner surgery only rewrites each corner group's own "
            "path; the layout hints Plasma reads for 9-slice margins and the blur-region mask "
            "(`hint-*`, `mask-*`) are byte-for-byte unchanged.\n"
            "- Those 3 files plus `widgets/translucentbackground.svg`: fill opacity lowered from "
            f"Breeze's {BREEZE_FILL_OPACITY} to {BREEZE_FILL_OPACITY * 0.55:.3g}, so more of the "
            "KWin blur behind them shows through.\n"
            "- All touched files: the `current-color-scheme` stylesheet's literal fallback colours "
            f"are updated to {t['title']}'s palette, as a fallback for the moment before Plasma "
            "substitutes the live colour scheme (`ColorScheme-*` classes) at runtime.\n"
            "- `widgets/frame.svg`, `widgets/button.svg`, `widgets/lineedit.svg`, "
            "`widgets/listitem.svg`: colours only, shapes untouched (they carry many more path "
            "variants for hover/focus/disabled states; reshaping them needs the same corner-by-"
            "corner check as above, not done here).\n\n"
            "Everything else in this package is an unmodified copy of Breeze.\n"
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
