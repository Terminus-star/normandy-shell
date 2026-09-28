#!/bin/bash
# Apply a Mass Effect / YoRHa global theme AND its fonts.
#
# lookandfeeltool -a <theme> (KDE's own apply mechanism) does NOT propagate a Global Theme
# package's [kdeglobals][General] font=/menuFont=/toolBarFont=/fixed=/smallestReadableFont=
# or [kdeglobals][WM] activeFont= from contents/defaults - confirmed empirically: after
# `lookandfeeltool -a YoRHaOS`, LookAndFeelPackage switches in kdeglobals but font= stays on
# whatever it was before. Fonts are simply not one of the component types Plasma's Global
# Theme apply logic propagates (unlike ColorScheme, Icons, cursorTheme, widgetStyle, which do
# work through the same generic `defaults` key=value mechanism this script relies on for
# everything else).
#
# The fix: write the font keys directly via kwriteconfig6 BEFORE calling lookandfeeltool, so
# by the time its own (already-working, for cursor/icons/colours) live-refresh signal fires,
# the correct font is already on disk and gets picked up in the same pass. Confirmed the
# ordering doesn't get clobbered: lookandfeeltool -a does not overwrite a font= set moments
# earlier.
#
# The same gap applies to Panel Colorizer's presetAutoloading (which app/widget id 446's blank-
# desktop "normal" state points at): it lives deep inside
# [plasma-org.kde.plasma.desktop-appletsrc][Containments][359][Applets][446][Configuration][General],
# not one of the known component types either, so a `defaults` entry for it (still present in each
# theme's contents/defaults, for documentation/portability) is silently ignored the same way font=
# was. Set it directly here via Plasma's scripting API instead.
#
# Usage: theme/apply-global-theme.sh ME-Citadel|YoRHaOS
set -euo pipefail

THEME="${1:-}"
JB_FIXED="JetBrains Mono Medium,10,-1,5,500,0,0,0,0,0,0,0,0,0,0,1,Regular,0,0"
JB_SMALL="JetBrains Mono Medium,8,-1,5,500,0,0,0,0,0,0,0,0,0,0,1,Regular,0,0"

case "$THEME" in
  ME-Citadel)
    FONT="Slider,10,-1,5,100,0,0,0,0,0,0,0,0,0,0,1,Regular,0,0"
    NORMAL_PRESET="ME-Panel-Clear"
    ;;
  YoRHaOS)
    FONT="Benguiat,10,-1,5,100,0,0,0,0,0,0,0,0,0,0,1,Regular,0,0"
    NORMAL_PRESET="ME-Panel-Opaque"
    ;;
  *)
    echo "usage: $0 ME-Citadel|YoRHaOS" >&2
    exit 1
    ;;
esac

kwriteconfig6 --file kdeglobals --group General --key font "$FONT"
kwriteconfig6 --file kdeglobals --group General --key menuFont "$FONT"
kwriteconfig6 --file kdeglobals --group General --key toolBarFont "$FONT"
kwriteconfig6 --file kdeglobals --group General --key fixed "$JB_FIXED"
kwriteconfig6 --file kdeglobals --group General --key smallestReadableFont "$JB_SMALL"
kwriteconfig6 --file kdeglobals --group WM --key activeFont "$FONT"

lookandfeeltool -a "$THEME"

qdbus6 org.kde.plasmashell /PlasmaShell org.kde.PlasmaShell.evaluateScript "
var ps = panels();
for (var i = 0; i < ps.length; i++) {
    var widgets = ps[i].widgets();
    for (var j = 0; j < widgets.length; j++) {
        var w = widgets[j];
        if (w.id == \"446\") {
            w.currentConfigGroup = [\"General\"];
            var obj = JSON.parse(w.readConfig(\"presetAutoloading\", \"\"));
            obj.normal = \"~/.config/panel-colorizer/presets/$NORMAL_PRESET\";
            w.writeConfig(\"presetAutoloading\", JSON.stringify(obj));
            w.reloadConfig();
        }
    }
}
" >/dev/null

echo "Applied $THEME (colour scheme, icons, cursor, splash, panel-colorizer state=$NORMAL_PRESET) and its fonts."
