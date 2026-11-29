#!/usr/bin/env bash
# Live test: the HUD's Play/Pause key minimizes a focused mpv on pause and brings it back on play.
# Run from the project directory, with the HUD running:   bash scripts/test-mpv-minimize.sh
# Needs the clip:  ffmpeg -f lavfi -i testsrc=duration=60:size=320x240:rate=30 -f lavfi -i sine=duration=60 \
#                         -shortest scratch/mpv-test-clip.mkv
#
# 1. starts a small, muted, WINDOWED mpv on the test clip, already playing, loading this repo's mpv script directly
#    (so the focus report is tested too, without installing anything into ~/.config/mpv)
# 2. presses the HUD's "playpause" shortcut twice through KDE's shortcut service (as the real key would)
# 3. after each press prints mpv's playback status (MPRIS) and what KWin says about the window: a one-shot KWin script
#    (scratch/kwin-probe.js) prints the window's `minimized` flag, read back from the journal. (mpv's own
#    `window-minimized` is no use on Wayland: the protocol never tells a client it was minimized.)
set -u

mpv --fullscreen=no --geometry=320x240 --volume=0 --pause=no --title="hud-minimize-test" \
    --script=assets/mpv/normandy-shell.lua scratch/mpv-test-clip.mkv > /dev/null 2>&1 &
MPV=$!
sleep 3   # mpv opens, takes the focus, mpv-mpris appears on the bus, the script reports "focused"

N=0
minimized() {
    N=$((N + 1))
    local since plugin id
    since=$(date '+%Y-%m-%d %H:%M:%S')
    plugin="hud-minimize-probe-$$-$N"   # a fresh name each time: a script that ran once does nothing again
    id=$(busctl --user call org.kde.KWin /Scripting org.kde.kwin.Scripting loadScript ss \
        "$PWD/scratch/kwin-probe.js" "$plugin" | cut -d' ' -f2)
    busctl --user call org.kde.KWin "/Scripting/Script$id" org.kde.kwin.Script run
    busctl --user call org.kde.KWin /Scripting org.kde.kwin.Scripting unloadScript s "$plugin" > /dev/null
    sleep 0.5
    journalctl --user --since "$since" --no-pager -o cat | grep -o "PROBE minimized=[a-z]*" | tail -1
}
press() {
    busctl --user call org.kde.kglobalaccel /component/normandy_hud \
        org.kde.kglobalaccel.Component invokeShortcut s playpause
}

echo "start:        $(playerctl -p mpv status 2>&1), $(minimized)"
press
sleep 2
echo "after key #1: $(playerctl -p mpv status 2>&1), $(minimized)   (want: Paused, minimized=true)"
press
sleep 2
echo "after key #2: $(playerctl -p mpv status 2>&1), $(minimized)   (want: Playing, minimized=false)"

kill "$MPV"
