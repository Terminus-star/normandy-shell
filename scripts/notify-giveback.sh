#!/usr/bin/env bash
# Give the desktop's notifications back to plasmashell (plan-notifications section 11, step S8): the way back. Since 2026-11-30
# this is `normandy notify off` for the plasma route (stops the frontend and the engine, restarts plasmashell, starts a plain
# normandy-menu again); `normandy notify off --rust` is the old route's. The text below describes the Rust route.
#
# You run this from the project directory. What it does, in order:
#   1. Stops normandy-notify.service (if it is installed; otherwise there is nothing to stop).
#   2. Restarts plasma-plasmashell.service: it registers org.freedesktop.Notifications only at its own start.
#   3. Waits up to 20 s until plasmashell owns the fdo name again.
#   4. Prints `normandy notify status`.
#
# Our history file is left in place, unused. Nothing here removes a portal or service-file override; none exists yet.

set -eu

"$(dirname "$(readlink -f "$0")")/.."/target/release/normandy notify off
