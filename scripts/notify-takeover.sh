#!/usr/bin/env bash
# Switch the desktop's notifications to Normandy's server (plan-notifications section 11, step S8). Since 2026-11-30 the default
# route is the Plasma engine in normandy-menu (units normandy-notify-engine.service + normandy-notify-frontend.service);
# `normandy notify on --rust` is the old all-Rust one. Run `target/release/normandy notify on --dry-run` to read the steps first.
# The text below describes the Rust route (steps 1-3); the plasma route's steps are in control/README.md.
#
# You run this from the project directory. What it does, in order:
#   1. Refuses when normandy-notify.service is not installed (systemd/README.md has the install command).
#      It cannot tell whether a KIO job is running (there is no D-Bus method that lists the job views), so it prints a
#      warning: make sure no file copy is in progress, or its progress card is lost during the switch.
#   2. Stops plasma-plasmashell.service, waits up to 45 s until org.freedesktop.Notifications is free, starts
#      normandy-notify.service, and waits up to 10 s until it owns the notification, job and kuiserver names.
#   3. ALWAYS starts plasma-plasmashell.service again, even when a step failed (the rest of Plasma comes back; its
#      notification part fails because ours holds the names). All or nothing: if ours does not hold all three names
#      by then, it is stopped first, so plasmashell takes every name back instead of a split server.
#   4. Prints `normandy notify status`.
#
# The unit is installed but not enabled: a relog returns to Plasma (systemd/README.md).

set -eu

"$(dirname "$(readlink -f "$0")")/.."/target/release/normandy notify on
