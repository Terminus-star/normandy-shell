"""Replace the rounded 9-slice of a Breeze frame SVG with a chamfered (cut-corner) one.

Used by gen_plasma_style.py. A Plasma "frame" SVG (panel background, tooltip, dialog ...) is read by
Plasma::FrameSvg / KSvg, which looks elements up by id and stretches them over the real window size:

    topleft    top     topright        corners keep their size, the edges stretch along one axis,
    left       center  right           the centre stretches along both.
    bottomleft bottom  bottomright

Besides those nine pieces the file carries elements Plasma reads by id too: hint-* (content
margins), shadow-* (the drop shadow, itself a second 9-slice), mask-* (the shape KWin blurs behind
the window). Only the nine pieces and the masks change here; hints and shadows stay Breeze's, so
content margins and window shadows keep behaving exactly as before.

The new pieces are drawn in free canvas space to the right of Breeze's old content (the old pieces
are deleted), so nothing overlaps and the canvas just grows.
"""
import re

from lxml import etree

SVG = "http://www.w3.org/2000/svg"
PIECES = ("topleft", "top", "topright", "left", "center", "right", "bottomleft", "bottom", "bottomright")
ALL_CORNERS = ("topleft", "topright", "bottomleft", "bottomright")
CENTER = 32          # size of the stretchable centre/edge pieces, same as Breeze's
GAP = 4              # empty canvas between blocks
SQRT2_MINUS_1 = 2 ** 0.5 - 1
SEAM_SHARE = 0.5     # a merged-seam border is this fraction of the full border thickness


def _q(tag):
    return f"{{{SVG}}}{tag}"


def _num(value):
    """'157', '157px' -> 157.0"""
    return float(str(value).replace("px", ""))


def _poly(points):
    return "M " + " L ".join(f"{x:g},{y:g}" for x, y in points) + " Z"


def _rect(x, y, w, h):
    return f"M {x:g},{y:g} H {x + w:g} V {y + h:g} H {x:g} Z"


def _corner_shapes(corner, c, thickness, cut, square=False, vertical=None):
    """Fill and border polygons for one c x c corner piece.

    Drawn for the top-left corner, then mirrored. The outer cut runs from (0,cut) to (cut,0). The
    border is the band between that line and its parallel offset by `thickness` (perpendicular
    distance, i.e. thickness*sqrt(2) along x+y). Choosing cut = c - (sqrt2-1)*thickness makes the
    band's inner edge reach the piece boundary at exactly (c,thickness) and (thickness,c), where it
    meets the straight borders of the neighbouring pieces with a clean mitre.

    square=True draws an uncut corner instead: a full square fill and an L-shaped border.

    `thickness` is the width of the horizontal (top/bottom) border; `vertical` is the width of the
    vertical (left/right) one, when it should differ (default: the same). The diagonal then runs
    between the two inner ends, a little off 45 degrees, which is not visible at these sizes.
    """
    tv = thickness if vertical is None else vertical
    if square:
        fill = [(0, 0), (c, 0), (c, c), (0, c)]
        band = [(0, 0), (c, 0), (c, thickness), (tv, thickness), (tv, c), (0, c)]
    else:
        fill = [(0, cut), (cut, 0), (c, 0), (c, c), (0, c)]
        band = [(0, cut), (cut, 0), (c, 0), (c, thickness), (tv, c), (0, c)]
    flip_x = corner.endswith("right")
    flip_y = corner.startswith("bottom")

    def mirror(points):
        return [((c - x) if flip_x else x, (c - y) if flip_y else y) for x, y in points]

    return mirror(fill), mirror(band)


def _add(parent, tag, **attrs):
    el = etree.SubElement(parent, _q(tag))
    for key, value in attrs.items():
        el.set(key.replace("_", "-"), str(value))
    return el


def _offsets(c):
    """Top-left corner of each of the nine pieces inside a (2c+CENTER)-square block."""
    return {
        "topleft": (0, 0), "top": (c, 0), "topright": (c + CENTER, 0),
        "left": (0, c), "center": (c, c), "right": (c + CENTER, c),
        "bottomleft": (0, c + CENTER), "bottom": (c, c + CENTER), "bottomright": (c + CENTER, c + CENTER),
    }


def _draw_piece(g, name, c, thickness, cut, fill_attrs, band_attrs, square_corners=(), vertical=None):
    """Draw one piece into group g: its fill, then (if band_attrs is not None) the border band.

    The *_attrs dicts are the XML attributes of the path (style, class ...). Edge pieces get a
    straight band on their outer side; corners get the mitred diagonal band from _corner_shapes,
    or an uncut square corner with an L-shaped band if their name is in `square_corners`.
    `thickness` is the top/bottom border, `vertical` the left/right one (default: the same).
    """
    tv = thickness if vertical is None else vertical
    if name in ("topleft", "topright", "bottomleft", "bottomright"):
        fill_pts, band_pts = _corner_shapes(name, c, thickness, cut, square=name in square_corners, vertical=vertical)
        _add(g, "path", d=_poly(fill_pts), **fill_attrs)
        if band_attrs is not None:
            _add(g, "path", d=_poly(band_pts), **band_attrs)
        return
    if name in ("top", "bottom"):
        size = (CENTER, c)
        band = (0, 0, CENTER, thickness) if name == "top" else (0, c - thickness, CENTER, thickness)
    elif name in ("left", "right"):
        size = (c, CENTER)
        band = (0, 0, tv, CENTER) if name == "left" else (c - tv, 0, tv, CENTER)
    else:
        size, band = (CENTER, CENTER), None
    _add(g, "path", d=_rect(0, 0, *size), **fill_attrs)
    if band and band_attrs is not None:
        _add(g, "path", d=_rect(*band), **band_attrs)


def square_shadow_corners(root):
    """Stop Breeze's corner shadows from filling the chamfer cut.

    Each shadow-* corner path is a soft ring drawn *outside a 6-unit rounded arc*; with a rounded
    window nobody notices that the ring also covers the sliver of the corner box outside the arc.
    A chamfer is cut much deeper than that arc, so the sliver lands inside the cut and shows as a
    faint dark patch where the window should be fully transparent. Replacing the arc
    "M 6,0 C ... 0,6 V 16" by a square "M 6,0 V 6 H 0 V 16" keeps the ring strictly outside the
    window's bounding box.
    """
    for path in root.iter(_q("path")):
        d = path.get("d") or ""
        if d.startswith("M 6,0 C") and " V 16" in d:
            path.set("d", re.sub(r"^M 6,0 C[^V]*V 16", "M 6,0 V 6 H 0 V 16", d))


def chamfer_frame(svg_bytes, t, c, thickness, fill_opacity, border_color, border_opacity,
                  chamfered=ALL_CORNERS, force_masks=False, shadows=True):
    """Return the SVG text with its nine pieces (and masks, if it had any) chamfered.

    c             corner piece size in SVG units (the visible cut is c - 0.414*thickness)
    thickness     border band width
    t             theme dict; win_top/win_bottom colour the fill
    border_color  hex colour of the border band (a fixed colour: the clock bar's edge is darker
                  than the scheme's bright focus colour, so the scheme class is not used here)
    chamfered     which corners are cut; the others stay square with an L-shaped border. The pieces
                  and the blur masks follow the same set.
    force_masks   write blur-mask pieces even if the source had none (Breeze's opaque/ set has
                  none, so Plasma never asks KWin to blur it)
    shadows       False removes every shadow-* element (tiles and hints), so Plasma draws no drop
                  shadow; True keeps them, with the cut corners' tiles rebuilt to follow the cut
    """
    square = tuple(p for p in ALL_CORNERS if p not in chamfered)
    root = etree.fromstring(svg_bytes)
    square_shadow_corners(root)
    w0, h0 = _num(root.get("width")), _num(root.get("height"))

    had_masks = False
    found = set()
    for el in list(root.iter()):
        ident = el.get("id") or ""
        style = el.get("style") or ""
        drop = False
        if ident in PIECES:
            found.add(ident)
            drop = True
        elif ident.startswith("mask-"):
            had_masks = True
            drop = True
        elif ident == "hint-tile-center":
            drop = True   # would repeat the gradient every 5 units; we stretch the centre instead
        elif ident.startswith("shadow-") and not shadows:
            drop = True   # tiles, hints and the gradients named shadow-side/shadow-corner
        elif el.tag == _q("text") or "fill:#ffff00" in style:
            drop = True   # Breeze's authoring notes / guide outline, never rendered
        if drop:
            el.getparent().remove(el)
    if found != set(PIECES):
        raise SystemExit(f"chamfer_frame: source is missing pieces {sorted(set(PIECES) - found)}")

    # The gradient stretches with each piece's own bounding box (objectBoundingBox units).
    defs = root.find(_q("defs"))
    if defs is None:
        defs = etree.Element(_q("defs"))
        root.insert(0, defs)
    grad = _add(defs, "linearGradient", id="me-fill", x1="0", y1="0", x2="0", y2="1")
    _add(grad, "stop", offset="0", stop_color=t["win_top"])
    _add(grad, "stop", offset="1", stop_color=t["win_bottom"])

    # Breeze's thick-center (used when a panel is too thin for the 9-slice) gets the same look.
    for el in root.iter(_q("rect")):
        if el.get("id") == "thick-center":
            el.set("style", f"opacity:{fill_opacity:g};fill:url(#me-fill);stroke:none")
            el.attrib.pop("class", None)

    # hint-stretch-borders: stretch the left/right edges over their whole length instead of
    # tiling them, so the gradient there runs once top to bottom instead of repeating.
    if not any(el.get("id") == "hint-stretch-borders" for el in root.iter()):
        _add(root, "rect", id="hint-stretch-borders", x="0", y="0", width="5", height="5",
             style="fill:#008000")

    cut = c - SQRT2_MINUS_1 * thickness
    x0 = w0 + GAP
    frame_w = frame_h = 2 * c + CENTER
    offsets = _offsets(c)
    top_fill, bottom_fill, mid_fill = t["win_top"], t["win_bottom"], "url(#me-fill)"
    border = {"style": f"opacity:{border_opacity:g};fill:{border_color};stroke:none"}

    for name in PIECES:
        ox, oy = offsets[name]
        g = _add(root, "g", id=name, transform=f"translate({x0 + ox:g},{oy:g})")
        row = "top" if name.startswith("top") else "bottom" if name.startswith("bottom") else "mid"
        fill = {"top": top_fill, "bottom": bottom_fill, "mid": mid_fill}[row]
        fill_attrs = {"style": f"opacity:{fill_opacity:g};fill:{fill};stroke:none"}
        _draw_piece(g, name, c, thickness, cut, fill_attrs, border, square)

    new_w, new_h = x0 + frame_w, max(h0, frame_h)

    if had_masks or force_masks:
        # KWin blurs whatever the mask pieces cover. Cut a little deeper than the visible shape
        # (Breeze does the same, 1px): the SVG edge is antialiased, the mask is not, so an
        # identical mask would blur a hairline of background outside the border.
        mx = new_w + GAP
        mcut = min(c, cut + 1)
        for name in PIECES:
            ox, oy = offsets[name]
            if name in ALL_CORNERS:
                pts, _ = _corner_shapes(name, c, thickness, mcut, square=name in square)
                d = _poly([(mx + ox + x, oy + y) for x, y in pts])
            else:
                w, h = (CENTER if name in ("top", "bottom", "center") else c,
                        CENTER if name in ("left", "right", "center") else c)
                d = _rect(mx + ox, oy, w, h)
            _add(root, "path", id=f"mask-{name}", d=d)
        new_w = mx + frame_w

    # Shadow tiles for the cut corners (the square corners keep Breeze's, squared by
    # square_shadow_corners above). Returns the new right edge of the canvas.
    if shadows:
        new_w = chamfer_shadow_corners(root, c, thickness, chamfered, new_w + GAP)
        new_h = max(new_h, c + 12)

    root.set("width", f"{new_w:g}")
    root.set("height", f"{new_h:g}")
    if root.get("viewBox"):
        root.set("viewBox", f"0 0 {new_w:g} {new_h:g}")
    return etree.tostring(root, xml_declaration=True, encoding="UTF-8").decode("utf-8")


def _piece_opacity(el):
    """Opacity set on a piece's own group (attribute or inline style); 1 if it sets none."""
    if el.get("opacity"):
        return float(el.get("opacity"))
    m = re.search(r"(?<![-\w])opacity:([\d.]+)", el.get("style") or "")
    return float(m.group(1)) if m else 1.0


def derive_highlight_specs(root, merge_seams=False):
    """Read every prefixed state ("hover", "north-focus" ...) of a highlight file such as tasks.svg.

    With merge_seams each spec also carries "seam": the direction in which neighbouring buttons
    touch ("x" = side by side, for a horizontal panel; "y" = stacked, for the "west-"/"east-"
    prefixes of a vertical one), so the border on that side can be halved.

    In Breeze a state is a faint fill (the centre piece's opacity) with a stronger line on one
    side, encoded by a higher group opacity on those pieces ("north-" puts the line at the
    bottom, "west-" on the right ...). Here that strongest opacity is applied to a border band
    around the whole circumference (all four edges and all four corners), not just that side,
    so the outline is closed. A state whose pieces all share the fill's opacity (minimized) has
    no line and gets no band.
    Returns {prefix: {"class", "fill", "band": {piece: opacity or None}}}; states without all
    nine pieces or without a ColorScheme class (group-expander) are skipped.
    """
    by_id = {e.get("id"): e for e in root.iter() if e.get("id")}
    prefixes = {i[: -len(p) - 1] for i in by_id for p in PIECES if i.endswith("-" + p)}
    specs = {}
    for prefix in sorted(prefixes):
        els = {p: by_id.get(f"{prefix}-{p}") for p in PIECES}
        if any(e is None for e in els.values()):
            continue
        classes = [c.get("class") for c in els["center"].iter() if c.get("class")]
        if not classes:
            continue
        fill = _piece_opacity(els["center"])
        line = max(_piece_opacity(els[p]) for p in PIECES if p != "center")  # the strong side's opacity
        has_line = line - fill > 0.02
        band = {p: (line if has_line and p != "center" else None) for p in PIECES}
        specs[prefix] = {"class": classes[0], "fill": fill, "band": band}
        if merge_seams:
            specs[prefix]["seam"] = "y" if prefix.startswith(("west-", "east-")) else "x"
    return specs


def chamfer_highlights(svg_bytes, c, thickness, specs=None, chamfered=("topleft", "bottomright"),
                       merge_seams=False, margins=None):
    """Replace the rounded pieces of every highlight state with chamfered ones.

    margins: optional callable prefix -> (left, top, right, bottom) content margins, or None. A
    prefix without its own `<prefix>-hint-*-margin` rects gets its margins from the SIZE OF ITS
    PIECES (KSvg falls back to them), and these pieces are bigger than Breeze's, so the task
    manager, which subtracts the button frame's margins from the panel thickness to get the icon
    size, would shrink the icons. Explicit hint rects pin the margins, and so the icon size and
    the button width, to values chosen by the caller. Breeze's own hints for a prefix (its
    `normal`) are replaced.

    Only the corners named in `chamfered` are cut; the others stay square. The default (top-left
    and bottom-right) is how the Kvantum theme cuts its buttons and right-click menu rows.

    merge_seams (taskbar): the task manager lays its buttons out with zero spacing, so two
    neighbours' borders touch and would add up to a double-thick line (a theme cannot know which
    button has a neighbour). Each button's border on the sides where neighbours sit is therefore
    half as thick (SEAM_SHARE), so two of them make one normal-thickness seam, as in a tab bar;
    the cost is that the first and last button have a thinner outer side.

    For the start menu (viewitem.svg: hover / selected / selected+hover rows) and the taskbar
    (tasks.svg: normal / hover / focus / attention / minimized buttons, in four orientations).
    specs = {prefix: {"class", "fill", "band": {piece: opacity or None}, "thickness" (optional)}};
    when None they are derived from the source with derive_highlight_specs. Colours stay the
    file's own ColorScheme-* classes, so they follow the KDE colour scheme. The new pieces are
    laid out in a grid to the right of the old canvas; the old pieces of these states are deleted.
    """
    root = etree.fromstring(svg_bytes)
    if specs is None:
        specs = derive_highlight_specs(root, merge_seams)
    if not specs:
        raise SystemExit("chamfer_highlights: no highlight states found")

    if root.get("viewBox"):
        w0, h0 = (float(v) for v in root.get("viewBox").split()[2:4])
    else:
        w0, h0 = _num(root.get("width")), _num(root.get("height"))

    gone = {f"{prefix}-{p}" for prefix in specs for p in PIECES}
    for el in list(root.iter()):
        if el.get("id") in gone:
            el.getparent().remove(el)

    cols, cell = 6, 2 * c + CENTER + GAP
    x0 = w0 + GAP
    offsets = _offsets(c)
    square = tuple(p for p in ("topleft", "topright", "bottomleft", "bottomright") if p not in chamfered)
    for n, (prefix, spec) in enumerate(specs.items()):
        bx, by = x0 + (n % cols) * cell, (n // cols) * cell
        thick = spec.get("thickness", thickness)
        cut = c - SQRT2_MINUS_1 * thick
        # horizontal = top/bottom borders, vertical = left/right ones; the seam side is halved.
        horizontal, vertical = thick, thick
        if spec.get("seam") == "x":
            vertical = thick * SEAM_SHARE
        elif spec.get("seam") == "y":
            horizontal = thick * SEAM_SHARE
        cls = spec["class"]
        fill_attrs = {"class": cls, "style": f"opacity:{spec['fill']:g};fill:currentColor;stroke:none"}
        for name in PIECES:
            ox, oy = offsets[name]
            g = _add(root, "g", id=f"{prefix}-{name}", transform=f"translate({bx + ox:g},{by + oy:g})")
            op = spec["band"].get(name)
            band_attrs = None if op is None else {
                "class": cls, "style": f"opacity:{op:g};fill:currentColor;stroke:none"}
            _draw_piece(g, name, c, horizontal, cut, fill_attrs, band_attrs, square, vertical=vertical)

    if margins is not None:
        for prefix in specs:
            values = margins(prefix)
            if values is None:
                continue
            sides = ("left", "top", "right", "bottom")
            hint_ids = {f"{prefix}-hint-{side}-margin" for side in sides}
            for el in list(root.iter()):          # replace Breeze's own hints (its `normal`), not just add
                if el.get("id") in hint_ids:
                    el.getparent().remove(el)
            for side, amount in zip(sides, values):
                # KSvg reads the margin from a rect's width (left/right) or height (top/bottom); a
                # square gives both, and a 0 margin is a rect of near-zero size (0 itself is dropped).
                size = max(amount, 1e-6)
                _add(root, "rect", id=f"{prefix}-hint-{side}-margin", x="0", y="0", width=f"{size:g}",
                     height=f"{size:g}", style="fill:#ff00ff")

    new_w = x0 + cols * cell
    new_h = max(h0, ((len(specs) + cols - 1) // cols) * cell)
    if root.get("viewBox"):
        root.set("viewBox", f"0 0 {new_w:g} {new_h:g}")
    if root.get("width"):
        root.set("width", f"{new_w:g}")
        root.set("height", f"{new_h:g}")
    return etree.tostring(root, xml_declaration=True, encoding="UTF-8").decode("utf-8")


def chamfer_heading(svg_bytes, tint, tint_opacity, divider, divider_opacity, c=6, line=1,
                    chamfered=ALL_CORNERS):
    """Rebuild widgets/plasmoidheading.svg: the header bar and footer bar inside a popup.

    The file holds two 9-slices, prefixes "header" and "footer". Plasma lays each one inside the
    popup's content rectangle, which sits a few units inside the frame, so a square or rounded
    corner there cannot line up with the frame's diagonal border. Here the *outer* corners are cut
    along the full diagonal of their c x c corner box, which for the usual 4-unit content margin
    runs flush along the frame's inner border edge. Header: top corners cut, 1-unit divider along
    the bottom. Footer: bottom corners cut, divider along the top.

    The fill is one flat tint (not the frame's gradient again, which stacked a second translucent
    layer on the frame and made the bars read darker than the body); the divider uses the
    frame's border colour. The unprefixed hint-* rects (content margins) are left as they are.
    """
    root = etree.fromstring(svg_bytes)
    gone = {f"{prefix}-{name}" for prefix in ("header", "footer") for name in PIECES}
    for el in list(root.iter()):
        if el.get("id") in gone:
            el.getparent().remove(el)

    w0, h0 = (float(v) for v in root.get("viewBox").split()[2:4])
    block = 2 * c + CENTER
    offsets = _offsets(c)
    sizes = {"topleft": (c, c), "topright": (c, c), "bottomleft": (c, c), "bottomright": (c, c),
             "top": (CENTER, c), "bottom": (CENTER, c), "left": (c, CENTER), "right": (c, CENTER),
             "center": (CENTER, CENTER)}
    fill_attrs = {"style": f"opacity:{tint_opacity:g};fill:{tint};stroke:none"}
    divider_attrs = {"style": f"opacity:{divider_opacity:g};fill:{divider};stroke:none"}

    for k, (prefix, cut_row, line_row) in enumerate((("header", "top", "bottom"), ("footer", "bottom", "top"))):
        bx = w0 + GAP + k * (block + GAP)
        for name in PIECES:
            ox, oy = offsets[name]
            g = _add(root, "g", id=f"{prefix}-{name}", transform=f"translate({bx + ox:g},{oy:g})")
            w, h = sizes[name]
            row = "top" if name.startswith("top") else "bottom" if name.startswith("bottom") else "mid"
            corner = name in ("topleft", "topright", "bottomleft", "bottomright")
            if corner and row == cut_row and name in chamfered:
                fill_pts, _ = _corner_shapes(name, c, line, cut=c)
                _add(g, "path", d=_poly(fill_pts), **fill_attrs)
            else:
                _add(g, "path", d=_rect(0, 0, w, h), **fill_attrs)
            if row == line_row:
                _add(g, "path", d=_rect(0, 0 if line_row == "top" else h - line, w, line), **divider_attrs)

    new_w = w0 + GAP + 2 * (block + GAP)
    root.set("viewBox", f"0 0 {new_w:g} {max(h0, block):g}")
    return etree.tostring(root, xml_declaration=True, encoding="UTF-8").decode("utf-8")


def chamfer_shadow_corners(root, c, thickness, chamfered, x0):
    """Rebuild the shadow-<corner> tiles of the chamfered corners so the shadow follows the cut.

    Plasma builds a window's drop shadow from 8 tiles (4 corners, 4 edges) and hands them to KWin,
    which anchors each tile at its outer edge. Breeze's corner tiles are (margin+6) square with a
    6-unit transparent inner box and a soft ring around a small rounded corner. A chamfer cuts
    about 11 units deep, deeper than that box, so the old shadow kept following the original
    rectangle: a straight dark edge hanging beside the cut, which made the cut look not
    transparent. Here each chamfered corner gets a (margin+c) tile instead (edge tiles are
    unchanged; KWin aligns tiles at their outer edge, so the different overlap is harmless).

    The tile is drawn for the top-left corner and mirrored: the window corner sits at (m,m) in
    tile coordinates, the shape's cut runs from (m,m+cut) to (m+cut,m), and `margin` thin black
    layers, each the shape grown by k units (k = margin..1) with the shape itself cut out
    (even-odd), stack to an alpha that falls off with distance exactly like the edge tiles'
    gradient. Returns the next free x position on the canvas.
    """
    margin = None
    for el in root.iter(_q("rect")):
        if el.get("id") == "shadow-hint-top-margin":
            margin = _num(el.get("height"))
    if margin is None:
        return x0                       # this frame has no shadow
    m = margin
    cut = c - SQRT2_MINUS_1 * thickness
    size = m + c
    layers = int(round(m))

    # Target alpha A(d) at distance d from the shape = Breeze's own edge-shadow gradient
    # ("shadow-side": 0.2 at the edge, 0.1, 0.05, 0.025, 0 at the far end), so this tile blends into
    # the unchanged edge tiles. Stacking translucent layers composes as 1-prod(1-a), so solve from
    # the outermost layer inwards: a_k = (A(k-1) - A(k)) / (1 - A(k)).
    stops = [(0.0, 0.2), (1 / 3, 0.1), (0.5, 0.05), (7 / 12, 0.025), (1.0, 0.0)]

    def target(d):
        f = max(0.0, min(1.0, d / m))
        for (f0, a0), (f1, a1) in zip(stops, stops[1:]):
            if f <= f1:
                return a0 + (a1 - a0) * (f - f0) / (f1 - f0)
        return 0.0

    layer_alpha = {k: (target(k - 1) - target(k)) / (1 - target(k)) for k in range(1, layers + 1)}

    x = x0
    for corner in chamfered:
        for el in list(root.iter()):
            if el.get("id") == f"shadow-{corner}":
                el.getparent().remove(el)
        flip_x = corner.endswith("right")
        flip_y = corner.startswith("bottom")

        def tx(points):
            return [((size - px) if flip_x else px, (size - py) if flip_y else py) for px, py in points]

        g = _add(root, "g", id=f"shadow-{corner}", transform=f"translate({x:g},0)")
        _add(g, "path", d=_rect(0, 0, size, size), style="opacity:0.001;fill:#000000;stroke:none")  # tile bounds
        hole = _poly(tx([(m, size), (m, m + cut), (m + cut, m), (size, m), (size, size)]))
        for k in range(layers, 0, -1):
            ya = m + cut - k * SQRT2_MINUS_1
            outer = _poly(tx([(m - k, size), (m - k, ya), (ya, m - k), (size, m - k), (size, size)]))
            _add(g, "path", d=f"{outer} {hole}",
                 style=f"fill:#000000;fill-opacity:{layer_alpha[k]:.4f};fill-rule:evenodd;stroke:none")
        x += size + GAP
    return x
