#!/usr/bin/env python3
"""
Plays every MPRIS-PRIME browser-tab entry in turn, the way the HUD's Play/Pause key does, and reports how each one
behaved: did it start, how long did it take, and what did the extension say about the tab meanwhile (`prime:phase`:
loading / asleep / reviving / stuck / ready). It is the "test every tab" loop for the YouTube playback fix.

What it touches on your desktop (so you know before running it):
  - every tab entry gets a Play, one at a time, so tabs start playing for a moment. Each tab is muted for the test
    (MPRIS Volume 0) and paused again as soon as it plays; its volume is put back afterwards;
  - sleeping tabs are woken (reloaded) and tabs that do not start may be flashed to the front: that is the thing
    being tested;
  - whatever was playing when it started is paused first and resumed at the end, also if the script fails midway.

Usage (from the project directory):
  python3 scripts/youtube-tab-loop.py                 test all tab entries
  python3 scripts/youtube-tab-loop.py --list          only list the entries and their phases (touches nothing)
  python3 scripts/youtube-tab-loop.py --only 1542778529,1542778716     only these tab ids
  python3 scripts/youtube-tab-loop.py --timeout 25    seconds to wait for each tab to play (default 25)
Results are also written to scratch/tab-loop/last-run.txt.
Exit status: 0 when every tab started, 1 when some did not, 2 when nothing could be tested.
"""
import argparse
import re
import subprocess
import sys
import time
from pathlib import Path

PLAYER = "org.mpris.MediaPlayer2.Player"
OBJ = "/org/mpris/MediaPlayer2"
FAST_S = 2.0  # a start within this is "fast": no visible downtime


def busctl(*args, timeout=5):
    out = subprocess.run(["busctl", "--user", *args], capture_output=True, text=True, timeout=timeout)
    return out.returncode, out.stdout.strip(), out.stderr.strip()


def entries():
    """Bus names of every MPRIS-PRIME tab entry."""
    _, out, _ = busctl("list", "--no-pager")
    return sorted(line.split()[0] for line in out.splitlines() if "org.mpris.MediaPlayer2.mpris_prime." in line)


def prop(name, key):
    rc, out, _ = busctl("get-property", name, OBJ, PLAYER, key)
    return out if rc == 0 else ""


def status(name):
    m = re.search(r'"(\w+)"', prop(name, "PlaybackStatus"))
    return m.group(1) if m else "?"


def meta(name, key):
    m = re.search(r'"%s" s "((?:[^"\\]|\\.)*)"' % re.escape(key), prop(name, "Metadata"))
    return m.group(1) if m else ""


def volume(name):
    m = re.search(r"d ([0-9.]+)", prop(name, "Volume"))
    return float(m.group(1)) if m else None


def set_volume(name, v):
    busctl("set-property", name, OBJ, PLAYER, "Volume", "d", str(v))


def call(name, method):
    busctl("call", name, OBJ, PLAYER, method, timeout=8)


def tab_id(name):
    return name.rsplit("_t", 1)[-1]


def test_one(name, timeout):
    """Plays one entry and watches it. Returns a dict describing what happened."""
    tab = tab_id(name)
    title = meta(name, "xesam:title")[:42]
    start_phase = meta(name, "prime:phase") or "?"
    original_volume = volume(name)
    if original_volume is not None:
        set_volume(name, 0.0)          # muted for the test (a sleeping tab cannot take this; it stays as it is)
    t0 = time.monotonic()
    call(name, "Play")                 # what the HUD sends
    phases = [start_phase]
    started_at = None
    while time.monotonic() - t0 < timeout:
        time.sleep(0.25)
        ph = meta(name, "prime:phase") or "?"
        if ph != phases[-1]:
            phases.append(ph)
        if status(name) == "Playing":
            started_at = time.monotonic() - t0
            break
    # pause again right away, whether it started or not
    call(name, "Pause")
    for _ in range(12):
        if status(name) != "Playing":
            break
        time.sleep(0.25)
    if original_volume is not None:
        set_volume(name, original_volume)
    verdict = "FAIL" if started_at is None else ("OK" if started_at <= FAST_S else "SLOW")
    return {"tab": tab, "title": title, "start_phase": start_phase, "phases": phases, "seconds": started_at, "verdict": verdict}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--only", default="")
    ap.add_argument("--timeout", type=float, default=25.0)
    args = ap.parse_args()

    names = entries()
    if args.only:
        wanted = set(args.only.split(","))
        names = [n for n in names if tab_id(n) in wanted]
    if not names:
        print("no MPRIS-PRIME tab entries found")
        return 2

    if args.list:
        for n in names:
            print(f"t{tab_id(n):<12} {status(n):<8} phase={meta(n, 'prime:phase') or '-':<9} {meta(n, 'xesam:title')[:60]}")
        return 0

    playing_before = [n for n in names if status(n) == "Playing"]
    for n in playing_before:
        call(n, "Pause")
    results = []
    try:
        for n in names:
            r = test_one(n, args.timeout)
            results.append(r)
            when = "-" if r["seconds"] is None else f"{r['seconds']:.1f}s"
            print(f"{r['verdict']:<5} t{r['tab']:<12} {when:>6}  {' > '.join(r['phases']):<34} {r['title']}", flush=True)
            time.sleep(0.5)
    finally:
        for n in playing_before:      # put back what was playing
            call(n, "Play")

    fails = [r for r in results if r["verdict"] == "FAIL"]
    slow = [r for r in results if r["verdict"] == "SLOW"]
    summary = f"{len(results)} tabs: {len(results) - len(fails) - len(slow)} ok, {len(slow)} slow (> {FAST_S:.0f}s), {len(fails)} failed"
    print(summary)
    out_dir = Path("scratch/tab-loop")
    out_dir.mkdir(parents=True, exist_ok=True)
    lines = [f"{r['verdict']} t{r['tab']} {r['seconds']} {' > '.join(r['phases'])} {r['title']}" for r in results]
    (out_dir / "last-run.txt").write_text("\n".join(lines + [summary]) + "\n")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
