#!/usr/bin/env bash
# Toggles the all-in-one host (normandy-host: HUD + tab bar + launcher + the ams file index daemon in one process).
# Starting it first stops the standalone programs (the host takes the HUD's app id and the launcher's name, and the
# modules would otherwise stay off in the host because the standalone copies hold their names); the standalone ams daemon
# is stopped through its own unit (amalgam-search.service) so it saves its index first. Stopping the host does not restart
# the standalone programs; run their own toggle scripts (and `systemctl --user start amalgam-search`) for that.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
TARGET="$SCRIPT_DIR/../target/release"
# The binary's canonical path (no "..") and an EXACT match of the whole command line: a copy started by another
# route (the `normandy` command, systemd, a different relative path) has the canonical path, and a plain substring
# match would miss it (the script then "started" a second copy instead of stopping the running one).
BIN="$(readlink -f "$TARGET/normandy-host")"

# With the systemd user services installed (the normandy-shell package, systemd/README.md) systemd runs the installed
# program: it restarts it after a crash and keeps the standalone and all-in-one setups from running together. This comes
# before the build-folder check, so a missing target/ does not matter then. Without them, the build is started directly.
UNIT="normandy-host.service"
if systemctl --user cat "$UNIT" > /dev/null 2>&1; then
    if systemctl --user is-active --quiet "$UNIT"; then
        systemctl --user stop "$UNIT"
    else
        systemctl --user start "$UNIT"
    fi
    exit 0
fi

if [[ ! -x "$BIN" ]]; then
    echo "normandy-host binary not found at $BIN — run 'cargo build --release --workspace' first." >&2
    exit 1
fi

if pgrep -fx "$BIN" > /dev/null; then
    pkill -fx "$BIN"
else
    for standalone in normandy-hud normandy-tabbar normandy-launcher; do
        pkill -f "release/$standalone\$" || true
    done
    systemctl --user stop amalgam-search.service 2> /dev/null || true
    # give them a moment to quit cleanly (the tab bar unloads its KWin script, names are released)
    for _ in $(seq 1 30); do
        pgrep -f "release/(normandy-hud|normandy-tabbar|normandy-launcher)\$" > /dev/null || break
        sleep 0.1
    done
    nohup "$BIN" > /dev/null 2>&1 &
    disown
fi
