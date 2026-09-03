#!/usr/bin/env bash
# Toggles the Mass Effect HUD on/off. Meant to be invoked repeatedly — from an
# app launcher, a keybinding, etc. — each run flips the current state: starts
# the HUD if it isn't running, stops it if it is.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
BIN="$SCRIPT_DIR/target/release/mass-effect-hud"

if [[ ! -x "$BIN" ]]; then
    echo "mass-effect-hud binary not found at $BIN — run 'cargo build --release' first." >&2
    exit 1
fi

if pgrep -f "$BIN" > /dev/null; then
    pkill -f "$BIN"
else
    nohup "$BIN" > /dev/null 2>&1 &
    disown
fi
