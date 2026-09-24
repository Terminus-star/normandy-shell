# mass-effect-hud

A first GTK4/Rust recreation of the uploaded Rainmeter Clock, RAM+CPU, Hdd, and net widgets.

This is intentionally one lightweight process with four transparent layer-shell windows:

- a bottom clock/date bar stretched across the screen
- a CPU/RAM/swap panel anchored above the bar at the bottom-right
- a storage panel anchored above the bar at the bottom-left
- a network upload/download panel anchored top-left, matching the original

## Install dependencies

Arch / EndeavourOS / CachyOS:

```bash
sudo pacman -S rust gtk4 gtk4-layer-shell gdk-pixbuf2 cairo pango fontconfig pkgconf
```

Fedora:

```bash
sudo dnf install rust cargo gtk4-devel gtk4-layer-shell-devel gdk-pixbuf2-devel cairo-devel pango-devel fontconfig-devel pkgconf-pkg-config
```

Debian / Ubuntu / KDE neon:

```bash
sudo apt install rustc cargo libgtk-4-dev libgtk4-layer-shell-dev libgdk-pixbuf-2.0-dev libcairo2-dev libpango1.0-dev libfontconfig-dev pkg-config
```

(`fontconfig`/`fontconfig-devel`/`libfontconfig-dev` is normally already pulled in as a dependency of the GTK4 stack — called out explicitly here because the app links against it directly to register its bundled font.)

## Run

```bash
cargo run --release
```

The app is designed for Wayland compositors that support layer-shell. KDE Plasma Wayland should work. GNOME Wayland usually will not, because GNOME does not expose layer-shell to normal clients.

## Current limitations

- CPU/drive temperature depends on Linux hwmon labels; some laptops expose several temperature sensors and may need tuning.
- Only the first four CPU cores are drawn, matching the original Rainmeter skin.
- Storage panel's drive-selector buttons (up to `MAX_DRIVES`, 4) are clickable to switch between detected drives, matching the original's Drive1/2/3 buttons. Each drive is named after its real filesystem label (read from `/dev/disk/by-label`, the same thing a partition manager or file manager's sidebar shows) rather than its mount path, since Linux has no equivalent of a Windows drive letter; an unlabeled root filesystem shows as "root". EFI system partitions are filtered out (matched by label, since there's no cheap way to read the GPT partition type GUID without a proper library) so they can't crowd out a real drive. Display order is a fixed personal preference (`DRIVE_ORDER`) rather than something derived generically — a machine with different drives falls back to encounter order. The drive-brand logo icon is clickable too: it cycles through 4 variants and remembers the choice per drive (persisted to `~/.config/mass-effect-hud/storage-logos.txt`), matching the original's per-drive HDD#LogoNumber.
- Drive temperature only distinguishes NVMe (`nvme` hwmon chip) from everything else (`drivetemp` hwmon chip, often not loaded for USB/SATA drives) — with more than one drive of the same kind, it can't tell their sensors apart.
- Network panel sums every interface backed by real hardware (`/sys/class/net/*/device` exists), so Wi-Fi and Ethernet combine automatically when both are up — it deliberately excludes loopback, docker bridges, and VPN tunnels (tailscale, wireguard, ...), since a tunnel's traffic already gets counted via whatever physical interface actually carries it. The graph history isn't persisted — it starts empty (blank left side, filling in as data arrives) on every restart.
- All four HUD windows ignore other panels' reserved space (`EXCLUSIVE_ZONE` = -1 in `src/main.rs`), so they sit at fixed positions against the true screen edges and never move when the desktop panel is pinned, unpinned or auto-hides. (With the layer-shell default of 0 they were pushed up whenever the panel was pinned; that also explains the one earlier screenshot where the panel seemed to paint over the clock bar.) CPU/RAM and Storage are flush against the left/right edges. The consequence is that a visible bottom panel overlaps the clock bar's lowest ~40px, so its date/time text sits in the upper part of the bar's 90px height with ~40+px clear below it.
- GPU stats (usage, temperature, VRAM) only read AMD's `amdgpu` driver (`gpu_busy_percent` and `mem_info_vram_*` under `/sys/class/drm/card*/device`, plus its hwmon "edge" temperature) — this machine's only GPU. There's no portable sysfs equivalent to fall back to for other vendors the way CPU temperature can fall back to "some hwmon reading, even an unlabeled one"; on an Nvidia/Intel-only machine these read as absent (usage/temp show as if the sensor doesn't exist, VRAM chunk reads as 0). Power drain reads whichever hwmon chip names itself `BATx` (the same sensor KDE's own system-monitor widget uses) — it reads 0W honestly whenever the battery is neither charging nor discharging (e.g. idle on AC power), not because the sensor is missing.
- The CPU panel's three bars each show two stats: bar 1 is CPU usage (green, top half) + GPU usage (orange, bottom half), labeled "CPU/GPU Usage (%)"; bar 2 is CPU + GPU temperature, same split, labeled "CPU/GPU Temperature (°C)"; bar 3 merges the old Physical/Virtual Memory bars into one, showing VRAM used and RAM used as proportional side-by-side chunks (against a combined VRAM+RAM budget, since the two are different scales) with RAM free left as unpainted track, labeled "Memory Usage (GiB)". Each row's own two colored numbers (matching their bar's own segment colors) sit stacked in the narrow gap beside the bar rather than on the label's line — the label alone is already close to that row's full width, so a value column sharing its line collides with it; keeping numbers on the bar's own row was the original single-metric layout's approach too, just split into two stacked lines instead of one centered line.
