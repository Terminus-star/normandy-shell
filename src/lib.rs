//! The Normandy HUD as a start/stop module: the five panels per monitor (clock bar, CPU, storage, network, media),
//! their timers, the media client, the audio watcher, the media keys, the app actions (`popup-sddm`, `popup-kde`,
//! `mpv-state`) and the KWin window-report object. The program (src/main.rs) is only a thin shell around
//! `HudModule`; a later host program can run the module together with the other components in one process.
//!
//! Never twice: the module first asks for the D-Bus name `SERVICE` and only builds the HUD once it owns it; a second
//! copy finds the name taken and stays off (`on_refused`).

pub mod compositor;
pub mod media;
pub mod mediakeys;
pub mod popup;
mod style_me1;

use chrono::{Datelike, Local, Timelike};
use normandy_common::anim;
use normandy_common::audio;
use normandy_common::clock::{self, ClockFace, ClockSubscription, ClockTick};
use normandy_common::draw::*;
use normandy_common::hud_art::{self, background_path};
use normandy_common::kwin_report::fullscreen_outputs_of;
use gdk_pixbuf::Pixbuf;
use gtk::cairo::Context;
use gtk::prelude::*;
use gtk::{gdk, gio, glib, Application, ApplicationWindow, DrawingArea};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The module's guard name: only the copy that owns it builds the HUD.
pub const SERVICE: &str = "io.github.terminus_star.NormandyHudService";
/// The HUD's images: the repository's assets/ folder, or its packaged copy.
fn asset_dir() -> std::path::PathBuf {
    normandy_common::source_path("assets", concat!(env!("CARGO_MANIFEST_DIR"), "/assets"))
}

// Layer-shell exclusive zone for every HUD window. 0 means "stay clear of whatever space
// other surfaces have reserved", which pushes the whole HUD upward whenever the desktop
// panel is pinned (always visible) and lets it drop back when the panel auto-hides. -1
// means "ignore other surfaces' zones and sit against the true output edge", so the HUD
// never moves when the panel does. The cost is that a visible bottom panel overlaps the
// clock bar's lowest ~40px, which draw_clock_bar's text placement already accounts for.
const EXCLUSIVE_ZONE: i32 = -1;

// The two TOP-anchored panels (network, media) use 0 instead: "stay clear of whatever space
// other surfaces have reserved". With a top bar present (the tab-indicator's bar, a Plasma
// top panel, ...) they sit just below it instead of being drawn underneath it; with none they
// sit flush against the edge exactly as before. The cost, deliberate: when a top bar that
// shows and hides (the tab-indicator does, as windows open and close) appears or goes away,
// these panels move down or up by its height - the same movement the bottom panels would
// have shown under a pinned bottom panel, which is why they use -1 instead.
const TOP_PANEL_EXCLUSIVE_ZONE: i32 = 0;

const BAR_HEIGHT: i32 = 90;
const CPU_PANEL_W: i32 = 235;
const CPU_PANEL_H: i32 = 230;

// How many mounted drives we track at once. The original skin's Drive1/2/3 buttons
// only went up to 3; this machine alone has 4 drives worth showing (root, the
// Windows partition, and two external/removable drives), so this port goes one
// further.
const MAX_DRIVES: usize = 4;

// The display order of the drives is a personal preference, so it lives in popup.conf, not in code:
// `drive_order = root, OS, PortableSSD, Transcend` (labels, comma separated, most-used first; see
// `parse_drive_order`). Without that line the drives keep their encounter order (see refresh_storage).

// Storage panel's icon row geometry — shared between drawing and click hit-testing
// (drive_button_at, logo_icon_hit) so hit-testing can't drift out of sync with what's
// actually drawn. The background art's opaque interior spans nearly the panel's full
// 235px width at this row (measured directly against the real asset), so this row —
// and the label/value/bar columns below it — sit shifted right of a naive left-margin
// layout to actually use that width, rather than leaving it empty on the right.
const LOGO_ICON_X: f64 = 34.0;
const LOGO_ICON_Y: f64 = 66.0;
const LOGO_ICON_SIZE: f64 = 32.0;
const DRIVE_BUTTON_Y: f64 = 66.0;
const DRIVE_BUTTON_SIZE: f64 = 31.0;
const DRIVE_BUTTON_X: [f64; MAX_DRIVES] = [70.0, 107.0, 144.0, 181.0];

// Network panel geometry, matching the original skin's own coordinates directly —
// unlike the other panels, this background art's native size (300x130) is exactly
// what's used on screen, no rescaling to reconcile against a differently-shaped
// canvas, so there's no need to re-derive these from scratch.
const NET_PANEL_W: i32 = 300;
const NET_PANEL_H: i32 = 130;
const NET_GRAPH_X: f64 = 15.0;
const NET_GRAPH_Y: f64 = 45.0;
const NET_GRAPH_W: f64 = 270.0;
const NET_GRAPH_H: f64 = 56.0;
// One sample per pixel of graph width, at the shared 1-second refresh rate (the
// original ran its network meters twice as fast, Update=500 — not worth a second
// timer just for finer graph resolution).
const NET_HISTORY_LEN: usize = NET_GRAPH_W as usize;

// Media player widget (top-right). Coordinates below come from the original Rainmeter
// skin's Player.ini, whose background art is 300x130 like the network panel's, so they
// are used as-is. Buttons are 3-frame horizontal sprites: normal, hover, pressed.
const MEDIA_PANEL_W: i32 = 300;
const MEDIA_PANEL_H: i32 = 130;
// The media WINDOW is wider than the panel artwork by this strip on its left, so the player-volume slider can stick
// out past the frame's left edge. Everything inside is drawn and hit-tested in panel coordinates (x 0 = the artwork's
// left edge): the draw function shifts right by this much and the pointer handlers shift x back. Only the slider's
// rows of the strip take clicks (the window's input region, set in create_media_window); the rest passes through.
const MEDIA_LEFT_STRIP: i32 = 6;
const MEDIA_WINDOW_W: i32 = MEDIA_PANEL_W + MEDIA_LEFT_STRIP;
// Rainmeter font sizes are points; Cairo's set_font_size takes pixels (x 4/3).
const MEDIA_TEXT_PX: f64 = 13.0;
const MEDIA_BUTTON_TEXT_PX: f64 = 12.0;
const MEDIA_SMALL_TEXT_PX: f64 = 9.0;
// Top of the Prev/Play/Next label text. The buttons span y 105..123; the original skin put
// the labels at 107, which sits high in this art, so they are 3px lower to look centred.
const MEDIA_BUTTON_LABEL_Y: f64 = 110.0;
// Where the volume "n%" text sits (right-aligned, top of the glyphs) at the top right.
// The widened band at the top right is dark from y=5 to y=13 (art measured), centre y=9.5;
// digits are ~6.5px tall at 9px, so their top goes at about 6.25.
const MEDIA_VOLUME_TEXT_X: f64 = 296.0;
const MEDIA_VOLUME_TEXT_Y: f64 = 6.25;
// Opacity of a button (and its label) that can't be used right now.
const MEDIA_DISABLED_ALPHA: f64 = 0.4;
// Hit rectangles (x, y, w, h) of the clickable parts.
const MEDIA_PREV_RECT: (f64, f64, f64, f64) = (25.0, 105.0, 61.0, 18.0);
const MEDIA_PLAY_RECT: (f64, f64, f64, f64) = (90.0, 105.0, 59.0, 18.0);
const MEDIA_NEXT_RECT: (f64, f64, f64, f64) = (153.0, 105.0, 61.0, 18.0);
// Loop and shuffle sit where the original skin had the two volume chevrons, either side of
// the bar (now the progress bar).
// The bar row spans the full width between the left diagonal border (the art's edge is at
// x=1 down to y~91 and then slants 45 degrees, so x=17 is clear at y 85..97) and the cover
// frame (x=218): [loop] [<<] [ progress bar ] [>>] [shuffle]. The chevrons sit on the dark end
// caps of the bar image, which is squeezed horizontally to leave room for the outer buttons.
const MEDIA_LOOP_RECT: (f64, f64, f64, f64) = (17.0, 85.0, 19.0, 12.0);
const MEDIA_SEEK_BACK_RECT: (f64, f64, f64, f64) = (42.0, 85.0, 19.0, 12.0);
const MEDIA_SEEK_FWD_RECT: (f64, f64, f64, f64) = (165.0, 85.0, 19.0, 12.0);
const MEDIA_SHUFFLE_RECT: (f64, f64, f64, f64) = (190.0, 85.0, 19.0, 12.0);
// The dark pill behind the whole row runs from x=12 to x=214. The bar image is cut into three
// slices (see Assets::load): its dark left cap and right cap are stretched out under loop and
// shuffle while its blue track keeps the size of the progress area (x 63..163, which is also
// the fill and the click-to-seek area).
const MEDIA_PILL_X0: f64 = 12.0;
const MEDIA_PILL_X1: f64 = 214.0;
const MEDIA_PILL_Y: f64 = 82.0;
const MEDIA_PILL_H: f64 = 18.0;
const MEDIA_SEEK_RECT: (f64, f64, f64, f64) = (63.0, 84.0, 100.0, 14.0);
// How far the << and >> buttons jump, in microseconds.
const MEDIA_SEEK_STEP_US: i64 = 10_000_000;
// The album cover, frame included; clicking it brings the player's window to the front (on the
// playing tab for a browser).
const MEDIA_COVER_RECT: (f64, f64, f64, f64) = (218.0, 48.0, 74.0, 74.0);
// The volume readout at the top right, where the line widens; clicking it toggles mute.
const MEDIA_VOLUME_RECT: (f64, f64, f64, f64) = (248.0, 0.0, 52.0, 16.0);
// The shown player's own volume slider, vertical along the left edge: it follows the frame's straight left border
// (x 0-1 in media-background.png, straight from y 24 to y 92; below that the frame is chamfered), sticking out to the
// left of it into the window's extra strip (MEDIA_LEFT_STRIP), and fills from the bottom up with the theme accent
// gradient. A 3 px line (4 px while hovered or dragged) and a hit zone from the strip's left edge to x 14, so a finger
// can find it. The zone is tested after every other control, so it only gets the pixels they leave. Offered only when
// the shown player exposes MPRIS Volume.
const MEDIA_VOLUME_LINE_X: f64 = -3.0;
const MEDIA_VOLUME_LINE_W: f64 = 3.0;
const MEDIA_VOLUME_SLIDER_TOP: f64 = 26.0;
const MEDIA_VOLUME_SLIDER_H: f64 = 64.0; // bottom end at y 90, above the chamfer
const MEDIA_VOLUME_ZONE: (f64, f64, f64, f64) = (-MEDIA_LEFT_STRIP as f64, 22.0, 14.0 + MEDIA_LEFT_STRIP as f64, 72.0);
// The slider fill's gradient, bottom to top: a darker shade of the KDE accent up to the accent itself (#FF9241,
// the YAMIS icons' Highlight colour).
const MEDIA_VOLUME_FILL_BOTTOM: Rgb = Rgb(0xC8, 0x64, 0x1E);
const MEDIA_VOLUME_FILL_TOP: Rgb = Rgb(0xFF, 0x92, 0x41);
// Colours of the drawn loop/shuffle icons, taken from the blue and amber of the chevron art.
const MEDIA_ICON_BLUE: Rgb = Rgb(72, 132, 220);
const MEDIA_ICON_AMBER: Rgb = Rgb(255, 168, 40);
const MEDIA_ICON_PRESSED: Rgb = Rgb(255, 224, 140);
// Player selector arrows in the header strip (not in the original skin).
// Centred on the player name's text (its ink spans about y 10..18.6, centre ~14.3).
const MEDIA_PLAYER_PREV_RECT: (f64, f64, f64, f64) = (4.0, 4.3, 20.0, 20.0);
const MEDIA_PLAYER_NEXT_RECT: (f64, f64, f64, f64) = (190.0, 4.3, 20.0, 20.0);
// Tab buttons in the header strip, between the selector arrows and the volume readout; offered only for a browser tab
// of MPRIS-PRIME: "sleep" (the browser discards the tab) and the X (closes the tab in the browser).
const MEDIA_SLEEP_RECT: (f64, f64, f64, f64) = (212.0, 4.3, 16.0, 20.0);
const MEDIA_FORGET_RECT: (f64, f64, f64, f64) = (230.0, 4.3, 16.0, 20.0);
// The presence dot, just after the player's name (which is fitted into 150 px from x = 28).
const MEDIA_PRESENCE_POS: (f64, f64) = (184.0, 14.3);

/// Which look the HUD is drawn in. Both styles share every position, size and hit area; only the drawing differs
/// (`Classic` here in lib.rs, `Me1` in style_me1.rs).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum HudStyle {
    /// The Rainmeter-skin look (the default).
    #[default]
    Classic,
    /// Mass Effect 1's own HUD look inside the classic panel backgrounds (or private hi-res game renders of them):
    /// thin bars with a bright leading edge, the game's text colours and fonts.
    Me1,
}

impl HudStyle {
    /// Reads the `style = classic|me1` line (`#` starts a comment; case does not matter). No such line, or a value
    /// that is neither name, means `Classic`; the last valid line wins.
    pub fn parse(text: &str) -> HudStyle {
        let mut style = HudStyle::Classic;
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let Some((key, value)) = line.split_once('=') else { continue };
            if key.trim() != "style" {
                continue;
            }
            match value.trim().to_ascii_lowercase().as_str() {
                "classic" => style = HudStyle::Classic,
                "me1" => style = HudStyle::Me1,
                _ => {}
            }
        }
        style
    }

    /// The style named in `~/.config/normandy-shell/popup.conf` (the HUD's one config file, which `popup::Tuning`
    /// reads too and which ignores this line). Read when the HUD starts; clicking the CPU logo switches it live
    /// (`Assets::set_style`) and writes the choice back with `save`.
    pub fn load() -> HudStyle {
        fs::read_to_string(config_dir().join("popup.conf")).map(|text| HudStyle::parse(&text)).unwrap_or_default()
    }

    fn name(self) -> &'static str {
        match self {
            HudStyle::Classic => "classic",
            HudStyle::Me1 => "me1",
        }
    }

    pub fn toggled(self) -> HudStyle {
        match self {
            HudStyle::Classic => HudStyle::Me1,
            HudStyle::Me1 => HudStyle::Classic,
        }
    }

    /// `text` (the config file) with its style set to `self`: every `style = ...` line is replaced by one
    /// `style = <name>` line at the place of the first one (comments after `#` dropped from that line only); with no
    /// such line, it is appended. Every other line is kept as it was.
    pub fn with_style_line(self, text: &str) -> String {
        let new_line = format!("style = {}", self.name());
        let mut out: Vec<String> = Vec::new();
        let mut written = false;
        for line in text.lines() {
            let code = line.split('#').next().unwrap_or("");
            let is_style = code.split_once('=').is_some_and(|(key, _)| key.trim() == "style");
            if is_style {
                if !written {
                    out.push(new_line.clone());
                    written = true;
                }
            } else {
                out.push(line.to_string());
            }
        }
        if !written {
            out.push(new_line);
        }
        out.join("\n") + "\n"
    }

    /// Writes this style into popup.conf (creating the folder/file if needed); failures are only logged, since the
    /// switch itself has already happened on screen.
    fn save(self) {
        let path = config_dir().join("popup.conf");
        let old = fs::read_to_string(&path).unwrap_or_default();
        let result = fs::create_dir_all(config_dir()).and_then(|_| fs::write(&path, self.with_style_line(&old)));
        if let Err(e) = result {
            eprintln!("normandy-hud: could not save the style to {}: {e}", path.display());
        }
    }
}

/// Reads the `clock_seconds = on|off` line of popup.conf, parsed like `style =` (`#` starts a comment, case does not
/// matter, the last valid line wins). No such line, or any other value, means on: the seconds figure and the blinking
/// colon are shown, as the clock always did. Off draws hours:minutes with a steady colon, redrawn once a minute.
pub fn parse_clock_seconds(text: &str) -> bool {
    let mut on = true;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let Some((key, value)) = line.split_once('=') else { continue };
        if key.trim().to_ascii_lowercase() != "clock_seconds" {
            continue;
        }
        match value.trim().to_ascii_lowercase().as_str() {
            "on" => on = true,
            "off" => on = false,
            _ => {}
        }
    }
    on
}

/// The `clock_seconds` setting from `~/.config/normandy-shell/popup.conf` (on when the file or line is missing). Read
/// when the HUD starts and again whenever the media pop-up starts (`Hud::popup_start`, where popup.conf is re-read).
fn load_clock_seconds() -> bool {
    fs::read_to_string(config_dir().join("popup.conf")).map(|text| parse_clock_seconds(&text)).unwrap_or(true)
}

/// Reads the `drive_order = label, label, ...` line of popup.conf (`#` starts a comment, the key's case does not matter,
/// the last line wins; spaces around labels are dropped, empty items are skipped, a repeated label keeps its first
/// place). Example for the owner's machine: `drive_order = root, OS, PortableSSD, Transcend`. No such line, or an empty
/// one, gives an empty list: the drives then keep their encounter order. Labels that match no drive are simply never
/// used (see `drive_rank`).
pub fn parse_drive_order(text: &str) -> Vec<String> {
    let mut order = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let Some((key, value)) = line.split_once('=') else { continue };
        if key.trim().to_ascii_lowercase() != "drive_order" {
            continue;
        }
        order.clear();
        for label in value.split(',').map(str::trim).filter(|l| !l.is_empty()) {
            if !order.iter().any(|l| l == label) {
                order.push(label.to_string());
            }
        }
    }
    order
}

/// The sort key of the drive `label`: its place in `order`, or after all of them (the stable sort then keeps the
/// encounter order among the unlisted ones).
pub fn drive_rank(order: &[String], label: &str) -> usize {
    order.iter().position(|l| l == label).unwrap_or(usize::MAX)
}

/// The `drive_order` list from `~/.config/normandy-shell/popup.conf` (empty when the file or line is missing). Read
/// once, when the HUD starts.
fn load_drive_order() -> Vec<String> {
    fs::read_to_string(config_dir().join("popup.conf")).map(|text| parse_drive_order(&text)).unwrap_or_default()
}

/// The five panel backgrounds of one style.
#[derive(Clone)]
struct Backgrounds {
    clock: Pixbuf,
    cpu: Pixbuf,
    storage: Pixbuf,
    network: Pixbuf,
    media: Pixbuf,
}

#[derive(Clone)]
struct Assets {
    // The current style; switched live by clicking the CPU logo (`set_style`), so every panel reads it at draw time.
    style: Cell<HudStyle>,
    // Whether the clock bar shows seconds (popup.conf `clock_seconds`, see `parse_clock_seconds`); read at draw time.
    clock_seconds: Cell<bool>,
    // Both background sets stay loaded, so a switch needs no file access: classic = the repo's PNGs; me1 = private
    // hi-res game renders where installed, else the same PNGs.
    bg_classic: Backgrounds,
    bg_me1: Backgrounds,
    // Every panel's drawing area (weak, so a closed window is just skipped), redrawn together on a switch.
    areas: RefCell<Vec<glib::WeakRef<DrawingArea>>>,
    core: Pixbuf,
    empty_core: Pixbuf,
    amd_logo: Pixbuf,
    intel_logo: Pixbuf,
    // The original skin's 4 cycle-able drive-logo icons — clicking the logo (see
    // draw_storage_panel, logo_icon_hit) advances through these, per drive.
    storage_logo_icons: [Pixbuf; 4],
    // The original HDDButton.png (drawn dimmed for an unselected slot, see
    // draw_storage_panel) got dropped: it's a 2-state sprite sheet with no clean gap
    // between frames, and slicing it produced a "double icon" artifact. One real
    // asset drawn at two opacities is simpler and can't have that problem.
    storage_drive_button: Pixbuf,
    network_grid: Pixbuf,
    // The progress bar image cut into [left rim, left dark, blue track, right dark, right rim].
    media_bar: [Pixbuf; 5],
    // The << and >> chevron sheets (files still named volume-down/up from when they were the
    // volume buttons); now the seek -10 s / +10 s buttons.
    media_seek_back: [Pixbuf; 3],
    media_seek_fwd: [Pixbuf; 3],
    // Each of these is the 3 frames (normal, hover, pressed) cut out of one sprite sheet.
    media_prev: [Pixbuf; 3],
    media_play: [Pixbuf; 3],
    media_next: [Pixbuf; 3],
}

impl Assets {
    fn load() -> Self {
        let assets = Self::load_with(HudStyle::load());
        assets.clock_seconds.set(load_clock_seconds());
        assets
    }

    fn load_with(style: HudStyle) -> Self {
        let dir = asset_dir();
        let dir = dir.as_path();
        // A panel background: for style me1, a private higher-resolution render of the game's art in
        // `$XDG_DATA_HOME/normandy-shell/me1-art/<name>` wins when present (it is never shipped in the repo); otherwise,
        // and always for classic, the repo's PNG. draw_scaled_pixbuf resamples to device pixels, so a 2-4x image needs
        // no other change and stays sharp on a scaled output. (The choice is `hud_art::background_path`, shared with
        // the notification cards.)
        let backgrounds = |me1: bool| {
            let load = |name: &str| load_pixbuf(background_path(dir, name, me1));
            Backgrounds {
                clock: load("clock-background.png"),
                cpu: load("cpu-background.png"),
                storage: load("storage-background.png"),
                network: load("network-background.png"),
                media: load("media-background.png"),
            }
        };
        Self {
            style: Cell::new(style),
            clock_seconds: Cell::new(true),
            bg_classic: backgrounds(false),
            bg_me1: backgrounds(true),
            areas: RefCell::new(Vec::new()),
            core: load_pixbuf(dir.join("core.png")),
            empty_core: load_pixbuf(dir.join("empty-core.png")),
            amd_logo: load_pixbuf(dir.join("amd-logo.png")),
            intel_logo: load_pixbuf(dir.join("intel-logo.png")),
            storage_logo_icons: [
                load_pixbuf(dir.join("storage-logo-1.png")),
                load_pixbuf(dir.join("storage-logo-2.png")),
                load_pixbuf(dir.join("storage-logo-3.png")),
                load_pixbuf(dir.join("storage-logo-4.png")),
            ],
            storage_drive_button: load_pixbuf(dir.join("storage-drive-button.png")),
            network_grid: load_pixbuf(dir.join("network-grid.png")),
            media_bar: load_bar_slices(dir.join("media-volume-bar.png")),
            media_seek_back: load_frames(dir.join("media-volume-down.png")),
            media_seek_fwd: load_frames(dir.join("media-volume-up.png")),
            media_prev: load_frames(dir.join("media-prev.png")),
            media_play: load_frames(dir.join("media-play.png")),
            media_next: load_frames(dir.join("media-next.png")),
        }
    }

    fn style(&self) -> HudStyle {
        self.style.get()
    }

    fn clock_seconds(&self) -> bool {
        self.clock_seconds.get()
    }

    fn bg(&self) -> &Backgrounds {
        match self.style() {
            HudStyle::Classic => &self.bg_classic,
            HudStyle::Me1 => &self.bg_me1,
        }
    }

    fn clock_bg(&self) -> &Pixbuf {
        &self.bg().clock
    }

    fn cpu_bg(&self) -> &Pixbuf {
        &self.bg().cpu
    }

    fn storage_bg(&self) -> &Pixbuf {
        &self.bg().storage
    }

    fn network_bg(&self) -> &Pixbuf {
        &self.bg().network
    }

    fn media_bg(&self) -> &Pixbuf {
        &self.bg().media
    }

    /// Adds a drawing area to the set redrawn when the style changes.
    fn register(&self, area: &DrawingArea) {
        self.areas.borrow_mut().push(area.downgrade());
    }

    /// Switches every panel to `style` at once (redraws all registered areas) and saves the choice.
    fn set_style(&self, style: HudStyle) {
        self.style.set(style);
        self.areas.borrow_mut().retain(|weak| weak.upgrade().is_some());
        for area in self.areas.borrow().iter().filter_map(|weak| weak.upgrade()) {
            area.queue_draw();
        }
        style.save();
    }
}

/// Splits the 189x18 progress-bar image (columns measured from the art) into its left rim
/// (x 0..9, the rounded end), flat dark left cap (9..23), blue track (23..166), flat dark right
/// cap (166..180) and right rim (180..189). Only the flat dark parts are stretched when the pill
/// is widened; stretching the rims too would smear their corner pixels into stair-steps.
fn load_bar_slices(path: PathBuf) -> [Pixbuf; 5] {
    let bar = load_pixbuf(path);
    let h = bar.height();
    [
        bar.new_subpixbuf(0, 0, 9, h),
        bar.new_subpixbuf(9, 0, 14, h),
        bar.new_subpixbuf(23, 0, 143, h),
        bar.new_subpixbuf(166, 0, 14, h),
        bar.new_subpixbuf(180, 0, 9, h),
    ]
}

/// Cuts a sprite sheet of three equal frames laid out left to right into three Pixbufs.
/// `new_subpixbuf` shares the sheet's pixels instead of copying them.
fn load_frames(path: PathBuf) -> [Pixbuf; 3] {
    let sheet = load_pixbuf(path);
    let (w, h) = (sheet.width() / 3, sheet.height());
    std::array::from_fn(|i| sheet.new_subpixbuf(i as i32 * w, 0, w, h))
}

fn load_pixbuf(path: PathBuf) -> Pixbuf {
    Pixbuf::from_file(&path).unwrap_or_else(|err| {
        panic!("failed to load asset {}: {err}", path.display());
    })
}


const COLOR_BAR: Rgb = Rgb(82, 226, 128);
const COLOR_FONT: Rgb = Rgb(204, 255, 255);
const COLOR_ROUND: Rgb = Rgb(71, 187, 228);
const COLOR_DARK: Rgb = Rgb(5, 27, 52);
// Network panel's upload/download line-graph colors. Upload reuses COLOR_ROUND —
// the original skin's own Upload.png swatch and upload LineColor are that exact
// blue (71,187,228) already, not a coincidence worth a separate constant for.
const COLOR_DOWNLOAD: Rgb = Rgb(255, 156, 91);

#[derive(Clone, Copy, Default)]
struct CpuSnap {
    total: u64,
    idle: u64,
}

#[derive(Clone, Copy, Default)]
struct DiskSnap {
    read_sectors: u64,
    write_sectors: u64,
}

#[derive(Clone, Copy, Default)]
struct NetSnap {
    rx_bytes: u64,
    tx_bytes: u64,
}

/// What the storage panel's top row shows for a drive that has no temperature (an SD card has no
/// sensor and no wear counter at all, so true "drive health" does not exist for it): the
/// filesystem's own health where it keeps some, otherwise how much has been written.
#[derive(Clone, Copy)]
struct DriveHealth {
    /// ext4's `errors_count` for this filesystem; None on any other filesystem.
    fs_errors: Option<u64>,
    /// Bytes written: over the filesystem's whole life when `fs_errors` is Some (ext4 keeps that),
    /// otherwise since boot (from /proc/diskstats).
    written_bytes: u64,
}

#[derive(Clone, Default)]
struct DriveStats {
    /// What the panel displays as the drive's name — the filesystem's real label
    /// when it has one (read from /dev/disk/by-label, the same thing a partition
    /// manager or file manager's sidebar shows), since that's the actual Linux
    /// equivalent of a Windows drive letter. "root" for an unlabeled "/", or the
    /// mount point's last path component otherwise. See label_for_drive().
    label: String,
    /// Real mount path, e.g. "/" or "/mnt/PortableSSD" — used for statvfs, not shown.
    /// Like `device`, only read transiently while building this struct; kept here
    /// too since it's the obvious place to look when debugging a `label`.
    #[allow(dead_code)]
    mount_point: String,
    /// Kernel device name as it appears in /proc/diskstats, e.g. "nvme0n1p3". Only
    /// used transiently while building this struct (read_drive_temp_c, diskstats
    /// lookups) — kept on the struct too since it's cheap and genuinely useful for
    /// debugging which physical device a panel entry maps to.
    #[allow(dead_code)]
    device: String,
    total: u64,
    used: u64,
    free: u64,
    used_percent: f64,
    read_bps: f64,
    write_bps: f64,
    temp_c: Option<f64>,
    /// Only set when `temp_c` is None; the panel shows it in the temperature row's place.
    health: Option<DriveHealth>,
}

/// How often the storage panel's shown drive is read (owner, 2026-11-29: every 10 s, and only that drive).
const STORAGE_PERIOD: Duration = Duration::from_secs(10);

/// One mounted drive as found by `Stats::scan_drive_layout`: what is slow to work out, kept until /proc/mounts changes.
#[derive(Clone)]
struct DriveSlot {
    label: String,
    mount_point: String,
    /// as in /proc/diskstats, e.g. "dm-1"
    device: String,
    /// the physical disk underneath (`physical_disk`), e.g. "nvme0n1"
    disk: String,
    /// its hwmon temperature input, looked up at the drive's first reading: Some(None) = none found (smartctl is asked
    /// instead), None = not looked up yet (or the last one stopped reading)
    temp_path: Option<Option<PathBuf>>,
}

/// Whether `refresh_storage` reads now: when its time has come (`next`), or at once when the shown drive changed
/// (`shown` is the panel's drive now, `last` the one read last).
fn storage_due(next: Option<Instant>, now: Instant, shown: &Option<String>, last: &Option<String>) -> bool {
    next.is_none_or(|t| now >= t) || shown != last
}

/// Sensor file paths found once by the find_* discovery walks and then reused every tick.
/// Rediscovering them each second was the HUD's whole CPU cost: the walk reads every
/// hwmon chip's temperature files, and a few chips on this machine are slow to read
/// (Wi-Fi ~2.6ms, each NVMe temp ~1.3ms per read) while the sensors actually wanted
/// (amdgpu, k10temp, battery, gpu_busy_percent) take ~0.015-0.04ms. A path that stops
/// reading (module reload, device removed) is dropped and rediscovered; a sensor that
/// was never found is retried only every SENSOR_RESCAN_TICKS ticks, so a machine
/// without one doesn't pay for a full walk every second either.
#[derive(Default)]
struct SensorPaths {
    cpu_temp: Option<PathBuf>,
    gpu_temp: Option<PathBuf>,
    gpu_device: Option<PathBuf>,
    power: Option<PathBuf>,
    resolve_in: u32,
}

const SENSOR_RESCAN_TICKS: u32 = 60;

/// Drive temperatures for disks with no hwmon chip (USB SSDs, SATA without the `drivetemp`
/// module), read by running `smartctl` (smartmontools) in a BACKGROUND thread: it can take
/// seconds, most of all when it wakes a sleeping USB drive, and the HUD's UI thread must
/// never wait on it. The UI only ever reads the cached value (see `SmartTemps::get`).
/// Cloning shares the same cache.
#[derive(Default, Clone)]
struct SmartTemps(Arc<Mutex<HashMap<String, SmartEntry>>>);

#[derive(Default)]
struct SmartEntry {
    /// The `smartctl -d` mode that worked for this disk ("" = no -d argument, smartctl's own
    /// guess). None until one has worked.
    mode: Option<String>,
    temp_c: Option<f64>,
    /// Earliest time for the next background read; None = as soon as asked.
    next_try: Option<Instant>,
    /// A background read is in flight, so don't start another.
    running: bool,
}

/// Re-read a working drive this often. Every read of a USB SSD can keep it from sleeping
/// deeply, so this is slow on purpose.
const SMART_POLL: Duration = Duration::from_secs(60);
/// After a failed read (no smartctl, no permission, a bridge that passes nothing through),
/// wait this long: it can start working later, e.g. once a udev rule gives access.
const SMART_RETRY: Duration = Duration::from_secs(600);
/// USB-to-NVMe/SATA bridges need to be told which SCSI command set to use. Tried in this order,
/// and the first mode that returns a real temperature is remembered. (sntrealtek answers many
/// drives with an all-zero table, which parse_smartctl_temp rejects, so it goes late.)
const SMART_MODES: [&str; 5] = ["", "sntasmedia", "sntjmicron", "sntrealtek", "sat"];

impl SmartTemps {
    /// The last temperature read for the whole disk `disk` (e.g. "sda"), and starts a
    /// background refresh when one is due. Never blocks.
    fn get(&self, disk: &str) -> Option<f64> {
        let mut map = self.0.lock().ok()?;
        let entry = map.entry(disk.to_string()).or_default();
        let result = entry.temp_c;
        let due = !entry.running && entry.next_try.map_or(true, |t| Instant::now() >= t);
        if due {
            entry.running = true;
            let known_mode = entry.mode.clone();
            let shared = self.0.clone();
            let disk = disk.to_string();
            std::thread::spawn(move || {
                let (mode, temp_c) = probe_smart_temp(&disk, known_mode);
                if let Ok(mut map) = shared.lock() {
                    let entry = map.entry(disk).or_default();
                    entry.running = false;
                    entry.mode = mode;
                    entry.temp_c = temp_c;
                    let wait = if temp_c.is_some() { SMART_POLL } else { SMART_RETRY };
                    entry.next_try = Some(Instant::now() + wait);
                }
            });
        }
        result
    }
}

#[derive(Default)]
struct Stats {
    sensors: SensorPaths,
    cpu_vendor: CpuVendor,
    cpu_count: usize,
    cpu_percent: f64,
    core_percent: Vec<f64>,
    cpu_ghz: f64,
    cpu_temp_c: Option<f64>,
    mem_total: u64,
    mem_used: u64,
    mem_percent: f64,
    swap_total: u64,
    swap_used: u64,
    swap_percent: f64,
    /// None (not just 0.0) when this machine has no GPU busy/temp sensor to read —
    /// same "sensor may not exist" reasoning as cpu_temp_c, since a dual usage/temp
    /// bar needs to render a partial/no-op fill rather than a confident 0% for
    /// hardware it can't actually see.
    gpu_percent: Option<f64>,
    gpu_temp_c: Option<f64>,
    vram_used: u64,
    vram_total: u64,
    /// GTT (system RAM the GPU has mapped, i.e. VRAM overflow) in bytes; None when the
    /// driver doesn't expose mem_info_gtt_used, so the memory row falls back to VRAM only.
    gtt_used: Option<u64>,
    /// GPU shader clock in GHz, from amdgpu's hwmon `freq1_input`; None when not exposed.
    gpu_ghz: Option<f64>,
    power_watts: Option<f64>,
    last_cpu: Vec<CpuSnap>,
    drives: Vec<DriveStats>,
    /// Background smartctl readings for drives hwmon can't see (see SmartTemps).
    smart: SmartTemps,
    /// The mounted drives as last scanned (`scan_drive_layout`) and the /proc/mounts text they were scanned from.
    drive_layout: Vec<DriveSlot>,
    mounts_seen: String,
    /// When the shown drive is read next, which drive (label) the last reading was for, and that drive's last
    /// /proc/diskstats sample with its time, for the read / write rate (see `refresh_storage`).
    storage_next: Option<Instant>,
    storage_shown: Option<String>,
    storage_last: Option<(String, DiskSnap, Instant)>,
    /// Which entry in `drives` the storage panel currently shows — set by clicking
    /// one of its selector buttons. Clamped against `drives.len()` at draw time
    /// rather than here, since the drive list itself can change size on refresh.
    selected_drive: usize,
    /// Drive label -> which of the 4 storage_logo_icons it's showing, matching the
    /// original skin's per-drive HDD#LogoNumber. Persisted to disk (see
    /// load_logo_presets/save_logo_presets) so a choice survives a restart, and keyed
    /// by label (not index) so it stays attached to "PortableSSD" even if drives are
    /// detected in a different order or one is temporarily unplugged.
    logo_presets: HashMap<String, usize>,
    download_bps: f64,
    upload_bps: f64,
    /// Rolling per-second samples for the scrolling graph, oldest first, capped at
    /// NET_HISTORY_LEN (one sample per pixel of graph width).
    download_history: VecDeque<f64>,
    upload_history: VecDeque<f64>,
    last_net: NetSnap,
    /// False until the first refresh_network() call establishes a baseline. Without
    /// this, that first call would compute rx_bytes_since_boot - 0 as if all of it
    /// arrived in one second — the same trap refresh_cpu (via last_cpu.len()) and
    /// refresh_storage (via storage_last) already avoid for their own counters.
    has_net_baseline: bool,
    /// Drive labels in the user's display order (popup.conf `drive_order`); empty: encounter order.
    drive_order: Vec<String>,
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum CpuVendor {
    Intel,
    Amd,
    #[default]
    Unknown,
}

impl Stats {
    fn new() -> Self {
        let mut stats = Self::default();
        stats.cpu_vendor = read_cpu_vendor();
        stats.logo_presets = load_logo_presets();
        stats.drive_order = load_drive_order();
        stats.refresh();
        stats
    }

    fn refresh(&mut self) {
        self.refresh_cpu();
        self.refresh_memory();
        self.cpu_ghz = read_cpu_ghz().unwrap_or(0.0);
        self.refresh_sensors();
        self.refresh_storage();
        self.refresh_network();
    }

    /// CPU/GPU temperature, GPU usage/VRAM and battery power, read from the paths cached
    /// in self.sensors (see SensorPaths for why they're cached, not rediscovered).
    fn refresh_sensors(&mut self) {
        let s = &mut self.sensors;

        if s.cpu_temp.is_none() || s.gpu_temp.is_none() || s.gpu_device.is_none() || s.power.is_none() {
            if s.resolve_in == 0 {
                if s.cpu_temp.is_none() {
                    s.cpu_temp = find_cpu_temp_path();
                }
                if s.gpu_temp.is_none() {
                    s.gpu_temp = find_gpu_temp_path();
                }
                if s.gpu_device.is_none() {
                    s.gpu_device = find_gpu_device();
                }
                if s.power.is_none() {
                    s.power = find_power_path();
                }
                s.resolve_in = SENSOR_RESCAN_TICKS;
            } else {
                s.resolve_in -= 1;
            }
        }

        // GPU busy %, clock and temperature from one gpu_metrics read where the GPU has it (one firmware query instead
        // of three); each falls back to its own file if missing
        let metrics = s.gpu_device.as_deref().and_then(read_gpu_metrics).unwrap_or_default();
        self.cpu_temp_c = read_or_drop(&mut s.cpu_temp, &mut s.resolve_in, |p| read_temp_c(p));
        self.gpu_temp_c = match metrics.temp_c {
            Some(c) => Some(c),
            None => read_or_drop(&mut s.gpu_temp, &mut s.resolve_in, |p| read_temp_c(p)),
        };
        self.power_watts = read_or_drop(&mut s.power, &mut s.resolve_in, |p| read_power_watts(p));

        let (percent, vram) = match s.gpu_device.as_deref() {
            Some(dev) => (metrics.busy_percent.or_else(|| read_gpu_usage_percent(dev)), read_gpu_vram(dev)),
            None => (None, None),
        };
        if s.gpu_device.is_some() && percent.is_none() && vram.is_none() {
            s.gpu_device = None;
            s.resolve_in = 0;
        }
        self.gpu_percent = percent;
        let (used, total) = vram.unwrap_or((0, 0));
        self.vram_used = used;
        self.vram_total = total;
        self.gtt_used = s.gpu_device.as_deref().and_then(read_gpu_gtt);
        self.gpu_ghz = metrics.ghz.or_else(|| s.gpu_device.as_deref().and_then(read_gpu_ghz));
    }

    fn refresh_cpu(&mut self) {
        let snaps = read_cpu_snaps();
        if snaps.is_empty() {
            return;
        }

        self.cpu_count = snaps.len().saturating_sub(1);

        if self.last_cpu.len() == snaps.len() {
            let mut usage = Vec::with_capacity(snaps.len());
            for (old, new) in self.last_cpu.iter().zip(snaps.iter()) {
                let total_delta = new.total.saturating_sub(old.total);
                let idle_delta = new.idle.saturating_sub(old.idle);
                let used = total_delta.saturating_sub(idle_delta);
                let pct = if total_delta == 0 {
                    0.0
                } else {
                    used as f64 * 100.0 / total_delta as f64
                };
                usage.push(pct.clamp(0.0, 100.0));
            }
            self.cpu_percent = usage.first().copied().unwrap_or(0.0);
            self.core_percent = usage.into_iter().skip(1).collect();
        }

        self.last_cpu = snaps;
    }

    fn refresh_memory(&mut self) {
        let mem = read_meminfo();
        self.mem_total = mem.mem_total;
        self.mem_used = mem.mem_total.saturating_sub(mem.mem_available);
        self.mem_percent = percent(self.mem_used, self.mem_total);

        self.swap_total = mem.swap_total;
        self.swap_used = mem.swap_total.saturating_sub(mem.swap_free);
        self.swap_percent = percent(self.swap_used, self.swap_total);
    }

    /// The storage panel's numbers (owner, 2026-11-29): only the drive the panel shows is read, every STORAGE_PERIOD, or
    /// at the next tick when another drive is picked; the other drives are not read at all. The slow part (which mounts,
    /// their labels, physical disks and temperature sensors: device-link resolution and an hwmon walk) is scanned only
    /// when /proc/mounts changes (`scan_drive_layout`). Doing all of that every second for every drive was most of the HUD's
    /// background CPU (perf: the temperature reads alone 16 %; strace: ~44 hwmon name opens and dozens of readlinks a second).
    fn refresh_storage(&mut self) {
        let shown = self.drives.get(self.selected_drive.min(self.drives.len().saturating_sub(1))).map(|d| d.label.clone());
        let now = Instant::now();
        if !storage_due(self.storage_next, now, &shown, &self.storage_shown) {
            return;
        }
        self.storage_next = Some(now + STORAGE_PERIOD);

        // one read decides whether the layout must be scanned again (a mount, an unmount, a plugged-in drive)
        let mounts = fs::read_to_string("/proc/mounts").unwrap_or_default();
        if mounts != self.mounts_seen {
            self.scan_drive_layout();
            self.mounts_seen = mounts;
        }
        if self.drive_layout.is_empty() {
            self.drives.clear();
            self.storage_shown = None;
            return;
        }
        let index = self.selected_drive.min(self.drive_layout.len() - 1);
        let slot = &mut self.drive_layout[index];
        let (total, used, free) = read_disk_usage(&slot.mount_point).unwrap_or((0, 0, 0));

        // Bytes/sec over the time since this drive's last reading (STORAGE_PERIOD, or less after a switch); a drive just
        // picked has no earlier reading, so 0 until its second one.
        let snap = read_diskstats().remove(&slot.device);
        let (read_bps, write_bps) = match (&snap, &self.storage_last) {
            (Some(new), Some((device, old, at))) if *device == slot.device => {
                let secs = now.duration_since(*at).as_secs_f64().max(0.001);
                (
                    new.read_sectors.saturating_sub(old.read_sectors) as f64 * 512.0 / secs,
                    new.write_sectors.saturating_sub(old.write_sectors) as f64 * 512.0 / secs,
                )
            }
            _ => (0.0, 0.0),
        };
        self.storage_last = snap.map(|s| (slot.device.clone(), s, now));

        // hwmon first (cheap, no access needed, its input found once per layout); smartctl only for drives it can't
        // see. The mounted device can be an encrypted/LVM mapping ("dm-1") or a partition, so the temperature is looked
        // up for the physical disk underneath it. A sensor that stops reading is looked for again at the next reading.
        let temp_path = slot.temp_path.get_or_insert_with(|| find_drive_temp_path(&slot.disk)).clone();
        let hwmon_c = temp_path.as_deref().and_then(read_temp_c);
        if hwmon_c.is_none() && temp_path.is_some() {
            slot.temp_path = None;
        }
        let temp_c = hwmon_c.or_else(|| whole_disk(&slot.disk).and_then(|d| self.smart.get(&d)));
        // No temperature: show the filesystem's health instead (ext4 counters), or else how
        // much has been written since boot, so the row is never just "N/A".
        let health = if temp_c.is_some() {
            None
        } else {
            Some(match read_ext4_health(&slot.device) {
                Some((errors, written_bytes)) => DriveHealth { fs_errors: Some(errors), written_bytes },
                None => DriveHealth { fs_errors: None, written_bytes: snap.map_or(0, |s| s.write_sectors * 512) },
            })
        };

        let label = slot.label.clone();
        if let Some(drive) = self.drives.get_mut(index) {
            *drive = DriveStats {
                temp_c,
                health,
                used_percent: percent(used, total),
                label: label.clone(),
                mount_point: slot.mount_point.clone(),
                device: slot.device.clone(),
                total,
                used,
                free,
                read_bps,
                write_bps,
            };
        }
        self.storage_shown = Some(label);
    }

    /// Finds the mounted drives again (labels, devices, physical disks) and orders them; run when /proc/mounts changed.
    /// The numbers already read are kept for drives that are still there (matched by label); a new one starts empty, which
    /// the panel shows until it is picked and read.
    fn scan_drive_layout(&mut self) {
        let labels = read_disk_labels();
        let mut slots: Vec<DriveSlot> = read_mounted_drives(&labels)
            .into_iter()
            .map(|(mount_point, device)| DriveSlot {
                label: label_for_drive(&mount_point, &device, &labels),
                disk: physical_disk(&device),
                mount_point,
                device,
                temp_path: None,
            })
            .collect();
        // The user's display order (popup.conf `drive_order`) rather than whatever order
        // /proc/mounts happens to list things in — anything not in the list keeps its
        // relative encounter order (the sort is stable), appended after the ones that are.
        let order = &self.drive_order;
        slots.sort_by_key(|s| drive_rank(order, &s.label));
        let old = std::mem::take(&mut self.drives);
        self.drives = slots
            .iter()
            .map(|s| {
                old.iter().find(|d| d.label == s.label).cloned().unwrap_or_else(|| DriveStats {
                    label: s.label.clone(),
                    mount_point: s.mount_point.clone(),
                    device: s.device.clone(),
                    ..Default::default()
                })
            })
            .collect();
        self.drive_layout = slots;
    }

    fn refresh_network(&mut self) {
        // Re-scanned every tick rather than cached once, so a newly-connected
        // Ethernet cable gets summed in immediately, not just after a restart.
        let interfaces = read_physical_interfaces();
        let totals = read_net_totals(&interfaces);

        // Same one-tick-is-one-second assumption as refresh_cpu/refresh_storage —
        // except on the very first tick, where there's no prior sample to diff
        // against yet (see has_net_baseline's doc comment).
        if self.has_net_baseline {
            self.download_bps = totals.rx_bytes.saturating_sub(self.last_net.rx_bytes) as f64;
            self.upload_bps = totals.tx_bytes.saturating_sub(self.last_net.tx_bytes) as f64;
        }
        self.last_net = totals;
        self.has_net_baseline = true;

        push_history(&mut self.download_history, self.download_bps);
        push_history(&mut self.upload_history, self.upload_bps);
    }
}

fn push_history(history: &mut VecDeque<f64>, value: f64) {
    history.push_back(value);
    while history.len() > NET_HISTORY_LEN {
        history.pop_front();
    }
}

fn percent(used: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        used as f64 * 100.0 / total as f64
    }
}

fn read_cpu_snaps() -> Vec<CpuSnap> {
    let Ok(contents) = fs::read_to_string("/proc/stat") else {
        return Vec::new();
    };

    contents
        .lines()
        .filter(|line| line.starts_with("cpu"))
        .take_while(|line| {
            let name = line.split_whitespace().next().unwrap_or_default();
            name == "cpu" || name[3..].chars().all(|c| c.is_ascii_digit())
        })
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let _name = parts.next()?;
            let nums: Vec<u64> = parts.filter_map(|x| x.parse::<u64>().ok()).collect();
            if nums.len() < 4 {
                return None;
            }
            let idle = nums.get(3).copied().unwrap_or(0) + nums.get(4).copied().unwrap_or(0);
            let total = nums.iter().sum();
            Some(CpuSnap { total, idle })
        })
        .collect()
}

fn read_cpu_vendor() -> CpuVendor {
    let Ok(contents) = fs::read_to_string("/proc/cpuinfo") else {
        return CpuVendor::Unknown;
    };

    for line in contents.lines() {
        if let Some(vendor) = line.strip_prefix("vendor_id") {
            if vendor.contains("GenuineIntel") {
                return CpuVendor::Intel;
            }
            if vendor.contains("AuthenticAMD") {
                return CpuVendor::Amd;
            }
        }
    }
    CpuVendor::Unknown
}

fn read_cpu_ghz() -> Option<f64> {
    // Prefer cpufreq because it is cheap and does not require parsing the whole cpuinfo file.
    if let Ok(entries) = fs::read_dir("/sys/devices/system/cpu") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with("cpu") || !name[3..].chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let p = entry.path().join("cpufreq/scaling_cur_freq");
            if let Ok(raw) = fs::read_to_string(p) {
                if let Ok(khz) = raw.trim().parse::<f64>() {
                    return Some(khz / 1_000_000.0);
                }
            }
        }
    }

    let contents = fs::read_to_string("/proc/cpuinfo").ok()?;
    for line in contents.lines() {
        if let Some(mhz) = line.split(':').nth(1).filter(|_| line.starts_with("cpu MHz")) {
            return mhz.trim().parse::<f64>().ok().map(|v| v / 1000.0);
        }
    }
    None
}

/// Which hwmon temp file holds the CPU temperature. Walks every chip, and reading each
/// candidate's value is what makes this expensive on some machines (measured here: the
/// Wi-Fi chip's temp1_input alone costs ~2.6ms per read, each NVMe temp ~1.3ms) —
/// so this runs once (and again only if a cached path stops working, see
/// SensorPaths), and every later tick reads just the one file it found via read_temp_c.
fn find_cpu_temp_path() -> Option<PathBuf> {
    let mut fallback: Option<PathBuf> = None;

    for sensor in hwmon_temps(16, |_| true) {
        let label = sensor.label();
        let likely_cpu = sensor.chip.contains("k10temp")
            || sensor.chip.contains("coretemp")
            || sensor.chip.contains("zenpower")
            || label.contains("tctl")
            || label.contains("tdie")
            || label.contains("package")
            || label.contains("cpu");

        if likely_cpu {
            return Some(sensor.input());
        }
        fallback = fallback.or(Some(sensor.input()));
    }

    fallback
}

/// Every hwmon chip as (its sysfs directory, its lowercase `name`).
fn hwmon_chips() -> impl Iterator<Item = (PathBuf, String)> {
    fs::read_dir("/sys/class/hwmon").into_iter().flatten().flatten().map(|dir| {
        let base = dir.path();
        let name = fs::read_to_string(base.join("name")).unwrap_or_default().to_lowercase();
        (base, name)
    })
}

/// One hwmon temperature input that currently reads a sane value.
struct HwmonTemp {
    base: PathBuf,
    index: u32,
    /// the chip's lowercase name (`k10temp`, `amdgpu`, `nvme`, ...)
    chip: String,
    /// the value read while walking; only the tests' `read_drive_temp_c` uses it now
    #[cfg_attr(not(test), allow(dead_code))]
    celsius: f64,
}

impl HwmonTemp {
    fn input(&self) -> PathBuf {
        self.base.join(format!("temp{}_input", self.index))
    }

    /// The sensor's lowercase label, read when asked for (empty when it has none).
    fn label(&self) -> String {
        fs::read_to_string(self.base.join(format!("temp{}_label", self.index))).unwrap_or_default().to_lowercase()
    }
}

/// The temperature inputs `temp1..=temp{max_index}` of every chip `chip_wanted` accepts, that read a value in the
/// sane range (`read_temp_c`), chip by chip. The chip filter runs BEFORE any temperature is read, which matters:
/// some chips are slow to read (see `find_cpu_temp_path`).
fn hwmon_temps(max_index: u32, chip_wanted: impl Fn(&str) -> bool) -> impl Iterator<Item = HwmonTemp> {
    hwmon_chips().filter(move |(_, chip)| chip_wanted(chip)).flat_map(move |(base, chip)| {
        (1..=max_index).filter_map(move |index| {
            let input = base.join(format!("temp{index}_input"));
            let celsius = read_temp_c(&input)?;
            Some(HwmonTemp { base: base.clone(), index, chip: chip.clone(), celsius })
        })
    })
}

/// Reads through a cached sensor path; if the read fails, drops the path and asks for an
/// immediate rediscovery next tick (resolve_in = 0) instead of failing forever.
fn read_or_drop<T>(slot: &mut Option<PathBuf>, resolve_in: &mut u32, read: impl Fn(&Path) -> Option<T>) -> Option<T> {
    let value = read(slot.as_deref()?);
    if value.is_none() {
        *slot = None;
        *resolve_in = 0;
    }
    value
}

/// Reads one hwmon temp file (millidegrees C), rejecting out-of-range junk the same way
/// the discovery walk does.
fn read_temp_c(path: &Path) -> Option<f64> {
    let milli_c: f64 = fs::read_to_string(path).ok()?.trim().parse().ok()?;
    let c = milli_c / 1000.0;
    (0.0..=130.0).contains(&c).then_some(c)
}

/// The `device` symlink target for each real GPU under /sys/class/drm — filters out
/// the connector subdirectories (`card1-DP-1`, `card1-eDP-1`, ...) that share the
/// `card*` prefix but aren't GPU devices themselves: their names carry a `-` after
/// the card number, a plain GPU's doesn't.
fn drm_gpu_device_dirs() -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir("/sys/class/drm") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            let rest = name.strip_prefix("card")?;
            if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let device = entry.path().join("device");
            device.exists().then_some(device)
        })
        .collect()
}

/// AMD's `gpu_busy_percent` (amdgpu driver) — this machine's only GPU. A card without
/// this file (most non-AMD drivers) is skipped rather than guessed at; there's no
/// portable sysfs equivalent to fall back to the way read_cpu_temp_c can fall back to
/// "some hwmon temp, even an unlabeled one" for CPU temperature.
fn find_gpu_device() -> Option<PathBuf> {
    drm_gpu_device_dirs()
        .into_iter()
        .find(|device| device.join("gpu_busy_percent").exists())
}

/// The three GPU readings the CPU panel shows that amdgpu answers by asking the GPU's firmware (each separate sysfs file
/// costs 0.7-2.6 ms of CPU a read, measured 2026-11-29): all three from ONE read of `gpu_metrics`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct GpuMetrics {
    busy_percent: Option<f64>,
    ghz: Option<f64>,
    temp_c: Option<f64>,
}

/// amdgpu's binary `gpu_metrics`, layout `gpu_metrics_v3_0` (APUs; linux drivers/gpu/drm/amd/include/kgd_pp_interface.h):
/// a 4-byte header (u16 structure size, u8 format revision 3, u8 content revision 0), then little-endian u16 fields:
/// `temperature_gfx` at 4 (centi-degrees C), `average_gfx_activity` at 42 (%), `average_gfxclk_frequency` at 174 (MHz).
/// The offsets follow from the struct's natural alignment, which gives its reported 264 bytes; checked against the
/// separate files on this machine (47.00 C, 1 %, 699 MHz both ways). 0xFFFF means "not available". Any other version: None,
/// and the caller reads the separate files.
fn parse_gpu_metrics(bytes: &[u8]) -> Option<GpuMetrics> {
    const V3_0_SIZE: usize = 264;
    let u16_at = |at: usize| bytes.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).filter(|v| *v != u16::MAX);
    let size = u16_at(0)? as usize;
    if bytes.len() < V3_0_SIZE || size < V3_0_SIZE || bytes[2] != 3 || bytes[3] != 0 {
        return None;
    }
    Some(GpuMetrics {
        temp_c: u16_at(4).map(|c| c as f64 / 100.0).filter(|c| (0.0..=130.0).contains(c)),
        busy_percent: u16_at(42).map(|p| (p as f64).clamp(0.0, 100.0)),
        ghz: u16_at(174).map(|mhz| mhz as f64 / 1000.0),
    })
}

fn read_gpu_metrics(device: &Path) -> Option<GpuMetrics> {
    parse_gpu_metrics(&fs::read(device.join("gpu_metrics")).ok()?)
}

fn read_gpu_usage_percent(device: &Path) -> Option<f64> {
    let pct: f64 = fs::read_to_string(device.join("gpu_busy_percent")).ok()?.trim().parse().ok()?;
    Some(pct.clamp(0.0, 100.0))
}

/// (used, total) VRAM in bytes, from amdgpu's own `mem_info_vram_*` files — these
/// already report bytes directly, unlike /proc/meminfo's kiB lines.
fn read_gpu_vram(device: &Path) -> Option<(u64, u64)> {
    let used: u64 = fs::read_to_string(device.join("mem_info_vram_used")).ok()?.trim().parse().ok()?;
    let total: u64 = fs::read_to_string(device.join("mem_info_vram_total")).ok()?.trim().parse().ok()?;
    (total > 0).then_some((used, total))
}

/// GTT bytes in use, from amdgpu's `mem_info_gtt_used` (bytes, like the vram files). GTT is
/// system RAM mapped for the GPU and is counted separately from VRAM, so this is the
/// overflow on its own, not VRAM + GTT.
fn read_gpu_gtt(device: &Path) -> Option<u64> {
    fs::read_to_string(device.join("mem_info_gtt_used")).ok()?.trim().parse().ok()
}

/// Current GPU shader clock in GHz. amdgpu's hwmon directory (device/hwmon/hwmonN, N varies)
/// has `freq1_input` in Hz, labelled "sclk" in `freq1_label`.
fn read_gpu_ghz(device: &Path) -> Option<f64> {
    for entry in fs::read_dir(device.join("hwmon")).ok()?.flatten() {
        if let Ok(raw) = fs::read_to_string(entry.path().join("freq1_input")) {
            if let Ok(hz) = raw.trim().parse::<f64>() {
                return Some(hz / 1_000_000_000.0);
            }
        }
    }
    None
}

/// Same hwmon-walking shape as read_cpu_temp_c, but matched against the GPU driver's
/// own chip name/label instead — amdgpu labels its main sensor "edge" (die-edge
/// temperature) rather than anything containing the word "gpu", so that's matched
/// explicitly alongside the more obvious chip-name check.
fn find_gpu_temp_path() -> Option<PathBuf> {
    let mut fallback: Option<PathBuf> = None;

    let gpu_chip = |chip: &str| chip.contains("amdgpu") || chip.contains("nouveau") || chip.contains("nvidia");
    for sensor in hwmon_temps(16, gpu_chip) {
        let label = sensor.label();
        let likely_gpu = label.contains("edge") || label.contains("gpu") || label.contains("junction") || label.is_empty();

        if likely_gpu {
            return Some(sensor.input());
        }
        fallback = fallback.or(Some(sensor.input()));
    }

    fallback
}

/// Battery discharge rate from whichever hwmon chip reports itself as a battery
/// (`BAT0`, `BAT1`, ...) — the same sensor KDE's own system-monitor plasmoid reads
/// (`lmsensors/BAT0-acpi-0/power1`, confirmed in this machine's own applet config).
/// Reads as 0 while on AC power with the battery neither charging nor discharging —
/// that's a real reading, not a missing one, so this returns Some(0.0) rather than
/// None in that case; only an unreadable/absent sensor returns None.
fn find_power_path() -> Option<PathBuf> {
    hwmon_chips()
        .filter(|(_, chip)| chip.starts_with("bat"))
        .map(|(base, _)| base.join("power1_input"))
        .find(|path| path.exists())
}

fn read_power_watts(path: &Path) -> Option<f64> {
    let micro_w: f64 = fs::read_to_string(path).ok()?.trim().parse().ok()?;
    Some(micro_w / 1_000_000.0)
}

#[derive(Default)]
struct MemInfo {
    mem_total: u64,
    mem_available: u64,
    swap_total: u64,
    swap_free: u64,
}

fn read_meminfo() -> MemInfo {
    let Ok(contents) = fs::read_to_string("/proc/meminfo") else {
        return MemInfo::default();
    };
    parse_meminfo(&contents)
}

/// `/proc/meminfo` text to MemInfo. `mem_available` counts every page the kernel can hand back on demand: free memory, the
/// file cache except shared memory (tmpfs/shm cannot be dropped) and the reclaimable slab (cached inodes and file names).
/// The kernel's own MemAvailable holds back a safety margin of each (about half a GiB here), so the larger of the two is used:
/// the HUD shows what programs and the kernel really hold, never more than before.
fn parse_meminfo(contents: &str) -> MemInfo {
    let (mut free, mut buffers, mut cached, mut shmem, mut slab_reclaimable) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut out = MemInfo::default();
    for line in contents.lines() {
        let mut parts = line.split_whitespace();
        let key = parts.next().unwrap_or_default().trim_end_matches(':');
        let value_kib = parts
            .next()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        let value = value_kib * 1024;

        match key {
            "MemTotal" => out.mem_total = value,
            "MemAvailable" => out.mem_available = value,
            "MemFree" => free = value,
            "Buffers" => buffers = value,
            "Cached" => cached = value,
            "Shmem" => shmem = value,
            "SReclaimable" => slab_reclaimable = value,
            "SwapTotal" => out.swap_total = value,
            "SwapFree" => out.swap_free = value,
            _ => {}
        }
    }
    let reclaimable = free + buffers + cached.saturating_sub(shmem) + slab_reclaimable;
    out.mem_available = out.mem_available.max(reclaimable.min(out.mem_total));
    out
}

// Filesystem types that never correspond to a physical drive worth showing.
const IGNORED_FSTYPES: &[&str] = &[
    "proc", "sysfs", "tmpfs", "devtmpfs", "devpts", "cgroup", "cgroup2", "mqueue", "debugfs",
    "tracefs", "configfs", "fusectl", "pstore", "bpf", "autofs", "hugetlbfs", "securityfs",
    "ramfs", "overlay", "squashfs", "binfmt_misc", "rpc_pipefs", "nsfs", "efivarfs",
];

// Mount points that are real, mounted filesystems but not something a file manager
// would ever list as "a drive" — boot/firmware partitions a user never browses to.
const IGNORED_MOUNTS: &[&str] = &["/boot", "/boot/efi", "/efi"];

/// Real, de-duplicated (mount_point, kernel_device_name) pairs, root filesystem first
/// (matching the original skin's Drive1 default), capped at MAX_DRIVES.
///
/// A single physical device is very often mounted at several paths at once (btrfs
/// subvolumes: "/", "/home", "/var/log", ... all the same underlying device) — those
/// collapse to one entry here, keyed by the device's canonical name, so the same disk
/// doesn't show up three times over. If none of a device's mount points is "/", the
/// first one seen is kept as its label.
///
/// `labels` filters out EFI system partitions specifically (see is_esp_like) — done
/// here, before the MAX_DRIVES cap, so an incidentally-mounted ESP can't crowd out a
/// real drive purely by chance of /proc/mounts ordering.
fn read_mounted_drives(labels: &HashMap<String, String>) -> Vec<(String, String)> {
    let Ok(contents) = fs::read_to_string("/proc/mounts") else {
        return Vec::new();
    };

    let mut by_device: Vec<(String, String)> = Vec::new(); // (device, label)
    for line in contents.lines() {
        let mut fields = line.split_whitespace();
        let (Some(source), Some(mount_point), Some(fstype)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };

        if !source.starts_with("/dev/") || IGNORED_FSTYPES.contains(&fstype) {
            continue;
        }
        let Ok(canonical) = fs::canonicalize(source) else {
            continue;
        };
        let Some(device) = canonical.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        let mount_point = unescape_mount_field(mount_point);
        if IGNORED_MOUNTS.contains(&mount_point.as_str()) {
            continue;
        }
        if labels.get(&device).is_some_and(|l| is_esp_like(l)) {
            continue;
        }

        match by_device.iter_mut().find(|(d, _)| *d == device) {
            Some((_, label)) if mount_point == "/" => *label = mount_point,
            Some(_) => {}
            None => by_device.push((device, mount_point)),
        }
    }

    by_device.sort_by_key(|(_, label)| if label == "/" { 0 } else { 1 });
    by_device.truncate(MAX_DRIVES);
    by_device.into_iter().map(|(device, label)| (label, device)).collect()
}

/// /proc/mounts escapes space, tab, newline and backslash as octal — undo that for the
/// handful of escapes that actually show up in real mount points.
fn unescape_mount_field(field: &str) -> String {
    field
        .replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

/// Kernel device name -> real filesystem label, read from /dev/disk/by-label — the
/// same udev-maintained symlink farm a partition manager or file manager's sidebar
/// reads from, so this is the actual Linux equivalent of a Windows drive letter, not
/// something this app invents on its own.
fn read_disk_labels() -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(entries) = fs::read_dir("/dev/disk/by-label") else {
        return map;
    };
    for entry in entries.flatten() {
        let Ok(target) = fs::canonicalize(entry.path()) else {
            continue;
        };
        let Some(device) = target.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        map.insert(device, unescape_udev_label(&entry.file_name().to_string_lossy()));
    }
    map
}

/// udev escapes bytes that can't appear directly in a filename (space, /, ...) in
/// by-label/by-id/... symlink names as \xNN hex sequences — e.g. a label containing
/// "/" becomes "\x2f". Undo that for display.
fn unescape_udev_label(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'x'))
            .then(|| s.get(i + 2..i + 4))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 4;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether a filesystem label looks like an EFI System Partition's. There's no
/// standardized label for these (unlike the partition type GUID a real partition
/// manager would check), but installers overwhelmingly draw from a small pool —
/// "SYSTEM" (Windows's default), "EFI", or anything containing "efi" (this machine's
/// "MAIN_EFI"). File managers hide the ESP from their sidebar for the same reason
/// this app hides it here: it's a real, often-mounted filesystem that's never what
/// anyone means by "one of my drives".
fn is_esp_like(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    lower.contains("efi") || lower == "system" || lower == "esp"
}

/// The name the panel shows for a drive: its real filesystem label when it has one
/// (see read_disk_labels), "root" for an unlabeled "/" (this machine's own root btrfs
/// volume has no label at all — "root" is the common Linux term for it, not a Windows
/// convention borrowed verbatim), or the mount point's last path component otherwise.
fn label_for_drive(mount_point: &str, device: &str, labels: &HashMap<String, String>) -> String {
    if let Some(label) = labels.get(device) {
        return label.clone();
    }
    if mount_point == "/" {
        return "root".to_string();
    }
    mount_point
        .rsplit('/')
        .find(|s| !s.is_empty())
        .unwrap_or(mount_point)
        .to_string()
}

/// `$XDG_CONFIG_HOME/normandy-shell`, or `~/.config/normandy-shell` if that's
/// unset — the standard place a Linux app keeps small bits of its own state.
/// (`glib::user_config_dir()` applies that XDG rule; glib reads it once and keeps it.)
fn config_dir() -> PathBuf {
    glib::user_config_dir().join("normandy-shell")
}

/// Config folders the project used under its earlier names, newest first: the first one that exists is copied.
const LEGACY_CONFIG_DIRS: &[&str] = &["sys-ally", "mass-effect-hud"];

/// One-time move to the new config folder name: the project used to be called sys-ally (and before that
/// mass-effect-hud) and kept its state in `~/.config/sys-ally/` (or `~/.config/mass-effect-hud/`). Called first thing
/// from main() in all programs, before anything reads the folder.
pub fn migrate_legacy_config() {
    let base = glib::user_config_dir();
    match migrate_first_legacy_dir(&base, LEGACY_CONFIG_DIRS, "normandy-shell") {
        Ok(Some(old)) => eprintln!("normandy-hud: copied the settings from the old {old} config folder (it is left in place)"),
        Ok(None) => {}
        Err(e) => eprintln!("normandy-hud: could not copy the old config folder: {e}"),
    }
}

/// Tries each folder name in `olds` (in order) under `base`; the first one that exists is copied to `base/new` (unless
/// that already exists). Returns the name that was copied, if any.
fn migrate_first_legacy_dir(base: &Path, olds: &[&str], new: &str) -> std::io::Result<Option<String>> {
    for old in olds {
        if migrate_config_dir(&base.join(old), &base.join(new))? {
            return Ok(Some((*old).to_string()));
        }
    }
    Ok(None)
}

/// Copies `old` to `new` when `new` does not exist yet and `old` does; returns whether it copied. The old folder is
/// never touched (copy, not move). If the copy fails half way, the half-built `new` is left as it is and the error is
/// returned; the HUD then simply starts with defaults for what is missing.
fn migrate_config_dir(old: &Path, new: &Path) -> std::io::Result<bool> {
    if new.exists() || !old.is_dir() {
        return Ok(false);
    }
    copy_dir_recursive(old, new)?;
    Ok(true)
}

fn copy_dir_recursive(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

fn logo_presets_path() -> PathBuf {
    config_dir().join("storage-logos.txt")
}

/// Per-drive logo choice, persisted as plain `label=index` lines — this is the one
/// piece of state in the whole app that needs to survive a restart, so a tiny
/// hand-rolled format is simpler than pulling in a config/serde crate for it.
fn load_logo_presets() -> HashMap<String, usize> {
    let mut map = HashMap::new();
    let Ok(contents) = fs::read_to_string(logo_presets_path()) else {
        return map;
    };
    for line in contents.lines() {
        if let Some((label, idx)) = line.split_once('=') {
            if let Ok(idx) = idx.trim().parse::<usize>() {
                map.insert(label.trim().to_string(), idx % 4);
            }
        }
    }
    map
}

fn save_logo_presets(presets: &HashMap<String, usize>) {
    let dir = config_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let mut contents = String::new();
    for (label, idx) in presets {
        contents.push_str(&format!("{label}={idx}\n"));
    }
    // Write a sibling temp file, then rename it over the real one: rename is atomic on one filesystem, so a crash
    // or power loss mid-write leaves the old presets intact instead of a truncated file.
    let path = logo_presets_path();
    let tmp = path.with_extension("txt.tmp");
    if let Err(err) = fs::write(&tmp, contents).and_then(|()| fs::rename(&tmp, &path)) {
        eprintln!("warning: couldn't save drive logo presets: {err}");
    }
}

/// (total, used, free) bytes for the filesystem mounted at `path`, via statvfs(3).
/// There's no std API for this, and pulling in a whole disk-usage crate for one
/// syscall felt like exactly the kind of dependency this project has otherwise
/// avoided (see read_cpu_temp_c, read_meminfo, ...) — so it's a direct libc FFI call.
fn read_disk_usage(path: &str) -> Option<(u64, u64, u64)> {
    let c_path = std::ffi::CString::new(path).ok()?;
    let mut buf: std::mem::MaybeUninit<libc::statvfs> = std::mem::MaybeUninit::uninit();

    // SAFETY: c_path is a valid NUL-terminated string for the duration of the call,
    // and buf is a validly-aligned, appropriately-sized out-parameter that statvfs()
    // fully initializes on success (the only case its result is read).
    let ok = unsafe { libc::statvfs(c_path.as_ptr(), buf.as_mut_ptr()) == 0 };
    if !ok {
        return None;
    }
    let buf = unsafe { buf.assume_init() };

    let frsize = buf.f_frsize as u64;
    let total = buf.f_blocks as u64 * frsize;
    let free = buf.f_bavail as u64 * frsize; // space available to an unprivileged user
    let used = total.saturating_sub(buf.f_bfree as u64 * frsize); // matches `df`'s Used column
    Some((total, used, free))
}

/// Cumulative read/write sector counts per block device, from /proc/diskstats.
/// Sectors there are always 512 bytes regardless of the device's actual block size —
/// that's a kernel ABI guarantee, not this device's real sector size.
fn read_diskstats() -> HashMap<String, DiskSnap> {
    let mut map = HashMap::new();
    let Ok(contents) = fs::read_to_string("/proc/diskstats") else {
        return map;
    };

    for line in contents.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let Some(name) = fields.get(2) else { continue };
        let read_sectors = fields.get(5).and_then(|v| v.parse().ok()).unwrap_or(0);
        let write_sectors = fields.get(9).and_then(|v| v.parse().ok()).unwrap_or(0);
        map.insert(name.to_string(), DiskSnap { read_sectors, write_sectors });
    }
    map
}

/// Real, hardware-backed network interfaces — /sys/class/net/<iface>/device exists
/// only when there's an actual device behind the interface, so this naturally
/// excludes loopback, docker bridges, veth pairs, and VPN tunnels (tailscale0,
/// wireguard, ...) without needing to guess at name patterns for any of them.
/// Re-scanned every refresh rather than cached, so plugging in Ethernet gets picked
/// up and summed alongside Wi-Fi immediately.
fn read_physical_interfaces() -> Vec<String> {
    let Ok(entries) = fs::read_dir("/sys/class/net") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.path().join("device").exists())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

/// Summed RX/TX byte counters across the given interfaces, from /proc/net/dev.
fn read_net_totals(interfaces: &[String]) -> NetSnap {
    let mut totals = NetSnap::default();
    let Ok(contents) = fs::read_to_string("/proc/net/dev") else {
        return totals;
    };

    for line in contents.lines() {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        if !interfaces.iter().any(|i| i == name.trim()) {
            continue;
        }
        let fields: Vec<&str> = rest.split_whitespace().collect();
        let rx_bytes: u64 = fields.first().and_then(|v| v.parse().ok()).unwrap_or(0);
        let tx_bytes: u64 = fields.get(8).and_then(|v| v.parse().ok()).unwrap_or(0);
        totals.rx_bytes += rx_bytes;
        totals.tx_bytes += tx_bytes;
    }
    totals
}

/// Best-effort drive temperature via hwmon, mirroring read_cpu_temp_c's approach.
/// NVMe controllers register an "nvme" hwmon chip; SATA/USB drives need the kernel's
/// drivetemp module (often not loaded, and not all USB-SATA bridges even pass SMART
/// through) — either way, if there's more than one drive of the same kind, this
/// can't tell their hwmon chips apart and just reports the first match found.
/// The hwmon temperature input `read_drive_temp_c` would read for `device`, found once (an hwmon walk) so later readings
/// open only that one file. Same choice as `read_drive_temp_c`: the first sane input of an `nvme` chip for an NVMe disk, of
/// a `drivetemp` chip otherwise.
fn find_drive_temp_path(device: &str) -> Option<PathBuf> {
    let wanted_chip = if device.starts_with("nvme") { "nvme" } else { "drivetemp" };
    hwmon_temps(8, move |chip| chip.contains(wanted_chip)).next().map(|sensor| sensor.input())
}

/// One full lookup and read for `device`; only the tests use it now (`refresh_storage` caches `find_drive_temp_path`).
#[cfg(test)]
fn read_drive_temp_c(device: &str) -> Option<f64> {
    let wanted_chip = if device.starts_with("nvme") { "nvme" } else { "drivetemp" };
    let mut sensors = hwmon_temps(8, |chip| chip.contains(wanted_chip));
    let first = sensors.next();
    first.map(|sensor| sensor.celsius)
}

/// The physical disk a mounted device sits on, read from sysfs: a device-mapper layer such as a
/// LUKS or LVM mapping ("dm-1") lists what it is built on in `slaves/` ("nvme0n1p8"), and a
/// partition's sysfs directory sits inside its disk's ("nvme0n1"). A plain disk, or anything this
/// can't resolve, is returned unchanged.
fn physical_disk(device: &str) -> String {
    let mut name = device.to_string();
    // Follow the mapping layers down. Bounded, so a loop in sysfs can never hang the HUD.
    for _ in 0..8 {
        let below = fs::read_dir(format!("/sys/class/block/{name}/slaves"))
            .ok()
            .and_then(|dir| dir.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).next());
        match below {
            Some(slave) => name = slave,
            None => break,
        }
    }
    let sys = PathBuf::from(format!("/sys/class/block/{name}"));
    if sys.join("partition").exists() {
        let parent = fs::canonicalize(&sys)
            .ok()
            .and_then(|p| p.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()));
        if let Some(parent) = parent {
            return parent;
        }
    }
    name
}

/// ext4 keeps per-filesystem counters in /sys/fs/ext4/<device>/: (errors_count, bytes written over
/// the filesystem's whole life). None on any other filesystem, or a kernel without the files.
fn read_ext4_health(device: &str) -> Option<(u64, u64)> {
    let base = format!("/sys/fs/ext4/{device}");
    let read = |name: &str| fs::read_to_string(format!("{base}/{name}")).ok()?.trim().parse::<u64>().ok();
    Some((read("errors_count")?, read("lifetime_write_kbytes")? * 1024))
}

/// The three texts of the fallback row: (label, value, bar fill 0..1). With ext4 counters it is a
/// status light, not a measurement: the bar is full while there are no errors and shrinks with each
/// one. Without them the row says how much was written since boot, against the drive's size.
fn health_row(health: &DriveHealth, total_bytes: u64) -> (String, String, f64) {
    match health.fs_errors {
        Some(errors) => {
            let label = format!("Health ({} written)", format_bytes(health.written_bytes));
            let value = if errors == 0 { "OK".to_string() } else { format!("{errors} err") };
            (label, value, 1.0 / (1.0 + errors as f64))
        }
        None => (
            "Written since boot".to_string(),
            format_bytes(health.written_bytes),
            if total_bytes == 0 { 0.0 } else { (health.written_bytes as f64 / total_bytes as f64).clamp(0.0, 1.0) },
        ),
    }
}

/// "sda2" -> Some("sda"). Only SCSI/SATA-style names: NVMe drives have their own hwmon chip,
/// and SD cards ("mmcblk0") and zram have no SMART at all.
fn whole_disk(device: &str) -> Option<String> {
    if !(device.starts_with("sd") || device.starts_with("vd") || device.starts_with("hd")) {
        return None;
    }
    Some(device.trim_end_matches(|c: char| c.is_ascii_digit()).to_string())
}

/// Reads `disk`'s temperature through smartctl: the remembered `known` mode first, otherwise
/// each of SMART_MODES in turn, twice (a USB drive that was asleep answers its first command
/// with "device will be ready soon"). Returns the mode that worked and the temperature.
fn probe_smart_temp(disk: &str, known: Option<String>) -> (Option<String>, Option<f64>) {
    if let Some(mode) = known {
        if let Some(t) = run_smartctl(disk, &mode) {
            return (Some(mode), Some(t));
        }
    }
    for round in 0..2 {
        for mode in SMART_MODES {
            if let Some(t) = run_smartctl(disk, mode) {
                return (Some(mode.to_string()), Some(t));
            }
        }
        if round == 0 {
            std::thread::sleep(Duration::from_secs(4));
        }
    }
    (None, None)
}

/// One `smartctl -A [-d mode] /dev/<disk>` run. smartctl's exit status is a bit mask that is
/// non-zero for many harmless reasons, so only its output is looked at.
fn run_smartctl(disk: &str, mode: &str) -> Option<f64> {
    let mut command = std::process::Command::new("smartctl");
    command.arg("-A");
    if !mode.is_empty() {
        command.args(["-d", mode]);
    }
    command.arg(format!("/dev/{disk}"));
    let output = command.output().ok()?;
    parse_smartctl_temp(&String::from_utf8_lossy(&output.stdout))
}

/// The temperature in smartctl's `-A` text output: the NVMe "Temperature:   35 Celsius" line, the
/// SCSI "Current Drive Temperature:" line, or the ATA attribute table's Temperature_Celsius (194)
/// / Airflow_Temperature_Cel (190) raw value. A "-" or an implausible number (0 or over 130, which
/// a bridge that fakes the table reports) counts as no reading.
fn parse_smartctl_temp(text: &str) -> Option<f64> {
    for line in text.lines() {
        let line = line.trim();
        let value = if let Some(rest) = line.strip_prefix("Temperature:") {
            rest.split_whitespace().next()
        } else if let Some(rest) = line.strip_prefix("Current Drive Temperature:") {
            rest.split_whitespace().next()
        } else if line.contains("Temperature_Celsius") || line.contains("Airflow_Temperature_Cel") {
            // ID# NAME FLAG VALUE WORST THRESH TYPE UPDATED WHEN_FAILED RAW_VALUE
            line.split_whitespace().nth(9)
        } else {
            None
        };
        if let Some(c) = value.and_then(|v| v.parse::<f64>().ok()) {
            if (1.0..=130.0).contains(&c) {
                return Some(c);
            }
        }
    }
    None
}

fn format_rate(bytes_per_sec: f64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const KIB: f64 = 1024.0;

    if bytes_per_sec >= MIB {
        format!("{:.1}MB/s", bytes_per_sec / MIB)
    } else if bytes_per_sec >= KIB {
        format!("{:.0}KB/s", bytes_per_sec / KIB)
    } else {
        format!("{bytes_per_sec:.0}B/s")
    }
}

/// The five HUD windows (clock bar, CPU, storage, network, media) for ONE output. `monitor`
/// is None only for the no-monitor fallback set, which leaves the output to the compositor.
/// Only the DrawingAreas are kept: each one's root() is its window, so that is enough both
/// to redraw them and to destroy them.
struct MonitorSet {
    monitor: Option<gdk::Monitor>,
    /// The four stats windows in `PANEL_*` order, redrawn by the 1-second timer when what they show changed.
    areas: Vec<DrawingArea>,
    /// The media widget, kept apart because it is redrawn on player/volume events (and by
    /// the timer only while a track is playing), not unconditionally every second.
    media_area: DrawingArea,
}

/// State shared by the redraw timer (reads `sets`) and the monitor-list watcher (changes
/// `sets`), which is why it lives behind an Rc instead of being moved into one closure.
struct Hud {
    app: Application,
    assets: Rc<Assets>,
    stats: Rc<RefCell<Stats>>,
    sets: RefCell<Vec<MonitorSet>>,
    /// MPRIS client shared by every monitor's media widget. None without a session bus.
    media: Option<Rc<media::Media>>,
    audio: Rc<audio::Audio>,
    /// The media widget's pop-up (popup.rs): state shared with each media window's key handler.
    popup: Rc<RefCell<popup::Popup>>,
    /// The ~60 Hz timer that runs while a pop-up is on screen; None when idle.
    popup_timer: RefCell<Option<glib::SourceId>>,
    /// Redraws the media panel while its tab is loading, so the orbiting circle moves (see `update_spinner`).
    spinner_timer: RefCell<Option<glib::SourceId>>,
    /// (over the windows, up and taking input) as last sent to the media windows, so a layer or
    /// keyboard-mode request is only made when it changes.
    popup_applied: Cell<(bool, bool)>,
    /// The live D-Bus subscription to KDE's media-key presses (dropping it cancels it, so it is kept here).
    media_key_subs: RefCell<Vec<gio::SignalSubscription>>,
    /// The session bus, for registering the arrow keys while the pop-up is up (mediakeys.rs). None without one.
    shortcut_bus: Option<gio::DBusConnection>,
    /// Tells a pause from a resume after a media key (popup.rs), and the clock it reads.
    pause_watch: RefCell<popup::PauseWatch>,
    epoch: Instant,
    /// Holds the application open. GtkApplication quits when its last window is closed,
    /// and sync_monitors can momentarily leave it with none (every monitor unplugged);
    /// the hold keeps the use-count above zero until `teardown` releases it.
    hold: RefCell<Option<gio::ApplicationHoldGuard>>,
    /// The 1-second stats timer (CPU, storage and network panels; the clock bar has its own tick, `clock_sub`).
    stats_timer: RefCell<Option<glib::SourceId>>,
    /// The clock bar's place on the process's shared clock tick (normandy_common::clock): called at the next second
    /// with popup.conf's clock_seconds on, at the next minute with it off. Dropped (unsubscribed) by `teardown`.
    clock_sub: RefCell<Option<ClockSubscription>>,
    /// The drawn key (`panel_keys`) of each stats panel as of its last timer redraw, so the timer only redraws a
    /// panel whose picture changed. Shared by every monitor: they all draw the same `Stats`.
    drawn_keys: RefCell<[String; PANEL_COUNT]>,
    /// The handler on GDK's monitor list (items-changed).
    monitors_handler: RefCell<Option<glib::SignalHandlerId>>,
    /// Watches kdeglobals so KDE's animation speed (normandy_common::anim) follows System Settings while the HUD runs.
    anim_monitors: RefCell<Vec<gio::FileMonitor>>,
    /// The KWin window-report object and the connection it is registered on.
    report_object: RefCell<Option<(gio::DBusConnection, gio::RegistrationId)>>,
}

/// The names of the app actions the HUD adds to the Application (removed again by `teardown`).
const ACTION_NAMES: [&str; 4] = ["popup-sddm", "popup-kde", "popup-panel", "mpv-state"];

/// The HUD module. `start` it once; `stop` removes everything it built and gives the guard name back.
pub struct HudModule {
    app: Application,
    owner: RefCell<Option<gio::OwnerId>>,
    running: RefCell<Option<Rc<Hud>>>,
    /// Called once the guard name was refused (another copy runs the HUD), so a standalone program can quit.
    on_refused: RefCell<Option<Box<dyn Fn()>>>,
    stopped: Cell<bool>,
}

impl HudModule {
    /// Asks for the guard name; the HUD appears once it is granted (usually within milliseconds).
    pub fn start(app: &Application) -> Rc<Self> {
        let module = Rc::new(Self {
            app: app.clone(),
            owner: RefCell::new(None),
            running: RefCell::new(None),
            on_refused: RefCell::new(None),
            stopped: Cell::new(false),
        });
        let (acquired, lost) = (Rc::downgrade(&module), Rc::downgrade(&module));
        let owner = gio::bus_own_name(
            gio::BusType::Session,
            SERVICE,
            gio::BusNameOwnerFlags::DO_NOT_QUEUE,
            |_connection, _name| {},
            move |_connection, _name| {
                if let Some(m) = acquired.upgrade() {
                    m.run();
                }
            },
            move |_connection, name| {
                let Some(m) = lost.upgrade() else { return };
                let was_running = m.running.borrow().is_some();
                m.teardown();
                if was_running {
                    eprintln!("normandy-hud: lost the name {name}; the HUD stopped");
                } else if !m.stopped.get() {
                    eprintln!("normandy-hud: {name} is taken, another copy runs the HUD; staying off");
                    if let Some(f) = m.on_refused.borrow().as_ref() {
                        f();
                    }
                }
            },
        );
        *module.owner.borrow_mut() = Some(owner);
        module
    }

    /// What to do if another copy already runs the HUD (the program quits).
    pub fn on_refused(&self, f: impl Fn() + 'static) {
        *self.on_refused.borrow_mut() = Some(Box::new(f));
    }

    pub fn is_running(&self) -> bool {
        self.running.borrow().is_some()
    }

    /// Removes the HUD and gives the name back (so another copy can take over).
    pub fn stop(&self) {
        self.stopped.set(true);
        self.teardown();
        if let Some(owner) = self.owner.borrow_mut().take() {
            gio::bus_unown_name(owner);
        }
    }

    fn run(&self) {
        if self.running.borrow().is_some() || self.stopped.get() {
            return;
        }
        *self.running.borrow_mut() = Some(build_hud(&self.app));
    }

    /// Undoes everything `build_hud` set up, in an order that releases the outside world (KDE's shortcut registry,
    /// the pactl child, the D-Bus objects) before the windows go.
    fn teardown(&self) {
        let Some(hud) = self.running.borrow_mut().take() else { return };
        // timers (the popup and spinner ids are cleared by their own callbacks when they end, so what is stored is live)
        for timer in [&hud.stats_timer, &hud.popup_timer, &hud.spinner_timer] {
            if let Some(id) = timer.borrow_mut().take() {
                id.remove();
            }
        }
        // the clock tick (dropping the subscription unsubscribes; the last one stops the shared timer)
        hud.clock_sub.borrow_mut().take();
        // the monitors watcher
        if let (Some(id), Some(display)) = (hud.monitors_handler.borrow_mut().take(), gdk::Display::default()) {
            display.monitors().disconnect(id);
        }
        // the animation-speed watcher (dropping the file monitors stops them)
        hud.anim_monitors.borrow_mut().clear();
        // the KWin window-report object
        if let Some((connection, id)) = hud.report_object.borrow_mut().take() {
            let _ = connection.unregister_object(id);
        }
        // the media keys: drop the signal subscriptions, then release every key held in KDE's registry
        hud.media_key_subs.borrow_mut().clear();
        if let Some(bus) = &hud.shortcut_bus {
            mediakeys::release(bus);
        }
        // the MPRIS client and the audio watcher (the pactl child)
        if let Some(media) = &hud.media {
            media.shutdown();
        }
        hud.audio.shutdown();
        // every window of every monitor
        let sets = std::mem::take(&mut *hud.sets.borrow_mut());
        for set in sets {
            destroy_set(set);
        }
        // the app actions the HUD added
        for name in ACTION_NAMES {
            hud.app.remove_action(name);
        }
        // the app hold (last: with no windows left, GApplication may now quit if nothing else holds it)
        hud.hold.borrow_mut().take();
    }
}

// ---- drawn keys: what each stats panel shows, so the 1-second timer only redraws a panel whose picture changed ----
//
// A key holds every value its draw function reads that can change between ticks, in the form it reaches the screen:
// text exactly as formatted there (so 12.31 % and 12.34 % are the same "12.3"), and bar / ring fills rounded to a
// quarter pixel of their length (`quarter_px`). Equal keys mean an identical picture. Both styles (classic, ME1) show
// the same values in the same precision, so one key serves both; a style switch redraws everything itself
// (`Assets::set_style`), as do clicks on the storage panel.

/// Index of each stats panel in `MonitorSet::areas` and in a key array (the order `build_set` creates them in).
const PANEL_CLOCK: usize = 0;
const PANEL_CPU: usize = 1;
const PANEL_STORAGE: usize = 2;
const PANEL_NETWORK: usize = 3;
const PANEL_COUNT: usize = 4;

/// The bar / ring lengths the fills are rounded against: about the widest of them (bars are 121-125 px inside, the
/// largest core ring is ~69 px round).
const BAR_KEY_PX: f64 = 125.0;
const RING_KEY_PX: f64 = 70.0;

/// A 0..1 fill as quarter pixels of a `length_px` long bar: what can visibly change when the fill does.
fn quarter_px(fraction: f64, length_px: f64) -> i64 {
    (fraction.clamp(0.0, 1.0) * length_px * 4.0).round() as i64
}

/// The keys of all four stats panels, in `PANEL_*` order. `clock_seconds` is the popup.conf setting: with it on, the
/// clock's key (and with it the full-width bar) changes every second; off, once a minute.
fn panel_keys(stats: &Stats, now: &(impl Datelike + Timelike), clock_seconds: bool) -> [String; PANEL_COUNT] {
    let mut keys: [String; PANEL_COUNT] = Default::default();
    keys[PANEL_CLOCK] = clock_key(now, clock_seconds);
    keys[PANEL_CPU] = cpu_key(stats);
    keys[PANEL_STORAGE] = storage_key(stats);
    keys[PANEL_NETWORK] = network_key(stats);
    keys
}

/// Stores `now` as the last drawn keys and says which panels differ from before (those need a redraw).
fn changed_panels(last: &mut [String; PANEL_COUNT], now: [String; PANEL_COUNT]) -> [bool; PANEL_COUNT] {
    let mut changed = [false; PANEL_COUNT];
    for (i, key) in now.into_iter().enumerate() {
        if last[i] != key {
            changed[i] = true;
            last[i] = key;
        }
    }
    changed
}

/// What the clock bar shows (draw_clock_bar, both styles): weekday, date, 12 h time and AM/PM, plus the seconds (which
/// also decide the blinking colon) when popup.conf's clock_seconds is on. Always 12 h.
fn hud_clock_face(shows_seconds: bool) -> ClockFace {
    ClockFace { shows_seconds, use_24h: false, date_format: "%A %b %d %Y".into() }
}

/// The clock bar's key, the shared clock tick's (`clock::face_key`) for the HUD's face. The tick itself reads glib's
/// time; this chrono form is what `panel_keys` and the tests use.
fn clock_key(now: &(impl Datelike + Timelike), shows_seconds: bool) -> String {
    let fields = clock::Fields {
        year: now.year(),
        month: now.month() as i32,
        day: now.day() as i32,
        hour: now.hour() as i32,
        minute: now.minute() as i32,
        second: now.second() as i32,
    };
    clock::face_key(&fields, &hud_clock_face(shows_seconds))
}

/// Everything `draw_cpu_panel` (both styles) shows that changes. (The vendor logo is read once at start.)
fn cpu_key(stats: &Stats) -> String {
    use std::fmt::Write;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let mut key = String::new();
    let total_ram = if stats.vram_total > 0 {
        format!("{}GB+{}GB", gib_label(stats.vram_total), gib_label(stats.mem_total))
    } else {
        format_bytes(stats.mem_total)
    };
    let power = stats.power_watts.map_or("N/A".to_string(), |w| format!("{w:.1} W"));
    let _ = write!(key, "{total_ram}|{power}|{:.2}|{:?}|", stats.cpu_ghz, stats.gpu_ghz.map(|g| format!("{g:.2}")));
    // the core rings: how many are lit, and each one's arc
    let cores = stats.cpu_count.max(1).min(4);
    for i in 0..cores {
        let pct = stats.core_percent.get(i).copied().unwrap_or(stats.cpu_percent) / 100.0;
        let _ = write!(key, "{},", quarter_px(pct, RING_KEY_PX));
    }
    // usage and temperature rows: the figures and both halves of each bar
    let gpu_percent = stats.gpu_percent.unwrap_or(0.0);
    let _ = write!(
        key,
        "|{:.1} {:.1} {} {}|{:.1} {:.1} {} {}",
        stats.cpu_percent,
        gpu_percent,
        quarter_px(stats.cpu_percent / 100.0, BAR_KEY_PX),
        quarter_px(gpu_percent / 100.0, BAR_KEY_PX),
        stats.cpu_temp_c.unwrap_or(0.0),
        stats.gpu_temp_c.unwrap_or(0.0),
        quarter_px(temp_bar_fill(stats.cpu_temp_c), BAR_KEY_PX),
        quarter_px(temp_bar_fill(stats.gpu_temp_c), BAR_KEY_PX),
    );
    // the memory row: used/total, the three counters and the bar's VRAM / RAM / GTT chunks
    let gtt = stats.gtt_used.unwrap_or(0);
    let combined_total = (stats.vram_used + stats.mem_total).max(1) as f64;
    let ram_used_frac = stats.mem_used as f64 / combined_total;
    let _ = write!(
        key,
        "|{}/{} {:.1} {:.1} {:.1} {} {} {:?}",
        gib_label(stats.vram_used + stats.mem_used),
        gib_label(stats.vram_total + stats.mem_total),
        (stats.vram_used + gtt) as f64 / GIB,
        stats.mem_used.saturating_sub(gtt) as f64 / GIB,
        stats.mem_total.saturating_sub(stats.mem_used) as f64 / GIB,
        quarter_px(stats.vram_used as f64 / combined_total, BAR_KEY_PX),
        quarter_px(ram_used_frac, BAR_KEY_PX),
        stats.gtt_used.map(|g| quarter_px((g as f64 / combined_total).min(ram_used_frac), BAR_KEY_PX)),
    );
    key
}

/// Everything `draw_storage_panel` (both styles) shows: the selected drive's figures, its logo, and the drive buttons.
fn storage_key(stats: &Stats) -> String {
    let Some(first) = stats.drives.first() else { return "no drives".to_string() };
    let selected = stats.selected_drive.min(stats.drives.len() - 1);
    let drive = stats.drives.get(selected).unwrap_or(first);
    let logo = stats.logo_presets.get(&drive.label).copied().unwrap_or(0).min(3);
    let (row_label, row_value, row_fill) = match (drive.temp_c, drive.health) {
        (Some(c), _) => ("Temperature".to_string(), format!("{c:.0} C"), (c / 100.0).clamp(0.0, 1.0)),
        (None, Some(health)) => health_row(&health, drive.total),
        (None, None) => ("Temperature".to_string(), "N/A".to_string(), 0.0),
    };
    let combined_bps = drive.read_bps + drive.write_bps;
    format!(
        "{selected}/{} {} {logo}|{} {} {}|{row_label} {row_value} {}|{:.0}% {}|{} {}",
        stats.drives.len(),
        drive.label,
        format_bytes(drive.total),
        format_bytes(drive.used),
        format_bytes(drive.free),
        quarter_px(row_fill, BAR_KEY_PX),
        drive.used_percent,
        quarter_px(drive.used_percent / 100.0, BAR_KEY_PX),
        format_rate(combined_bps),
        quarter_px(combined_bps / (200.0 * 1024.0 * 1024.0), BAR_KEY_PX),
    )
}

/// Everything `draw_network_panel` (both styles) shows: the two rates and both whole graph histories. The whole
/// history, not just its newest sample, because every tick scrolls the line and the graph scales to its own peak.
fn network_key(stats: &Stats) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for history in [&stats.upload_history, &stats.download_history] {
        history.len().hash(&mut hasher);
        for value in history {
            value.to_bits().hash(&mut hasher);
        }
    }
    format!("{} {} {:x}", format_rate(stats.upload_bps), format_rate(stats.download_bps), hasher.finish())
}

fn build_hud(app: &Application) -> Rc<Hud> {
    // new_cyclic hands the closure a Weak<Hud> before the Hud exists, so the media/audio
    // callbacks (which must redraw the widgets stored IN the Hud) can point back at it
    // without a strong cycle. The callbacks only ever run later from the main loop, by
    // which time the Weak can be upgraded.
    let hud = Rc::new_cyclic(|weak: &Weak<Hud>| {
        let media_weak = weak.clone();
        let media = media::Media::start(move || {
            if let Some(hud) = media_weak.upgrade() {
                hud.media_changed();
            }
        });
        let audio_weak = weak.clone();
        let audio = audio::Audio::start(move || {
            if let Some(hud) = audio_weak.upgrade() {
                hud.redraw_media();
            }
        });
        Hud {
            app: app.clone(),
            assets: Rc::new(Assets::load()),
            stats: Rc::new(RefCell::new(Stats::new())),
            sets: RefCell::new(Vec::new()),
            media,
            audio,
            popup: Rc::new(RefCell::new(popup::Popup::new())),
            popup_timer: RefCell::new(None),
            spinner_timer: RefCell::new(None),
            popup_applied: Cell::new((false, false)),
            media_key_subs: RefCell::new(Vec::new()),
            shortcut_bus: gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok(),
            pause_watch: RefCell::new(popup::PauseWatch::new()),
            epoch: Instant::now(),
            hold: RefCell::new(Some(app.hold())),
            stats_timer: RefCell::new(None),
            clock_sub: RefCell::new(None),
            drawn_keys: RefCell::new(Default::default()),
            monitors_handler: RefCell::new(None),
            anim_monitors: RefCell::new(anim::watch()),
            report_object: RefCell::new(None),
        }
    });

    // Test actions for the media widget's pop-up, one per animation, so they can be compared:
    //   gapplication action io.github.terminus_star.NormandyHud popup-sddm     the login theme's menu slide
    //   gapplication action io.github.terminus_star.NormandyHud popup-kde      KDE's notification slide
    //   gapplication action io.github.terminus_star.NormandyHud popup-panel    Plasma's panel show / hide (KWin's sliding popups)
    for (name, style) in [("popup-sddm", popup::Style::Sddm), ("popup-kde", popup::Style::Kde), ("popup-panel", popup::Style::Panel)] {
        let action = gio::SimpleAction::new(name, None);
        let weak = Rc::downgrade(&hud);
        action.connect_activate(move |_action, _param| {
            if let Some(hud) = weak.upgrade() {
                hud.popup_start(style);
            }
        });
        app.add_action(&action);
    }
    // Reports from the mpv script (assets/mpv/normandy-shell.lua): focus, fullscreen and the monitors it is on, as
    //   gapplication action io.github.terminus_star.NormandyHud mpv-state "'4242 focused fullscreen DP-1'"
    {
        let action = gio::SimpleAction::new("mpv-state", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(&hud);
        action.connect_activate(move |_action, param| {
            let (Some(hud), Some(text)) = (weak.upgrade(), param.and_then(|p| p.get::<String>())) else { return };
            if let Some(media) = hud.media.as_ref() {
                media.set_mpv_state(&text);
            }
        });
        app.add_action(&action);
    }
    watch_kwin_windows(&hud);
    watch_media_keys(&hud);
    setup_global_keys(&hud);

    // (The long-lived `pactl subscribe` child is stopped by HudModule::teardown.)

    sync_monitors(&hud);

    // GDK's monitor list is a live ListModel that fires items-changed when an output is
    // added or removed. The (position, removed, added) numbers are ignored on purpose:
    // sync_monitors re-reads the whole list and diffs it against the sets that exist, so
    // a burst of changes (or one arriving out of order) can't leave the sets out of step.
    let display = gdk::Display::default().expect("a Wayland display");
    // Weak, so the handler never keeps the Hud alive; teardown disconnects it.
    let watcher = Rc::downgrade(&hud);
    let handler = display.monitors().connect_items_changed(move |_model, _position, _removed, _added| {
        if let Some(watcher) = watcher.upgrade() {
            sync_monitors(&watcher);
        }
    });
    *hud.monitors_handler.borrow_mut() = Some(handler);

    let timer_hud = Rc::downgrade(&hud);
    let stats_timer = glib::timeout_add_seconds_local(1, move || {
        let Some(timer_hud) = timer_hud.upgrade() else { return glib::ControlFlow::Break };
        timer_hud.stats.borrow_mut().refresh();
        // Redraw a panel only when its drawn key changed: an unchanged picture is not repainted. Hover, clicks, style
        // switches and resizes redraw by themselves. The clock bar is not this timer's: the shared clock tick
        // (`clock_sub` below) redraws it at the wall-clock second or minute, so its slot is ignored here.
        let keys = panel_keys(&timer_hud.stats.borrow(), &Local::now(), timer_hud.assets.clock_seconds());
        let mut changed = changed_panels(&mut timer_hud.drawn_keys.borrow_mut(), keys);
        changed[PANEL_CLOCK] = false;
        for set in timer_hud.sets.borrow().iter() {
            for (area, _) in set.areas.iter().zip(changed).filter(|(_, changed)| *changed) {
                area.queue_draw();
            }
        }
        // The progress bar advances with time but no signal announces that, so redraw
        // the media widgets each second - only while something is actually playing.
        if timer_hud.media.as_ref().is_some_and(|m| m.state().is_playing()) {
            timer_hud.redraw_media();
        }
        glib::ControlFlow::Continue
    });
    *hud.stats_timer.borrow_mut() = Some(stats_timer);

    // The clock bar: called by the process's one clock tick only when its text changes (each second with clock_seconds
    // on, each minute with it off), armed for the wall-clock boundary, so it never drifts against the time shown.
    let clock_hud = Rc::downgrade(&hud);
    let sub = ClockTick::shared().subscribe(hud_clock_face(hud.assets.clock_seconds()), move || {
        if let Some(hud) = clock_hud.upgrade() {
            hud.redraw_clock_bars();
        }
    });
    *hud.clock_sub.borrow_mut() = Some(sub);
    hud
}

/// Pops the media widget up when the Pause or Play/Pause media key is pressed. KDE's global-shortcut service
/// (`org.kde.kglobalaccel`) announces every media-key press as a broadcast signal on the session bus,
/// `globalShortcutPressed(component, shortcut, timestamp)` from `/component/mediacontrol`; any program may listen
/// (checked here with `busctl monitor`: four presses of Play/Pause arrived as ("mediacontrol", "playpausemedia", 0)).
/// The timestamp is always 0, so it is ignored. KDE-only: on another desktop nothing sends this signal and the
/// subscription simply never fires; the `popup-*` actions still work.
fn watch_media_keys(hud: &Rc<Hud>) {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        eprintln!("warning: no session bus, so the media keys will not pop the media widget up");
        return;
    };
    let weak = Rc::downgrade(hud);
    let subscription = bus.subscribe_to_signal(
        Some("org.kde.kglobalaccel"),
        Some("org.kde.kglobalaccel.Component"),
        Some("globalShortcutPressed"),
        Some("/component/mediacontrol"),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            let Some((component, shortcut, _timestamp)) = signal.parameters.get::<(String, String, i64)>() else {
                return;
            };
            if !popup::is_pause_shortcut(&component, &shortcut) {
                return;
            }
            if let Some(hud) = weak.upgrade() {
                hud.popup_media_key();
            }
        },
    );
    hud.media_key_subs.borrow_mut().push(subscription);
}

/// The HUD's global keys (mediakeys.rs), set up once at start:
/// * it always LISTENS for presses (this changes nothing in KDE) and handles them: the arrow keys while the pop-up is
///   up (`Hud::popup_arrow`) and, after the opt-in, the Play/Pause and Pause media keys (`Hud::own_media_key`);
/// * it releases the two arrow keys, in case an earlier HUD crashed while the pop-up was up and left them grabbed
///   (KDE does not notice a program that dies);
/// * only with the opt-in marker (`scripts/media-keys-to-hud.sh enable`, which frees KDE's own binding) does it
///   register the Play/Pause and Pause keys. Without the marker KDE keeps those keys;
/// * on a clean exit it releases everything it holds.
fn setup_global_keys(hud: &Rc<Hud>) {
    let Some(bus) = hud.shortcut_bus.clone() else {
        eprintln!("warning: no session bus, so the HUD has no global keys (no arrow keys in the pop-up)");
        return;
    };
    let weak = Rc::downgrade(hud);
    let subscription = mediakeys::listen(&bus, move |event| {
        let Some(hud) = weak.upgrade() else { return };
        match event {
            mediakeys::Event::Media(key) => hud.own_media_key(key),
            mediakeys::Event::Arrow(step) => hud.popup_arrow(step),
        }
    });
    hud.media_key_subs.borrow_mut().push(subscription);
    // KDE's own Previous / Next media keys (Fn+F9 / Fn+F11 and the like, component `mediacontrol`): only listened to,
    // never grabbed, so KDE still skips the track; the widget pops up and shows the new song as it arrives.
    let weak = Rc::downgrade(hud);
    let skips = bus.subscribe_to_signal(
        Some("org.kde.kglobalaccel"),
        Some("org.kde.kglobalaccel.Component"),
        Some("globalShortcutPressed"),
        Some(&mediakeys::component_path("mediacontrol")),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            let Some((_component, action, _timestamp)) = signal.parameters.get::<(String, String, i64)>() else { return };
            if matches!(action.as_str(), "nextmedia" | "previousmedia") {
                if let Some(hud) = weak.upgrade() {
                    hud.popup_start(popup::Style::Sddm);
                }
            }
        },
    );
    hud.media_key_subs.borrow_mut().push(skips);
    mediakeys::arrows_off(&bus);
    if mediakeys::enabled() {
        if let Err(e) = mediakeys::register_media_keys(&bus) {
            eprintln!("warning: could not register the media keys with KDE: {e}");
        }
    }
    // (the keys are released by HudModule::teardown)
}

impl Hud {
    /// An arrow key (a global shortcut held only while the pop-up is up): Left / Right switch the media target,
    /// the same as the header arrows, and restart the pop-up's hold.
    fn popup_arrow(self: &Rc<Self>, step: i32) {
        let step = self.popup.borrow_mut().arrow(step);
        if let Some(step) = step {
            self.media.iter().for_each(|m| m.cycle_player(step));
        }
    }

    /// One of the two keys the HUD owns was pressed: act on the shown target or on what plays (mediakeys::decide),
    /// and pop the widget up after a pause.
    fn own_media_key(self: &Rc<Self>, key: mediakeys::Key) {
        let Some(media) = self.media.as_ref() else { return };
        // The focused mpv window takes the keys: it becomes the selection, and the usual rules then act on it.
        media.select_focused_mpv();
        let Some(state) = media.key_state() else { return };
        let action = mediakeys::decide(key, state);
        match action {
            mediakeys::Action::PauseSelected => {
                media.pause_selected();
                // A key pause on mpv also hides it; the Play key below brings it back as it was. (Space inside mpv
                // does not come through here, so pausing there leaves the window alone.)
                media.set_selected_mpv_minimized(true);
            }
            mediakeys::Action::PausePlaying => media.pause_playing(),
            mediakeys::Action::PlaySelected => {
                media.play_selected();
                media.set_selected_mpv_minimized(false);
            }
            // nothing is selected: toggle the last available entry (the widget pops up below either way)
            mediakeys::Action::ToggleLast => {
                media.toggle_last();
            }
            mediakeys::Action::ShowOnly | mediakeys::Action::Nothing => {}
        }
        // A pause arms the detector (the widget opens when the playing count really drops); a press that can do
        // nothing opens it at once; a Play that turns out dead opens it from `media_changed` (take_dead_press).
        if action.expects_pause() {
            self.popup_media_key();
        }
        if action.pops_up_now() {
            self.popup_start(popup::Style::Sddm);
        }
    }

    /// Something about the players changed: redraw the widget, and tell the pause detector how many playbacks
    /// are playing now. If that is the pause the last media key caused, pop the widget up.
    fn media_changed(self: &Rc<Self>) {
        self.redraw_media();
        self.update_spinner();
        // A Play did not start anything (and may have fallen back to another playback): show the widget
        if self.media.as_ref().is_some_and(|m| m.take_dead_press()) {
            self.popup_start(popup::Style::Sddm);
        }
        // A tab is being woken for a Play: the widget comes up at once and stays up (`update_spinner` keeps it up)
        if self.media.as_ref().is_some_and(|m| m.is_waking()) {
            self.popup_start(popup::Style::Sddm);
        }
        let Some(playing) = self.media.as_ref().and_then(|m| m.playing_playbacks()) else { return };
        let now = self.epoch.elapsed().as_secs_f64();
        if self.pause_watch.borrow_mut().playing_changed(now, playing) {
            self.popup_start(popup::Style::Sddm);
        }
    }

    /// The Pause / Play-Pause media key was pressed. The key signal does not say which way playback went, so
    /// this only ARMS the pause detector (popup.rs, `PauseWatch`): the pop-up (the login theme's slide, the one
    /// chosen by eye) starts when a playback really goes from playing to not playing right after, and not for a
    /// resume. With no player at all there is nothing to show, so it is not armed.
    fn popup_media_key(self: &Rc<Self>) {
        if !self.media.as_ref().is_some_and(|m| m.state().current_view().is_some()) {
            return;
        }
        let now = self.epoch.elapsed().as_secs_f64();
        if self.pause_watch.borrow_mut().key_pressed(now) {
            self.popup_start(popup::Style::Sddm); // the pause was already seen a moment before the key signal
        }
    }

    /// Starts the media widget's pop-up in `style`: it comes in over the windows with the keyboard, holds a
    /// second after the last key, slides out and slides in again under the windows (popup.rs). While one is
    /// already up, this only keeps it up longer.
    fn popup_start(self: &Rc<Self>, style: popup::Style) {
        if self.sets.borrow().is_empty() {
            return;
        }
        // the speed and the hold come from ~/.config/normandy-shell/popup.conf, read afresh each time; the slides
        // then follow KDE's global animation speed (0 = no slide at all, the widget just appears and goes)
        let tuning = popup::Tuning::load().scaled(anim::factor());
        // popup.conf's clock_seconds is re-read here too; the clock tick is told at once (it re-arms for seconds or
        // minutes) and the clock bar redraws if that changes what it shows.
        let clock_seconds = load_clock_seconds();
        self.assets.clock_seconds.set(clock_seconds);
        let clock_changed = self.clock_sub.borrow().as_ref().is_some_and(|sub| sub.set_face(hud_clock_face(clock_seconds)));
        if clock_changed {
            self.redraw_clock_bars();
        }
        self.popup.borrow_mut().start(style, MEDIA_WINDOW_W as f64, tuning);
        // show the first frame (off to the right, invisible, over the windows) before the timer's first tick
        let frame = self.popup.borrow().frame();
        self.popup_apply(frame);
        if self.popup_timer.borrow().is_some() {
            return; // the timer is already running
        }
        let weak = Rc::downgrade(self);
        let last = Cell::new(Instant::now());
        // ~60 Hz for the slides; with animations off nothing moves, so the timer only counts the hold down
        // (dt is measured, so a slower tick costs nothing but a coarser end of the hold)
        let interval = if anim::is_off() { 100 } else { 16 };
        let id = glib::timeout_add_local(Duration::from_millis(interval), move || {
            let Some(hud) = weak.upgrade() else { return glib::ControlFlow::Break };
            let now = Instant::now();
            let dt = now.duration_since(last.replace(now)).as_secs_f64();
            hud.popup_step(dt)
        });
        *self.popup_timer.borrow_mut() = Some(id);
    }

    /// One timer tick: advance the pop-up and show its frame. Stops the timer when it is back at rest.
    fn popup_step(&self, dt: f64) -> glib::ControlFlow {
        let frame = self.popup.borrow_mut().tick(dt);
        self.popup_apply(frame);
        if self.popup.borrow().is_active() {
            glib::ControlFlow::Continue
        } else {
            *self.popup_timer.borrow_mut() = None; // the source ends itself by returning Break
            glib::ControlFlow::Break
        }
    }

    /// Puts one pop-up frame on the media windows: how far right of its place (a negative right margin), how
    /// opaque, and over or under the windows (layer). The window never takes the keyboard focus, so it stays with
    /// the page you are in; instead, when the pop-up starts taking input the arrow keys are taken as global
    /// shortcuts (mediakeys::arrows_on) and when it stops they are given back (arrows_off).
    fn popup_apply(&self, frame: popup::Frame) {
        let Ok(sets) = self.sets.try_borrow() else { return };
        let (_, was_up) = self.popup_applied.get();
        // Monitors a fullscreen mpv covers keep their widget at rest under the windows: the pop-up must not cover the
        // film. The other monitors pop up as usual.
        let quiet = self.media.as_ref().map(|m| m.fullscreen_mpv_displays()).unwrap_or_default();
        for set in sets.iter() {
            let Some(window) = set.media_area.root().and_then(|r| r.downcast::<ApplicationWindow>().ok()) else {
                continue;
            };
            let covered = set.monitor.as_ref().and_then(|m| m.connector()).is_some_and(|c| quiet.iter().any(|d| d == c.as_str()));
            if covered {
                window.set_margin(Edge::Right, 0);
                window.set_opacity(1.0);
                if window.layer() != Layer::Bottom {
                    window.set_layer(Layer::Bottom);
                }
                continue;
            }
            window.set_margin(Edge::Right, -(frame.offset.round() as i32));
            window.set_opacity(frame.alpha);
            let layer = if frame.overlay { Layer::Overlay } else { Layer::Bottom };
            if window.layer() != layer {
                window.set_layer(layer);
            }
        }
        if let Some(bus) = &self.shortcut_bus {
            if frame.up && !was_up {
                mediakeys::arrows_on(bus);
            } else if !frame.up && was_up {
                mediakeys::arrows_off(bus);
            }
        }
        self.popup_applied.set((frame.overlay, frame.up));
    }

    /// Starts the redraw timer while the selected tab is loading, being woken or not responding, or a Play is waiting
    /// for a tab to wake (the orbiting circle needs a frame every ~60 ms, and each tick keeps the pop-up up); the timer
    /// ends itself as soon as that is over, so an idle HUD draws nothing extra.
    fn update_spinner(self: &Rc<Self>) {
        let busy = |hud: &Hud| {
            hud.media.as_ref().is_some_and(|m| {
                m.is_waking() || m.state().current_view().is_some_and(|v| media::phase_is_busy(&v.phase))
            })
        };
        if self.spinner_timer.borrow().is_some() || !busy(self) {
            return;
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local(Duration::from_millis(60), move || {
            let Some(hud) = weak.upgrade() else { return glib::ControlFlow::Break };
            hud.redraw_media();
            // While a tab is being woken for a Play, every tick counts as input: the widget stays up for the whole wake
            if hud.media.as_ref().is_some_and(|m| m.is_waking()) {
                hud.popup.borrow_mut().input();
            }
            if busy(&hud) {
                glib::ControlFlow::Continue
            } else {
                *hud.spinner_timer.borrow_mut() = None; // the source ends itself by returning Break
                glib::ControlFlow::Break
            }
        });
        *self.spinner_timer.borrow_mut() = Some(id);
    }

    fn redraw_media(&self) {
        // try_borrow: sync_monitors holds `sets` mutably while it builds windows, and a
        // brand-new widget draws itself anyway, so skipping that moment loses nothing.
        if let Ok(sets) = self.sets.try_borrow() {
            for set in sets.iter() {
                set.media_area.queue_draw();
            }
        }
    }

    /// Redraws every monitor's clock bar (called by the clock tick when the shown time changes).
    fn redraw_clock_bars(&self) {
        if let Ok(sets) = self.sets.try_borrow() {
            for set in sets.iter() {
                if let Some(area) = set.areas.get(PANEL_CLOCK) {
                    area.queue_draw();
                }
            }
        }
    }
}

/// The KWin script the tab indicator loads (`tab-indicator/kwin-script/watch.js`) pushes its window report to the HUD
/// too: one script shared by both programs. The HUD reads only one field of it, the outputs that have a fullscreen
/// window on the CURRENT virtual desktop, and uses that so a fullscreen mpv left on another desktop does not stop the
/// pop-up (`MediaState::fullscreen_mpv_displays`). The object is registered on the HUD's own application connection,
/// whose bus name (io.github.terminus_star.NormandyHud) GTK already owns. Without the tab indicator nothing arrives and mpv's own
/// report decides alone.
fn watch_kwin_windows(hud: &Rc<Hud>) {
    const IFACE: &str = "io.github.terminus_star.NormandyHud.Windows";
    const PATH: &str = "/io/github/terminus_star/NormandyHud/Windows";
    let Some(connection) = hud.app.dbus_connection() else { return };
    let xml = format!(
        r#"<node><interface name="{IFACE}"><method name="UpdateWindows"><arg type="s" name="payload" direction="in"/></method><method name="EdgeHover"/></interface></node>"#
    );
    let Ok(node) = gio::DBusNodeInfo::for_xml(&xml) else { return };
    let Some(interface) = node.lookup_interface(IFACE) else { return };
    let weak = Rc::downgrade(hud);
    let result = connection
        .register_object(PATH, &interface)
        .method_call(move |_conn, _sender, _path, _iface, method, params, invocation| {
            match method {
                "UpdateWindows" => {
                    let (payload,): (String,) = params.get().unwrap_or_default();
                    if let Some(hud) = weak.upgrade() {
                        if let Some(media) = hud.media.as_ref() {
                            media.set_desktop_fullscreen_outputs(fullscreen_outputs_of(&payload));
                        }
                    }
                }
                // The KWin script's top-right screen corner (watch.js): the media widget pops up, as for a media key.
                "EdgeHover" => {
                    if let Some(hud) = weak.upgrade() {
                        hud.popup_start(popup::Style::Sddm);
                    }
                }
                _ => {
                    invocation.return_error(gio::DBusError::UnknownMethod, "only UpdateWindows and EdgeHover are implemented");
                    return;
                }
            }
            invocation.return_value(None);
        })
        .build();
    match result {
        Ok(id) => *hud.report_object.borrow_mut() = Some((connection, id)),
        Err(e) => eprintln!("normandy-hud: could not register the KWin window-report object: {e}"),
    }
}


/// Brings the sets in line with GDK's CURRENT monitor list: builds a full set for every
/// monitor that has none, then drops sets whose monitor is gone. Monitors are compared by
/// object identity (a replugged port is a fresh gdk::Monitor), never by list index. With
/// an empty list, one fallback set with no monitor is used so the HUD never vanishes.
fn sync_monitors(hud: &Rc<Hud>) {
    let Ok(mut sets) = hud.sets.try_borrow_mut() else {
        // Re-entered while a window was being built or destroyed (a GTK call below
        // dispatched another monitor-list change). Run again from the main loop once this
        // call has finished, rather than panicking on the RefCell.
        let again = Rc::clone(hud);
        glib::idle_add_local_once(move || sync_monitors(&again));
        return;
    };

    let display = gdk::Display::default().expect("a Wayland display");
    let model = display.monitors();
    let mut wanted: Vec<Option<gdk::Monitor>> = Vec::new();
    let mut claimed: Vec<String> = Vec::new();
    for i in 0..model.n_items() {
        let Some(monitor) = model.item(i).and_then(|o| o.downcast::<gdk::Monitor>().ok()) else {
            continue;
        };
        // At most one set per connector. GDK's list can carry a transient duplicate entry
        // for the same physical output across a reconfigure (old entry not yet removed
        // while the new one is already added); without this, two full sets would be bound
        // to the same output.
        if let Some(connector) = monitor.connector() {
            let connector = connector.to_string();
            if claimed.contains(&connector) {
                eprintln!("warning: monitor list reported connector {connector:?} more than once — skipping the duplicate");
                continue;
            }
            claimed.push(connector);
        }
        wanted.push(Some(monitor));
    }
    if wanted.is_empty() {
        wanted.push(None);
    }

    // Build first, destroy second: the new windows exist before the old ones go away, so
    // there is never a moment with no HUD on screen.
    let mut added = Vec::new();
    for monitor in &wanted {
        if sets.iter().any(|s| s.monitor == *monitor) {
            continue;
        }
        added.push(build_set(hud, monitor.as_ref()));
    }

    let (kept, gone): (Vec<MonitorSet>, Vec<MonitorSet>) =
        sets.drain(..).partition(|s| wanted.contains(&s.monitor));
    *sets = kept;
    sets.extend(added);
    for set in gone {
        destroy_set(set);
    }
}

fn build_set(hud: &Hud, monitor: Option<&gdk::Monitor>) -> MonitorSet {
    let (app, assets, stats) = (&hud.app, &hud.assets, &hud.stats);
    let areas = vec![
        create_bar_window(app, monitor, Rc::clone(assets), Rc::clone(stats)),
        create_cpu_window(app, monitor, Rc::clone(assets), Rc::clone(stats)),
        create_storage_window(app, monitor, Rc::clone(assets), Rc::clone(stats)),
        create_network_window(app, monitor, Rc::clone(assets), Rc::clone(stats)),
    ];
    let media_area = create_media_window(
        app,
        monitor,
        Rc::clone(assets),
        hud.media.clone(),
        Rc::clone(&hud.audio),
        Rc::clone(&hud.popup),
    );
    MonitorSet { monitor: monitor.cloned(), areas, media_area }
}

/// Destroys every window of a set. The DrawingArea's root() is its ApplicationWindow.
fn destroy_set(set: MonitorSet) {
    for area in set.areas.into_iter().chain(std::iter::once(set.media_area)) {
        if let Some(window) = area.root().and_then(|r| r.downcast::<gtk::Window>().ok()) {
            window.destroy();
        }
    }
}

fn create_bar_window(
    app: &Application,
    monitor: Option<&gdk::Monitor>,
    assets: Rc<Assets>,
    stats: Rc<RefCell<Stats>>,
) -> DrawingArea {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("Normandy HUD - Clock Bar")
        .decorated(false)
        // This window anchors both Left and Right edges so the compositor stretches
        // it to the full screen width — but that stretch arrives as an external
        // layer-shell configure/resize, which a non-resizable GTK window ignores.
        // Without this, the bar stays pinned at its 1px placeholder default_width
        // forever and never becomes visible.
        .resizable(true)
        .default_width(1)
        .default_height(BAR_HEIGHT)
        .build();

    window.add_css_class("normandy");
    window.init_layer_shell();
    window.set_monitor(monitor);
    window.set_namespace(Some("normandy-clock-bar"));
    window.set_layer(Layer::Bottom);
    window.set_keyboard_mode(KeyboardMode::None);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Left, true);
    window.set_anchor(Edge::Right, true);
    window.set_exclusive_zone(EXCLUSIVE_ZONE);

    let area = DrawingArea::new();
    area.add_css_class("normandy-area");
    area.set_content_height(BAR_HEIGHT);
    assets.register(&area);
    area.set_draw_func(move |_area, cr, width, _height| {
        let stats = stats.borrow();
        draw_clock_bar(cr, width.max(1), BAR_HEIGHT, &assets, &stats);
    });

    window.set_child(Some(&area));
    window.present();
    area
}

fn create_cpu_window(
    app: &Application,
    monitor: Option<&gdk::Monitor>,
    assets: Rc<Assets>,
    stats: Rc<RefCell<Stats>>,
) -> DrawingArea {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("Normandy HUD - CPU/RAM")
        .decorated(false)
        .resizable(false)
        .default_width(CPU_PANEL_W)
        .default_height(CPU_PANEL_H)
        .build();

    window.add_css_class("normandy");
    window.init_layer_shell();
    window.set_monitor(monitor);
    window.set_namespace(Some("normandy-cpu-ram"));
    window.set_layer(Layer::Bottom);
    window.set_keyboard_mode(KeyboardMode::None);
    window.set_anchor(Edge::Bottom, true);
    // Matches the original skin: CPU/RAM sits bottom-left, Storage bottom-right.
    // No Left margin — flush against the true screen edge, same convention as the
    // network panel's top-left corner. Only the Bottom margin stays, since that's
    // what keeps this panel's own vertical position (above the clock bar) unchanged.
    window.set_anchor(Edge::Left, true);
    window.set_margin(Edge::Bottom, BAR_HEIGHT + 12);
    window.set_exclusive_zone(EXCLUSIVE_ZONE);

    let area = DrawingArea::new();
    area.add_css_class("normandy-area");
    area.set_content_width(CPU_PANEL_W);
    area.set_content_height(CPU_PANEL_H);
    assets.register(&area);
    // Clicking the CPU vendor logo switches the HUD's style (classic <-> me1) for every panel, and saves it.
    let click = gtk::GestureClick::new();
    {
        let assets = Rc::clone(&assets);
        click.connect_released(move |_gesture, _n_press, x, y| {
            if in_rect(x, y, CPU_LOGO_RECT) {
                assets.set_style(assets.style().toggled());
            }
        });
    }
    area.add_controller(click);
    area.set_draw_func(move |_area, cr, _width, _height| {
        let stats = stats.borrow();
        draw_cpu_panel(cr, &assets, &stats);
    });

    window.set_child(Some(&area));
    window.present();
    area
}

fn create_storage_window(
    app: &Application,
    monitor: Option<&gdk::Monitor>,
    assets: Rc<Assets>,
    stats: Rc<RefCell<Stats>>,
) -> DrawingArea {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("Normandy HUD - Storage")
        .decorated(false)
        .resizable(false)
        .default_width(CPU_PANEL_W)
        .default_height(CPU_PANEL_H)
        .build();

    window.add_css_class("normandy");
    window.init_layer_shell();
    window.set_monitor(monitor);
    window.set_namespace(Some("normandy-storage"));
    window.set_layer(Layer::Bottom);
    window.set_keyboard_mode(KeyboardMode::None);
    window.set_anchor(Edge::Bottom, true);
    // Matches the original skin: Storage sits bottom-right, CPU/RAM bottom-left.
    // No Right margin — flush against the true screen edge, mirroring the CPU panel.
    window.set_anchor(Edge::Right, true);
    window.set_margin(Edge::Bottom, BAR_HEIGHT + 12);
    window.set_exclusive_zone(EXCLUSIVE_ZONE);

    let area = DrawingArea::new();
    area.add_css_class("normandy-area");
    area.set_content_width(CPU_PANEL_W);
    area.set_content_height(CPU_PANEL_H);
    assets.register(&area);

    // Clicking a drive-selector button switches which drive the panel shows. Layer-
    // shell only gates *keyboard* focus (KeyboardMode above) — pointer input reaches
    // the surface normally, the same way clicking a desktop icon does.
    let click_stats = Rc::clone(&stats);
    let click_area = area.downgrade();
    let click = gtk::GestureClick::new();
    click.connect_pressed(move |_gesture, _n_press, x, y| {
        let mut changed = false;

        if let Some(idx) = drive_button_at(x, y) {
            let mut stats = click_stats.borrow_mut();
            if idx < stats.drives.len() {
                stats.selected_drive = idx;
                changed = true;
            }
        } else if logo_icon_hit(x, y) {
            let mut stats = click_stats.borrow_mut();
            let selected = stats.selected_drive;
            if let Some(label) = stats.drives.get(selected).map(|d| d.label.clone()) {
                let next = (stats.logo_presets.get(&label).copied().unwrap_or(0) + 1) % 4;
                stats.logo_presets.insert(label, next);
                save_logo_presets(&stats.logo_presets);
                changed = true;
            }
        }

        // Redraw immediately rather than waiting for the next 1-second refresh tick
        // — a click should feel instant, not laggy.
        if changed {
            if let Some(area) = click_area.upgrade() {
                area.queue_draw();
            }
        }
    });
    area.add_controller(click);

    area.set_draw_func(move |_area, cr, _width, _height| {
        let stats = stats.borrow();
        draw_storage_panel(cr, &assets, &stats);
    });

    window.set_child(Some(&area));
    window.present();
    area
}

fn create_network_window(
    app: &Application,
    monitor: Option<&gdk::Monitor>,
    assets: Rc<Assets>,
    stats: Rc<RefCell<Stats>>,
) -> DrawingArea {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("Normandy HUD - Network")
        .decorated(false)
        .resizable(false)
        .default_width(NET_PANEL_W)
        .default_height(NET_PANEL_H)
        .build();

    window.add_css_class("normandy");
    window.init_layer_shell();
    window.set_monitor(monitor);
    window.set_namespace(Some("normandy-network"));
    window.set_layer(Layer::Bottom);
    window.set_keyboard_mode(KeyboardMode::None);
    // Matches the original skin: top-left, unlike the other three panels/bar which
    // all anchor to the bottom. No margin here, same as create_bar_window — flush
    // against the true corner rather than offset by an arbitrary gap - unless a top bar
    // reserves space there, in which case TOP_PANEL_EXCLUSIVE_ZONE makes this sit just
    // below it (unlike the bottom panels, which ignore other surfaces' zones).
    window.set_anchor(Edge::Top, true);
    window.set_anchor(Edge::Left, true);
    window.set_exclusive_zone(TOP_PANEL_EXCLUSIVE_ZONE);

    let area = DrawingArea::new();
    area.add_css_class("normandy-area");
    area.set_content_width(NET_PANEL_W);
    area.set_content_height(NET_PANEL_H);
    assets.register(&area);
    area.set_draw_func(move |_area, cr, _width, _height| {
        let stats = stats.borrow();
        draw_network_panel(cr, &assets, &stats);
    });

    window.set_child(Some(&area));
    window.present();
    area
}

/// Everything in the media widget that reacts to the pointer.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MediaHit {
    Prev,
    Play,
    Next,
    Loop,
    Shuffle,
    SeekBack,
    SeekForward,
    /// The progress bar: where in it the click landed is worked out from x at click time.
    Seek,
    Mute,
    PlayerPrev,
    PlayerNext,
    /// The album cover: raises the player's window.
    Cover,
    /// Header buttons for a browser tab: put it to sleep, remove it from the list.
    Sleep,
    Forget,
    /// The thin slider along the bottom edge: the shown player's own volume (not the system volume of `Mute`).
    PlayerVolume,
}

/// Pointer state of one media window: what is under the pointer and what is held down.
/// Drives which frame of a button's sprite sheet is drawn.
#[derive(Clone, Copy, Default)]
struct MediaUi {
    hover: Option<MediaHit>,
    pressed: Option<MediaHit>,
    /// Where the pointer is over the media window (the tooltip above the progress bar follows its x while hovering).
    pointer: Option<(f64, f64)>,
    /// Set while the progress bar is being dragged: the fraction (0..=1) of the track the pointer is at. The bar, the
    /// clock and the bubble show it; the seek itself happens once, when the button is released.
    scrub: Option<f64>,
    /// Set while the player-volume slider is being dragged (the volume follows the pointer live).
    volume_drag: bool,
}

fn in_rect(x: f64, y: f64, r: (f64, f64, f64, f64)) -> bool {
    x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3
}

/// The fraction (0..=1) of the progress bar that x (in widget pixels) is at; clamped, so a drag that leaves the bar
/// sideways still means "the very start" or "the very end".
fn seek_fraction_at(x: f64) -> f64 {
    ((x - MEDIA_SEEK_RECT.0) / MEDIA_SEEK_RECT.2).clamp(0.0, 1.0)
}

/// The text of the bubble above the progress bar: the time the pointer is at and the track's length.
fn scrub_label(fraction: f64, length_us: i64) -> String {
    let at = (fraction.clamp(0.0, 1.0) * length_us as f64) as i64;
    format!("{} / {}", media::format_clock(at), media::format_clock(length_us))
}

/// The player-volume slider's value (0..=1) at y in widget pixels: 0 at its bottom end, 1 at its top end.
fn player_volume_at(y: f64) -> f64 {
    media::volume_at(MEDIA_VOLUME_SLIDER_TOP + MEDIA_VOLUME_SLIDER_H - y, 0.0, MEDIA_VOLUME_SLIDER_H)
}

/// What is under (x, y). `has_volume`: the shown player exposes Volume, so its slider zone exists.
fn media_hit_at(x: f64, y: f64, has_volume: bool) -> Option<MediaHit> {
    [
        (MEDIA_PREV_RECT, MediaHit::Prev),
        (MEDIA_PLAY_RECT, MediaHit::Play),
        (MEDIA_NEXT_RECT, MediaHit::Next),
        (MEDIA_LOOP_RECT, MediaHit::Loop),
        (MEDIA_SHUFFLE_RECT, MediaHit::Shuffle),
        (MEDIA_SEEK_BACK_RECT, MediaHit::SeekBack),
        (MEDIA_SEEK_FWD_RECT, MediaHit::SeekForward),
        (MEDIA_SEEK_RECT, MediaHit::Seek),
        (MEDIA_VOLUME_RECT, MediaHit::Mute),
        (MEDIA_PLAYER_PREV_RECT, MediaHit::PlayerPrev),
        (MEDIA_PLAYER_NEXT_RECT, MediaHit::PlayerNext),
        (MEDIA_SLEEP_RECT, MediaHit::Sleep),
        (MEDIA_FORGET_RECT, MediaHit::Forget),
        (MEDIA_COVER_RECT, MediaHit::Cover),
    ]
    .into_iter()
    .find(|(rect, _)| in_rect(x, y, *rect))
    .map(|(_, hit)| hit)
    // last, so every other control keeps its own pixels
    .or_else(|| (has_volume && in_rect(x, y, MEDIA_VOLUME_ZONE)).then_some(MediaHit::PlayerVolume))
}

/// The shown player exposes Volume (see `MediaState::volume_available`).
fn media_has_volume(media: &Option<Rc<media::Media>>) -> bool {
    media.as_ref().is_some_and(|m| m.state().volume_available())
}

/// The text of the bubble beside the player-volume slider: the volume as a whole percent.
fn volume_label(v: f64) -> String {
    format!("{}%", (v.clamp(0.0, 1.0) * 100.0).round() as i32)
}

/// Size of the volume bubble's popover surface (it is drawn right-aligned inside, see `draw_volume_bubble`).
const VOLUME_TIP_W: i32 = 52;
const VOLUME_TIP_H: i32 = 22;

/// The bubble to the left of the media widget showing the player-volume value: a `gtk::Popover` parented to the media
/// area (so the compositor places it as an xdg_popup of the layer surface, outside the widget, following its slide),
/// with GTK's own popover look stripped by CSS so only the cairo-drawn bubble shows. Returns the popover and the
/// small DrawingArea inside it (queue_draw on that to repaint); `shown` is the value it draws.
fn build_volume_tip(area: &DrawingArea, shown: Rc<Cell<f64>>, assets: Rc<Assets>) -> (gtk::Popover, DrawingArea) {
    let css = gtk::CssProvider::new();
    css.load_from_data(
        "popover.normandy-volume-tip, popover.normandy-volume-tip > contents \
         { background: none; box-shadow: none; border: none; padding: 0; margin: 0; min-width: 0; min-height: 0; }",
    );
    gtk::style_context_add_provider_for_display(&area.display(), &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);

    let tip_area = DrawingArea::new();
    tip_area.set_content_width(VOLUME_TIP_W);
    tip_area.set_content_height(VOLUME_TIP_H);
    assets.register(&tip_area);
    tip_area.set_draw_func(move |_a, cr, w, h| {
        match assets.style() {
            HudStyle::Classic => draw_volume_bubble(cr, &volume_label(shown.get()), "Slider", w as f64, h as f64),
            HudStyle::Me1 => style_me1::draw_volume_bubble(cr, &volume_label(shown.get()), w as f64, h as f64),
        }
    });

    let tip = gtk::Popover::new();
    tip.add_css_class("normandy-volume-tip");
    tip.set_parent(area);
    tip.set_position(gtk::PositionType::Left);
    tip.set_has_arrow(false);
    tip.set_autohide(false);
    tip.set_can_focus(false);
    tip.set_focusable(false);
    tip.set_can_target(false); // purely visual: never takes pointer input
    tip.set_child(Some(&tip_area));
    // a popover must be unparented before its parent goes away
    let tip_for_destroy = tip.clone();
    area.connect_destroy(move |_| tip_for_destroy.unparent());
    (tip, tip_area)
}

/// Shows, moves or hides the volume bubble from the pointer state: while dragging the slider it shows the player's
/// current volume (updated optimistically on each set_volume); while hovering the slider zone it shows the value
/// under the pointer; otherwise (or for a player without Volume) it is hidden.
fn sync_volume_tip(
    tip: &gtk::Popover,
    tip_area: &DrawingArea,
    shown: &Cell<f64>,
    ui: MediaUi,
    media: &Option<Rc<media::Media>>,
) {
    let volume = media.as_ref().and_then(|m| m.state().current_view()).and_then(|v| v.volume);
    let value = match (volume, ui.volume_drag, ui.hover, ui.pointer) {
        (Some(v), true, _, _) => Some(v),
        (Some(_), false, Some(MediaHit::PlayerVolume), Some((_, y))) => Some(player_volume_at(y)),
        _ => None,
    };
    match value {
        Some(v) => {
            let v = v.clamp(0.0, 1.0);
            shown.set(v);
            let y = MEDIA_VOLUME_SLIDER_TOP + MEDIA_VOLUME_SLIDER_H * (1.0 - v);
            tip.set_pointing_to(Some(&gdk::Rectangle::new(0, y as i32, 1, 1)));
            if !tip.is_visible() {
                tip.popup();
            }
            tip_area.queue_draw();
        }
        None => {
            if tip.is_visible() {
                tip.popdown();
            }
        }
    }
}

/// The bubble inside the volume popover: like `draw_scrub_bubble` (dark body, amber outline) but with the notch on its
/// right side pointing at the slider, vertically centred. Right-aligned, with a small transparent gap at the right.
fn draw_volume_bubble(cr: &Context, label: &str, font: &str, w: f64, h: f64) {
    let width = measure_text_width(cr, label, font, MEDIA_SMALL_TEXT_PX) + 10.0;
    let height = 14.0;
    let right = w - 8.0; // 4 px notch + 4 px gap
    let left = right - width;
    let top = (h - height) / 2.0;
    let _ = cr.save();
    cr.new_path();
    cr.rectangle(left, top, width, height);
    set_source(cr, Rgb(10, 21, 36), 0.96);
    let _ = cr.fill_preserve();
    set_source(cr, MEDIA_ICON_AMBER, 0.9);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
    // the notch, pointing right at the slider
    cr.new_path();
    cr.move_to(right, h / 2.0 - 3.0);
    cr.line_to(right, h / 2.0 + 3.0);
    cr.line_to(right + 4.0, h / 2.0);
    cr.close_path();
    let _ = cr.fill();
    let _ = cr.restore();
    draw_text(cr, label, left + width / 2.0, top + 2.5, MEDIA_SMALL_TEXT_PX, Align::Center, font, COLOR_FONT, 1.0);
}

fn create_media_window(
    app: &Application,
    monitor: Option<&gdk::Monitor>,
    assets: Rc<Assets>,
    media: Option<Rc<media::Media>>,
    audio: Rc<audio::Audio>,
    popup: Rc<RefCell<popup::Popup>>,
) -> DrawingArea {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("Normandy HUD - Media")
        .decorated(false)
        .resizable(false)
        .default_width(MEDIA_WINDOW_W)
        .default_height(MEDIA_PANEL_H)
        .build();

    window.add_css_class("normandy");
    window.init_layer_shell();
    window.set_monitor(monitor);
    // KWin reads this string ONCE, when the window is created, and turns it into the window's TYPE
    // (KWin's layershellv1window.cpp, scopeToType()): "notification" makes it a notification window, "dock"
    // a dock, anything else (like the other HUD windows' names) a normal window. A normal window gets KWin's
    // fade / scale / glide effects when it appears or goes away, which played over the media pop-up; those
    // effects skip notification windows (they only take normal windows and dialogs). So the pop-up widget is
    // named "notification". Side effect to watch: KWin's own "Sliding notifications" effect now applies to this
    // window too (an intro when it is first shown, and a spring on every position change, which includes
    // popup.rs's per-frame margin slide). That was not tried before this change.
    window.set_namespace(Some("notification"));
    window.set_layer(Layer::Bottom);
    window.set_keyboard_mode(KeyboardMode::None);
    // Top-right. Like the network panel (top-left) it sits below any top bar that has
    // reserved space, instead of ignoring it.
    window.set_anchor(Edge::Top, true);
    window.set_anchor(Edge::Right, true);
    window.set_exclusive_zone(TOP_PANEL_EXCLUSIVE_ZONE);

    let area = DrawingArea::new();
    area.add_css_class("normandy-area");
    area.set_content_width(MEDIA_WINDOW_W);
    area.set_content_height(MEDIA_PANEL_H);
    assets.register(&area);

    let ui = Rc::new(Cell::new(MediaUi::default()));
    // The bubble left of the widget for the player-volume slider (see `build_volume_tip`).
    let tip_value = Rc::new(Cell::new(0.0f64));
    let (tip, tip_area) = build_volume_tip(&area, Rc::clone(&tip_value), Rc::clone(&assets));

    // Hover: only the sprite buttons and arrows change look, so the redraw is skipped
    // unless the thing under the pointer actually changed.
    let motion = gtk::EventControllerMotion::new();
    {
        let (ui, area_weak) = (Rc::clone(&ui), area.downgrade());
        let media = media.clone();
        let (tip, tip_area, tip_value) = (tip.clone(), tip_area.clone(), Rc::clone(&tip_value));
        let popup = Rc::clone(&popup);
        motion.connect_motion(move |_ctl, x, y| {
            // the pointer on the widget keeps a popped-up widget up (a popup the screen corner started would
            // otherwise slide out under the pointer); no effect when nothing is popped up
            popup.borrow_mut().input();
            let x = x - MEDIA_LEFT_STRIP as f64; // window -> panel coordinates
            let hit = media_hit_at(x, y, media_has_volume(&media));
            let mut state = ui.get();
            state.pointer = Some((x, y));
            let hover_changed = state.hover != hit;
            state.hover = hit;
            ui.set(state);
            // the bubble follows the pointer's y while it is over the slider zone (and hides when it leaves)
            if hover_changed || hit == Some(MediaHit::PlayerVolume) {
                sync_volume_tip(&tip, &tip_area, &tip_value, state, &media);
            }
            if let Some(area) = area_weak.upgrade() {
                if hover_changed {
                    // A hand over the cover says it is a button.
                    area.set_cursor_from_name(if hit == Some(MediaHit::Cover) { Some("pointer") } else { None });
                }
                // over the progress bar the bubble follows the pointer, so every move redraws
                if hover_changed || hit == Some(MediaHit::Seek) {
                    area.queue_draw();
                }
            }
        });
    }
    {
        let (ui, area_weak) = (Rc::clone(&ui), area.downgrade());
        let (tip, tip_area, tip_value, media) = (tip.clone(), tip_area.clone(), Rc::clone(&tip_value), media.clone());
        motion.connect_leave(move |_ctl| {
            ui.set(MediaUi::default());
            sync_volume_tip(&tip, &tip_area, &tip_value, ui.get(), &media);
            if let Some(area) = area_weak.upgrade() {
                area.set_cursor_from_name(None);
                area.queue_draw();
            }
        });
    }
    area.add_controller(motion);

    // Click: the action runs on press (like the other panels) and the pressed frame stays
    // up until release.
    let click = gtk::GestureClick::new();
    {
        let (ui, area_weak) = (Rc::clone(&ui), area.downgrade());
        let (media, audio) = (media.clone(), Rc::clone(&audio));
        let popup = Rc::clone(&popup);
        click.connect_pressed(move |_gesture, _n_press, x, y| {
            let x = x - MEDIA_LEFT_STRIP as f64; // window -> panel coordinates
            // a click anywhere on the widget while it is popped up restarts its hold (popup.rs)
            popup.borrow_mut().input();
            let Some(hit) = media_hit_at(x, y, media_has_volume(&media)) else { return };
            let mut state = ui.get();
            state.pressed = Some(hit);
            ui.set(state);
            match hit {
                MediaHit::Prev => media.iter().for_each(|m| m.previous()),
                MediaHit::Play => media.iter().for_each(|m| m.play_pause()),
                MediaHit::Next => media.iter().for_each(|m| m.next()),
                MediaHit::PlayerPrev => media.iter().for_each(|m| m.cycle_player(-1)),
                MediaHit::PlayerNext => media.iter().for_each(|m| m.cycle_player(1)),
                MediaHit::Loop => media.iter().for_each(|m| m.cycle_loop()),
                MediaHit::Shuffle => media.iter().for_each(|m| m.toggle_shuffle()),
                MediaHit::SeekBack => media.iter().for_each(|m| m.seek_by(-MEDIA_SEEK_STEP_US)),
                MediaHit::SeekForward => media.iter().for_each(|m| m.seek_by(MEDIA_SEEK_STEP_US)),
                // seeking is done by the drag gesture below (a click is a drag of zero length), once, on release
                MediaHit::Seek => {}
                // same for the player-volume slider, but the volume follows the pointer all along
                MediaHit::PlayerVolume => {}
                MediaHit::Mute => audio.toggle_mute(),
                MediaHit::Cover => media.iter().for_each(|m| m.raise_selected()),
                MediaHit::Sleep => media.iter().for_each(|m| m.discard_selected()),
                MediaHit::Forget => media.iter().for_each(|m| m.close_selected()),
            }
            if let Some(area) = area_weak.upgrade() {
                area.queue_draw();
            }
        });
    }
    {
        let (ui, area_weak) = (Rc::clone(&ui), area.downgrade());
        click.connect_released(move |_gesture, _n_press, _x, _y| {
            let mut state = ui.get();
            state.pressed = None;
            ui.set(state);
            if let Some(area) = area_weak.upgrade() {
                area.queue_draw();
            }
        });
    }
    area.add_controller(click);

    // Dragging the progress bar: while the button is down the bar, the clock and a bubble above it show where the
    // pointer is (`MediaUi::scrub`); the seek is sent once, on release (a plain click is a drag of zero length), so the
    // player is not flooded with seeks. Dragging past the ends of the bar means the start or the end.
    let drag = gtk::GestureDrag::new();
    let drag_start_x = Rc::new(Cell::new(0.0f64));
    // Where a drag on the (vertical) player-volume slider started.
    let drag_start_y = Rc::new(Cell::new(0.0f64));
    {
        let (ui, area_weak) = (Rc::clone(&ui), area.downgrade());
        let (media, popup, start_x) = (media.clone(), Rc::clone(&popup), Rc::clone(&drag_start_x));
        let start_y = Rc::clone(&drag_start_y);
        let (tip, tip_area, tip_value) = (tip.clone(), tip_area.clone(), Rc::clone(&tip_value));
        drag.connect_drag_begin(move |_g, x, y| {
            let x = x - MEDIA_LEFT_STRIP as f64; // window -> panel coordinates
            let can_seek = media.as_ref().is_some_and(|m| m.state().current_view().is_some_and(|v| v.can_seek && v.length_us > 0));
            // The player-volume slider: the press already sets the volume, and the drag then follows the pointer.
            if media_hit_at(x, y, media_has_volume(&media)) == Some(MediaHit::PlayerVolume) {
                popup.borrow_mut().input();
                start_y.set(y);
                let mut state = ui.get();
                state.volume_drag = true;
                ui.set(state);
                media.iter().for_each(|m| m.set_volume(player_volume_at(y)));
                sync_volume_tip(&tip, &tip_area, &tip_value, state, &media);
                if let Some(area) = area_weak.upgrade() {
                    area.queue_draw();
                }
                return;
            }
            if media_hit_at(x, y, false) != Some(MediaHit::Seek) || !can_seek {
                return;
            }
            popup.borrow_mut().input();
            start_x.set(x);
            let mut state = ui.get();
            state.scrub = Some(seek_fraction_at(x));
            ui.set(state);
            if let Some(area) = area_weak.upgrade() {
                area.queue_draw();
            }
        });
    }
    {
        let (ui, area_weak) = (Rc::clone(&ui), area.downgrade());
        let (popup, start_x, start_y) = (Rc::clone(&popup), Rc::clone(&drag_start_x), Rc::clone(&drag_start_y));
        let media = media.clone();
        let (tip, tip_area, tip_value) = (tip.clone(), tip_area.clone(), Rc::clone(&tip_value));
        drag.connect_drag_update(move |_g, dx, dy| {
            let mut state = ui.get();
            if state.volume_drag {
                popup.borrow_mut().input();
                media.iter().for_each(|m| m.set_volume(player_volume_at(start_y.get() + dy)));
                sync_volume_tip(&tip, &tip_area, &tip_value, state, &media);
                return;
            }
            if state.scrub.is_none() {
                return;
            }
            popup.borrow_mut().input(); // a drag is input: the pop-up stays up while it goes on
            state.scrub = Some(seek_fraction_at(start_x.get() + dx));
            ui.set(state);
            if let Some(area) = area_weak.upgrade() {
                area.queue_draw();
            }
        });
    }
    {
        let (ui, area_weak) = (Rc::clone(&ui), area.downgrade());
        let (media, start_x, start_y) = (media.clone(), Rc::clone(&drag_start_x), Rc::clone(&drag_start_y));
        let (tip, tip_area, tip_value) = (tip.clone(), tip_area.clone(), Rc::clone(&tip_value));
        drag.connect_drag_end(move |_g, dx, dy| {
            let mut state = ui.get();
            if state.volume_drag {
                state.volume_drag = false;
                ui.set(state);
                media.iter().for_each(|m| m.set_volume(player_volume_at(start_y.get() + dy)));
                // after a drag the bubble goes back to hover behaviour (shown only if the pointer is still on the zone)
                sync_volume_tip(&tip, &tip_area, &tip_value, state, &media);
                if let Some(area) = area_weak.upgrade() {
                    area.queue_draw();
                }
                return;
            }
            if state.scrub.take().is_none() {
                return;
            }
            ui.set(state);
            let fraction = seek_fraction_at(start_x.get() + dx);
            media.iter().for_each(|m| m.seek_fraction(fraction));
            if let Some(area) = area_weak.upgrade() {
                area.queue_draw();
            }
        });
    }
    area.add_controller(drag);

    // Scrolling anywhere over the widget changes the volume: up = louder, one 2% step per
    // wheel notch (a notch reports dy = -1 for up). Touchpads send many small fractional
    // deltas instead, so they are summed and a step fires only each time the total
    // crosses +-1; otherwise one swipe would launch dozens of wpctl processes.
    // Touchpad scrolls (ScrollUnit::Surface; a wheel reports ScrollUnit::Wheel) run the other way (owner, 2026-11-30).
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    {
        let audio = Rc::clone(&audio);
        let popup = Rc::clone(&popup);
        let accumulated = Cell::new(0.0_f64);
        scroll.connect_scroll(move |ctl, _dx, dy| {
            // scrolling for the volume is input: it restarts the pop-up's hold (popup.rs)
            popup.borrow_mut().input();
            let dy = if ctl.unit() == gdk::ScrollUnit::Surface { -dy } else { dy };
            accumulated.set(accumulated.get() + dy);
            while accumulated.get() <= -1.0 {
                audio.volume_up();
                accumulated.set(accumulated.get() + 1.0);
            }
            while accumulated.get() >= 1.0 {
                audio.volume_down();
                accumulated.set(accumulated.get() - 1.0);
            }
            glib::Propagation::Stop
        });
    }
    area.add_controller(scroll);

    // (This window never has keyboard focus: the pop-up's arrow keys arrive as global shortcuts, see
    // `setup_global_keys` and `Hud::popup_arrow`; scroll and click above reach it through the pointer.)
    area.set_draw_func(move |_area, cr, _width, _height| {
        cr.translate(MEDIA_LEFT_STRIP as f64, 0.0); // panel coordinates: x 0 = the artwork's left edge
        draw_media_panel(cr, &assets, media.as_deref(), &audio, ui.get());
    });

    window.set_child(Some(&area));
    // Clicks: the panel itself, plus only the slider's rows of the extra left strip; the rest of the strip lets clicks
    // through to whatever is below. (GTK sets a window's input region itself only for client-side shadows, which this
    // window has none of, so setting it once when the surface exists is enough.)
    window.connect_map(|window| {
        let Some(surface) = window.surface() else { return };
        let strip = MEDIA_LEFT_STRIP;
        let region = gtk::cairo::Region::create_rectangle(&gtk::cairo::RectangleInt::new(strip, 0, MEDIA_PANEL_W, MEDIA_PANEL_H));
        let (_, zy, _, zh) = MEDIA_VOLUME_ZONE;
        let _ = region.union_rectangle(&gtk::cairo::RectangleInt::new(0, zy as i32, strip, zh as i32));
        surface.set_input_region(Some(&region));
    });
    window.present();
    area
}

/// Layout numbers come from the original skin's Player.ini (see the MEDIA_* constants);
/// the player selector in the header strip is new.
fn draw_media_panel(cr: &Context, assets: &Assets, media: Option<&media::Media>, audio: &audio::Audio, ui: MediaUi) {
    if assets.style() == HudStyle::Me1 {
        return style_me1::draw_media_panel(cr, assets, media, audio, ui);
    }
    let font = "Slider";
    draw_scaled_pixbuf(cr, assets.media_bg(), 0.0, 0.0, MEDIA_PANEL_W as f64, MEDIA_PANEL_H as f64);

    let state = media.map(|m| m.state());
    // The selected playback with its entries merged (see MediaState::current_view).
    let view = state.as_ref().and_then(|s| s.current_view());
    let player = view.as_ref();

    // Header strip: which player is shown, with arrows to cycle when there are several.
    let (index, count) = state.as_ref().and_then(|s| s.selection()).unwrap_or((0, 0));
    if let Some(p) = player {
        let counter = if count > 1 { format!(" {index}/{count}") } else { String::new() };
        let name = fit_label(cr, "", &p.identity, &counter, font, MEDIA_BUTTON_TEXT_PX, 150.0);
        draw_text(cr, &format!("{name}{counter}"), 28.0, 10.0, MEDIA_BUTTON_TEXT_PX, Align::Left, font, COLOR_FONT, 1.0);
    }
    if count > 1 {
        draw_selector_arrow(cr, MEDIA_PLAYER_PREV_RECT, true, ui.hover == Some(MediaHit::PlayerPrev));
        draw_selector_arrow(cr, MEDIA_PLAYER_NEXT_RECT, false, ui.hover == Some(MediaHit::PlayerNext));
    }
    // A browser tab of MPRIS-PRIME reports its state (empty phase = not one): the presence dot and the sleep button.
    if let Some(p) = player.filter(|p| !p.phase.is_empty()) {
        draw_presence(cr, MEDIA_PRESENCE_POS, &p.phase);
        draw_tab_button(cr, MEDIA_SLEEP_RECT, TabIcon::Sleep, ui.hover == Some(MediaHit::Sleep));
    }
    // The X: closes a tab, or quits mpv.
    if player.is_some_and(|p| p.closable) {
        draw_tab_button(cr, MEDIA_FORGET_RECT, TabIcon::Remove, ui.hover == Some(MediaHit::Forget));
    }

    // Track text.
    match player {
        Some(p) => {
            let title = fit_label(cr, "Title: ", &p.title, "", font, MEDIA_TEXT_PX, 280.0);
            let artist = fit_label(cr, "Artist: ", &p.artist, "", font, MEDIA_TEXT_PX, 210.0);
            let album = fit_label(cr, "Album: ", &p.album, "", font, MEDIA_TEXT_PX, 210.0);
            draw_text(cr, &format!("Title: {title}"), 5.0, 33.0, MEDIA_TEXT_PX, Align::Left, font, COLOR_FONT, 1.0);
            draw_text(cr, &format!("Artist: {artist}"), 5.0, 49.0, MEDIA_TEXT_PX, Align::Left, font, COLOR_FONT, 1.0);
            match media::phase_label(&p.phase) {
                // the browser reports downtime (loading, asleep, waking, not responding): say so, in amber, in place of the album line
                Some(label) => draw_text(cr, label, 5.0, 65.0, MEDIA_TEXT_PX, Align::Left, font, MEDIA_ICON_AMBER, 1.0),
                None => draw_text(cr, &format!("Album: {album}"), 5.0, 65.0, MEDIA_TEXT_PX, Align::Left, font, COLOR_FONT, 1.0),
            }
        }
        None => {
            draw_text(cr, "No player running", 5.0, 33.0, MEDIA_TEXT_PX, Align::Left, font, COLOR_FONT, 1.0);
        }
    }

    // Cover: a framed square holding the album art, or the skin's rings when there is none.
    let _ = cr.save();
    set_source(cr, COLOR_FONT, 90.0 / 255.0);
    cr.rectangle(218.0, 48.0, 74.0, 74.0);
    let _ = cr.fill();
    set_source(cr, Rgb(10, 21, 36), 150.0 / 255.0);
    cr.rectangle(220.0, 50.0, 70.0, 70.0);
    let _ = cr.fill();
    let _ = cr.restore();
    match player.and_then(|p| p.art.as_ref()) {
        Some(art) => draw_scaled_pixbuf(cr, art, 220.0, 50.0, 70.0, 70.0),
        None => {
            draw_ring(cr, 255.0, 85.0, 15.0, 33.0, 200.0 / 255.0);
            draw_ring(cr, 255.0, 85.0, 7.0, 15.0, 90.0 / 255.0);
        }
    }
    // Under the pointer the frame lights up amber, like the other clickable cues.
    if ui.hover == Some(MediaHit::Cover) {
        let _ = cr.save();
        set_source(cr, MEDIA_ICON_AMBER, 1.0);
        cr.set_line_width(1.0);
        cr.rectangle(MEDIA_COVER_RECT.0 + 0.5, MEDIA_COVER_RECT.1 + 0.5, MEDIA_COVER_RECT.2 - 1.0, MEDIA_COVER_RECT.3 - 1.0);
        let _ = cr.stroke();
        let _ = cr.restore();
    }

    // Volume: the long thin line across the top plus eight short stepped ones that fill in
    // turn over the last stretch (this used to show playback progress; the two swapped). All
    // fill from the right, like the skin. "n%" sits at the top right where the line widens;
    // clicking it toggles mute. (The line is `hud_art::draw_top_line`, shared with the notification cards.)
    let volume = audio.volume();
    let level = volume.map_or(0.0, |v| if v.muted { 0.0 } else { v.level.clamp(0.0, 1.0) });
    let _ = cr.save();
    set_source(cr, COLOR_FONT, 150.0 / 255.0);
    hud_art::draw_top_line(cr, level, hud_art::Anchor::Right);
    let _ = cr.restore();
    let volume_label = match volume {
        Some(v) if v.muted => "Mute".to_string(),
        Some(v) => format!("{}%", (v.level * 100.0).round() as i32),
        None => "--%".to_string(),
    };
    // Amber like the other "active" cues, brighter under the pointer.
    let volume_color = if ui.hover == Some(MediaHit::Mute) { MEDIA_ICON_PRESSED } else { MEDIA_ICON_AMBER };
    draw_text(cr, &volume_label, MEDIA_VOLUME_TEXT_X, MEDIA_VOLUME_TEXT_Y, MEDIA_SMALL_TEXT_PX, Align::Right, font, volume_color, 1.0);

    // Progress bar (this used to be the volume bar): fills left to right, with "elapsed /
    // length" in the middle; clicking it seeks. Loop and shuffle take the chevrons' places.
    // Rim, flat dark (stretched to reach the row's outer ends), track, flat dark, rim.
    let track_x0 = MEDIA_SEEK_RECT.0;
    let track_x1 = MEDIA_SEEK_RECT.0 + MEDIA_SEEK_RECT.2;
    let rim = 9.0;
    let (y, h) = (MEDIA_PILL_Y, MEDIA_PILL_H);
    draw_scaled_pixbuf(cr, &assets.media_bar[0], MEDIA_PILL_X0, y, rim, h);
    draw_scaled_pixbuf(cr, &assets.media_bar[1], MEDIA_PILL_X0 + rim, y, track_x0 - MEDIA_PILL_X0 - rim, h);
    draw_scaled_pixbuf(cr, &assets.media_bar[2], track_x0, y, track_x1 - track_x0, h);
    draw_scaled_pixbuf(cr, &assets.media_bar[3], track_x1, y, MEDIA_PILL_X1 - rim - track_x1, h);
    draw_scaled_pixbuf(cr, &assets.media_bar[4], MEDIA_PILL_X1 - rim, y, rim, h);
    // While the bar is dragged it shows the drag position, not the playback position.
    let progress = ui.scrub.or(player.and_then(|p| p.progress)).unwrap_or(0.0);
    let _ = cr.save();
    set_source(cr, COLOR_FONT, 150.0 / 255.0);
    cr.rectangle(MEDIA_SEEK_RECT.0, 86.0, MEDIA_SEEK_RECT.2 * progress, 10.0);
    let _ = cr.fill();
    let _ = cr.restore();
    let can_seek = player.is_some_and(|p| p.can_seek);
    draw_media_sprite(cr, &assets.media_seek_back, MEDIA_SEEK_BACK_RECT, MediaHit::SeekBack, ui, can_seek, false);
    draw_media_sprite(cr, &assets.media_seek_fwd, MEDIA_SEEK_FWD_RECT, MediaHit::SeekForward, ui, can_seek, false);
    let clock = match player {
        Some(p) if p.length_us > 0 && ui.scrub.is_some() => scrub_label(ui.scrub.unwrap_or(0.0), p.length_us),
        Some(p) if p.length_us > 0 => format!("{} / {}", media::format_clock(p.position_us), media::format_clock(p.length_us)),
        Some(p) => format!("{} / --:--", media::format_clock(p.position_us)),
        None => "--:-- / --:--".to_string(),
    };
    draw_text(cr, &clock, MEDIA_SEEK_RECT.0 + MEDIA_SEEK_RECT.2 / 2.0, 86.0, MEDIA_SMALL_TEXT_PX, Align::Center, font, COLOR_FONT, 1.0);
    let loop_mode = player.and_then(|p| p.loop_mode);
    let shuffle = player.and_then(|p| p.shuffle);
    draw_loop_button(cr, MEDIA_LOOP_RECT, loop_mode, ui.hover == Some(MediaHit::Loop), ui.pressed == Some(MediaHit::Loop));
    draw_shuffle_button(cr, MEDIA_SHUFFLE_RECT, shuffle, ui.hover == Some(MediaHit::Shuffle), ui.pressed == Some(MediaHit::Shuffle));

    // Transport row. Prev/Next are dimmed (and ignore clicks) when the player says it
    // can't skip; Play/Pause stays enabled whenever there is a player to send it to.
    let (can_prev, can_next) = player.map_or((false, false), |p| (p.can_previous, p.can_next));
    let playing = player.is_some_and(|p| p.status == media::Status::Playing);
    // A paused track keeps the Play button glowing amber, so the paused state reads at a
    // glance instead of having to be guessed from the label (which keeps its normal colour).
    let paused = player.is_some_and(|p| p.status == media::Status::Paused);
    let play_label = if playing { "Pause" } else { "Play" };
    draw_media_sprite(cr, &assets.media_prev, MEDIA_PREV_RECT, MediaHit::Prev, ui, can_prev, false);
    draw_media_sprite(cr, &assets.media_play, MEDIA_PLAY_RECT, MediaHit::Play, ui, player.is_some(), paused);
    draw_media_sprite(cr, &assets.media_next, MEDIA_NEXT_RECT, MediaHit::Next, ui, can_next, false);
    let dim = |enabled: bool| if enabled { 1.0 } else { MEDIA_DISABLED_ALPHA };
    draw_text(cr, "Prev", 80.0, MEDIA_BUTTON_LABEL_Y, MEDIA_BUTTON_TEXT_PX, Align::Right, font, COLOR_FONT, dim(can_prev));
    draw_text(cr, play_label, 120.0, MEDIA_BUTTON_LABEL_Y, MEDIA_BUTTON_TEXT_PX, Align::Center, font, COLOR_FONT, dim(player.is_some()));
    draw_text(cr, "Next", 160.0, MEDIA_BUTTON_LABEL_Y, MEDIA_BUTTON_TEXT_PX, Align::Left, font, COLOR_FONT, dim(can_next));

    // The shown player's own volume up the left edge: a faint track with an amber fill from the bottom up to the
    // volume; thicker and lighter while the pointer is over its zone or dragging it. Nothing for a player without Volume.
    if let Some(volume) = player.and_then(|p| p.volume) {
        let lit = ui.volume_drag || ui.hover == Some(MediaHit::PlayerVolume);
        let (x, w, alpha) = if lit {
            (MEDIA_VOLUME_LINE_X - 1.0, MEDIA_VOLUME_LINE_W + 1.0, 1.0)
        } else {
            (MEDIA_VOLUME_LINE_X, MEDIA_VOLUME_LINE_W, 0.9)
        };
        let bottom = MEDIA_VOLUME_SLIDER_TOP + MEDIA_VOLUME_SLIDER_H;
        let filled = MEDIA_VOLUME_SLIDER_H * volume;
        let _ = cr.save();
        set_source(cr, COLOR_FONT, 0.25);
        cr.rectangle(x, MEDIA_VOLUME_SLIDER_TOP, w, MEDIA_VOLUME_SLIDER_H);
        let _ = cr.fill();
        // the accent gradient runs over the filled part, darker at the bottom
        let fill = gtk::cairo::LinearGradient::new(0.0, bottom, 0.0, bottom - filled.max(1.0));
        for (offset, Rgb(r, g, b)) in [(0.0, MEDIA_VOLUME_FILL_BOTTOM), (1.0, MEDIA_VOLUME_FILL_TOP)] {
            fill.add_color_stop_rgba(offset, r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0, alpha);
        }
        let _ = cr.set_source(&fill);
        cr.rectangle(x, bottom - filled, w, filled);
        let _ = cr.fill();
        let _ = cr.restore();
    }

    // The bubble above the progress bar: the time at the pointer while hovering the bar, or at the drag position while
    // the button is down. Only for a track whose length is known and that can be sought.
    if let Some(p) = player.filter(|p| p.can_seek && p.length_us > 0) {
        let at = match (ui.scrub, ui.hover, ui.pointer) {
            (Some(fraction), _, _) => Some((fraction, MEDIA_SEEK_RECT.0 + fraction * MEDIA_SEEK_RECT.2)),
            (None, Some(MediaHit::Seek), Some((x, _))) => Some((seek_fraction_at(x), x)),
            _ => None,
        };
        if let Some((fraction, x)) = at {
            draw_scrub_bubble(cr, x, &scrub_label(fraction, p.length_us), font);
        }
    }
}

/// Draws frame 0 (normal), 1 (hover) or 2 (pressed) of a button's sprite sheet, or a dimmed
/// frame 0 when the button is disabled. `lit` keeps the amber hover frame on without hovering.
fn draw_media_sprite(cr: &Context, frames: &[Pixbuf; 3], rect: (f64, f64, f64, f64), hit: MediaHit, ui: MediaUi, enabled: bool, lit: bool) {
    if !enabled {
        // Dimmed normal frame; no hover/pressed look because a click does nothing.
        draw_scaled_pixbuf_alpha(cr, &frames[0], rect.0, rect.1, rect.2, rect.3, MEDIA_DISABLED_ALPHA);
        return;
    }
    let frame = if ui.pressed == Some(hit) {
        2
    } else if ui.hover == Some(hit) || lit {
        // Frame 1 is the amber one: used for hover, and held on while `lit` (a paused track).
        1
    } else {
        0
    };
    draw_scaled_pixbuf(cr, &frames[frame], rect.0, rect.1, rect.2, rect.3);
}

/// Colour and opacity of a drawn icon button: dimmed when unusable, amber when active or
/// hovered, light amber while pressed, blue otherwise.
fn media_icon_style(supported: bool, active: bool, hovered: bool, pressed: bool) -> (Rgb, f64) {
    if !supported {
        (MEDIA_ICON_BLUE, MEDIA_DISABLED_ALPHA)
    } else if pressed {
        (MEDIA_ICON_PRESSED, 1.0)
    } else if active || hovered {
        (MEDIA_ICON_AMBER, 1.0)
    } else {
        (MEDIA_ICON_BLUE, 1.0)
    }
}

/// A thin amber outline around a button that is switched on, so "on" and "hovered" differ.
fn draw_active_outline(cr: &Context, rect: (f64, f64, f64, f64)) {
    let _ = cr.save();
    set_source(cr, MEDIA_ICON_AMBER, 0.8);
    cr.set_line_width(0.8);
    cr.rectangle(rect.0 + 0.5, rect.1 + 0.5, rect.2 - 1.0, rect.3 - 1.0);
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// Draws a line through `points` (relative to the rect) ending in a small filled arrowhead.
/// `head` is the arrow tip, `dir` is +1 for pointing right and -1 for pointing left.
fn draw_arrow_line(cr: &Context, origin: (f64, f64), points: &[(f64, f64)], head: (f64, f64), dir: f64) {
    for (i, (px, py)) in points.iter().enumerate() {
        if i == 0 {
            cr.move_to(origin.0 + px, origin.1 + py);
        } else {
            cr.line_to(origin.0 + px, origin.1 + py);
        }
    }
    let _ = cr.stroke();
    cr.move_to(origin.0 + head.0, origin.1 + head.1);
    cr.line_to(origin.0 + head.0 - dir * 3.0, origin.1 + head.1 - 2.4);
    cr.line_to(origin.0 + head.0 - dir * 3.0, origin.1 + head.1 + 2.4);
    cr.close_path();
    let _ = cr.fill();
}

/// Loop button: two arrows chasing round a rectangle. `mode` None = no entry supports loop
/// (dimmed, inert). Playlist = amber; Track = amber with a "1"; Off = blue.
fn draw_loop_button(cr: &Context, rect: (f64, f64, f64, f64), mode: Option<media::Loop>, hovered: bool, pressed: bool) {
    let active = matches!(mode, Some(media::Loop::Playlist | media::Loop::Track));
    let (color, alpha) = media_icon_style(mode.is_some(), active, hovered, pressed);
    let _ = cr.save();
    set_source(cr, color, alpha);
    cr.set_line_width(1.3);
    let o = (rect.0, rect.1);
    draw_arrow_line(cr, o, &[(4.0, 6.5), (4.0, 4.5), (5.0, 3.5), (12.0, 3.5)], (15.0, 3.5), 1.0);
    draw_arrow_line(cr, o, &[(15.0, 5.5), (15.0, 7.5), (14.0, 8.5), (7.0, 8.5)], (4.0, 8.5), -1.0);
    if mode == Some(media::Loop::Track) {
        draw_text(cr, "1", rect.0 + rect.2 / 2.0, rect.1 + 3.2, 6.0, Align::Center, "Slider", color, alpha);
    }
    let _ = cr.restore();
    if active {
        draw_active_outline(cr, rect);
    }
}

/// Shuffle button: two crossing arrows. `state` None = unsupported (dimmed, inert).
fn draw_shuffle_button(cr: &Context, rect: (f64, f64, f64, f64), state: Option<bool>, hovered: bool, pressed: bool) {
    let active = state == Some(true);
    let (color, alpha) = media_icon_style(state.is_some(), active, hovered, pressed);
    let _ = cr.save();
    set_source(cr, color, alpha);
    cr.set_line_width(1.3);
    let o = (rect.0, rect.1);
    draw_arrow_line(cr, o, &[(3.0, 3.5), (6.5, 3.5), (11.0, 8.5), (13.0, 8.5)], (16.0, 8.5), 1.0);
    draw_arrow_line(cr, o, &[(3.0, 8.5), (6.5, 8.5), (11.0, 3.5), (13.0, 3.5)], (16.0, 3.5), 1.0);
    let _ = cr.restore();
    if active {
        draw_active_outline(cr, rect);
    }
}

/// A small label above the progress bar, centred on `x` (kept inside the panel), with a dark body, a thin outline and a
/// little notch pointing down at the pointer.
fn draw_scrub_bubble(cr: &Context, x: f64, label: &str, font: &str) {
    let width = measure_text_width(cr, label, font, MEDIA_SMALL_TEXT_PX) + 10.0;
    let height = 14.0;
    let left = (x - width / 2.0).clamp(2.0, MEDIA_PANEL_W as f64 - width - 2.0);
    let top = MEDIA_SEEK_RECT.1 - height - 7.0;
    let _ = cr.save();
    cr.new_path();
    cr.rectangle(left, top, width, height);
    set_source(cr, Rgb(10, 21, 36), 0.96);
    let _ = cr.fill_preserve();
    set_source(cr, MEDIA_ICON_AMBER, 0.9);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
    // the notch, pointing down at x (inside the bubble's width)
    let nx = x.clamp(left + 4.0, left + width - 4.0);
    cr.new_path();
    cr.move_to(nx - 3.0, top + height);
    cr.line_to(nx + 3.0, top + height);
    cr.line_to(nx, top + height + 4.0);
    cr.close_path();
    set_source(cr, MEDIA_ICON_AMBER, 0.9);
    let _ = cr.fill();
    let _ = cr.restore();
    draw_text(cr, label, left + width / 2.0, top + 2.5, MEDIA_SMALL_TEXT_PX, Align::Center, font, COLOR_FONT, 1.0);
}

/// A small filled triangle centred in `rect`, pointing left or right.
fn draw_selector_arrow(cr: &Context, rect: (f64, f64, f64, f64), points_left: bool, hovered: bool) {
    let (cx, cy) = (rect.0 + rect.2 / 2.0, rect.1 + rect.3 / 2.0);
    let dir = if points_left { -1.0 } else { 1.0 };
    let _ = cr.save();
    set_source(cr, COLOR_BAR, if hovered { 1.0 } else { 0.6 });
    cr.move_to(cx + dir * 4.0, cy);
    cr.line_to(cx - dir * 3.0, cy - 5.0);
    cr.line_to(cx - dir * 3.0, cy + 5.0);
    cr.close_path();
    let _ = cr.fill();
    let _ = cr.restore();
}

/// The presence dot beside the player's name: bright = the tab is awake, a hollow dim ring = asleep (discarded), and
/// an amber dot with a small circle orbiting it while the tab loads, is being woken or does not respond.
fn draw_presence(cr: &Context, (cx, cy): (f64, f64), phase: &str) {
    let _ = cr.save();
    cr.new_path(); // an arc continues from the current point: start clean so no line is drawn to it
    if media::phase_is_busy(phase) {
        set_source(cr, MEDIA_ICON_AMBER, 1.0);
        cr.arc(cx, cy, 2.5, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
        // The orbiting circle: 1.3 turns a second, with a fading tail of two more dots behind it.
        let turns = (glib::monotonic_time() as f64 / 1_000_000.0) * 1.3;
        let angle = turns * std::f64::consts::TAU;
        for k in 0..3 {
            let a = angle - k as f64 * 0.55;
            set_source(cr, MEDIA_ICON_AMBER, 1.0 - k as f64 * 0.32);
            cr.new_path();
            cr.arc(cx + 7.0 * a.cos(), cy + 7.0 * a.sin(), 1.6 - k as f64 * 0.35, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
        }
    } else if phase == "asleep" {
        set_source(cr, COLOR_BAR, 0.6);
        cr.set_line_width(1.0);
        cr.arc(cx, cy, 2.6, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();
    } else {
        set_source(cr, COLOR_FONT, 1.0);
        cr.arc(cx, cy, 2.8, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    }
    let _ = cr.restore();
}

#[derive(Clone, Copy)]
enum TabIcon {
    /// "z z": put the tab to sleep
    Sleep,
    /// a cross: remove the tab from the list
    Remove,
}

/// A small line icon centred in `rect`, dim until the pointer is over it, then amber like the other clickable cues.
fn draw_tab_button(cr: &Context, rect: (f64, f64, f64, f64), icon: TabIcon, hovered: bool) {
    let (cx, cy) = (rect.0 + rect.2 / 2.0, rect.1 + rect.3 / 2.0);
    let _ = cr.save();
    if hovered {
        set_source(cr, MEDIA_ICON_AMBER, 1.0);
    } else {
        set_source(cr, COLOR_BAR, 0.6);
    }
    cr.set_line_width(1.2);
    match icon {
        TabIcon::Sleep => {
            // a big z and a small z above it to the right
            cr.move_to(cx - 5.0, cy - 1.0);
            cr.line_to(cx + 1.0, cy - 1.0);
            cr.line_to(cx - 5.0, cy + 5.0);
            cr.line_to(cx + 1.0, cy + 5.0);
            cr.move_to(cx + 2.0, cy - 6.0);
            cr.line_to(cx + 6.0, cy - 6.0);
            cr.line_to(cx + 2.0, cy - 2.0);
            cr.line_to(cx + 6.0, cy - 2.0);
        }
        TabIcon::Remove => {
            cr.move_to(cx - 4.0, cy - 4.0);
            cr.line_to(cx + 4.0, cy + 4.0);
            cr.move_to(cx + 4.0, cy - 4.0);
            cr.line_to(cx - 4.0, cy + 4.0);
        }
    }
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// A flat ring between two radii. The inner circle is wound the opposite way so the
/// non-zero fill rule leaves it empty.
fn draw_ring(cr: &Context, cx: f64, cy: f64, inner: f64, outer: f64, alpha: f64) {
    let _ = cr.save();
    set_source(cr, COLOR_BAR, alpha);
    cr.new_path();
    cr.arc(cx, cy, outer, 0.0, std::f64::consts::TAU);
    cr.new_sub_path();
    // arc_negative sweeps from angle1 DOWN to angle2; (0, TAU) would normalise to an
    // empty arc, so the angles are given the other way round.
    cr.arc_negative(cx, cy, inner, std::f64::consts::TAU, 0.0);
    let _ = cr.fill();
    let _ = cr.restore();
}

/// Spike only (scratch/plasmoid-spike, 2026-11-30): the clock bar drawn by the HUD's own code into `cr`, for a Qt item that
/// may run inside plasmashell. Loads the assets once per thread. Not used by the HUD; remove with the spike.
#[doc(hidden)]
pub fn spike_draw_clock_bar(cr: &Context, width: i32) {
    thread_local! {
        static STATE: (Assets, Stats) = (Assets::load(), Stats::new());
    }
    STATE.with(|(assets, stats)| draw_clock_bar(cr, width.max(1), BAR_HEIGHT, assets, stats));
}

fn draw_clock_bar(cr: &Context, width: i32, height: i32, assets: &Assets, _stats: &Stats) {
    if assets.style() == HudStyle::Me1 {
        return style_me1::draw_clock_bar(cr, width, height, assets, _stats);
    }
    draw_scaled_pixbuf(cr, assets.clock_bg(), 0.0, 0.0, width as f64, height as f64);

    let now = Local::now();
    let day = now.format("%A").to_string();
    let month = match now.month() {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        _ => "Dec",
    };
    let date = format!("{:02}", now.day());
    let year = now.year().to_string();

    let hour_12 = {
        let h = now.hour12().1;
        format!("{:02}", h)
    };
    let minute = format!("{:02}", now.minute());
    let second = format!("{:02}", now.second());
    let am_pm = if now.hour12().0 { "PM" } else { "AM" };
    // With clock_seconds off the colon stays put (a blink every second would need a redraw every second).
    let show_seconds = assets.clock_seconds();
    let colon = if !show_seconds || now.second() % 2 == 0 { ":" } else { "" };

    let w = width as f64;
    let font = "Slider";
    let font_size = 29.0;

    // y_top is the top of each string's own measured ink (draw_text computes
    // draw_y = y_top - text_extents(text).y_bearing(), so this is exact per string,
    // not a generic font-wide ascent/descent guess). A prior pass here pushed the
    // text down flush against this bar's own outer bottom edge (y=90), reading that
    // as what "flush against the bar" meant — that overshot: the intent was flush
    // against a line ~40 logical px above the screen's bottom border (where a visible
    // 40px KDE panel's top edge cuts into this bar, since the bar ignores panel zones
    // — see EXCLUSIVE_ZONE), not flush against the widget's own outer edge.
    // main_y_top=17 puts "Sunday"/the date
    // group — this row's tallest string, 25px of ink measured directly — at 17..42,
    // a 48px gap above the bar's bottom edge at 90: comfortably past the 40px floor,
    // with only a few px to spare above it rather than the ~5px an outer-edge-flush
    // placement would leave.
    draw_text(cr, &day, w / 2.0 - w / 4.5, 17.0, font_size, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, month, w / 2.03, 17.0, font_size, Align::Center, font, COLOR_FONT, 1.0);
    draw_text(cr, &date, w / 2.03 - 40.0, 17.0, font_size, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, &year, w / 2.03 + 40.0, 17.0, font_size, Align::Left, font, COLOR_FONT, 1.0);

    let time_x = w / 2.0 + w / 6.82;
    draw_text(cr, &hour_12, time_x, 17.0, font_size, Align::Right, font, COLOR_FONT, 1.0);
    // The colon glyph is tiny compared to a digit (11px of ink vs. 20px, measured
    // directly) and sits differently within its own box, so it needs its own y_top —
    // reusing the digits' offset with a same flat delta (as the previous version did)
    // left it rendering a full line higher than the digits it's supposed to sit between.
    // 21.5 centers the colon's own ink on the same line the digits' ink centers on:
    // (20 - 11) / 2 = 4.5 added to the main row's y_top.
    draw_text(cr, colon, time_x + 2.0, 21.5, font_size, Align::Center, font, COLOR_FONT, 1.0);
    draw_text(cr, &minute, time_x + 5.0, 17.0, font_size, Align::Left, font, COLOR_FONT, 1.0);
    // seconds/AM-PM: two 9px-tall lines stacked within the same 17..42 span as the
    // main row rather than just offset from it — 19/31 splits that 25px span as 2px
    // above, 9px seconds, 3px gap, 9px PM, 2px below, so neither line runs past the
    // main row's own floor. Nudged 12 units left of the previous +97 (still short
    // enough to clear the bar's slanted right edge with room to spare at this
    // height, per a direct scan of the background art's own alpha boundary) so it
    // reads a bit more tucked in rather than crowding that corner.
    // Without seconds, AM/PM alone moves to the middle of that same 17..42 span (9 px of ink: (25 - 9) / 2 = 8 below
    // its top), so the slot reads as one centred label rather than a stack with its top line missing.
    if show_seconds {
        draw_text(cr, &second, time_x + 85.0, 19.0, font_size / 2.1, Align::Center, font, COLOR_FONT, 1.0);
        draw_text(cr, am_pm, time_x + 85.0, 31.0, font_size / 2.1, Align::Center, font, COLOR_FONT, 1.0);
    } else {
        draw_text(cr, am_pm, time_x + 85.0, 25.0, font_size / 2.1, Align::Center, font, COLOR_FONT, 1.0);
    }
}

/// Where the CPU vendor logo sits in the CPU panel (both styles); clicking it switches the style.
pub(crate) const CPU_LOGO_RECT: (f64, f64, f64, f64) = (19.0, 66.0, 32.0, 32.0);

fn draw_cpu_panel(cr: &Context, assets: &Assets, stats: &Stats) {
    if assets.style() == HudStyle::Me1 {
        return style_me1::draw_cpu_panel(cr, assets, stats);
    }
    draw_scaled_pixbuf(cr, assets.cpu_bg(), 0.0, 0.0, CPU_PANEL_W as f64, CPU_PANEL_H as f64);

    let logo = match stats.cpu_vendor {
        CpuVendor::Intel => &assets.intel_logo,
        CpuVendor::Amd | CpuVendor::Unknown => &assets.amd_logo,
    };
    draw_scaled_pixbuf(cr, logo, CPU_LOGO_RECT.0, CPU_LOGO_RECT.1, CPU_LOGO_RECT.2, CPU_LOGO_RECT.3);

    // Sizes/positions below are bigger and more spread out than a first pass would
    // pick, on purpose — matched against a screenshot of the original Windows skin
    // actually running, whose text fills its panel much more than small,
    // tightly-packed defaults do. Row spacing (40px) and the value/bar offset from
    // its label (+18) grew together so the bars stay aligned with their values.
    let font = "Slider";
    draw_text(cr, "APU:", 20.0, 32.0, 16.0, Align::Left, font, COLOR_FONT, 1.0);
    // Total RAM and Power Drain took the top two slots (y=26 was "CPU Speed:"); the slot that
    // freed up under them (y=52) holds the CPU/GPU frequency line, drawn further down.
    // (The "Total RAM:" label itself is drawn below, once the value's width is known.)
    // Power Drain sits right under Total RAM — the slot "Total Swap" used to occupy
    // before the CPU/GPU-bars pass moved it to the panel's bottom; moved back up here
    // per request, same column layout (x=150/198, size 10) as its two neighbors.
    draw_text(cr, "Power Drain:", 150.0, 39.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);

    // "0.5GB+30.5GB": the GPU's VRAM allocation plus the system RAM that remains (MemTotal), each in
    // GiB with a whole number's ".0" dropped. Without a readable VRAM total it is the old plain figure.
    let total_ram = if stats.vram_total > 0 {
        format!("{}GB+{}GB", gib_label(stats.vram_total), gib_label(stats.mem_total))
    } else {
        format_bytes(stats.mem_total)
    };
    draw_text(cr, &total_ram, 198.0, 26.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);
    // The label sits right before the value, placed by the value's measured width, so it slides left
    // when the figure grows (another digit, a larger VRAM) instead of being overdrawn by it.
    let total_ram_x = 198.0 - measure_text_width(cr, &total_ram, font, 10.0) - 4.0;
    draw_text(cr, "Total RAM:", total_ram_x, 26.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);
    let power_label = match stats.power_watts {
        Some(w) => format!("{w:.1} W"),
        None => "N/A".to_string(),
    };
    draw_text(cr, &power_label, 198.0, 39.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);

    // The frequency line: starts at the left margin (x=22, like the panel's other labels) instead
    // of the right-aligned x=150 label column, with the CPU clock (green) and the GPU clock
    // (orange, only when the driver exposes it) right after its colon, placed by measured width.
    let freq_label = "CPU/GPU Frequency:";
    draw_text(cr, freq_label, 22.0, 52.0, 10.0, Align::Left, font, COLOR_FONT, 1.0);
    // The two values are size 8, not 10: at 10 the pair ran past the panel's inner frame (x~207).
    // Their y is 1.5 lower so their baseline matches the size-10 label's.
    let mut freq_x = 22.0 + measure_text_width(cr, freq_label, font, 10.0) + 4.0;
    let cpu_clock = format!("{:.2}GHz", stats.cpu_ghz);
    draw_text(cr, &cpu_clock, freq_x, 53.5, 8.0, Align::Left, font, COLOR_BAR, 1.0);
    freq_x += measure_text_width(cr, &cpu_clock, font, 8.0) + 3.0;
    if let Some(ghz) = stats.gpu_ghz {
        draw_text(cr, &format!("{:.2}GHz", ghz), freq_x, 53.5, 8.0, Align::Left, font, COLOR_DOWNLOAD, 1.0);
    }

    draw_core_cluster(cr, assets, stats);

    // Row Y positions here are bounded by the background art's actual border stroke,
    // not just the panel's declared 230px canvas height — measured directly (RGB, not
    // alpha: the whole canvas is opaque) by scanning cpu-background.png for where its
    // color jumps from a dark, muted interior to the brighter, more saturated blue of
    // the frame itself. That transition sits at y≈210 at the bottom (≈204 on the
    // storage panel, the tighter of the two — both panels share these Y values so
    // they read as one family). The previous pass enlarged these rows enough to run
    // the last bar to y=224, well past that line, into the border itself.
    //
    // Labels now describe each row's actual dual/segmented content, on their own
    // full-width line same as the original single-metric labels — putting a value
    // readout on this same line (an earlier version of this change tried that)
    // collided with the label text itself: "CPU/GPU Temperature (°C)" alone is
    // 143px wide at size 11, already reaching past x=165. Colored value readouts
    // stay where the original single-value readout used to sit instead — the narrow
    // gap between the label column and the bar's own left edge (x=72) — but stacked
    // vertically, one per bar half, rather than a single centered line: top value
    // (green, or this row's first segment color) aligned with the bar's top half,
    // bottom value (orange, or second segment color) aligned with its bottom half.
    // That mirrors the bar's own split instead of competing with the label for
    // horizontal room, and a 4-5 char number (worst case "100.0", 29px at size 11)
    // fits the ~46px gap easily even before shrinking to size 8 for two stacked lines.
    draw_text(cr, "CPU/GPU Usage (%)", 22.0, 106.0, 11.0, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, &format!("{:.1}", stats.cpu_percent), 68.0, 122.0, 8.0, Align::Right, font, COLOR_BAR, 1.0);
    draw_text(cr, &format!("{:.1}", stats.gpu_percent.unwrap_or(0.0)), 68.0, 131.0, 8.0, Align::Right, font, COLOR_DOWNLOAD, 1.0);
    // Row 1 (was CPU Temperature's bar): CPU usage on top (green), GPU usage on
    // bottom (orange) — "offset the first bar to become the 2nd bar" instruction:
    // this new dual usage bar takes over the row the temperature bar used to occupy.
    draw_dual_bar(
        cr, 72.0, 120.0, 125.0, 17.0,
        (stats.cpu_percent / 100.0).clamp(0.0, 1.0), COLOR_BAR,
        (stats.gpu_percent.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0), COLOR_DOWNLOAD,
    );

    draw_text(cr, "CPU/GPU Temperature (\u{b0}C)", 22.0, 138.0, 11.0, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, &format!("{:.1}", stats.cpu_temp_c.unwrap_or(0.0)), 68.0, 154.0, 8.0, Align::Right, font, COLOR_BAR, 1.0);
    draw_text(cr, &format!("{:.1}", stats.gpu_temp_c.unwrap_or(0.0)), 68.0, 163.0, 8.0, Align::Right, font, COLOR_DOWNLOAD, 1.0);
    // Row 2 (was Physical Memory's bar): the temperature bar, offset down from row 1
    // — CPU temp on top (green), GPU temp on bottom (orange), on a 30..100 C scale (`temp_bar_fill`).
    draw_dual_bar(
        cr, 72.0, 152.0, 125.0, 17.0,
        temp_bar_fill(stats.cpu_temp_c), COLOR_BAR,
        temp_bar_fill(stats.gpu_temp_c), COLOR_DOWNLOAD,
    );

    // Row 3: Physical Memory's and Virtual Memory's old bars merged into one —
    // horizontal chunks of VRAM used | RAM used | (RAM free, left as unpainted dark
    // track — the same "unfilled = COLOR_DARK background" convention draw_bar already
    // uses for the portion past its value, so "unused" doesn't need a 3rd explicit
    // color). Chunk widths are proportional to actual bytes, not three equal thirds:
    // vram_used and mem_used/mem_total are different scales, so they're normalized
    // against one shared total (vram_used + mem_total, since mem_total already
    // accounts for both mem_used and its own free remainder) rather than compared
    // independently. The two readouts reuse this row's own segment colors (cyan for
    // VRAM, green for RAM used) rather than the green/orange CPU/GPU pairing rows 1-2
    // use, since this row isn't a CPU-vs-GPU split — it's GiB, not GHz-scaled bytes
    // (format_bytes's own "GB" suffix is skipped here since the label already states
    // the unit and format_bytes doesn't match GiB's exact 1024^3 wording anyway).
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let memory_label = "Memory Usage (GiB)";
    draw_text(cr, memory_label, 22.0, 170.0, 11.0, Align::Left, font, COLOR_FONT, 1.0);
    // ":6.2/31" straight after the label, placed by its measured width: everything in use (VRAM +
    // RAM; GTT is already inside RAM) over everything there is (VRAM + RAM, the same sum as the
    // "Total RAM" line up top).
    let memory_used = stats.vram_used + stats.mem_used;
    let memory_total = stats.vram_total + stats.mem_total;
    draw_text(
        cr, &format!(":{}/{}", gib_label(memory_used), gib_label(memory_total)),
        22.0 + measure_text_width(cr, memory_label, font, 11.0) + 1.0, 171.0, 9.0,
        Align::Left, font, COLOR_FONT, 1.0,
    );
    // The cyan counter is VRAM plus GTT (the GPU's system-RAM overflow) when the driver exposes it.
    let gpu_mem_used = stats.vram_used + stats.gtt_used.unwrap_or(0);
    draw_text(cr, &format!("{:.1}", gpu_mem_used as f64 / GIB), 68.0, 186.0, 8.0, Align::Right, font, COLOR_ROUND, 1.0);
    // The green counter is the RAM used by everything but the GPU: GTT lives inside mem_used,
    // and is already counted in the cyan number, so it is taken out here to avoid counting it twice.
    let cpu_ram_used = stats.mem_used.saturating_sub(stats.gtt_used.unwrap_or(0));
    draw_text(cr, &format!("{:.1}", cpu_ram_used as f64 / GIB), 68.0, 195.0, 8.0, Align::Right, font, COLOR_BAR, 1.0);
    let combined_total = (stats.vram_used + stats.mem_total).max(1) as f64;
    let vram_frac = stats.vram_used as f64 / combined_total;
    let ram_used_frac = stats.mem_used as f64 / combined_total;
    draw_segmented_bar(
        cr, 72.0, 184.0, 125.0, 17.0,
        &[(vram_frac, COLOR_ROUND), (ram_used_frac, COLOR_BAR)],
    );

    // The bar's geometry below (x 72, y 184, 125 x 17, 2 px frame) is repeated from the
    // draw_segmented_bar call above, since that function keeps it private.
    // GTT, when exposed: the top half of the track, in the VRAM colour, starting where the VRAM
    // chunk ends so the two read as one connected bar. It sits inside the green RAM-used chunk
    // (GTT pages are system RAM), so its width is capped at that chunk's.
    if let Some(gtt) = stats.gtt_used {
        let gtt_frac = (gtt as f64 / combined_total).min(ram_used_frac);
        let _ = cr.save();
        set_source(cr, COLOR_ROUND, 1.0);
        cr.rectangle(72.0 + 2.0 + (125.0 - 4.0) * vram_frac, 184.0 + 2.0, (125.0 - 4.0) * gtt_frac, (17.0 - 4.0) / 2.0);
        let _ = cr.fill();
        let _ = cr.restore();
    }

    // Free RAM, drawn on top of the row above (nothing there is changed): an unlabelled
    // counter left of the VRAM/RAM-used readouts, vertically between their two lines
    // (y 186 and 195), and a white underline along the bottom of the bar's free (unpainted)
    // part, starting where the used chunks end.
    let free_white = Rgb(255, 255, 255);
    draw_text(
        cr, &format!("{:.1}", stats.mem_total.saturating_sub(stats.mem_used) as f64 / GIB),
        46.0, 190.5, 8.0, Align::Right, font, free_white, 1.0,
    );
    let free_start_x = 72.0 + 2.0 + (125.0 - 4.0) * (vram_frac + ram_used_frac).clamp(0.0, 1.0);
    let free_end_x = 72.0 + 125.0 - 2.0;
    let _ = cr.save();
    set_source(cr, free_white, 1.0);
    cr.rectangle(free_start_x, 184.0 + 17.0 - 2.0 - 2.0, free_end_x - free_start_x, 2.0);
    let _ = cr.fill();
    let _ = cr.restore();
}

/// Which drive-selector button (if any) contains the point (x, y) in panel-local
/// coordinates. Shared by draw_storage_panel (to know what to highlight) and the
/// click handler in create_storage_window (to know what got clicked) so hit-testing
/// can never disagree with what's actually drawn.
fn drive_button_at(x: f64, y: f64) -> Option<usize> {
    if !(DRIVE_BUTTON_Y..DRIVE_BUTTON_Y + DRIVE_BUTTON_SIZE).contains(&y) {
        return None;
    }
    DRIVE_BUTTON_X
        .iter()
        .position(|&bx| (bx..bx + DRIVE_BUTTON_SIZE).contains(&x))
}

/// Whether (x, y) falls on the drive-logo icon — clicking it cycles the currently
/// selected drive's logo, matching the original skin's ButtonLogo#Set.
fn logo_icon_hit(x: f64, y: f64) -> bool {
    (LOGO_ICON_X..LOGO_ICON_X + LOGO_ICON_SIZE).contains(&x)
        && (LOGO_ICON_Y..LOGO_ICON_Y + LOGO_ICON_SIZE).contains(&y)
}

/// Shows stats.drives[stats.selected_drive] (clamped), which the click handler in
/// create_storage_window changes via one of the drive-selector buttons drawn here —
/// matching the original skin's Drive1/2/3 buttons, minus the drive-brand logo
/// cycling next to them (that stays a fixed decorative icon).
fn draw_storage_panel(cr: &Context, assets: &Assets, stats: &Stats) {
    if assets.style() == HudStyle::Me1 {
        return style_me1::draw_storage_panel(cr, assets, stats);
    }
    draw_scaled_pixbuf(cr, assets.storage_bg(), 0.0, 0.0, CPU_PANEL_W as f64, CPU_PANEL_H as f64);

    let font = "Slider";

    let Some(drive) = stats.drives.first() else {
        draw_text(cr, "Storage:", 35.0, 32.0, 16.0, Align::Left, font, COLOR_FONT, 1.0);
        draw_text(cr, "No drives found", 35.0, 70.0, 10.0, Align::Left, font, COLOR_FONT, 1.0);
        return;
    };
    // Clamp rather than trust the stored index as-is: the drive list can shrink
    // (a USB drive unplugged, say) out from under a selection made while it was longer.
    let selected = stats.selected_drive.min(stats.drives.len() - 1);
    let drive = stats.drives.get(selected).unwrap_or(drive);

    // The original's title doubles as the display for whichever drive is currently
    // selected, so there's no separate label for it elsewhere — kept that part, but
    // dropped its "Drive " prefix: that reads naturally in front of a single letter
    // ("Drive C:") but not in front of a real name a file manager would show ("Drive
    // PortableSSD:" is redundant in a way "PortableSSD:" alone isn't), and every
    // character of prefix is one a real filesystem label doesn't get to use before
    // needing to truncate.
    //
    // Sizes/positions below (here and through the rest of the panel) are bigger and
    // more spread out than a first pass would pick, matched against a screenshot of
    // the original Windows skin actually running — mirrors the same treatment
    // draw_cpu_panel got, so the two panels keep reading as one consistent family.
    // 88px, not the naive "gap to the Total/Used/Free block" (30px more): "Total:"
    // right-aligns to 165 and is 42px wide at its own size, so its real left edge is
    // 123 — measured directly, not guessed, after the previous max_width (110) let
    // "PortableSSD:" (102px at this size) visually run into it.
    let title_label = fit_label(cr, "", &drive.label, ":", font, 16.0, 88.0);
    draw_text(cr, &format!("{title_label}:"), 35.0, 32.0, 16.0, Align::Left, font, COLOR_FONT, 1.0);

    draw_text(cr, "Total:", 165.0, 26.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, "Used:", 165.0, 39.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, "Free:", 165.0, 52.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);

    draw_text(cr, &format_bytes(drive.total), 213.0, 26.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, &format_bytes(drive.used), 213.0, 39.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, &format_bytes(drive.free), 213.0, 52.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);

    // Each drive remembers its own logo choice (stats.logo_presets, keyed by label)
    // — clicking the icon (logo_icon_hit) cycles *this* drive's choice only, matching
    // the original skin's per-drive HDD#LogoNumber.
    let logo_idx = stats.logo_presets.get(&drive.label).copied().unwrap_or(0).min(3);
    draw_scaled_pixbuf(cr, &assets.storage_logo_icons[logo_idx], LOGO_ICON_X, LOGO_ICON_Y, LOGO_ICON_SIZE, LOGO_ICON_SIZE);
    for (i, &x) in DRIVE_BUTTON_X.iter().enumerate() {
        if i >= stats.drives.len() {
            continue;
        }
        // Selected: full brightness. Unselected: dimmed, but still clearly present
        // and clickable — same asset either way, just opacity, so there's no risk of
        // two visually-different icon shapes disagreeing with each other.
        let alpha = if i == selected { 1.0 } else { 0.45 };
        draw_scaled_pixbuf_alpha(cr, &assets.storage_drive_button, x, DRIVE_BUTTON_Y, DRIVE_BUTTON_SIZE, DRIVE_BUTTON_SIZE, alpha);
    }

    // Row Y positions match draw_cpu_panel's exactly — see the comment there. Storage's
    // background art has a very slightly tighter bottom border (≈204 vs CPU's ≈210),
    // so these values are the ones both panels are built around.
    // The first row is the temperature; a drive without one (an SD card) shows its health instead.
    let (row_label, row_value, row_fill) = match (drive.temp_c, drive.health) {
        (Some(c), _) => ("Temperature".to_string(), format!("{c:.0} C"), (c / 100.0).clamp(0.0, 1.0)),
        (None, Some(health)) => health_row(&health, drive.total),
        (None, None) => ("Temperature".to_string(), "N/A".to_string(), 0.0),
    };
    draw_text(cr, &row_label, 37.0, 106.0, 11.0, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, &row_value, 83.0, 120.0, 13.0, Align::Right, font, COLOR_BAR, 1.0);
    draw_bar(cr, 87.0, 120.0, 125.0, 17.0, row_fill);

    draw_text(cr, "Capacity Used", 37.0, 138.0, 11.0, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, &format!("{:.0}%", drive.used_percent), 83.0, 152.0, 13.0, Align::Right, font, COLOR_BAR, 1.0);
    draw_bar(cr, 87.0, 152.0, 125.0, 17.0, (drive.used_percent / 100.0).clamp(0.0, 1.0));

    draw_text(cr, "Access Rate", 37.0, 170.0, 11.0, Align::Left, font, COLOR_FONT, 1.0);
    // A "R ... W ..." breakdown doesn't fit this column (it's sized for one short
    // number like "88%" or "52 C", not two) — combined throughput instead, matching
    // what the bar below it actually measures.
    let combined_bps = drive.read_bps + drive.write_bps;
    draw_text(cr, &format_rate(combined_bps), 83.0, 184.0, 13.0, Align::Right, font, COLOR_BAR, 1.0);
    // 200 MB/s as the bar's "full" reference — comfortably above typical sustained
    // throughput for the drives this is likely to run against, so the bar mostly
    // reads as burst activity rather than sitting pinned at max.
    draw_bar(cr, 87.0, 184.0, 125.0, 17.0, (combined_bps / (200.0 * 1024.0 * 1024.0)).clamp(0.0, 1.0));
}

/// Positions here come straight from the original's own NetWork.ini: unlike the
/// other panels, this background art's native 300x130 size is used as-is, so the
/// ini's coordinates already describe exactly this canvas — no rescaling to
/// reconcile.
fn draw_network_panel(cr: &Context, assets: &Assets, stats: &Stats) {
    if assets.style() == HudStyle::Me1 {
        return style_me1::draw_network_panel(cr, assets, stats);
    }
    draw_scaled_pixbuf(cr, assets.network_bg(), 0.0, 0.0, NET_PANEL_W as f64, NET_PANEL_H as f64);
    draw_scaled_pixbuf(cr, &assets.network_grid, NET_GRAPH_X, NET_GRAPH_Y, NET_GRAPH_W, NET_GRAPH_H);

    let font = "Slider";

    // Upload row, above the graph: swatch, then label, then value — matching the
    // original's left-to-right order for this row specifically (Download's row
    // below reverses it, matching the original there too).
    //
    // X/Y here are the original NetWork.ini's own values (icon X=100 Y=30, label
    // X=140, value X=280), not a re-derived layout: this background art has a real
    // transparent gap from y=8 to y=20 (confirmed by scanning alpha directly — not a
    // border-brightness illusion like the CPU/storage panels' case, an actual hole),
    // and the first attempt at this row (x=15, y=16) sat right inside it, so whatever
    // was behind the widget showed through with no panel backing at all. The
    // original's own Y=30 already clears that gap with margin (measured: alpha is
    // reliably opaque again from y≈24) — worth trusting over a guessed position.
    draw_swatch(cr, 100.0, 30.0, 18.0, 12.0, COLOR_ROUND);
    draw_text(cr, "Upload:", 125.0, 28.0, 12.0, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, &format_rate(stats.upload_bps), 285.0, 28.0, 12.0, Align::Right, font, COLOR_FONT, 1.0);

    // Upload's line is drawn flipped (baseline at the top of the rect, dipping down
    // as traffic increases) and download's normally (baseline at the bottom, rising
    // up) — both in the same rect, exactly reproducing the original's overlapping
    // two-sided waveform from two independent Line meters sharing one area.
    draw_network_graph(cr, &stats.upload_history, COLOR_ROUND, true);
    draw_network_graph(cr, &stats.download_history, COLOR_DOWNLOAD, false);

    // Download row, below the graph: label, value, then swatch.
    draw_text(cr, "Download:", 15.0, 106.0, 12.0, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, &format_rate(stats.download_bps), 195.0, 106.0, 12.0, Align::Right, font, COLOR_FONT, 1.0);
    draw_swatch(cr, 205.0, 108.0, 18.0, 12.0, COLOR_DOWNLOAD);
}

fn draw_swatch(cr: &Context, x: f64, y: f64, w: f64, h: f64, color: Rgb) {
    let _ = cr.save();
    set_source(cr, color, 1.0);
    cr.rectangle(x, y, w, h);
    let _ = cr.fill();
    let _ = cr.restore();
}

fn draw_network_graph(cr: &Context, history: &VecDeque<f64>, color: Rgb, flip_from_top: bool) {
    if history.len() < 2 {
        return;
    }
    // Auto-scale to the current window's own peak, matching the original's
    // Autoscale=1 — floored so near-idle traffic doesn't get blown up into looking
    // like wild noise filling the whole graph height.
    let max = history.iter().cloned().fold(0.0_f64, f64::max).max(4096.0);

    let _ = cr.save();
    set_source(cr, color, 0.9);
    cr.set_line_width(1.5);

    // New samples enter at the right; until history fills NET_HISTORY_LEN, the
    // unused left portion is simply left blank rather than stretching the sparse
    // early samples across the full width.
    let step = NET_GRAPH_W / (NET_HISTORY_LEN.max(2) - 1) as f64;
    let start_index = NET_HISTORY_LEN - history.len();
    for (i, &value) in history.iter().enumerate() {
        let fraction = (value / max).clamp(0.0, 1.0);
        let x = NET_GRAPH_X + (start_index + i) as f64 * step;
        let y = if flip_from_top {
            NET_GRAPH_Y + fraction * NET_GRAPH_H
        } else {
            NET_GRAPH_Y + NET_GRAPH_H - fraction * NET_GRAPH_H
        };
        if i == 0 {
            cr.move_to(x, y);
        } else {
            cr.line_to(x, y);
        }
    }
    let _ = cr.stroke();
    let _ = cr.restore();
}

fn draw_core_cluster(cr: &Context, assets: &Assets, stats: &Stats) {
    let y = 66.0;
    for i in 0..4 {
        let x = 55.0 + i as f64 * 37.0;
        let active = i < stats.cpu_count.max(1).min(4);
        let img = if active { &assets.core } else { &assets.empty_core };
        draw_scaled_pixbuf(cr, img, x, y, 32.0, 31.0);
    }

    for i in 0..4 {
        if i >= stats.cpu_count.max(1).min(4) {
            continue;
        }
        let center_x = 70.0 + i as f64 * 37.0;
        let pct = stats.core_percent.get(i).copied().unwrap_or(stats.cpu_percent) / 100.0;
        draw_round_meter(cr, center_x, y + 15.0, pct.clamp(0.0, 1.0));
    }
}

fn draw_round_meter(cr: &Context, cx: f64, cy: f64, value: f64) {
    let _ = cr.save();
    set_source(cr, COLOR_ROUND, 0.95);
    cr.set_line_width(5.0);
    cr.set_line_cap(gtk::cairo::LineCap::Butt);
    let start = -std::f64::consts::FRAC_PI_2;
    let end = start + std::f64::consts::TAU * value;
    // Without this, cairo connects the arc's start to whatever the current point
    // happens to be left over from the last path/text op (save/restore doesn't
    // preserve the current point), producing a stray diagonal line across the widget.
    cr.new_sub_path();
    cr.arc(cx, cy, 8.5, start, end);
    let _ = cr.stroke();
    let _ = cr.restore();
}

fn draw_bar(cr: &Context, x: f64, y: f64, w: f64, h: f64, value: f64) {
    let _ = cr.save();

    set_source(cr, COLOR_FONT, 0.35);
    cr.rectangle(x, y, w, h);
    let _ = cr.fill();

    set_source(cr, COLOR_DARK, 1.0);
    cr.rectangle(x + 2.0, y + 2.0, w - 4.0, h - 4.0);
    let _ = cr.fill();

    set_source(cr, COLOR_BAR, 1.0);
    cr.rectangle(x + 2.0, y + 2.0, (w - 4.0) * value, h - 4.0);
    let _ = cr.fill();

    let _ = cr.restore();
}

/// Same outer frame/track as draw_bar, but the inner area is split into two stacked
/// horizontal halves — each its own independent 0.0..1.0 fill and color, rather than
/// one shared value. Used to show a CPU stat and its GPU counterpart (usage, temp) in
/// the same footprint a single-metric bar used to occupy, instead of giving the GPU
/// side of the panel its own separate row.
fn draw_dual_bar(
    cr: &Context,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    top_value: f64,
    top_color: Rgb,
    bottom_value: f64,
    bottom_color: Rgb,
) {
    let _ = cr.save();

    set_source(cr, COLOR_FONT, 0.35);
    cr.rectangle(x, y, w, h);
    let _ = cr.fill();

    set_source(cr, COLOR_DARK, 1.0);
    cr.rectangle(x + 2.0, y + 2.0, w - 4.0, h - 4.0);
    let _ = cr.fill();

    let inner_w = w - 4.0;
    let inner_h = h - 4.0;
    let half_h = inner_h / 2.0;

    set_source(cr, top_color, 1.0);
    cr.rectangle(x + 2.0, y + 2.0, inner_w * top_value.clamp(0.0, 1.0), half_h);
    let _ = cr.fill();

    set_source(cr, bottom_color, 1.0);
    cr.rectangle(x + 2.0, y + 2.0 + half_h, inner_w * bottom_value.clamp(0.0, 1.0), inner_h - half_h);
    let _ = cr.fill();

    let _ = cr.restore();
}

/// Same outer frame/track as draw_bar, but instead of one value filling from the
/// left, the inner area is divided into contiguous side-by-side chunks — each
/// `(fraction_of_width, color)` pair in `segments`, drawn left to right. Used for the
/// merged memory bar (VRAM used | RAM used | RAM free), which isn't "how full is this
/// one thing" but "how is this budget split three ways" — fractions are expected to
/// sum to <= 1.0 (the caller normalizes against a combined total), any remainder is
/// just unpainted track.
fn draw_segmented_bar(cr: &Context, x: f64, y: f64, w: f64, h: f64, segments: &[(f64, Rgb)]) {
    let _ = cr.save();

    set_source(cr, COLOR_FONT, 0.35);
    cr.rectangle(x, y, w, h);
    let _ = cr.fill();

    set_source(cr, COLOR_DARK, 1.0);
    cr.rectangle(x + 2.0, y + 2.0, w - 4.0, h - 4.0);
    let _ = cr.fill();

    let inner_w = w - 4.0;
    let inner_h = h - 4.0;
    let mut cursor_x = x + 2.0;
    for &(fraction, color) in segments {
        let seg_w = inner_w * fraction.clamp(0.0, 1.0);
        set_source(cr, color, 1.0);
        cr.rectangle(cursor_x, y + 2.0, seg_w, inner_h);
        let _ = cr.fill();
        cursor_x += seg_w;
    }

    let _ = cr.restore();
}


/// Where the CPU/GPU temperature bars start and end. A chip is never near 0 C, so a 0..100 scale left the bottom
/// third of the bar always filled; starting at 30 C (about idle) spends the whole bar on the range that moves.
const TEMP_BAR_MIN_C: f64 = 30.0;
const TEMP_BAR_MAX_C: f64 = 100.0;

/// The fill (0..=1) of a CPU/GPU temperature bar: empty at `TEMP_BAR_MIN_C` and below (or with no reading), full at
/// `TEMP_BAR_MAX_C` and above.
fn temp_bar_fill(celsius: Option<f64>) -> f64 {
    celsius.map_or(0.0, |c| ((c - TEMP_BAR_MIN_C) / (TEMP_BAR_MAX_C - TEMP_BAR_MIN_C)).clamp(0.0, 1.0))
}

/// Bytes in GiB with one decimal and a whole number's ".0" dropped: 31.0 -> "31", 30.5 -> "30.5".
fn gib_label(bytes: u64) -> String {
    let s = format!("{:.1}", bytes as f64 / (1024.0 * 1024.0 * 1024.0));
    s.strip_suffix(".0").map_or(s.clone(), str::to_string)
}

fn format_bytes(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;

    if bytes as f64 >= GIB {
        format!("{:.1}GB", bytes as f64 / GIB)
    } else if bytes as f64 >= MIB {
        format!("{:.0}MB", bytes as f64 / MIB)
    } else {
        format!("{}B", bytes)
    }
}

#[cfg(test)]
mod preview {
    use super::*;

    /// Renders the media widget off-screen to scratch/media-preview-N.png (one per player) using the REAL
    /// MPRIS players and volume of the running session (read-only). Nothing is shown on
    /// screen and the running HUD is untouched: `cargo test render_media_panel -- --ignored`
    #[test]
    #[ignore]
    fn render_media_panel() {
        load_bundled_font();
        let ctx = glib::MainContext::default();
        let _owner = ctx.acquire().expect("main context");

        let media = media::Media::start(|| {});
        let audio = audio::Audio::start(|| {});
        // Let the async D-Bus / wpctl replies and art downloads arrive.
        let end = std::time::Instant::now() + Duration::from_millis(3000);
        while std::time::Instant::now() < end {
            ctx.iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }

        let assets = Assets::load();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("scratch");
        fs::create_dir_all(&dir).unwrap();
        // One image per player, so every player's metadata and cover art can be reviewed.
        let count = media.as_ref().and_then(|m| m.state().selection()).map_or(1, |(_, n)| n);
        for i in 0..count {
            // Drawn at 3x device scale so small details (icons, the top-right text) can be inspected.
            let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, MEDIA_WINDOW_W * 3, MEDIA_PANEL_H * 3).unwrap();
            surface.set_device_scale(3.0, 3.0);
            {
                let cr = Context::new(&surface).unwrap();
                // Opaque backdrop so transparent parts of the art are visible.
                cr.set_source_rgb(0.15, 0.15, 0.2);
                let _ = cr.paint();
                cr.translate(MEDIA_LEFT_STRIP as f64, 0.0); // as the window does
                draw_media_panel(&cr, &assets, media.as_deref(), &audio, MediaUi::default());
            }
            let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, MEDIA_WINDOW_W * 3, MEDIA_PANEL_H * 3).expect("surface to pixbuf");
            pixbuf.savev(dir.join(format!("media-preview-{i}.png")), "png", &[]).unwrap();
            // the same player mid-drag of the progress bar (40 %), to review the bubble
            let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, MEDIA_WINDOW_W * 3, MEDIA_PANEL_H * 3).unwrap();
            surface.set_device_scale(3.0, 3.0);
            {
                let cr = Context::new(&surface).unwrap();
                cr.set_source_rgb(0.15, 0.15, 0.2);
                let _ = cr.paint();
                cr.translate(MEDIA_LEFT_STRIP as f64, 0.0); // as the window does
                draw_media_panel(&cr, &assets, media.as_deref(), &audio, MediaUi { scrub: Some(0.4), ..MediaUi::default() });
            }
            let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, MEDIA_WINDOW_W * 3, MEDIA_PANEL_H * 3).expect("surface to pixbuf");
            pixbuf.savev(dir.join(format!("media-preview-{i}-scrub.png")), "png", &[]).unwrap();
            if let Some(m) = media.as_ref() {
                m.cycle_player(1);
            }
        }
        audio.shutdown();
    }

    /// Draws titles that used to render as boxes (symbols, Cyrillic, CJK, plain Latin for contrast) with the HUD's own
    /// text code to scratch/symbol-titles-preview.png at 6x scale. `cargo test render_symbol_titles -- --ignored`
    #[test]
    #[ignore]
    fn render_symbol_titles() {
        load_bundled_font();
        let scale = 6;
        let (w, h) = (300, 70);
        let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, w * scale, h * scale).unwrap();
        surface.set_device_scale(scale as f64, scale as f64);
        {
            let cr = Context::new(&surface).unwrap();
            cr.set_source_rgb(0.04, 0.09, 0.16);
            let _ = cr.paint();
            let lines = [
                "Dyako - \u{270E}M\u{20AF}\u{3395}.baby\u{2121}",
                "\u{41F}\u{440}\u{438}\u{432}\u{435}\u{442} \u{3B1}\u{3B2}\u{3B3} \u{266A} \u{2605} Caf\u{E9}",
                "Plain Latin Title (Remix) \u{2013} 2024 \u{2026}",
                "Hi \u{30B5}\u{30D5}\u{30A1} ok \u{4E2D}\u{6587}",
            ];
            for (i, line) in lines.iter().enumerate() {
                draw_text(&cr, line, 5.0, 4.0 + i as f64 * 16.0, MEDIA_TEXT_PX, Align::Left, "Slider", COLOR_FONT, 1.0);
            }
        }
        let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, w * scale, h * scale).expect("surface to pixbuf");
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("scratch");
        fs::create_dir_all(&dir).unwrap();
        pixbuf.savev(dir.join("symbol-titles-preview.png"), "png", &[]).unwrap();
    }

    /// Draws the header's tab widgets (the presence dot in every phase, the orbiting circle at four moments of its
    /// turn is not possible here, so one frame, and both buttons idle and hovered) to scratch/tab-header-preview.png at
    /// 6x scale, on the panel's background. `cargo test render_tab_header -- --ignored`
    #[test]
    #[ignore]
    fn render_tab_header() {
        load_bundled_font();
        let assets = Assets::load();
        let scale = 6;
        let (w, h) = (MEDIA_PANEL_W, 60);
        let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, w * scale, h * scale).unwrap();
        surface.set_device_scale(scale as f64, scale as f64);
        {
            let cr = Context::new(&surface).unwrap();
            cr.set_source_rgb(0.15, 0.15, 0.2);
            let _ = cr.paint();
            draw_scaled_pixbuf(&cr, assets.media_bg(), 0.0, 0.0, MEDIA_PANEL_W as f64, MEDIA_PANEL_H as f64);
            // row 1: the header as it would look for a ready tab, then the phases of the dot on rows below
            let font = "Slider";
            for (row, (phase, hovered)) in [("ready", None), ("asleep", Some(MediaHit::Sleep)), ("loading", Some(MediaHit::Forget)), ("reviving", None)].into_iter().enumerate() {
                let dy = row as f64 * 15.0;
                let _ = cr.save();
                cr.translate(0.0, dy - 2.0);
                draw_selector_arrow(&cr, MEDIA_PLAYER_PREV_RECT, true, false);
                draw_selector_arrow(&cr, MEDIA_PLAYER_NEXT_RECT, false, false);
                draw_text(&cr, &format!("Youtube 2/5"), 28.0, 10.0, MEDIA_BUTTON_TEXT_PX, Align::Left, font, COLOR_FONT, 1.0);
                draw_presence(&cr, MEDIA_PRESENCE_POS, phase);
                draw_tab_button(&cr, MEDIA_SLEEP_RECT, TabIcon::Sleep, hovered == Some(MediaHit::Sleep));
                draw_tab_button(&cr, MEDIA_FORGET_RECT, TabIcon::Remove, hovered == Some(MediaHit::Forget));
                draw_text(&cr, phase, 252.0, 10.0, MEDIA_SMALL_TEXT_PX, Align::Left, font, COLOR_FONT, 1.0);
                let _ = cr.restore();
            }
        }
        let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, w * scale, h * scale).expect("surface to pixbuf");
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("scratch");
        fs::create_dir_all(&dir).unwrap();
        pixbuf.savev(dir.join("tab-header-preview.png"), "png", &[]).unwrap();
    }

    /// What one redraw of each once-a-second panel costs on the CPU at scale 2, drawn straight onto an image and the way
    /// GTK does it (recorded at scale 1, then rasterised at scale 2 by the renderer). Real readings, read-only; the media
    /// widget is left out (it needs the live audio watcher, which starts pactl).
    /// `cargo test --release -p normandy-hud --lib -- --ignored --nocapture panel_redraw_costs`
    #[test]
    #[ignore]
    fn panel_redraw_costs() {
        use gtk::cairo::{Content, RecordingSurface};
        load_bundled_font();
        let assets = Assets::load();
        let mut stats = Stats::new();
        stats.refresh();
        let scale = 2.0;
        let n = 50;
        let time = |name: &str, w: i32, h: i32, draw: &dyn Fn(&Context)| {
            let image = || {
                let s = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, (w as f64 * scale) as i32, (h as f64 * scale) as i32).unwrap();
                s.set_device_scale(scale, scale);
                s
            };
            let started = std::time::Instant::now();
            for _ in 0..n {
                let s = image();
                draw(&Context::new(&s).unwrap());
            }
            let direct = started.elapsed().as_secs_f64() * 1000.0 / n as f64;
            let started = std::time::Instant::now();
            for _ in 0..n {
                let rec = RecordingSurface::create(Content::ColorAlpha, None).unwrap();
                draw(&Context::new(&rec).unwrap());
                let s = image();
                let cr = Context::new(&s).unwrap();
                cr.set_source_surface(&rec, 0.0, 0.0).unwrap();
                let _ = cr.paint();
            }
            let recorded = started.elapsed().as_secs_f64() * 1000.0 / n as f64;
            println!("{name} ({w} x {h}): {direct:.2} ms drawn directly, {recorded:.2} ms recorded + replayed (GTK's way)");
        };
        time("CPU/RAM panel", CPU_PANEL_W, CPU_PANEL_H, &|cr| draw_cpu_panel(cr, &assets, &stats));
        time("storage panel", CPU_PANEL_W, CPU_PANEL_H, &|cr| draw_storage_panel(cr, &assets, &stats));
        time("network panel", NET_PANEL_W, NET_PANEL_H, &|cr| draw_network_panel(cr, &assets, &stats));
        time("clock bar", 1280, 90, &|cr| draw_clock_bar(cr, 1280, 90, &assets, &stats));
        // the once-a-second readings themselves (CPU, memory, disks, network, sensors), on this thread as in the HUD
        let mut fresh = Stats::new();
        fresh.refresh();
        let started = std::time::Instant::now();
        for _ in 0..20 {
            fresh.refresh();
            std::thread::sleep(Duration::from_millis(50)); // deltas need time between readings
        }
        let per = (started.elapsed().as_secs_f64() * 1000.0 - 20.0 * 50.0) / 20.0;
        println!("Stats::refresh: {per:.2} ms per call (wall clock, includes kernel time for /proc, /sys and hwmon reads)");
        // the thread's own CPU time (user + kernel), which is what the HUD's CPU % counts; waiting on hardware is not in it
        let cpu_ms = || {
            let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
            // SAFETY: clock_gettime only writes the timespec it is given.
            unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
            t.tv_sec as f64 * 1000.0 + t.tv_nsec as f64 / 1e6
        };
        let before = cpu_ms();
        for _ in 0..20 {
            fresh.refresh();
            std::thread::sleep(Duration::from_millis(50));
        }
        println!("Stats::refresh: {:.2} ms of CPU per call (user + kernel)", (cpu_ms() - before) / 20.0);
        // each part on its own, CPU time per call
        let parts: [(&str, &dyn Fn(&mut Stats)); 6] = [
            ("refresh_cpu", &|s| s.refresh_cpu()),
            ("refresh_memory", &|s| s.refresh_memory()),
            ("read_cpu_ghz", &|s| s.cpu_ghz = read_cpu_ghz().unwrap_or(0.0)),
            ("refresh_sensors", &|s| s.refresh_sensors()),
            ("refresh_storage (not due: the 10 s period)", &|s| s.refresh_storage()),
            ("refresh_network", &|s| s.refresh_network()),
        ];
        for (name, part) in parts {
            let before = cpu_ms();
            for _ in 0..20 {
                part(&mut fresh);
            }
            println!("  {name}: {:.3} ms of CPU per call", (cpu_ms() - before) / 20.0);
        }
        // the GPU and sensor reads one by one, 1.1 s apart as in the HUD (a driver can cache its readings for a moment, so
        // back-to-back reads would look cheaper than the real once-a-second ones)
        let gpu = find_gpu_device();
        let cpu_temp = find_cpu_temp_path();
        let gpu_temp = find_gpu_temp_path();
        let reads: [(&str, &dyn Fn()); 7] = [
            ("read_gpu_metrics (busy %, clock and temperature at once)", &|| { let _ = gpu.as_deref().and_then(read_gpu_metrics); }),
            ("read_gpu_usage_percent", &|| { let _ = gpu.as_deref().and_then(read_gpu_usage_percent); }),
            ("read_gpu_vram", &|| { let _ = gpu.as_deref().and_then(read_gpu_vram); }),
            ("read_gpu_gtt", &|| { let _ = gpu.as_deref().and_then(read_gpu_gtt); }),
            ("read_gpu_ghz", &|| { let _ = gpu.as_deref().and_then(read_gpu_ghz); }),
            ("cpu temperature", &|| { let _ = cpu_temp.as_deref().and_then(read_temp_c); }),
            ("gpu temperature", &|| { let _ = gpu_temp.as_deref().and_then(read_temp_c); }),
        ];
        for (name, read) in reads {
            let mut total = 0.0;
            for _ in 0..4 {
                std::thread::sleep(Duration::from_millis(1100));
                let before = cpu_ms();
                read();
                total += cpu_ms() - before;
            }
            println!("  {name}: {:.3} ms of CPU per read, 1.1 s apart", total / 4.0);
        }
    }

    /// One frame of a panel through GTK's own pipeline with the cairo renderer (what the HUD uses since 2026-11-29): the
    /// draw function's output as a cairo node at scale 2, rendered by `gsk::CairoRenderer`, against our drawing alone.
    /// The difference is GTK's per-frame work (replaying the recording, compositing, making the buffer).
    /// `cargo test --release -p normandy-hud --lib -- --ignored --nocapture gtk_frame_costs`
    #[test]
    #[ignore]
    fn gtk_frame_costs() {
        use gtk::gsk::{self, prelude::*};
        gtk::init().expect("GTK needs a display");
        load_bundled_font();
        let assets = Assets::load();
        let mut stats = Stats::new();
        stats.refresh();
        let renderer = gsk::CairoRenderer::new();
        renderer.realize(None::<&gdk::Surface>).expect("a cairo renderer (no surface needed)");
        let n = 50;
        let frame = |name: &str, w: i32, h: i32, draw: &dyn Fn(&Context)| {
            let node = || {
                let snapshot = gtk::Snapshot::new();
                snapshot.scale(2.0, 2.0); // the output's scale, as GTK applies it
                let cr = snapshot.append_cairo(&gtk::graphene::Rect::new(0.0, 0.0, w as f32, h as f32));
                draw(&cr);
                drop(cr);
                snapshot.to_node().unwrap()
            };
            let viewport = gtk::graphene::Rect::new(0.0, 0.0, (w * 2) as f32, (h * 2) as f32);
            let started = std::time::Instant::now();
            for _ in 0..n {
                let _ = renderer.render_texture(node(), Some(&viewport));
            }
            let gtk_ms = started.elapsed().as_secs_f64() * 1000.0 / n as f64;
            let started = std::time::Instant::now();
            for _ in 0..n {
                let s = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, w * 2, h * 2).unwrap();
                s.set_device_scale(2.0, 2.0);
                draw(&Context::new(&s).unwrap());
            }
            let ours_ms = started.elapsed().as_secs_f64() * 1000.0 / n as f64;
            println!("{name} ({w} x {h} at 2x): {gtk_ms:.2} ms per frame through GTK's cairo renderer, {ours_ms:.2} ms our drawing alone");
        };
        frame("CPU/RAM panel", CPU_PANEL_W, CPU_PANEL_H, &|cr| draw_cpu_panel(cr, &assets, &stats));
        frame("network panel", NET_PANEL_W, NET_PANEL_H, &|cr| draw_network_panel(cr, &assets, &stats));
        frame("storage panel", CPU_PANEL_W, CPU_PANEL_H, &|cr| draw_storage_panel(cr, &assets, &stats));
        // the media widget with the real players (read-only: the watchers only listen), after 2 s to find them
        let audio = audio::Audio::start(|| {});
        let media = media::Media::start(|| {});
        let until = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < until {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(10));
        }
        let playing = media.as_ref().and_then(|m| m.playing_playbacks()).unwrap_or(0);
        println!("(media: {playing} playing)");
        frame("media widget", MEDIA_WINDOW_W, MEDIA_PANEL_H, &|cr| {
            cr.translate(MEDIA_LEFT_STRIP as f64, 0.0);
            draw_media_panel(cr, &assets, media.as_deref(), &audio, MediaUi::default());
        });
        if let Some(m) = media.as_ref() {
            m.shutdown();
        }
        audio.shutdown();
        renderer.unrealize();
    }

    /// Renders the CPU/RAM panel off-screen to scratch/cpu-preview.png from this machine's
    /// real readings (read-only), at 3x scale: `cargo test render_cpu_panel -- --ignored`
    #[test]
    #[ignore]
    fn render_cpu_panel() {
        load_bundled_font();
        let assets = Assets::load();
        let mut stats = Stats::new();
        stats.refresh();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("scratch");
        fs::create_dir_all(&dir).unwrap();
        let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, CPU_PANEL_W * 3, CPU_PANEL_H * 3).unwrap();
        surface.set_device_scale(3.0, 3.0);
        {
            let cr = Context::new(&surface).unwrap();
            cr.set_source_rgb(0.15, 0.15, 0.2);
            let _ = cr.paint();
            draw_cpu_panel(&cr, &assets, &stats);
        }
        let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, CPU_PANEL_W * 3, CPU_PANEL_H * 3).expect("surface to pixbuf");
        pixbuf.savev(dir.join("cpu-preview.png"), "png", &[]).unwrap();
    }

    /// Renders the storage panel off-screen to scratch/storage-preview-N.png, one per drive, from this
    /// machine's real readings (read-only), at 3x scale: `cargo test render_storage_panel -- --ignored`
    #[test]
    #[ignore]
    fn render_storage_panel() {
        load_bundled_font();
        let assets = Assets::load();
        let mut stats = Stats::new();
        stats.refresh();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("scratch");
        fs::create_dir_all(&dir).unwrap();
        for i in 0..stats.drives.len() {
            stats.selected_drive = i;
            let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, CPU_PANEL_W * 3, CPU_PANEL_H * 3).unwrap();
            surface.set_device_scale(3.0, 3.0);
            {
                let cr = Context::new(&surface).unwrap();
                cr.set_source_rgb(0.15, 0.15, 0.2);
                let _ = cr.paint();
                draw_storage_panel(&cr, &assets, &stats);
            }
            let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, CPU_PANEL_W * 3, CPU_PANEL_H * 3).expect("surface to pixbuf");
            pixbuf.savev(dir.join(format!("storage-preview-{i}.png")), "png", &[]).unwrap();
        }
    }

    const STYLES: [(HudStyle, &str); 2] = [(HudStyle::Classic, "classic"), (HudStyle::Me1, "me1")];

    /// Draws with `draw` on a wallpaper-coloured backdrop at `scale`x and saves scratch/hud-me1/<name>.png.
    fn save_panel(name: &str, w: i32, h: i32, scale: i32, draw: impl Fn(&Context)) {
        save_panel_in("scratch/hud-me1", name, w, h, scale, draw);
    }

    /// `save_panel` into another folder under the project (`sub`, relative to it).
    fn save_panel_in(sub: &str, name: &str, w: i32, h: i32, scale: i32, draw: impl Fn(&Context)) {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(sub);
        fs::create_dir_all(&dir).unwrap();
        let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, w * scale, h * scale).unwrap();
        surface.set_device_scale(scale as f64, scale as f64);
        {
            let cr = Context::new(&surface).unwrap();
            cr.set_source_rgb(0.23, 0.29, 0.37);
            let _ = cr.paint();
            draw(&cr);
        }
        let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, w * scale, h * scale).expect("surface to pixbuf");
        pixbuf.savev(dir.join(format!("{name}.png")), "png", &[]).unwrap();
    }

    /// Stats with this machine's real readings and a synthetic network history, so the graphs show something.
    fn preview_stats() -> Stats {
        let mut stats = Stats::new();
        stats.refresh();
        for i in 0..NET_HISTORY_LEN {
            let t = i as f64 / 14.0;
            stats.upload_history.push_back((t.sin() * 0.5 + 0.5) * 300_000.0 + 20_000.0);
            stats.download_history.push_back(((t * 0.6 + 1.0).sin() * 0.5 + 0.5) * 2_400_000.0 + 50_000.0);
        }
        stats.upload_bps = 310_000.0;
        stats.download_bps = 1_850_000.0;
        stats
    }

    /// Renders every HUD panel in BOTH styles to scratch/hud-me1/{classic,me1}-<panel>.png (3x; the clock bar 2x),
    /// from this machine's real readings (read-only):  `cargo test --release -p normandy-hud render_hud_styles -- --ignored`
    #[test]
    #[ignore]
    fn render_hud_styles() {
        load_bundled_font();
        let ctx = glib::MainContext::default();
        let _owner = ctx.acquire().expect("main context");
        let media = media::Media::start(|| {});
        let audio = audio::Audio::start(|| {});
        let end = std::time::Instant::now() + Duration::from_millis(3000);
        while std::time::Instant::now() < end {
            ctx.iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut stats = preview_stats();
        for (style, name) in STYLES {
            let assets = Assets::load_with(style);
            save_panel(&format!("{name}-clock"), 1280, BAR_HEIGHT, 2, |cr| draw_clock_bar(cr, 1280, BAR_HEIGHT, &assets, &stats));
            save_panel(&format!("{name}-cpu"), CPU_PANEL_W, CPU_PANEL_H, 3, |cr| draw_cpu_panel(cr, &assets, &stats));
            for d in 0..stats.drives.len().min(2) {
                stats.selected_drive = d;
                save_panel(&format!("{name}-storage-{d}"), CPU_PANEL_W, CPU_PANEL_H, 3, |cr| draw_storage_panel(cr, &assets, &stats));
            }
            save_panel(&format!("{name}-network"), NET_PANEL_W, NET_PANEL_H, 3, |cr| draw_network_panel(cr, &assets, &stats));
            let states = [
                ("", MediaUi::default()),
                ("-scrub", MediaUi { scrub: Some(0.4), ..MediaUi::default() }),
                ("-hover", MediaUi { hover: Some(MediaHit::Next), pointer: Some((170.0, 114.0)), ..MediaUi::default() }),
                ("-pressed", MediaUi { hover: Some(MediaHit::Prev), pressed: Some(MediaHit::Prev), ..MediaUi::default() }),
                ("-volume", MediaUi { hover: Some(MediaHit::PlayerVolume), volume_drag: true, ..MediaUi::default() }),
            ];
            for (suffix, ui) in states {
                save_panel(&format!("{name}-media{suffix}"), MEDIA_WINDOW_W, MEDIA_PANEL_H, 3, |cr| {
                    cr.translate(MEDIA_LEFT_STRIP as f64, 0.0);
                    draw_media_panel(cr, &assets, media.as_deref(), &audio, ui);
                });
            }
        }
        audio.shutdown();
    }

    /// The clock bar in both styles with popup.conf's clock_seconds on (today's look) and off, to
    /// scratch/hud-clock/{classic,me1}-seconds-{on,off}.png (2x, the current time; drawn on an even second so the
    /// blinking colon is visible in the "on" pictures too):
    /// `cargo test --release -p normandy-hud render_clock_seconds -- --ignored`
    #[test]
    #[ignore]
    fn render_clock_seconds() {
        load_bundled_font();
        while Local::now().second() % 2 != 0 || Local::now().timestamp_subsec_millis() > 500 {
            std::thread::sleep(Duration::from_millis(20));
        }
        let stats = Stats::default();
        for (style, name) in STYLES {
            let assets = Assets::load_with(style);
            for (on, label) in [(true, "on"), (false, "off")] {
                assets.clock_seconds.set(on);
                save_panel_in("scratch/hud-clock", &format!("{name}-seconds-{label}"), 1280, BAR_HEIGHT, 2, |cr| {
                    draw_clock_bar(cr, 1280, BAR_HEIGHT, &assets, &stats)
                });
            }
        }
    }

    /// Side by side: the game's HUD crops (left) and this style's pieces (right), to scratch/hud-me1/compare.png.
    /// `cargo test --release -p normandy-hud render_hud_compare -- --ignored`
    #[test]
    #[ignore]
    fn render_hud_compare() {
        use super::style_me1::{bar, bubble_body, loot_button, plate, Btn, Ends, SERIES_A, SERIES_B};
        load_bundled_font();
        let game = Path::new(env!("CARGO_MANIFEST_DIR")).join("scratch/me-ui-extract");
        let crop = |name: &str| load_pixbuf(game.join("survey/PC_ME_HUD/crops").join(name));
        let (w, h) = (1000, 620);
        save_panel("compare", w, h, 1, |cr| {
            let label = |s: &str, x: f64, y: f64| draw_text(cr, s, x, y, 11.0, Align::Left, "Slider", Rgb(204, 255, 255), 1.0);
            label("GAME (ME1 HUD crops)", 10.0, 6.0);
            label("normandy-hud me1", 510.0, 6.0);

            // 1: the info-bar plate. The game's is a multiply texture, so it is multiplied over the backdrop.
            label("info-bar plate (game: multiply texture)", 10.0, 24.0);
            let _ = cr.save();
            cr.rectangle(10.0, 40.0, 420.0, 140.0);
            cr.clip();
            cr.set_source_rgb(0.62, 0.68, 0.78);
            let _ = cr.paint();
            cr.set_operator(gtk::cairo::Operator::Multiply);
            draw_scaled_pixbuf(cr, &crop("tex_infobar_multiply_plate.png"), 10.0, 40.0, 420.0, 140.0);
            let _ = cr.restore();
            let _ = cr.save();
            cr.rectangle(510.0, 40.0, 420.0, 140.0);
            cr.clip();
            cr.set_source_rgb(0.62, 0.68, 0.78);
            let _ = cr.paint();
            plate(cr, (510.0, 40.0, 420.0, 140.0), 40.0, 30.0, 15);
            let _ = cr.restore();
            label("(same light wallpaper behind both; ours is a normal-blend shade because a layer-shell surface cannot multiply)", 10.0, 184.0);

            // 2: bars at 3x. Game: squad health (red), shield (blue). Ours: the same recipe in the HUD's two series colours.
            label("squad health / shield bars x3", 10.0, 204.0);
            draw_scaled_pixbuf(cr, &crop("squad_health_bar_full.png"), 10.0, 224.0, 132.0 * 3.0, 26.0 * 3.0);
            draw_scaled_pixbuf(cr, &crop("squad_shield_bar_full.png"), 10.0, 316.0, 109.0 * 3.0, 7.0 * 3.0);
            let _ = cr.save();
            cr.translate(510.0, 224.0);
            cr.scale(3.0, 3.0);
            bar(cr, 0.0, 6.0, 130.0, 8.0, 0.75, SERIES_A);
            bar(cr, 0.0, 22.0, 130.0, 8.0, 0.45, SERIES_B);
            let _ = cr.restore();

            // 3: notification row vs tooltip body
            label("notification row (x0.5) / bubble body (x2)", 10.0, 346.0);
            draw_scaled_pixbuf(cr, &crop("notification_row.png"), 10.0, 366.0, 420.0, 32.0);
            let _ = cr.save();
            cr.translate(510.0, 366.0);
            cr.scale(2.0, 2.0);
            bubble_body(cr, 2.0, 2.0, 60.0, 14.0);
            let _ = cr.restore();
            draw_text(cr, "01:23 / 03:45", 574.0, 374.0, 14.0, Align::Center, "Tigensu_jpn", Rgb(0x8C, 0xDB, 0xDC), 1.0);

            // 4: the loot screen's buttons (game, 2x shot) vs ours at the same scale
            label("loot screen bottom buttons", 10.0, 420.0);
            let shot = load_pixbuf(game.join("loot/shot_bottom_2x.png"));
            draw_scaled_pixbuf(cr, &shot, 10.0, 440.0, 450.0, 45.0);
            let _ = cr.save();
            cr.translate(510.0, 440.0);
            cr.scale(1.8, 1.8);
            loot_button(cr, (0.0, 0.0, 61.0, 18.0), "Prev", Btn::Normal, true, Ends::Left);
            loot_button(cr, (70.0, 0.0, 61.0, 18.0), "Play", Btn::Hover, true, Ends::Straight);
            loot_button(cr, (140.0, 0.0, 61.0, 18.0), "Pause", Btn::Selected, true, Ends::Straight);
            loot_button(cr, (210.0, 0.0, 61.0, 18.0), "Next", Btn::Normal, false, Ends::Right);
            let _ = cr.restore();
        });
    }
}

#[cfg(test)]
mod volume_slider_tests {
    use super::*;

    #[test]
    fn volume_label_is_a_rounded_clamped_percent() {
        assert_eq!(volume_label(0.0), "0%");
        assert_eq!(volume_label(0.654), "65%");
        assert_eq!(volume_label(0.655), "66%");
        assert_eq!(volume_label(1.0), "100%");
        assert_eq!(volume_label(-0.3), "0%");
        assert_eq!(volume_label(1.7), "100%");
    }

    #[test]
    fn player_volume_runs_bottom_up_along_the_left_edge() {
        let bottom = MEDIA_VOLUME_SLIDER_TOP + MEDIA_VOLUME_SLIDER_H;
        assert_eq!(player_volume_at(bottom), 0.0, "bottom end is silent");
        assert_eq!(player_volume_at(MEDIA_VOLUME_SLIDER_TOP), 1.0, "top end is full");
        assert_eq!(player_volume_at(MEDIA_VOLUME_SLIDER_TOP + MEDIA_VOLUME_SLIDER_H / 2.0), 0.5);
        assert_eq!(player_volume_at(bottom + 40.0), 0.0, "below the slider clamps to 0");
        assert_eq!(player_volume_at(-40.0), 1.0, "above it clamps to 1");
        assert!(in_rect(1.0, 50.0, MEDIA_VOLUME_ZONE), "the zone covers the left edge");
        assert!(!in_rect(1.0, 120.0, MEDIA_VOLUME_ZONE), "but not the chamfered corner");
    }
}

#[cfg(test)]
mod font_tests {
    use super::*;

    #[test]
    fn latin_text_stays_one_run_in_the_base_font() {
        assert_eq!(font_runs("Title: Hello", "Slider"), vec![("Title: Hello", "Slider")]);
    }

    #[test]
    fn mixed_scripts_split_into_runs_in_order() {
        assert_eq!(
            font_runs("Hi サファ ok", "Slider"),
            vec![("Hi ", "Slider"), ("サファ", "Noto Sans CJK JP"), (" ok", "Slider")]
        );
        assert_eq!(font_runs("مرحبا", "Slider"), vec![("مرحبا", "Noto Sans Arabic")]);
    }

    #[test]
    fn empty_text_has_no_runs() {
        assert!(font_runs("", "Slider").is_empty());
    }

    #[test]
    fn dragging_the_progress_bar_maps_x_to_a_fraction_and_clamps_at_the_ends() {
        let (x0, w) = (MEDIA_SEEK_RECT.0, MEDIA_SEEK_RECT.2);
        assert_eq!(seek_fraction_at(x0), 0.0);
        assert!((seek_fraction_at(x0 + w / 2.0) - 0.5).abs() < 1e-9);
        assert_eq!(seek_fraction_at(x0 + w), 1.0);
        assert_eq!(seek_fraction_at(x0 - 40.0), 0.0, "dragging left past the bar means the very start");
        assert_eq!(seek_fraction_at(x0 + w + 80.0), 1.0, "and right past it the very end");
    }

    #[test]
    fn the_bubble_shows_the_time_at_the_pointer_and_the_length() {
        assert_eq!(scrub_label(0.0, 200_000_000), "0:00 / 3:20");
        assert_eq!(scrub_label(0.5, 200_000_000), "1:40 / 3:20");
        assert_eq!(scrub_label(1.0, 200_000_000), "3:20 / 3:20");
        assert_eq!(scrub_label(0.25, 3_700_000_000), "15:25 / 1:01:40", "hours appear when the track is longer than one");
        assert_eq!(scrub_label(7.0, 60_000_000), "1:00 / 1:00", "a fraction outside 0..=1 is clamped");
    }

    #[test]
    fn symbols_slider_lacks_fall_back_to_dejavu_instead_of_boxes() {
        // the real entry that rendered as boxes: a pencil, a drachma sign, a squared microliter and a telephone sign
        assert_eq!(
            font_runs("Dyako - \u{270E}M\u{20AF}\u{3395}.baby\u{2121}", "Slider"),
            vec![
                ("Dyako - ", "Slider"),
                ("\u{270E}", "DejaVu Sans"),
                ("M", "Slider"),
                ("\u{20AF}", "DejaVu Sans"),
                ("\u{3395}", "Noto Sans CJK JP"),
                (".baby", "Slider"),
                ("\u{2121}", "DejaVu Sans"),
            ]
        );
        // other scripts and symbols that titles commonly carry
        assert_eq!(font_runs("\u{41F}\u{440}\u{438}\u{432}\u{435}\u{442}", "Slider").len(), 1, "Cyrillic is one DejaVu run");
        assert_eq!(fallback_font_for('\u{43F}'), Some("DejaVu Sans"));
        assert_eq!(fallback_font_for('\u{266A}'), Some("DejaVu Sans"), "a music note");
    }

    #[test]
    fn a_line_is_placed_by_a_run_that_has_ink_not_by_a_space_between_fallback_runs() {
        let runs = font_runs("\u{41F}\u{440}\u{438} \u{3B1}\u{3B2} \u{266A} Caf\u{E9}", "Slider");
        // the first Slider run is the single space after the Cyrillic word: it must not be the reference
        assert_eq!(runs[1], (" ", "Slider"));
        assert_eq!(reference_run(&runs, "Slider").0.trim(), "Caf\u{E9}");
        // nothing visible in the base font: use the first run, or "H" when that is blank too
        assert_eq!(reference_run(&font_runs("\u{41F}\u{440}\u{438}", "Slider"), "Slider"), ("\u{41F}\u{440}\u{438}", "DejaVu Sans"));
        assert_eq!(reference_run(&[(" ", "Slider")], "Slider"), ("H", "Slider"));
    }

    #[test]
    fn everything_slider_can_draw_keeps_its_own_font() {
        for c in "Caf\u{E9} - \u{2013} \u{201C}quoted\u{201D} \u{2026} \u{2122} \u{2019}s".chars() {
            assert_eq!(fallback_font_for(c), None, "{c:?} is in Slider and must not be rerouted");
        }
        assert_eq!(fallback_font_for('\n'), None, "a control character keeps the caller's font");
        assert_eq!(font_runs("Plain Title (Remix) 2024", "Slider"), vec![("Plain Title (Remix) 2024", "Slider")]);
    }
}

#[cfg(test)]
mod smart_tests {
    use super::*;

    #[test]
    fn reads_the_nvme_temperature_line() {
        let text = "SMART/Health Information (NVMe Log 0x02, NSID 0xffffffff)\nCritical Warning:                   0x00\nTemperature:                        35 Celsius\nAvailable Spare:                    100%\n";
        assert_eq!(parse_smartctl_temp(text), Some(35.0));
    }

    #[test]
    fn rejects_a_bridge_that_fakes_an_empty_table() {
        // What `-d sntrealtek` printed for the SanDisk USB SSD: a table with "-" and zeros.
        assert_eq!(parse_smartctl_temp("Temperature:                        -\nAvailable Spare:                    0%\n"), None);
        assert_eq!(parse_smartctl_temp("Temperature:                        0 Celsius\n"), None);
    }

    #[test]
    fn reads_the_ata_attribute_table() {
        let text = "ID# ATTRIBUTE_NAME          FLAG     VALUE WORST THRESH TYPE      UPDATED  WHEN_FAILED RAW_VALUE\n190 Airflow_Temperature_Cel 0x0032   071   060   045    Old_age   Always       -       29 (Min/Max 20/40)\n194 Temperature_Celsius     0x0022   029   040   000    Old_age   Always       -       29\n";
        assert_eq!(parse_smartctl_temp(text), Some(29.0));
    }

    #[test]
    fn errors_and_empty_output_are_no_reading() {
        assert_eq!(parse_smartctl_temp("Read NVMe Identify Controller failed: scsi error unsupported scsi opcode\n"), None);
        assert_eq!(parse_smartctl_temp(""), None);
    }

    #[test]
    fn only_scsi_style_partitions_map_to_a_whole_disk() {
        assert_eq!(whole_disk("sda2"), Some("sda".to_string()));
        assert_eq!(whole_disk("sda"), Some("sda".to_string()));
        assert_eq!(whole_disk("nvme0n1p3"), None);
        assert_eq!(whole_disk("mmcblk0p1"), None);
    }
}

#[cfg(test)]
mod drive_temp_live {
    use super::*;

    /// Read-only, uses this machine's real drives: for each drive the storage panel lists, the
    /// device it mounts, the physical disk that resolves to, and the hwmon temperature (smartctl
    /// is not run here). `cargo test live_drive_temps -- --ignored --nocapture`
    /// Read-only: which hwmon files the CPU, GPU and battery finders pick on this machine, plus each drive's
    /// temperature. Run before and after touching the hwmon walking code and compare the output.
    /// `cargo test live_hwmon_picks -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_hwmon_picks() {
        println!("cpu   = {:?}", find_cpu_temp_path());
        println!("gpu   = {:?}", find_gpu_temp_path());
        println!("power = {:?}", find_power_path());
        for device in ["nvme0n1", "sda", "sdb"] {
            println!("drive {device} = {:?}", read_drive_temp_c(device));
        }
    }

    #[test]
    #[ignore]
    fn live_drive_temps() {
        let labels = read_disk_labels();
        for (label, device) in read_mounted_drives(&labels) {
            let disk = physical_disk(&device);
            println!(
                "{label:<14} device={device:<12} disk={disk:<10} hwmon={:?} ext4(errors, bytes written)={:?}",
                read_drive_temp_c(&disk),
                read_ext4_health(&device)
            );
        }
    }
}

#[cfg(test)]
mod health_tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn ext4_without_errors_is_ok_with_a_full_bar() {
        let h = DriveHealth { fs_errors: Some(0), written_bytes: 95 * GIB };
        assert_eq!(health_row(&h, 60 * GIB), ("Health (95.0GB written)".to_string(), "OK".to_string(), 1.0));
    }

    #[test]
    fn each_ext4_error_shrinks_the_bar() {
        let h = DriveHealth { fs_errors: Some(3), written_bytes: GIB };
        let (_, value, fill) = health_row(&h, 60 * GIB);
        assert_eq!(value, "3 err");
        assert_eq!(fill, 0.25);
    }

    #[test]
    fn other_filesystems_show_written_since_boot_against_the_drive_size() {
        let h = DriveHealth { fs_errors: None, written_bytes: 10 * GIB };
        let (label, value, fill) = health_row(&h, 100 * GIB);
        assert_eq!((label.as_str(), value.as_str()), ("Written since boot", "10.0GB"));
        assert!((fill - 0.1).abs() < 1e-9);
        // Unknown size or more written than the drive holds never leaves the 0..1 range.
        assert_eq!(health_row(&h, 0).2, 0.0);
        assert_eq!(health_row(&h, GIB).2, 1.0);
    }
}

#[cfg(test)]
mod temp_bar_tests {
    use super::*;

    #[test]
    fn the_temperature_bars_run_from_30_to_100_c() {
        assert_eq!(temp_bar_fill(None), 0.0, "no reading: empty");
        assert_eq!(temp_bar_fill(Some(20.0)), 0.0, "below the start: empty");
        assert_eq!(temp_bar_fill(Some(30.0)), 0.0);
        assert!((temp_bar_fill(Some(65.0)) - 0.5).abs() < 1e-9, "half way");
        assert_eq!(temp_bar_fill(Some(100.0)), 1.0);
        assert_eq!(temp_bar_fill(Some(115.0)), 1.0, "above the end: full");
    }
}

#[cfg(test)]
mod gib_label_tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn drops_a_whole_numbers_decimal_and_keeps_one_otherwise() {
        assert_eq!(gib_label(31 * GIB), "31");
        assert_eq!(gib_label(GIB / 2), "0.5");
        assert_eq!(gib_label(30 * GIB + GIB / 2), "30.5");
        assert_eq!(gib_label(0), "0");
    }
}

#[cfg(test)]
mod meminfo_tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn reclaimable_cache_counts_as_available_but_shared_memory_does_not() {
        // kB values: 32 GiB total, kernel says 20 GiB available; free 1 + file cache 18 (of which 1 shm) + reclaimable slab 2
        let text = "MemTotal: 33554432 kB\nMemFree: 1048576 kB\nMemAvailable: 20971520 kB\nBuffers: 0 kB\nCached: 18874368 kB\n\
                    Shmem: 1048576 kB\nSReclaimable: 2097152 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n";
        let m = parse_meminfo(text);
        assert_eq!(m.mem_available, 20 * GIB, "1 + (18 - 1) + 2");
    }

    #[test]
    fn never_reports_less_available_than_the_kernel() {
        // a kernel without the detail lines: MemAvailable alone
        let m = parse_meminfo("MemTotal: 8388608 kB\nMemAvailable: 4194304 kB\n");
        assert_eq!(m.mem_available, 4 * GIB);
    }
}

#[cfg(test)]
mod config_migration_tests {
    use super::*;

    /// A fresh, empty folder under this crate's target/ (never /tmp), removed first if a previous run left it.
    fn scratch_dir(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("migration-tests").join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn copies_the_old_folder_including_subfolders_and_leaves_it_in_place() {
        let root = scratch_dir("copies");
        let (old, new) = (root.join("mass-effect-hud"), root.join("normandy-shell"));
        fs::create_dir_all(old.join("sub")).unwrap();
        fs::write(old.join("modules"), "shell\n").unwrap();
        fs::write(old.join("media-keys-owned"), "").unwrap();
        fs::write(old.join("sub").join("deep.txt"), "x").unwrap();

        assert!(migrate_config_dir(&old, &new).unwrap(), "should report that it copied");
        assert_eq!(fs::read_to_string(new.join("modules")).unwrap(), "shell\n");
        assert!(new.join("media-keys-owned").is_file());
        assert_eq!(fs::read_to_string(new.join("sub").join("deep.txt")).unwrap(), "x");
        assert!(old.join("modules").is_file(), "the old folder must stay");
    }

    #[test]
    fn does_nothing_when_the_new_folder_already_exists() {
        let root = scratch_dir("new-exists");
        let (old, new) = (root.join("mass-effect-hud"), root.join("normandy-shell"));
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("modules"), "old\n").unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(new.join("modules"), "new\n").unwrap();

        assert!(!migrate_config_dir(&old, &new).unwrap());
        assert_eq!(fs::read_to_string(new.join("modules")).unwrap(), "new\n", "never overwrite the new folder");
    }

    #[test]
    fn does_nothing_without_an_old_folder() {
        let root = scratch_dir("no-old");
        let (old, new) = (root.join("mass-effect-hud"), root.join("normandy-shell"));
        assert!(!migrate_config_dir(&old, &new).unwrap());
        assert!(!new.exists(), "no empty folder is created");
    }

    #[test]
    fn the_sys_ally_folder_wins_over_the_older_mass_effect_hud_folder() {
        let root = scratch_dir("both-old");
        fs::create_dir_all(root.join("sys-ally")).unwrap();
        fs::write(root.join("sys-ally").join("modules"), "from-sys-ally\n").unwrap();
        fs::create_dir_all(root.join("mass-effect-hud")).unwrap();
        fs::write(root.join("mass-effect-hud").join("modules"), "from-mass-effect-hud\n").unwrap();

        let copied = migrate_first_legacy_dir(&root, LEGACY_CONFIG_DIRS, "normandy-shell").unwrap();
        assert_eq!(copied.as_deref(), Some("sys-ally"));
        assert_eq!(fs::read_to_string(root.join("normandy-shell").join("modules")).unwrap(), "from-sys-ally\n");
    }

    #[test]
    fn falls_back_to_the_mass_effect_hud_folder_and_never_touches_an_existing_new_one() {
        let root = scratch_dir("only-oldest");
        fs::create_dir_all(root.join("mass-effect-hud")).unwrap();
        fs::write(root.join("mass-effect-hud").join("modules"), "oldest\n").unwrap();
        let copied = migrate_first_legacy_dir(&root, LEGACY_CONFIG_DIRS, "normandy-shell").unwrap();
        assert_eq!(copied.as_deref(), Some("mass-effect-hud"));
        assert_eq!(fs::read_to_string(root.join("normandy-shell").join("modules")).unwrap(), "oldest\n");

        // A second run finds the new folder and does nothing.
        fs::create_dir_all(root.join("sys-ally")).unwrap();
        assert_eq!(migrate_first_legacy_dir(&root, LEGACY_CONFIG_DIRS, "normandy-shell").unwrap(), None);
    }
}

#[cfg(test)]
mod hud_style_tests {
    use super::*;

    #[test]
    fn clicking_the_logo_toggles_between_the_two_styles() {
        assert_eq!(HudStyle::Classic.toggled(), HudStyle::Me1);
        assert_eq!(HudStyle::Me1.toggled(), HudStyle::Classic);
    }

    #[test]
    fn saving_rewrites_only_the_style_line() {
        // appended when missing, other lines kept as they are
        assert_eq!(HudStyle::Me1.with_style_line("hold = 3\n# note\n"), "hold = 3\n# note\nstyle = me1\n");
        assert_eq!(HudStyle::Classic.with_style_line(""), "style = classic\n");
        // replaced in place; duplicates collapse into the first one
        let text = "hold = 3\nstyle = classic\nslow = 2\nstyle=me1 # old\n";
        assert_eq!(HudStyle::Me1.with_style_line(text), "hold = 3\nstyle = me1\nslow = 2\n");
        // a commented-out style line is just a comment, so it stays and a real line is added
        assert_eq!(HudStyle::Me1.with_style_line("# style = classic\n"), "# style = classic\nstyle = me1\n");
        // round trip: what is written parses back to the same style
        assert_eq!(HudStyle::parse(&HudStyle::Me1.with_style_line(text)), HudStyle::Me1);
    }

    #[test]
    fn style_defaults_to_classic_and_reads_the_key() {
        assert_eq!(HudStyle::parse(""), HudStyle::Classic);
        assert_eq!(HudStyle::parse("hold = 3\nslow=2"), HudStyle::Classic);
        assert_eq!(HudStyle::parse("style = me1"), HudStyle::Me1);
        assert_eq!(HudStyle::parse("hold=3\n  Style=x\nstyle = ME1 # the game look"), HudStyle::Me1);
        assert_eq!(HudStyle::parse("style = me1\nstyle = classic"), HudStyle::Classic);
        assert_eq!(HudStyle::parse("style = nonsense"), HudStyle::Classic);
        assert_eq!(HudStyle::parse("# style = me1"), HudStyle::Classic);
    }

    #[test]
    fn the_popup_parser_ignores_the_style_line() {
        assert_eq!(popup::Tuning::parse("style = me1\nhold = 5"), popup::Tuning::parse("hold = 5"));
    }
}

#[cfg(test)]
mod drawn_key_tests {
    use super::*;
    use chrono::NaiveDate;

    fn at(h: u32, m: u32, s: u32, ms: u32) -> chrono::NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 11, 22).unwrap().and_hms_milli_opt(h, m, s, ms).unwrap()
    }

    fn keys(stats: &Stats) -> [String; PANEL_COUNT] {
        panel_keys(stats, &at(10, 15, 0, 0), true)
    }

    #[test]
    fn the_same_values_redraw_nothing() {
        let stats = Stats::default();
        let mut last = Default::default();
        assert_eq!(changed_panels(&mut last, keys(&stats)), [true; PANEL_COUNT], "the first tick draws everything");
        assert_eq!(changed_panels(&mut last, keys(&stats)), [false; PANEL_COUNT]);
    }

    #[test]
    fn only_a_change_that_shows_on_screen_redraws() {
        let mut stats = Stats { cpu_percent: 12.26, ..Default::default() };
        let mut last = Default::default();
        changed_panels(&mut last, keys(&stats));
        // 12.28 still reads "12.3" and fills the same quarter pixel of bar and ring: no redraw
        stats.cpu_percent = 12.28;
        assert_eq!(changed_panels(&mut last, keys(&stats)), [false; PANEL_COUNT]);
        // 12.36 reads "12.4": only the CPU panel redraws
        stats.cpu_percent = 12.36;
        let changed = changed_panels(&mut last, keys(&stats));
        assert_eq!(changed, [false, true, false, false]);
    }

    #[test]
    fn gpu_metrics_v3_0_gives_the_three_gpu_readings() {
        let mut b = vec![0u8; 264];
        b[0..2].copy_from_slice(&264u16.to_le_bytes());
        b[2] = 3; // format revision
        b[3] = 0; // content revision
        b[4..6].copy_from_slice(&4700u16.to_le_bytes()); // 47.00 C
        b[42..44].copy_from_slice(&37u16.to_le_bytes()); // 37 %
        b[174..176].copy_from_slice(&699u16.to_le_bytes()); // 699 MHz
        assert_eq!(parse_gpu_metrics(&b), Some(GpuMetrics { busy_percent: Some(37.0), ghz: Some(0.699), temp_c: Some(47.0) }));
        // 0xFFFF is "not available": that reading falls back to its own file
        b[174..176].copy_from_slice(&u16::MAX.to_le_bytes());
        assert_eq!(parse_gpu_metrics(&b).unwrap().ghz, None);
        // another layout (a discrete GPU's v1.x, a newer v3.x) or a short file: not guessed at
        let mut other = b.clone();
        other[2] = 1;
        assert_eq!(parse_gpu_metrics(&other), None);
        other[2] = 3;
        other[3] = 1;
        assert_eq!(parse_gpu_metrics(&other), None);
        assert_eq!(parse_gpu_metrics(&b[..100]), None);
    }

    #[test]
    fn the_shown_drive_is_read_every_period_and_at_once_after_a_switch() {
        let t0 = Instant::now();
        let root = Some("root".to_string());
        let data = Some("Data".to_string());
        assert!(storage_due(None, t0, &root, &None), "the first reading happens at once");
        let next = Some(t0 + STORAGE_PERIOD);
        assert!(!storage_due(next, t0 + Duration::from_secs(1), &root, &root), "the same drive waits for its period");
        assert!(!storage_due(next, t0 + Duration::from_secs(9), &root, &root));
        assert!(storage_due(next, t0 + STORAGE_PERIOD, &root, &root), "then it is read again");
        assert!(storage_due(next, t0 + Duration::from_secs(1), &data, &root), "another drive picked: read at once");
    }

    #[test]
    fn the_storage_panel_follows_the_rounded_percentage_and_the_selection() {
        let drive = |used_percent| DriveStats { label: "root".into(), used_percent, ..Default::default() };
        let mut stats = Stats { drives: vec![drive(41.2), drive(10.0)], ..Default::default() };
        let before = storage_key(&stats);
        stats.drives[0].used_percent = 41.24; // still "41%", and the bar moves less than a quarter pixel
        assert_eq!(storage_key(&stats), before);
        stats.drives[0].used_percent = 41.6; // "42%"
        assert_ne!(storage_key(&stats), before);
        let before = storage_key(&stats);
        stats.selected_drive = 1;
        assert_ne!(storage_key(&stats), before);
    }

    #[test]
    fn the_network_graph_redraws_when_its_history_scrolls() {
        let mut stats = Stats::default();
        push_history(&mut stats.download_history, 0.0);
        let before = network_key(&stats);
        assert_eq!(network_key(&stats), before);
        // the same rate again still scrolls the line one sample along
        push_history(&mut stats.download_history, 0.0);
        assert_ne!(network_key(&stats), before);
    }

    #[test]
    fn without_seconds_the_clock_key_changes_only_at_the_minute() {
        let start = clock_key(&at(10, 15, 0, 0), false);
        assert_eq!(clock_key(&at(10, 15, 1, 0), false), start);
        assert_eq!(clock_key(&at(10, 15, 59, 999), false), start);
        assert_ne!(clock_key(&at(10, 16, 0, 0), false), start, "the next minute");
        assert_ne!(clock_key(&at(22, 15, 0, 0), false), start, "the same 12 h time, PM");
        let next_day = NaiveDate::from_ymd_opt(2026, 11, 23).unwrap().and_hms_opt(10, 15, 0).unwrap();
        assert_ne!(clock_key(&next_day, false), start, "the date");
    }

    #[test]
    fn with_seconds_the_clock_key_changes_every_second_only() {
        let start = clock_key(&at(10, 15, 0, 0), true);
        assert_eq!(clock_key(&at(10, 15, 0, 999), true), start, "within the same second");
        assert_ne!(clock_key(&at(10, 15, 1, 0), true), start);
    }

    #[test]
    fn the_clock_panel_follows_the_clock_seconds_setting() {
        let stats = Stats::default();
        for (seconds_on, redraws_next_second) in [(true, true), (false, false)] {
            let mut last = Default::default();
            changed_panels(&mut last, panel_keys(&stats, &at(10, 15, 0, 0), seconds_on));
            let changed = changed_panels(&mut last, panel_keys(&stats, &at(10, 15, 1, 0), seconds_on));
            assert_eq!(changed[PANEL_CLOCK], redraws_next_second, "clock_seconds {seconds_on}: one second later");
            let changed = changed_panels(&mut last, panel_keys(&stats, &at(10, 16, 0, 0), seconds_on));
            assert!(changed[PANEL_CLOCK], "clock_seconds {seconds_on}: the next minute always redraws");
        }
        // switching the setting changes what is drawn, so the clock redraws at once
        let mut last = Default::default();
        changed_panels(&mut last, panel_keys(&stats, &at(10, 15, 0, 0), true));
        assert!(changed_panels(&mut last, panel_keys(&stats, &at(10, 15, 0, 0), false))[PANEL_CLOCK]);
    }

    #[test]
    fn clock_seconds_is_on_unless_the_file_says_off() {
        assert!(parse_clock_seconds(""), "missing: on");
        assert!(parse_clock_seconds("style = me1\nhold = 3"), "no such line: on");
        assert!(!parse_clock_seconds("clock_seconds = off"));
        assert!(!parse_clock_seconds("  Clock_Seconds=OFF # quieter"), "case and comments");
        assert!(parse_clock_seconds("clock_seconds = on"));
        assert!(parse_clock_seconds("clock_seconds = maybe"), "garbage: on");
        assert!(!parse_clock_seconds("clock_seconds = off\nclock_seconds = nonsense"), "a bad line changes nothing");
        assert!(parse_clock_seconds("clock_seconds = off\nclock_seconds = on"), "the last valid line wins");
        assert!(parse_clock_seconds("# clock_seconds = off"), "commented out: on");
    }

    #[test]
    fn drive_order_is_read_from_popup_conf() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(parse_drive_order("").is_empty(), "missing: encounter order");
        assert!(parse_drive_order("style = me1").is_empty(), "no such line");
        assert!(parse_drive_order("drive_order =").is_empty(), "empty value");
        assert!(parse_drive_order("drive_order = , ,").is_empty(), "only separators");
        assert_eq!(parse_drive_order("drive_order = root, OS ,  PortableSSD,Transcend"), s(&["root", "OS", "PortableSSD", "Transcend"]));
        assert_eq!(parse_drive_order("  Drive_Order=a,b # mine"), s(&["a", "b"]), "key case and comments");
        assert_eq!(parse_drive_order("# drive_order = a"), s(&[]), "commented out");
        assert_eq!(parse_drive_order("drive_order = a, b\ndrive_order = c"), s(&["c"]), "the last line wins");
        assert_eq!(parse_drive_order("drive_order = a, b, a"), s(&["a", "b"]), "a repeat is dropped");
        assert_eq!(parse_drive_order("drive_order = My Disk, b"), s(&["My Disk", "b"]), "spaces inside a label stay");

        // The order applied: listed labels first in that order, unknown names ignored, the unlisted keep their order.
        let order = parse_drive_order("drive_order = c, gone, a");
        let mut labels = vec!["x", "a", "y", "c", "b"];
        labels.sort_by_key(|l| drive_rank(&order, l));
        assert_eq!(labels, ["c", "a", "x", "y", "b"]);
        let mut same = vec!["x", "a", "y"];
        same.sort_by_key(|l| drive_rank(&[], l));
        assert_eq!(same, ["x", "a", "y"], "no list: encounter order");
        // the other parsers ignore the new line
        assert_eq!(HudStyle::parse("clock_seconds = off\nstyle = me1"), HudStyle::Me1);
        assert_eq!(popup::Tuning::parse("clock_seconds = off\nhold = 5"), popup::Tuning::parse("hold = 5"));
    }
}
