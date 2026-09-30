#!/usr/bin/env python3
"""Fork the system's Breeze Dark GTK theme into Citadel and Omega variants.

    gen_gtk.py <out-dir>            write MassEffectCitadel-gtk/ and MassEffectOmega-gtk/
    gen_gtk.py <out-dir> --install  also copy into ~/.local/share/themes, and sync
                                     ~/.config/gtk-{3,4}.0/colors.css to whichever theme is active
                                     (see sync_user_colors_css - KDE's colorreload-gtk-module owns
                                     that file at a higher CSS priority than gtk-theme-name, so
                                     without this an --install can silently leave GTK apps rendering
                                     a stale/different palette even though settings.ini looks right)

This covers the "GTK apps" line in theme/README.md's "Not done yet" list: KDE Plasma desktops
routinely run GTK3 and GTK4 apps (Firefox, GIMP, most GNOME apps) alongside Kvantum-skinned Qt
ones, and until now nothing in this palette suite touched them.

Read from /usr/share/themes/Breeze-Dark at generation time and never stored in this repo:
Breeze-Dark is LGPL, by the KDE Visual Design Group - the same base and licence gen_plasma_style.py
already forks for the Plasma Style, so this keeps the desktop's Qt and GTK chrome speaking the same
design language. It ships genuine gtk-3.0 AND gtk-4.0 stylesheets (not just one with the other
symlinked), both of which centralise their entire palette through @define-color at the top of the
file - 78 literal swatches (solid hex or rgba()), aliased by ~90 GTK-API-named colours actually used
by the 4000+ lines of selectors below them. That means recolouring the theme does NOT require a
hue-banding guess across an anonymous sea of hex values the way gen_theme.py's Kvantum SVG recolour
does (make_mapper): Breeze's own variable NAMES already carry the semantic role (theme_bg_color,
warning_color, theme_selected_bg_color, ...), so ROLES below maps each of the 78 raw swatches to a
THEMES token by name, once, and the alias layer plus the entire rest of the stylesheet (which only
ever references @variables, confirmed - see check below) picks up the new palette for free.

Two literal hex values were found escaping the @define-color block into the stylesheet body itself
(`color: #da4453;` in a notebook-tab hover rule, and `mix(#fcfcfc,#202326,0.1)` in a sidebar-header
separator rule) - both duplicate values already covered by named tokens (error_color / theme_fg_color
+ theme_bg_color) and are fixed by two exact, count-checked substitutions, not a blanket hex sweep.
Every other body use of mix()/shade()/alpha() was checked and takes only @variables or the
`currentColor` CSS keyword (which resolves to the element's own already-themed `color:`, not a
literal); the few bare `white`/`black` literals in the body are the colour-picker swatch overlay
text and the print-dialog paper background, both intentionally palette-independent and left alone,
same as `print_paper_backdrop_breeze` itself.

theme_titlebar_background_breeze/_backdrop (the GTK headerbar/CSD titlebar fill) are mapped to `bg`/
`panel` rather than the generic window-background pair - matching gen_theme.py's own KDE [WM] section
(activeBackground=bg, inactiveBackground=panel) exactly, so a GTK app's client-side-decorated titlebar
reads as the same colour as a Qt app's KWin-drawn one, not a shade Breeze happened to pick on its own.

Not covered: raster assets/ (arrow glyphs, scrollbar caps etc.) are copied unchanged - most of the
theme's chrome icons are `-gtk-recolor()`'d SVGs that already follow @theme_text_color_breeze etc. at
runtime, but a few are plain PNGs with baked-in neutral grey, left as-is like the rest of this suite
leaves borders grey rather than accent-coloured. gtk-2.0 is not built (out of scope - GTK2 is
end-of-life). GTK4 apps built on libadwaita (GNOME Text Editor, Settings, most new GNOME apps) mostly
ignore gtk-4.0/gtk.css and draw from libadwaita's own named colours instead - a limitation of
libadwaita itself, inherited unchanged from Breeze-Dark (which has the exact same gap), not something
this fork can reach without a separate libadwaita override layer.
"""
import os
import re
import shutil
import sys

from gen_theme import THEMES, contrast, hexs, mix, rgb

BREEZE_DARK = "/usr/share/themes/Breeze-Dark/"
GTK_VERSIONS = ("gtk-3.0", "gtk-4.0")

# Every literal (non-alias) @define-color name in Breeze-Dark's gtk-3.0/gtk.css, mapped to a key into
# TOKENS() below. None means "leave this literal alone on purpose" (print_paper_backdrop_breeze:
# white - a paper colour, not UI chrome). build() asserts this table exactly matches what's actually
# in the source file in both directions (nothing left unmapped, nothing mapped but never matched) -
# see recolor_css()'s coverage check, the same fails-loudly discipline as chamfer_svg's dangling-ref
# check and add_border's marker-not-found check elsewhere in this project.
ROLES = {
    # bright/active foreground text (drawn on window/button/titlebar/tooltip backgrounds)
    "theme_fg_color_breeze": "ink",
    "theme_text_color_breeze": "ink",
    "theme_unfocused_fg_color_breeze": "ink",
    "theme_unfocused_text_color_breeze": "ink",
    "theme_button_foreground_normal_breeze": "ink",
    "theme_button_foreground_backdrop_breeze": "ink",
    "theme_titlebar_foreground_breeze": "ink",
    "tooltip_text_breeze": "ink",

    # text drawn ON the accent selection fill / the focus-hover decoration fill: whichever of
    # ink/on_accent actually contrasts against that specific fill, not a fixed guess - see
    # gtk_tokens()'s best_text(). Checked for both themes: on_accent wins by a wide margin in all
    # 4 cases (>=6.7:1), so this always resolves to on_accent here, but the computation stays
    # live rather than hardcoding that outcome in case a future palette edit changes it.
    "theme_selected_fg_color_breeze": "on_accent_sel",
    "theme_unfocused_selected_fg_color_breeze": "on_accent_sel",
    "theme_button_foreground_active_breeze": "on_focus",
    "theme_button_foreground_active_backdrop_breeze": "on_focus",

    # dimmed text: window is unfocused/backdrop, but the widget itself isn't disabled
    "theme_titlebar_foreground_backdrop_breeze": "muted",
    "theme_unfocused_view_text_color_breeze": "muted",

    # dimmed text: the widget itself is disabled/insensitive - one notch dimmer than backdrop,
    # via the same disabled.text.color formula gen_theme.py's kvconfig() already uses (mix toward
    # the panel), not a separate hand-picked value
    "insensitive_base_fg_color_breeze": "disabled_text",
    "insensitive_fg_color_breeze": "disabled_text",
    "insensitive_base_color_breeze": "disabled_text",
    "insensitive_selected_fg_color_breeze": "disabled_text",
    "insensitive_unfocused_fg_color_breeze": "disabled_text",
    "insensitive_unfocused_selected_fg_color_breeze": "disabled_text",
    "theme_titlebar_foreground_insensitive_breeze": "disabled_text",
    "theme_titlebar_foreground_insensitive_backdrop_breeze": "disabled_text",
    "theme_button_foreground_insensitive_breeze": "disabled_text",
    "theme_button_foreground_active_insensitive_breeze": "disabled_text",
    "theme_button_foreground_backdrop_insensitive_breeze": "disabled_text",
    "theme_button_foreground_active_backdrop_insensitive_breeze": "disabled_text",

    # window / widget backgrounds
    "theme_bg_color_breeze": "panel",
    "theme_unfocused_bg_color_breeze": "panel",
    "theme_titlebar_background_light_breeze": "panel",
    "theme_titlebar_background_backdrop_breeze": "panel",
    "theme_base_color_breeze": "view",
    "theme_unfocused_base_color_breeze": "view",
    "content_view_bg_breeze": "view",
    "theme_unfocused_view_bg_color_breeze": "view",
    "insensitive_bg_color_breeze": "panel_dim",
    "insensitive_unfocused_bg_color_breeze": "panel_dim",
    "theme_button_background_normal_breeze": "panel2",
    "theme_button_background_backdrop_breeze": "panel2",
    "tooltip_background_breeze": "panel2",
    "theme_button_background_insensitive_breeze": "panel2",
    "theme_button_background_backdrop_insensitive_breeze": "panel2",

    # the GTK headerbar/CSD titlebar fill specifically - mapped to bg/panel (not panel2), to match
    # gen_theme.py's KDE [WM] activeBackground=bg / inactiveBackground=panel exactly, so a GTK CSD
    # titlebar sits at the same colour as a KWin-drawn one, not a shade Breeze happened to pick
    "theme_titlebar_background_breeze": "bg",

    # borders
    "borders_breeze": "line",
    "unfocused_borders_breeze": "line",
    "tooltip_border_breeze": "line",
    "insensitive_borders_breeze": "line",
    "unfocused_insensitive_borders_breeze": "line",

    # selection fill: KDE's own Colors:Selection / Kvantum's highlight.color both use `accent`
    # (not `focus`) for this exact role - see gen_theme.py's color_scheme()/kvantum() - so the
    # single Breeze blue used for "selected" is split from the one used for "hover/focus ring"
    # below, the same split the rest of this project already makes.
    "theme_selected_bg_color_breeze": "accent",
    "theme_hovering_selected_bg_color_breeze": "accent",
    "theme_unfocused_selected_bg_color_alt_breeze": "accent",
    "theme_unfocused_selected_bg_color_breeze": "accent",
    "insensitive_selected_bg_color_breeze": "accent",
    "insensitive_unfocused_selected_bg_color_breeze": "accent",

    # focus/hover decoration: rings, hover fills, hover-state text - KDE's own DecorationFocus role
    "theme_view_hover_decoration_color_breeze": "focus",
    "theme_view_active_decoration_color_breeze": "focus",
    "theme_button_decoration_hover_breeze": "focus",
    "theme_button_decoration_focus_breeze": "focus",
    "theme_button_decoration_hover_backdrop_breeze": "focus",
    "theme_button_decoration_focus_backdrop_breeze": "focus",
    "theme_button_decoration_hover_insensitive_breeze": "focus",
    "theme_button_decoration_focus_insensitive_breeze": "focus",
    "theme_button_decoration_hover_backdrop_insensitive_breeze": "focus",
    "theme_button_decoration_focus_backdrop_insensitive_breeze": "focus",

    # status colours
    "warning_color_breeze": "warn", "warning_color_backdrop_breeze": "warn",
    "warning_color_insensitive_breeze": "warn", "warning_color_insensitive_backdrop_breeze": "warn",
    "error_color_breeze": "danger", "error_color_backdrop_breeze": "danger",
    "error_color_insensitive_breeze": "danger", "error_color_insensitive_backdrop_breeze": "danger",
    "success_color_breeze": "ok", "success_color_backdrop_breeze": "ok",
    "success_color_insensitive_breeze": "ok", "success_color_insensitive_backdrop_breeze": "ok",
    "link_color_breeze": "link",
    "link_visited_color_breeze": "visited",

    # left untouched on purpose: paper is white regardless of theme
    "print_paper_backdrop_breeze": None,
}

# The two literal hex escapes found outside the @define-color block (see module docstring), each
# fixed by an exact, count-checked substring substitution rather than a blanket hex sweep.
BODY_LITERAL_FIXES = [
    ("color: #da4453; }", lambda tok: f"color: {tok['danger']}; }}"),
    ("mix(#fcfcfc,#202326,0.1)", lambda tok: f"mix({tok['ink']},{tok['panel']},0.1)"),
]

DEFINE_RE = re.compile(r"@define-color\s+(\S+)\s+([^;]+);")
RGBA_RE = re.compile(r"rgba\(\s*([\d.]+)\s*,\s*([\d.]+)\s*,\s*([\d.]+)\s*,\s*([\d.]+)\s*\)")


def gtk_tokens(t):
    """This theme's palette tokens, keyed the way ROLES expects. Two are computed rather than
    looked up directly: `disabled_text` reuses gen_theme.py's own kvconfig disabled.text.color
    formula (mix muted toward panel) so disabled-widget dimming matches Kvantum's, and
    on_accent_sel/on_focus pick whichever of ink/on_accent actually contrasts against the accent
    or focus fill they sit on, rather than assuming ink (a light theme colour) always wins."""
    P = {k: rgb(v) for k, v in t.items() if isinstance(v, str) and v.startswith("#")}

    def best_text(bg_hex):
        bg = rgb(bg_hex)
        return t["ink"] if contrast(P["ink"], bg) >= contrast(P["on_accent"], bg) else t["on_accent"]

    return {
        "ink": t["ink"], "muted": t["muted"],
        "disabled_text": hexs(mix(P["muted"], P["panel"], 0.45)),
        "on_accent_sel": best_text(t["accent"]), "on_focus": best_text(t["focus"]),
        "bg": t["bg"], "panel": t["panel"], "panel2": t["panel2"],
        "panel_dim": hexs(mix(P["panel"], P["bg"], 0.15)),
        "view": t["view"], "line": t["line"],
        "accent": t["accent"], "focus": t["focus"],
        "warn": t["warn"], "danger": t["danger"], "ok": t["ok"],
        "link": t["link"], "visited": t["visited"],
    }


def recolor_css(css_text, tokens, path_for_errors):
    """Rewrite every literal-valued @define-color line via ROLES; leave every alias line (value
    starting with `@`) untouched, since it already resolves through the swatch this just rewrote.
    Fails loudly (SystemExit) if a literal name has no ROLES entry, or if any non-None ROLES entry
    never matched a line in the source - the same "nothing silently missed" check chamfer_svg and
    add_border use for their own replaced/marker sets."""
    seen = set()

    def repl(m):
        name, value = m.group(1), m.group(2).strip()
        if value.startswith("@"):
            return m.group(0)
        if name not in ROLES:
            raise SystemExit(f"{path_for_errors}: literal @define-color {name} = {value!r} has no "
                             "ROLES entry - a name-driven recolour must account for every swatch")
        seen.add(name)
        role = ROLES[name]
        if role is None:
            return m.group(0)
        new_hex = tokens[role]
        if value.startswith("#"):
            new_val = new_hex
        else:
            rgba_m = RGBA_RE.match(value)
            if not rgba_m:
                raise SystemExit(f"{path_for_errors}: @define-color {name} = {value!r} is neither "
                                 "#hex nor rgba(...) - unexpected literal format")
            alpha = rgba_m.group(4)
            nr, ng, nb = rgb(new_hex)
            new_val = f"rgba({nr}, {ng}, {nb}, {alpha})"
        return f"@define-color {name} {new_val};"

    out = DEFINE_RE.sub(repl, css_text)
    expected = {n for n, r in ROLES.items() if r is not None}
    missing = expected - seen
    if missing:
        raise SystemExit(f"{path_for_errors}: ROLES entries never matched in source: {sorted(missing)} "
                         "- Breeze-Dark's own @define-color block may have changed")
    return out


def fix_body_literals(css_text, tokens, path_for_errors):
    """The 2 literal hex escapes outside the @define-color block (module docstring). Each pattern
    must match exactly once - if Breeze-Dark's body text changes, this fails loudly instead of
    silently leaving a stock-Breeze colour in an otherwise-themed file."""
    out = css_text
    for pattern, make_repl in BODY_LITERAL_FIXES:
        n = out.count(pattern)
        if n != 1:
            raise SystemExit(f"{path_for_errors}: expected exactly 1 occurrence of {pattern!r}, found {n}")
        out = out.replace(pattern, make_repl(tokens))
    return out


def check_contrast_gtk(tokens):
    """Text pairs that must stay readable, mirroring gen_theme.py's check_contrast in spirit and
    threshold. disabled_text is intentionally low-contrast (it's the disabled-widget state) so it's
    checked against a much lower sanity floor, not 4.5:1."""
    pairs = [
        ("ink on window (panel)", rgb(tokens["ink"]), rgb(tokens["panel"]), 4.5),
        ("ink on view", rgb(tokens["ink"]), rgb(tokens["view"]), 4.5),
        ("ink on button (panel2)", rgb(tokens["ink"]), rgb(tokens["panel2"]), 4.5),
        ("ink on titlebar (bg)", rgb(tokens["ink"]), rgb(tokens["bg"]), 4.5),
        ("muted on window", rgb(tokens["muted"]), rgb(tokens["panel"]), 4.5),
        ("muted on titlebar backdrop (panel)", rgb(tokens["muted"]), rgb(tokens["panel"]), 4.5),
        ("disabled text on window (sanity floor)", rgb(tokens["disabled_text"]), rgb(tokens["panel"]), 1.5),
        ("selection text on accent fill", rgb(tokens["on_accent_sel"]), rgb(tokens["accent"]), 4.5),
        ("hover text on focus fill", rgb(tokens["on_focus"]), rgb(tokens["focus"]), 4.5),
        ("link on window", rgb(tokens["link"]), rgb(tokens["panel"]), 4.5),
        ("visited link on window", rgb(tokens["visited"]), rgb(tokens["panel"]), 4.5),
        ("warning text on window", rgb(tokens["warn"]), rgb(tokens["panel"]), 4.5),
        ("error text on window", rgb(tokens["danger"]), rgb(tokens["panel"]), 4.5),
        ("success text on window", rgb(tokens["ok"]), rgb(tokens["panel"]), 4.5),
    ]
    return [(n, contrast(a, b), m) for n, a, b, m in pairs]


def build(name, t, out_dir):
    """Write one MassEffect<Name>-gtk theme directory: gtk-3.0/gtk.css and gtk-4.0/gtk.css
    recoloured, assets/ and settings.ini copied unchanged (see module docstring for why)."""
    tokens = gtk_tokens(t)
    dest = os.path.join(out_dir, name)
    if os.path.exists(dest):
        shutil.rmtree(dest)
    os.makedirs(dest)
    shutil.copytree(os.path.join(BREEZE_DARK, "assets"), os.path.join(dest, "assets"))
    shutil.copyfile(os.path.join(BREEZE_DARK, "settings.ini"), os.path.join(dest, "settings.ini"))
    for ver in GTK_VERSIONS:
        css = open(os.path.join(BREEZE_DARK, ver, "gtk.css"), encoding="utf-8").read()
        css = recolor_css(css, tokens, f"{name}/{ver}/gtk.css")
        css = fix_body_literals(css, tokens, f"{name}/{ver}/gtk.css")
        os.makedirs(os.path.join(dest, ver), exist_ok=True)
        open(os.path.join(dest, ver, "gtk.css"), "w", encoding="utf-8").write(css)
    with open(os.path.join(dest, "NOTICE-MassEffect.md"), "w", encoding="utf-8") as f:
        f.write(
            f"# {name}\n\nFork of **Breeze-Dark** (GTK3/GTK4 theme), by the KDE Visual Design Group, "
            "licensed LGPL (see the installed copy's own licence; not duplicated here since none "
            "ships alongside it in /usr/share/themes).\n\n"
            f"Change, made by `theme/gen_gtk.py` in the mass-effect-hud project: every literal colour "
            "in `gtk-3.0/gtk.css` and `gtk-4.0/gtk.css`'s own `@define-color` block (78 swatches) is "
            f"remapped to {t['title']}'s palette by semantic role (window background, selection fill, "
            "focus/hover decoration, warning/error/success, links, ...), matched by Breeze's own "
            "variable names rather than by colour value - see ROLES in gen_gtk.py. The rest of both "
            "stylesheets (4000+ lines) references these swatches only through `@variable` and picks "
            "up the new palette without being touched directly. `assets/` (arrow/checkmark glyphs) "
            "and `settings.ini` are copied unchanged.\n"
        )
    return dest, tokens


def active_gtk_theme_name(default_name):
    """Which MassEffect*-gtk theme --install should treat as 'the one currently selected', so it
    knows which palette to sync into the ~/.config user-css override (see sync_user_colors_css).
    Reads gtk-theme-name out of ~/.config/gtk-3.0/settings.ini if it already names one of ours;
    falls back to default_name (the first THEMES entry, Citadel) otherwise - covers first install,
    a hand-edited settings.ini pointing elsewhere, or no settings.ini at all."""
    path = os.path.expanduser("~/.config/gtk-3.0/settings.ini")
    if not os.path.exists(path):
        return default_name
    for line in open(path, encoding="utf-8"):
        line = line.strip()
        if line.startswith("gtk-theme-name="):
            value = line.split("=", 1)[1].strip()
            if value.startswith("MassEffect") and value.endswith("-gtk"):
                return value
    return default_name


def sync_user_colors_css(dest):
    """Regenerate ~/.config/gtk-3.0/colors.css and gtk-4.0/colors.css from this theme's own
    @define-color block, and make sure gtk.css @imports it.

    Why this has to happen: KDE's colorreload-gtk-module (part of plasma-integration/kde-gtk-config)
    owns ~/.config/gtk-{3,4}.0/gtk.css -> colors.css as a live "recolour GTK to match the current
    Plasma colour scheme" mechanism, independent of gtk-theme-name. GTK loads that colors.css at
    GTK_STYLE_PROVIDER_PRIORITY_USER (800), strictly above any theme's own gtk.css at
    PRIORITY_THEME (200) - so whatever colorreload last wrote there silently wins over
    gtk-theme-name's actual selection for every @define-color name the two files share, no matter
    which MassEffect*-gtk theme is picked in settings.ini. Confirmed empirically while diagnosing a
    report of GTK apps rendering a stale/other theme despite gtk-theme-name and gsettings both
    correctly reading MassEffectCitadel-gtk: forcing GTK_THEME=MassEffectOmega-gtk in a real
    Gtk.OffscreenWindow render still produced Citadel's pixels, because colors.css (not gtk.css) was
    the provider actually resolving those names; swapping colors.css's content between the two
    themes' own blocks (settings.ini unchanged throughout) flipped the rendered pixels to match
    colors.css every time - proof colors.css is what wins. This does not touch KDE's own regeneration
    trigger (Plasma colour-scheme changes will still rewrite colors.css going forward, from
    kdeglobals' Colors:* groups, which this project's own apply-global-theme.sh / gen_theme.py keep
    in sync with the same palette) - it only makes sure a *fresh install/activation* doesn't leave
    colors.css pointing at whatever it happened to hold before (a different theme, or a leftover from
    a theme this project didn't generate, e.g. Dracula), by writing it to match this project's own
    default/active theme immediately.
    """
    for ver in GTK_VERSIONS:
        cfg_dir = os.path.expanduser(f"~/.config/{ver}")
        os.makedirs(cfg_dir, exist_ok=True)
        src_css = os.path.join(dest, ver, "gtk.css")
        lines = [l for l in open(src_css, encoding="utf-8") if l.startswith("@define-color")]
        colors_path = os.path.join(cfg_dir, "colors.css")
        open(colors_path, "w", encoding="utf-8").write("".join(lines))
        gtk_css_path = os.path.join(cfg_dir, "gtk.css")
        if not os.path.exists(gtk_css_path):
            open(gtk_css_path, "w", encoding="utf-8").write("@import 'colors.css';")
        else:
            existing = open(gtk_css_path, encoding="utf-8").read()
            if "colors.css" not in existing:
                # Don't blindly clobber a gtk.css that may have unrelated hand-authored rules in
                # it - just make sure our override is actually wired in, appended not replacing.
                open(gtk_css_path, "a", encoding="utf-8").write("\n@import 'colors.css';\n")
        print(f"   synced ~/.config/{ver}/colors.css ({len(lines)} swatches) so the KDE GTK-sync "
              "override matches the active theme instead of silently outranking it")


def main():
    out = sys.argv[1]
    install = "--install" in sys.argv
    failed = False
    generated = {}
    default_name = f"MassEffect{next(iter(THEMES.values()))['name']}-gtk"
    active_name = active_gtk_theme_name(default_name) if install else None
    for key, t in THEMES.items():
        name = f"MassEffect{t['name']}-gtk"
        dest, tokens = build(name, t, out)
        generated[name] = (dest, tokens)
        print(f"{t['title']}: GTK3+4 theme '{name}' built at {dest}")
        for label, ratio, need in check_contrast_gtk(tokens):
            ok = ratio >= need
            failed |= not ok
            print(f"   {'ok ' if ok else 'LOW'} {ratio:5.2f}:1 (need {need})  {label}")
        # gtk-3.0 and gtk-4.0's own @define-color blocks were confirmed byte-identical in the
        # installed Breeze-Dark source; verify the two GENERATED blocks stayed identical too, as
        # one more check that both versions were recoloured the same way (see theme/README.md for
        # what this stands in for on the gtk-4.0 side, which isn't pixel-rendered).
        blocks = []
        for ver in GTK_VERSIONS:
            text = open(os.path.join(dest, ver, "gtk.css"), encoding="utf-8").read()
            blocks.append("\n".join(f"{n} {v}" for n, v in DEFINE_RE.findall(text.split("*, button:link,")[0])))
        if blocks[0] != blocks[1]:
            failed = True
            print("   LOW gtk-3.0 and gtk-4.0 @define-color blocks diverged after recolouring")
        else:
            print(f"   ok  gtk-3.0 and gtk-4.0 @define-color blocks identical after recolouring ({len(ROLES)} names)")
        if install:
            home = os.path.expanduser("~/.local/share/themes")
            os.makedirs(home, exist_ok=True)
            target = os.path.join(home, name)
            if os.path.exists(target):
                shutil.rmtree(target)
            shutil.copytree(dest, target)
            if name == active_name:
                print(f"   installed -> {target} (active theme - syncing user colors.css override)")
                sync_user_colors_css(dest)
            else:
                print(f"   installed -> {target} (not the active theme - gtk-theme-name/colors.css "
                      "left alone; switch to it and rerun --install to sync)")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
