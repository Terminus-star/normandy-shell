# mass-effect-hud

A first GTK4/Rust recreation of the uploaded Rainmeter Clock, RAM+CPU, and Hdd widgets.

This is intentionally one lightweight process with three transparent layer-shell windows:

- a bottom clock/date bar stretched across the screen
- a CPU/RAM/swap panel anchored above the bar at the bottom-right
- a storage panel anchored above the bar at the bottom-left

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

- CPU/drive temperature depends on Linux hwmon labels; some laptops expose several temperature sensors and may need tuning. If the "Slider" font isn't installed system-wide, GTK/Cairo will silently fall back to a default font — the TTF is bundled in `assets/` but nothing loads it as an app-private font yet, so it still needs to be installed (e.g. `assets/Slider.TTF` → `~/.local/share/fonts/`, then `fc-cache -f`) for the intended look.
- Only the first four CPU cores are drawn, matching the original Rainmeter skin.
- Storage panel shows one drive only (preferring `/`) — the original's click-to-select buttons for up to three drives, and the drive-brand logo cycling next to them, aren't ported. `Stats::refresh_storage()` already collects up to `MAX_DRIVES` (3), so the data is there for a follow-up selector UI.
- Drive temperature only distinguishes NVMe (`nvme` hwmon chip) from everything else (`drivetemp` hwmon chip, often not loaded for USB/SATA drives) — with more than one drive of the same kind, it can't tell their sensors apart.
