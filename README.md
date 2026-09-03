# mass-effect-hud

A first GTK4/Rust recreation of the uploaded Rainmeter Clock and RAM+CPU widgets.

This is intentionally one lightweight process with two transparent layer-shell windows:

- a bottom clock/date bar stretched across the screen
- a CPU/RAM/swap panel anchored above the bar at the bottom-right

## Install dependencies

Arch / EndeavourOS / CachyOS:

```bash
sudo pacman -S rust gtk4 gtk4-layer-shell gdk-pixbuf2 cairo pango pkgconf
```

Fedora:

```bash
sudo dnf install rust cargo gtk4-devel gtk4-layer-shell-devel gdk-pixbuf2-devel cairo-devel pango-devel pkgconf-pkg-config
```

Debian / Ubuntu / KDE neon:

```bash
sudo apt install rustc cargo libgtk-4-dev libgtk4-layer-shell-dev libgdk-pixbuf-2.0-dev libcairo2-dev libpango1.0-dev pkg-config
```

## Run

```bash
cargo run --release
```

The app is designed for Wayland compositors that support layer-shell. KDE Plasma Wayland should work. GNOME Wayland usually will not, because GNOME does not expose layer-shell to normal clients.

## Current limitations

- The Rainmeter `Slider` font is not included in the ZIP, so GTK/Cairo will fall back if the font is missing.
- CPU temperature depends on Linux hwmon labels; some laptops expose several temperature sensors and may need tuning.
- Only the first four CPU cores are drawn, matching the original Rainmeter skin.
- Storage display is not added yet; that should be the next module.
