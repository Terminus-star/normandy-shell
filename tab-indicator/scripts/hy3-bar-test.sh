#!/usr/bin/env bash
# Tests the tab bar's Hyprland source (hy3 tab groups) inside a NESTED Hyprland, with a second
# virtual output standing in for an external display. Same safety as the shell's nested test:
# a PRIVATE D-Bus (dbus-run-session), its own config (hypr/test.lua, never ~/.config/hypr),
# and everything it starts is stopped at the end.
#
# What it checks, in order:
#   1. hy3 loads; hy3's own tab bar is made invisible with hypr/hy3-skin.lua
#   2. a second output is added (the "external display")
#   3. the tab bar program starts and listens for its D-Bus signal VisibilityChanged
#   4. three windows on screen 1 -> one tab group -> a bar on screen 1 and none on screen 2
#   5. two windows on screen 2 -> a bar on screen 2 too
#   6. "clicking" a tab (--hypr-activate) makes that tab the active one
#   7. a fullscreen window hides the bar on its own screen only
#      (pictures: 7-screen1.png has no bar, 7-screen2-fullscreen.png still has one)
# Output: shots/hy3/ (text replies, pictures per output, the signal log).
# Build first:  cargo build     Run from the project root:  bash tab-indicator/scripts/hy3-bar-test.sh
set -u

APP="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$APP/shots/hy3"
CONF="$APP/hypr/test.lua"
SKIN="$APP/hypr/hy3-skin.lua"
BIN="$APP/target/debug/wm-tab-indicator"
PLUGIN=/usr/lib/libhy3.so

if [ -z "${WM_TAB_PRIVATE_BUS:-}" ]; then
    export WM_TAB_PRIVATE_BUS=1
    exec dbus-run-session -- bash "$0" "$@"
fi
mkdir -p "$OUT"
echo "private bus: $DBUS_SESSION_BUS_ADDRESS" > "$OUT/run.txt"

PIDS=()
cleanup() {
    for pid in "${PIDS[@]}"; do kill "$pid" 2>/dev/null; done
    if [ -n "${HYPR_PID:-}" ] && kill -0 "$HYPR_PID" 2>/dev/null; then
        "$BIN" --hypr-request 'dispatch hl.dsp.exit()' >> "$OUT/run.txt" 2>&1
        for _ in $(seq 1 50); do kill -0 "$HYPR_PID" 2>/dev/null || break; sleep 0.1; done
        kill "$HYPR_PID" 2>/dev/null
        sleep 0.5
        kill -9 "$HYPR_PID" 2>/dev/null
    fi
    # Stop services the private bus auto-started (portals etc.): only processes whose
    # environment points at THIS run's private bus address.
    BUS_PATH="${DBUS_SESSION_BUS_ADDRESS#unix:path=}"
    BUS_PATH="${BUS_PATH%%,*}"
    for pid in $(pgrep -u "$(id -u)"); do
        [ "$pid" = "$$" ] && continue
        if grep -qa "$BUS_PATH" "/proc/$pid/environ" 2>/dev/null; then
            echo "stopping bus-started $pid: $(tr '\0' ' ' < "/proc/$pid/cmdline" 2>/dev/null)" >> "$OUT/run.txt"
            kill "$pid" 2>/dev/null
        fi
    done
    echo "left running (should be empty):" >> "$OUT/run.txt"
    pgrep -a -P $$ >> "$OUT/run.txt" 2>&1
    pgrep -af "hypr/test.lua" >> "$OUT/run.txt" 2>&1
}
trap cleanup EXIT

Hyprland --config "$CONF" > "$OUT/hyprland.log" 2>&1 &
HYPR_PID=$!
SIG=""
WL=""
for _ in $(seq 1 100); do
    INFO="$(hyprctl instances 2>/dev/null | awk -v pid="$HYPR_PID" '
        /^instance /   { sig=$2; sub(":$", "", sig) }
        /pid: /        { p=$2 }
        /wl socket: /  { if (p == pid) { print sig, $3; exit } }')"
    if [ -n "$INFO" ]; then
        SIG="${INFO% *}"
        WL="${INFO#* }"
        break
    fi
    sleep 0.1
done
if [ -z "$SIG" ]; then
    echo "Hyprland did not come up; see hyprland.log" >> "$OUT/run.txt"
    exit 1
fi
export HYPRLAND_INSTANCE_SIGNATURE="$SIG"
export WAYLAND_DISPLAY="$WL"
unset DISPLAY
echo "signature: $SIG  wayland socket: $WL" >> "$OUT/run.txt"

req() { "$BIN" --hypr-request "$1" 2>&1; }
tabs() { "$BIN" --dump-tabs 2>&1; }

# 1. hy3 on, its own bar made invisible
{ echo "--- plugin load"; hyprctl plugin load "$PLUGIN" 2>&1;
  echo "--- layout"; req 'eval hl.config({ general = { layout = "hy3" } })';
  echo; echo "--- skin"; req "eval dofile(\"$SKIN\")"; } > "$OUT/1-setup.txt"

# 2. the "external display": a second (virtual) output to the right of the first
{ echo "--- create"; hyprctl output create headless EXT-1 2>&1;
  echo "--- place"; req 'eval hl.monitor({ output = "EXT-1", mode = "1280x720", position = "1280x0", scale = "1" })'; } > "$OUT/2-output.txt"
sleep 1
req monitors > "$OUT/2-monitors.txt"

# 3. the tab bar, and a listener for its visibility signal
"$BIN" > "$OUT/tabbar.log" 2>&1 &
PIDS+=($!)
gdbus monitor --session --dest io.github.terminus_star.WmTabIndicatorService > "$OUT/signals.txt" 2>&1 &
PIDS+=($!)
sleep 2
{ echo "IsVisible at start:"; gdbus call --session --dest io.github.terminus_star.WmTabIndicatorService --object-path /io/github/terminus_star/WmTabIndicator --method io.github.terminus_star.WmTabIndicator.IsVisible; } > "$OUT/3-visible-start.txt" 2>&1

# 4. three tabs on the first output
for n in A B C; do
    kitty --title "Tab $n" > /dev/null 2>&1 &
    PIDS+=($!)
    sleep 1.5
done
sleep 1
grim -o WAYLAND-1 "$OUT/4-screen1.png"
grim -o EXT-1 "$OUT/4-screen2-empty.png"
tabs > "$OUT/4-tabs.txt"
req clients > "$OUT/4-clients.txt"
{ echo "IsVisible with a 3-tab group:"; gdbus call --session --dest io.github.terminus_star.WmTabIndicatorService --object-path /io/github/terminus_star/WmTabIndicator --method io.github.terminus_star.WmTabIndicator.IsVisible; } > "$OUT/4-visible.txt" 2>&1

# 5. two tabs on the second output
req 'dispatch hl.dsp.focus({ monitor = "EXT-1" })' > "$OUT/5-focus-monitor.txt"
sleep 0.5
for n in X Y; do
    kitty --title "Ext $n" > /dev/null 2>&1 &
    PIDS+=($!)
    sleep 1.5
done
sleep 1
grim -o WAYLAND-1 "$OUT/5-screen1.png"
grim -o EXT-1 "$OUT/5-screen2.png"
tabs > "$OUT/5-tabs.txt"
req clients > "$OUT/5-clients.txt"

# 6. a click on the tab "Tab A": the same call the bar's click handler makes
ADDR="$(awk '/^Window /{addr=$2} /title: Tab A$/{print "0x" addr; exit}' "$OUT/5-clients.txt")"
echo "address of Tab A: $ADDR" > "$OUT/6-activate.txt"
"$BIN" --hypr-activate "$ADDR" >> "$OUT/6-activate.txt" 2>&1
sleep 1
tabs >> "$OUT/6-activate.txt"
grim -o WAYLAND-1 "$OUT/6-screen1-after-click.png"

# 7. fullscreen on the FOCUSED output (screen 1 after step 6): its bar must hide, screen 2's
#    stays (so "any bar visible" stays true)
req 'dispatch hl.dsp.window.fullscreen({ mode = "fullscreen", action = "set" })' > "$OUT/7-fullscreen-reply.txt"
sleep 1
tabs > "$OUT/7-tabs.txt"
grim -o WAYLAND-1 "$OUT/7-screen1.png"
grim -o EXT-1 "$OUT/7-screen2-fullscreen.png"
{ echo "IsVisible after fullscreen on screen 1 (screen 2's bar is still up, so true):"; gdbus call --session --dest io.github.terminus_star.WmTabIndicatorService --object-path /io/github/terminus_star/WmTabIndicator --method io.github.terminus_star.WmTabIndicator.IsVisible; } > "$OUT/7-visible.txt" 2>&1

echo "done" >> "$OUT/run.txt"
