#!/usr/bin/env python3
"""Fork the installed YAMIS icon theme into gradient-based Citadel and Omega variants.

    gen_icons.py <out-dir>            write <out-dir>/YAMIS-Citadel, YAMIS-Omega, YAMIS-MassEffect-Apps
    gen_icons.py <out-dir> --install  also copy them into ~/.local/share/icons (nothing is activated)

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

    for el in targets:
        fam = family(el)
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


def build(name, pal, out_dir):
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
            "- `mass-effect-decal.svg` - the Mass Effect Systems Alliance arch-and-stars insignia. "
            "The only source found was a clipart-site PNG with a fake transparency checkerboard baked "
            "into the pixels (confirmed: every pixel's alpha channel was 255, fully opaque, the "
            "checkerboard was literally painted in) - real transparency was reconstructed from it by "
            "luminance threshold (dark pixels kept as the solid mark, everything else made genuinely "
            "transparent), then vector-traced with `potrace` (clean straight-edge polygons, no curve "
            "fitting needed) and repositioned into this file's own 64x64 canvas via a single transform "
            "on potrace's own unedited path data, to avoid hand-transcribing the coordinates.\n"
        )
    return dest, n


def main():
    if not os.path.isdir(SRC):
        raise SystemExit(f"{SRC} not found: install YAMIS first")
    out = sys.argv[1]
    failed = False
    installs = []
    for key, pal in THEMES.items():
        name = f"YAMIS-{pal['name']}"
        dest, totals = build(name, pal, out)
        print(f"{name}: " + ", ".join(f"{v} {k}" for k, v in totals.items()))
        for label, ratio, need in check_icon_contrast(pal):
            if ratio < need:
                failed = True
                print(f"   LOW {ratio:4.2f}:1 (need {need})  {label}")
        installs.append(name)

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
