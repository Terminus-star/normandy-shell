#!/usr/bin/env python3
"""Fork the installed YAMIS icon theme into gradient-based Citadel and Omega variants.

    gen_icons.py <out-dir>            write <out-dir>/YAMIS-Citadel, YAMIS-Omega, YAMIS-MassEffect-Apps
    gen_icons.py <out-dir> --install  also copy them into ~/.local/share/icons (nothing is activated)
    gen_icons.py <out-dir> --green-only   build only YAMIS-Citadel-Green (HUD green; see GREEN_PALETTES)
    gen_icons.py <out-dir> --dark-only    build only YAMIS-Citadel-Dark (black to blue; see DARK_PALETTES)
    gen_icons.py <out-dir> --hologram-only  build only YAMIS-Citadel-Hologram (Citadel + scanlines, bloom, ghost)
    (a normal run also builds YAMIS-Citadel-Green, -Dark and -Hologram after the others)

YAMIS (yet-another-monochrome-icon-set, by Dirn) is GPL-3.0, so this is read from the installed copy
at generation time and the result is never stored in this repo. The forks keep its LICENSE, Authors
and changelog and add a NOTICE describing the change.

icon-additions/ (in this repo) holds a few app icons YAMIS doesn't cover, redrawn by hand in its own
flat currentColor style (see build_additions_theme()'s own NOTICE text for exactly which ones and
how each was measured). build() walks it as a second source after SRC, so every generated variant
(Citadel, Omega) picks them up and gradient-colours them like everything else. They're also shipped
plain, as their own small YAMIS-MassEffect-Apps theme that Inherits=YAMIS instead of copying it, so
selecting it gives the stock YAMIS look plus these icons, still tracking the live colour scheme.

How the recolour works. YAMIS icons are one flat colour: every shape is filled/stroked with
`currentColor`, which KDE swaps for the scheme's text colour. Here every such fill and stroke is
replaced by ONE vertical gradient per icon (light at the top, palette colour at the bottom).

A plain per-shape gradient would be wrong: horizontal lines have a zero-height box and vanish, and
every small shape would get its own gradient. So the gradient is defined in the icon's root
coordinate space, and each shape gets a copy whose gradientTransform is the inverse of the shape's
own cumulative transform, which keeps it locked to the icon whatever groups it sits in. Shapes whose
space cannot be resolved (inside <defs>, patterns, markers, or with an unparseable transform) get a
solid mid-gradient colour instead, and are counted.

Icons that already carry their own colours (app logos) are left as they are.
"""
import copy
import math
import os
import re
import shutil
import sys

from lxml import etree

from gen_theme import THEMES, contrast, hexs, mix, rgb, surfaces

SRC = os.path.expanduser("~/.local/share/icons/YAMIS")
ADDITIONS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "icon-additions")
SVG = "http://www.w3.org/2000/svg"
q = lambda tag: f"{{{SVG}}}{tag}"
MARK = "NOTICE-MassEffect.md"
UNITS = {"": 1.0, "px": 1.0, "mm": 96 / 25.4, "cm": 96 / 2.54, "in": 96.0, "pt": 96 / 72, "pc": 16.0}
UNRESOLVABLE = {"defs", "pattern", "marker", "symbol", "mask", "clipPath"}

IDENT = (1.0, 0.0, 0.0, 1.0, 0.0, 0.0)


def mmul(A, B):
    a1, b1, c1, d1, e1, f1 = A
    a2, b2, c2, d2, e2, f2 = B
    return (a1 * a2 + c1 * b2, b1 * a2 + d1 * b2, a1 * c2 + c1 * d2, b1 * c2 + d1 * d2,
            a1 * e2 + c1 * f2 + e1, b1 * e2 + d1 * f2 + f1)


def minv(M):
    a, b, c, d, e, f = M
    det = a * d - b * c
    if abs(det) < 1e-12:
        return None
    return (d / det, -b / det, -c / det, a / det, (c * f - d * e) / det, (b * e - a * f) / det)


def parse_transform(text):
    """SVG transform list -> matrix, or None if anything in it is unsupported."""
    M = IDENT
    pos = 0
    text = text.strip()
    for m in re.finditer(r"\s*,?\s*([a-zA-Z]+)\s*\(([^)]*)\)", text):
        if m.start() != pos and text[pos:m.start()].strip(" ,"):
            return None
        pos = m.end()
        name = m.group(1)
        try:
            v = [float(x) for x in re.split(r"[\s,]+", m.group(2).strip()) if x]
        except ValueError:
            return None
        if name == "translate" and len(v) in (1, 2):
            N = (1, 0, 0, 1, v[0], v[1] if len(v) == 2 else 0.0)
        elif name == "scale" and len(v) in (1, 2):
            N = (v[0], 0, 0, v[1] if len(v) == 2 else v[0], 0, 0)
        elif name == "matrix" and len(v) == 6:
            N = tuple(v)
        elif name == "rotate" and len(v) in (1, 3):
            r = math.radians(v[0])
            R = (math.cos(r), math.sin(r), -math.sin(r), math.cos(r), 0, 0)
            N = R if len(v) == 1 else mmul(mmul((1, 0, 0, 1, v[1], v[2]), R), (1, 0, 0, 1, -v[1], -v[2]))
        elif name == "skewX" and len(v) == 1:
            N = (1, 0, math.tan(math.radians(v[0])), 1, 0, 0)
        elif name == "skewY" and len(v) == 1:
            N = (1, math.tan(math.radians(v[0])), 0, 1, 0, 0)
        else:
            return None
        M = mmul(M, N)
    if text[pos:].strip(" ,"):
        return None
    return M


def length(value):
    m = re.match(r"\s*([-+]?[0-9]*\.?[0-9]+(?:[eE][-+]?[0-9]+)?)\s*([a-z%]*)", value or "")
    if not m or m.group(2) not in UNITS:
        return None
    return float(m.group(1)) * UNITS[m.group(2)]


def root_box(root):
    """(x, y, w, h) of the root user space, or None when it cannot be worked out."""
    vb = root.get("viewBox")
    if vb:
        try:
            x, y, w, h = [float(n) for n in re.split(r"[\s,]+", vb.strip())]
            return (x, y, w, h) if w > 0 and h > 0 else None
        except ValueError:
            return None
    w, h = length(root.get("width")), length(root.get("height"))
    return (0.0, 0.0, w, h) if w and h else None


def ctm(el, root):
    """Cumulative transform from el's own user space up to the root's (None if unresolvable)."""
    M = IDENT
    node = el
    while node is not None and node is not root:
        if etree.QName(node).localname in UNRESOLVABLE:
            return None
        t = node.get("transform")
        if t:
            T = parse_transform(t)
            if T is None:
                return None
            M = mmul(T, M)
        node = node.getparent()
    return M


def family(el):
    node = el
    while node is not None:
        if "ColorScheme-Highlight" in (node.get("class") or ""):
            return "hi"
        node = node.getparent()
    return "text"


PAINT = re.compile(r"(fill|stroke)(\s*:\s*)currentColor")


def transform_icon(data, pal):
    """Returns (new_bytes or None if nothing to do, stats)."""
    root = etree.fromstring(data)
    box = root_box(root)
    targets = []
    for el in root.iter():
        if not isinstance(el.tag, str):
            continue
        st = el.get("style") or ""
        if "currentColor" in st and PAINT.search(st):
            targets.append(el)
        elif el.get("fill") == "currentColor" or el.get("stroke") == "currentColor":
            targets.append(el)
    stats = {"gradient": 0, "solid": 0}
    if not targets:
        return None, stats

    defs = root.find(q("defs"))
    if defs is None:
        defs = etree.Element(q("defs"))
        root.insert(0, defs)
    made = {}

    def gradient_for(fam, M):
        key = (fam, tuple(round(v, 6) for v in M))
        if key in made:
            return made[key]
        top, bottom = (pal["icon_top"], pal["icon_bottom"]) if fam == "text" else (pal["icon_hi_top"], pal["icon_hi_bottom"])
        gid = f"me-g{len(made)}"
        x, y, w, h = box
        g = etree.SubElement(defs, q("linearGradient"), {
            "id": gid, "gradientUnits": "userSpaceOnUse",
            "x1": f"{x:.4f}", "y1": f"{y:.4f}", "x2": f"{x:.4f}", "y2": f"{y + h:.4f}"})
        if M != IDENT:
            inv = minv(M)
            g.set("gradientTransform", "matrix(" + " ".join(f"{v:.6f}" for v in inv) + ")")
        etree.SubElement(g, q("stop"), {"offset": "0", "stop-color": top})
        etree.SubElement(g, q("stop"), {"offset": "1", "stop-color": bottom})
        made[key] = f"url(#{gid})"
        return made[key]

    # ---- optional hologram / CRT effects (a palette's "hologram" settings; none for the other packs) ----
    # Qt's SVG renderer has no blur or filter support, so each effect is a plain copy of the shape:
    #   glow   under the icon: the shape again, widened by a stroke, in the pale colour at low opacity (a bloom)
    #   ghost  under the icon: the shape again, nudged sideways, in the blue at low opacity (misregistration)
    #   scan   over the icon:  the shape again, filled with a REPEATING gradient of soft dark stripes
    #          (spreadMethod="repeat"), which a copy clips to the shape's own outline: the scanlines
    fx = pal.get("hologram")
    target_set = set(targets)

    def scan_for(M):
        key = ("scan", tuple(round(v, 6) for v in M))
        if key in made:
            return made[key]
        x, y, w, h = box
        gid = f"me-s{len(made)}"
        g = etree.SubElement(defs, q("linearGradient"), {
            "id": gid, "gradientUnits": "userSpaceOnUse", "spreadMethod": "repeat",
            "x1": f"{x:.4f}", "y1": f"{y:.4f}", "x2": f"{x:.4f}", "y2": f"{y + h / fx['scan_lines']:.4f}"})
        if M != IDENT:
            g.set("gradientTransform", "matrix(" + " ".join(f"{v:.6f}" for v in minv(M)) + ")")
        for off, alpha in (("0", 0.0), ("0.5", fx["scan_alpha"]), ("1", 0.0)):
            etree.SubElement(g, q("stop"), {"offset": off, "stop-color": pal["bg"], "stop-opacity": f"{alpha:.3f}"})
        made[key] = f"url(#{gid})"
        return made[key]

    def restyle(node, decls):
        """Appends CSS declarations to node's style (they win over its presentation attributes)."""
        old = (node.get("style") or "").rstrip("; ")
        node.set("style", (old + ";" if old else "") + ";".join(decls))

    def clone(el, values):
        """A copy of el for an effect. `values` is the paint each of fill/stroke gets. Shapes INSIDE a copied
        group still carry their own currentColor paint, so those are replaced too (the copy of a group must
        not draw in the colour scheme's colour)."""
        c = copy.deepcopy(el)
        default = next(iter(values.values()))
        for n in c.iter():
            if not isinstance(n.tag, str):
                continue
            n.attrib.pop("id", None)  # ids must stay unique in the document
            for attr, v in values.items():
                if n.get(attr) == "currentColor":
                    n.set(attr, v)
            st = n.get("style")
            if st and "currentColor" in st:
                n.set("style", re.sub(r"(fill|stroke)(\s*:\s*)currentColor",
                                      lambda m: f"{m.group(1)}{m.group(2)}{values.get(m.group(1), default)}", st))
        return c

    def add_effects(el, fam, M, paints):
        x, y, w, h = box
        u = h / 22.0  # the amounts are written for a 22-unit icon and scale with the icon
        hi = fam == "hi"
        glow_c = pal["icon_hi_top" if hi else "icon_top"]
        ghost_c = pal["icon_hi_bottom" if hi else "icon_bottom"]
        sw = 0.0
        if "stroke" in paints:
            m = re.search(r"stroke-width\s*[:=]\s*\"?([0-9.]+)", (el.get("style") or "") + " " + (el.get("stroke-width") or "stroke-width=1"))
            sw = float(m.group(1)) if m else 1.0
        glow = clone(el, {p: glow_c for p in paints})
        d = [f"{p}:{glow_c}" for p in paints] + [f"{p}-opacity:{fx['glow_alpha']}" for p in paints] + ["stroke-linejoin:round"]
        if "stroke" in paints:
            d.append(f"stroke-width:{sw + 2 * fx['glow_px'] * u:.3f}")
        else:
            d += [f"stroke:{glow_c}", f"stroke-opacity:{fx['glow_alpha']}", f"stroke-width:{2 * fx['glow_px'] * u:.3f}"]
        restyle(glow, d)
        ghost = clone(el, {p: ghost_c for p in paints})
        restyle(ghost, [f"{p}:{ghost_c}" for p in paints] + [f"{p}-opacity:{fx['ghost_alpha']}" for p in paints])
        old_t = ghost.get("transform")
        ghost.set("transform", f"translate({fx['ghost_px'] * u:.3f} 0)" + (f" {old_t}" if old_t else ""))
        scan = clone(el, {p: scan_for(M) for p in paints})
        restyle(scan, [f"{p}:{scan_for(M)}" for p in paints])
        parent = el.getparent()
        i = parent.index(el)
        parent.insert(i, glow)
        parent.insert(i + 1, ghost)
        parent.insert(i + 3, scan)  # el itself moved to i + 2

    for el in targets:
        fam = family(el)
        paints = set()
        for part in re.finditer(r"(fill|stroke)\s*:\s*currentColor", el.get("style") or ""):
            paints.add(part.group(1))
        for attr in ("fill", "stroke"):
            if el.get(attr) == "currentColor":
                paints.add(attr)
        paint = None
        if box is not None:
            M = ctm(el, root)
            if M is not None and minv(M) is not None:
                paint = gradient_for(fam, M)
                stats["gradient"] += 1
        if paint is None:
            top, bottom = (pal["icon_top"], pal["icon_bottom"]) if fam == "text" else (pal["icon_hi_top"], pal["icon_hi_bottom"])
            paint = hexs(mix(rgb(top), rgb(bottom), 0.4))
            stats["solid"] += 1
        st = el.get("style")
        if st and PAINT.search(st):
            el.set("style", PAINT.sub(lambda m: f"{m.group(1)}{m.group(2)}{paint}", st))
        for attr in ("fill", "stroke"):
            if el.get(attr) == "currentColor":
                el.set(attr, paint)
        # (effects go on the OUTERMOST target of a nest only: its copies already contain the shapes inside it)
        if fx and paints and paint.startswith("url(") and el.getparent() is not None \
                and not any(a in target_set for a in el.iterancestors()):
            add_effects(el, fam, M, paints)

    # Keep the embedded colour-scheme stylesheet in step with the variant, for anything left on currentColor.
    for style in root.iter(q("style")):
        if style.get("id") == "current-color-scheme" and style.text:
            style.text = style.text.replace("#d8dee9", pal["icon_top"]).replace("#3b4252", pal["icon_hi_bottom"])
    return etree.tostring(root, xml_declaration=True, encoding="utf-8"), stats


def check_icon_contrast(pal):
    """Non-text contrast (3:1) of each gradient end against the surfaces the icons sit on."""
    s = surfaces(pal)
    grounds = {"window top": pal["win_top"], "window bottom": pal["win_bottom"], "panel": pal["panel"],
               "view": pal["view"], "button (normal, top)": s["button"]["normal"]["top"],
               "button (normal, bottom)": s["button"]["normal"]["bottom"], "hovered button (top)": s["button"]["focused"]["top"]}
    rows = []
    for end in ("icon_top", "icon_bottom", "icon_hi_top", "icon_hi_bottom"):
        for gname, g in grounds.items():
            rows.append((f"{end} on {gname}", contrast(rgb(pal[end]), rgb(g)), 3.0))
    return rows


# ---- Green variant ---------------------------------------------------------------------------------
# FLAT HUD green: every icon part, accent parts included, is COLOR_BAR from src/main.rs
# (Rgb(82, 226, 128) = #52E280, the green the HUD bars, icons and values are drawn in). The generator still
# writes a gradient per shape (the Citadel/Omega code path), but with the same colour at both ends it renders
# as one flat colour. Everything else (surfaces used for the contrast checks) is Citadel's.
HUD_GREEN = "#52E280"
GREEN_PALETTES = {
    "me1-green": {**THEMES["me1"], "name": "Citadel-Green", "title": "Mass Effect Citadel (HUD green, flat)",
                  "icon_top": HUD_GREEN, "icon_bottom": HUD_GREEN,
                  "icon_hi_top": HUD_GREEN, "icon_hi_bottom": HUD_GREEN},
}

# ---- Dark variant ----------------------------------------------------------------------------------
# Citadel's gradient, mirrored: where Citadel has a soft pale cyan on top (#CCFFFF, lightness 0.90, 0.30 above
# its blue #4DB3E6 at 0.60), this has a soft navy 0.30 BELOW the blue (lightness 0.30) in the hue and
# saturation of the theme's navy surfaces (panel2 #0F2540): #1D487C. Accent parts do the same around the
# orange (Citadel: #FFC48F, lightness 0.78, over #FF9241 at 0.63): a deeper orange 0.15 below it, #F06600.
# That mirrored pair (#1D487C to #4DB3E6, accent #F06600 to #FF9241) was too dim overall, so the WHOLE
# gradient is then brightened: both ends of each pair move up by the same lightness (hue and saturation
# unchanged) until the pair's average lightness equals the original Citadel pair's: text +0.30
# (#1D487C to #5A93D8, #4DB3E6 to #D3ECF9), accent +0.155 (#F06600 to #FF9140, #FF9241 to #FFBF90). The
# fade keeps its size and direction, it just sits at the original's brightness; the contrast checks pass.
# Then the blue tint is raised at the SAME lightness: the text pair's saturation goes up (top 0.62 to 0.85,
# bottom 0.75 to 1.00, the most colour a pale end can hold) and the hue moves toward blue (213 to 215 on
# top, 200 to 205 at the bottom): #5A93D8 becomes #428BF0 and #D3ECF9 becomes #CCEAFF. Finally the hue is
# pulled back toward the original's cyan at the same lightness and saturation (top 203, bottom 185; the
# original's pale end is 180 and its blue 200): #42ADF0 and #CCFBFF. The accent pair is unchanged. The
# numbers come from scratch/icon-green/navy_probe.py.
DARK_PALETTES = {
    "me1-dark": {**THEMES["me1"], "name": "Citadel-Dark", "title": "Mass Effect Citadel (navy-mirrored, brightened, cyan-ward)",
                 "icon_top": "#42ADF0", "icon_bottom": "#CCFBFF",
                 "icon_hi_top": "#FF9140", "icon_hi_bottom": "#FFBF90"},
}

# ---- Hologram / CRT variant ------------------------------------------------------------------------
# Exactly Citadel's colours (pale cyan #CCFFFF to blue #4DB3E6, orange accents) plus the effects described in
# transform_icon(): scanlines (soft dark stripes, scan_lines of them per icon height, scan_alpha darkest),
# a bloom under the shape (glow_px wide at glow_alpha) and a ghost copy nudged sideways (ghost_px at
# ghost_alpha). The widths are in units of a 22-unit icon and scale with the icon. No animation (flicker):
# KDE draws icons as still pictures.
HOLOGRAM_PALETTES = {
    "me1-hologram": {**THEMES["me1"], "name": "Citadel-Hologram", "title": "Mass Effect Citadel (hologram / CRT)",
                     "hologram": {"scan_lines": 11, "scan_alpha": 0.30, "glow_px": 0.9, "glow_alpha": 0.16,
                                  "ghost_px": 0.5, "ghost_alpha": 0.28}},
}

# The Systems Alliance start-menu logo is NOT recoloured in the green pack: the flat icon-additions file is
# skipped and replaced by an SVG that embeds the game's own rendered emblem (third-party art: PRIVATE use
# only, never publish it; see scratch/icon-green/NOTES.md). The PNG lives outside the tracked tree.
ALLIANCE_NAME = "systems-alliance.svg"
ALLIANCE_PNG = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "scratch", "icon-green",
                            "alliance3d", "systems-alliance-3d.png")


def alliance_3d_svg(png_path):
    """64x64 scalable icon around the PNG: 56 units tall (4 margin), width from the PNG's aspect ratio."""
    import base64
    import struct
    raw = open(png_path, "rb").read()
    w, h = struct.unpack(">II", raw[16:24])
    ih = 56.0
    iw = ih * w / h
    b64 = base64.b64encode(raw).decode("ascii")
    return ('<?xml version="1.0" encoding="UTF-8"?>\n'
            '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" '
            'width="64" height="64" viewBox="0 0 64 64">\n'
            f'<image x="{(64 - iw) / 2:.3f}" y="4" width="{iw:.3f}" height="{ih:.3f}" '
            f'preserveAspectRatio="xMidYMid meet" xlink:href="data:image/png;base64,{b64}"/>\n</svg>\n')


def build(name, pal, out_dir, alliance_png=None):
    dest = os.path.join(out_dir, name)
    if os.path.exists(dest):
        shutil.rmtree(dest)
    totals = {"svg": 0, "converted": 0, "untouched": 0, "gradient shapes": 0, "solid fallback shapes": 0,
              "symlinks": 0, "other files": 0}
    for dp, dn, fn in os.walk(SRC):
        rel = os.path.relpath(dp, SRC)
        out = os.path.normpath(os.path.join(dest, rel))
        os.makedirs(out, exist_ok=True)
        for d in dn:
            p = os.path.join(dp, d)
            if os.path.islink(p):
                os.symlink(os.readlink(p), os.path.join(out, d))
                totals["symlinks"] += 1
        for f in fn:
            src, dst = os.path.join(dp, f), os.path.join(out, f)
            if os.path.islink(src):
                os.symlink(os.readlink(src), dst)
                totals["symlinks"] += 1
            elif f.endswith(".svg"):
                totals["svg"] += 1
                new, st = transform_icon(open(src, "rb").read(), pal)
                if new is None:
                    shutil.copyfile(src, dst)
                    totals["untouched"] += 1
                else:
                    open(dst, "wb").write(new)
                    totals["converted"] += 1
                    totals["gradient shapes"] += st["gradient"]
                    totals["solid fallback shapes"] += st["solid"]
            elif f == "index.theme":
                text = open(src, encoding="utf-8").read()
                text = re.sub(r"^Name=.*$", f"Name={name.replace('-', ' ')}", text, count=1, flags=re.M)
                text = re.sub(r"^Comment=.*$", f"Comment=Gradient fork of YAMIS by dirn, {pal['title']} palette", text, count=1, flags=re.M)
                text = re.sub(r"^FollowsColorScheme=.*$", "FollowsColorScheme=false", text, flags=re.M)
                open(dst, "w", encoding="utf-8").write(text)
            else:
                shutil.copyfile(src, dst)
                totals["other files"] += 1
    totals["additions"] = 0
    for dp, dn, fn in os.walk(ADDITIONS):
        rel = os.path.relpath(dp, ADDITIONS)
        out = os.path.normpath(os.path.join(dest, rel))
        os.makedirs(out, exist_ok=True)
        for f in fn:
            if not f.endswith(".svg"):
                continue
            src, dst = os.path.join(dp, f), os.path.join(out, f)
            if alliance_png and f == ALLIANCE_NAME:
                # exception: the original 3D emblem instead of the green flat gradient
                open(dst, "w", encoding="utf-8").write(alliance_3d_svg(alliance_png))
                totals["3d exception"] = totals.get("3d exception", 0) + 1
                continue
            totals["svg"] += 1
            totals["additions"] += 1
            new, st = transform_icon(open(src, "rb").read(), pal)
            if new is None:
                raise SystemExit(f"{src}: not recognized as a currentColor icon (transform_icon "
                                  "returned None) - this overlay file must use currentColor, not "
                                  "explicit colours, or it will be skipped by every themed variant")
            open(dst, "wb").write(new)
            totals["converted"] += 1
            totals["gradient shapes"] += st["gradient"]
            totals["solid fallback shapes"] += st["solid"]
    with open(os.path.join(dest, MARK), "w", encoding="utf-8") as fh:
        fh.write(f"# {name}\n\nModified fork of **YAMIS** (yet-another-monochrome-icon-set) by Dirn, "
                 "https://bitbucket.org/dirn-typo/yet-another-monochrome-icon-set, licensed GPL-3.0 "
                 "(see LICENSE, Authors and changelog, kept unchanged).\n\n"
                 f"Change: every `currentColor` fill and stroke is replaced by a vertical gradient in the "
                 f"{pal['title']} palette ({pal['icon_top']} to {pal['icon_bottom']}; accent parts "
                 f"{pal['icon_hi_top']} to {pal['icon_hi_bottom']}), generated by `theme/gen_icons.py` in the "
                 "mass-effect-hud project. Icons that carry their own colours are unchanged. "
                 "This variant is designed for dark surfaces.\n")
        if totals.get("3d exception"):
            fh.write("\nException: `apps/scalable/systems-alliance.svg` is not recoloured; it embeds a PNG of "
                     "the Systems Alliance emblem rendered by Mass Effect 2 (BioWare/EA art, private use only, "
                     "do not redistribute).\n")
    return dest, totals


ADDITIONS_NAME = "YAMIS-MassEffect-Apps"


def build_additions_theme(out_dir):
    """A small theme that Inherits=YAMIS and adds nothing but the icon-additions/ overlay, left as
    plain currentColor (no gradient) so it tracks the active KDE colour scheme exactly like the rest
    of YAMIS does. This is the "same dynamic colour as other YAMIS icons" deliverable: select it in
    System Settings and every app YAMIS already covers looks unchanged, plus these few extra apps."""
    dest = os.path.join(out_dir, ADDITIONS_NAME)
    if os.path.exists(dest):
        shutil.rmtree(dest)
    n = 0
    for dp, dn, fn in os.walk(ADDITIONS):
        rel = os.path.relpath(dp, ADDITIONS)
        out = os.path.normpath(os.path.join(dest, rel))
        os.makedirs(out, exist_ok=True)
        for f in fn:
            if f.endswith(".svg"):
                shutil.copyfile(os.path.join(dp, f), os.path.join(out, f))
                n += 1
    with open(os.path.join(dest, "index.theme"), "w", encoding="utf-8") as fh:
        fh.write(
            "[Icon Theme]\n"
            "Name=YAMIS Mass Effect Apps\n"
            "Inherits=YAMIS\n"
            "Comment=YAMIS plus a few extra app icons (see NOTICE-MassEffect.md), unchanged colour\n\n"
            "FollowsColorScheme=true\n"
            "KDE-Extensions=.svg\n\n"
            "Directories=apps/scalable,status/scalable\n\n"
            "[apps/scalable]\n"
            "Size=128\n"
            "Context=Applications\n"
            "Type=Scalable\n"
            "MinSize=25\n"
            "MaxSize=512\n\n"
            "[status/scalable]\n"
            "Size=64\n"
            "Context=Status\n"
            "Type=Scalable\n"
            "MinSize=8\n"
            "MaxSize=512\n"
        )
    with open(os.path.join(dest, MARK), "w", encoding="utf-8") as fh:
        fh.write(
            f"# {ADDITIONS_NAME}\n\n"
            "Not a fork: an icon theme that `Inherits=YAMIS` (see index.theme) and adds nothing but "
            "the app icons listed below, generated by `theme/gen_icons.py` in the mass-effect-hud "
            "project. Everything else is drawn straight from the installed YAMIS "
            "(yet-another-monochrome-icon-set by Dirn, GPL-3.0), unmodified, via icon-theme "
            "inheritance - this package carries no copy of it.\n\n"
            "Added, redrawn in YAMIS's own flat `currentColor` style so they track the active KDE "
            "colour scheme exactly like every other YAMIS icon:\n"
            "- `matlab.svg` - MATLAB's flame mark, from the Papirus icon theme's `matlab.svg`, with "
            "its orange background tile removed and the mark itself scaled to fill the canvas.\n"
            "- `euro-office-lite.svg` - Euro Office Lite's \"EO\" mark, measured directly from "
            "hicolor's `euro-office-lite.png` (exact vertex/circle coordinates, not auto-traced), "
            "background tile removed, mark scaled to fill the canvas.\n"
            "- `zero-trust-orange.svg` - Cloudflare One Client's cloud mark. Upstream YAMIS gained its "
            "own version of this icon after the copy this project forked from was installed, so this "
            "is that upstream file verbatim (already flat `ColorScheme-Text`, already full-bleed), "
            "not a redraw of this project's own.\n"
            "- `opensnitch-ui.svg` (apps/scalable) and `opensnitch-tray.svg` (status/scalable) - "
            "OpenSnitch's cloud-with-arrows mark, both copies of the Papirus icon theme's own "
            "`16x16/panel/opensnitch-tray.svg` (already flat `currentColor`, arrows already cut as "
            "negative space via its own path geometry), width/height changed from 16 to 64. The "
            "installed opensnitch-ui (PyQt) build on this machine loads its tray glyph as a raw "
            "QPixmap from its own bundled `res/icon-*.svg`/`.png` files by direct path, never through "
            "`QIcon.fromTheme()`, so no icon-theme filename actually reaches the live tray for this "
            "app - confirmed by reading `service.py`'s `_setup_icons()`/`_setup_tray()`. `opensnitch-ui` "
            "still resolves normally for the window/taskbar icon via its `.desktop`'s `Icon=` key.\n"
            "- `com.ranfdev.DistroShelf-symbolic.svg` - DistroShelf's own symbolic mark, from "
            "`hicolor/symbolic/apps/com.ranfdev.DistroShelf-symbolic.svg` shipped by its Flatpak "
            "(`com.ranfdev.DistroShelf`), fill swapped from a literal `#2e3436` to `currentColor`, "
            "geometry otherwise untouched. This is the exact `Icon=` name in this user's active "
            "`~/.local/share/applications/com.ranfdev.DistroShelf.desktop` override (the Flatpak's own "
            "exported one uses `Icon=com.ranfdev.DistroShelf`, the non-symbolic mark, instead).\n"
            "- `claude-desktop.svg` (apps/scalable) and `claude-tray.svg` (status/scalable) - Claude "
            "Desktop's 12-point asterisk mark. No vector source exists anywhere in the installed "
            "package (checked Papirus and every bundled SVG under `ion-dist/`), so this was measured "
            "from the raster asset's own alpha channel: `resources/icon.png` (512x512) thresholded to "
            "isolate the cream mark from the orange background, traced with Moore-neighbour boundary "
            "tracing (8-connectivity, single simple-connected blob, no interior holes), then simplified "
            "with Douglas-Peucker (epsilon 2.5px in the 512px source) to 75 vertices - not eyeballed. "
            "`resources/TrayIconLinux(-Dark).png` (64x64) was checked separately and is the same mark "
            "at the same aspect ratio (bbox exactly square in both), so one traced path serves both "
            "files. Like OpenSnitch, Claude Desktop's own Electron code (found in `app.asar`) picks its "
            "tray file by literal bundled filename (`TrayIconLinux(-Dark).png`, resolved by GTK/dark-"
            "theme detection, not by any XDG icon name) and loads it by direct path, so `claude-tray.svg` "
            "cannot intercept the live tray either; `claude-desktop.svg` under `apps/scalable` does "
            "correctly override the window/taskbar icon, since `Icon=claude-desktop` in the `.desktop` "
            "entry is a real hicolor-style theme lookup.\n"
            "- `cloudflare-warp-connected.svg` / `cloudflare-warp-disconnected.svg` (status/scalable) - "
            "the real Cloudflare WARP tray cloud mark (distinct from `zero-trust-orange.svg`, which is "
            "the *app* icon referenced by `Icon=zero-trust-orange` in both "
            "`com.cloudflare.WarpTaskbar.desktop` and `com.cloudflare.warp.desktop`). Found via the "
            "running `warp-taskbar` process's own StatusNotifierItem D-Bus properties "
            "(`busctl --user get-property com.cloudflare.WarpTaskbar "
            "/org/ayatana/NotificationItem/<id> org.kde.StatusNotifierItem IconName`), which returned "
            "the literal absolute path `/usr/lib/warp/data/flutter_assets/assets/tray_icons/pngs/"
            "disconnected.png` - not a theme name at all, confirming this Flutter app sets its tray "
            "icon by direct file path the same way OpenSnitch and Claude Desktop do, so neither of "
            "these files can intercept the live tray. The geometry itself is real vector data, not "
            "raster-traced: `cloudflare-warp-bin` ships true vector PDFs of each tray state alongside "
            "the PNGs/ICOs at `.../tray_icons/pdfs/{connected,disconnected,attention,"
            "attention_disconnected}.pdf`; `pdftocairo -svg` on `connected.pdf` and `disconnected.pdf` "
            "recovers their exact Bezier path data, copied verbatim here and placed with a "
            "`translate()/scale()` sized to match this repo's own `zero-trust-orange.svg` margin "
            "convention for a wide, full-bleed cloud silhouette (~3% left/right, vertically centred). "
            "`attention.pdf`/`attention_disconnected.pdf` (the same cloud plus a red exclamation badge) "
            "exist too but weren't converted - a faithful version would need the badge on "
            "`class=\"ColorScheme-Highlight\"` so it takes the accent gradient separately from the "
            "cloud body, which wasn't done here.\n"
            "- `systems-alliance.svg` - the Mass Effect Systems Alliance arch-and-stars insignia. "
            "The only source found was a clipart-site PNG with a fake transparency checkerboard baked "
            "into the pixels (confirmed: every pixel's alpha channel was 255, fully opaque, the "
            "checkerboard was literally painted in) - real transparency was reconstructed from it by "
            "luminance threshold (dark pixels kept as the solid mark, everything else made genuinely "
            "transparent), then vector-traced with `potrace` (clean straight-edge polygons, no curve "
            "fitting needed) and repositioned into this file's own 64x64 canvas via a single transform "
            "on potrace's own unedited path data, to avoid hand-transcribing the coordinates.\n"
            "- `solidworks-2022.svg` - SOLIDWORKS 2022's own application icon (the red cube with "
            "\"SW\" and a \"2022\" badge), named after `Icon=solidworks-2022` in "
            "`~/.local/share/applications/solidworks-2022.desktop`. It is icon group 11, the first "
            "icon resource of `SLDWORKS.exe`, read from the exe itself (the app runs under Wine and "
            "ships no icon file); the 256 px frame is pixel-identical (0 differing pixels) whether "
            "extracted with a hand-written PE resource reader or with icoutils' `wrestool`, and to "
            "the `hicolor/256x256/apps/solidworks-2022.png` the launcher export installed. Redrawn, "
            "not copied: red = `currentColor` and white = transparent (the \"SW\" letters are real "
            "holes). It is ONE shape at full strength, so the generated gradient runs unbroken across "
            "the whole icon; the cube's three faces are told apart by a transparent \"Y\" cut along its "
            "three inner edges (two arms up to the top face's side corners, one stem down), not by "
            "colour tones. The \"2022\" from the original badge is filled with `currentColor`, kept "
            "smaller than the cube (55% of its width, `YEAR_SHARE` in the script) and right-aligned "
            "with it at the bottom, hanging off its lower-right corner like the original badge, with a "
            "transparent border around it cut out of the cube behind (the cube is scaled down only if "
            "the \"S\" and \"W\" would come within one icon unit of that border; here it is ~0.92 of the "
            "full content size). The part of the right face the "
            "old badge covered is recovered by mirroring the left half. Built by "
            "`scratch/solidworks-icon/make_icon.py` from the 4x-upscaled frame as black/white masks "
            "(thresholds on its channels, morphological opening to drop anti-aliasing specks, round "
            "dilation for the Y and the border), traced once with `potrace` and placed in this file's "
            "64x64 canvas with the transform baked into the coordinates, 8% margin like the other "
            "additions. The \"2022\" is part of the shape, so it is out of date for another SolidWorks "
            "version.\n"
            "- `angrysearch.svg` - ANGRYsearch's icon (`Icon=angrysearch` in "
            "`/usr/share/applications/angrysearch.desktop`), inverted on purpose: the app's own svg "
            "(`/usr/share/angrysearch/angrysearch.svg`) is a black plate with four soft red glowing "
            "dots in its lower left, and here the PLATE is the `currentColor` mark while the four "
            "dots are transparent rounded-square holes cut through it (one path, even-odd fill). Redrawn "
            "rather than traced: dot size and positions measured on that svg rendered at 700 px (dots "
            "~118 px wide, centres at x = 147 and 369, y = 335 and 552), the plate scaled to fill the "
            "canvas with the 8% margin, given a soft corner radius (the original plate is sharp) to go "
            "with the rounded dots (radius 0.27 of their side).\n"
            "- `com.github.persepolisdm.persepolis.svg` - Persepolis Download Manager's cuneiform "
            "mark (`Icon=com.github.persepolisdm.persepolis`). The five wedge paths are upstream's own, "
            "copied from `hicolor/scalable/apps/com.github.persepolisdm.persepolis.svg` (white on a red "
            "circle there); the circle, its shadow and rim are dropped, the group's `scale(2)` is baked "
            "into the numbers (a path's first `m` is absolute, which matters when transforming), and the "
            "mark is refitted to the canvas. Stock YAMIS only has the tray glyph `persepolis-tray`.\n"
            "- `ghidra.svg` - Ghidra's dragon (`Icon=ghidra`), traced with `potrace` from "
            "`hicolor/256x256/apps/ghidra.png` (a raster; the app ships no vector). The white tile and "
            "the dark ring are dropped by colour (the dragon is red/orange/brown, those are neutral); the "
            "red and brown body is full strength, the orange stripe and the binary digits are "
            "`fill-opacity` 0.55 under it. The mask is blurred slightly before tracing so the upscaled "
            "raster's staircase edges don't cost a node each.\n"
            "- `ideamaker.svg` - ideaMaker's red hexagon with the \"i\" "
            "(`~/.local/share/applications/ideamaker.desktop`), traced from the 128 px png "
            "`~/AppImages/.icons/ideamaker`. The light \"i\" is a real transparent hole, the dark inner "
            "panel is `fill-opacity` 0.6 and the brighter rim 1.0. NOTE: that launcher sets `Icon=` to "
            "that ABSOLUTE FILE PATH, not a theme name, so no icon theme can supply this icon until the "
            "launcher says `Icon=ideamaker`.\n"
            "- `ltspice.svg` - LTspice's \"LT\" mark with its triangle outline (`Icon=ltspice`), traced from "
            "`/usr/share/pixmaps/ltspice.png` (256 px, transparent background). The maroon mark and the "
            "black outline become one `currentColor` shape.\n"
            "- `com.github.mtkennerly.ludusavi.svg` - Ludusavi's own mark (a square frame with four "
            "dots, an L-shaped bracket and two dots; `Icon=com.github.mtkennerly.ludusavi` in the "
            "Flatpak's launcher). Its upstream icon "
            "(`.../export/share/icons/hicolor/scalable/apps/com.github.mtkennerly.ludusavi.svg`, "
            "drawn in Krita) is already one flat colour, `#ff6daf`, so nothing is traced or redrawn: "
            "the shapes are kept exactly as drawn, with their own transforms and strokes, the pink "
            "swapped for `currentColor` (as attributes, which this script converts like any other), the "
            "`id`s dropped (two shapes shared one), and only the viewBox changed - moved and sized so "
            "the mark, measured from a render, is centred with the 8% margin (it sat off-centre in "
            "upstream's square). Neither stock YAMIS nor Papirus has an icon for it.\n"
            "- `appimagekit-teams-for-linux.svg` - Teams for Linux (a tile with a \"T\" and two people), "
            "built from a flat orange-pink 256 px logo the user supplied as the base (it replaced an "
            "earlier pink variant from another image). Named after `Icon=appimagekit-teams-for-linux` "
            "in `~/.local/share/applications/com.github.IsmaelMartinez.teams_for_linux.desktop`; stock "
            "YAMIS has flat Teams icons only under `teams-for-linux` and "
            "`com.github.IsmaelMartinez.teams_for_linux`, not under the key this launcher uses. "
            "The base has REAL transparency (the \"T\" and the gaps between the shapes are empty in "
            "its alpha channel; the lattice seen in an image viewer is only a ~1% alpha watermark, "
            "far below the 50% threshold), so the alpha channel is the mask. Monotone, like the rest "
            "of YAMIS: ONE shape at full-strength `currentColor`, so the Citadel/Omega gradient runs "
            "across the whole logo. No tones, no extra thickening: the base's own gaps and \"T\" are "
            "already as wide as the earlier version after it was eroded by 12 px. Traced with "
            "`potrace` (mask blurred slightly first) like the other raster-sourced icons, fitted to "
            "the 8% margin. The source is 256 px, so edges are slightly soft.\n"
            "- `com.jaoushingan.WaydroidHelper.svg` - Waydroid Helper's robot head "
            "(`Icon=com.jaoushingan.WaydroidHelper`; stock YAMIS has only a different, generic "
            "`waydroid.svg`). Taken from a 1024 px render of the app's own (261 KB) svg: a purple dome "
            "with antennae over a dark lower half with a white \"H\". Monotone, white = transparent: ONE "
            "shape, the \"H\" a hole, and the dome and the lower half separated by a thin transparent "
            "line (each part is eroded 8 px of the 1024 px canvas, 0.5 icon unit, so they end 1 unit "
            "apart; the same erosion thickens the \"H\"), because with no tone left that line is all "
            "that tells them apart. The fit is enlarged by that much first so the size is unchanged.\n"
            "- `hplip.svg` - HP Device Manager (`hplip.desktop`) as the HP logo: a plain disc with the "
            "slanted \"hp\" letters transparent (white = transparent; the chrome shading and sphere "
            "gloss are dropped), traced from `/usr/share/hplip/data/images/256x256/hp_logo.png`. NOTE: that "
            "launcher sets `Icon=` to the ABSOLUTE PATH `/usr/share/hplip/data/images/128x128/hp_logo.png`, "
            "which no icon theme can intercept; the icon only shows once the launcher says `Icon=hplip`.\n"
            "- `nextcloud_desktop.svg` - Nextcloud's logo as a disc with its three white rings "
            "transparent, traced from the 512 px png `~/AppImages/.icons/nextcloud_desktop`. Stock YAMIS "
            "already has `nextcloud.svg` (the three rings alone), so this is the app's own disc version "
            "under the AppImage icon's name. NOTE: `nextcloud_desktop.desktop` sets `Icon=` to that "
            "ABSOLUTE PATH, so it only shows once the launcher says `Icon=nextcloud_desktop` (or "
            "`Icon=nextcloud`, YAMIS's own).\n"
            "- `solaar.svg` - Solaar (`Icon=solaar`; stock YAMIS has only its tray glyphs). Reused as "
            "drawn from `hicolor/scalable/apps/solaar.svg`: upstream's rounded frame and six-spoke star "
            "are ONE path, filled the same teal and told apart only by a dark outline. With an even-odd "
            "fill the frame is the filled `currentColor` shape and the star is a transparent hole, and "
            "upstream's separate centre circle stays as a solid disc inside the hole (so the core is "
            "ringed by a gap, like a sun); the dark outlines are dropped. Only the viewBox changes, "
            "centred with the 8% margin; no coordinate is rewritten.\n"
        )
    return dest, n


def main():
    if not os.path.isdir(SRC):
        raise SystemExit(f"{SRC} not found: install YAMIS first")
    out = sys.argv[1]
    failed = False
    installs = []
    green_only = "--green-only" in sys.argv  # build just the green pack, leave the other outputs untouched
    alliance = os.path.normpath(ALLIANCE_PNG)
    if not os.path.isfile(alliance):
        print(f"note: {alliance} missing, the green pack gets the flat gradient Systems Alliance icon")
        alliance = None
    dark_only = "--dark-only" in sys.argv    # build just the dark pack
    holo_only = "--hologram-only" in sys.argv    # build just the hologram / CRT pack
    only = green_only or dark_only or holo_only
    packs = {k: (p, None) for k, p in THEMES.items()} if not only else {}
    if not only or green_only:
        packs.update({k: (p, alliance) for k, p in GREEN_PALETTES.items()})
    if not only or dark_only:
        packs.update({k: (p, None) for k, p in DARK_PALETTES.items()})
    if not only or holo_only:
        packs.update({k: (p, None) for k, p in HOLOGRAM_PALETTES.items()})
    for key, (pal, alli) in packs.items():
        name = f"YAMIS-{pal['name']}"
        dest, totals = build(name, pal, out, alli)
        print(f"{name}: " + ", ".join(f"{v} {k}" for k, v in totals.items()))
        for label, ratio, need in check_icon_contrast(pal):
            if ratio < need:
                failed = True
                print(f"   LOW {ratio:4.2f}:1 (need {need})  {label}")
        installs.append(name)

    if not only:
        add_dest, add_n = build_additions_theme(out)
        print(f"{ADDITIONS_NAME}: {add_n} svg (inherits the rest from YAMIS)")
        installs.append(ADDITIONS_NAME)

    if "--install" in sys.argv:
        home = os.path.expanduser("~/.local/share/icons")
        for name in installs:
            src_dir = os.path.join(out, name)
            target = os.path.join(home, name)
            if os.path.exists(target) and not os.path.exists(os.path.join(target, MARK)):
                raise SystemExit(f"{target} exists and is not one of these forks: not overwriting")
            if os.path.exists(target):
                shutil.rmtree(target)
            shutil.copytree(src_dir, target, symlinks=True)
            print(f"   installed -> {target} (nothing activated)")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
