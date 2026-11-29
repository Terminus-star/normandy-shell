#!/usr/bin/env bash
# Installs the files-only launcher pop-up's desktop action (launcher/normandy-launcher-files.desktop) into the user's
# applications folder, then prints how to bind it to Alt+Space. It changes no shortcut itself. Run from anywhere:
#   bash scripts/install-launcher-filesearch.sh
#
# The action calls ToggleFileSearch over D-Bus with an EMPTY output and token:
#   gdbus call --session --dest io.github.terminus_star.NormandyLauncher \
#       --object-path /io/github/terminus_star/NormandyLauncher/Control \
#       --method io.github.terminus_star.NormandyLauncher.Control.ToggleFileSearch "" ""
# An empty output is handled like ToggleFrom's: `output_of` turns "" into None, `place_on(None)` leaves the output to the
# compositor, so the launcher lands on the output under the pointer / the active one, the same way Meta+Space does today.
set -eu

root="$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd)"
dest="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
install -Dm644 "$root/launcher/normandy-launcher-files.desktop" "$dest/normandy-launcher-files.desktop"

echo "Installed $dest/normandy-launcher-files.desktop"
echo
echo "To bind Alt+Space:"
echo "  1. Open System Settings > Keyboard > Shortcuts."
echo "  2. REMOVE KRunner's old Alt+Space binding first (search for KRunner / Run Command); otherwise it keeps the key"
echo "     and the new shortcut never fires."
echo "  3. Add a new Command or Script shortcut named \"Normandy file search\", set its command to:"
echo "       gtk-launch normandy-launcher-files"
echo "     and assign Alt+Space to it."
echo
echo "The desktop action passes no output: the launcher picks the output under the pointer or the active one, as Meta does."
echo "The launcher must be running (the normal Meta+Space launcher already is); gdbus then toggles the pop-up directly."
