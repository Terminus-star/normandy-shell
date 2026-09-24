#!/usr/bin/env python3
"""Generate the Mass Effect KDE color schemes and Kvantum themes from one palette.

    gen_theme.py <out-dir>            write everything under <out-dir>
    gen_theme.py <out-dir> --install  also copy into ~/.local/share/color-schemes and ~/.config/Kvantum

Outputs, per theme (me1 = Citadel blue, me2 = Omega amber):
    color-schemes/MassEffect<Name>.colors
    Kvantum/MassEffect<Name>/MassEffect<Name>.{kvconfig,svg}

The Kvantum SVG and config are made by recolouring the system's KvFlat theme, so they are read
from /usr/share/Kvantum at generation time and never stored in this repo: KvFlat is GPL and
its author is Tsu Jan. Installing does not activate anything.
"""
import colorsys
import os
import re
import shutil
import sys

KVFLAT = "/usr/share/Kvantum/KvFlat/"

# Same tokens as the Shell Draft design canvas. `ramp` maps KvFlat's neutral greys (0-255)
# onto the theme's own ground colours; `focus` and `select` say what KvFlat's two blue
# families (focus/highlight blue, selection blue) become.
THEMES = {
    "me1": {
        "name": "Citadel", "title": "Mass Effect Citadel",
        "bg": "#060D18", "panel": "#0B1A2E", "panel2": "#0F2540", "view": "#08162A", "view_alt": "#0B1D33",
        "line": "#1F5C7C", "ink": "#DDF3FF", "muted": "#86A9C4", "accent": "#FF9241", "accent_dim": "#B8621E",
        "focus": "#4DB3E6", "link": "#4DB3E6", "visited": "#B39DFF",
        "ok": "#52E280", "danger": "#FF6B5E", "warn": "#F9CA44", "on_accent": "#060D18",
        "ramp": [(0, "#000000"), (16, "#050C17"), (30, "#07111F"), (46, "#08162A"), (61, "#0B1A2E"),
                 (85, "#0F2540"), (100, "#1F5C7C"), (125, "#3F86A8"), (165, "#86A9C4"), (200, "#B9D7E8"),
                 (230, "#DDF3FF"), (255, "#F4FBFF"), ],
        "focus_hs": (200, 0.78), "select_hs": (26, 0.95),
    },
    "me2": {
        "name": "Omega", "title": "Mass Effect Omega",
        "bg": "#120A05", "panel": "#24140A", "panel2": "#33200F", "view": "#1A0F07", "view_alt": "#22140A",
        "line": "#7E4F2B", "ink": "#F6E7D4", "muted": "#BC9A7A", "accent": "#A2E75D", "accent_dim": "#5E8A2F",
        "focus": "#C98A4E", "link": "#E0A15E", "visited": "#B39DFF",
        "ok": "#A2E75D", "danger": "#FF6B5E", "warn": "#F9CA44", "on_accent": "#120A05",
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
    out.append(sec("Colors:Header", P["bg"], P["panel"], P["ink"], P["muted"], P["accent"], P["focus"], P["accent"], **common))
    out.append(sec("Colors:Header][Inactive", P["panel"], P["bg"], P["muted"], P["muted"], P["accent"], P["focus"], P["accent"], **common))
    out.append(sec("Colors:Selection", P["accent"], P["accent_dim"], dark, mix(dark, P["accent"], 0.35), dark,
                   P["focus"], dark, **on_sel))
    out.append(sec("Colors:Tooltip", P["panel2"], P["panel"], P["ink"], P["muted"], P["accent"], P["focus"], P["accent"], **common))
    out.append(sec("Colors:View", P["view"], P["view_alt"], P["ink"], P["muted"], P["accent"], P["focus"], P["accent"], **common))
    out.append(sec("Colors:Window", P["panel"], P["panel2"], P["ink"], P["muted"], P["accent"], P["focus"], P["accent"], **common))
    out.append(f"[General]\nColorScheme=MassEffect{t['name']}\nName={t['title']}\nTintFactor=0.05\n"
               "TitlebarIsAccentColored=false\nshadeSortColumn=true\n")
    out.append("[KDE]\ncontrast=4\n")
    out.append(f"[WM]\nactiveBackground={','.join(map(str, P['bg']))}\nactiveBlend={','.join(map(str, P['panel']))}\n"
               f"activeForeground={','.join(map(str, P['ink']))}\ninactiveBackground={','.join(map(str, P['panel']))}\n"
               f"inactiveBlend={','.join(map(str, P['panel']))}\ninactiveForeground={','.join(map(str, P['muted']))}\n")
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
            return hexs(hls(r, g, b, fh, l, fs))
        if 207 <= hh <= 225:
            stats["select"] += 1
            return hexs(hls(r, g, b, sh, 0.50 + (l - 0.29) * 0.6, ss))
        stats["other"] += 1
        return h

    return map_hex, stats


def kvantum(t, out_dir):
    name = "MassEffect" + t["name"]
    map_hex, stats = make_mapper(t)
    svg = open(KVFLAT + "KvFlat.svg", encoding="utf-8").read()
    svg = re.sub(r"#[0-9a-fA-F]{6}\b|#[0-9a-fA-F]{3}\b", lambda m: map_hex(m.group(0)), svg)
    cfg = open(KVFLAT + "KvFlat.kvconfig", encoding="utf-8").read()

    P = {k: rgb(v) for k, v in t.items() if isinstance(v, str) and v.startswith("#")}
    general = {
        "window.color": t["panel"], "base.color": t["view"], "alt.base.color": t["view_alt"],
        "button.color": t["panel2"], "light.color": hexs(mix(P["panel2"], P["line"], 0.6)),
        "mid.light.color": hexs(mix(P["panel2"], P["line"], 0.35)), "dark.color": t["bg"],
        "mid.color": hexs(mix(P["panel"], P["panel2"], 0.6)), "highlight.color": t["accent"],
        "inactive.highlight.color": t["accent_dim"], "text.color": t["ink"], "window.text.color": t["ink"],
        "button.text.color": t["ink"], "disabled.text.color": hexs(mix(P["muted"], P["panel"], 0.45)),
        "tooltip.text.color": t["ink"], "highlight.text.color": t["on_accent"],
        "link.color": t["link"], "link.visited.color": t["visited"],
    }
    body = "[GeneralColors]\n" + "\n".join(f"{k}={v}" for k, v in general.items()) + "\n"
    cfg = re.sub(r"\[GeneralColors\]\n(?:[^\[\n][^\n]*\n)*", lambda m: body, cfg, count=1)
    cfg = re.sub(r"(text\.[a-z]+\.color)=white\b", lambda m: f"{m.group(1)}={t['ink']}", cfg)
    cfg = re.sub(r"#[0-9a-fA-F]{6}\b", lambda m: m.group(0) if m.group(0) in general.values() else map_hex(m.group(0)), cfg)
    cfg = cfg.replace("author=Tsu Jan", "author=Tsu Jan (KvFlat), recoloured for Mass Effect HUD")
    cfg = cfg.replace("comment=A dark flat theme inspired by Breeze", f"comment={t['title']}: KvFlat recoloured")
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
        name, stats = kvantum(t, out)
        print(f"{t['title']}: color scheme + Kvantum '{name}'; SVG colors remapped {stats}")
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
