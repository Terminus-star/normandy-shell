#!/usr/bin/env bash
# Compatibility wrapper. The program was renamed (wm-tab-indicator -> sys-ally-tabbar -> normandy-tabbar) and this script is now
# normandy-tabbar-toggle.sh. The KDE autostart entry ~/.config/autostart/wm-tab-indicator.desktop still runs THIS old
# path, so it just hands over to the new script. Remove it once that entry is updated (or replaced by the systemd units).
exec "$(dirname "$(readlink -f "$0")")/normandy-tabbar-toggle.sh" "$@"
