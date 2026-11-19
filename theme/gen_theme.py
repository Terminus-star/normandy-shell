#!/usr/bin/env python3
"""Generate the Mass Effect KDE color schemes and Kvantum themes from one palette.

    gen_theme.py <out-dir>            write everything under <out-dir>
    gen_theme.py <out-dir> --install  also copy into ~/.local/share/color-schemes and ~/.config/Kvantum

Outputs, per theme (me1 = Citadel blue, me2 = Omega amber):
    color-schemes/MassEffect<Name>.colors
    Kvantum/MassEffect<Name>/MassEffect<Name>.{kvconfig,svg}

The Kvantum SVG and config are made from the system's KvSimplicityDark theme: recoloured, then its
button, tool button, text field and frame elements are rebuilt with chamfered corners and gradient
fills, and the window/dialog backgrounds get a gradient (replacing KvSimplicityDark's own flat
window fill and its separate, inconsistent dialog gradient with one consistent tile). Read from
/usr/share/Kvantum at generation time and never stored in this repo: KvSimplicityDark is GPL and
its author is Tsu Jan. Installing does not activate anything.

(Originally forked from KvFlat; rebased onto KvSimplicityDark after KvFlat's SE_LineEditContents
handling for fixed-width editable fields turned out to hard-cap indent regardless of any kvconfig
value - a Kvantum engine limitation present in every theme, unrelated to the base swap, so it's
still present here too for that specific widget class.)
"""
import colorsys
import os
import re
import shutil
import sys

from lxml import etree

# Two bases, both producing a full set of themes: KvSimplicityDark is the primary/default one
# (plain "MassEffectCitadel"/"MassEffectOmega"), KvFlat is kept alongside it under a "-KvFlat"
# suffix rather than replaced, so the original theme stays selectable and reproducible from source.
BASES = [
    {"suffix": "-KvSimplicity", "path": "/usr/share/Kvantum/KvSimplicityDark/", "name": "KvSimplicityDark",
     "comment": "comment=An elegantly simple dark theme that supports\\ntranslucency with a rough-glass texture"},
    {"suffix": "-KvFlat", "path": "/usr/share/Kvantum/KvFlat/", "name": "KvFlat",
     "comment": "comment=A dark flat theme inspired by Breeze"},
]

# Same tokens as the Shell Draft design canvas. `ramp` maps KvFlat's neutral greys (0-255)
# onto the theme's own ground colours; `focus` and `select` say what KvFlat's two blue
# families (focus/highlight blue, selection blue) become.
THEMES = {
    "me1": {
        "name": "Citadel", "title": "Mass Effect Citadel",
        "bg": "#060D18", "panel": "#0B1A2E", "panel2": "#0F2540", "view": "#08162A", "view_alt": "#0B1D33",
        "line": "#1F5C7C", "ink": "#CCFFFF", "muted": "#7CB5C6", "accent": "#FF9241", "accent_dim": "#B8621E",
        "focus": "#4DB3E6", "link": "#4DB3E6", "visited": "#B39DFF",
        "ok": "#52E280", "danger": "#FF6B5E", "warn": "#F9CA44", "on_accent": "#060D18",
        "win_top": "#09162A", "win_bottom": "#0F2848",
        "icon_top": "#CCFFFF", "icon_bottom": "#4DB3E6", "icon_hi_top": "#FFC48F", "icon_hi_bottom": "#FF9241",
        "ramp": [(0, "#000000"), (16, "#050C17"), (30, "#07111F"), (46, "#08162A"), (61, "#0B1A2E"),
                 (85, "#0F2540"), (100, "#1F5C7C"), (125, "#3F86A8"), (165, "#7CB5C6"), (200, "#A2DDE8"),
                 (230, "#CCFFFF"), (255, "#E8FFFF"), ],
        "focus_hs": (200, 0.78), "select_hs": (26, 0.95), "focus_l": 0.78,
    },
    "me2": {
        "name": "Omega", "title": "Mass Effect Omega",
        "bg": "#120A05", "panel": "#24140A", "panel2": "#33200F", "view": "#1A0F07", "view_alt": "#22140A",
        "line": "#7E4F2B", "ink": "#F6E7D4", "muted": "#BC9A7A", "accent": "#A2E75D", "accent_dim": "#5E8A2F",
        "focus": "#C98A4E", "link": "#E0A15E", "visited": "#B39DFF",
        "ok": "#A2E75D", "danger": "#FF6B5E", "warn": "#F9CA44", "on_accent": "#120A05",
        "win_top": "#1F1209", "win_bottom": "#33200F",
        "icon_top": "#FBEFDF", "icon_bottom": "#C98A4E", "icon_hi_top": "#C9F28F", "icon_hi_bottom": "#A2E75D",
        "ramp": [(0, "#000000"), (16, "#0C0703"), (30, "#120A05"), (46, "#1A0F07"), (61, "#24140A"),
                 (85, "#33200F"), (100, "#7E4F2B"), (125, "#A5723F"), (165, "#BC9A7A"), (200, "#DCC4A8"),
                 (230, "#F6E7D4"), (255, "#FFF6EA"), ],
        "focus_hs": (32, 0.62), "select_hs": (90, 0.65),
    },
}


def rgb(h):
    h = h.lstrip("#")
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4))


def hexs(c):
    return "#%02X%02X%02X" % tuple(max(0, min(255, int(round(v)))) for v in c)


def lin(v):
    v /= 255
    return v / 12.92 if v <= 0.03928 else ((v + 0.055) / 1.055) ** 2.4


def contrast(a, b):
    la = 0.2126 * lin(a[0]) + 0.7152 * lin(a[1]) + 0.0722 * lin(a[2])
    lb = 0.2126 * lin(b[0]) + 0.7152 * lin(b[1]) + 0.0722 * lin(b[2])
    hi, lo = max(la, lb), min(la, lb)
    return (hi + 0.05) / (lo + 0.05)


def mix(a, b, t):
    return tuple(a[i] + (b[i] - a[i]) * t for i in range(3))


# ------------------------------------------------------------------ KDE color scheme
def color_scheme(t):
    P = {k: rgb(v) for k, v in t.items() if isinstance(v, str) and v.startswith("#")}
    dark = P["on_accent"]

    def sec(name, bg, alt, fg, inactive, active, decor_focus, decor_hover, neg, neu, pos, link, vis):
        rows = [("BackgroundAlternate", alt), ("BackgroundNormal", bg), ("DecorationFocus", decor_focus),
                ("DecorationHover", decor_hover), ("ForegroundActive", active), ("ForegroundInactive", inactive),
                ("ForegroundLink", link), ("ForegroundNegative", neg), ("ForegroundNeutral", neu),
                ("ForegroundNormal", fg), ("ForegroundPositive", pos), ("ForegroundVisited", vis)]
        return f"[{name}]\n" + "\n".join(f"{k}={','.join(str(int(round(x))) for x in v)}" for k, v in rows) + "\n"

    common = dict(neg=P["danger"], neu=P["warn"], pos=P["ok"], link=P["link"], vis=P["visited"])
    on_sel = dict(neg=dark, neu=dark, pos=dark, link=dark, vis=dark)
    out = []
    out.append("[ColorEffects:Disabled]\nColor=56,56,56\nColorAmount=0\nColorEffect=0\nContrastAmount=0.65\n"
               "ContrastEffect=1\nIntensityAmount=0.1\nIntensityEffect=2\n")
    out.append("[ColorEffects:Inactive]\nChangeSelectionColor=true\nColor=112,111,110\nColorAmount=0.025\n"
               "ColorEffect=2\nContrastAmount=0.1\nContrastEffect=2\nEnable=false\nIntensityAmount=0\nIntensityEffect=0\n")
    out.append(sec("Colors:Button", P["panel2"], mix(P["panel2"], P["line"], 0.25), P["ink"], P["muted"], P["accent"],
                   P["focus"], P["accent"], **common))
    out.append(sec("Colors:Complementary", P["bg"], P["panel"], P["ink"], P["muted"], P["accent"],
                   P["focus"], P["accent"], **common))
    # Same active/inactive inversion as [WM] below (this is what panel widgets like
    # application-title-bar actually read their tab colours from, via the Header colour
    # group - not [WM], which is closer to a KWin-decoration-only convention): active was the
    # darkest tone and inactive the lighter one, so an unfocused window's tab looked brighter
    # than the focused one's. panel2 (lightest) for active, bg (darkest) for inactive.
    out.append(sec("Colors:Header", P["panel2"], P["panel"], P["ink"], P["muted"], P["accent"], P["focus"], P["accent"], **common))
    out.append(sec("Colors:Header][Inactive", P["bg"], P["bg"], P["muted"], P["muted"], P["accent"], P["focus"], P["accent"], **common))
    # fg/active were `dark` (on_accent) - correct, high-contrast choice for this group's actual
    # BackgroundNormal (the bright solid accent, same as plain text selection everywhere). Changed to
    # P["ink"] at the user's explicit request, to match [ItemView]'s own light text (used for list/
    # menu selections whose fill is a more muted gradient, not this bright accent) even though
    # Colors:Selection is shared more widely (Kirigami/QML apps' plain text selection included) - a
    # known, accepted trade-off, not an oversight. inactive mixes from ink now too, for consistency
    # with fg/active rather than mixing from the no-longer-used dark tone.
    out.append(sec("Colors:Selection", P["accent"], P["accent_dim"], P["ink"], mix(P["ink"], P["accent"], 0.35), P["ink"],
                   P["focus"], dark, **on_sel))
    out.append(sec("Colors:Tooltip", P["panel2"], P["panel"], P["ink"], P["muted"], P["accent"], P["focus"], P["accent"], **common))
    out.append(sec("Colors:View", P["view"], P["view_alt"], P["ink"], P["muted"], P["accent"], P["focus"], P["accent"], **common))
    out.append(sec("Colors:Window", P["panel"], P["panel2"], P["ink"], P["muted"], P["accent"], P["focus"], P["accent"], **common))
    out.append(f"[General]\nColorScheme=MassEffect{t['name']}\nName={t['title']}\nTintFactor=0.05\n"
               "TitlebarIsAccentColored=false\nshadeSortColumn=true\n")
    out.append("[KDE]\ncontrast=4\n")
    # active should read as more prominent than inactive (standard convention: the focused window
    # stands out, unfocused ones recede) - this had it backwards: activeBackground was P['bg'] (the
    # darkest of the three panel tones) and inactiveBackground was P['panel'] (lighter), so an
    # unfocused window's title/tab bar looked brighter than a focused one. panel2 (lightest, most
    # saturated) for active, bg (darkest, recedes) for inactive.
    out.append(f"[WM]\nactiveBackground={','.join(map(str, P['panel2']))}\nactiveBlend={','.join(map(str, P['panel']))}\n"
               f"activeForeground={','.join(map(str, P['ink']))}\ninactiveBackground={','.join(map(str, P['bg']))}\n"
               f"inactiveBlend={','.join(map(str, P['bg']))}\ninactiveForeground={','.join(map(str, P['muted']))}\n")
    return "\n".join(out)


def check_contrast(t):
    """Text pairs that must stay readable. Returns [(label, ratio, minimum)]."""
    P = {k: rgb(v) for k, v in t.items() if isinstance(v, str) and v.startswith("#")}
    pairs = [("ink on window", P["ink"], P["panel"], 4.5), ("muted on window", P["muted"], P["panel"], 4.5),
             ("ink on view", P["ink"], P["view"], 4.5), ("muted on view", P["muted"], P["view"], 4.5),
             ("ink on button", P["ink"], P["panel2"], 4.5), ("ink on tooltip", P["ink"], P["panel2"], 4.5),
             ("selection text on accent", P["on_accent"], P["accent"], 4.5),
             ("link on window", P["link"], P["panel"], 4.5), ("visited on window", P["visited"], P["panel"], 4.5),
             ("negative on window", P["danger"], P["panel"], 4.5), ("positive on window", P["ok"], P["panel"], 4.5),
             ("neutral on window", P["warn"], P["panel"], 4.5), ("accent on window (active text)", P["accent"], P["panel"], 4.5),
             ("ink on header", P["ink"], P["bg"], 4.5)]
    # The Kvantum surfaces: text has to hold up at both ends of every gradient.
    s = surfaces(t)
    for end in ("top", "bottom"):
        w = P["win_" + end]
        pairs += [(f"ink on window gradient ({end})", P["ink"], w, 4.5), (f"muted on window gradient ({end})", P["muted"], w, 4.5)]
        for state, ink_col, label in (("normal", "ink", "ink on button"), ("focused", "ink", "ink on hovered button"),
                                      ("toggled", "ink", "ink on toggled button"), ("pressed", "on_accent", "dark text on pressed button")):
            pairs.append((f"{label} ({end})", P[ink_col], rgb(s["button"][state][end]), 4.5))
        pairs.append((f"ink on text field ({end})", P["ink"], rgb(s["lineedit"]["normal"][end]), 4.5))
    # Neither menu highlight nor selected list rows need their own checks anymore: [MenuItem] and
    # [ItemView] both now reuse the "button" family's pressed/toggled gradient verbatim (same
    # frame.element/interior.element repoint as [Tab]), so they're already covered by the
    # "ink on {hovered,toggled,pressed} button" pairs above.
    return [(n, contrast(a, b), m) for n, a, b, m in pairs]


# ------------------------------------------------------------------ Kvantum recolour
def make_mapper(t):
    ramp = [(g, rgb(c)) for g, c in t["ramp"]]
    fh, fs = t["focus_hs"]
    sh, ss = t["select_hs"]
    stats = {"neutral": 0, "focus": 0, "select": 0, "other": 0}

    def gray(g):
        for (g0, c0), (g1, c1) in zip(ramp, ramp[1:]):
            if g0 <= g <= g1:
                return mix(c0, c1, (g - g0) / (g1 - g0) if g1 > g0 else 0)
        return ramp[-1][1]

    def hls(r, g, b, h, l, s):
        rr, gg, bb = colorsys.hls_to_rgb(h / 360, l, s)
        return (rr * 255, gg * 255, bb * 255)

    def map_hex(h):
        r, g, b = rgb(h if len(h) == 7 else "#" + "".join(c * 2 for c in h[1:]))
        if (r, g, b) == (0, 0, 0):
            return "#000000"  # shadows and hairlines stay black
        hh, l, s = colorsys.rgb_to_hls(r / 255, g / 255, b / 255)
        hh *= 360
        if s < 0.10:
            stats["neutral"] += 1
            return hexs(gray(0.299 * r + 0.587 * g + 0.114 * b))
        if 190 <= hh <= 206:
            stats["focus"] += 1
            return hexs(hls(r, g, b, fh, l * t.get("focus_l", 0.9), fs))  # darker so light text holds up on menu highlights
        if 207 <= hh <= 225:
            stats["select"] += 1
            return hexs(hls(r, g, b, sh, 0.50 + (l - 0.29) * 0.6, ss))
        stats["other"] += 1
        return h

    return map_hex, stats


# ------------------------------------------------------------------ chamfered frames + gradients
CHAMFER = 6          # frame width in px; also the size of the cut, so the cut fits the 9-slice exactly
TOOLTIP_CHAMFER = 14 # [ToolTip] and [Menu] (reuses the "tooltip" family - see kvantum()) - a bigger,
                      # more visible cut than every other framed surface uses, requested once the
                      # shared chamfer read as too subtle on tooltips specifically. Must match
                      # frame.top/bottom/left/right in kvconfig()'s [ToolTip]/[Menu] blocks, and stay
                      # <= 20 (see frame_pieces()'s docstring). [MenuItem] does NOT use a bumped
                      # chamfer like this - tried and reverted, see its own comment in kvantum() for
                      # why (it grows row height, with no trade-off-free alternative found).
SVG_NS = "http://www.w3.org/2000/svg"
XLINK = "http://www.w3.org/1999/xlink"
SIDES = ("topleft", "topright", "bottomleft", "bottomright", "top", "bottom", "left", "right")
REPLACED = re.compile(r"^(button|tbutton|lineedit|common)-(normal|focused|pressed|toggled)"
                      r"(?:-(topleft|topright|bottomleft|bottomright|top|bottom|left|right))?$")


def surfaces(t):
    """Fill gradient (top, bottom) and border colour for every replaced widget family and state."""
    P = {k: rgb(v) for k, v in t.items() if isinstance(v, str) and v.startswith("#")}

    def m(a, b, k):
        return hexs(mix(P[a], P[b], k))

    button = {
        "normal": dict(top=m("panel2", "line", .20), bottom=t["panel2"], border=t["line"]),
        "focused": dict(top=m("panel2", "line", .38), bottom=m("panel2", "line", .14), border=t["accent"]),
        "pressed": dict(top=t["accent"], bottom=m("accent", "accent_dim", .5), border=t["accent"]),
        "toggled": dict(top=m("accent_dim", "panel2", .40), bottom=m("accent_dim", "panel2", .60), border=t["accent"]),
    }
    field = dict(top=t["view"], bottom=m("view", "panel2", .35))
    return {
        "button": button, "tbutton": button,
        "lineedit": {"normal": dict(field, border=t["line"]), "focused": dict(field, border=t["focus"]),
                     "pressed": dict(field, border=t["focus"]), "toggled": dict(field, border=t["focus"])},
        "common": {"normal": dict(top=None, bottom=None, border=t["line"]),
                   "focused": dict(top=None, bottom=None, border=t["focus"]),
                   "pressed": dict(top=None, bottom=None, border=t["focus"]),
                   "toggled": dict(top=None, bottom=None, border=t["focus"])},
        # Dedicated family for [ToolTip] - not reused from elsewhere. "button" has the same
        # multi-piece chamfer+border construction but its own panel2-grey gradient, which looked
        # like a regression once actually live (a flatter grey instead of the navy window
        # gradient the tooltip looked right with before). "window" has the right gradient colour
        # but is a single flat rect with no topleft/topright/etc pieces at all - chamfering it is
        # structurally impossible, not just unconfigured. Same chamfer+border shape as "button",
        # same gradient colours as the window background, in one new self-consistent family.
        "tooltip": {"normal": dict(top=t["win_top"], bottom=t["win_bottom"], border=t["line"])},
    }


def _rect(x, y, w, h, fill):
    return f'<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="{fill}"/>'


def _poly(points, fill):
    return f'<polygon points="{" ".join(f"{px},{py}" for px, py in points)}" fill="{fill}"/>'


def frame_pieces(fam, state, spec, x0, y0, chamfer=None):
    """The interior plus 8 frame pieces of one widget state, each as a group whose bounding box is
    exactly its piece (a transparent rect guarantees that), with borders drawn as filled shapes
    inside the box so Qt's scale-to-bounds rendering stays exact. Chamfer: top-left and bottom-right.
    `chamfer` overrides the global CHAMFER for this call only (must stay <= L=20, the piece grid's
    straight-edge length, or the corner boxes start overlapping the straight pieces)."""
    c, L, d = chamfer if chamfer is not None else CHAMFER, 20, 1.4142      # piece box, long side, diagonal border thickness
    top, bot, bd = spec["top"], spec["bottom"], spec["border"]
    grad = f"url(#gr-{fam}-{state})" if top else None
    ft, fb = (top, bot) if top else (None, None)
    pid = f"{fam}-{state}"

    def piece(name, w, h, col, row, body):
        ox, oy = x0 + col * 40, y0 + row * 40
        shifted = body(ox, oy)
        return (f'<g id="{pid}{name}"><rect x="{ox}" y="{oy}" width="{w}" height="{h}" fill="#000" fill-opacity="0"/>'
                f'{shifted}</g>')

    out = []
    if top:
        out.append(f'<linearGradient id="gr-{fam}-{state}" x1="0" y1="0" x2="0" y2="1">'
                   f'<stop offset="0" stop-color="{top}"/><stop offset="1" stop-color="{bot}"/></linearGradient>')
        out.append(f'<rect id="{pid}" x="{x0}" y="{y0 - 40}" width="{L}" height="{L}" fill="{grad}"/>')
    else:
        out.append(f'<rect id="{pid}" x="{x0}" y="{y0 - 40}" width="{L}" height="{L}" fill="#000" fill-opacity="0"/>')

    def fillrect(x, y, w, h, colour):
        return _rect(x, y, w, h, colour) if colour else ""

    out.append(piece("-topleft", c, c, 0, 0, lambda x, y:
                     (_poly([(x + c, y), (x + c, y + c), (x, y + c)], ft) if ft else "") +
                     _poly([(x, y + c), (x + c, y), (x + c, y + d), (x + d, y + c)], bd)))
    out.append(piece("-topright", c, c, 1, 0, lambda x, y:
                     fillrect(x, y, c, c, ft) + _rect(x, y, c, 1, bd) + _rect(x + c - 1, y, 1, c, bd)))
    out.append(piece("-bottomleft", c, c, 2, 0, lambda x, y:
                     fillrect(x, y, c, c, fb) + _rect(x, y + c - 1, c, 1, bd) + _rect(x, y, 1, c, bd)))
    out.append(piece("-bottomright", c, c, 3, 0, lambda x, y:
                     (_poly([(x, y), (x + c, y), (x, y + c)], fb) if fb else "") +
                     _poly([(x + c, y), (x, y + c), (x, y + c - d), (x + c - d, y)], bd)))
    out.append(piece("-top", L, c, 0, 1, lambda x, y: fillrect(x, y, L, c, ft) + _rect(x, y, L, 1, bd)))
    out.append(piece("-bottom", L, c, 1, 1, lambda x, y: fillrect(x, y, L, c, fb) + _rect(x, y + c - 1, L, 1, bd)))
    out.append(piece("-left", c, L, 2, 1, lambda x, y: fillrect(x, y, c, L, grad) + _rect(x, y, 1, L, bd)))
    out.append(piece("-right", c, L, 3, 1, lambda x, y: fillrect(x, y, c, L, grad) + _rect(x + c - 1, y, 1, L, bd)))
    return out


def frame_pieces_square(fam, state, spec, x0, y0):
    """Identical to frame_pieces() (same piece grid, same ids, same top/bottom/left/right edges)
    except the two chamfered corners (topleft, bottomright) are square instead - fully filled,
    L-shaped border, no diagonal cut and no transparent cutaway triangle - matching how
    topright/bottomleft (always square) already render. For [ToolTip] specifically: the chamfer
    cut depends on the corner's cutaway triangle being genuinely transparent, which in turn
    depends on this project's established finding that KDE Frameworks' KToolTipWidget doesn't
    reliably get real alpha-channel compositing the way Qt's own QTipLabel does - confirmed live,
    the "transparent" corners rendered as solid black instead of showing anything through, at a
    size (a tooltip's own corners are a much larger fraction of its total area than a window's)
    where that reads as a black border rather than a subtle artifact. A square corner has no
    pixel anywhere that depends on alpha compositing working correctly, sidestepping the problem
    entirely rather than working around it."""
    c, L = CHAMFER, 20
    top, bot, bd = spec["top"], spec["bottom"], spec["border"]
    grad = f"url(#gr-{fam}-{state})" if top else None
    ft, fb = (top, bot) if top else (None, None)
    pid = f"{fam}-{state}"

    def piece(name, w, h, col, row, body):
        ox, oy = x0 + col * 40, y0 + row * 40
        shifted = body(ox, oy)
        return (f'<g id="{pid}{name}"><rect x="{ox}" y="{oy}" width="{w}" height="{h}" fill="#000" fill-opacity="0"/>'
                f'{shifted}</g>')

    out = []
    if top:
        out.append(f'<linearGradient id="gr-{fam}-{state}" x1="0" y1="0" x2="0" y2="1">'
                   f'<stop offset="0" stop-color="{top}"/><stop offset="1" stop-color="{bot}"/></linearGradient>')
        out.append(f'<rect id="{pid}" x="{x0}" y="{y0 - 40}" width="{L}" height="{L}" fill="{grad}"/>')
    else:
        out.append(f'<rect id="{pid}" x="{x0}" y="{y0 - 40}" width="{L}" height="{L}" fill="#000" fill-opacity="0"/>')

    def fillrect(x, y, w, h, colour):
        return _rect(x, y, w, h, colour) if colour else ""

    out.append(piece("-topleft", c, c, 0, 0, lambda x, y:
                     fillrect(x, y, c, c, ft) + _rect(x, y, c, 1, bd) + _rect(x, y, 1, c, bd)))
    out.append(piece("-topright", c, c, 1, 0, lambda x, y:
                     fillrect(x, y, c, c, ft) + _rect(x, y, c, 1, bd) + _rect(x + c - 1, y, 1, c, bd)))
    out.append(piece("-bottomleft", c, c, 2, 0, lambda x, y:
                     fillrect(x, y, c, c, fb) + _rect(x, y + c - 1, c, 1, bd) + _rect(x, y, 1, c, bd)))
    out.append(piece("-bottomright", c, c, 3, 0, lambda x, y:
                     fillrect(x, y, c, c, fb) + _rect(x, y + c - 1, c, 1, bd) + _rect(x + c - 1, y, 1, c, bd)))
    out.append(piece("-top", L, c, 0, 1, lambda x, y: fillrect(x, y, L, c, ft) + _rect(x, y, L, 1, bd)))
    out.append(piece("-bottom", L, c, 1, 1, lambda x, y: fillrect(x, y, L, c, fb) + _rect(x, y + c - 1, L, 1, bd)))
    out.append(piece("-left", c, L, 2, 1, lambda x, y: fillrect(x, y, c, L, grad) + _rect(x, y, 1, L, bd)))
    out.append(piece("-right", c, L, 3, 1, lambda x, y: fillrect(x, y, c, L, grad) + _rect(x + c - 1, y, 1, L, bd)))
    return out


# The shell bar's menu background (shell/src/bar.rs, draw_menu), itself a copy of the SDDM login
# theme's "glass floor": rgba(2,8,28,0.92) fill; a vertical glow rgba(80,140,225,0.10) at the top
# to rgba(60,150,255,0.30) at the bottom over it; a 1 px #3199c6 border at 0.6; and a 2 px rim on
# the top edge, a horizontal gradient rgba(150,185,230,0.20) -> rgba(190,215,245,0.55) at the
# middle -> rgba(150,185,230,0.25). Written as hex + opacity because Qt's SVG renderer (what
# Kvantum draws with) handles fill-opacity/stop-opacity, not rgba() colours.
GLASS = {"fill": ("#02081C", 0.92), "glow_top": ("#508CE1", 0.10), "glow_bottom": ("#3C96FF", 0.30),
         "border": ("#3199C6", 0.6), "rim_end_l": ("#96B9E6", 0.20), "rim_mid": ("#BED7F5", 0.55),
         "rim_end_r": ("#96B9E6", 0.25)}


def glass_menu_pieces(fam, x0, y0, c=None):
    """The "SDDM glass" menu background as a Kvantum frame family `fam` ("<fam>-normal" interior plus
    its 8 pieces), with the same chamfer as frame_pieces(): top-left and bottom-right cut, the
    triangle beyond each cut left empty (fully transparent). Each piece paints, in draw_menu()'s
    order: fill, glow, border, rim. Kvantum stretches the pieces independently, so the glow is
    the top colour in the three top pieces, the bottom colour in the three bottom pieces and a
    top-to-bottom gradient in left/right/interior (draw_menu's gradient spans the whole height;
    the difference is the frame's 14 px at each end). Every border is ONE shape per piece (an L or
    a diagonal band, not two overlapping rects) because at 0.6 opacity an overlap would show as a
    brighter pixel."""
    c, L, d = c or TOOLTIP_CHAMFER, 20, 1.4142
    pid = f"{fam}-normal"

    def shape(points, colour_op):
        colour, op = colour_op
        return (f'<polygon points="{" ".join(f"{px},{py}" for px, py in points)}" '
                f'fill="{colour}" fill-opacity="{op}"/>')

    def rect(x, y, w, h, fill, op=None):
        o = f' fill-opacity="{op}"' if op is not None else ""
        return f'<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="{fill}"{o}/>'

    def body(points, glow):
        """Fill plus glow over the same shape; glow is a (colour, opacity) or a gradient url."""
        g = shape(points, glow) if isinstance(glow, tuple) else \
            f'<polygon points="{" ".join(f"{px},{py}" for px, py in points)}" fill="{glow}"/>'
        return shape(points, GLASS["fill"]) + g

    def box(x, y, w, h):
        return [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]

    def piece(name, w, h, col, row, draw):
        ox, oy = x0 + col * 40, y0 + row * 40
        return (f'<g id="{pid}{name}"><rect x="{ox}" y="{oy}" width="{w}" height="{h}" fill="#000" '
                f'fill-opacity="0"/>{draw(ox, oy)}</g>')

    def stop(off, colour_op):
        return f'<stop offset="{off}" stop-color="{colour_op[0]}" stop-opacity="{colour_op[1]}"/>'

    glow, rim = f"url(#gr-{fam}-glow)", f"url(#gr-{fam}-rim)"
    top, bot, bd = GLASS["glow_top"], GLASS["glow_bottom"], GLASS["border"]
    out = [f'<linearGradient id="gr-{fam}-glow" x1="0" y1="0" x2="0" y2="1">'
           f'{stop(0, top)}{stop(1, bot)}</linearGradient>',
           f'<linearGradient id="gr-{fam}-rim" x1="0" y1="0" x2="1" y2="0">'
           f'{stop(0, GLASS["rim_end_l"])}{stop(0.5, GLASS["rim_mid"])}{stop(1, GLASS["rim_end_r"])}'
           f'</linearGradient>',
           f'<g id="{pid}">{body(box(x0, y0 - 40, L, L), glow)}</g>']
    out.append(piece("-topleft", c, c, 0, 0, lambda x, y:
                     body([(x + c, y), (x + c, y + c), (x, y + c)], top) +
                     shape([(x, y + c), (x + c, y), (x + c, y + d), (x + d, y + c)], bd)))
    out.append(piece("-topright", c, c, 1, 0, lambda x, y:
                     body(box(x, y, c, c), top) +
                     shape([(x, y), (x + c, y), (x + c, y + c), (x + c - 1, y + c), (x + c - 1, y + 1),
                            (x, y + 1)], bd) +
                     rect(x, y, c, 2, GLASS["rim_end_r"][0], GLASS["rim_end_r"][1])))
    out.append(piece("-bottomleft", c, c, 2, 0, lambda x, y:
                     body(box(x, y, c, c), bot) +
                     shape([(x, y), (x + 1, y), (x + 1, y + c - 1), (x + c, y + c - 1), (x + c, y + c),
                            (x, y + c)], bd)))
    out.append(piece("-bottomright", c, c, 3, 0, lambda x, y:
                     body([(x, y), (x + c, y), (x, y + c)], bot) +
                     shape([(x + c, y), (x, y + c), (x, y + c - d), (x + c - d, y)], bd)))
    out.append(piece("-top", L, c, 0, 1, lambda x, y:
                     body(box(x, y, L, c), top) + shape(box(x, y, L, 1), bd) + rect(x, y, L, 2, rim)))
    out.append(piece("-bottom", L, c, 1, 1, lambda x, y:
                     body(box(x, y, L, c), bot) + shape(box(x, y + c - 1, L, 1), bd)))
    out.append(piece("-left", c, L, 2, 1, lambda x, y:
                     body(box(x, y, c, L), glow) + shape(box(x, y, 1, L), bd)))
    out.append(piece("-right", c, L, 3, 1, lambda x, y:
                     body(box(x, y, c, L), glow) + shape(box(x + c - 1, y, 1, L), bd)))
    return out


def chamfer_svg(svg_text, t):
    """Replace KvFlat's button, tool button, line edit and frame elements with chamfered, gradient
    ones under the same ids, and add a gradient window background. Fails loudly if any reference
    inside the SVG is left dangling."""
    root = etree.fromstring(svg_text.encode("utf-8"))
    q = lambda tag: f"{{{SVG_NS}}}{tag}"
    href = f"{{{XLINK}}}href"

    def dangling(r):
        ids = {e.get("id") for e in r.iter() if e.get("id")}
        refs = set()
        for e in r.iter():
            if e.get(href, "").startswith("#"):
                refs.add(e.get(href)[1:])
            refs.update(re.findall(r"url\(#([^)]+)\)", e.get("style", "") + " " + e.get("fill", "")))
        return refs - ids

    before = dangling(root)
    removed = []
    for e in list(root.iter()):
        if e.get("id") and REPLACED.match(e.get("id")):
            removed.append(e.get("id"))
            if e.getparent() is not None:
                e.getparent().remove(e)
    combos = sorted({(m.group(1), m.group(2)) for m in map(REPLACED.match, removed)})
    spec = surfaces(t)

    # window-normal/dialog-normal: KvSimplicityDark already defines these (a flat fill and an
    # inconsistent separate gradient respectively) since [WindowTranslucent]/[DialogTranslucent]
    # already point interior.element at them - remove whichever exist so re-adding them below
    # doesn't collide, matching the same remove-then-recreate pattern as the chamfered families.
    # (KvFlat has neither id at all, so this is a no-op there.)
    window_removed = []
    for wid in ("window-normal", "dialog-normal"):
        e = root.find(f'.//*[@id="{wid}"]')
        if e is not None:
            window_removed.append(wid)
            if e.getparent() is not None:
                e.getparent().remove(e)
    removed += window_removed

    new_ids, x0, y0 = [], 20, 1400
    defs = root.find(q("defs"))
    if defs is None:
        defs = etree.SubElement(root, q("defs"))
        root.insert(0, defs)
    holder = etree.Element(q("g"))
    for i, (fam, state) in enumerate(combos):
        chunk = frame_pieces(fam, state, spec[fam][state], x0 + (i % 6) * 190, y0 + (i // 6) * 100)
        xml = f'<svg xmlns="{SVG_NS}" xmlns:xlink="{XLINK}">{"".join(chunk)}</svg>'
        for child in etree.fromstring(xml.encode()):
            (defs if child.tag == q("linearGradient") else holder).append(child)
    # "tooltip" isn't part of combos (nothing in the source SVG ever had id="tooltip-*" to find
    # and remove - see [ToolTip]'s own comment in kvantum() for why), so it needs generating
    # unconditionally here too, the same way window-normal/dialog-normal are below - continuing
    # the same placement grid one slot past wherever combos left off, so it can never collide.
    # Chamfered (frame_pieces, not frame_pieces_square): the black-tooltip regression that
    # looked like a transparent-corner compositing problem was actually [ToolTip]'s own
    # shadow/blur layer (tooltip_shadow_depth/tooltip_blur_radius, now disabled above) painting
    # black over the content - confirmed live by disabling just that, independently of the
    # corner shape. With the real cause fixed, the transparent chamfer corners render fine.
    tooltip_chunk = frame_pieces("tooltip", "normal", spec["tooltip"]["normal"],
                                  x0 + (len(combos) % 6) * 190, y0 + (len(combos) // 6) * 100,
                                  chamfer=TOOLTIP_CHAMFER)
    tooltip_xml = f'<svg xmlns="{SVG_NS}" xmlns:xlink="{XLINK}">{"".join(tooltip_chunk)}</svg>'
    for child in etree.fromstring(tooltip_xml.encode()):
        (defs if child.tag == q("linearGradient") else holder).append(child)
    # Window/dialog: two 40x40 tiles Kvantum stretches over each (same trick KvCyan uses), one
    # consistent gradient replacing KvSimplicityDark's own flat window fill and its separate,
    # differently-sourced dialog gradient. [WindowTranslucent]/[DialogTranslucent] already declare
    # interior.element=window/dialog pointing at these exact ids, so no kvconfig change is needed.
    defs.append(etree.fromstring(
        f'<linearGradient xmlns="{SVG_NS}" id="gr-window" x1="0" y1="0" x2="0" y2="1">'
        f'<stop offset="0" stop-color="{t["win_top"]}"/><stop offset="1" stop-color="{t["win_bottom"]}"/>'
        f'</linearGradient>'))
    holder.append(etree.fromstring(f'<rect xmlns="{SVG_NS}" id="window-normal" x="20" y="1300" width="40" '
                                   f'height="40" fill="url(#gr-window)"/>'))
    holder.append(etree.fromstring(f'<rect xmlns="{SVG_NS}" id="dialog-normal" x="70" y="1300" width="40" '
                                   f'height="40" fill="url(#gr-window)"/>'))
    for child in list(holder):
        root.append(child)
    root.set("height", str(int(float(root.get("height", "1230"))) + 1000))

    added = {e.get("id") for e in root.iter() if e.get("id")}
    missing = [i for i in removed if i not in added]
    left_over = dangling(root) - before
    if missing or left_over:
        raise SystemExit(f"chamfer_svg: {len(missing)} replaced ids not re-created {missing[:5]}, "
                         f"{len(left_over)} new dangling refs {sorted(left_over)[:5]}")
    return etree.tostring(root, xml_declaration=True, encoding="utf-8").decode("utf-8"), len(removed), len(combos)


def port_scrollbar_highlight(svg_text, t):
    """KvFlat only. KvFlat's own scrollbarslider art barely changes on hover - the handle body stays
    the same near-identical grey (#4b4b4b normal / #646464 focused) and only a thin ~2px inner stripe
    switches from grey to accent blue. KvSimplicityDark's own art instead shifts the whole handle to
    a distinct accent gradient on hover - a much more visible highlight, requested to be ported over.

    Confirmed from Kvantum's own CE_ScrollBarSlider source: with transient_scrollbar=true (set for
    both bases), it uses [ScrollbarTransientSlider] - not [ScrollbarSlider] - whenever that section
    declares a frame or interior. KvFlat's stock config gives it one (frame.element=ss), so KvFlat's
    *actually-rendered* slider is the separate "ss" family, never "scrollbarslider" at all regardless
    of what that family's art looks like. KvSimplicityDark has no [ScrollbarTransientSlider] section,
    so Kvantum falls back to [ScrollbarSlider] ("scrollbarslider") for it - which is why porting only
    "scrollbarslider" earlier had zero visible effect on KvFlat's live, transient-mode rendering.

    So this ports KvSimplicityDark's "scrollbarslider" art twice: once under its own ids (for
    non-transient contexts, or if transient_scrollbar is ever turned off) and once renamed to "ss"
    (for the transient path KvFlat actually uses day to day). Both reference the same recoloured
    gradient defs; only the shape ids differ."""
    map_hex, _ = make_mapper(t)
    simplicity = BASES[0]
    assert simplicity["name"] == "KvSimplicityDark"
    src = open(simplicity["path"] + simplicity["name"] + ".svg", encoding="utf-8").read()
    src_root = etree.fromstring(src.encode("utf-8"))
    q = lambda tag: f"{{{SVG_NS}}}{tag}"
    href = f"{{{XLINK}}}href"

    wanted = [e for e in src_root.iter() if (e.get("id") or "").startswith("scrollbarslider")]
    if not wanted:
        raise SystemExit("port_scrollbar_highlight: no scrollbarslider* ids found in KvSimplicityDark's SVG")

    grad_ids = set()
    for a in wanted:
        for e in a.iter():
            for attr in ("style", "fill"):
                grad_ids.update(re.findall(r"url\(#([^)]+)\)", e.get(attr, "")))
    seen, frontier, all_grads = set(), list(grad_ids), []
    while frontier:
        gid = frontier.pop()
        if gid in seen:
            continue
        seen.add(gid)
        ge = src_root.find(f'.//*[@id="{gid}"]')
        if ge is None:
            continue
        all_grads.append(ge)
        hrefval = ge.get(href, "")
        if hrefval.startswith("#"):
            frontier.append(hrefval[1:])

    wanted_xml = "".join(etree.tostring(e, encoding="unicode") for e in wanted)
    ss_xml = wanted_xml.replace("scrollbarslider", "ss")  # safe: no gradient id contains this substring
    frag_xml = (f'<svg xmlns="{SVG_NS}" xmlns:xlink="{XLINK}">'
                + "".join(etree.tostring(e, encoding="unicode") for e in all_grads)
                + wanted_xml + ss_xml + "</svg>")
    frag_xml = re.sub(r"#[0-9a-fA-F]{6}\b|#[0-9a-fA-F]{3}\b", lambda m: map_hex(m.group(0)), frag_xml)
    frag_root = etree.fromstring(frag_xml.encode("utf-8"))

    root = etree.fromstring(svg_text.encode("utf-8"))
    defs = root.find(q("defs"))
    if defs is None:
        defs = etree.SubElement(root, q("defs"))
        root.insert(0, defs)
    removed = 0
    for e in list(root.iter()):
        if (e.get("id") or "").startswith(("scrollbarslider", "ss-")) and e.getparent() is not None:
            e.getparent().remove(e)
            removed += 1
    for child in frag_root:
        (defs if child.tag == q("linearGradient") else root).append(child)

    added = {e.get("id") for e in root.iter() if e.get("id")}
    wanted_ids = {e.get("id") for e in wanted} | {e.get("id").replace("scrollbarslider", "ss") for e in wanted}
    if wanted_ids - added:
        raise SystemExit(f"port_scrollbar_highlight: ids not re-created {sorted(wanted_ids - added)[:5]}")
    return etree.tostring(root, xml_declaration=True, encoding="utf-8").decode("utf-8"), removed, len(wanted_ids)


def flatten_form_controls(svg_text):
    """Radio buttons, check boxes and the slider handle in KvSimplicityDark's own SVG are gradient-
    filled (linearGradient/radialGradient references) - noticeably glossier than Breeze's (and
    KvFlat's own) flat, single-colour convention for these specific controls. Requested: make them
    "based on default Breeze" instead. Every gradient this SVG uses on radio-*/checkbox-*/
    slidercursor-* elements has already been through the same hex recolour pass as everything else
    (make_mapper() remaps every literal #hex it finds, including inside <stop> elements), so its own
    first stop is already a correct, in-palette colour - flattening to that stop is a safe way to
    de-glossify without inventing new colour choices that might not match. Also squares off
    checkbox's rounded corner (rx=1 -> Breeze/KvFlat's own sharp corner) since that's the other
    concrete, low-risk "Breeze-ification" of these controls. Returns (new_svg, n_flattened)."""
    root = etree.fromstring(svg_text.encode("utf-8"))
    q = lambda tag: f"{{{SVG_NS}}}{tag}"
    href = f"{{{XLINK}}}href"
    gradients = {g.get("id"): g for g in root.iter() if g.get("id") and g.tag in (q("linearGradient"), q("radialGradient"))}

    def resolve_stop(gid, seen=()):
        """Many gradients here (e.g. radio-normal's) define no <stop> of their own - just an
        xlink:href to another gradient that holds them, for reuse across several elements with
        different gradientTransform/coordinates. Follow that chain to the real first stop."""
        if gid in seen or gid not in gradients:
            return None
        grad = gradients[gid]
        stops = [s for s in grad if s.tag == q("stop")]
        if stops:
            return stops[0].get("stop-color") or stops[0].get("style", "").split(
                "stop-color:")[-1].split(";")[0]
        ref = grad.get(href, "")
        if ref.startswith("#"):
            return resolve_stop(ref[1:], seen + (gid,))
        return None

    stop_color = {gid: resolve_stop(gid) for gid in gradients}
    stop_color = {k: v for k, v in stop_color.items() if v}

    n = 0
    target = re.compile(r"^(radio|checkbox|slidercursor)-")
    # radio-checked-normal etc. are a <g id="..."> wrapping an id-less <circle> for the checked
    # dot - matching only elements with their OWN matching id misses that dot entirely, so also
    # sweep every descendant of a matched <g>.
    to_flatten = []
    for el in root.iter():
        eid = el.get("id") or ""
        if target.match(eid):
            to_flatten.append(el)
            if el.tag == q("g"):
                to_flatten.extend(el.iter())
    for el in to_flatten:
        eid = el.get("id") or ""
        style = el.get("style", "")
        new_style = style
        for prop in ("fill", "stroke"):
            m = re.search(rf"{prop}:url\(#([^)]+)\)", new_style)
            if m and m.group(1) in stop_color:
                new_style = new_style.replace(m.group(0), f"{prop}:{stop_color[m.group(1)]}")
                n += 1
        if new_style != style:
            el.set("style", new_style)
        if eid.startswith("checkbox-") and el.get("rx"):
            del el.attrib["rx"]
            if "ry" in el.attrib:
                del el.attrib["ry"]
    return etree.tostring(root, xml_declaration=True, encoding="utf-8").decode("utf-8"), n


def set_keys(cfg, section, keys):
    """Set key=value lines inside one [section] of a kvconfig, adding any that are missing."""
    m = re.search(rf"^\[{re.escape(section)}\]\n((?:[^\[\n][^\n]*\n)*)", cfg, re.M)
    if not m:
        raise SystemExit(f"kvconfig has no [{section}]")
    body = m.group(1)
    for k, v in keys.items():
        if re.search(rf"^{re.escape(k)}=", body, re.M):
            body = re.sub(rf"^{re.escape(k)}=.*$", f"{k}={v}", body, flags=re.M)
        else:
            body += f"{k}={v}\n"
    return cfg[:m.start(1)] + body + cfg[m.end(1):]


def add_glass_menu(svg_text):
    """Add the "glassmenu" family (glass_menu_pieces) to a finished theme SVG: gradients into
    <defs>, pieces at the end, below everything chamfer_svg() placed (it grows the canvas by 1000
    px; these sit in that extra space, 200 px under the tooltip row)."""
    root = etree.fromstring(svg_text.encode("utf-8"))
    defs = root.find(f"{{{SVG_NS}}}defs")
    chunk = glass_menu_pieces("glassmenu", 20, int(float(root.get("height"))) - 200)
    for child in etree.fromstring(f'<svg xmlns="{SVG_NS}">{"".join(chunk)}</svg>'.encode()):
        (defs if child.tag == f"{{{SVG_NS}}}linearGradient" else root).append(child)
    return etree.tostring(root, xml_declaration=True, encoding="utf-8").decode("utf-8")


def kvantum(t, out_dir, base, glass=False):
    """One Kvantum theme. glass=True makes the "-SDDM" variant: identical except [Menu] is drawn
    with the SDDM/shell-bar glass background (add_glass_menu) instead of the "tooltip" family."""
    name = "MassEffect" + t["name"] + ("-SDDM" if glass else "") + base["suffix"]
    map_hex, stats = make_mapper(t)
    svg = open(base["path"] + base["name"] + ".svg", encoding="utf-8").read()
    svg = re.sub(r"#[0-9a-fA-F]{6}\b|#[0-9a-fA-F]{3}\b", lambda m: map_hex(m.group(0)), svg)
    svg, n_removed, n_states = chamfer_svg(svg, t)
    stats["chamfered"] = f"{n_removed} ids in {n_states} states"
    svg, n_flattened = flatten_form_controls(svg)
    stats["form controls flattened"] = n_flattened
    if base["name"] == "KvFlat":
        svg, n_scrollbar_removed, n_scrollbar_ids = port_scrollbar_highlight(svg, t)
        stats["scrollbar highlight ported from KvSimplicityDark"] = f"{n_scrollbar_removed} ids replaced, {n_scrollbar_ids} re-created"
    # KvSimplicityDark's stock SVG carries a "button-separator-normal" piece that is purely a
    # presence marker for Kvantum's C++ (Style::Style() calls themeRndr_->elementExists(frameSpec
    # .element + "-separator-normal") to decide joinedActiveTab_ - it never actually renders the
    # marker itself: it's an invisible opacity:0 10x10 placeholder in the source). Its existence,
    # combined with [%General] joined_inactive_tabs=true below, is what makes Simplicity's tabs
    # merge into one continuous bar with only the active tab highlighted, instead of each tab
    # rendering as its own separate boxed button. KvFlat has neither the flag nor any matching
    # "<element>-separator-normal" piece under its own native "tab" family, and now that [Tab]
    # points both bases at the shared "button" family (see the Tab fix above), the marker id it
    # needs is "button-separator-normal" specifically - add it (as the same inert placeholder,
    # verbatim) whenever it's missing, so both bases end up with identical joined-tab behaviour.
    if 'id="button-separator-normal"' not in svg:
        svg = svg.replace("</svg>", '<path style="opacity:0" id="button-separator-normal" '
                                     'd="m 55,485 h 10 v 10 H 55 Z"/></svg>', 1)
    if glass:
        svg = add_glass_menu(svg)
    cfg = open(base["path"] + base["name"] + ".kvconfig", encoding="utf-8").read()

    P = {k: rgb(v) for k, v in t.items() if isinstance(v, str) and v.startswith("#")}
    general = {
        "window.color": t["panel"], "base.color": t["view"], "alt.base.color": t["view_alt"],
        "button.color": t["panel2"], "light.color": hexs(mix(P["panel2"], P["line"], 0.6)),
        "mid.light.color": hexs(mix(P["panel2"], P["line"], 0.35)), "dark.color": t["bg"],
        "mid.color": hexs(mix(P["panel"], P["panel2"], 0.6)), "highlight.color": t["accent"],
        "inactive.highlight.color": t["accent_dim"], "text.color": t["ink"], "window.text.color": t["ink"],
        "button.text.color": t["ink"], "disabled.text.color": hexs(mix(P["muted"], P["panel"], 0.45)),
        "tooltip.text.color": t["ink"], "tooltip.base.color": t["panel2"],
        # QPalette::HighlightedText. Tried pointing this at t["ink"] to fix KPageListView (System
        # Settings' sidebar skips Kvantum's own per-widget ItemView text.press/toggle.color and falls
        # back to this role directly - confirmed from Kvantum's CE_ItemViewItem source, which only
        # applies its own text colours when the option's palette still equals the widget's default
        # one). Reverted: this role is also used for plain text selection (e.g. inside a line edit or
        # terminal), where the background is the bright solid accent, not ItemView's muted gradient -
        # measured contrast for ink-on-accent is 2.05:1 (me1) / 1.22:1 (me2), both failing badly
        # against the 4.5 minimum every other pair here holds to. on_accent-on-accent measures
        # 8.75:1 / 13.18:1. No fix found yet for the sidebar that doesn't break this.
        "highlight.text.color": t["on_accent"],
        "link.color": t["link"], "link.visited.color": t["visited"],
    }
    # This whole [GeneralColors] section gets replaced wholesale below, dropping every key not in
    # the `general` dict above - including KvSimplicityDark's own stock tooltip.base.color=black
    # (a literal CSS name, same class of gap as [TitleBar]'s text.normal.color=black fixed earlier,
    # except this key was simply never carried into `general` at all, dropping to whatever Kvantum's
    # own internal fallback for an unset "base" colour is - reported and confirmed as literal black
    # tooltip backgrounds in both bases). tooltip.text.color alone was set, tooltip.base.color never
    # was; added above, matching Colors:Tooltip's own BackgroundNormal (panel2) in color_scheme().
    body = "[GeneralColors]\n" + "\n".join(f"{k}={v}" for k, v in general.items()) + "\n"
    cfg = re.sub(r"\[GeneralColors\]\n(?:[^\[\n][^\n]*\n)*", lambda m: body, cfg, count=1)
    # KvFlat's stock [TitleBar] has text.normal.color=black - a literal CSS name, not a #hex, so
    # it slipped past both this substitution (white-only, until now) and the #hex sweep below,
    # surviving unconverted into a dark-on-dark, unreadable title. Catch bare "black" the same as
    # "white": both are the stock author's guess at a readable text colour for whatever background
    # they assumed, and t['ink'] is this theme's own correct answer to that regardless of which
    # literal they picked.
    cfg = re.sub(r"(text\.[a-z]+\.color)=(?:white|black)\b", lambda m: f"{m.group(1)}={t['ink']}", cfg)
    cfg = re.sub(r"#[0-9a-fA-F]{6}\b", lambda m: m.group(0) if m.group(0) in general.values() else map_hex(m.group(0)), cfg)
    cfg = cfg.replace("author=Tsu Jan", f"author=Tsu Jan ({base['name']}), recoloured for Mass Effect HUD")
    cfg = cfg.replace(base["comment"], f"comment={t['title']}: {base['name']} recoloured"
                                       + (", SDDM glass menus" if glass else ""))
    # KvFlat has a plain [Window] section that needs interior/interior.element set explicitly (it
    # isn't there by default). KvSimplicityDark has no [Window] at all - it uses
    # [WindowTranslucent]/[DialogTranslucent] instead, which already declare interior.element=
    # window/dialog on their own, so this would raise (set_keys requires the section to exist) if
    # run unconditionally. Only run it when [Window] is actually present.
    if re.search(r"^\[Window\]\n", cfg, re.M):
        cfg = set_keys(cfg, "Window", {"interior": "true", "interior.element": "window"})
    else:
        # KvSimplicityDark's stock [WindowTranslucent]/[DialogTranslucent] declare
        # interior.x/y.patternsize=128, which tells Kvantum to TILE the interior element in
        # 128x128 repeating blocks (meant for KvSimplicityDark's own "rough-glass texture" art,
        # a pattern that's supposed to repeat) instead of stretching it once across the whole
        # surface like KvFlat's plain [Window] (no patternsize key at all, confirmed that's what
        # gives KvFlat's own gr-window gradient its single smooth edge-to-edge look). Our
        # gr-window fill is a plain top-to-bottom gradient, not a texture - tiled every 128px it
        # would repeat in visible bands instead of blending smoothly. patternsize appears nowhere
        # else in this kvconfig (confirmed), so stripping it everywhere is equivalent to scoping
        # it to just these two sections.
        cfg = re.sub(r"^interior\.[xy]\.patternsize=.*\n", "", cfg, flags=re.M)
    # KvSimplicityDark's own [Menu] section (frame.element=menu, interior.element=menu) points at
    # SVG ids that don't exist anywhere in KvSimplicityDark.svg at all - confirmed directly (zero
    # matches for id="menu-normal*"), so every dropdown/combo-box popup (combo_menu=true routes
    # combo box popups through this same [Menu] styling) renders with no themed background,
    # showing through as plain grey. This is a gap in the upstream theme itself, not something this
    # project's chamfering touches (chamfer_svg() only rebuilds the button/tbutton/lineedit/common
    # id families) or something the dangling-reference guard in chamfer_svg() would catch (it checks
    # SVG-internal references, not kvconfig-key-to-SVG-id consistency).
    #
    # KvFlat has real, opaque menu-normal art of its own, so an earlier version of this fix only
    # repointed [Menu] to "common" when the base lacked native menu art, and separately gave KvFlat's
    # own native corners a straight chamfer cut in place of their original rounded one (see the now-
    # removed chamfer_native_menu_corners() in git history). That produced a chamfered but flat,
    # fully opaque popup - reported (with a live screenshot) as still visibly different from
    # Simplicity's translucent, blurred, gradient-filled one. Root cause: KvSimplicityDark's stock
    # [%General] enables popup_blurring/blur_translucent/menu_blur_radius/tooltip_blur_radius for its
    # popups - KvFlat's stock kvconfig has none of these keys at all (defaulting off), so its menu
    # was never going to look translucent or blurred no matter what its own art's corners looked
    # like. Given the whole *mechanism* needs to come from Simplicity, not just the shape, do the
    # same thing this project already did for tabs/toolbar-buttons/combo popups: sync it wholesale
    # rather than half-porting it. Repoint [Menu] at "common" - GenericFrame already uses that
    # family, it's fully chamfered and gradient-recoloured by the existing pipeline - unconditionally
    # on both bases now, and sync the blur/translucency flags below so KvFlat's "common"-based popup
    # actually renders translucent and blurred instead of transparent-with-nothing-behind-it (which
    # is what "common"'s intentionally-empty interior would look like without them).
    # frame.top/bottom/left/right must be EQUAL on all four sides for a chamfered corner to render
    # as a clean, undistorted 45-degree cut: Kvantum stretches that corner's SVG piece independently
    # per axis to whatever each side's frame.* declares (confirmed against its own rendering.cpp),
    # so any asymmetry between the declared sides warps the angle instead of just resizing it
    # uniformly. A previous version of this bump gave PanelButtonCommand/GenericFrame frame.left/
    # right a bigger value than frame.top/bottom - asymmetric, distorting every chamfered corner in
    # the theme. Since Kvantum stretches to whatever frame.* declares regardless of the source SVG
    # art's own native size, the DECLARED frame width is also what controls the chamfer cut's visual
    # size (the whole corner box is always chamfered edge to edge), not the CHAMFER constant used to
    # author the source art - so "a bigger chamfer" means a uniformly bigger frame.*, not a bigger
    # CHAMFER. CHAMFER_BUMP does that: uniform on all four sides, applied on top of each section's
    # own true KvSimplicityDark stock number, so corners stay undistorted at every step.
    #
    # The horizontal inset that was separately wanted lives in text.margin.left/right instead: text
    # position has no corner geometry to distort, so it can safely differ from top/bottom.
    CHAMFER_BUMP = 1
    FRAME_BUMP = 2
    # frame.element/interior.element="tooltip" (not "common"): "common" has no fill of its own by
    # design, relying entirely on KWin's blur-behind compositing to show anything in its interior -
    # confirmed live this project's blur-behind registration is unreliable for popups (the same
    # mechanism that painted [ToolTip] solid black, see its own comment below), and separately
    # reported here as the menu occasionally falling back to full transparency when blur lags or
    # never arrives. Reusing the "tooltip" family (same opaque navy gradient, same border, no
    # dependency on compositor blur ever landing) removes that dependency entirely. frame.* must
    # equal TOOLTIP_CHAMFER since it's literally the same SVG pieces being stretched.
    cfg = set_keys(cfg, "Menu", {"frame.element": "tooltip", "interior.element": "tooltip",
                                  **{f"frame.{side}": TOOLTIP_CHAMFER
                                     for side in ("top", "bottom", "left", "right")}})
    if glass:
        # Same frame size (glass_menu_pieces uses TOOLTIP_CHAMFER too), only the art changes.
        cfg = set_keys(cfg, "Menu", {"frame.element": "glassmenu", "interior.element": "glassmenu"})
    # Stock [Menu]'s own frame.top/bottom/left/right=3 is uniform (so not distorted the way
    # asymmetric values are - see below) but far smaller than "common" is built for elsewhere
    # (GenericFrame's own 4+CHAMFER_BUMP): the same 20x20 chamfer piece stretched down to a
    # 3px frame still keeps its 45-degree angle, but the diagonal cut ends up only ~1px, easy
    # to mistake for a plain rectangle. Matching GenericFrame's frame size makes the popup's
    # chamfer read the same as every other framed surface in the theme.
    # menu_blur_radius/menu_shadow_depth and tooltip_blur_radius/tooltip_shadow_depth are all 0:
    # both [Menu] and [ToolTip] now paint their own fully opaque gradient (the "tooltip" family)
    # instead of relying on KWin's blur-behind compositing for their interior. Confirmed live that
    # this compositing is unreliable for both popup types - for [ToolTip] it painted solid black
    # over the content; for [Menu] it was reported to intermittently fail entirely, falling back to
    # full transparency. Neither popup depends on it landing correctly anymore.
    # blur_translucent belongs in [Hacks], not [%General] - confirmed against stock
    # KvSimplicityDark.kvconfig and against Kvantum's own ThemeConfig.cpp, which reads it via
    # getValue(KSL("Hacks"), KSL("blur_translucent")). Putting it in [%General] (as before) meant
    # it was silently ignored - hspec_.blur_translucent stayed at its false default regardless.
    # popup_blurring=false: with it on, Kvantum asks KWin to blur behind every menu, tooltip and
    # combo popup (polishing.cpp, Style::polish -> blurHelper_->registerWidget). The blur region is
    # the popup's whole RECTANGLE (blurhelper.cpp, BlurHelper::blurRegion: with menu_blur_radius=0
    # and no shadow it returns widget->rect(), and update() turns a full rect into "blur all"), so
    # the triangle beyond each chamfered corner showed blurred desktop instead of the desktop
    # itself. Both popups paint their own fill now, so the blur was only ever visible in those
    # cut-off corners; turning it off changes nothing else. (Kvantum v1.1.9 sources.)
    cfg = set_keys(cfg, "%General", {"popup_blurring": "false",
                                      "menu_blur_radius": "0", "tooltip_blur_radius": "0",
                                      "menu_shadow_depth": "0", "tooltip_shadow_depth": "0"})
    cfg = set_keys(cfg, "Hacks", {"blur_translucent": "true"})
    # [ToolTip]'s stock config (both bases - confirmed identical) declares frame.element=tooltip
    # and interior.element=tooltip of its own, but neither base's SVG has ANY id="tooltip-normal*"
    # art at all (grepped both directly, zero matches) - a dangling kvconfig-to-SVG reference in
    # upstream Kvantum itself, the same bug class already found and fixed for [Menu] ->
    # "menu-normal" earlier in this project. With nothing to render, Kvantum paints nothing, and
    # nothing painted on a window surface that isn't real-compositor-translucent defaults to solid
    # black, confirmed live.
    #
    # Two earlier attempts at a fix both regressed live despite looking correct in an isolated
    # offscreen render (a real, recurring limitation of that test for this specific widget, not a
    # one-off): repointing frame.element at "common" and interior.element at "window" separately
    # mixed two independently-authored families - "window" is a single flat rect with no inset
    # logic, and painted after the frame (Kvantum's own PE_PanelTipLabel order), it covered the
    # border entirely. Repointing both at "button" instead (self-consistent, correct insets by
    # construction) fixed the border and chamfer in theory, but "button"'s own gradient is
    # panel2-grey, not the navy window gradient the tooltip looked right with - a visible
    # regression once actually live.
    #
    # Fix: a new, dedicated "tooltip" family (added to surfaces() and generated unconditionally
    # in chamfer_svg(), the same way window-normal/dialog-normal are) - same chamfer+border
    # construction as "button" (so the insets, corners and border are self-consistent, not
    # independently guessed at), but with the window background's own gradient colours instead of
    # button's, so it's not just *a* chamfered popup but the chamfered popup that actually matches
    # what the tooltip looked right with.
    cfg = set_keys(cfg, "ToolTip", {"frame.element": "tooltip", "interior.element": "tooltip",
                                     **{f"frame.{side}": TOOLTIP_CHAMFER
                                        for side in ("top", "bottom", "left", "right")}})
    # KvSimplicityDark's own stock [Tab] already points frame.element/interior.element at "button"
    # (not its own native art) - that's an upstream authoring choice this project never touched,
    # not something gen_theme.py added, which is why Simplicity's tabs already came out chamfered
    # and gradient-filled "for free". KvFlat's stock [Tab] instead points at its own separate,
    # untouched native "tab" family (confirmed real art exists under those ids, so chamfer_svg()
    # correctly left it alone - it's not part of the button/tbutton/lineedit/common REPLACED set),
    # so KvFlat's tabs stayed flat while every other chamfered-family surface (buttons, fields,
    # frames) got the new look. Force both bases onto "button" uniformly, matching Simplicity's own
    # existing (and already-validated) choice, rather than leaving it to whichever each stock
    # kvconfig's author happened to pick. KvFlat's own explicit frame.top/bottom=4 stay as they are
    # (harmless - they already equal PanelButtonCommand's own forced 3+CHAMFER_BUMP=4 below).
    cfg = set_keys(cfg, "Tab", {"frame.element": "button", "interior.element": "button"})
    # [MenuItem] (the selected/hovered row in a dropdown menu or combo popup) the same way:
    # force_menu_highlight() above used to hand-patch its native "menuitem" art's fill to a flat,
    # single accent hex - requested to be the gradient/chamfered "button" family instead (same
    # orange-to-darker-orange gradient already used for every pressed/toggled button and the active
    # tab), rather than a plain solid fill. Repointing frame.element/interior.element at "button"
    # (exactly [Tab]'s own precedent above) makes force_menu_highlight()'s hand-patch unnecessary -
    # "button-pressed"/"button-toggled" are already the correct accent gradient by construction, so
    # it's removed below instead of patched further. frame.top/bottom/left/right are left at each
    # base's own stock [MenuItem] number (2-3px, same as [Tab] leaves its own alone) - a bigger,
    # dedicated chamfer (MENUITEM_CHAMFER) was tried here, but Kvantum's own sizeCalculated()
    # (CT_MenuItem's source) computes row height as frame.top+bottom+text.margin.top+bottom directly,
    # so it grew every row's height, visibly shrinking how many items fit on screen (reported live).
    # A left/right-only asymmetric version avoided the height growth but distorted the corner into a
    # non-45-degree wedge (also tried, also reverted at the user's request) - reverted to the small
    # stock size instead: this is the one combination with no new trade-off, at the cost of the
    # chamfer reading as subtle again on menu item rows specifically.
    cfg = set_keys(cfg, "MenuItem", {"frame.element": "button", "interior.element": "button"})
    # Simplicity's stock [%General] has three tab-bar behaviour flags that together produce its
    # "merged into one bar, only the active tab highlighted" look - KvFlat's stock values (or
    # absence of a value, defaulting false) produce its "every tab individually boxed" look instead:
    #   joined_inactive_tabs=true (+ the button-separator-normal marker added to the SVG above) -
    #     lets Kvantum draw adjacent inactive tabs without a separating box between them.
    #   attach_active_tab=false - KvFlat had this *true*, which (per Kvantum.cpp's
    #     PE_FrameTabBarBase handling) cuts a gap in the tab-bar's base line under the selected
    #     tab so it visually detaches from the frame below; false draws that line uninterrupted,
    #     which is what actually gives Simplicity's active tab its seamless, merged connection to
    #     the pane beneath it - the opposite of what the flag's name suggests at a glance.
    #   embedded_tabs=true - KvFlat lacks this key entirely (defaults false).
    # A fourth flag, group_toolbar_buttons, is the same idea applied to toolbar buttons instead of
    # tabs: Simplicity has it true, KvFlat false. Confirmed with an isolated QToolBar+QToolButton
    # (autoRaise) harness: Simplicity draws one continuous chamfered border around the whole group
    # of adjacent toolbar buttons, always present; KvFlat drew no border at all in the unhovered
    # state (matching the reported "buttons only show on hover" symptom). Flipping just this one
    # key on KvFlat reproduced Simplicity's always-present grouped border exactly.
    # A fifth flag, combo_menu, routes QComboBox popups through [Menu]/[MenuItem] styling (Simplicity
    # has it true) instead of the default [ItemView]/QListView path KvFlat falls back to without it.
    # ItemView's own highlight/text colours already happened to be correct independently (verified
    # with an offscreen QComboBox harness - no actual bug there), but this is still the same class of
    # base divergence as the other four: sync it so KvFlat's combo popups go through the identical
    # code path as Simplicity's, not just a different path that happens to look similar.
    # Force all five onto KvFlat's values, verbatim, rather than guessing which one matters from
    # the name alone - confirmed empirically with the offscreen kvantummanager/QToolBar/QComboBox
    # harnesses that each addition was necessary; joined_inactive_tabs alone was not sufficient by
    # itself.
    cfg = set_keys(cfg, "%General", {"joined_inactive_tabs": "true", "attach_active_tab": "false",
                                      "embedded_tabs": "true", "group_toolbar_buttons": "true",
                                      "combo_menu": "true"})
    cfg = set_keys(cfg, "PanelButtonCommand",
                    {f"frame.{side}": 3 + CHAMFER_BUMP for side in ("top", "bottom", "left", "right")})
    cfg = set_keys(cfg, "GenericFrame",
                    {f"frame.{side}": 4 + CHAMFER_BUMP for side in ("top", "bottom", "left", "right")})
    # PanelButtonCommand's own text.margin.* (KvSimplicityDark: 3) is what IndicatorSpinBox,
    # ToolboxTab, etc. inherit too, since none of them override it themselves. Left/right only -
    # top/bottom stay off this bump, matching the correct (undistorted-height) frame above.
    cfg = set_keys(cfg, "PanelButtonCommand",
                    {"text.margin.left": 3 + FRAME_BUMP, "text.margin.right": 3 + FRAME_BUMP})
    # IndicatorSpinBox declares its own explicit frame.* (KvSimplicityDark: 3, uniform already).
    cfg = set_keys(cfg, "IndicatorSpinBox",
                    {f"frame.{side}": 3 + CHAMFER_BUMP for side in ("top", "bottom", "left", "right")})
    # LineEdit declares its own explicit text.margin.left/right (KvSimplicityDark: 2) and has no
    # top/bottom variant to worry about.
    cfg = set_keys(cfg, "LineEdit", {"text.margin.left": 2 + FRAME_BUMP, "text.margin.right": 2 + FRAME_BUMP})
    # Text on the strong fills: pressed buttons and selected list rows are accent-coloured (dark text);
    # menu hover uses the focus family (light text, already set by the recolour).
    # text.focus.color isn't touched by the white/black substitution above (each base's stock
    # value there is an arbitrary hex, not a named colour) - left alone, Simplicity's hover text
    # lands on a peachy accent-adjacent tone (#FDC8A0) while KvFlat's lands on blue (#41B0E8),
    # same semantic state rendered as two different hues for no reason. t["focus"] is already this
    # theme's own colour for exactly this state everywhere else (DecorationFocus, LineEdit's
    # focused border, ...), so use it here too.
    cfg = set_keys(cfg, "PanelButtonCommand", {"text.press.color": t["on_accent"], "text.toggle.color": t["ink"],
                                                "text.focus.color": t["focus"]})
    cfg = set_keys(cfg, "PanelButtonTool", {"text.press.color": t["on_accent"], "text.toggle.color": t["ink"]})
    # text.press.color=ink (not on_accent): KvSimplicityDark's own stock [ItemView] already declares
    # text.press.color=white/text.toggle.color=white, which the white/black substitution above turns
    # into t["ink"] automatically - confirmed live as the correct, readable choice. KvFlat's stock
    # [ItemView] has neither key at all, so it fell through to this override instead, which forced
    # on_accent (dark) - wrong next to this family's actual fill, reported as unreadable black text.
    # Matching Simplicity's own already-correct choice directly, for both text.press.color and
    # text.toggle.color, rather than guessing a separate value.
    cfg = set_keys(cfg, "ItemView", {"text.press.color": t["ink"], "text.toggle.color": t["ink"]})
    # Same repoint as [Tab] and [MenuItem] above: QListView/QTreeView's selected-row highlight (e.g.
    # Dolphin's Places panel, System Settings' sidebar, wherever it's a native QWidget item view
    # rather than a QML/Kirigami one - the latter doesn't go through Kvantum's SVG art at all, so
    # this won't reach a Kirigami-based sidebar) was native "itemview" flat art, now "button"'s own
    # gradient, matching the same request already applied to menus and tabs.
    cfg = set_keys(cfg, "ItemView", {"frame.element": "button", "interior.element": "button"})
    # The same bug (ItemView above, and Kvantum Manager's own QToolBox section headers reported live -
    # [ToolboxTab]) traced to a systemic gap, not a one-off: "inherits=PanelButtonCommand" does NOT
    # actually propagate PanelButtonCommand's own text.normal.color to whatever inherits it, and
    # KvSimplicityDark's stock author evidently knew this - they explicitly re-declare
    # text.normal.color on every section that needs it, never relying on inheritance for it.
    # Comparing both stock configs confirms exactly which sections KvSimplicityDark re-declares it on
    # that KvFlat's stock never does (CheckBox, Dock, DockTitle, GroupBox, IndicatorSpinBox, ItemView,
    # Menu, MenuBarItem, MenuItem, Progressbar, RadioButton, Tab, Toolbar, ToolboxTab) - those sections'
    # *unselected/normal* state text fell back to Kvantum's own unset-colour default (dark, unreadable
    # on this theme's dark backgrounds) on KvFlat only. Setting it explicitly on all of them, on both
    # bases uniformly (harmless where it's already correct via inheritance or a stock override).
    for section in ("CheckBox", "Dock", "DockTitle", "GroupBox", "IndicatorSpinBox", "ItemView", "Menu",
                     "MenuBarItem", "MenuItem", "Progressbar", "RadioButton", "Tab", "Toolbar", "ToolboxTab"):
        cfg = set_keys(cfg, section, {"text.normal.color": t["ink"]})
    # [ToolboxTab]'s *own* bug, found by tracing live pixels back to source: Kvantum Manager's
    # collapsed QToolBox section headers measured exactly on_accent (#060D18) - not some unset
    # fallback, but genuinely PanelButtonCommand's own text.press.color, correctly inherited. The
    # real problem is CE_ToolBoxTabShape (Kvantum.cpp) paints a plain palette.mid()-derived trapezoid
    # for every tab, never the "button" family's own bright accent fill its pressed-state text colour
    # assumes - QToolBox's *collapsed* tabs render with State_Sunken/State_On set (Qt's own "pressed
    # outline" tab-shape metaphor), which maps to Kvantum's "pressed" text colour, landing dark text
    # on a background that's never actually bright. KvSimplicityDark's stock author clearly hit this
    # too - its own [ToolboxTab] explicitly sets text.press.color=white, not just text.normal.color.
    cfg = set_keys(cfg, "ToolboxTab", {"text.press.color": t["ink"]})
    if base["name"] == "KvFlat":
        # Matches port_scrollbar_highlight() above: KvFlat's stock [ScrollbarSlider] declares
        # interior.element=scrollbarslider, pointing at a standalone "scrollbarslider-normal"/
        # "-focused"/"-pressed" rect - but that rect doesn't exist in KvSimplicityDark's own art
        # (its handle is built entirely from frame pieces, no separate interior fill), and the SVG
        # swap above means it no longer exists under this id at all. Left as interior.element, this
        # would be a dangling reference - the same bug class already found and fixed for [Menu] and
        # [ToolTip]. interior=false and frame.expansion=0 mirror KvSimplicityDark's own stock
        # [ScrollbarSlider] exactly, since it's now this theme's art being stretched.
        cfg = set_keys(cfg, "ScrollbarSlider", {"interior": "false", "frame.expansion": "0",
                                                 **{f"frame.{side}": 6
                                                    for side in ("top", "bottom", "left", "right")}})
        cfg = re.sub(r"^interior\.element=scrollbarslider\n", "", cfg, flags=re.M)
    d = os.path.join(out_dir, "Kvantum", name)
    os.makedirs(d, exist_ok=True)
    open(os.path.join(d, name + ".svg"), "w", encoding="utf-8").write(svg)
    open(os.path.join(d, name + ".kvconfig"), "w", encoding="utf-8").write(cfg)
    return name, stats


def main():
    out = sys.argv[1]
    install = "--install" in sys.argv
    os.makedirs(os.path.join(out, "color-schemes"), exist_ok=True)
    failed = False
    for key, t in THEMES.items():
        cs = os.path.join(out, "color-schemes", f"MassEffect{t['name']}.colors")
        open(cs, "w", encoding="utf-8").write(color_scheme(t))
        # Citadel also gets an "-SDDM" variant per base (glass menus, see kvantum()); the SDDM
        # glass colours are Citadel's blue, so Omega has none.
        for base, glass in [(b, g) for b in BASES for g in ((False, True) if key == "me1" else (False,))]:
            name, stats = kvantum(t, out, base, glass)
            print(f"{t['title']} ({base['name']}): color scheme + Kvantum '{name}'; SVG colors remapped {stats}")
            for label, ratio, need in check_contrast(t):
                ok = ratio >= need
                failed |= not ok
                print(f"   {'ok ' if ok else 'LOW'} {ratio:5.2f}:1 (need {need})  {label}")
            if install:
                home = os.path.expanduser("~")
                os.makedirs(f"{home}/.local/share/color-schemes", exist_ok=True)
                shutil.copyfile(cs, f"{home}/.local/share/color-schemes/MassEffect{t['name']}.colors")
                dst = f"{home}/.config/Kvantum/{name}"
                shutil.copytree(os.path.join(out, "Kvantum", name), dst, dirs_exist_ok=True)
                print(f"   installed -> ~/.local/share/color-schemes and ~/.config/Kvantum/{name} (nothing activated)")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
