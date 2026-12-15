#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Seifelden Abdelmonem
# SPDX-License-Identifier: 0BSD
#
# Runs a ytm-rs (Aeri) binary on throwaway folders, in an off-screen KWin, for SECONDS, then stops everything it
# started: it can't touch the installed app's data, its menu entry, its downloads folder, its running copy, its
# media controls or your desktop.
#
# Usage: bash scripts/ytm-rs-isolated-run.sh BINARY RUN_DIR SECONDS [VAR=value ...]
#   e.g. the binary makepkg just packaged, opened on Library › Local music, with a screenshot after 12 s:
#        bash scripts/ytm-rs-isolated-run.sh \
#          scratch/ytm-rs-makepkg/build/ytm-rs-normandy/pkg/ytm-rs-normandy/usr/lib/ytm-rs/ytm-rs \
#          scratch/ytm-rs-run 20 YTM_PAGE=local YTM_SCREENSHOT_AT=12 YTM_SCREENSHOT=$PWD/scratch/ytm-rs-run/local.png
# The local library still watches the real ~/Music (read only; its cache goes to RUN_DIR/data).
# Exit status 124 is timeout ending the run as asked.
set -eu

bin=$(realpath "$1")
run=$(realpath -m "$2")
secs=$3
shift 3

mkdir -p "$run/data" "$run/xdg-data" "$run/xdg-config" "$run/xdg-cache" "$run/music"
# The app refuses a runtime dir others can enter (deeplink.rs: private_dir).
install -d -m 700 "$run/runtime"
live=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}
unit=ytm-rs-isolated-run-$$

# YTM_DATA_DIR: settings, library cache, logs. YTM_MUSIC_DIR: the downloads folder (upstream's switch for test runs).
# XDG_DATA_HOME: the menu entry the app rewrites at launch (appicon.rs). XDG_CONFIG_HOME: the nested KWin's settings.
# XDG_RUNTIME_DIR: the app's own single-instance socket, or the launch would only wake the running copy and exit
# (main.rs: forward_show); the nested KWin's socket goes there too. Sound is still the session's, by absolute path.
# dbus-run-session: a private bus, so neither this copy's MPRIS player nor the nested KWin shows up in your session.
# kwin_wayland --virtual: an off-screen compositor with its own Xwayland (the app moves itself to X11 at start,
# open.rs), where the app's window is the only one, so it always gets frames to draw (a window hidden behind others
# on your desktop gets none, and never takes its screenshot). It exits when `timeout` ends the app.
status=0
systemd-run --user --scope --quiet --unit="$unit" \
    env -u WAYLAND_DISPLAY -u DISPLAY \
    YTM_DATA_DIR="$run/data" \
    YTM_MUSIC_DIR="$run/music" \
    XDG_DATA_HOME="$run/xdg-data" \
    XDG_CONFIG_HOME="$run/xdg-config" \
    XDG_CACHE_HOME="$run/xdg-cache" \
    XDG_RUNTIME_DIR="$run/runtime" \
    PIPEWIRE_RUNTIME_DIR="$live" \
    PULSE_SERVER="unix:$live/pulse/native" \
    "$@" \
    dbus-run-session -- \
    kwin_wayland --virtual --xwayland --no-lockscreen --no-global-shortcuts --no-kactivities \
        --width 1440 --height 900 --socket ytm-rs-test \
        --exit-with-session "timeout $secs $bin" \
    || status=$?

# Services the private bus started (desktop portals) can outlive it. They are in this run's scope (a cgroup), so
# stopping the scope ends them; when nothing is left the scope is already gone and this does nothing.
systemctl --user stop "$unit.scope" 2>/dev/null || true
exit "$status"
