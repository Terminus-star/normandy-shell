#!/usr/bin/env python3
"""
Records every MPRIS playback command sent on the session bus (Play, Pause, PlayPause, Stop, Next, Previous, Seek,
SetPosition, ...) with WHO sent it, so a "tabs fight each other" incident can be read afterwards: one line per command,

    15:04:05.123  hud(pid 1234)           -> t1542782611  Pause

The sender is looked up from the bus (`busctl list`): the HUD shows as mass-effect-hud, KDE's media-key service as
kded6, the browser's own media controls as brave, and so on. Commands the BROWSER EXTENSION sends to a page (its own
retries) are not on the bus: read those from the host's `Diag` (the `events` list, see MPRIS-PRIME's README).

Usage (from the project directory):
  setsid -f python3 scripts/mpris-command-log.py      start it in the background; it writes scratch/mpris-commands.log
  pkill -f mpris-command-log.py                       stop it
It only listens (a bus monitor): it sends nothing and changes nothing.
"""
import json
import subprocess
import sys
import time
from pathlib import Path

LOG = Path("scratch/mpris-commands.log")
MATCH = "type='method_call',interface='org.mpris.MediaPlayer2.Player'"
owners = {}  # unique name -> "comm(pid N)"


def refresh_owners():
    out = subprocess.run(["busctl", "--user", "--json=short", "list"], capture_output=True, text=True).stdout
    try:
        for entry in json.loads(out):
            name = entry.get("name", "")
            if name.startswith(":"):
                owners[name] = f"{entry.get('process') or '?'}(pid {entry.get('pid')})"
    except (ValueError, TypeError):
        pass


def who(sender):
    if sender not in owners:
        refresh_owners()
    return owners.get(sender, sender)


def short(destination):
    tail = destination.rsplit(".", 1)[-1]
    return tail.split("_t")[-1] and "t" + tail.split("_t")[-1] if "_t" in tail else destination.replace("org.mpris.MediaPlayer2.", "")


def main():
    LOG.parent.mkdir(parents=True, exist_ok=True)
    refresh_owners()
    proc = subprocess.Popen(["busctl", "--user", "--json=short", "monitor", "--match", MATCH], stdout=subprocess.PIPE, text=True)
    with LOG.open("a", buffering=1) as log:
        log.write(f"--- recording started {time.strftime('%Y-%m-%d %H:%M:%S')} ---\n")
        for line in proc.stdout:
            try:
                m = json.loads(line)
            except ValueError:
                continue
            if m.get("type") != "method_call":
                continue
            stamp = time.strftime("%H:%M:%S", time.localtime(m["timestamp-realtime"] / 1e6)) + f".{int(m['timestamp-realtime'] % 1e6 / 1000):03d}"
            args = m.get("payload", {}).get("data", [])
            log.write(f"{stamp}  {who(m.get('sender', '?')):<26} -> {short(m.get('destination', '?')):<14} {m.get('member', '?')}{' ' + json.dumps(args) if args else ''}\n")


if __name__ == "__main__":
    sys.exit(main())
