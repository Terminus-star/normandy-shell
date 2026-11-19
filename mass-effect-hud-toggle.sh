#!/usr/bin/env bash
# Compatibility wrapper. The project was renamed (mass-effect-hud -> sys-ally-hud -> normandy-hud) and this script is now
# normandy-hud-toggle.sh. The KDE autostart entry ~/.config/autostart/mass-effect-hud.desktop still runs THIS old path,
# so it just hands over to the new script. Remove it once that entry is updated (or replaced by the systemd units).
exec "$(dirname "$(readlink -f "$0")")/normandy-hud-toggle.sh" "$@"
