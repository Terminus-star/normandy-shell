#!/usr/bin/env bash
# Points the desktop video wallpaper (Smart Video Wallpaper Reborn) of both desktops at the LOCAL copies in
# ~/.local/share/normandy-shell/wallpapers/ instead of ~/Videos, which is a link into the Windows drive
# (/mnt/windows), so the wallpaper keeps playing when that drive is not mounted.
#
# Run from the project root:   scripts/wallpaper-videos-local.sh
# It restarts plasmashell (the desktop and Plasma's panels blink once): plasmashell rewrites its config while it runs,
# so the change is made with it stopped. Only LastVideo and VideoUrls change; every other setting stays as it was.
# Undo:   systemctl --user stop plasma-plasmashell.service
#         cp scratch/wallpaper-backup/plasma-org.kde.plasma.desktop-appletsrc ~/.config/
#         systemctl --user start plasma-plasmashell.service
set -euo pipefail

FILE=plasma-org.kde.plasma.desktop-appletsrc
PLUGIN=luisbocanegra.smart.video.wallpaper.reborn
NEW="file://$HOME/.local/share/normandy-shell/wallpapers"

# 1. a copy of the current config, inside the project
mkdir -p scratch/wallpaper-backup
cp -p "$HOME/.config/$FILE" "scratch/wallpaper-backup/$FILE"

# 2. stop plasmashell so it cannot write its old values back
systemctl --user stop plasma-plasmashell.service

# 3. desktop 358 (laptop screen): the intro, then the loop
kwriteconfig6 --file "$FILE" --group Containments --group 358 --group Wallpaper --group "$PLUGIN" --group General \
    --key LastVideo "$NEW/citadel-loop.mp4"
kwriteconfig6 --file "$FILE" --group Containments --group 358 --group Wallpaper --group "$PLUGIN" --group General \
    --key VideoUrls "[{\"filename\":\"$NEW/citadel-intro.mp4\",\"enabled\":true,\"duration\":0,\"customDuration\":0,\"playbackRate\":0,\"alternativePlaybackRate\":0,\"loop\":false},{\"filename\":\"$NEW/citadel-loop.mp4\",\"enabled\":true,\"duration\":0,\"customDuration\":0,\"playbackRate\":0,\"alternativePlaybackRate\":0,\"loop\":true}]"

#    desktop 447 (second screen): the full loop
kwriteconfig6 --file "$FILE" --group Containments --group 447 --group Wallpaper --group "$PLUGIN" --group General \
    --key LastVideo "$NEW/citadel-full-loop.mp4"
kwriteconfig6 --file "$FILE" --group Containments --group 447 --group Wallpaper --group "$PLUGIN" --group General \
    --key VideoUrls "[{\"filename\":\"$NEW/citadel-full-loop.mp4\",\"enabled\":true,\"duration\":0,\"customDuration\":0,\"playbackRate\":0,\"alternativePlaybackRate\":0,\"loop\":false}]"

# 4. plasmashell back
systemctl --user start plasma-plasmashell.service

echo "Done. Wallpaper videos now come from $NEW (backup: scratch/wallpaper-backup/$FILE)."
