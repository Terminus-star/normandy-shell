#!/usr/bin/env bash
# Toggles the Normandy HUD on/off. Meant to be invoked repeatedly — from an
# app launcher, a keybinding, etc. — each run flips the current state: starts
# the HUD if it isn't running, stops it if it is.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
# The binary's canonical path (no "..") and an EXACT match of the whole command line: a copy started by another
# route (the `normandy` command, systemd, a different relative path) has the canonical path, and a plain substring
# match would miss it (the script then "started" a second copy instead of stopping the running one).
BIN="$(readlink -f "$SCRIPT_DIR/target/release/normandy-hud")"

# With the systemd user services installed (the normandy-shell package, systemd/README.md) systemd runs the installed
# program: it restarts it after a crash and keeps the standalone and all-in-one setups from running together. This comes
# before the build-folder check, so a missing target/ does not matter then. Without them, the build is started directly.
UNIT="normandy-hud.service"
if systemctl --user cat "$UNIT" > /dev/null 2>&1; then
    if systemctl --user is-active --quiet "$UNIT"; then
        systemctl --user stop "$UNIT"
    else
        systemctl --user start "$UNIT"
    fi
    exit 0
fi

if [[ ! -x "$BIN" ]]; then
    echo "normandy-hud binary not found at $BIN — run 'cargo build --release' first." >&2
    exit 1
fi

# GTK's renderer for the HUD only (2026-11-29, measured in docs/learning-notes.md "H2b"): cairo draws on the CPU, so the HUD
# holds no GPU memory (-42 MB) and uses ~0.2 % less CPU; KWin uploads its images instead (~+0.2 % GPU). An exported
# GSK_RENDERER wins, so `GSK_RENDERER=vulkan ./normandy-hud-toggle.sh` (or deleting this default) brings back GTK's default.
HUD_RENDERER="${GSK_RENDERER:-cairo}"

if pgrep -fx "$BIN" > /dev/null; then
    pkill -fx "$BIN"
else
    GSK_RENDERER="$HUD_RENDERER" nohup "$BIN" > /dev/null 2>&1 &
    disown
fi
