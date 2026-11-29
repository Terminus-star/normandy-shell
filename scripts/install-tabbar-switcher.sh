#!/usr/bin/env bash
# Installs (or upgrades) the "Normandy Tab Bar" KWin task switcher package for this user:
#   tab-indicator/kwin-switcher/io.github.terminus_star.normandy.tabbar  ->  ~/.local/share/kwin/tabbox/io.github.terminus_star.normandy.tabbar/
# Run from the repo root:  bash scripts/install-tabbar-switcher.sh
#
# It does NOT select the switcher: KWin's settings stay exactly as they are. The commands to
# select it (and to go back) are printed at the end; running them is the owner's choice.
set -eu

package="tab-indicator/kwin-switcher/io.github.terminus_star.normandy.tabbar"
id="io.github.terminus_star.normandy.tabbar"

# --upgrade when it is already installed, --install the first time. kpackagetool6 --show
# exits non-zero for an unknown package.
if kpackagetool6 --type KWin/WindowSwitcher --show "$id" >/dev/null 2>&1; then
    kpackagetool6 --type KWin/WindowSwitcher --upgrade "$package"
else
    kpackagetool6 --type KWin/WindowSwitcher --install "$package"
fi

cat <<'EOF'

Installed. Nothing was changed in KWin's settings.

To use it for Alt+Tab (the primary switcher, kwinrc [TabBox]):
  System Settings > Window Management > Task Switcher > Main > Visualization: "Normandy Tab Bar"
or the same from a terminal:
  kwriteconfig6 --file kwinrc --group TabBox --key LayoutName io.github.terminus_star.normandy.tabbar
  qdbus6 org.kde.KWin /KWin reconfigure

Recommended with it (unverified on this machine): show the switcher without KWin's 90 ms delay, so
that even a quick Alt+Tab tap follows the tab bar's order (with the delay a tap released within
90 ms is decided by KWin alone, in its own recency order):
  kwriteconfig6 --file kwinrc --group TabBox --key DelayTime 0
  qdbus6 org.kde.KWin /KWin reconfigure

Untouched: the alternative switcher (kwinrc [TabBoxAlternative], Meta+Tab, KWin's Thumbnail
Grid). It is KWin's own and is drawn by kwin_wayland itself, without plasmashell.

To go back to KWin's default switcher:
  kwriteconfig6 --file kwinrc --group TabBox --key LayoutName --delete
  kwriteconfig6 --file kwinrc --group TabBox --key DelayTime --delete
  qdbus6 org.kde.KWin /KWin reconfigure
To remove the package:
  kpackagetool6 --type KWin/WindowSwitcher --remove io.github.terminus_star.normandy.tabbar
EOF
