#!/usr/bin/env bash
# Shows / hides the Normandy launcher (its own program, normandy-launcher): starts it (hidden) if it isn't running,
# otherwise tells the running copy to toggle, like panel/normandy-panel-toggle.sh does for the panel except that the
# launcher is meant to stay running and only show or hide its window.
#   normandy-launcher-toggle.sh          running: toggle the window.   Not running: start it (it starts hidden).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
# Built in the repository's Cargo workspace, whose shared target/ folder is one level up.
# The binary's canonical path (no "..") and an EXACT match of the whole command line: a copy started by another
# route has the canonical path, and a plain substring match could also hit this script's own command line.
BIN="$(readlink -f "$SCRIPT_DIR/../target/release/normandy-launcher")"

if [[ ! -x "$BIN" ]]; then
    echo "normandy-launcher binary not found at $BIN — run 'cargo build --release --workspace' first." >&2
    exit 1
fi

if pgrep -fx "$BIN" > /dev/null; then
    # the running launcher's own D-Bus method (no gapplication process, no GApplication action round trip)
    busctl --user call io.github.terminus_star.NormandyLauncher /io/github/terminus_star/NormandyLauncher/Control io.github.terminus_star.NormandyLauncher.Control Toggle
else
    nohup "$BIN" > /dev/null 2>&1 &
    disown
fi
