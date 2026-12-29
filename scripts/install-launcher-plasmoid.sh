#!/usr/bin/env bash
# Installs the Normandy Launcher panel widget (plasmoid/io.github.terminus_star.normandy.launcher) for this user, and the D-Bus
# activation file that lets a click on it start normandy-launcher when it is not running.
# Run it yourself, from the project root:   bash scripts/install-launcher-plasmoid.sh
# What it writes (nothing else):
#   ~/.local/share/plasma/plasmoids/io.github.terminus_star.normandy.launcher/   (kpackagetool6 copies the package there)
#   ~/.local/share/dbus-1/services/io.github.terminus_star.NormandyLauncher.service
# Undo: see plasmoid/io.github.terminus_star.normandy.launcher/README.md ("Uninstall").
set -eu

project="$(dirname "$(readlink -f "$0")")/.."
package="$project/plasmoid/io.github.terminus_star.normandy.launcher"
service_file="$project/plasmoid/io.github.terminus_star.NormandyLauncher.service"
binary="$project/target/release/normandy-launcher"
installed="$HOME/.local/share/plasma/plasmoids/io.github.terminus_star.normandy.launcher"
services_dir="$HOME/.local/share/dbus-1/services"

# The activation file starts this exact binary; without a release build a click could not start the launcher.
if [ ! -x "$binary" ]; then
    echo "warning: $binary is missing; build it first: cargo build --release -p normandy-launcher" >&2
fi

# 1. The widget: upgrade it in place when it is installed already, otherwise install it.
if [ -d "$installed" ]; then
    kpackagetool6 --type Plasma/Applet --upgrade "$package"
else
    kpackagetool6 --type Plasma/Applet --install "$package"
fi

# 2. D-Bus activation: the session bus (dbus-broker) reads this directory; a call to io.github.terminus_star.NormandyLauncher while
# nothing owns the name then starts the binary (as a transient systemd unit, dbus-:1.N-io.github.terminus_star.NormandyLauncher@0).
mkdir -p "$services_dir"
cp "$service_file" "$services_dir/"
# The bus reads service files when it starts or reloads; its man page (dbus-broker-launch(1)) does not say it watches the
# directory, so ask it to reload now. Without the reload a click could not start the launcher until the next login.
if ! busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig; then
    echo "warning: the session bus did not reload its config; the click-to-start works after the next login" >&2
fi

cat <<'EOF'

Installed. Next steps:
  - Swap Kickoff for it: right-click the Kickoff button -> Show Alternatives... -> Normandy Launcher -> Switch.
    (Plasma copies Kickoff's settings, so the icon stays systems-alliance, and its Alt+F1 shortcut moves too.)
  - Or add it anew: right-click the panel -> Add Widgets... -> search "Normandy Launcher" -> drag it into the panel.
  - The Meta key opens it once it is the first launcher widget on the panels of the active screen.
  - Plasma reads an UPGRADED widget's QML only when plasmashell restarts (log out and in, or:
      systemctl --user restart plasma-plasmashell.service ).
EOF
