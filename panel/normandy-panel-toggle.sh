#!/usr/bin/env bash
# Toggles the Normandy panel (its own program, normandy-panel) on/off, like normandy-hud-toggle.sh does
# for the HUD: starts it if it isn't running, stops it if it is. The HUD and the tab indicator are not affected.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
# Built in the repository's Cargo workspace, whose shared target/ folder is one level up.
# The binary's canonical path (no "..") and an EXACT match of the whole command line: a copy started by another
# route (the `normandy` command, systemd, a different relative path) has the canonical path, and a plain substring
# match would miss it (the script then "started" a second copy instead of stopping the running one).
BIN="$(readlink -f "$SCRIPT_DIR/../target/release/normandy-panel")"

# With the systemd user services installed (the normandy-shell package, systemd/README.md) systemd runs the installed
# program: it restarts it after a crash and keeps the standalone and all-in-one setups from running together. This comes
# before the build-folder check, so a missing target/ does not matter then. Without them, the build is started directly.
UNIT="normandy-panel.service"
if systemctl --user cat "$UNIT" > /dev/null 2>&1; then
    if systemctl --user is-active --quiet "$UNIT"; then
        systemctl --user stop "$UNIT"
    else
        systemctl --user start "$UNIT"
    fi
    exit 0
fi

if [[ ! -x "$BIN" ]]; then
    echo "normandy-panel binary not found at $BIN — run 'cargo build --release --workspace' first." >&2
    exit 1
fi

if pgrep -fx "$BIN" > /dev/null; then
    pkill -fx "$BIN"
else
    nohup "$BIN" > /dev/null 2>&1 &
    disown
fi
