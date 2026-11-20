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


# ================================================================== ME1 game-accurate Kvantum variant
# "MassEffectCitadel-ME1" (KvSimplicityDark base) and "MassEffectCitadel-ME1-KvFlat": built from values
# measured in the original Mass Effect 1 UI (Flash movies: PCOptions, Codex, Inventory, WindowPop, ...),
# NOT from the HUD palette above. Nothing here touches the existing themes. Rules, by owner's decision:
#  * fills, gradients, rims and corner cuts are the game's own (ME1 never rounds a corner: only 45 degree cuts);
#  * hover/focus is ORANGE, selected/checked is PALE CYAN (the game's two states);
#  * the 4.5:1 text rule is kept for TEXT only: a game text colour that fails on its game background is
#    lightened (towards white, in 1 % steps) until it passes, and every bump is printed (me1_text_colors()).
# Game fills are translucent radials (an ellipse much wider than the widget, so across a widget they act as
# a horizontal ramp: dark core, lighter ends). Kvantum stretches 9-slice pieces, so the ramp is a horizontal
# linear gradient on the top/bottom/interior pieces and the end colour on the left/right/corner pieces.
RAD_INNER, RAD_OUTER = 0.217, 0.373   # radial #753002 @0.584 of u=345 on a 926.5 wide bar -> fractions of width
ME1_GROUND = [((0x0C, 0x2C, 0x41), 0.30), ((0x4A, 0xD0, 0xDF), 0.22)]   # panel gradient, top -> bottom, over black
ME1_TOK = {
    "ink": "#CCFFFF", "white": "#FFFFFF", "muted": "#99CCCC", "rim": "#3199C6", "orange": "#FF9142",
    "orange_rim": "#FF9C5B", "cyan_text": "#99FFFF", "cyan_rim": "#93C4E3", "cyan_fill": "#53AFD7",
    "view": "#0C2434", "view_alt": "#133F52", "disabled": "#666666",
}


def _hex_rgb(h):
    return rgb(h)


def _hramp(c0, a0, c1, a1, inner=RAD_INNER, outer=RAD_OUTER):
    """Symmetric horizontal ramp for a radial: c0 in the core, c1 beyond `outer` (fractions of width)."""
    lo, hi = 0.5 - outer, 0.5 + outer
    return [(0.0, c1, a1), (lo, c1, a1), (0.5 - inner, c0, a0), (0.5 + inner, c0, a0), (hi, c1, a1), (1.0, c1, a1)]


def _solid(c, a=1.0):
    return [(0.0, c, a), (1.0, c, a)]


def _at(stops, off):
    """Colour and alpha of a gradient at offset `off` (linear interpolation, clamped)."""
    for (o0, c0, a0), (o1, c1, a1) in zip(stops, stops[1:]):
        if o0 <= off <= o1:
            k = (off - o0) / (o1 - o0) if o1 > o0 else 0
            return mix(rgb(c0), rgb(c1), k), a0 + (a1 - a0) * k
    return rgb(stops[-1][1]), stops[-1][2]


def _over(fg, a, bg):
    return tuple(fg[i] * a + bg[i] * (1 - a) for i in range(3))


def me1_ground():
    """Window ground, top and bottom, as opaque colours (the panel gradient over black)."""
    return [_over(c, a, (0, 0, 0)) for c, a in ME1_GROUND]


def me1_specs():
    """{family: {state: spec}}. spec keys: c (frame/piece size), cuts {corner: size}, orient 'h'|'v',
    stops [(off, colour, alpha)] or None (no fill), under (opaque colour beneath the fill), capl/capr
    (vertical stops for the left/right end caps), border (colour, alpha, width) or None, bsides (which
    edges carry the border), glow (colour, alpha) on top/bottom edges, mult (alpha multiplier)."""
    T = ME1_TOK

    def S(**kw):
        d = dict(c=4, cuts={}, orient="h", stops=None, under=None, capl=None, capr=None, border=None,
                 bsides="tblr", glow=None, mult=1.0)
        d.update(kw)
        return d

    def disabled(s):
        return dict(s, mult=0.398)

    # Push button (PCOptions DefaultBTN): square; body #184a6b -> #237193, 1 px #3199c6, lighter end caps.
    capl = [(0, "#287FA9", 1), (1, "#2B88B0", 1)]     # r*.398+29 g*.398+92 b*.398+119 of #1c577d -> #226e8f
    capr = [(0, "#236B92", 1), (1, "#277B9F", 1)]     # r*.699+15 g*.699+46 b*.699+59 of the same
    hov_caps = [(0, T["orange"], 1), (1, T["orange"], 1)]
    sel_caps = [(0, "#479BD1", 1), (1, "#BCDFED", 1)]
    hover_body = _hramp("#753002", .502, "#DC671B", .573)
    sel_body = _hramp("#2C82BA", .502, "#53AFD7", .573)
    b_norm = S(stops=_hramp("#184A6B", 1, "#237193", 1), border=(T["rim"], 1, 1), capl=capl, capr=capr)
    button = {"normal": b_norm,
              "focused": S(stops=hover_body, border=(T["orange"], 1, 1), capl=hov_caps, capr=hov_caps),
              "pressed": S(stops=_hramp("#1E5B84", 1, "#2B8AB3", 1), border=(T["rim"], 1, 1), capl=capl, capr=capr),
              "toggled": S(stops=sel_body, border=(T["cyan_rim"], 1, 1), capl=sel_caps, capr=sel_caps),
              "disabled": disabled(b_norm)}
    # Tool button (PCInventory category tab).
    t_sel = S(stops=_hramp("#54899B", .4, "#92B9C2", 1), border=("#B5EFF5", 1, 1))
    tbutton = {"normal": S(stops=_solid("#194C65"), border=("#288DBA", 1, 1)),
               "focused": S(stops=hover_body, border=(T["orange_rim"], 1, 1)),
               "pressed": t_sel, "toggled": t_sel,
               "disabled": S(stops=_solid("#666666", .6), border=("#999999", 1, 1))}
    # Value field (PCOptions primaryCustom): body radial #174868 a.502 -> #226e8f a.573, 2 px outline, 7 px caps.
    f_body = _hramp("#174868", .502, "#226E8F", .573)
    f_cap = [(0, "#246997", .82), (1, "#84C6E1", 1)]
    f_hov = [(0, T["orange"], 1), (1, "#FFCC00", 1)]
    f_norm = S(stops=f_body, border=(T["rim"], 1, 2), capl=f_cap, capr=f_cap)
    # DEVIATION: the game's hovered field is solid orange (#733206 -> #e6941a) which no text colour can read on;
    # the fill stays the normal one and the orange rim + caps carry the hover.
    f_foc = S(stops=f_body, border=(T["orange"], 1, 2), capl=f_hov, capr=f_hov)
    sel_cap = [(0, "#54899B", 1), (1, "#92B9C2", 1)]
    lineedit = {"normal": f_norm, "focused": f_foc, "pressed": f_foc,
                "toggled": S(stops=f_body, border=(T["cyan_rim"], 1, 2), capl=sel_cap, capr=sel_cap),
                "disabled": disabled(f_norm)}
    # Frames: Inventory plate rim 1 px #4471b3 a.60; BL cut (Record panel).
    c_norm = S(c=5, cuts={"bl": 5}, border=("#4471B3", .60, 1))
    common = {"normal": c_norm, "focused": dict(c_norm, border=(T["orange"], .8, 1))}
    plate = [(0, "#243760", .90), (.09, "#243760", .48), (.443, "#243760", .48), (1, "#3D65A0", .80)]
    g = S(c=6, cuts={"bl": 6}, orient="v", stops=plate, border=("#4471B3", .60, 1))
    group = {"normal": g}
    tframe = {"normal": S(c=4, border=("#4471B3", .60, 1))}
    # Codex tabs: TL lead-in slant (27 of 41-49 high), TR 6; lighter slanted end cap on the left.
    tab = lambda stops, cap, **kw: S(c=8, cuts={"tl": 8, "tr": 3}, orient="v", stops=stops, capl=cap, **kw)
    t_n = tab([(0, "#2E95C0", .573), (1, "#184867", .612)], [(0, "#84C6E1", 1), (1, "#246997", 1)])
    t_h = tab([(0, "#E6941A", .89), (1, "#713006", .78)], [(0, "#FEDC56", 1), (1, "#FF9900", 1)])
    t_s = tab([(0, "#345D70", 1), (1, "#54899B", 1)], [(0, "#92B9C2", 1), (1, "#54899B", 1)])
    ctab = {"normal": t_n, "focused": t_h, "pressed": t_s, "toggled": t_s, "disabled": disabled(t_n)}
    # Selection bar (MainMenu shape 41: TL+BR cuts). Cut = frame size, so it is small (see README).
    bar = S(c=5, cuts={"tl": 5, "br": 5}, stops=hover_body, border=(T["orange_rim"], 1, 1))
    menuitem = {"normal": S(c=5, cuts={"tl": 5, "br": 5}), "focused": bar, "pressed": bar, "toggled": bar,
                "disabled": S(c=5, cuts={"tl": 5, "br": 5})}
    # Codex list rows: hover #dc671b a.502 + 1 px #ff9900; selected #49a3c5 a.502 + 1 px #99ffff; BL+BR cuts.
    rc = {"bl": 3, "br": 3}
    r_sel = S(c=3, cuts=rc, stops=_solid("#49A3C5", .502), border=(T["cyan_text"], 1, 1))
    itemview = {"normal": S(c=3, cuts=rc),
                "focused": S(c=3, cuts=rc, stops=_solid("#DC671B", .502), border=("#FF9900", 1, 1)),
                "pressed": r_sel, "toggled": r_sel, "disabled": S(c=3, cuts=rc)}
    # Panel (PCOptions info panel): #0c2c41 a.30 top -> #4ad0df a.22 bottom over black, rim #5bccE8 a.70, BR cut.
    ground = [(0, "#0C2C41", .30), (1, "#4AD0DF", .22)]
    menu = {"normal": S(c=14, cuts={"br": 14}, orient="v", stops=ground, under="#000000", border=("#5BCCE8", .70, 1))}
    hd = S(c=4, cuts={"br": 4}, orient="v", stops=ground, under="#000000", border=("#5BCCE8", .70, 1))
    header = {"normal": hd, "focused": dict(hd, border=(T["orange"], .9, 1)), "pressed": dict(hd, border=(T["cyan_rim"], 1, 1)),
              "toggled": dict(hd, border=(T["cyan_rim"], 1, 1))}
    # Tutorial band: #020d44 a.85, 1 px #a5d7de a.85 top and bottom only, ~7 px glow #6379d6 a.10; square.
    tooltip = {"normal": S(c=6, stops=_solid("#020D44", .85), border=("#A5D7DE", .85, 1), bsides="tb",
                           glow=("#6379D6", .10))}
    # Scrollbar: track solid #36598d with all four corners cut (pointed ends); thumb #66ccff a.729, square.
    sgroove = {"normal": S(c=6, cuts={"tl": 6, "tr": 6, "bl": 6, "br": 6}, stops=_solid("#36598D"))}
    sthumb = {"normal": S(c=2, stops=_solid("#66CCFF", .729)), "focused": S(c=2, stops=_solid("#FFA800", .83)),
              "pressed": S(c=2, stops=_solid("#99FFFF")), "toggled": S(c=2, stops=_solid("#99FFFF")),
              "disabled": S(c=2, stops=_solid("#66CCFF", .729), mult=.398)}
    # Slider track: 1 px #ff9142 a.498 + fill a.20, sprite alpha .75 (unfocused rows are tinted #3199c6).
    sl = lambda col: S(c=3, stops=_solid(col, .20 * .75), border=(col, .498 * .75, 1))
    slider = {"normal": sl(T["rim"]), "focused": sl(T["orange"]), "pressed": sl(T["orange"]),
              "toggled": S(c=3, stops=_solid(T["cyan_fill"], .45), border=(T["cyan_rim"], .75, 1))}
    # Stat bar: track #012343 a.60 with a 2 px #818ba4 a.486 outline.
    pr = S(c=3, stops=_solid("#012343", .60), border=("#818BA4", .486, 2))
    progress = {"normal": pr, "disabled": dict(pr, mult=.5)}
    return {"button": button, "tbutton": tbutton, "lineedit": lineedit, "common": common, "group": group,
            "tframe": tframe, "ctab": ctab, "menuitem": menuitem, "itemview": itemview, "menu": menu,
            "header": header, "tooltip": tooltip, "sgroove": sgroove, "sthumb": sthumb, "slider": slider,
            "progress": progress}


def me1_frame(fam, state, sp, x0, y0):
    """Interior plus 8 pieces of one family/state (same grid and ids as frame_pieces()), from a spec of
    me1_specs(). Returns SVG fragments; gradients first."""
    c, L, cuts, bs = sp["c"], 20, sp["cuts"], sp["bsides"]
    mult, stops, orient = sp["mult"], sp["stops"], sp["orient"]
    pid = f"{fam}-{state}"
    out, defs_n = [], []

    def stops_xml(st):
        return "".join(f'<stop offset="{o:g}" stop-color="{col}" stop-opacity="{a * mult:g}"/>' for o, col, a in st)

    def lg(gid, st, vertical):
        xy = 'x1="0" y1="0" x2="0" y2="1"' if vertical else 'x1="0" y1="0" x2="1" y2="0"'
        out.append(f'<linearGradient id="{gid}" {xy}>{stops_xml(st)}</linearGradient>')

    main_g = f"gr-{pid}"
    if stops:
        lg(main_g, stops, orient == "v")
    capg = {}
    for side, st in (("l", sp["capl"]), ("r", sp["capr"])):
        if st:
            capg[side] = (f"gr-{pid}-cap{side}", st)
            lg(f"gr-{pid}-cap{side}", st, True)
    if sp["glow"]:
        gc, ga = sp["glow"]
        lg(f"gr-{pid}-glowt", [(0, gc, ga), (1, gc, 0)], True)
        lg(f"gr-{pid}-glowb", [(0, gc, 0), (1, gc, ga)], True)

    def solid_attr(col, a):
        return f'fill="{col}" fill-opacity="{a * mult:g}"'

    def fill_attr(role):
        """role: 'int' (gradient), 'tl' ... 'br', 'top', 'bottom', 'left', 'right'."""
        col = role
        side = "l" if role in ("tl", "bl", "left") else ("r" if role in ("tr", "br", "right") else None)
        ends = {"tl": 0, "tr": 0, "top": 0, "bl": -1, "br": -1, "bottom": -1}
        if side in capg:
            gid, st = capg[side]
            if role in ("left", "right"):
                return f'fill="url(#{gid})"'
            _, cc, ca = st[0] if role in ("tl", "tr") else st[-1]
            return solid_attr(cc, ca)
        if not stops:
            return None
        if orient == "v":
            if role in ("int", "left", "right"):
                return f'fill="url(#{main_g})"'
            _, cc, ca = stops[0] if role in ("tl", "tr", "top") else stops[-1]
            return solid_attr(cc, ca)
        if role in ("int", "top", "bottom"):
            return f'fill="url(#{main_g})"'
        _, cc, ca = stops[0] if side == "l" else stops[-1]
        return solid_attr(cc, ca)

    def poly(pts, attr):
        return f'<polygon points="{" ".join(f"{px:g},{py:g}" for px, py in pts)}" fill-rule="nonzero" {attr}/>' if attr else ""

    def shape(pts, role):
        s = poly(pts, f'fill="{sp["under"]}"') if sp["under"] else ""
        return s + poly(pts, fill_attr(role))

    def bpoly(pts):
        if not sp["border"]:
            return ""
        col, a, w = sp["border"]
        return poly(pts, f'fill="{col}" fill-opacity="{a * mult:g}"')

    def box(x, y, w, h):
        return [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]

    bw = sp["border"][2] if sp["border"] else 0
    d = bw * 1.4142

    def corner(role, hflip, vflip, has_h, has_v):
        k = cuts.get(role, 0)
        f = lambda pts: [((c - px) if hflip else px, (c - py) if vflip else py) for px, py in pts]
        if k:
            kk = min(k, c)
            fill = [(kk, 0), (c, 0), (c, c), (0, c), (0, kk)] if kk < c else [(c, 0), (c, c), (0, c)]
        else:
            fill = box(0, 0, c, c)
        if not bw:
            brd = []
        elif has_h and has_v:
            if k and kk < c:
                brd = [(0, c), (0, kk), (kk, 0), (c, 0), (c, bw), (kk + d - bw, bw), (bw, kk + d - bw), (bw, c)]
            elif k:
                brd = [(0, c), (c, 0), (c, d), (d, c)]
            else:
                brd = [(0, 0), (c, 0), (c, bw), (bw, bw), (bw, c), (0, c)]
        elif has_h:
            brd = box(0, 0, c, bw)
        elif has_v:
            brd = box(0, 0, bw, c)
        else:
            brd = []
        return f(fill), f(brd) if brd else []

    def glow_rect(w, h, top):
        if not sp["glow"]:
            return ""
        g = f'url(#gr-{pid}-glow{"t" if top else "b"})'
        y = bw if top else 0
        return f'<rect x="0" y="{y}" width="{w}" height="{c - bw}" fill="{g}"/>'

    def grp(name, w, h, col, row, inner):
        ox, oy = x0 + col * 40, y0 + row * 40
        # inner is built in local coordinates; wrap in a translate so every piece sits at its grid cell
        return (f'<g id="{pid}{name}"><rect x="{ox}" y="{oy}" width="{w}" height="{h}" fill="#000" fill-opacity="0"/>'
                f'<g transform="translate({ox},{oy})">{inner}</g></g>')

    t_on, b_on, l_on, r_on = "t" in bs, "b" in bs, "l" in bs, "r" in bs
    # interior
    inner_fill = ""
    if sp["under"]:
        inner_fill += _rect(0, 0, L, L, sp["under"])
    if stops:
        inner_fill += f'<rect x="0" y="0" width="{L}" height="{L}" fill="url(#{main_g})"/>'
    else:
        inner_fill = f'<rect x="0" y="0" width="{L}" height="{L}" fill="#000" fill-opacity="0"/>'
    out.append(f'<g id="{pid}"><g transform="translate({x0},{y0 - 40})">{inner_fill}</g></g>')
    # the interior's own box for bounds: Qt takes the group's bbox, which the transparent rect inside fixes
    out[-1] = out[-1].replace(f'<g transform="translate({x0},{y0 - 40})">',
                              f'<rect x="{x0}" y="{y0 - 40}" width="{L}" height="{L}" fill="#000" fill-opacity="0"/>'
                              f'<g transform="translate({x0},{y0 - 40})">', 1)

    def corner_piece(name, role, col, hflip, vflip, hside, vside):
        fp, bp = corner(role, hflip, vflip, hside, vside)
        ex = ""
        if sp["glow"] and role in ("tl", "tr"):
            ex = glow_rect(c, c, True)
        if sp["glow"] and role in ("bl", "br"):
            ex = glow_rect(c, c, False)
        return grp(name, c, c, col, 0, shape(fp, role) + ex + (bpoly(bp) if bp else ""))

    out.append(corner_piece("-topleft", "tl", 0, False, False, t_on, l_on))
    out.append(corner_piece("-topright", "tr", 1, True, False, t_on, r_on))
    out.append(corner_piece("-bottomleft", "bl", 2, False, True, b_on, l_on))
    out.append(corner_piece("-bottomright", "br", 3, True, True, b_on, r_on))

    def strip(name, w, h, col, row, role, bpts, ex=""):
        return grp(name, w, h, col, row, shape(box(0, 0, w, h), role) + ex + (bpoly(bpts) if bpts and bw else ""))

    out.append(strip("-top", L, c, 0, 1, "top", box(0, 0, L, bw) if t_on else None, glow_rect(L, c, True)))
    out.append(strip("-bottom", L, c, 1, 1, "bottom", box(0, c - bw, L, bw) if b_on else None, glow_rect(L, c, False)))
    out.append(strip("-left", c, L, 2, 1, "left", box(0, 0, bw, L) if l_on else None))
    out.append(strip("-right", c, L, 3, 1, "right", box(c - bw, 0, bw, L) if r_on else None))
    return out


def me1_singles(x, y):
    """Non-9-slice art: check boxes, radios, slider handle, scrollbar arrows, window and dialog fill.
    Returns (defs, elements, ids). Everything is drawn inside its own transparent bounds rect."""
    T = ME1_TOK
    defs, els = [], []
    pos = [x, y]

    def cell(w, h):
        ox, oy = pos
        pos[0] += 40
        if pos[0] > x + 40 * 14:
            pos[0], pos[1] = x, pos[1] + 40
        return ox, oy

    def single(sid, w, h, body, opacity=1.0):
        ox, oy = cell(w, h)
        op = f' opacity="{opacity:g}"' if opacity != 1 else ""
        els.append(f'<g id="{sid}"><rect x="{ox}" y="{oy}" width="{w}" height="{h}" fill="#000" fill-opacity="0"/>'
                   f'<g transform="translate({ox},{oy})"{op}>{body}</g></g>')

    def frame_path(w, h, t=1):
        return f"M0,0H{w}V{h}H0Z M{t},{t}V{h - t}H{w - t}V{t}Z"

    # --- check boxes: 16 x 16, 1 px outline + inner block (game toggle), unfocused tint #3199c6.
    def check(kind, state):
        rim = {"normal": T["rim"], "disabled": T["rim"]}.get(state, T["orange"])
        if kind != "":
            rim = T["cyan_rim"] if state in ("normal", "disabled") else T["orange"]
        body = f'<path fill-rule="evenodd" fill="{rim}" d="{frame_path(16, 16)}"/>'
        if kind == "checked":
            body += f'<rect x="3" y="3" width="10" height="10" fill="{T["cyan_fill"]}"/>'
        elif kind == "tristate":
            body += f'<rect x="3" y="7" width="10" height="2" fill="{T["cyan_fill"]}"/>'
        else:
            body += f'<rect x="3" y="3" width="10" height="10" fill="{rim}" fill-opacity="0.251"/>'
        return body

    # --- radios: ME1 has no circles; an octagon (45 degree cuts) with an octagonal dot.
    def octo(a, b, k):
        return [(a + k, a), (b - k, a), (b, a + k), (b, b - k), (b - k, b), (a + k, b), (a, b - k), (a, a + k)]

    def pts(p):
        return " ".join(f"{px:g},{py:g}" for px, py in p)

    def radio(checked, state):
        rim = {"normal": T["rim"], "disabled": T["rim"]}.get(state, T["orange"])
        if checked:
            rim = T["cyan_rim"] if state in ("normal", "disabled") else T["orange"]
        k = 4
        body = (f'<path fill-rule="evenodd" fill="{rim}" d="M{pts(octo(0, 16, k)).replace(" ", " L")}Z '
                f'M{pts(octo(1, 15, k - 0.5858)).replace(" ", " L")}Z"/>')
        if checked:
            body += f'<polygon points="{pts(octo(4, 12, 2))}" fill="{T["cyan_fill"]}"/>'
        else:
            body += f'<polygon points="{pts(octo(3, 13, 3))}" fill="{rim}" fill-opacity="0.251"/>'
        return body

    for state in ("normal", "focused", "pressed", "disabled"):
        dim = 0.398 if state == "disabled" else 1
        for kind in ("", "checked", "tristate"):
            nm = f"{kind}-" if kind else ""
            for pre in ("checkbox", "item-checkbox"):
                single(f"{pre}-{nm}{state}", 16, 16, check(kind, state), dim)
                if state == "normal":
                    single(f"{pre}-{nm}{state}-inactive", 16, 16, check(kind, state), 0.6)
        for kind in ("", "checked"):
            nm = f"{kind}-" if kind else ""
            for pre in ("radio", "item-radio"):
                single(f"{pre}-{nm}{state}", 16, 16, radio(bool(kind), state), dim)
                if state == "normal":
                    single(f"{pre}-{nm}{state}-inactive", 16, 16, radio(bool(kind), state), 0.6)

    # --- slider handle 14 x 16: game thumb = outer #ff9142 + inner radial #753002 a.353 -> #dc671b a.573 + 1 px #996633
    defs.append('<linearGradient id="gr-sh-focus" x1="0" y1="0" x2="1" y2="0">'
                '<stop offset="0" stop-color="#DC671B" stop-opacity="0.573"/><stop offset="0.5" stop-color="#753002" '
                'stop-opacity="0.353"/><stop offset="1" stop-color="#DC671B" stop-opacity="0.573"/></linearGradient>')
    defs.append('<linearGradient id="gr-sh-sel" x1="0" y1="0" x2="1" y2="0">'
                '<stop offset="0" stop-color="#53AFD7" stop-opacity="0.573"/><stop offset="0.5" stop-color="#2C82BA" '
                'stop-opacity="0.502"/><stop offset="1" stop-color="#53AFD7" stop-opacity="0.573"/></linearGradient>')
    for state in ("normal", "focused", "pressed", "disabled"):
        if state in ("normal", "disabled"):
            body = f'<rect width="14" height="16" fill="{T["rim"]}"/>'
        else:
            outer, grad, ring = ((T["orange"], "gr-sh-focus", "#996633") if state == "focused"
                                 else (T["cyan_rim"], "gr-sh-sel", T["cyan_rim"]))
            body = (f'<rect width="14" height="16" fill="{outer}"/><rect x="2" y="2" width="10" height="12" fill="url(#{grad})"/>'
                    f'<path fill-rule="evenodd" fill="{ring}" d="M2,2H12V14H2Z M3,3V13H11V3Z"/>')
        single(f"slidercursor-{state}", 14, 16, body, 0.398 if state == "disabled" else 1)

    # --- scrollbar arrows: game = double chevron in the track colour over a black under-shape; hover #ff9933, pressed #58ade0
    chev = ('M2,6 L6,2 L10,6 M2,10 L6,6 L10,10')
    rot = {"up": 0, "right": 90, "down": 180, "left": 270}
    for d, r in rot.items():
        for state, col in (("normal", "#36598D"), ("focused", "#FF9933"), ("pressed", "#58ADE0"), ("disabled", "#36598D")):
            body = (f'<rect width="12" height="12" fill="#000" fill-opacity="0.55"/>'
                    f'<g transform="rotate({r} 6 6)"><path d="{chev}" fill="none" stroke="{col}" stroke-width="1.7" '
                    f'stroke-linejoin="miter"/></g>')
            single(f"sarrow-{d}-{state}", 12, 12, body, 0.4 if state == "disabled" else 1)

    # --- progress fill (interior of ProgressbarContents): solid #4ee280, square, no stripes
    for nm, col, op in (("normal", "#4EE280", 1), ("normal-inactive", "#4EE280", .6), ("disabled", "#666666", 1)):
        single(f"progress-pattern-{nm}", 20, 20, f'<rect width="20" height="20" fill="{col}"/>', op)

    # --- window / dialog: panel gradient over black (opaque), top #0c2c41 a.30 -> bottom #4ad0df a.22
    defs.append('<linearGradient id="gr-me1win" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#0C2C41" '
                'stop-opacity="0.30"/><stop offset="1" stop-color="#4AD0DF" stop-opacity="0.22"/></linearGradient>')
    for nm in ("window-normal", "dialog-normal"):
        single(nm, 40, 40, '<rect width="40" height="40" fill="#000"/><rect width="40" height="40" fill="url(#gr-me1win)"/>')
    return defs, els


ME1_STRIP = re.compile(r"^(?:expand-)?(?:button|tbutton|lineedit|common|group|tframe|menu|menuitem|itemview|slider|slidercursor|"
                       r"checkbox|radio|item-checkbox|item-radio|eprogress|progress|progress-pattern|sarrow|ctab|sgroove|sthumb|"
                       r"header|tooltip)-(?:normal|focused|focus|pressed|toggled|disabled|checked|tristate|pattern|inactive)"
                       r"(?:-.*)?$|^(?:scrollbarslider|ss|scrollbargroove)(?:-.*)?$|^(?:window|dialog)-normal(?:-pattern)?$|"
                       r"^titlebar(?:-.*)?$")


def me1_t(t):
    """The Citadel token dict retuned for the game: grey ramp onto the game's navy/teal/cyan, focus = orange,
    selection = cyan (only used to recolour the base art that is not rebuilt: grips, arrows, tab-close...)."""
    return dict(t, ramp=[(0, "#000000"), (16, "#030A10"), (30, "#040D14"), (46, "#0C2434"), (61, "#102C3C"),
                         (85, "#174868"), (100, "#3199C6"), (125, "#4F9FC0"), (165, "#99CCCC"), (200, "#B5E3E3"),
                         (230, "#CCFFFF"), (255, "#E8FFFF")], focus_hs=(27, 0.95), select_hs=(197, 0.55), focus_l=0.9)


def _lift(text, bgs, need=4.5):
    """Lighten `text` towards white in 1 % steps until it reaches `need` against every bg. Returns
    (hex, steps or None when even white fails, worst ratio at the result)."""
    t0 = rgb(text)
    for s in range(0, 101):
        c = mix(t0, (255, 255, 255), s / 100)
        worst = min(contrast(c, b) for b in bgs)
        if worst >= need:
            return hexs(c), s, worst
    return "#FFFFFF", None, min(contrast((255, 255, 255), b) for b in bgs)


def me1_text_colors():
    """Every game text colour used by the ME1 theme, checked against the composited game backgrounds
    (4.5:1). Returns ({role: hex}, [(role, game_hex, final_hex, steps, ratio, ok)]).
    Backgrounds: translucent game fills composited over both ends of the window ground; for ramps the core
    and the middle of the ramp (text never reaches the end caps); for vertical fills 25 % and 75 % height."""
    T, sp = ME1_TOK, me1_specs()
    G = me1_ground()
    VIEW = [rgb(T["view"]), rgb(T["view_alt"])]

    def fills(spec, grounds, offs=None):
        st = spec["stops"]
        if offs is None:
            offs = (0.25, 0.75) if spec["orient"] == "v" else (0.5, 0.5 + (RAD_INNER + RAD_OUTER) / 2)
        res = []
        for o in offs:
            col, a = _at(st, o)
            if spec["under"]:
                res += [_over(col, a * spec["mult"], rgb(spec["under"]))]
            else:
                res += [_over(col, a * spec["mult"], g) for g in grounds]
        return res

    menu_stops = sp["menu"]["normal"]["stops"]
    menu_ground = [_over(_at(menu_stops, o)[0], _at(menu_stops, o)[1], (0, 0, 0)) for o in (0, 1)]
    hb = sp["menuitem"]["focused"]
    roles = [
        ("ink text", T["ink"], G + VIEW),
        ("muted text", T["muted"], G),
        ("button text", T["white"], fills(sp["button"]["normal"], G)),
        ("button hover text", T["orange"], fills(sp["button"]["focused"], G)),
        ("button pressed text", T["white"], fills(sp["button"]["pressed"], G)),
        ("button toggled text", T["cyan_text"], fills(sp["button"]["toggled"], G)),
        ("tool button text", T["ink"], fills(sp["tbutton"]["normal"], G) + fills(sp["tbutton"]["focused"], G)),
        ("field text", T["white"], fills(sp["lineedit"]["normal"], G + VIEW)),
        ("tab text", T["ink"], fills(sp["ctab"]["normal"], G)),
        ("tab hover text", T["ink"], fills(sp["ctab"]["focused"], G)),
        ("tab selected text", T["ink"], fills(sp["ctab"]["toggled"], G)),
        ("menu text", T["rim"], menu_ground),
        ("menu item hover text", T["orange"], fills(hb, menu_ground)),
        ("list hover text", T["orange"], fills(sp["itemview"]["focused"], VIEW, (0.5,))),
        ("list selected text", T["cyan_text"], fills(sp["itemview"]["toggled"], VIEW, (0.5,))),
        ("group text", T["ink"], fills(sp["group"]["normal"], G, (0.0, 0.5, 1.0))),
        ("tooltip text", "#8CDBDC", fills(sp["tooltip"]["normal"], [(0, 0, 0)], (0.5,))),
        ("link", "#66CCFF", G), ("visited link", T["cyan_rim"], G),
    ]
    sel_bg = _over(rgb("#2C82BA"), .502, mix(G[0], G[1], .5))     # palette highlight = selected fill over the ground
    roles.append(("highlight text", T["cyan_text"], [sel_bg]))
    colors, report = {}, []
    for role, game, bgs in roles:
        fin, steps, ratio = _lift(game, bgs)
        colors[role] = fin
        report.append((role, game, fin, steps, ratio, steps is not None))
    colors["_highlight"] = hexs(sel_bg)
    return colors, report


def me1_kvantum(t, out_dir, base):
    """One ME1 Kvantum theme (see the block comment above). Name: MassEffectCitadel-ME1[-KvFlat]."""
    name = "MassEffect" + t["name"] + "-ME1" + ("" if base["name"] == "KvSimplicityDark" else "-" + base["name"])
    tt = me1_t(t)
    map_hex, stats = make_mapper(tt)
    svg = open(base["path"] + base["name"] + ".svg", encoding="utf-8").read()
    svg = re.sub(r"#[0-9a-fA-F]{6}\b|#[0-9a-fA-F]{3}\b", lambda m: map_hex(m.group(0)), svg)
    root = etree.fromstring(svg.encode("utf-8"))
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
    removed = 0
    for e in list(root.iter()):
        eid = e.get("id") or ""
        if ME1_STRIP.match(eid) and eid not in ("button-separator-normal",) and e.getparent() is not None:
            e.getparent().remove(e)
            removed += 1
    defs = root.find(q("defs"))
    if defs is None:
        defs = etree.SubElement(root, q("defs"))
        root.insert(0, defs)
    y_start = int(float(root.get("height", "800"))) + 100
    specs = me1_specs()
    holder = etree.Element(q("g"))
    i, n_states = 0, 0
    for fam, states in specs.items():
        for state, sp in states.items():
            frag = me1_frame(fam, state, sp, 20 + (i % 6) * 190, y_start + 60 + (i // 6) * 100)
            xml = f'<svg xmlns="{SVG_NS}" xmlns:xlink="{XLINK}">{"".join(frag)}</svg>'
            for child in etree.fromstring(xml.encode()):
                (defs if child.tag == q("linearGradient") else holder).append(child)
            i += 1
            n_states += 1
    y_sing = y_start + 60 + ((i - 1) // 6 + 1) * 100 + 40
    sdefs, sels = me1_singles(20, y_sing)
    xml = f'<svg xmlns="{SVG_NS}" xmlns:xlink="{XLINK}">{"".join(sdefs)}{"".join(sels)}</svg>'
    for child in etree.fromstring(xml.encode()):
        (defs if child.tag == q("linearGradient") else holder).append(child)
    # joined tabs would merge the slanted tabs into one bar; they stay separate, so no marker is needed.
    for child in list(holder):
        root.append(child)
    root.set("height", str(y_sing + 40 * 16 + 100))
    left_over = dangling(root) - before
    if left_over:
        raise SystemExit(f"me1_kvantum: {len(left_over)} new dangling refs {sorted(left_over)[:5]}")
    svg_out = etree.tostring(root, xml_declaration=True, encoding="utf-8").decode("utf-8")
    stats["ME1 elements"] = f"{removed} base ids replaced by {n_states} frame states + singles"

    # ---- kvconfig
    colors, _report = me1_text_colors()
    T = ME1_TOK
    G = me1_ground()
    mid = hexs(mix(G[0], G[1], .5))
    general = {
        "window.color": mid, "base.color": T["view"], "alt.base.color": T["view_alt"], "button.color": "#174868",
        "light.color": "#3199C6", "mid.light.color": "#226E8F", "dark.color": "#040D14",
        "mid.color": hexs(mix(G[0], G[1], .8)), "highlight.color": colors["_highlight"],
        "inactive.highlight.color": "#36598D", "text.color": T["ink"], "window.text.color": T["ink"],
        "button.text.color": T["white"], "disabled.text.color": T["disabled"], "tooltip.text.color": colors["tooltip text"],
        "tooltip.base.color": "#020D44", "highlight.text.color": colors["highlight text"],
        "link.color": colors["link"], "link.visited.color": colors["visited link"],
    }
    cfg = open(base["path"] + base["name"] + ".kvconfig", encoding="utf-8").read()
    body = "[GeneralColors]\n" + "\n".join(f"{k}={v}" for k, v in general.items()) + "\n"
    cfg = re.sub(r"\[GeneralColors\]\n(?:[^\[\n][^\n]*\n)*", lambda m: body, cfg, count=1)
    cfg = re.sub(r"(text\.[a-z]+\.color)=(?:white|black)\b", lambda m: f"{m.group(1)}={T['ink']}", cfg)
    cfg = re.sub(r"#[0-9a-fA-F]{6}\b", lambda m: m.group(0) if m.group(0) in general.values() else map_hex(m.group(0)), cfg)
    cfg = cfg.replace("author=Tsu Jan", f"author=Tsu Jan ({base['name']}), ME1 game values")
    cfg = cfg.replace(base["comment"], f"comment={t['title']}: original Mass Effect 1 UI values on {base['name']}")

    def setk(section, keys):
        nonlocal cfg
        if not re.search(rf"^\[{re.escape(section)}\]\n", cfg, re.M):
            cfg += f"\n[{section}]\ninherits=PanelButtonCommand\n"
        cfg = set_keys(cfg, section, keys)

    def drop(section, key):
        nonlocal cfg
        m = re.search(rf"^\[{re.escape(section)}\]\n((?:[^\[\n][^\n]*\n)*)", cfg, re.M)
        if m:
            nb = re.sub(rf"^{re.escape(key)}=.*\n", "", m.group(1), flags=re.M)
            cfg = cfg[:m.start(1)] + nb + cfg[m.end(1):]

    def frame(section, c, **kw):
        setk(section, {f"frame.{s}": c for s in ("top", "bottom", "left", "right")} | kw)

    if re.search(r"^\[Window\]\n", cfg, re.M):
        setk("Window", {"interior": "true", "interior.element": "window"})
    else:
        cfg = re.sub(r"^interior\.[xy]\.patternsize=.*\n", "", cfg, flags=re.M)
    setk("%General", {"popup_blurring": "false", "menu_blur_radius": "0", "tooltip_blur_radius": "0",
                      "menu_shadow_depth": "0", "tooltip_shadow_depth": "0", "joined_inactive_tabs": "false",
                      "attach_active_tab": "false", "embedded_tabs": "false", "combo_menu": "true",
                      "scroll_arrows": "true", "scroll_width": "14", "transient_scrollbar": "false",
                      "slider_width": "12", "slider_handle_width": "14", "slider_handle_length": "16",
                      "progressbar_thickness": "14", "textless_progressbar": "true", "check_size": "16"})
    setk("Hacks", {"blur_translucent": "true"})
    # text colours: roles come from me1_text_colors()
    frame("PanelButtonCommand", 4, **{"frame.element": "button", "interior.element": "button", "frame.expansion": 0,
          "text.margin.left": 6, "text.margin.right": 6, "text.normal.color": T["white"],
          "text.focus.color": colors["button hover text"], "text.press.color": colors["button pressed text"],
          "text.toggle.color": colors["button toggled text"]})
    frame("PanelButtonTool", 4, **{"frame.element": "tbutton", "interior.element": "tbutton",
          "text.normal.color": colors["tool button text"], "text.press.color": colors["tool button text"],
          "text.toggle.color": colors["tool button text"], "text.focus.color": colors["tool button text"]})
    frame("IndicatorSpinBox", 4)
    frame("LineEdit", 4, **{"frame.element": "lineedit", "interior.element": "lineedit", "frame.expansion": 0,
          "text.margin.left": 4, "text.margin.right": 4, "text.normal.color": colors["field text"],
          "text.focus.color": colors["field text"], "text.press.color": colors["field text"],
          "text.toggle.color": colors["field text"]})
    frame("GenericFrame", 5, **{"frame.element": "common", "interior.element": "common"})
    frame("GroupBox", 6, **{"frame.element": "group", "interior.element": "group", "interior": "true",
          "text.normal.color": colors["group text"], "text.focus.color": colors["group text"],
          "text.press.color": colors["group text"]})
    frame("TabFrame", 4, **{"frame.element": "tframe"})
    frame("Tab", 8, **{"frame.element": "ctab", "interior.element": "ctab", "frame.expansion": 0,
          "text.margin.top": 0, "text.margin.bottom": 0, "text.margin.left": 2, "text.margin.right": 2,
          "text.normal.color": colors["tab text"], "text.focus.color": colors["tab hover text"],
          "text.press.color": colors["tab selected text"], "text.toggle.color": colors["tab selected text"]})
    frame("Slider", 3, **{"frame.element": "slider", "interior.element": "slider"})
    setk("SliderCursor", {"interior.element": "slidercursor"})
    frame("Progressbar", 3, **{"frame.element": "progress", "interior.element": "progress",
          "text.normal.color": colors["ink text"], "text.focus.color": colors["ink text"],
          "text.press.color": colors["ink text"], "text.toggle.color": colors["ink text"]})
    setk("ProgressbarContents", {"frame": "false", "interior": "true", "interior.element": "progress-pattern"})
    for sec in ("Progressbar", "ProgressbarContents"):
        drop(sec, "frame.expandedElement")
    frame("ItemView", 3, **{"frame.element": "itemview", "interior.element": "itemview", "frame.expansion": 0,
          "text.normal.color": colors["ink text"], "text.focus.color": colors["list hover text"],
          "text.press.color": colors["list selected text"], "text.toggle.color": colors["list selected text"]})
    setk("Scrollbar", {"indicator.element": "sarrow", "indicator.size": 11, "frame": "false", "interior": "false"})
    frame("ScrollbarSlider", 2, **{"frame.element": "sthumb", "interior.element": "sthumb", "interior": "true",
          "frame.expansion": 0, "indicator.size": 0})
    frame("ScrollbarGroove", 6, **{"frame": "true", "interior": "true", "frame.element": "sgroove",
          "interior.element": "sgroove"})
    if re.search(r"^\[ScrollbarTransientSlider\]\n", cfg, re.M):
        frame("ScrollbarTransientSlider", 2, **{"frame.element": "sthumb", "interior.element": "sthumb",
              "interior": "true", "frame.expansion": 0})
    frame("MenuItem", 5, **{"frame.element": "menuitem", "interior.element": "menuitem", "frame.expansion": 0,
          "text.margin.top": 0, "text.margin.bottom": 0, "text.normal.color": colors["menu text"],
          "text.focus.color": colors["menu item hover text"], "text.press.color": colors["menu item hover text"],
          "text.toggle.color": colors["menu item hover text"]})
    frame("MenuBarItem", 5, **{"frame.element": "menuitem", "interior.element": "menuitem", "interior": "true",
          "frame.expansion": 0, "text.margin.top": 0, "text.normal.color": colors["menu text"],
          "text.focus.color": colors["menu item hover text"], "text.press.color": colors["menu item hover text"]})
    frame("Menu", 14, **{"frame.element": "menu", "interior.element": "menu", "text.normal.color": colors["menu text"]})
    frame("ToolTip", 6, **{"frame.element": "tooltip", "interior.element": "tooltip", "interior": "true"})
    frame("HeaderSection", 4, **{"frame.element": "header", "interior.element": "header",
          "text.normal.color": colors["ink text"], "text.focus.color": colors["ink text"],
          "text.press.color": colors["ink text"], "text.toggle.color": colors["ink text"]})
    setk("TitleBar", {"interior.element": "header"})
    for sec in ("CheckBox", "RadioButton", "Dock", "DockTitle", "ToolboxTab", "MenuBar", "Toolbar"):
        if re.search(rf"^\[{sec}\]\n", cfg, re.M):
            setk(sec, {"text.normal.color": colors["ink text"]})
    d = os.path.join(out_dir, "Kvantum", name)
    os.makedirs(d, exist_ok=True)
    open(os.path.join(d, name + ".svg"), "w", encoding="utf-8").write(svg_out)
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
    # ME1 game-accurate variants (Citadel only): MassEffectCitadel-ME1 and MassEffectCitadel-ME1-KvFlat
    t = THEMES["me1"]
    _, report = me1_text_colors()
    for base in BASES:
        name, stats = me1_kvantum(t, out, base)
        print(f"{t['title']} ({base['name']}): ME1 game-values Kvantum '{name}'; {stats}")
        if install:
            home = os.path.expanduser("~")
            dst = f"{home}/.config/Kvantum/{name}"
            shutil.copytree(os.path.join(out, "Kvantum", name), dst, dirs_exist_ok=True)
            print(f"   installed -> ~/.config/Kvantum/{name} (nothing activated)")
    print("ME1 text colours (4.5:1 against the composited game backgrounds; BUMP = lightened from the game value):")
    for role, game, fin, steps, ratio, ok in report:
        tag = "ok  " if steps == 0 else ("BUMP" if ok else "FAIL")
        extra = "" if ok else "  (even white cannot reach 4.5:1 here; kept white)"
        print(f"   {tag} {ratio:5.2f}:1  {role}: {game}" + ("" if steps == 0 else f" -> {fin}") + extra)
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
