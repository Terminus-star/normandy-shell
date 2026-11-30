#!/usr/bin/env bash
# Install the private "Mass Effect Normandy" sound theme for the current user.
#
# What it does: copies scratch/me-sound-theme/normandy (built by scratch/me-sound-theme/build.sh from
# your own Mass Effect game files) to ~/.local/share/sounds/normandy. KDE's "System Sounds" page
# (kcm_soundtheme) lists every folder in a sounds/ data dir that has an index.theme.
#
# What it does NOT do: change your active sound theme. Pick it yourself in System Settings, or:
#   kwriteconfig6 --file kdeglobals --group Sounds --key Theme normandy
# and to go back (your theme before this was "steam"; Plasma's default is "ocean"):
#   kwriteconfig6 --file kdeglobals --group Sounds --key Theme steam
#
# The audio is derived from game data: keep it private, never commit or share it.
# Run from the project root:  bash scripts/install-sound-theme.sh
set -euo pipefail

SRC="scratch/me-sound-theme/normandy"
DST="${XDG_DATA_HOME:-$HOME/.local/share}/sounds/normandy"

[ -f "$SRC/index.theme" ] || { echo "Theme not built yet: run  bash scratch/me-sound-theme/build.sh" >&2; exit 1; }

mkdir -p "$DST"
# -a keeps the alias symlinks (theme-demo -> desktop-login, ...) as symlinks
cp -a "$SRC/." "$DST/"

echo "Installed to $DST ($(du -sh "$DST" | cut -f1))."
echo "Active theme is unchanged. Choose 'Mass Effect Normandy' in System Settings > System Sounds."
