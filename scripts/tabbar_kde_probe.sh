#!/usr/bin/env bash
# Runs the repo's RELEASE tab bar on the LIVE KDE session for a few seconds and records what
# happens, to find out why it does nothing. It starts the program (which loads its KWin script
# through org.kde.kwin.Scripting), asks KWin and the program's own D-Bus service for their state,
# then stops it with SIGTERM so the KWin script is unloaded again.
#
#   bash scripts/tabbar_kde_probe.sh [seconds]       (run from the project root)
#
# Output: scratch/tabbar-kde/ (run.log = the program's own messages, state.txt = the checks).
# No screenshot is taken (it would show your whole screen); the program's IsVisible answer says
# whether a bar is up.
set -u
SECONDS_UP="${1:-8}"
BIN="tab-indicator/target/release/wm-tab-indicator"
OUT="scratch/tabbar-kde"
mkdir -p "$OUT"
: > "$OUT/state.txt"

if [ ! -x "$BIN" ]; then
    echo "no binary at $BIN: run cargo build --release --manifest-path tab-indicator/Cargo.toml" | tee -a "$OUT/state.txt"
    exit 1
fi

note() { echo "$*" >> "$OUT/state.txt"; }

"$BIN" > "$OUT/run.log" 2>&1 &
PID=$!
sleep "$SECONDS_UP"

note "pid $PID alive after ${SECONDS_UP}s: $(kill -0 "$PID" 2>/dev/null && echo yes || echo NO)"
note "IsVisible before opening a window: $(gdbus call --session --dest io.github.terminus_star.WmTabIndicatorService --object-path /io/github/terminus_star/WmTabIndicator --method io.github.terminus_star.WmTabIndicator.IsVisible 2>&1)"

# A bar shows with two or more windows on the desktop, so open one small test window (kitty) for a
# few seconds, see what the bar does, then close it again.
if [ "${OPEN_WINDOW:-0}" = "1" ]; then
    kitty --title "tab-bar probe window" > /dev/null 2>&1 &
    KPID=$!
    sleep 4
    note "IsVisible with a test window open: $(gdbus call --session --dest io.github.terminus_star.WmTabIndicatorService --object-path /io/github/terminus_star/WmTabIndicator --method io.github.terminus_star.WmTabIndicator.IsVisible 2>&1)"

    # Click test (needs WM_TAB_DEBUG=1): activate the OTHER window exactly as a tab click does,
    # then see in the log whether it became the active one.
    OTHER="$(python3 -I -c '
import re, sys
lines = [l for l in open(sys.argv[1]) if "tab-bar probe window" in l and "windows=[" in l]
if lines:
    seg = lines[-1].split("windows=[", 1)[1].split("] bars=")[0]
    for entry in seg.split("\", \""):
        m = re.search(r"\|(\{[0-9a-f-]+\})\|(ACTIVE|-)\|", entry)
        if m and "tab-bar probe window" not in entry:
            print(m.group(1)); break
' "$OUT/run.log")"
    note "click test: other window id = ${OTHER:-none found}"
    if [ -n "$OTHER" ]; then
        "$BIN" --activate "$OTHER" >> "$OUT/run.log" 2>&1
        sleep 2
        ACTIVE_NOW="$(python3 -I -c '
import re, sys
lines = [l for l in open(sys.argv[1]) if "windows=[" in l]
seg = lines[-1].split("windows=[", 1)[1].split("] bars=")[0]
m = re.search(r"\|(\{[0-9a-f-]+\})\|ACTIVE\|", seg)
print(m.group(1) if m else "none")
' "$OUT/run.log")"
        note "click test: active window after activating it = $ACTIVE_NOW ($( [ "$ACTIVE_NOW" = "$OTHER" ] && echo OK || echo DID-NOT-SWITCH ))"
    fi
    kill "$KPID" 2>/dev/null
    sleep 2
    note "IsVisible after closing it: $(gdbus call --session --dest io.github.terminus_star.WmTabIndicatorService --object-path /io/github/terminus_star/WmTabIndicator --method io.github.terminus_star.WmTabIndicator.IsVisible 2>&1)"
fi
note "KWin script loaded (io.github.terminus_star.WmTabIndicator): $(qdbus6 org.kde.KWin /Scripting org.kde.kwin.Scripting.isScriptLoaded io.github.terminus_star.WmTabIndicator 2>&1)"
note "service name owned: $(qdbus6 2>/dev/null | grep -c io.github.terminus_star.WmTabIndicatorService) (1 = yes)"
note "IsVisible: $(gdbus call --session --dest io.github.terminus_star.WmTabIndicatorService --object-path /io/github/terminus_star/WmTabIndicator --method io.github.terminus_star.WmTabIndicator.IsVisible 2>&1)"
note "layer-shell surfaces named wm-tab-indicator (KWin's view): $(qdbus6 org.kde.KWin /KWin org.kde.KWin.supportInformation 2>/dev/null | grep -ci 'wm-tab-indicator')"

kill -TERM "$PID" 2>/dev/null
sleep 2
note "after SIGTERM, pid alive: $(kill -0 "$PID" 2>/dev/null && echo STILL-RUNNING || echo gone)"
note "after SIGTERM, KWin script loaded: $(qdbus6 org.kde.KWin /Scripting org.kde.kwin.Scripting.isScriptLoaded io.github.terminus_star.WmTabIndicator 2>&1)"
