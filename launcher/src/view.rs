//! Drawing the launcher with cairo, from the values of the game's own loot screen: the "Recovered Items" movie of Mass
//! Effect 1 (GUI_SF_Loot, a 1280 x 720 stage). The paths below are the movie's shapes (ffdec's SVG `d` strings, in the
//! shape's own local coordinates) and the gradients are its gradient records (matrix + stops), laid onto the sheet
//! with `layout::K` sheet px per stage px; nothing here is an image of the game. `render` draws one frame into any cairo
//! context (the window's, or an off-screen surface for the preview test).
//!
//! Which game element is which launcher element is listed next to each constant; the game's card states map to the
//! tiles and cards (idle = the normal card, hover = the orange card, pressed = the blue "selected" card).

use std::cell::RefCell;
use std::collections::HashMap;

use gdk_pixbuf::Pixbuf;
use gtk::cairo::{Context, Extend, FillRule, Gradient, LinearGradient, LineCap, LineJoin, Matrix, RadialGradient};
use gtk::gio::prelude::FileExt;
use normandy_common::draw::{self, Align, Rgb};

use crate::data::{Data, Entry, FileCard};
use crate::search::{self, AmsAvail, AmsMode, FileSearch, Hit, KrunnerUse, SearchFiles, SearchState, AMS_MIN_QUERY, MIN_QUERY};
use crate::layout::{self, Ends, Geo, Layout, Mode, Rect, Target};
use crate::sort;
use crate::wheel;

// --- fonts ---------------------------------------------------------------------------------------------------------
/// The game's `$BioMass` = Biomass_jpn (titles, buttons) and `$AeroLight` = Tigensu_jpn (body and card text; the bundled
/// Slider is nearly the same design), both installed as fontconfig families (survey.md section 2).
/// When Biomass_jpn is not installed the launcher's `font` argument is used; for Tigensu_jpn the bundled Slider.
const FONT_TITLE: &str = "Biomass_jpn";
const FONT_BODY: &str = "Tigensu_jpn";
const FONT_BODY_FALLBACK: &str = "Slider";

// --- text (Loot, the gamepad movie: its sizes match the owner's screenshot better than PC_Loot's) -----------------------
/// LootBox.Title: $BioMass 14 px, #ccffff (times the scale `g.k`, which follows the system font size).
fn title_px(g: &Geo) -> f64 {
    14.0 * g.k
}
/// LootBox.value / qtySalvage: $AeroLight 15 px, #ccffff.
fn bar_px(g: &Geo) -> f64 {
    15.0 * g.k
}
const TEXT_TITLE: Rgb = hex(0xccffff);
/// Card text: #3199c6 normal, #ff9142 hover (cx r*0+255 g*0+145 b*0+66), #99ffff selected (cx r*0+153 g*0+255 b*0+255).
const TEXT_NORMAL: Rgb = hex(0x3199c6);
const TEXT_SELECTED: Rgb = hex(0x99ffff);
/// Contrast bumps (the 4.5:1 rule for text; measured on the rendered previews with scratch/panel-me1/contrast.py): the
/// game's colour lightened toward white only as far as needed. Hover text: the game's #ff9142 is 3.3:1 on the orange
/// card. Idle card text: the game's #3199c6 is 3.0:1 on the idle card body (the tiles' idle text is 5.7:1 on the plate, no bump).
const TEXT_HOVER: Rgb = hex(0xffbb8a);
const TEXT_CARD_IDLE: Rgb = hex(0x73bad8);
/// Button labels: $BioMass 12 px, #cccccc, white when hovered or selected.
const BTN_TEXT: Rgb = hex(0xcccccc);
const BTN_TEXT_ON: Rgb = hex(0xffffff);


const fn hex(v: u32) -> Rgb {
    Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

// --- SWF gradients ---------------------------------------------------------------------------------------------------
/// A SWF gradient lives in a square of -16384..16384 twips (= -819.2..819.2 px) that its matrix maps into the shape's
/// local space; a linear one runs along x through the middle, a radial one is the circle of that radius.
const SWF_R: f64 = 819.2;
/// The first stop of every radial gradient of the screen (ratio 149/255): everything inside it is flat inner colour.
const INNER: f64 = 0.5843137254901961;

#[derive(Clone, Copy)]
struct Stop {
    at: f64,
    rgb: u32,
    alpha: f64,
}

const fn stop(at: f64, rgb: u32, alpha: f64) -> Stop {
    Stop { at, rgb, alpha }
}

#[derive(Clone, Copy)]
enum Ramp {
    Linear,
    Radial,
    /// A SWF focal radial gradient: the circle of radius `SWF_R`, its focus shifted along x by this fraction of the radius.
    Focal(f64),
}

/// What sits under the art pieces. In the game every piece lies on the screen's black backdrop, so it looks solid; on a
/// desktop the sheet is transparent where nothing is drawn, and the pieces' translucent gradients show the windows behind.
/// `Opaque` paints an opaque black ground under each piece (clipped to the piece's own outline), so each piece looks as
/// in the game; the gaps between pieces stay transparent. `Translucent` is the game's alpha as it is (the windows behind
/// show through). `Blur` draws like `Translucent` and asks the compositor (KWin) to blur what is behind the pieces
/// (see `blur` in lib.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backing {
    Opaque,
    Translucent,
    Blur,
}

impl Backing {
    /// The default until the config says otherwise.
    pub const DEFAULT: Backing = Backing::Opaque;

    /// The config value (`opaque`, `translucent` or `blur`; case-insensitive), None for anything else.
    pub fn parse(s: &str) -> Option<Backing> {
        match s.trim().to_ascii_lowercase().as_str() {
            "opaque" => Some(Backing::Opaque),
            "translucent" => Some(Backing::Translucent),
            "blur" => Some(Backing::Blur),
            _ => None,
        }
    }
}

/// The `backing` of a launcher.conf text (`key = value` lines, `#` starts a comment): the last valid `backing` line wins,
/// anything else (no key, a bad value) leaves the default.
pub fn backing_from_conf(text: &str) -> Backing {
    let mut backing = Backing::DEFAULT;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("");
        if let Some((key, value)) = line.split_once('=') {
            if key.trim() == "backing" {
                if let Some(b) = Backing::parse(value) {
                    backing = b;
                }
            }
        }
    }
    backing
}

/// What covers the whole window under the art pieces. `GameOver`: ME1's death screen backdrop (GUI_SF_GameOver, sprite 2 /
/// shape 1 in sprite 49 "PCGameOver") over a compositor blur of the whole window. `None`: nothing (the art floats).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    GameOver,
    None,
}

impl Backdrop {
    /// Nothing behind the sheet: transparent like Kickoff (owner, 2026-11-21; it was the death screen's backdrop, which
    /// `backdrop = gameover` in launcher.conf still gives).
    pub const DEFAULT: Backdrop = Backdrop::None;

    /// The config value (`gameover` or `none`; case-insensitive), None for anything else.
    pub fn parse(s: &str) -> Option<Backdrop> {
        match s.trim().to_ascii_lowercase().as_str() {
            "gameover" => Some(Backdrop::GameOver),
            "none" => Some(Backdrop::None),
            _ => None,
        }
    }
}

/// The value of the last valid `key = value` line of a launcher.conf text for which `parse` gives Some (`#` starts a
/// comment), or None.
pub(crate) fn last_conf_value<T>(text: &str, key: &str, parse: impl Fn(&str) -> Option<T>) -> Option<T> {
    let mut found = None;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("");
        if let Some((k, value)) = line.split_once('=') {
            if k.trim() == key {
                if let Some(v) = parse(value) {
                    found = Some(v);
                }
            }
        }
    }
    found
}

/// The `backdrop` of a launcher.conf text (the default when missing or invalid; the last valid line wins).
pub fn backdrop_from_conf(text: &str) -> Backdrop {
    last_conf_value(text, "backdrop", Backdrop::parse).unwrap_or(Backdrop::DEFAULT)
}

/// The compositor blur is OFF unless launcher.conf says `blur = on` (BLUR_DEFAULT; see lib.rs `blur_on`). Owner,
/// 2026-11-20: off for now, while the spawn animation is built. Cost when on: show-to-first-frame 22.2 ms vs 21.0 ms
/// without, at the same sheet size.
pub const BLUR_DEFAULT: bool = false;

/// `on` / `off` (also true / false, yes / no, 1 / 0; case-insensitive), None for anything else.
pub fn parse_on_off(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => Some(true),
        "off" | "false" | "no" | "0" => Some(false),
        _ => None,
    }
}

/// The `blur` of a launcher.conf text (the default when missing or invalid; the last valid line wins).
pub fn blur_from_conf(text: &str) -> bool {
    last_conf_value(text, "blur", parse_on_off).unwrap_or(BLUR_DEFAULT)
}

/// What the launcher does with its memory once it has finished hiding (launcher.conf `idle = resident|trim`).
/// `Resident` (the default, how it always was): everything stays cached, so the next show is as fast as possible.
/// `Trim`: the icon cache, the sheet texture and the search results are dropped and the freed heap goes back to the OS
/// (glibc `malloc_trim`), so the hidden launcher is small; the next show reloads what it needs and is slower.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Idle {
    Resident,
    Trim,
}

impl Idle {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "resident" => Some(Self::Resident),
            "trim" => Some(Self::Trim),
            _ => None,
        }
    }
}

/// The `idle` of a launcher.conf text (`Resident` when missing or invalid; the last valid line wins).
pub fn idle_from_conf(text: &str) -> Idle {
    last_conf_value(text, "idle", Idle::parse).unwrap_or(Idle::Resident)
}

/// The `power` of a launcher.conf text (`wheel | rows | both`; `layout::PowerUi::DEFAULT` when missing or invalid; the
/// last valid line wins).
pub fn power_from_conf(text: &str) -> layout::PowerUi {
    last_conf_value(text, "power", layout::PowerUi::parse).unwrap_or(layout::PowerUi::DEFAULT)
}

/// The `amalgam_mode` of a launcher.conf text (`exact | fuzzy | both`; Exact when missing or invalid; the last valid
/// line wins). The toggle writes it back (lib.rs `save_text_setting`).
pub fn ams_mode_from_conf(text: &str) -> AmsMode {
    last_conf_value(text, "amalgam_mode", AmsMode::parse).unwrap_or_default()
}

/// The `krunner` of a launcher.conf text (`off | fallback`; off when missing or invalid; the last valid line wins).
pub fn krunner_from_conf(text: &str) -> KrunnerUse {
    last_conf_value(text, "krunner", KrunnerUse::parse).unwrap_or_default()
}

/// Whether a launcher.conf text has a `key = ...` line at all (valid or not; a commented one does not count).
fn conf_has_key(text: &str, key: &str) -> bool {
    last_conf_value(text, key, |_| Some(())).is_some()
}

/// Where the file-search pop-up comes from (launcher.conf `filesearch_from = top | bottom`): the top edge by default
/// (it slides down, folded, then unfolds downward), or the bottom edge like the normal launcher.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FilesFrom {
    #[default]
    Top,
    Bottom,
}

impl FilesFrom {
    /// `top` / `bottom` (case-insensitive), None for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "top" => Some(Self::Top),
            "bottom" => Some(Self::Bottom),
            _ => None,
        }
    }

    /// launcher.conf's word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }
}

/// The `filesearch_from` of a launcher.conf text (`Top` when missing or invalid; the last valid line wins).
pub fn filesearch_from_conf(text: &str) -> FilesFrom {
    last_conf_value(text, "filesearch_from", FilesFrom::parse).unwrap_or_default()
}

/// The file search of a launcher.conf text: `search_files = prompt | always` (prompt when missing or invalid) and
/// `files_prefix = <text>` (whitespace-trimmed; `/` when missing, empty or only spaces; as `#` starts a comment, a
/// prefix cannot hold one). The last valid line of each wins. Also the keys that were there but had no valid value,
/// for the start's log.
pub fn file_search_from_conf(text: &str) -> (FileSearch, Vec<&'static str>) {
    let when = last_conf_value(text, "search_files", SearchFiles::parse);
    let prefix = last_conf_value(text, "files_prefix", search::parse_files_prefix);
    let mut invalid = Vec::new();
    for (key, valid) in [("search_files", when.is_some()), ("files_prefix", prefix.is_some())] {
        if !valid && conf_has_key(text, key) {
            invalid.push(key);
        }
    }
    let fs = FileSearch { when: when.unwrap_or_default(), prefix: prefix.unwrap_or_else(|| search::FILES_PREFIX_DEFAULT.to_string()) };
    (fs, invalid)
}

/// The icon-size levels of a launcher.conf text: `size_pins`, `size_apps`, `size_files` = 0..8 (level 3, today's size,
/// when a line is missing or invalid; the last valid line wins). 0 is a valid level, so `number_from_conf` (positive
/// numbers only) is not used. Without `size_scale = 9` the levels are those of the earlier four-level scale (0..3) and
/// are mapped to the nearest new level (`layout::migrate_level`); the file itself is only rewritten when a size changes.
pub fn sizes_from_conf(text: &str) -> layout::Sizes {
    let new_scale = last_conf_value(text, "size_scale", |v| v.trim().parse::<u8>().ok()) == Some(layout::SIZE_SCALE);
    let level = |key: &str| {
        let parse = |v: &str| {
            let n = v.trim().parse::<u8>().ok()?;
            if new_scale { Some(n).filter(|l| *l < layout::SIZE_LEVELS) } else { layout::migrate_level(n) }
        };
        last_conf_value(text, key, parse).unwrap_or(layout::SIZE_DEFAULT)
    };
    layout::Sizes { pins: level(layout::Sizes::key(Mode::Search)), apps: level(layout::Sizes::key(Mode::Apps)), files: level(layout::Sizes::key(Mode::Files)) }
}

/// The death screen's backdrop at rest (frame 40 of sprite 49, where it stops): shape 1, a flat rectangle the size of
/// the stage and more (2560 x 1080), fill #330000 alpha 229, placed with blend mode multiply (3). Over frames 1-19 its
/// alpha fades in (colour transform alpha 0 -> 256), over 20-40 its colour is multiplied down to 0 (red, green, blue
/// mult 256 -> 0), so it ends as black at 229 / 255. Multiplying by black is the same as covering with black, so it is
/// painted plainly (the compositor blends a window with "over"; it cannot multiply).
pub const GAMEOVER_RGB: u32 = 0x000000;
/// The game's resting alpha (229 / 255) left the KWin blur behind it barely visible, so the owner chose a lighter black
/// (2026-11-20): the game's colour at about 55 %, "frosted dark glass" over the blur.
#[cfg(test)]
pub const GAMEOVER_GAME_ALPHA: f64 = 229.0 / 255.0;
pub const GAMEOVER_ALPHA: f64 = 140.0 / 255.0;

/// The backdrop over the whole sheet (`w` x `h`), at `fade` (0..1) of its alpha: 1 at rest, less while it fades in or out.
fn draw_backdrop(cr: &Context, backdrop: Backdrop, w: f64, h: f64, fade: f64) {
    if backdrop == Backdrop::GameOver && fade > 0.0 {
        cr.rectangle(0.0, 0.0, w, h);
        draw::set_source(cr, hex(GAMEOVER_RGB), GAMEOVER_ALPHA * fade.min(1.0));
        let _ = cr.fill();
    }
}

/// One gradient fill of the movie: kind, the SWF matrix [a b c d tx ty] and the stops.
#[derive(Clone, Copy)]
struct Paint {
    ramp: Ramp,
    m: [f64; 6],
    stops: &'static [Stop],
}

/// The cairo pattern matrix (user space -> pattern space) of a SWF gradient: the inverse of "gradient square ->
/// shape space (the SWF matrix) -> sheet (`to_sheet`)".
fn pattern_matrix(to_sheet: Matrix, m: [f64; 6]) -> Matrix {
    let full = Matrix::multiply(&Matrix::new(m[0], m[1], m[2], m[3], m[4], m[5]), &to_sheet);
    full.try_invert().unwrap_or_else(|_| Matrix::identity())
}

/// Sets `p` as the source of `cr`, with the shape space of the path mapped onto the sheet by `to_sheet`.
fn set_paint(cr: &Context, p: &Paint, to_sheet: Matrix) {
    let finish = |g: &Gradient| {
        g.set_extend(Extend::Pad);
        g.set_matrix(pattern_matrix(to_sheet, p.m));
        for s in p.stops {
            let c = hex(s.rgb);
            g.add_color_stop_rgba(s.at, c.0 as f64 / 255.0, c.1 as f64 / 255.0, c.2 as f64 / 255.0, s.alpha);
        }
    };
    match p.ramp {
        Ramp::Linear => {
            let g = LinearGradient::new(-SWF_R, 0.0, SWF_R, 0.0);
            finish(&g);
            // A linear gradient reads only the u axis (a, b). The movie's v axis can be tiny (the strips': 0.01149), which
            // makes pattern-space v huge (over pixman's fixed-point range once the sheet is wider: the strips then drew
            // nothing). The same gradient with a unit v axis perpendicular to u keeps the numbers small.
            let [a, b, _, _, tx, ty] = p.m;
            let len = a.hypot(b).max(1e-12);
            g.set_matrix(pattern_matrix(to_sheet, [a, b, -b / len, a / len, tx, ty]));
            let _ = cr.set_source(&g);
        }
        Ramp::Radial => {
            let g = RadialGradient::new(0.0, 0.0, 0.0, 0.0, 0.0, SWF_R);
            finish(&g);
            let _ = cr.set_source(&g);
        }
        Ramp::Focal(f) => {
            let g = RadialGradient::new(f * SWF_R, 0.0, 0.0, 0.0, 0.0, SWF_R);
            finish(&g);
            let _ = cr.set_source(&g);
        }
    }
}

// --- shapes --------------------------------------------------------------------------------------------------------------
/// Appends an ffdec SVG path (absolute M, L, Q and Z only) to the current path, every point sent through `map`.
/// A quadratic curve becomes the cubic that draws the same curve.
fn svg_path(cr: &Context, d: &str, map: &dyn Fn(f64, f64) -> (f64, f64)) {
    let spaced: String = d.chars().map(|c| if matches!(c, 'M' | 'L' | 'Q' | 'Z') { format!(" {c} ") } else { c.to_string() }).collect();
    let mut cmd = 'M';
    let mut move_pending = false;
    let mut nums: Vec<f64> = Vec::new();
    let mut cur = (0.0, 0.0);
    for tok in spaced.split_whitespace() {
        match tok {
            "M" | "L" | "Q" => {
                cmd = tok.chars().next().unwrap_or('M');
                move_pending = cmd == 'M';
                nums.clear();
            }
            "Z" => cr.close_path(),
            n => {
                nums.push(n.parse().unwrap_or(0.0));
                match cmd {
                    'M' | 'L' if nums.len() == 2 => {
                        let p = map(nums[0], nums[1]);
                        if move_pending {
                            cr.move_to(p.0, p.1);
                            move_pending = false;
                        } else {
                            cr.line_to(p.0, p.1);
                        }
                        cur = p;
                        nums.clear();
                    }
                    'Q' if nums.len() == 4 => {
                        let q = map(nums[0], nums[1]);
                        let p = map(nums[2], nums[3]);
                        let c1 = (cur.0 + 2.0 / 3.0 * (q.0 - cur.0), cur.1 + 2.0 / 3.0 * (q.1 - cur.1));
                        let c2 = (p.0 + 2.0 / 3.0 * (q.0 - p.0), p.1 + 2.0 / 3.0 * (q.1 - p.1));
                        cr.curve_to(c1.0, c1.1, c2.0, c2.1, p.0, p.1);
                        cur = p;
                        nums.clear();
                    }
                    _ => {}
                }
            }
        }
    }
}

/// A new path: `d` through `map` (also the wheel's shapes, `wheel.rs`).
pub(crate) fn trace(cr: &Context, d: &str, map: &dyn Fn(f64, f64) -> (f64, f64)) {
    cr.new_path();
    svg_path(cr, d, map);
}

/// Fills the shape `d` with the gradient `p`.
fn fill_shape(cr: &Context, d: &str, map: &dyn Fn(f64, f64) -> (f64, f64), to_sheet: Matrix, p: &Paint) {
    trace(cr, d, map);
    set_paint(cr, p, to_sheet);
    cr.set_fill_rule(FillRule::EvenOdd);
    let _ = cr.fill();
}

fn stroke_shape(cr: &Context, d: &str, map: &dyn Fn(f64, f64) -> (f64, f64), rgb: u32, alpha: f64, width: f64) {
    trace(cr, d, map);
    draw::set_source(cr, hex(rgb), alpha);
    cr.set_line_width(width);
    cr.set_line_cap(LineCap::Round);
    cr.set_line_join(LineJoin::Round);
    let _ = cr.stroke();
}

/// The opaque ground of an art piece: the piece's outline `d` filled with solid black (only for `Backing::Opaque`).
fn ground_shape(cr: &Context, d: &str, map: &dyn Fn(f64, f64) -> (f64, f64), backing: Backing) {
    if backing != Backing::Opaque {
        return;
    }
    trace(cr, d, map);
    draw::set_source(cr, hex(0x000000), 1.0);
    cr.set_fill_rule(FillRule::EvenOdd);
    let _ = cr.fill();
}

/// `fill_shape` on its ground: an art piece as it looks over the game's black backdrop (for `Backing::Opaque`).
fn fill_piece(cr: &Context, d: &str, map: &dyn Fn(f64, f64) -> (f64, f64), to_sheet: Matrix, p: &Paint, backing: Backing) {
    ground_shape(cr, d, map, backing);
    fill_shape(cr, d, map, to_sheet, p);
}

/// A plain scale + shift from a shape's local space to the sheet.
#[derive(Clone, Copy)]
struct Aff {
    sx: f64,
    sy: f64,
    tx: f64,
    ty: f64,
}

impl Aff {
    fn pt(&self, x: f64, y: f64) -> (f64, f64) {
        (self.tx + self.sx * x, self.ty + self.sy * y)
    }

    fn matrix(&self) -> Matrix {
        Matrix::new(self.sx, 0.0, 0.0, self.sy, self.tx, self.ty)
    }
}

/// A one-axis map from a shape's local space to the sheet for shapes whose size changes (cards, buttons): the pieces
/// near the two ends (local `c <= lo` and `c >= hi`: chamfers, notches, end caps) keep their local size x `u`, the
/// middle stretches to fill the rest of the sheet extent `s0..s1`.
#[derive(Clone, Copy)]
struct Warp {
    c0: f64,
    c1: f64,
    lo: f64,
    hi: f64,
    s0: f64,
    s1: f64,
    u: f64,
}

impl Warp {
    fn at(&self, c: f64) -> f64 {
        let m0 = self.s0 + (self.lo - self.c0) * self.u;
        let m1 = self.s1 - (self.c1 - self.hi) * self.u;
        if c <= self.lo {
            self.s0 + (c - self.c0) * self.u
        } else if c >= self.hi {
            self.s1 - (self.c1 - c) * self.u
        } else {
            m0 + (c - self.lo) / (self.hi - self.lo) * (m1 - m0)
        }
    }

    /// The plain linear scale of the whole extent (for gradients, which are laid out in the shape's local space).
    fn scale(&self) -> f64 {
        (self.s1 - self.s0) / (self.c1 - self.c0)
    }
}

fn warp_aff(wx: &Warp, wy: &Warp) -> Aff {
    Aff { sx: wx.scale(), sy: wy.scale(), tx: wx.s0 - wx.c0 * wx.scale(), ty: wy.s0 - wy.c0 * wy.scale() }
}

// --- the frame: shape 46 of PC_Loot (LootBox) ----------------------------------------------------------------------------
// Local origin of the shape on the stage: (643.45, 357.0). The title plate and the strip under it hang from the top, the
// bar and the strip above it from the bottom; the panel body between them stretches.
const FR_PANEL: &str = "M217.75 230.15 L-224.4 230.15 -224.4 -280.95 217.75 -280.95 217.75 230.15";
const FR_STRIP_TOP: &str = "M218.6 -278.8 L177.8 -278.8 168.8 -272.75 -175.75 -272.75 -184.75 -278.8 -225.55 -278.8 -225.55 -283.1 218.6 -283.1 218.6 -278.8";
const FR_STRIP_BOT: &str = "M168.8 184.8 L177.8 190.85 218.6 190.85 218.6 195.15 -225.55 195.15 -225.55 190.85 -184.75 190.85 -175.75 184.8 168.8 184.8";
const FR_PLATE: &str = "M207.75 -311.3 L217.1 -301.95 217.1 -283.95 -223.55 -283.95 -223.55 -301.95 -214.2 -311.3 207.75 -311.3";
const FR_BAR: &str = "M-226.55 223.65 L-226.55 193.65 218.6 193.65 218.6 223.65 209.25 233.0 -217.2 233.0 -226.55 223.65";
const FR_BAR_R: &str = "M22.6 230.55 L32.6 220.55 32.6 193.65 218.6 193.65 218.6 223.65 209.25 233.0 22.6 233.0 22.6 230.55";
const FR_BAR_L: &str = "M-226.4 223.65 L-226.4 193.65 -40.4 193.65 -40.4 220.55 -30.4 230.55 -30.4 233.0 -217.05 233.0 -226.4 223.65";
/// 1 px #37a3d0 a0.702 around the plate and the bar.
const FR_LINE: [&str; 2] = [FR_PLATE, FR_BAR];

const GLOW: [Stop; 2] = [stop(0.0, 0x2b80d5, 0.28235295), stop(1.0, 0x173846, 0.0)];
const STRIP: [Stop; 2] = [stop(0.0, 0x2786ad, 1.0), stop(1.0, 0x1a4077, 0.21176471)];
const P_PANEL: Paint = Paint { ramp: Ramp::Linear, m: [0.0, 0.44496, -0.31409, 0.0, -23.9, -99.05], stops: &GLOW };
const P_STRIP_TOP: Paint = Paint { ramp: Ramp::Linear, m: [0.0, -0.01434, -0.01149, 0.0, -773.45, -278.7], stops: &STRIP };
const P_STRIP_BOT: Paint = Paint { ramp: Ramp::Linear, m: [0.0, 0.01434, -0.01149, 0.0, -773.45, 190.75], stops: &STRIP };
const P_PLATE: Paint = Paint { ramp: Ramp::Linear, m: [0.0, 0.02338, 0.01779, 0.0, -91.6, -298.1], stops: &GLOW };
const P_BAR: Paint = Paint { ramp: Ramp::Linear, m: [0.0, -0.02338, 0.01779, 0.0, -91.6, 219.8], stops: &GLOW };
const P_BAR_R: Paint = Paint { ramp: Ramp::Linear, m: [0.10059, 0.0, 0.0, 0.01779, 135.6, -7.4], stops: &GLOW };
const P_BAR_L: Paint = Paint { ramp: Ramp::Linear, m: [-0.10059, 0.0, 0.0, 0.01779, -143.4, -7.4], stops: &GLOW };

/// Where the frame's local spaces sit on the sheet: the maps of the pieces hanging from the top (plate, top strip) and from
/// the bottom (bar, bottom strip), the stretched panel body, and the interior rectangle between the rails.
/// The three maps are laid out on the base (unstretched) sheet; `t`, `b` and `p` send a local point through them and then
/// through the sheet's horizontal stretch `xw` (so a piece widens in the stretch bands only).
struct FrameGeom {
    top: Aff,
    bot: Aff,
    panel: Aff,
    interior: Rect,
    xw: layout::XWarp,
}

impl FrameGeom {
    fn t(&self, x: f64, y: f64) -> (f64, f64) {
        let p = self.top.pt(x, y);
        (self.xw.at(p.0), p.1)
    }

    fn b(&self, x: f64, y: f64) -> (f64, f64) {
        let p = self.bot.pt(x, y);
        (self.xw.at(p.0), p.1)
    }

    fn p(&self, x: f64, y: f64) -> (f64, f64) {
        let p = self.panel.pt(x, y);
        (self.xw.at(p.0), p.1)
    }
}

fn frame_geom(g: &Geo, bar: Rect) -> FrameGeom {
    let (k, sx) = (g.k, |x: f64| g.sx(x));
    let ox = g.bx(643.45);
    // plate top (local y -311.3) is the plate's y; bar top (local y 193.65) is bar.y
    let top = Aff { sx: k, sy: k, tx: ox, ty: g.plate.y + k * 311.3 };
    let bot = Aff { sx: k, sy: k, tx: ox, ty: bar.y - k * 193.65 };
    // the panel body runs from local y -280.95 (under the plate) to 230.15 (inside the bar)
    let y0 = top.pt(0.0, -280.95).1;
    let y1 = bot.pt(0.0, 230.15).1;
    let sy = (y1 - y0) / (230.15 + 280.95);
    let panel = Aff { sx: k, sy, tx: ox, ty: y0 + 280.95 * sy };
    let (ix0, ix1) = (sx(405.4) + k * 17.1, sx(857.9));
    FrameGeom { top, bot, panel, interior: Rect::new(ix0, y0, ix1 - ix0, bot.pt(0.0, 193.65).1 - y0), xw: g.xw }
}

/// The interior backdrop's stops (shape 43: black, horizontal a0.702 / 1 / 1 / 0.702 at 0 / 0.349 / 0.631 / 1 of the
/// interior's base width) moved through the stretch: the flat middle widens, the fading edges keep their width.
fn interior_stops(g: &Geo, interior: Rect, edge: f64) -> [(f64, f64); 4] {
    let (b0, b1) = (g.bx(405.4) + 17.1 * g.k, g.bx(857.9));
    [(0.0, edge), (0.349, 1.0), (0.631, 1.0), (1.0, edge)].map(|(at, a)| ((g.xw.at(b0 + at * (b1 - b0)) - interior.x) / interior.w, a))
}

/// The frame: panel body, the strips, the title plate, the bar (its two lit halves), and the 1 px outline.
///
/// Wider sheets (`g.extra`): every point goes through the stretch (`FrameGeom::t` / `b` / `p`). The gradients that run
/// vertically (panel, strips, plate, bar) need nothing else; the two lit halves of the bar run along x, so the right one's
/// gradient moves right with its half (by `extra`), the left one's stays; both are flat (padded) inside the bands.
fn draw_frame(cr: &Context, g: &Geo, bar: Rect, backing: Backing) {
    let geo = g;
    let f = frame_geom(g, bar);
    let FrameGeom { top, bot, panel, interior, .. } = f;
    let (ix0, ix1) = (interior.x, interior.right());

    // The interior, exactly: between the inner edges of the two side rails, from the panel top (under the title plate and
    // the strip) down to the top of the bar. The game's screen backdrop (shape 43: black, horizontal a0.702 / 1 / 1 / 0.702
    // at 0 / 0.349 / 0.631 / 1) is laid over this area only, mapped across its own width, and the panel glow goes on top.
    if backing == Backing::Opaque {
        // a black ground 1 px wider all round (under the rails, the strips and the bar, which are opaque themselves), so the
        // antialiased edges where the pieces meet leave no seam
        cr.rectangle(interior.x - 1.0, interior.y - 1.0, interior.w + 2.0, interior.h + 2.0);
        draw::set_source(cr, hex(0x000000), 1.0);
        let _ = cr.fill();
    }
    let _ = cr.save();
    cr.rectangle(interior.x, interior.y, interior.w, interior.h);
    cr.clip();
    let g = LinearGradient::new(ix0, 0.0, ix1, 0.0);
    // Opaque: the backdrop's own edges (a0.702) are opaque too, so no window shows through the interior.
    let edge = if backing == Backing::Opaque { 1.0 } else { 0.702 };
    for (at, a) in interior_stops(geo, interior, edge) {
        g.add_color_stop_rgba(at, 0.0, 0.0, 0.0, a);
    }
    let _ = cr.set_source(&g);
    let _ = cr.paint();
    fill_shape(cr, FR_PANEL, &|x, y| f.p(x, y), panel.matrix(), &P_PANEL);
    let _ = cr.restore();
    if backing == Backing::Opaque {
        // the seam between the plate's bottom edge (local y -283.95) and the top strip (-283.1) is a joint, not a gap
        // 1 px more into the plate and the strip: two abutting antialiased edges would leave a faint seam
        let (a, b) = (f.t(-223.55, -283.95), f.t(217.1, -283.1));
        cr.rectangle(a.0, a.1 - 1.0, b.0 - a.0, b.1 - a.1 + 2.0);
        draw::set_source(cr, hex(0x000000), 1.0);
        let _ = cr.fill();
    }
    fill_piece(cr, FR_STRIP_TOP, &|x, y| f.t(x, y), top.matrix(), &P_STRIP_TOP, backing);
    fill_piece(cr, FR_STRIP_BOT, &|x, y| f.b(x, y), bot.matrix(), &P_STRIP_BOT, backing);
    fill_piece(cr, FR_PLATE, &|x, y| f.t(x, y), top.matrix(), &P_PLATE, backing);
    fill_piece(cr, FR_BAR, &|x, y| f.b(x, y), bot.matrix(), &P_BAR, backing);
    // the 1 px outlines straddle the piece's edge: their ground is a black line of the same width
    let (on_top, on_bot) = (|x: f64, y: f64| f.t(x, y), |x: f64, y: f64| f.b(x, y));
    for (d, map) in [(FR_LINE[0], &on_top as &dyn Fn(f64, f64) -> (f64, f64)), (FR_LINE[1], &on_bot)] {
        if backing == Backing::Opaque {
            stroke_shape(cr, d, map, 0x000000, 1.0, 1.0);
        }
        stroke_shape(cr, d, map, 0x37a3d0, 0.7019608, 1.0);
    }
    // the two lit halves lie inside the bar, whose ground is already down (a second one would blacken the outline); the
    // right half's horizontal gradient moves with it
    let bot_right = Aff { tx: bot.tx + geo.extra, ..bot };
    fill_shape(cr, FR_BAR_R, &|x, y| f.b(x, y), bot_right.matrix(), &P_BAR_R);
    fill_shape(cr, FR_BAR_L, &|x, y| f.b(x, y), bot.matrix(), &P_BAR_L);
}

// --- the side rails: shape 47 (sprite 48 turned upright: its x axis runs down the screen) -------------------------------
const RAIL_CAP: &str = "M-104.15 -7.9 L-104.15 1.35 -110.3 1.35 -110.3 -7.9 -104.15 -7.9 M-110.3 4.85 L-110.3 4.35 -104.15 4.35 -104.15 4.85 -110.3 4.85";
const RAIL_EDGE: &str = "M6.85 -11.55 L449.7 -11.45 449.7 -9.9 6.85 -10.0 6.85 -11.55";
const RAIL_FACE: &str = "M456.25 5.55 L-102.6 5.4 -102.6 3.85 456.25 4.0 456.25 5.55 M456.25 1.5 L-102.6 1.35 -102.6 -7.85 456.25 -7.7 456.25 1.5";

/// One rail (stage x 405.4 and 857.9, y 55.4..581.4 in the game): its top at `top`, `len` long, across 17.1 x K. The
/// gradient of the game starts at 2.5 % of the length and fades out at 54 % of it.
fn draw_rail(cr: &Context, k: f64, x: f64, top: f64, len: f64, backing: Backing) {
    let wy = Warp { c0: -110.3, c1: 456.25, lo: -104.15, hi: 456.25, s0: top, s1: top + len, u: k * 0.9285 };
    let map = move |lx: f64, ly: f64| (x + k * (ly + 11.55), wy.at(lx));
    if backing == Backing::Opaque {
        // the whole rail (17.1 x K across): its own thin gaps between edge and face show the game's black backdrop too
        cr.rectangle(x, top, 17.1 * k, len);
        draw::set_source(cr, hex(0x000000), 1.0);
        let _ = cr.fill();
    }
    trace(cr, RAIL_CAP, &map);
    draw::set_source(cr, hex(0x93bcbc), 1.0);
    cr.set_fill_rule(FillRule::EvenOdd);
    let _ = cr.fill();
    let ramp = |a: u32, b: u32, alpha_end: f64| {
        let g = LinearGradient::new(0.0, top + 0.0247 * len, 0.0, top + 0.542 * len);
        g.add_color_stop_rgba(0.0, hex(a).0 as f64 / 255.0, hex(a).1 as f64 / 255.0, hex(a).2 as f64 / 255.0, 1.0);
        g.add_color_stop_rgba(1.0, hex(b).0 as f64 / 255.0, hex(b).1 as f64 / 255.0, hex(b).2 as f64 / 255.0, alpha_end);
        g
    };
    ground_shape(cr, RAIL_EDGE, &map, backing);
    trace(cr, RAIL_EDGE, &map);
    let _ = cr.set_source(&ramp(0x1d4074, 0x1a4077, 0.21176471));
    let _ = cr.fill();
    ground_shape(cr, RAIL_FACE, &map, backing);
    trace(cr, RAIL_FACE, &map);
    let _ = cr.set_source(&ramp(0x1b5b76, 0x1a405e, 0.42352942));
    let _ = cr.fill();
}

fn draw_rails(cr: &Context, layout: &Layout, backing: Backing) {
    for r in layout.rails() {
        draw_rail(cr, layout.geo.k, r.x, r.y, r.h, backing);
    }
}

// --- the cards: PC_Loot sprite 42 (normal = shape 40, selected = shape 41, hover = shape 38) ---------------------------------
/// What differs between the card shapes: the local extent, where the body ends and the tab begins, the two shapes with
/// their gradients, and an optional outline.
struct CardArt {
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
    body_end: f64,
    body: &'static str,
    tab: &'static str,
    body_p: Paint,
    tab_p: Paint,
    /// (path, #rrggbb, alpha, hairline)
    outline: Option<(&'static str, u32, f64, bool)>,
}

const CARD_NORMAL_BODY: [Stop; 2] = [stop(INNER, 0x174868, 0.5019608), stop(1.0, 0x226e8f, 0.57254905)];
const CARD_NORMAL_TAB: [Stop; 2] = [stop(INNER, 0x246997, 0.5019608), stop(1.0, 0x84c6e1, 0.57254905)];
const CARD_SEL_BODY: [Stop; 2] = [stop(INNER, 0x2c82ba, 0.5019608), stop(1.0, 0x53afd7, 0.57254905)];
const CARD_HOVER_BODY: [Stop; 2] = [stop(INNER, 0x753002, 0.5019608), stop(1.0, 0xdc671b, 0.57254905)];
const CARD_HOVER_TAB: [Stop; 2] = [stop(INNER, 0xff9142, 0.3529412), stop(1.0, 0xfe944e, 0.7137255)];

/// Normal (idle) card.
const CARD_NORMAL: CardArt = CardArt {
    x0: -167.75,
    x1: 247.65,
    y0: -51.55,
    y1: 54.1,
    body_end: 224.3,
    body: "M224.3 -51.5 L224.3 -48.45 239.3 -41.35 239.3 44.1 224.3 50.85 224.3 54.1 -151.85 54.05 -167.75 38.15 -167.75 -51.55 224.3 -51.5",
    tab: "M224.3 54.1 L224.3 50.85 239.3 44.1 239.3 -41.35 224.3 -48.45 224.3 -51.5 247.65 -51.5 247.65 54.1 224.3 54.1",
    body_p: Paint { ramp: Ramp::Radial, m: [0.67387, 0.0, 0.0, 0.04648, 6.65, 0.0], stops: &CARD_NORMAL_BODY },
    tab_p: Paint { ramp: Ramp::Radial, m: [0.0, -0.04504, 0.90215, 0.0, -86.5, 0.0], stops: &CARD_NORMAL_TAB },
    outline: None,
};

/// Selected card (the game's ActivateDataBlock), with its hairline #93c4e3.
const CARD_SELECTED: CardArt = CardArt {
    x0: -167.75,
    x1: 248.05,
    y0: -51.55,
    y1: 54.2,
    body_end: 205.1,
    body: "M205.1 -51.5 L205.1 -48.45 220.1 -41.35 220.1 44.2 205.1 50.95 205.1 54.2 -151.85 54.15 -167.75 38.25 -167.75 -51.55 205.1 -51.5",
    tab: "M205.1 54.2 L205.1 50.95 220.1 44.2 220.1 -41.35 205.1 -48.45 205.1 -51.5 248.05 -51.5 248.05 54.2 205.1 54.2",
    body_p: Paint { ramp: Ramp::Radial, m: [0.6256, 0.0, 0.0, 0.0524, 6.7, 0.0], stops: &CARD_SEL_BODY },
    tab_p: Paint { ramp: Ramp::Radial, m: [0.0, -0.0423, 0.8471, 0.0, 6.7, 0.0], stops: &CARD_NORMAL_TAB },
    outline: Some(("M205.1 54.2 L248.05 54.2 248.05 -51.5 205.15 -51.5 M205.1 -51.5 L-167.75 -51.55 -167.75 38.25 -151.85 54.15 205.1 54.2", 0x93c4e3, 1.0, true)),
};

/// Hover card (the "opened" frame), with its 1 px #ff9142 a0.5 outline.
const CARD_HOVER: CardArt = CardArt {
    x0: -167.55,
    x1: 247.85,
    y0: -51.55,
    y1: 54.0,
    body_end: 206.5,
    body: "M206.5 -51.5 L206.5 -48.45 221.5 -41.35 221.5 44.0 206.5 50.75 206.5 54.0 -151.65 53.95 -167.55 38.05 -167.55 -51.55 206.5 -51.5",
    tab: "M206.5 54.0 L206.5 50.75 221.5 44.0 221.5 -41.35 206.5 -48.45 206.5 -51.5 247.85 -51.5 247.85 54.0 206.5 54.0",
    body_p: Paint { ramp: Ramp::Radial, m: [0.62558, 0.0, 0.0, 0.05235, 5.55, 1.1], stops: &CARD_HOVER_BODY },
    tab_p: Paint { ramp: Ramp::Radial, m: [0.0, -0.0423, 0.84714, 0.0, -43.25, 1.1], stops: &CARD_HOVER_TAB },
    outline: Some((
        "M206.5 54.0 L206.5 50.75 221.5 44.0 221.5 -41.35 206.5 -48.45 206.5 -51.5 -167.55 -51.55 -167.55 38.05 -151.65 53.95 206.5 54.0 247.85 54.0 247.85 -51.5 206.5 -51.5",
        0xff9142,
        0.5019608,
        false,
    )),
};

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Idle,
    Hover,
    Selected,
}

fn look_of(state: State) -> Look {
    if state.pressed {
        Look::Selected
    } else if state.hovered {
        Look::Hover
    } else if state.selected {
        Look::Selected
    } else {
        Look::Idle
    }
}

/// The size unit of a card's chamfers and tab: the game's (K) scaled with the card's height, and kept small enough
/// that the tab never takes more than 30 % of a narrow card.
fn card_u(r: Rect) -> f64 {
    (r.h / 105.65).min(0.3 * r.w / 43.0)
}

/// One of the game's cards drawn into `r`: the body (left, chamfered at the lower left) and the tab (right, with the
/// notched inner edge), their radial gradients laid over the whole card, then the outline if the state has one.
fn paint_card(cr: &Context, r: Rect, art: &CardArt, u: f64) {
    let wx = Warp { c0: art.x0, c1: art.x1, lo: art.x0 + 16.1, hi: art.body_end, s0: r.x, s1: r.x + r.w, u };
    let wy = Warp { c0: art.y0, c1: art.y1, lo: -41.35, hi: 38.0, s0: r.y, s1: r.y + r.h, u };
    let map = move |x: f64, y: f64| (wx.at(x), wy.at(y));
    let m = warp_aff(&wx, &wy).matrix();
    fill_shape(cr, art.body, &map, m, &art.body_p);
    fill_shape(cr, art.tab, &map, m, &art.tab_p);
    if let Some((d, rgb, alpha, hairline)) = art.outline {
        stroke_shape(cr, d, &map, rgb, alpha, if hairline { 1.0 } else { u.max(1.0) });
    }
}

fn card_art(look: Look) -> &'static CardArt {
    match look {
        Look::Idle => &CARD_NORMAL,
        Look::Hover => &CARD_HOVER,
        Look::Selected => &CARD_SELECTED,
    }
}

fn card_text(look: Look) -> Rgb {
    match look {
        Look::Idle => TEXT_CARD_IDLE,
        Look::Hover => TEXT_HOVER,
        Look::Selected => TEXT_SELECTED,
    }
}

/// The tiles' name colour: the card's, except idle, where the text sits on the dark plate and needs no bump.
fn tile_text(look: Look) -> Rgb {
    if look == Look::Idle { TEXT_NORMAL } else { card_text(look) }
}

// --- the buttons: PC_Loot sprite 72 (base shape 56, hairline 57, body + caps) -------------------------------------------------
/// What differs between the button states: where the end caps stop (local x), the hairline colour, the body shape and
/// gradient, and the two cap shapes with theirs.
struct BtnArt {
    lo: f64,
    hi: f64,
    hair: u32,
    body: &'static str,
    body_p: Paint,
    cap_l: &'static str,
    cap_r: &'static str,
    cap_lp: Paint,
    cap_rp: Paint,
}

const BTN_BODY: &str = "M230.65 1.2 L242.15 4.0 242.15 24.25 230.65 26.9 230.65 28.15 -54.55 28.15 -54.55 26.95 -66.0 24.2 -66.0 3.9 -54.55 1.3 -54.55 0.0 230.65 0.0 230.65 1.2";
const BTN_CAP_L: &str = "M-54.55 1.3 L-66.0 3.9 -66.0 12.8 -66.0 18.6 -66.0 24.2 -54.55 26.95 -54.55 28.15 -72.4 28.15 -72.4 0.0 -54.55 0.0 -54.55 1.3";
const BTN_CAP_R: &str = "M248.55 28.15 L230.65 28.15 230.65 26.9 242.15 24.25 242.15 4.0 230.65 1.2 230.65 0.0 248.55 0.0 248.55 28.15";
const BTN_HOVER_BODY: &str = "M-60.0 3.9 L-60.0 24.2 -48.55 26.95 -48.55 28.15 227.65 28.15 227.65 26.9 239.15 24.25 239.15 4.0 227.65 1.2 227.65 0.0 -48.55 0.0 -48.55 1.3 -60.0 3.9";
const BTN_HOVER_CAP_L: &str = "M-48.55 26.95 L-48.55 28.15 -72.4 28.15 -72.4 0.0 -48.55 0.0 -48.55 1.3 -60.0 3.9 -60.0 24.2 -48.55 26.95";
const BTN_HOVER_CAP_R: &str = "M248.55 28.15 L227.65 28.15 227.65 26.9 239.15 24.25 239.15 4.0 227.65 1.2 227.65 0.0 248.55 0.0 248.55 28.15";

const BTN_BODY_NORMAL: [Stop; 2] = [stop(INNER, 0x184867, 0.6117647), stop(1.0, 0x2e95c0, 0.57254905)];
const BTN_CAP_NORMAL: [Stop; 2] = [stop(INNER, 0x246997, 1.0), stop(1.0, 0x84c6e1, 1.0)];
const BTN_BODY_HOVER: [Stop; 2] = [stop(INNER, 0xba4a01, 0.3529412), stop(1.0, 0xfe944e, 0.7137255)];
const BTN_CAP_HOVER: [Stop; 2] = [stop(INNER, 0xba4a01, 1.0), stop(1.0, 0xfe944e, 1.0)];
const BTN_BODY_SEL: [Stop; 2] = [stop(INNER, 0x447c86, 0.6117647), stop(1.0, 0x58bfd8, 0.57254905)];
const BTN_CAP_SEL: [Stop; 2] = [stop(INNER, 0x479bd1, 1.0), stop(1.0, 0xbcdfed, 1.0)];
const M_BODY: [f64; 6] = [1.01379, 0.0, 0.0, 0.01817, 61.35, 13.9];
const M_CAP_L: [f64; 6] = [0.0, 0.01761, -0.69099, 0.0, 220.3, 14.25];
const M_CAP_R: [f64; 6] = [0.0, -0.01761, 0.69099, 0.0, -44.15, 13.9];

const BTN_NORMAL: BtnArt = BtnArt {
    lo: -54.55,
    hi: 230.65,
    hair: 0x00ccff,
    body: BTN_BODY,
    body_p: Paint { ramp: Ramp::Radial, m: M_BODY, stops: &BTN_BODY_NORMAL },
    cap_l: BTN_CAP_L,
    cap_r: BTN_CAP_R,
    cap_lp: Paint { ramp: Ramp::Radial, m: M_CAP_L, stops: &BTN_CAP_NORMAL },
    cap_rp: Paint { ramp: Ramp::Radial, m: M_CAP_R, stops: &BTN_CAP_NORMAL },
};
/// Hover: the game's orange ("mouseOn" frame).
const BTN_HOVER: BtnArt = BtnArt {
    lo: -48.55,
    hi: 227.65,
    hair: 0xff9c5b,
    body: BTN_HOVER_BODY,
    body_p: Paint { ramp: Ramp::Radial, m: M_BODY, stops: &BTN_BODY_HOVER },
    cap_l: BTN_HOVER_CAP_L,
    cap_r: BTN_HOVER_CAP_R,
    cap_lp: Paint { ramp: Ramp::Radial, m: M_CAP_L, stops: &BTN_CAP_HOVER },
    cap_rp: Paint { ramp: Ramp::Radial, m: M_CAP_R, stops: &BTN_CAP_HOVER },
};
/// Selected ("selected" frame, the colour transform already applied): the current tab and a pressed button.
const BTN_SELECTED: BtnArt = BtnArt {
    lo: -54.55,
    hi: 230.65,
    hair: 0x66dffe,
    body: BTN_BODY,
    body_p: Paint { ramp: Ramp::Radial, m: M_BODY, stops: &BTN_BODY_SEL },
    cap_l: BTN_CAP_L,
    cap_r: BTN_CAP_R,
    cap_lp: Paint { ramp: Ramp::Radial, m: M_CAP_L, stops: &BTN_CAP_SEL },
    cap_rp: Paint { ramp: Ramp::Radial, m: M_CAP_R, stops: &BTN_CAP_SEL },
};

fn button_art(look: Look) -> &'static BtnArt {
    match look {
        Look::Idle => &BTN_NORMAL,
        Look::Hover => &BTN_HOVER,
        Look::Selected => &BTN_SELECTED,
    }
}

/// The button's outline (its trapezoid) as the current path.
fn trace_outline(cr: &Context, r: Rect, ends: Ends) {
    let c = layout::button_corners(r, ends);
    cr.new_path();
    cr.move_to(c[0].0, c[0].1);
    for p in &c[1..] {
        cr.line_to(p.0, p.1);
    }
    cr.close_path();
}

/// The light cap strip along a cut end's diagonal: a parallelogram `cw` wide (horizontally) from the top corner `top_x`
/// to the bottom corner `bot_x` of the outline, as the current path.
fn trace_strip(cr: &Context, r: Rect, top_x: f64, bot_x: f64, cw: f64) {
    cr.new_path();
    cr.move_to(top_x, r.y);
    cr.line_to(top_x + cw, r.y);
    cr.line_to(bot_x + cw, r.bottom());
    cr.line_to(bot_x, r.bottom());
    cr.close_path();
}

/// `paint_button` with the end caps' size unit given (the session / power buttons use slimmer caps than their height implies).
/// A cut end (`ends`) has no straight cap: its light strip, `cw` px wide (horizontally), follows the 45 degree diagonal.
fn paint_button_u(cr: &Context, r: Rect, art: &BtnArt, u: f64, ends: Ends, cw: f64) {
    let wx = Warp { c0: -72.45, c1: 248.6, lo: art.lo, hi: art.hi, s0: r.x, s1: r.x + r.w, u };
    let wy = Warp { c0: 0.0, c1: 28.15, lo: 0.0, hi: 28.15, s0: r.y, s1: r.y + r.h, u: r.h / 28.15 };
    let map = move |x: f64, y: f64| (wx.at(x), wy.at(y));
    let m = warp_aff(&wx, &wy).matrix();
    trace_outline(cr, r, ends);
    draw::set_source(cr, hex(0x333333), 1.0);
    let _ = cr.fill_preserve();
    draw::set_source(cr, hex(0xcccccc), 0.9019608);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
    trace_outline(cr, r, ends);
    draw::set_source(cr, hex(art.hair), 1.0);
    cr.set_line_width(1.0);
    cr.set_line_join(LineJoin::Round);
    let _ = cr.stroke();
    // body and caps, clipped to the trapezoid (the body's straight left / right end is cut away where the end is cut)
    let _ = cr.save();
    trace_outline(cr, r, ends);
    cr.clip();
    fill_shape(cr, art.body, &map, m, &art.body_p);
    let corners = layout::button_corners(r, ends);
    if ends == Ends::Left {
        trace_strip(cr, r, corners[0].0, corners[3].0, cw);
        set_paint(cr, &art.cap_lp, m);
        let _ = cr.fill();
    } else {
        fill_shape(cr, art.cap_l, &map, m, &art.cap_lp);
    }
    if ends == Ends::Right {
        trace_strip(cr, r, corners[1].0 - cw, corners[2].0 - cw, cw);
        set_paint(cr, &art.cap_rp, m);
        let _ = cr.fill();
    } else {
        fill_shape(cr, art.cap_r, &map, m, &art.cap_rp);
    }
    let _ = cr.restore();
}

/// How far content moves from the middle of the rectangle to the middle of the visible body at mid-height: the diagonal
/// is half the cut in from the end there, so the body's middle moves by a quarter of the cut (right when the left end is
/// cut, left when the right end is). Half the cut would push a wide label into the straight cap.
fn body_shift(r: Rect, ends: Ends) -> f64 {
    let cut = r.h.min(r.w);
    match ends {
        Ends::Left => cut / 4.0,
        Ends::Right => -cut / 4.0,
        Ends::Straight => 0.0,
    }
}

// The session / power buttons' measures (logical px at s = 1; multiplied by `g.s`). The icon is Kirigami's smallMedium, 22 px
// (`ICON_POWER`), and does not scale.
/// The gap between the icon and the label.
const PWR_ICON_GAP: f64 = 5.0;
/// Free space kept between the content and each end cap.
const PWR_PAD: f64 = 3.0;
/// The end caps' size unit (the game's would be 1.43 at this height; Biomass is a wide face and the labels need the room).
const PWR_CAP_U: f64 = 1.1;
/// The light strip along a cut end of a power button (the classic sprites' is about a third of the height).
const PWR_STRIP_W: f64 = 13.0;
/// The game's inactive button is drawn at this alpha (Hibernate when the machine cannot hibernate).
const DISABLED_ALPHA: f64 = 0.398;

/// Width left for the label of a button `r`: between the end caps (17.9 local px x the cap unit), less the icon and its gap,
/// and less half the cut of the cut-end buttons (a content block shifted a quarter of the cut loses half of it).
fn power_room(g: &Geo, r: Rect, ends: Ends) -> f64 {
    let (cap, strip) = (17.9 * PWR_CAP_U * g.s, PWR_STRIP_W * g.s);
    // a cut end: the diagonal is half the cut in at mid-height, then the strip, instead of a straight cap
    let angled = if ends == Ends::Straight { 0.0 } else { r.h.min(r.w) / 2.0 + strip - cap };
    r.w - 2.0 * (cap + PWR_PAD * g.s) - g.icon_power() - PWR_ICON_GAP * g.s - angled
}

/// The label size of every session / power button: Kickoff's LeaveButtons use the default font, so that (never grown),
/// shrunk so the widest label of `POWER`, with its icon, fits between the end caps. `width_of(text, size)` measures text.
pub fn power_label_px(g: &Geo, width_of: &dyn Fn(&str, f64) -> f64) -> f64 {
    let r = g.power_rect(0);
    // each label against the room its own button has (a cut-end button has less), the tightest one decides
    let tightest = layout::POWER
        .iter()
        .enumerate()
        .map(|(i, b)| power_room(g, r, layout::power_ends(i)) / (width_of(b.label, 100.0) / 100.0))
        .fold(f64::INFINITY, f64::min);
    // 2 % slack: text widths are not exactly linear in the size (hinting)
    g.m.font_px.min(0.98 * tightest)
}

/// One session / power button: the game's button art, the icon at the left of the label, the pair centred. A disabled
/// button is drawn idle at the game's inactive alpha.
#[allow(clippy::too_many_arguments)]
fn draw_power_button(cr: &Context, g: &Geo, r: Rect, ends: Ends, b: &layout::PowerButton, icons: &Icons, fonts: &Fonts, scale: f64, look: Look, enabled: bool, px: f64) {
    let look = if enabled { look } else { Look::Idle };
    if !enabled {
        cr.push_group();
    }
    paint_button_u(cr, r, button_art(look), PWR_CAP_U * g.s, ends, PWR_STRIP_W * g.s);
    // body face (Tigensu, the game's AeroLight): narrow enough for Kickoff's default-font size (owner's choice; the
    // wide Biomass title face only fitted at ~10.8 px)
    let text_w = draw::measure_text_width(cr, b.label, &fonts.body, px);
    let gap = PWR_ICON_GAP * g.s;
    let icon_px = g.icon_power();
    let left = r.cx() + body_shift(r, ends) - (icon_px + gap + text_w) / 2.0;
    let icon_rect = Rect::new(left, r.cy() - icon_px / 2.0, icon_px, icon_px);
    if let Some(pixbuf) = icons.named(b.icons, (icon_px * scale).round() as i32) {
        blit(cr, &pixbuf, icon_rect, scale);
    }
    let color = if look == Look::Idle { BTN_TEXT } else { BTN_TEXT_ON };
    text_cy(cr, b.label, icon_rect.right() + gap, r.cy(), px, Align::Left, &fonts.body, color);
    if !enabled {
        let _ = cr.pop_group_to_source();
        let _ = cr.paint_with_alpha(DISABLED_ALPHA);
    }
}

// --- the mode tabs: PC_Codex leftTab sprite 60 (normal = shape 43, hover = shape 49, selected = shape 59) -------------------------
/// The tab body, 260.95 x 41.15: the lead-in slant at the top left (27.15 x 27.15, 45 degrees) and, at the top right, a
/// 6.3 x 6.3 cut that steps the top edge down to y 6.3.
const TAB_BODY: &str = "M260.95 6.3 L260.95 41.15 0.0 41.15 0.0 27.15 27.15 0.0 208.9 0.0 215.2 6.3 260.95 6.3";
/// The bright cap along the slanted edge (normal and hover; the selected tab's is 14 wider).
const TAB_CAP: &str = "M0.0 41.15 L0.0 27.15 27.15 0.0 35.45 0.0 6.3 29.15 6.3 41.15 0.0 41.15";
const TAB_CAP_SEL: &str = "M0.0 41.15 L0.0 27.15 27.15 0.0 49.45 0.0 20.3 29.15 20.3 41.15 0.0 41.15";

const TAB_BODY_NORMAL: [Stop; 2] = [stop(0.0, 0x2e95c0, 0.57254905), stop(0.5176470588235295, 0x184867, 0.6117647)];
const TAB_CAP_NORMAL: [Stop; 3] = [stop(0.0, 0x246997, 1.0), stop(0.4588235294117647, 0x276b99, 1.0), stop(1.0, 0x84c6e1, 1.0)];
const TAB_BODY_HOVER: [Stop; 2] = [stop(0.0, 0xe6941a, 0.8901961), stop(1.0, 0x713006, 0.78039217)];
const TAB_CAP_HOVER: [Stop; 2] = [stop(0.0, 0xff9900, 1.0), stop(0.663, 0xfedc56, 1.0)];
const TAB_BODY_SEL: [Stop; 2] = [stop(0.0, 0x345d70, 1.0), stop(0.9921568627450981, 0x54899b, 1.0)];
const TAB_CAP_SEL_STOPS: [Stop; 2] = [stop(0.0, 0x54899b, 1.0), stop(1.0, 0x92b9c2, 1.0)];

/// (body, cap shape, cap paint) of a tab state.
fn tab_art(look: Look) -> (Paint, &'static str, Paint) {
    match look {
        Look::Idle => (
            Paint { ramp: Ramp::Linear, m: [0.3298, 0.0, 0.0, 0.0251, 268.85, 27.85], stops: &TAB_BODY_NORMAL },
            TAB_CAP,
            Paint { ramp: Ramp::Radial, m: [0.3598, 0.0, 0.0, 0.0251, 105.1, 21.05], stops: &TAB_CAP_NORMAL },
        ),
        Look::Hover => (
            Paint { ramp: Ramp::Linear, m: [0.1398, 0.0, 0.0, 0.0251, 141.95, 31.55], stops: &TAB_BODY_HOVER },
            TAB_CAP,
            Paint { ramp: Ramp::Radial, m: [0.53178, 0.0, 0.0, 0.03705, 173.1, 20.75], stops: &TAB_CAP_HOVER },
        ),
        Look::Selected => (
            Paint { ramp: Ramp::Linear, m: [0.2077, 0.0, 0.0, 0.0251, 61.75, 23.55], stops: &TAB_BODY_SEL },
            TAB_CAP_SEL,
            Paint { ramp: Ramp::Radial, m: [0.2017, 0.0, 0.0, 0.0274, 120.9, 21.0], stops: &TAB_CAP_SEL_STOPS },
        ),
    }
}

/// The map of a tab's local space (260.95 x 41.15) into `r`: the fixed pieces (the cap, local x 0..49.45, and the step,
/// 208.9..215.2) keep the game's size x `r.h / 41.15`; the stretches 49.45..208.9 and 215.2..260.95 take up the rest.
fn tab_map(r: Rect) -> impl Fn(f64, f64) -> (f64, f64) {
    let u = r.h / 41.15;
    let flex = (r.w - (49.45 + 6.3) * u) / (208.9 - 49.45 + 260.95 - 215.2);
    move |x: f64, y: f64| {
        let sx = if x <= 49.45 {
            x * u
        } else if x <= 208.9 {
            49.45 * u + (x - 49.45) * flex
        } else if x <= 215.2 {
            49.45 * u + (208.9 - 49.45) * flex + (x - 208.9) * u
        } else {
            49.45 * u + (208.9 - 49.45) * flex + 6.3 * u + (x - 215.2) * flex
        };
        (r.x + sx, r.y + y * u)
    }
}

/// One of the game's Codex tabs into `r`: the slant, the top-right step and the cap keep the game's size x `r.h / 41.15`
/// (so the 45 degree cuts stay 45 degrees); the two plain stretches of the top edge take up the rest of the width.
fn paint_tab(cr: &Context, r: Rect, look: Look, backing: Backing) {
    let u = r.h / 41.15;
    let map = tab_map(r);
    let to_sheet = Aff { sx: r.w / 260.95, sy: u, tx: r.x, ty: r.y }.matrix();
    let (body_p, cap, cap_p) = tab_art(look);
    fill_piece(cr, TAB_BODY, &map, to_sheet, &body_p, backing);
    fill_piece(cr, cap, &map, to_sheet, &cap_p, backing);
}

// --- the back / return button: PCOptions sprite 187 (body morph 178, cap morph 179, glyph 180 in sprite 181) -----------------
// Local space of the button: 79.9 x 26.9 px, origin at the top-left of the body (twips / 20 of ffdec's XML export). Normal =
// the start of the morphs; hover = their end (the same values as the mouseOn frame's shapes 182 / 183 and MainMenu's btnBack
// 122 / 123); pressed = the "selected" frame (shapes 185 / 186, start). The body's lower-left corner is cut 27 x 26.9 at
// 45 degrees; the cap is the light strip along that diagonal, with a notch.
const BACK_BODY: &str = "M0.0 0.0 L79.85 0.0 79.9 26.9 27.0 26.9 0.0 0.0";
const BACK_CAP: &str = "M0.0 0.0 L8.0 0.0 29.0 20.9 35.0 20.9 41.0 26.9 27.0 26.9 0.0 0.0";
/// The cap of the hover and pressed frames (9 px wider at the top).
const BACK_CAP_WIDE: &str = "M0.0 0.0 L17.0 0.0 38.0 20.9 43.95 20.9 50.0 26.9 27.0 26.9 0.0 0.0";
/// Glyph 180, the return arrow, in its own local space; it sits in the button at the matrix below.
const BACK_GLYPH: &str = "M104.3 19.15 L104.3 24.75 102.5 24.75 102.5 19.15 104.3 19.15 M96.7 6.95 L96.7 4.3 104.0 9.9 96.65 15.2 96.7 12.55 88.65 12.55 Q87.3 12.55 87.3 13.4 L87.25 18.3 Q87.25 19.15 88.6 19.15 L95.35 19.15 95.35 24.75 88.6 24.75 Q81.35 24.75 81.35 18.9 L81.4 12.8 Q81.4 6.95 88.65 6.95 L96.7 6.95 M100.9 19.15 L100.9 24.75 96.8 24.75 96.8 19.15 100.9 19.15";
const BACK_GLYPH_LINE: &str = "M96.7 12.55 L96.65 15.2 104.0 9.9 96.7 4.3 96.7 6.95";
/// Sprite 181's placement in sprite 187: scale (-1, -0.9981384), translate (149.75, 28.15) (a half turn).
const BACK_GLYPH_AT: [f64; 4] = [-1.0, -0.9981384, 149.75, 28.15];

const BACK_BODY_NORMAL: [Stop; 2] = [stop(0.0, 0x184867, 0.8509804), stop(1.0, 0x257a9e, 0.6509804)];
const BACK_BODY_HOVER: [Stop; 2] = [stop(0.0, 0x713006, 0.78039217), stop(1.0, 0xe6941a, 0.8901961)];
const BACK_BODY_PRESSED: [Stop; 2] = [stop(0.0, 0x669daa, 1.0), stop(1.0, 0x345d70, 1.0)];
const BACK_CAP_NORMAL: [Stop; 3] = [stop(0.0, 0x246997, 1.0), stop(0.32156864, 0x276b99, 1.0), stop(1.0, 0x84c6e1, 1.0)];
const BACK_CAP_HOVER: [Stop; 3] = [stop(0.41568628, 0xff9b03, 1.0), stop(0.8862745, 0xfedc56, 1.0), stop(0.8862745, 0xfedc56, 1.0)];
const BACK_CAP_PRESSED: [Stop; 3] = [stop(0.0, 0x54899b, 1.0), stop(1.0, 0x92b9c2, 1.0), stop(1.0, 0x92b9c2, 1.0)];

/// (body paint, cap shape, cap paint, glyph colour) of a state. The glyph's colour transform is white in the other two.
fn back_art(look: Look) -> (Paint, &'static str, Paint, u32) {
    match look {
        Look::Idle => (
            Paint { ramp: Ramp::Linear, m: [-0.08770752, 0.0, 0.0, 0.016418457, 94.3, 12.0], stops: &BACK_BODY_NORMAL },
            BACK_CAP,
            Paint { ramp: Ramp::Focal(0.05078125), m: [-0.19616699, 0.0, 0.0, 0.016616821, 91.0, 13.05], stops: &BACK_CAP_NORMAL },
            0xccffff,
        ),
        Look::Hover => (
            Paint { ramp: Ramp::Linear, m: [-0.14068604, 0.0, 0.0, 0.016418457, 93.85, 12.3], stops: &BACK_BODY_HOVER },
            BACK_CAP_WIDE,
            Paint { ramp: Ramp::Focal(0.0), m: [-0.19616699, 0.0, 0.0, 0.016616821, 96.85, 13.55], stops: &BACK_CAP_HOVER },
            0xffffff,
        ),
        Look::Selected => (
            Paint { ramp: Ramp::Linear, m: [-0.065979004, 0.0, 0.0, -0.016418457, 15.4, 23.45], stops: &BACK_BODY_PRESSED },
            BACK_CAP_WIDE,
            Paint { ramp: Ramp::Focal(0.0), m: [-0.19630432, 0.0, 0.0, 0.016616821, 96.95, 13.55], stops: &BACK_CAP_PRESSED },
            0xffffff,
        ),
    }
}

/// The game's back button drawn into `r` (79.9 : 26.9), body, cap, then the return arrow.
fn paint_back_button(cr: &Context, r: Rect, look: Look, backing: Backing) {
    let s = r.w / 79.9;
    let local = Aff { sx: s, sy: s, tx: r.x, ty: r.y };
    let map = move |x: f64, y: f64| local.pt(x, y);
    let m = local.matrix();
    let (body_p, cap, cap_p, glyph) = back_art(look);
    fill_piece(cr, BACK_BODY, &map, m, &body_p, backing);
    fill_piece(cr, cap, &map, m, &cap_p, backing);
    let g = BACK_GLYPH_AT;
    let gmap = move |x: f64, y: f64| local.pt(g[2] + g[0] * x, g[3] + g[1] * y);
    trace(cr, BACK_GLYPH, &gmap);
    draw::set_source(cr, hex(glyph), 1.0);
    cr.set_fill_rule(FillRule::EvenOdd);
    let _ = cr.fill();
    stroke_shape(cr, BACK_GLYPH_LINE, &gmap, glyph, 1.0, 1.0 * s);
}

// --- the omni-gel emblem: shape 54 (ValueIcon sprite 55, drawn at 0.598) -----------------------------------------------------
const EMBLEM_FILL1: &str = "M-15.95 10.4 L-16.7 11.4 -19.25 15.05 Q-20.1 16.3 -20.65 16.5 -21.3 16.65 -21.9 16.2 L-22.25 15.75 Q-27.25 8.85 -27.25 -0.1 -27.25 -11.35 -19.35 -19.4 -12.85 -25.8 -4.3 -27.0 L-3.65 -27.1 -2.55 -26.45 Q-2.25 -25.9 -2.6 -24.4 L-3.35 -20.0 -3.5 -18.9 Q-9.2 -17.95 -13.55 -13.65 -19.1 -8.0 -19.05 -0.1 -19.1 5.8 -15.95 10.4 M3.75 -18.85 L3.6 -20.0 2.8 -24.4 Q2.45 -25.9 2.8 -26.45 L3.8 -27.1 4.1 -27.05 Q12.7 -25.85 19.15 -19.4 27.2 -11.35 27.25 -0.1 27.2 8.9 22.05 15.8 L21.5 16.45 20.3 16.7 Q19.65 16.55 18.85 15.25 L16.3 11.6 15.7 10.75 Q19.1 6.0 19.1 -0.1 19.1 -8.0 13.45 -13.65 9.25 -17.85 3.75 -18.85 M10.5 15.85 L11.4 16.5 15.05 19.05 Q16.3 19.9 16.5 20.5 16.65 21.1 16.2 21.7 L16.1 21.8 Q9.15 27.15 0.0 27.15 -8.8 27.15 -15.65 22.25 L-16.6 21.5 Q-17.05 20.85 -16.9 20.3 -16.75 19.65 -15.4 18.85 L-11.75 16.3 -10.85 15.6 Q-6.1 18.95 0.0 18.95 5.9 18.95 10.5 15.85";
const EMBLEM_FILL2: &str = "M-3.5 -18.9 L-3.75 -14.25 Q-3.7 -11.4 -2.2 -10.3 -1.2 -9.55 -0.25 -9.45 L0.1 -9.45 0.45 -9.45 Q1.4 -9.55 2.45 -10.3 3.9 -11.4 3.95 -14.25 L3.75 -18.85 Q9.25 -17.85 13.45 -13.65 19.1 -8.0 19.1 -0.1 19.1 6.0 15.7 10.75 L12.5 7.25 Q10.4 5.25 8.65 5.55 7.35 5.75 6.6 6.35 L6.35 6.55 6.1 6.8 Q5.5 7.55 5.35 8.85 5.05 10.6 7.05 12.7 L10.5 15.85 Q5.9 18.95 0.0 18.95 -6.1 18.95 -10.85 15.6 L-7.45 12.5 Q-5.45 10.4 -5.7 8.65 -5.95 7.35 -6.5 6.6 L-6.75 6.35 -7.0 6.1 Q-7.75 5.5 -9.0 5.35 -10.8 5.05 -12.9 7.05 L-15.95 10.4 Q-19.1 5.8 -19.05 -0.1 -19.1 -8.0 -13.55 -13.65 -9.2 -17.95 -3.5 -18.9 M0.0 -4.7 Q-1.9 -4.75 -3.25 -3.4 -4.6 -2.05 -4.55 -0.15 -4.6 1.75 -3.25 3.1 -1.9 4.45 0.0 4.45 1.9 4.45 3.25 3.1 4.6 1.75 4.6 -0.15 4.6 -2.05 3.25 -3.4 1.9 -4.75 0.0 -4.7";
const EMBLEM_LINE: &str = "M-15.95 10.4 L-16.7 11.4 -19.25 15.05 Q-20.1 16.3 -20.65 16.5 -21.3 16.65 -21.9 16.2 L-22.25 15.75 Q-27.25 8.85 -27.25 -0.1 -27.25 -11.35 -19.35 -19.4 -12.85 -25.8 -4.3 -27.0 L-3.65 -27.1 -2.55 -26.45 Q-2.25 -25.9 -2.6 -24.4 L-3.35 -20.0 -3.5 -18.9 -3.75 -14.25 Q-3.7 -11.4 -2.2 -10.3 -1.2 -9.55 -0.25 -9.45 L0.1 -9.45 0.45 -9.45 Q1.4 -9.55 2.45 -10.3 3.9 -11.4 3.95 -14.25 L3.75 -18.85 3.6 -20.0 2.8 -24.4 Q2.45 -25.9 2.8 -26.45 L3.8 -27.1 4.1 -27.05 Q12.7 -25.85 19.15 -19.4 27.2 -11.35 27.25 -0.1 27.2 8.9 22.05 15.8 L21.5 16.45 20.3 16.7 Q19.65 16.55 18.85 15.25 L16.3 11.6 15.7 10.75 12.5 7.25 Q10.4 5.25 8.65 5.55 7.35 5.75 6.6 6.35 L6.35 6.55 6.1 6.8 Q5.5 7.55 5.35 8.85 5.05 10.6 7.05 12.7 L10.5 15.85 11.4 16.5 15.05 19.05 Q16.3 19.9 16.5 20.5 16.65 21.1 16.2 21.7 L16.1 21.8 Q9.15 27.15 0.0 27.15 -8.8 27.15 -15.65 22.25 L-16.6 21.5 Q-17.05 20.85 -16.9 20.3 -16.75 19.65 -15.4 18.85 L-11.75 16.3 -10.85 15.6 -7.45 12.5 Q-5.45 10.4 -5.7 8.65 -5.95 7.35 -6.5 6.6 L-6.75 6.35 -7.0 6.1 Q-7.75 5.5 -9.0 5.35 -10.8 5.05 -12.9 7.05 L-15.95 10.4 M0.0 -4.7 Q1.9 -4.75 3.25 -3.4 4.6 -2.05 4.6 -0.15 4.6 1.75 3.25 3.1 1.9 4.45 0.0 4.45 -1.9 4.45 -3.25 3.1 -4.6 1.75 -4.55 -0.15 -4.6 -2.05 -3.25 -3.4 -1.9 -4.75 0.0 -4.7 Z";

/// The emblem centred on (cx, cy): fill1 #99cccc a0.251, fill2 #99cccc a0.498, 2 px line #99cccc, all x 0.598 x K.
fn draw_emblem(cr: &Context, k: f64, cx: f64, cy: f64) {
    let s = 0.598 * k;
    let map = move |x: f64, y: f64| (cx + s * x, cy + s * y);
    cr.set_fill_rule(FillRule::EvenOdd);
    for (d, alpha) in [(EMBLEM_FILL1, 0.2509804), (EMBLEM_FILL2, 0.49803922)] {
        trace(cr, d, &map);
        draw::set_source(cr, hex(0x99cccc), alpha);
        let _ = cr.fill();
    }
    stroke_shape(cr, EMBLEM_LINE, &map, 0x99cccc, 1.0, 2.0 * s);
}

/// The emblem's colour on hover: the game's hover orange (the buttons' and the tabs' hover).
const EMBLEM_HOVER: u32 = 0xffbb8a;

/// The emblem centred on (cx, cy), turned by `angle` radians about its own centre: the context is moved to the centre
/// (`translate`), turned there (`rotate`), and the emblem drawn round the new origin, so it spins in place instead of
/// swinging round the sheet's corner. `hovered` draws it in the hover orange.
pub fn draw_emblem_turned(cr: &Context, k: f64, cx: f64, cy: f64, angle: f64, hovered: bool) {
    let _ = cr.save();
    cr.translate(cx, cy);
    if angle != 0.0 {
        cr.rotate(angle);
    }
    if hovered {
        // the same shape drawn into a group, then painted through in the hover colour
        cr.push_group();
        draw_emblem(cr, k, 0.0, 0.0);
        let mask = cr.pop_group().ok();
        if let Some(mask) = mask {
            draw::set_source(cr, hex(EMBLEM_HOVER), 1.0);
            let _ = cr.mask(&mask);
        }
    } else {
        draw_emblem(cr, k, 0.0, 0.0);
    }
    let _ = cr.restore();
}

// --- the scrollbar: sprite 31 (track = shape 17, up/down chevrons = shapes 18 and 22, thumb = shape 28) -------------------------
const SCROLL_TRACK: u32 = 0x36598d;
const SCROLL_THUMB: u32 = 0x66ccff;
const SCROLL_UP: &str = "M14.6 15.0 L7.4 8.65 0.0 15.45 0.0 6.7 7.4 0.0 14.6 6.25 14.6 15.0 M14.6 16.8 L14.6 25.55 7.4 19.2 0.0 26.0 0.0 17.25 7.4 10.55 14.6 16.8";
const SCROLL_DOWN: &str = "M14.65 10.5 L14.65 19.25 7.45 25.9 0.05 19.65 0.05 10.9 7.45 17.25 14.65 10.5 M14.65 8.7 L7.45 15.4 0.05 9.15 0.05 2.8 0.0 2.8 0.05 2.75 0.05 0.45 7.45 6.75 14.65 0.0 14.65 8.7";

/// The scrollbar at the right of the list (the game: x 844.6 for 12.4 px, from the card column's top to its bottom): the
/// up chevrons (12.4 x 25.5 stage px) on top, the pointed track, the down chevrons at the bottom, the thumb (15.4 wide, at
/// least 36.1 tall) on the track.
fn draw_scrollbar(cr: &Context, g: &Geo, view: Rect, scroll: f64, max: f64) {
    let k = g.k;
    let x = g.sx(844.6);
    let w = 12.4 * k;
    let arrow_h = 25.5 * k;
    draw::set_source(cr, hex(SCROLL_TRACK), 1.0);
    cr.set_fill_rule(FillRule::EvenOdd);
    let up_top = view.y - 0.4 * k;
    let (cw, cu, cd) = (14.6, 26.0, 25.9);
    trace(cr, SCROLL_UP, &|px, py| (x + px * w / cw, up_top + py * arrow_h / cu));
    let _ = cr.fill();
    let down_top = view.y + view.h + 0.1 * k - arrow_h;
    trace(cr, SCROLL_DOWN, &|px, py| (x + px * w / 14.65, down_top + py * arrow_h / cd));
    let _ = cr.fill();
    // the pointed track: 6.5 stage px tips, from 26.0 under the list's top to 27.8 above its bottom
    let (t0, t1) = (view.y + 26.0 * k, view.y + view.h - 27.8 * k);
    let tip = 6.5 * k;
    cr.new_path();
    cr.move_to(x + w, t0 + tip);
    cr.line_to(x + w, t1 - tip);
    cr.line_to(x + w / 2.0, t1);
    cr.line_to(x, t1 - tip);
    cr.line_to(x, t0 + tip);
    cr.line_to(x + w / 2.0, t0);
    cr.close_path();
    let _ = cr.fill();
    let track_h = t1 - t0;
    let thumb_h = (track_h * view.h / (view.h + max)).max(36.1 * k).min(track_h - 2.0 * tip);
    let thumb_y = t0 + tip + (track_h - 2.0 * tip - thumb_h) * (scroll / max);
    let tw = 15.4 * k;
    cr.rectangle(x + w / 2.0 - tw / 2.0, thumb_y, tw, thumb_h);
    draw::set_source(cr, hex(SCROLL_THUMB), 1.0);
    let _ = cr.fill();
}

// --- everything the drawing reads ------------------------------------------------------------------------------------------------
pub struct Ui {
    /// Every size, from the system's font settings (rebuilt when they change; s = 1 until the window sets it).
    pub geo: Geo,
    pub mode: Mode,
    pub data: Data,
    pub scroll: [f64; 3],
    pub hover: Option<Target>,
    pub pressed: Option<Target>,
    /// The text typed into the title plate and what it found.
    pub search: SearchState,
    /// login1's CanHibernate answered "yes" (the Hibernate button is drawn inactive otherwise).
    pub can_hibernate: bool,
    /// What is painted under the art pieces (from launcher.conf; see `Backing`).
    pub backing: Backing,
    /// What covers the whole window under everything (from launcher.conf; see `Backdrop`).
    pub backdrop: Backdrop,
    /// The power wheel's level, selection and aim (see `wheel.rs`; drawn when the layout has a wheel).
    pub wheel: wheel::State,
    /// How Amalgam matches plain words (the toggle at the right of the title plate; launcher.conf `amalgam_mode`).
    pub ams_mode: AmsMode,
    /// What is known of Amalgam's socket (Unavailable: the toggle is dimmed and the results say so).
    pub ams_status: AmsAvail,
    /// launcher.conf `krunner = fallback`: with Amalgam unavailable, KRunner's runners were asked instead.
    pub krunner_fallback: bool,
    /// launcher.conf `search_files` and `files_prefix`: whether Search looks for files without being asked (`scope`).
    pub file_search: FileSearch,
    /// The files-only pop-up (D-Bus `ShowFileSearch` / `ToggleFileSearch`): no tabs, pins, app results or wheel, and the
    /// sheet stays folded to the title/search bar until `search.query` has a character.
    pub files_only: bool,
    /// launcher.conf `filesearch_from`: the edge the files-only pop-up slides in from (`FilesFrom::Top` by default).
    pub files_from: FilesFrom,
    /// Each tab's sort order (launcher.conf `sort_*`; the bar's emblems change it), and the permutations the unfiltered
    /// Apps grid and recent files are shown through (`refresh_order`; an index of the list shown -> an index of the data).
    pub sorts: sort::Sorts,
    pub app_order: Vec<usize>,
    pub file_order: Vec<usize>,
    /// The two bar emblems' rotation (radians; 0 at rest): their spin (lib.rs `spin_tick`).
    pub emblem_angle: [f64; 2],
    /// The blinking text cursor's phase: drawn while true (lib.rs `restart_blink`; steady on while typing).
    pub caret_on: bool,
    /// A pin is being dragged to a new place: the sheet is drawn without the pins (the drag overlay draws them moving,
    /// `PinDragOverlay`).
    pub dragging_pins: bool,
}

impl Ui {
    pub fn new() -> Self {
        Self {
            geo: Geo::new(&layout::Metrics::reference()),
            mode: Mode::Search,
            data: Data::default(),
            scroll: [0.0; 3],
            hover: None,
            pressed: None,
            search: SearchState::default(),
            can_hibernate: true,
            backing: Backing::DEFAULT,
            backdrop: Backdrop::DEFAULT,
            wheel: wheel::State::default(),
            ams_mode: AmsMode::default(),
            ams_status: AmsAvail::default(),
            krunner_fallback: false,
            file_search: FileSearch::default(),
            files_only: false,
            files_from: FilesFrom::default(),
            sorts: sort::Sorts::default(),
            app_order: Vec::new(),
            file_order: Vec::new(),
            emblem_angle: [0.0; 2],
            caret_on: true,
            dragging_pins: false,
        }
    }

    /// The keys are on the pin row: Search with no results shown, the list has the focus and a pin is selected (Ctrl+arrows
    /// then move that pin, `search::reorder_nav`). The selected pin, if so.
    pub fn pin_row_selection(&self) -> Option<usize> {
        if self.mode != Mode::Search || self.results_active() || self.search.focus != search::Focus::List {
            return None;
        }
        match self.selected_target() {
            Some(Target::Pin(i)) => Some(i),
            _ => None,
        }
    }

    /// Recomputes the orders of the unfiltered Apps grid and recent files from `sorts` (cheap: a sort of a few hundred
    /// numbers), and tells the search state Search's results order (the other tabs' results stay best match first).
    pub fn refresh_order(&mut self) {
        let d = &self.data;
        let usage: Vec<f64> = (0..d.apps.len()).map(|i| d.app_usage.get(&d.app_id(i)).copied().unwrap_or(0.0)).collect();
        let installed: Vec<i64> = (0..d.apps.len()).map(|i| d.app_installed.get(i).copied().unwrap_or(0)).collect();
        self.app_order = sort::order_apps(self.sorts.apps, &usage, &installed);
        let names: Vec<&str> = d.files.iter().map(|c| c.name.as_str()).collect();
        let (when, size): (Vec<i64>, Vec<u64>) = (0..d.files.len()).map(|i| d.file_meta.get(i).copied().unwrap_or((0, 0))).unzip();
        self.file_order = sort::order_files(self.sorts.files, &names, &when, &size);
        self.search.results_sort = Some(if self.mode == Mode::Search { self.sorts.results } else { sort::Sorts::default().results });
    }

    /// Recent file `i` of the list the Files mode shows (in the tab's order).
    pub fn file_at(&self, i: usize) -> Option<&FileCard> {
        self.data.files.get(self.file_order.get(i).copied().unwrap_or(i))
    }

    /// What the query looks for in this tab (`FileSearch::scope`: apps, files, and the file text after a prefix).
    pub fn scope(&self) -> search::Scope<'_> {
        self.file_search.scope(self.mode, &self.search.query)
    }

    /// Switches the files-only pop-up on or off: on picks the Files tab (no pins, no app results) and clears the scroll;
    /// off returns to Search. The typed text is left to the caller (a show clears it, a mode switch does too).
    pub fn set_files_only(&mut self, on: bool) {
        self.files_only = on;
        if on {
            if self.mode != Mode::Files {
                self.mode = Mode::Files;
                self.scroll = [0.0; 3];
            }
        } else if self.mode == Mode::Files {
            self.mode = Mode::Search;
        }
    }

    /// The files-only pop-up is folded while its text is empty: only the title/search bar shows. The first character
    /// unfolds it; clearing the text folds it again. (Outside the files-only mode this is always false.)
    pub fn files_folded(&self) -> bool {
        self.files_only && self.search.query.is_empty()
    }

    /// Where the sheet's top-left corner sits in a full-screen surface. The normal launcher is centred; the files-only
    /// pop-up from the top hangs from the output's top edge (the bar is flush with it, and it unfolds downward).
    pub fn sheet_offset(&self, surface: (f64, f64)) -> (f64, f64) {
        let sheet = (self.geo.sheet_w as f64, self.geo.sheet_h as f64);
        let from_top = self.files_only && self.files_from == FilesFrom::Top;
        layout::sheet_offset_from(true, surface, sheet, from_top)
    }

    /// The line `fire_amalgam` sends for generation `gen`: the file text (the prefix taken off), trimmed.
    pub fn amalgam_request(&self, gen: u64) -> String {
        search::search_request(self.scope().text.trim(), self.ams_mode, search::MAX_PER_RUNNER, gen)
    }

    /// Whether the results should say that file search is unavailable: Amalgam could not be had and the query looks for
    /// files with a file text long enough to have asked it.
    pub fn ams_unavailable(&self) -> bool {
        let scope = self.scope();
        self.ams_status == AmsAvail::Unavailable && self.results_active() && scope.files && scope.file_len() >= AMS_MIN_QUERY
    }

    pub fn layout(&self) -> Layout {
        Layout::build(&layout::Input {
            geo: self.geo,
            mode: self.mode,
            pins: self.data.pins.len(),
            apps: self.app_count(),
            files: self.data.files.len(),
            hits: self.search.hits.len(),
            results: self.results_active(),
            scroll: self.scroll,
            // always: the emblems stay usable under the open wheel (the wheel closes when the pointer reaches one)
            emblems: true,
            files_only: self.files_only,
        })
    }

    /// A number that changes whenever what the sheet looks like changes (mode, scroll, selection, the query and its results,
    /// the lists, the sizes, the look): a cached render of the sheet is still good while it is the same. The pointer's hover
    /// and press are left out on purpose: they change all the time, and a fold that starts with the pointer on a tile would
    /// otherwise have to draw the sheet again first; the cost is that the tile's highlight is gone when the fold begins.
    pub fn stamp(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        // (Mode and Target are Debug but not Hash)
        format!("{:?} {:?} {} {} {:?}", self.mode, self.selected_target(), self.can_hibernate, self.files_only, self.files_from).hash(&mut h);
        format!("{:?} {:?} {:?} {:?}", self.scroll, self.backing, self.backdrop, self.wheel).hash(&mut h);
        format!("{:?} {:?} {} {:?} {:?} {}", self.ams_mode, self.ams_status, self.krunner_fallback, self.geo.m.sizes, self.sorts, self.dragging_pins).hash(&mut h);
        (self.geo.sheet_w, self.geo.sheet_h, self.geo.extra.to_bits(), self.geo.extra_h.to_bits()).hash(&mut h);
        let s = &self.search;
        (&s.query, s.gen, s.selected, s.pending, s.hits.len(), s.app_filter.as_ref().map(Vec::len)).hash(&mut h);
        // the text field: its cursor, selection, focus and the caret's blink (its scroll follows from these and the text)
        (s.field.cursor, s.field.anchor, s.focus == search::Focus::List, self.caret_on).hash(&mut h);
        self.data.signature().hash(&mut h);
        h.finish()
    }

    /// Whether the result cards replace the resting view: Search with a long enough query (`MIN_QUERY`), Files and a
    /// Search behind the files prefix from Amalgam's minimum of the file text (`AMS_MIN_QUERY`: their only source is
    /// Amalgam, so one or two letters keep the recent files / the pins).
    pub fn results_active(&self) -> bool {
        let scope = self.scope();
        match self.mode {
            Mode::Search if scope.forced => scope.file_len() >= AMS_MIN_QUERY,
            Mode::Search => self.search.qlen() >= MIN_QUERY,
            Mode::Files => scope.file_len() >= AMS_MIN_QUERY,
            Mode::Apps => false,
        }
    }

    /// Search with the files prefix typed (a files-only search): the bar says so, also before the file text is long
    /// enough to search. The files-only pop-up is files-only too, so its bar uses the same "Files: …" text.
    pub fn files_prefixed(&self) -> bool {
        self.files_only || (self.mode == Mode::Search && self.scope().forced)
    }

    /// The matched byte ranges of the name of app tile `j` (none in the unfiltered grid).
    pub fn app_ranges_at(&self, j: usize) -> &[(usize, usize)] {
        self.search.app_ranges.get(j).map_or(&[], Vec::as_slice)
    }

    /// Application `j` of the list the Apps mode shows (all of them, or only those matching the query).
    pub fn app_at(&self, j: usize) -> Option<&Entry> {
        match &self.search.app_filter {
            Some(f) => f.get(j).and_then(|&i| self.data.apps.get(i)),
            // the whole grid in the tab's order
            None => self.data.apps.get(self.app_order.get(j).copied().unwrap_or(j)),
        }
    }

    pub fn app_count(&self) -> usize {
        self.search.app_filter.as_ref().map_or(self.data.apps.len(), Vec::len)
    }

    /// The card the keyboard has selected, if the mode has a selection. The results and the filtered apps always have one
    /// (Enter runs the best match); the unfiltered lists (pins, all the apps, the recent files) only once an arrow key
    /// picked a tile (`SearchState::browsing`).
    pub fn selected_target(&self) -> Option<Target> {
        let i = self.search.selected;
        let (_, count) = self.selection_dims();
        if i >= count {
            return None;
        }
        if self.results_active() {
            Some(Target::Hit(i))
        } else if self.mode == Mode::Apps && self.search.app_filter.is_some() {
            Some(Target::App(i))
        } else if !self.search.browsing {
            None
        } else {
            match self.mode {
                Mode::Search => Some(Target::Pin(i)),
                Mode::Apps => Some(Target::App(i)),
                Mode::Files => Some(Target::Card(i)),
            }
        }
    }

    /// Columns and card count of the list the arrow keys move over (0 cards: nothing to select): the results, the filtered
    /// apps, else the mode's own list (Search's pins, all the apps, the recent files) in its grid's columns.
    pub fn selection_dims(&self) -> (usize, usize) {
        if self.results_active() {
            (self.geo.hit_grid.cols, self.search.hits.len())
        } else {
            match self.mode {
                Mode::Search => (self.geo.tile_grid.cols, self.data.pins.len()),
                Mode::Apps => (self.geo.app_grid.cols, self.app_count()),
                Mode::Files => (self.geo.file_grid.cols, self.data.files.len()),
            }
        }
    }

    /// Recomputes what the applications give for the query (instant, in memory): the Apps filter, or Search's application
    /// hits. The runners' hits are asked separately (and asynchronously) by the window.
    pub fn refresh_local(&mut self) {
        let q = self.search.query.clone();
        self.refresh_order();
        self.search.app_filter = None;
        self.search.app_ranges.clear();
        match self.mode {
            // the Apps tab's own matcher, in the mode of the toggle (`search::match_apps`, the one seam for it)
            Mode::Apps if !q.trim().is_empty() => {
                let found = search::match_apps(&q, self.ams_mode, &self.data);
                self.search.app_ranges = found.iter().map(|h| h.ranges.clone()).collect();
                self.search.app_filter = Some(found.into_iter().map(|h| h.index).collect());
            }
            // no application hits behind the files prefix (files only)
            Mode::Search if self.results_active() && self.scope().apps => self.search.set_apps(search::app_hits(&q, &self.data)),
            _ => self.search.set_apps(Vec::new()),
        }
        let (_, count) = self.selection_dims();
        self.search.selected = self.search.selected.min(count.saturating_sub(1));
    }
}

/// Icons from one named icon theme, cut to the pixel size asked for and kept.
pub struct Icons {
    theme: gtk::IconTheme,
    cache: RefCell<HashMap<(String, i32), Option<Pixbuf>>>,
    /// While true, a tile / card / result icon that is not in the cache yet is NOT decoded by the drawing: it is drawn
    /// without its icon and nothing is cached for it (a cached None would mean "this icon does not exist"). The opening
    /// sets it after `idle = trim` dropped the pixbufs, and decodes the visible icons a few per frame itself
    /// (`warm.rs`; lib.rs `Running::warm_tick`). The power buttons' and the wheel's named icons are not deferred.
    defer: std::cell::Cell<bool>,
}

/// The device px an icon `logical` px wide is cut at: the size half of the icon cache's key. The drawing and the opening's
/// list of visible icons (`warm::visible_wants`) both use it, so they ask for the same cache entries.
pub fn icon_device_px(logical: f64, scale: f64) -> i32 {
    (logical * scale).round() as i32
}

impl Icons {
    pub fn new(theme_name: &str) -> Self {
        // Named right away: asking a new, unnamed IconTheme for its name crashes in the gtk4-rs binding (see
        // panel/src/bar.rs), so the name is only ever set, never read back.
        let theme = gtk::IconTheme::new();
        theme.set_theme_name(Some(theme_name));
        Self { theme, cache: RefCell::new(HashMap::new()), defer: std::cell::Cell::new(false) }
    }

    /// Defers (true) or allows again (false) the decoding of missing tile / card / result icons by the drawing (`defer`).
    pub fn set_defer(&self, on: bool) {
        self.defer.set(on);
    }

    pub fn deferring(&self) -> bool {
        self.defer.get()
    }

    /// Whether the icon cached as `icon_key` at `px` device px has been looked up already (found or not).
    pub fn has(&self, icon_key: &str, px: i32) -> bool {
        self.cache.borrow().contains_key(&(icon_key.to_string(), px))
    }

    /// Decodes `want`'s icon into the cache now (whatever `defer` says); nothing when it is cached already.
    pub fn decode(&self, want: &crate::warm::IconWant) {
        if !self.has(&want.key, want.px) {
            let _ = self.load(&want.icon, &want.key, want.px);
        }
    }

    /// How many (icon, size) entries the cache holds (the log, the tests).
    pub fn cached(&self) -> usize {
        self.cache.borrow().len()
    }

    /// Starts over with `theme_name` (the same or a switched theme): the pixbufs cut so far are dropped, and the SAME
    /// `gtk::IconTheme` forgets the themes it has read, so the next lookup reads the theme folders again (a changed, new or
    /// removed icon file shows). Not a new `gtk::IconTheme`: GTK 4.24 keeps the index of a theme a finalized IconTheme had
    /// read (about 14 MiB for YAMIS-Citadel + Papirus-Dark, which have no icon-theme.cache), so every reload made that way
    /// leaked it (scratch/launcher-live, 2026-11-21: `reload_parts_growth`). Setting the search path, even to the same
    /// folders, is what makes GTK drop the loaded themes (its `do_theme_change`); that path frees them.
    pub fn reload(&mut self, theme_name: &str) {
        self.cache.borrow_mut().clear();
        self.theme.set_theme_name(Some(theme_name));
        let path = self.theme.search_path();
        let path: Vec<&std::path::Path> = path.iter().map(|p| p.as_path()).collect();
        self.theme.set_search_path(&path);
    }

    /// Drops the decoded pixbufs only (`idle = trim`): the `gtk::IconTheme` keeps the theme index it has read, so the
    /// next lookup does not read the theme folders again (with no icon-theme.cache, as here, that is one 150 - 230 ms step,
    /// measured by `warm_costs`). `reload` drops both.
    pub fn drop_pixels(&self) {
        self.cache.borrow_mut().clear();
    }

    /// `named` for the tests (the reload test looks one icon up).
    #[cfg(test)]
    pub fn named_for_test(&self, name: &str, px: i32) -> Option<Pixbuf> {
        self.named(&[name], px)
    }

    /// The icon theme and the pixbufs cut so far (for the tests that check a dropped `Icons` frees them).
    #[cfg(test)]
    pub fn parts_for_test(&self) -> (gtk::IconTheme, Vec<Pixbuf>) {
        (self.theme.clone(), self.cache.borrow().values().flatten().cloned().collect())
    }

    /// The first of `names` the theme has, cut to `px` x `px` device pixels (None when the theme has none of them).
    /// `has_icon` is checked first because `lookup_icon` hands back the "image-missing" fallback for an unknown name.
    fn named(&self, names: &[&str], px: i32) -> Option<Pixbuf> {
        let key = (names.join("|"), px);
        if let Some(hit) = self.cache.borrow().get(&key) {
            return hit.clone();
        }
        let loaded = names.iter().find(|n| self.theme.has_icon(n)).and_then(|n| {
            let paintable = self.theme.lookup_icon(n, &[], px, 1, gtk::TextDirection::None, gtk::IconLookupFlags::empty());
            paintable.file().and_then(|f| f.path()).and_then(|p| Pixbuf::from_file_at_size(p, px, px).ok())
        });
        self.cache.borrow_mut().insert(key, loaded.clone());
        loaded
    }

    fn pixbuf(&self, entry: &Entry, px: i32) -> Option<Pixbuf> {
        self.pixbuf_of(&entry.icon, &entry.icon_key, px)
    }

    /// The icon `icon` (serialised as `icon_key`, the cache key) cut to `px` device pixels; the generic executable icon
    /// when there is none.
    /// The file `icon` resolves to at 48 px, with or without KDE's dash fallbacks (for the check that lists what they change).
    #[cfg(test)]
    pub fn resolved_path(&self, icon: &gtk::gio::Icon, kde_fallbacks: bool) -> Option<std::path::PathBuf> {
        let icon = if kde_fallbacks { with_kde_fallbacks(icon) } else { icon.clone() };
        let paintable = self.theme.lookup_by_gicon(&icon, 48, 1, gtk::TextDirection::None, gtk::IconLookupFlags::empty());
        paintable.file().and_then(|f| f.path())
    }

    fn pixbuf_of(&self, icon: &Option<gtk::gio::Icon>, icon_key: &str, px: i32) -> Option<Pixbuf> {
        let key = (icon_key.to_string(), px);
        if let Some(hit) = self.cache.borrow().get(&key) {
            return hit.clone();
        }
        if self.defer.get() {
            return None;
        }
        self.load(icon, icon_key, px)
    }

    /// Looks `icon` up in the theme, decodes it at `px` and caches the result (None too: the theme has no such icon).
    fn load(&self, icon: &Option<gtk::gio::Icon>, icon_key: &str, px: i32) -> Option<Pixbuf> {
        let key = (icon_key.to_string(), px);
        let paintable = match icon {
            Some(icon) => self.theme.lookup_by_gicon(&with_kde_fallbacks(icon), px, 1, gtk::TextDirection::None, gtk::IconLookupFlags::empty()),
            None => self.theme.lookup_icon("application-x-executable", &[], px, 1, gtk::TextDirection::None, gtk::IconLookupFlags::empty()),
        };
        let loaded = paintable.file().and_then(|f| f.path()).and_then(|p| Pixbuf::from_file_at_size(p, px, px).ok());
        self.cache.borrow_mut().insert(key, loaded.clone());
        loaded
    }
}

/// A themed icon looked up the way KDE's KIconLoader does it (what Kickoff and KMenuEdit show): within EACH theme of the
/// chain, the name and then the name with its last `-part` cut off, again and again (`jetbrains-clion-6a56…-07fa` …
/// `jetbrains-clion` … `jetbrains`), before the next inherited theme and hicolor last. GTK does the same with a ThemedIcon
/// "with default fallbacks" (GTK 4 tries every name of the icon in a theme before going to the next theme). Without it,
/// JetBrains Toolbox's `Icon=jetbrains-clion-<uuid>` fell through to its own hicolor SVG while KDE showed the theme's
/// jetbrains-clion (owner, 2026-11-21). Not a guess of ours: KDE's rule, so the launcher shows what Kickoff shows.
/// Icons that are not themed names (a file, bytes) are returned as they are.
pub fn with_kde_fallbacks(icon: &gtk::gio::Icon) -> gtk::gio::Icon {
    use gtk::prelude::Cast;
    let Some(themed) = icon.downcast_ref::<gtk::gio::ThemedIcon>() else { return icon.clone() };
    let names: Vec<String> = themed.names().iter().map(|n| n.to_string()).collect();
    let Some(first) = names.first() else { return icon.clone() };
    let expanded = gtk::gio::ThemedIcon::with_default_fallbacks(first);
    // any further names the icon already had stay after the first name's fallbacks
    for name in names.iter().skip(1) {
        expanded.append_name(name);
    }
    expanded.upcast()
}

/// Splits `text` into at most `max_lines` lines no wider than `max_w` (measured by `width_of`). Words stay whole unless
/// one alone is too wide; what does not fit is cut off with an ellipsis.
pub fn wrap_lines(text: &str, max_lines: usize, width_of: &dyn Fn(&str) -> f64, max_w: f64) -> Vec<String> {
    // `s` shortened (never lengthened) until it, plus an ellipsis if anything was cut, fits.
    let fit = |s: &str| -> String {
        if width_of(s) <= max_w {
            return s.to_string();
        }
        let mut out = String::new();
        for ch in s.chars() {
            let candidate = format!("{out}{ch}");
            if width_of(&format!("{candidate}…")) > max_w {
                break;
            }
            out = candidate;
        }
        format!("{out}…")
    };
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if current.is_empty() {
            current = word.to_string();
        } else if width_of(&format!("{current} {word}")) <= max_w {
            current = format!("{current} {word}");
        } else {
            lines.push(std::mem::replace(&mut current, word.to_string()));
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    let overflow = lines.len() > max_lines;
    lines.truncate(max_lines);
    let last = lines.len().saturating_sub(1);
    lines
        .into_iter()
        .enumerate()
        .map(|(i, line)| if overflow && i == last { fit(&format!("{line}…")) } else { fit(&line) })
        .collect()
}

/// The two texts of the bottom bar at rest: the count at the left, the tab's sort order at the right (`sorts`, what the
/// emblems change). Search's list is the pins, which keep Kickoff's order: its order is that of its results (said
/// without a "results:" prefix, which ran into the power wheel at the default width).
pub fn bar_texts(mode: Mode, pins: usize, apps: usize, files: usize, sorts: sort::Sorts) -> (String, String) {
    let order = sorts.get(mode).bar_text();
    match mode {
        Mode::Search => (format!("{pins} pinned"), order.to_string()),
        Mode::Apps => (format!("{apps} apps"), order.to_string()),
        Mode::Files => (format!("{files} recent files"), order.to_string()),
    }
}

/// Search behind the files prefix (`Ui::files_prefixed`): the bar's left text says it is a file search, in the Files
/// tab's word ("Files: 3 results", "Files: Searching…"; before the file text has `AMS_MIN_QUERY` letters, while the pins
/// still show, "Files: type 3 letters"). The right text stays. Anything else: the texts as they are.
pub fn with_files_marker(ui: &Ui, results: bool, left: String, right: String) -> (String, String) {
    if !ui.files_prefixed() {
        return (left, right);
    }
    let label = Mode::Files.label();
    if results { (format!("{label}: {left}"), right) } else { (format!("{label}: type {AMS_MIN_QUERY} letters"), right) }
}

// ---------------------------------------------------------------------------------------------------------------
// Fonts and text

/// The two families in use: the title/button face and the body face (each the game's, or the bundled fallback).
struct Fonts {
    title: String,
    body: String,
}

thread_local! {
    static INSTALLED: RefCell<HashMap<String, bool>> = RefCell::new(HashMap::new());
}

/// `wanted` if that family is installed, else `fallback`. Cairo's toy font API silently substitutes the system default
/// for a family it does not find, so the family counts as installed only when a probe string measures differently in it
/// than in a family that cannot exist (the answer is remembered).
fn pick_family(cr: &Context, wanted: &str, fallback: &str) -> String {
    let known = INSTALLED.with(|c| c.borrow().get(wanted).copied());
    let installed = known.unwrap_or_else(|| {
        let probe = |family: &str| {
            let _ = cr.save();
            cr.select_font_face(family, gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Normal);
            cr.set_font_size(48.0);
            let w = cr.text_extents("Hamburgefonstiv Qjy 0123456789 Recovered Items").map(|e| e.x_advance()).unwrap_or(0.0);
            let _ = cr.restore();
            w
        };
        let found = (probe(wanted) - probe("zz-normandy-no-such-family")).abs() > 0.01;
        INSTALLED.with(|c| c.borrow_mut().insert(wanted.to_string(), found));
        found
    });
    if installed { wanted.to_string() } else { fallback.to_string() }
}

/// Text whose capital letters are centred on `cy` (the ink's vertical middle; `draw_text` positions by the ink's top,
/// and a capital is about 0.7 of the size tall).
#[allow(clippy::too_many_arguments)]
fn text_cy(cr: &Context, text: &str, x: f64, cy: f64, size: f64, align: Align, font: &str, color: Rgb) {
    draw::draw_text(cr, text, x, cy - 0.35 * size, size, align, font, color, 1.0);
}

// ---------------------------------------------------------------------------------------------------------------
// The sheet

/// Draws the whole sheet (`layout.geo.sheet_w` x `sheet_h` logical px; 840 x 704 at s = 1). `scale` is the device scale
/// the icons are cut for; `font` is the bundled family used when the game's fonts are not installed.
pub fn render(cr: &Context, ui: &Ui, layout: &Layout, icons: &Icons, font: &str, scale: f64) {
    render_with(cr, ui, layout, icons, font, scale, [false; 2]);
}

/// `render`, leaving out the bar's emblems marked in `skip_emblems` (left, right): the cached sheet a spinning emblem is
/// drawn over (`SpinOverlay`).
#[allow(clippy::too_many_arguments)]
pub fn render_with(cr: &Context, ui: &Ui, layout: &Layout, icons: &Icons, font: &str, scale: f64, skip_emblems: [bool; 2]) {
    let g = &layout.geo;
    let fonts = Fonts { title: pick_family(cr, FONT_TITLE, font), body: pick_family(cr, FONT_BODY, FONT_BODY_FALLBACK) };
    // The sheet is transparent wherever no art piece is drawn (the backdrop, if any, is `render_in_surface`'s).
    let power_px = power_label_px(g, &|s, size| draw::measure_text_width(cr, s, &fonts.body, size));
    draw_frame(cr, g, layout.bar, ui.backing);
    draw_rails(cr, layout, ui.backing);
    draw_tabs_and_close(cr, ui, layout, &fonts);
    draw_title(cr, g, ui, &fonts);

    let results = ui.results_active();
    if results && ui.search.hits.is_empty() {
        let view = if ui.mode == Mode::Search { g.pin_view } else { g.main_view };
        let text = if ui.search.pending > 0 {
            "Searching…"
        } else if ui.ams_unavailable() {
            "File search unavailable: Amalgam could not be reached"
        } else {
            "No results"
        };
        draw_text_centered(cr, g, text, view, &fonts);
    } else if ui.mode == Mode::Apps && ui.app_count() == 0 && !ui.data.apps.is_empty() {
        draw_text_centered(cr, g, "No matching applications", g.main_view, &fonts);
    }
    match ui.mode {
        _ if results => {}
        Mode::Search if ui.data.pins.is_empty() => draw_text_centered(cr, g, "No pinned apps yet", g.pin_view, &fonts),
        Mode::Apps if ui.data.apps.is_empty() => draw_text_centered(cr, g, "No applications found", g.main_view, &fonts),
        Mode::Files if ui.data.files.is_empty() => draw_text_centered(cr, g, "The files you open show up here", g.main_view, &fonts),
        _ => {}
    }

    for item in &layout.items {
        let hovered = ui.hover == Some(item.target);
        let pressed = hovered && ui.pressed == Some(item.target);
        let state = State { hovered, pressed, selected: ui.selected_target() == Some(item.target) };
        let _ = cr.save();
        cr.rectangle(item.clip.x, item.clip.y, item.clip.w, item.clip.h);
        cr.clip();
        match item.target {
            // while one is dragged, the overlay draws the pins (sliding aside, the lifted one under the pointer)
            Target::Pin(_) if ui.dragging_pins => {}
            Target::Pin(i) => {
                if let Some(e) = ui.data.pins.get(i) {
                    draw_tile(cr, g, &g.pin_tile, item.rect, e, &[], icons, &fonts, scale, state);
                }
            }
            Target::App(i) => {
                if let Some(e) = ui.app_at(i) {
                    draw_tile(cr, g, &g.app_tile, item.rect, e, ui.app_ranges_at(i), icons, &fonts, scale, state);
                }
            }
            Target::Card(i) => {
                if let Some(c) = ui.file_at(i) {
                    draw_card(cr, g, item.rect, c, icons, &fonts, scale, state);
                }
            }
            Target::Hit(i) => {
                if let Some(h) = ui.search.hits.get(i) {
                    draw_hit(cr, g, item.rect, h, icons, &fonts, scale, state);
                }
            }
            Target::Power(i) => {
                if let Some(b) = layout::POWER.get(i) {
                    let enabled = b.action != layout::Action::Hibernate || ui.can_hibernate;
                    draw_power_button(cr, g, item.rect, layout::power_ends(i), b, icons, &fonts, scale, look_of(state), enabled, power_px);
                }
            }
            Target::SearchMode(m) => draw_mode_button(cr, g, item.rect, m, ui, &fonts, state),
            Target::Size(cmd) => draw_size_button(cr, g, item.rect, cmd, ui, state),
            Target::Tab(_) | Target::Close => {} // drawn with the row above
            Target::SortNext | Target::SortMenu => {} // drawn with the bar
        }
        let _ = cr.restore();
    }

    if layout.max_scroll > 0.0 {
        if let Some(view) = layout.view {
            draw_scrollbar(cr, g, view, layout.scroll, layout.max_scroll);
        }
    }
    let (left, right) = if results && ui.ams_unavailable() {
        // never silent: Amalgam could not be had (and with `krunner = fallback` KRunner was asked instead)
        let (left, _) = search::result_bar_texts(ui.search.hits.len(), ui.search.pending, false);
        (left, if ui.krunner_fallback { "KRunner fallback" } else { "Amalgam unavailable" }.to_string())
    } else if results {
        let is_file = matches!(ui.selected_target(), Some(Target::Hit(i)) if ui.search.hits.get(i).is_some_and(|h| h.can_show_in_folder()));
        let (left, right) = search::result_bar_texts(ui.search.hits.len(), ui.search.pending, is_file);
        // with nothing else to say, Search's results order (the other tabs' results are always best match first)
        let order = if ui.mode == Mode::Search { ui.sorts.results.bar_text() } else { "best match first" };
        (left, if right.is_empty() && !ui.search.hits.is_empty() { order.to_string() } else { right })
    } else if ui.mode == Mode::Apps && ui.search.app_filter.is_some() {
        (format!("{} of {} apps", ui.app_count(), ui.data.apps.len()), "best match first".to_string())
    } else {
        bar_texts(ui.mode, ui.data.pins.len(), ui.data.apps.len(), ui.data.files.len(), ui.sorts)
    };
    let (left, right) = with_files_marker(ui, results, left, right);
    // the open wheel's replies hang over the bar's lit halves: the bar's two texts give way meanwhile, its emblems stay
    // (they stay usable, and the wheel closes when the pointer reaches one)
    let (left, right) = if layout.wheel.is_some() && ui.wheel.is_open() { (String::new(), String::new()) } else { (left, right) };
    let hovered = [ui.hover == Some(Target::SortNext), ui.hover == Some(Target::SortMenu)];
    draw_bar_content(cr, g, layout.bar, &left, &right, &fonts, ui.emblem_angle, hovered, skip_emblems);
    if let Some(place) = &layout.wheel {
        let icon = |cr: &Context, names: &[&str], r: Rect| {
            if let Some(pixbuf) = icons.named(names, (r.w * scale).round() as i32) {
                blit(cr, &pixbuf, r, scale);
            }
        };
        wheel::draw(cr, place, &ui.wheel, ui.can_hibernate, &fonts.body, &icon);
    }
}

/// Draws the window's whole surface (`surface_w` x `surface_h` logical px): the backdrop over all of it (`Backdrop::GameOver`;
/// with `Backdrop::None` the rest stays transparent), then the sheet centred in it (`layout::sheet_offset`). The surface fills
/// the output whatever the backdrop is (a surface the size of the sheet centres to offset 0).
#[allow(clippy::too_many_arguments)]
pub fn render_in_surface(cr: &Context, ui: &Ui, layout: &Layout, icons: &Icons, font: &str, scale: f64, surface_w: f64, surface_h: f64) {
    draw_backdrop(cr, ui.backdrop, surface_w, surface_h, 1.0);
    let (ox, oy) = ui.sheet_offset((surface_w, surface_h));
    let _ = cr.save();
    cr.translate(ox, oy);
    render(cr, ui, layout, icons, font, scale);
    let _ = cr.restore();
}

/// The two fixed parts of the scroll, as sheet y: the TOP part is the rows `0..top_end` (the tabs, the title plate and the
/// strip under it), the BOTTOM part the rows `bottom_start..sheet_h` (the strip above the bar, the bar and the power buttons).
/// What lies between (the panel interior with the tiles and cards, and the rails) is the MIDDLE, which the unfolding reveals.
/// The cuts are whole logical px (so they are whole device px at any integer scale and the slices fit with no seam), a
/// couple of px clear of the art on both sides, and never cross a tile or card: the first row of the lists is at 135 x s and
/// the strip ends at about 121.5 x s.
pub fn scroll_split(g: &Geo, bar: Rect) -> (f64, f64) {
    let top_end = (g.plate.y + g.k * (311.3 - 272.75)).ceil() + 2.0;
    let bottom_start = (bar.y - g.k * (193.65 - 184.8)).floor() - 2.0;
    (top_end, bottom_start.max(top_end))
}

/// How far below its resting place the top part is at `progress` (0 = rolled up with the top part touching the bottom part,
/// 1 = at rest, 0 px): the gap between the parts times `1 - progress`, in whole device px (`scale` per logical px).
pub fn scroll_shift(split: (f64, f64), progress: f64, scale: f64) -> f64 {
    let gap = (split.1 - split.0).max(0.0);
    (gap * (1.0 - progress.clamp(0.0, 1.0)) * scale).round() / scale
}

/// The files-only pop-up's unfold: how much the top part moves (`shift`) and how far down the sheet is shown (`reveal`,
/// in sheet y), at unfold `progress` (0 = folded to the title/search bar, 1 = the whole sheet). `from_top`: the sheet hangs
/// from the output's top edge, so the top part stays and the sheet is REVEALED downward from the bar; from the bottom it
/// uses the normal scroll's `scroll_shift` and the reveal follows the top part down. In whole device px.
pub fn scroll_unfold(split: (f64, f64), sheet_h: f64, progress: f64, scale: f64, from_top: bool) -> (f64, f64) {
    let p = progress.clamp(0.0, 1.0);
    let shift = if from_top { 0.0 } else { scroll_shift(split, p, scale) };
    let top_end = split.0.min(sheet_h);
    let reveal = top_end + shift + (sheet_h - top_end - shift).max(0.0) * p;
    (shift, (reveal * scale).round() / scale)
}

/// How far below its resting place the whole sheet is while it slides up from under the screen (from_top false) or down
/// from above it (from_top true), at slide progress `s` (0 = the rolled-up scroll entirely off the surface, 1 = 0 px), in
/// whole device px. `sheet_top` is the sheet's resting top in the surface.
pub fn scroll_slide(surface_h: f64, sheet_top: f64, split: (f64, f64), s: f64, scale: f64, from_top: bool) -> f64 {
    if from_top {
        // above the top edge: the folded title/search bar's bottom edge starts at the surface's top edge
        let distance = (sheet_top + split.0).max(0.0);
        return (-distance * (1.0 - s.clamp(0.0, 1.0)) * scale).round() / scale;
    }
    // the rolled-up scroll's top edge is the top part's top: the bottom part's start minus the top part's height
    let rolled_top = sheet_top + split.1 - split.0;
    let distance = (surface_h - rolled_top).max(0.0);
    (distance * (1.0 - s.clamp(0.0, 1.0)) * scale).round() / scale
}

/// One frame of the animation for the GPU path (`snapshot_animated`): where the sheet is and how much of the backdrop shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimFrame {
    /// The sheet's place in the surface (its top-left corner when at rest), and its size.
    pub left: f64,
    pub top: f64,
    pub sheet: (f64, f64),
    /// The scroll's cuts (`scroll_split`) and how far the top part is below its place (`scroll_shift`).
    pub split: (f64, f64),
    pub shift: f64,
    /// How far down the sheet is shown (sheet y): `sheet.1` normally, less while the files-only pop-up is folded. Capped
    /// by each slice's clip, so the bottom bar and power rows are absent until the unfold reveals them.
    pub reveal: f64,
    /// How far the whole sheet is below its resting place (`scroll_slide`): the slide up from under the screen.
    pub slide: f64,
    /// The backdrop's opacity factor (0..1).
    pub fade: f64,
    /// The backdrop is the game-over dim (else nothing is painted behind the sheet).
    pub dim: bool,
}

/// The sheet at rest as a texture (the cache the GPU path slices): drawn once by `render` at the device scale `scale`.
/// Costs one full render plus a copy; the frames after it cost the GPU, not the CPU.
pub fn sheet_texture(ui: &Ui, layout: &Layout, icons: &Icons, font: &str, scale: f64) -> Option<gtk::gdk::Texture> {
    sheet_texture_with(ui, layout, icons, font, scale, [false; 2])
}

/// `sheet_texture` without the bar's emblems marked in `skip_emblems`: the still part of the sheet while an emblem spins.
pub fn sheet_texture_with(ui: &Ui, layout: &Layout, icons: &Icons, font: &str, scale: f64, skip_emblems: [bool; 2]) -> Option<gtk::gdk::Texture> {
    use gtk::cairo::{Format, ImageSurface};
    use gtk::gdk::{MemoryFormat, MemoryTexture};
    use gtk::prelude::Cast;
    let g = &layout.geo;
    let (w, h) = ((g.sheet_w as f64 * scale).ceil() as i32, (g.sheet_h as f64 * scale).ceil() as i32);
    let mut surface = ImageSurface::create(Format::ARgb32, w, h).ok()?;
    surface.set_device_scale(scale, scale);
    {
        let cr = Context::new(&surface).ok()?;
        render_with(&cr, ui, layout, icons, font, scale, skip_emblems);
    }
    surface.flush();
    let stride = surface.stride() as usize;
    let bytes = gtk::glib::Bytes::from(&*surface.data().ok()?);
    // cairo's ARgb32 is premultiplied, native-endian 32-bit words: B, G, R, A in memory on a little-endian machine
    Some(MemoryTexture::new(w, h, MemoryFormat::B8g8r8a8Premultiplied, &bytes, stride).upcast())
}

/// The three slices a frame of the scroll is made of, each as (first row, end row, drop): the rows `first..end` of the sheet
/// drawn `drop` px lower than their resting place. The whole sheet is `slide` lower (the slide up from under the screen);
/// besides that the TOP part (rows `0..top_end`) is `shift` lower; the BOTTOM part
/// (`bottom_start..sheet_h`) is where it rests; the MIDDLE is the rows the top part has left behind, from where the top
/// part now ends (`top_end + shift`) down to the bottom part, drawn at its resting place. Empty slices are left out. At
/// shift = bottom_start - top_end the top part sits on the bottom part and the middle is empty (the rolled-up scroll).
fn scroll_slices(f: &AnimFrame) -> Vec<(f64, f64, f64)> {
    let (top_end, bottom_start) = f.split;
    let s = f.slide;
    let shown = |end: f64, drop: f64| end.min(f.reveal + f.slide - drop);
    [(0.0, top_end, f.shift + s), (top_end + f.shift, bottom_start, s), (bottom_start, f.sheet.1, s)]
        .into_iter()
        .map(|(a, b, drop)| (a, shown(b, drop), drop))
        .filter(|(a, b, _)| b > a)
        .collect()
}

/// Paints one frame of the animation from the cached sheet texture: the backdrop (a black rect at `fade` of its alpha, only
/// with `backdrop = gameover`) and the three slices of the scroll (`scroll_slices`), each the same texture clipped to its
/// rows and offset. A snapshot of GSK nodes: the GPU does the drawing and the CPU none per frame.
pub fn snapshot_animated(snapshot: &gtk::Snapshot, texture: &gtk::gdk::Texture, surface: (f64, f64), f: &AnimFrame) {
    use gtk::graphene::{Point, Rect as GRect};
    use gtk::prelude::SnapshotExt;
    if f.dim && f.fade > 0.0 {
        let c = hex(GAMEOVER_RGB);
        let color = gtk::gdk::RGBA::new(c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0, (GAMEOVER_ALPHA * f.fade.min(1.0)) as f32);
        snapshot.append_color(&color, &GRect::new(0.0, 0.0, surface.0 as f32, surface.1 as f32));
    }
    let sheet = GRect::new(0.0, 0.0, f.sheet.0 as f32, f.sheet.1 as f32);
    for (first, end, drop) in scroll_slices(f) {
        snapshot.save();
        snapshot.translate(&Point::new(f.left as f32, (f.top + drop) as f32));
        snapshot.push_clip(&GRect::new(0.0, first as f32, f.sheet.0 as f32, (end - first) as f32));
        snapshot.append_texture(texture, &sheet);
        snapshot.pop();
        snapshot.restore();
    }
}

/// What a frame of a spinning emblem paints over the cached sheet (`snapshot_spin`): where the sheet is in the surface,
/// whether the game-over dim lies under it, and each emblem that spins: its centre (sheet px), turn (radians) and hover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpinOverlay {
    pub left: f64,
    pub top: f64,
    pub sheet: (f64, f64),
    pub dim: bool,
    pub k: f64,
    pub emblems: [Option<(f64, f64, f64, bool)>; 2],
}

impl SpinOverlay {
    /// The overlay for the sheet at rest in a `surface` big, with the emblems whose turn is given in `turning` (left,
    /// right; None: still, so it is in the cached sheet).
    pub fn new(ui: &Ui, surface: (f64, f64), turning: [Option<f64>; 2]) -> SpinOverlay {
        let g = &ui.geo;
        let sheet = (g.sheet_w as f64, g.sheet_h as f64);
        let (left, top) = ui.sheet_offset(surface);
        let centres = layout::emblem_centres(g, g.bar(ui.mode));
        let hovered = [ui.hover == Some(Target::SortNext), ui.hover == Some(Target::SortMenu)];
        let emblems = [0, 1].map(|i| turning[i].map(|a| (centres[i].0, centres[i].1, a, hovered[i])));
        SpinOverlay { left, top, sheet, dim: ui.backdrop == Backdrop::GameOver, k: g.k, emblems }
    }

    /// Which emblems the cached sheet must leave out.
    pub fn skip(&self) -> [bool; 2] {
        [self.emblems[0].is_some(), self.emblems[1].is_some()]
    }
}

/// One frame of a spinning emblem, as GSK nodes: the game-over dim (if any), the sheet from the cached texture (drawn once
/// without the spinning emblems, `sheet_texture_with`), and each spinning emblem drawn by cairo into its own small node
/// (a square of the emblem's size): per frame the CPU draws only the emblem, not the sheet.
pub fn snapshot_spin(snapshot: &gtk::Snapshot, texture: &gtk::gdk::Texture, surface: (f64, f64), o: &SpinOverlay) {
    use gtk::graphene::{Point, Rect as GRect};
    use gtk::prelude::SnapshotExt;
    if o.dim {
        let c = hex(GAMEOVER_RGB);
        let color = gtk::gdk::RGBA::new(c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0, GAMEOVER_ALPHA as f32);
        snapshot.append_color(&color, &GRect::new(0.0, 0.0, surface.0 as f32, surface.1 as f32));
    }
    snapshot.save();
    snapshot.translate(&Point::new(o.left as f32, o.top as f32));
    snapshot.append_texture(texture, &GRect::new(0.0, 0.0, o.sheet.0 as f32, o.sheet.1 as f32));
    // the emblem's art reaches 27.25 stage units (x 0.598) from its centre; its 2 px line a little further
    let r = 27.25 * 0.598 * o.k + 2.0;
    for (cx, cy, angle, hovered) in o.emblems.into_iter().flatten() {
        let cr = snapshot.append_cairo(&GRect::new((cx - r) as f32, (cy - r) as f32, (2.0 * r) as f32, (2.0 * r) as f32));
        draw_emblem_turned(&cr, o.k, cx, cy, angle, hovered);
    }
    snapshot.restore();
}

/// Pin `i`'s tile alone as a texture (`w` x `h` logical px = one cell of the pin grid, at device `scale`), drawn once when
/// a drag starts; `lifted`: drawn as pressed (the tile under the pointer). The overlay then only moves these.
pub fn pin_tile_texture(ui: &Ui, icons: &Icons, font: &str, scale: f64, i: usize, lifted: bool) -> Option<gtk::gdk::Texture> {
    use gtk::cairo::{Format, ImageSurface};
    use gtk::gdk::{MemoryFormat, MemoryTexture};
    use gtk::prelude::Cast;
    let g = &ui.geo;
    let entry = ui.data.pins.get(i)?;
    let (w, h) = (g.tile_grid.cell_w, g.tile_grid.cell_h);
    let (pw, ph) = ((w * scale).ceil() as i32, (h * scale).ceil() as i32);
    let mut surface = ImageSurface::create(Format::ARgb32, pw.max(1), ph.max(1)).ok()?;
    surface.set_device_scale(scale, scale);
    {
        let cr = Context::new(&surface).ok()?;
        let fonts = Fonts { title: pick_family(&cr, FONT_TITLE, font), body: pick_family(&cr, FONT_BODY, FONT_BODY_FALLBACK) };
        let state = State { hovered: lifted, pressed: lifted, selected: false };
        draw_tile(&cr, g, &g.pin_tile, Rect::new(0.0, 0.0, w, h), entry, &[], icons, &fonts, scale, state);
    }
    surface.flush();
    let stride = surface.stride() as usize;
    let bytes = gtk::glib::Bytes::from(&*surface.data().ok()?);
    Some(MemoryTexture::new(pw.max(1), ph.max(1), MemoryFormat::B8g8r8a8Premultiplied, &bytes, stride).upcast())
}

/// What a frame of a pin drag paints (`snapshot_pin_drag`): the sheet from the cached texture (drawn once without the
/// pins, `Ui::dragging_pins`), each other pin's tile where its slide has it now (clipped to the pinned list's window),
/// and the lifted tile under the pointer (not clipped: it follows the pointer over the whole sheet).
#[derive(Clone, Debug)]
pub struct PinDragOverlay {
    pub left: f64,
    pub top: f64,
    pub sheet: (f64, f64),
    pub dim: bool,
    /// The pinned list's window (sheet px).
    pub clip: Rect,
    /// A tile's size (logical px).
    pub tile: (f64, f64),
    /// Each tile and its top-left corner now (sheet px).
    pub tiles: Vec<(gtk::gdk::Texture, (f64, f64))>,
    pub lifted: Option<(gtk::gdk::Texture, (f64, f64))>,
}

impl PinDragOverlay {
    /// The overlay frame for the sheet at rest in a `surface` big.
    pub fn new(ui: &Ui, surface: (f64, f64), tiles: Vec<(gtk::gdk::Texture, (f64, f64))>, lifted: Option<(gtk::gdk::Texture, (f64, f64))>) -> Self {
        let g = &ui.geo;
        let sheet = (g.sheet_w as f64, g.sheet_h as f64);
        let (left, top) = ui.sheet_offset(surface);
        PinDragOverlay { left, top, sheet, dim: ui.backdrop == Backdrop::GameOver, clip: g.pin_view, tile: (g.tile_grid.cell_w, g.tile_grid.cell_h), tiles, lifted }
    }
}

/// One frame of a pin drag, as GSK nodes: the dim (if any), the cached sheet, the tiles (textures, so the CPU draws
/// nothing per frame) and the lifted tile on top.
pub fn snapshot_pin_drag(snapshot: &gtk::Snapshot, texture: &gtk::gdk::Texture, surface: (f64, f64), o: &PinDragOverlay) {
    use gtk::graphene::{Point, Rect as GRect};
    use gtk::prelude::SnapshotExt;
    if o.dim {
        let c = hex(GAMEOVER_RGB);
        let color = gtk::gdk::RGBA::new(c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0, GAMEOVER_ALPHA as f32);
        snapshot.append_color(&color, &GRect::new(0.0, 0.0, surface.0 as f32, surface.1 as f32));
    }
    snapshot.save();
    snapshot.translate(&Point::new(o.left as f32, o.top as f32));
    snapshot.append_texture(texture, &GRect::new(0.0, 0.0, o.sheet.0 as f32, o.sheet.1 as f32));
    let (w, h) = (o.tile.0 as f32, o.tile.1 as f32);
    snapshot.push_clip(&GRect::new(o.clip.x as f32, o.clip.y as f32, o.clip.w as f32, o.clip.h as f32));
    for (t, (x, y)) in &o.tiles {
        snapshot.append_texture(t, &GRect::new(*x as f32, *y as f32, w, h));
    }
    snapshot.pop();
    if let Some((t, (x, y))) = &o.lifted {
        snapshot.append_texture(t, &GRect::new(*x as f32, *y as f32, w, h));
    }
    snapshot.restore();
}

/// `render_in_surface` for a frame of the scroll when there is no cached texture yet (the first frame of an opening, which the
/// map itself paints): the same three slices as `snapshot_animated`, from one cairo drawing of the sheet. The sheet is
/// rendered ONCE into a group and painted through the three clips.
#[allow(clippy::too_many_arguments)]
pub fn render_scroll(cr: &Context, ui: &Ui, layout: &Layout, icons: &Icons, font: &str, scale: f64, surface: (f64, f64), f: &AnimFrame) {
    draw_backdrop(cr, ui.backdrop, surface.0, surface.1, f.fade);
    let slices = scroll_slices(f);
    if slices.is_empty() {
        return;
    }
    cr.push_group();
    let _ = cr.save();
    cr.translate(f.left, f.top);
    render(cr, ui, layout, icons, font, scale);
    let _ = cr.restore();
    let Ok(sheet) = cr.pop_group() else { return };
    for (first, end, drop) in slices {
        let _ = cr.save();
        cr.rectangle(f.left, f.top + first + drop, f.sheet.0, end - first);
        cr.clip();
        cr.translate(0.0, drop);
        let _ = cr.set_source(&sheet);
        let _ = cr.paint();
        let _ = cr.restore();
    }
}

/// Whether (x, y) (sheet coordinates) is on one of the art pieces (their outlines: tabs, back button, plate, strips, bar,
/// the interior, rails, and in Search the power buttons) or on a resize grip. Anything else is backdrop.
pub fn on_art(layout: &Layout, x: f64, y: f64) -> bool {
    layout.resize_grip(x, y).any() || piece_outlines(layout).iter().any(|p| layout::polygon_contains(p, x, y))
}

/// The corner points of an ffdec path made of M / L only (every pair of numbers is one point), mapped by `map`.
fn path_points(d: &str, map: &dyn Fn(f64, f64) -> (f64, f64)) -> Vec<(f64, f64)> {
    let nums: Vec<f64> = d.split(|c: char| c.is_ascii_alphabetic() || c.is_whitespace()).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect();
    nums.chunks_exact(2).map(|p| map(p[0], p[1])).collect()
}

/// The outlines of all art pieces of the sheet (sheet px), for the compositor's blur region (`Backing::Blur`): the mode tabs,
/// the back button, the plate, the two strips, the bar, the interior between the rails, the two rails, and in Search the
/// power buttons. The gaps between them are not in it, so they stay unblurred and transparent.
pub fn piece_outlines(layout: &Layout) -> Vec<Vec<(f64, f64)>> {
    let mut out: Vec<Vec<(f64, f64)>> = Vec::new();
    for mode in Mode::ALL {
        if let Some(r) = layout.rect_of(Target::Tab(mode)) {
            out.push(path_points(TAB_BODY, &tab_map(r)));
        }
    }
    let g = &layout.geo;
    let r = g.close;
    let s = r.w / 79.9;
    out.push(path_points(BACK_BODY, &move |x, y| (r.x + s * x, r.y + s * y)));
    let f = frame_geom(g, layout.bar);
    out.push(path_points(FR_PLATE, &|x, y| f.t(x, y)));
    out.push(path_points(FR_STRIP_TOP, &|x, y| f.t(x, y)));
    out.push(path_points(FR_STRIP_BOT, &|x, y| f.b(x, y)));
    out.push(path_points(FR_BAR, &|x, y| f.b(x, y)));
    let rect_poly = |r: Rect| vec![(r.x, r.y), (r.right(), r.y), (r.right(), r.bottom()), (r.x, r.bottom())];
    out.push(rect_poly(f.interior));
    for rail in layout.rails() {
        out.push(rect_poly(rail));
    }
    for item in &layout.items {
        match item.target {
            Target::Power(i) => out.push(layout::button_corners(item.rect, layout::power_ends(i)).to_vec()),
            Target::SearchMode(m) => out.push(layout::button_corners(item.rect, layout::ams_ends(m)).to_vec()),
            Target::Size(cmd) => out.push(layout::button_corners(item.rect, layout::size_ends(cmd)).to_vec()),
            _ => {}
        }
    }
    out
}

#[derive(Clone, Copy)]
struct State {
    hovered: bool,
    pressed: bool,
    /// The keyboard's selection (drawn like a pressed card, unless hovered).
    selected: bool,
}

/// The mode tabs (the game's Codex tabs: the current mode is the "selected" art, hover is orange) and the close button
/// (a small game button).
fn draw_tabs_and_close(cr: &Context, ui: &Ui, layout: &Layout, fonts: &Fonts) {
    for mode in Mode::ALL {
        let Some(r) = layout.rect_of(Target::Tab(mode)) else { continue };
        let hovered = ui.hover == Some(Target::Tab(mode));
        let pressed = hovered && ui.pressed == Some(Target::Tab(mode));
        let mut look = look_of(State { hovered, pressed, selected: false });
        if look == Look::Idle && ui.mode == mode {
            look = Look::Selected;
        }
        paint_tab(cr, r, look, ui.backing);
        // the game's tab label: the title face, #ccffff; white on the orange hover tab and on the selected one (the best
        // lightening can do: #99ffff on the selected tab is 3.6:1 and even white reaches only about 4.1:1, on the hover
        // tab white is 5.9:1 at the middle but 4.0:1 over the brightest part)
        let color = match look {
            Look::Idle => TEXT_TITLE,
            Look::Hover => BTN_TEXT_ON,
            Look::Selected => BTN_TEXT_ON,
        };
        text_cy(cr, mode.label(), r.cx() + 0.06 * r.w, r.cy() + 0.08 * r.h, r.h * 12.5 / 32.0, Align::Center, &fonts.title, color);
    }
    let hovered = ui.hover == Some(Target::Close);
    let pressed = hovered && ui.pressed == Some(Target::Close);
    paint_back_button(cr, layout.geo.close, look_of(State { hovered, pressed, selected: false }), ui.backing);
}

/// One button of Search's Exact | Fuzzy | Both toggle: the power buttons' game art (the first cut at the left, the last at
/// the right, like a power row), the active mode in the selected (blue) look, hover orange; the label in the body face.
/// With Amalgam unavailable the whole toggle is drawn at the game's inactive alpha (it still switches the mode).
fn draw_mode_button(cr: &Context, g: &Geo, r: Rect, mode: AmsMode, ui: &Ui, fonts: &Fonts, state: State) {
    let ends = layout::ams_ends(mode);
    let look = look_of(State { selected: ui.ams_mode == mode, ..state });
    // (in Apps the matching is the launcher's own: Amalgam's state does not dim it there)
    let dim = ui.ams_status == AmsAvail::Unavailable && ui.mode != Mode::Apps;
    if dim {
        cr.push_group();
    }
    paint_button_u(cr, r, button_art(look), PWR_CAP_U * g.s, ends, PWR_STRIP_W * g.s);
    let color = if look == Look::Idle { BTN_TEXT } else { BTN_TEXT_ON };
    text_cy(cr, mode.label(), r.cx() + body_shift(r, ends), r.cy(), g.m.font_px, Align::Center, &fonts.body, color);
    if dim {
        let _ = cr.pop_group_to_source();
        let _ = cr.paint_with_alpha(DISABLED_ALPHA);
    }
}

/// One half of the [ − | + ] icon-size pill: the toggle's game button art (− cut at the left, + at the right), hover
/// orange; a half that cannot go further (the smallest / largest level of the tab's list) is drawn at the game's inactive
/// alpha and does nothing.
fn draw_size_button(cr: &Context, g: &Geo, r: Rect, cmd: layout::SizeCmd, ui: &Ui, state: State) {
    let ends = layout::size_ends(cmd);
    let enabled = ui.geo.m.sizes.can(ui.mode, cmd);
    let look = if enabled { look_of(State { selected: false, ..state }) } else { Look::Idle };
    if !enabled {
        cr.push_group();
    }
    paint_button_u(cr, r, button_art(look), PWR_CAP_U * g.s, ends, PWR_STRIP_W * g.s);
    let color = if look == Look::Idle { BTN_TEXT } else { BTN_TEXT_ON };
    // the − and + drawn as bars (the game's body face sets a minus small and high): a third of the button's height long
    let (cx, cy) = (r.cx() + body_shift(r, ends), r.cy());
    let (len, thick) = ((r.h * 0.34).round(), (r.h * 0.075).max(1.5));
    cr.rectangle(cx - len / 2.0, cy - thick / 2.0, len, thick);
    if cmd == layout::SizeCmd::Bigger {
        cr.rectangle(cx - thick / 2.0, cy - len / 2.0, thick, len);
    }
    cr.set_fill_rule(FillRule::Winding);
    draw::set_source(cr, color, 1.0);
    let _ = cr.fill();
    if !enabled {
        let _ = cr.pop_group_to_source();
        let _ = cr.paint_with_alpha(DISABLED_ALPHA);
    }
}

/// The highlight of a result's matched letters: the game's selected-text cyan on the idle card, white on the hover
/// (orange) and selected (blue) cards, whose text is already light.
fn highlight_text(look: Look) -> Rgb {
    if look == Look::Idle { TEXT_SELECTED } else { BTN_TEXT_ON }
}

/// The horizontal spans (x0, x1) of byte `ranges` of `text` drawn by `draw::draw_text` at `x` (left-aligned): the pen
/// starts at `x` less the first glyph's bearing (one font) or at `x` (several fonts, `draw::draw_mixed_text`), and moves
/// by the advance widths. Ranges are clamped to `text` and to character boundaries.
fn text_spans(cr: &Context, text: &str, ranges: &[(usize, usize)], x: f64, font: &str, size: f64) -> Vec<(f64, f64)> {
    let advance = |s: &str| -> f64 {
        draw::font_runs(s, font)
            .into_iter()
            .map(|(run, f)| {
                cr.select_font_face(f, gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Normal);
                cr.set_font_size(size);
                cr.text_extents(run).map(|e| e.x_advance()).unwrap_or(0.0)
            })
            .sum()
    };
    let origin = if draw::font_runs(text, font).len() > 1 {
        x
    } else {
        cr.select_font_face(font, gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Normal);
        cr.set_font_size(size);
        x - cr.text_extents(text).map(|e| e.x_bearing()).unwrap_or(0.0)
    };
    ranges
        .iter()
        .filter_map(|&(a, b)| {
            let (a, b) = (a.min(text.len()), b.min(text.len()));
            (a < b && text.is_char_boundary(a) && text.is_char_boundary(b)).then(|| (origin + advance(&text[..a]), origin + advance(&text[..b])))
        })
        .collect()
}

/// The selection behind the field's selected text: the game's selected-text cyan, faint (the text stays #ccffff over it).
const FIELD_SELECTION_ALPHA: f64 = 0.35;

/// Where the search field's text sits in the plate (sheet px): the strip it is clipped to (`left`..`right`), the pen's x
/// for the text's first byte once scrolled (`origin`), the text's vertical centre and size, the caret's width; `x_at`
/// gives the x of any byte boundary of the text.
struct FieldGeo {
    left: f64,
    right: f64,
    origin: f64,
    cy: f64,
    px: f64,
    caret_w: f64,
}

/// The pen advance of `text` in `font` (and the fallback fonts of its runs) at `size`: where a caret after it goes. Unlike
/// `draw::measure_text_width` (the ink's width) a trailing space counts.
fn text_advance(cr: &Context, text: &str, font: &str, size: f64) -> f64 {
    draw::font_runs(text, font)
        .into_iter()
        .map(|(run, f)| {
            cr.select_font_face(f, gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Normal);
            cr.set_font_size(size);
            cr.text_extents(run).map(|e| e.x_advance()).unwrap_or(0.0)
        })
        .sum()
}

impl FieldGeo {
    /// The geometry of the field as it is drawn now. The scroll (`SearchState::text_scroll`) moves only as far as it must
    /// to keep the cursor in the strip (`search::scroll_to_show`, as a list keeps its selected row in view), and is stored
    /// back for the next drawing: the text does not jump back to its end each time the cursor moves.
    fn new(cr: &Context, g: &Geo, ui: &Ui, fonts: &Fonts) -> FieldGeo {
        let (r, px, pad) = (g.plate, title_px(g), 24.0 * g.s);
        // the plate's right end holds the controls (the Exact | Fuzzy | Both toggle, the size pill): the text stays left
        let (left, right) = (r.x + pad, g.plate_text_right() - pad / 2.0);
        let caret_w = (1.5 * g.s).max(1.0);
        let text = &ui.search.query;
        // `draw::draw_text` starts one font's text at x less its first glyph's bearing (its ink begins at x), mixed fonts at x
        let runs = draw::font_runs(text, &fonts.title);
        let bearing = match runs.as_slice() {
            [(run, font)] => {
                cr.select_font_face(font, gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Normal);
                cr.set_font_size(px);
                cr.text_extents(run).map(|e| e.x_bearing()).unwrap_or(0.0)
            }
            _ => 0.0,
        };
        let cursor = ui.search.field.cursor_in(text);
        let at = |b: usize| text_advance(cr, &text[..b], &fonts.title, px) - bearing;
        let (caret, total) = (at(cursor), at(text.len()));
        let view = right - left;
        let max = (total + caret_w - view).max(0.0);
        let scroll = search::scroll_to_show(ui.search.text_scroll.get(), caret, caret + caret_w, view, max);
        ui.search.text_scroll.set(scroll);
        FieldGeo { left, right, origin: left - scroll - bearing, cy: r.cy() + 2.0 * g.s, px, caret_w }
    }

    /// The x of byte boundary `b` of `text` (the caret's left edge there).
    fn x_at(&self, cr: &Context, text: &str, b: usize, font: &str) -> f64 {
        self.origin + text_advance(cr, &text[..b], font, self.px)
    }

    /// The caret's and the selection's vertical span: a little more than the capitals (0.7 of the size, centred on `cy`).
    fn band(&self) -> (f64, f64) {
        (self.cy - 0.52 * self.px, 1.0 * self.px)
    }
}

/// LootBox.Title: $BioMass 14 px #ccffff centred on the plate. Empty, it names the mode; with a query it is the search field:
/// the query from the plate's left, scrolled to keep the cursor in view, with (while the field has the keys) the selection
/// behind it and the blinking caret (`Ui::caret_on`).
fn draw_title(cr: &Context, g: &Geo, ui: &Ui, fonts: &Fonts) {
    let r = g.plate;
    let px = title_px(g);
    if ui.search.query.is_empty() {
        let right = g.plate_text_right() - 12.0 * g.s;
        let cx = (r.x + right) / 2.0;
        text_cy(cr, ui.mode.label(), cx, r.cy() + 2.0 * g.s, px, Align::Center, &fonts.title, TEXT_TITLE);
        return;
    }
    let text = &ui.search.query;
    let f = FieldGeo::new(cr, g, ui, fonts);
    let focused = ui.search.focus == search::Focus::Field;
    let (top, h) = f.band();
    // the selection and the text are cut at the strip's ends (a scrolled-off glyph does not peek out)
    let _ = cr.save();
    cr.rectangle(f.left, r.y, f.right - f.left, r.h);
    cr.clip();
    if let (true, Some((a, b))) = (focused, ui.search.field.selection(text)) {
        let (x0, x1) = (f.x_at(cr, text, a, &fonts.title), f.x_at(cr, text, b, &fonts.title));
        cr.rectangle(x0, top, x1 - x0, h);
        draw::set_source(cr, TEXT_SELECTED, FIELD_SELECTION_ALPHA);
        let _ = cr.fill();
    }
    text_cy(cr, text, f.left - ui.search.text_scroll.get(), f.cy, px, Align::Left, &fonts.title, TEXT_TITLE);
    let _ = cr.restore();
    if focused && ui.caret_on {
        // the caret may sit a little left of the strip (before a first glyph with a bearing), never right of it
        let x = f.x_at(cr, text, ui.search.field.cursor_in(text), &fonts.title).clamp(f.left - 2.0 * g.s, f.right - f.caret_w);
        cr.rectangle(x, top, f.caret_w, h);
        draw::set_source(cr, TEXT_TITLE, 1.0);
        let _ = cr.fill();
    }
}

/// The byte of the query a click at (`x`, `y`) (sheet px) puts the cursor at: the grapheme boundary nearest it, if the
/// click is on the plate's text strip (left of its controls). Measured as `draw_title` draws (`FieldGeo`), with the
/// bundled `font` as the fallback family, on a scratch 1 x 1 cairo surface.
pub fn field_byte_at(ui: &Ui, font: &str, x: f64, y: f64) -> Option<usize> {
    let g = &ui.geo;
    let on_strip = x >= g.plate.x && x < g.plate_text_right() && y >= g.plate.y && y < g.plate.bottom();
    if !on_strip {
        return None;
    }
    let text = &ui.search.query;
    if text.is_empty() {
        return Some(0);
    }
    let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 1, 1).ok()?;
    let cr = Context::new(&surface).ok()?;
    let fonts = Fonts { title: pick_family(&cr, FONT_TITLE, font), body: String::new() };
    let f = FieldGeo::new(&cr, g, ui, &fonts);
    search::cluster_bounds(text).into_iter().min_by(|&a, &b| {
        let (da, db) = ((f.x_at(&cr, text, a, &fonts.title) - x).abs(), (f.x_at(&cr, text, b, &fonts.title) - x).abs());
        da.total_cmp(&db)
    })
}

fn draw_text_centered(cr: &Context, g: &Geo, text: &str, r: Rect, fonts: &Fonts) {
    text_cy(cr, text, r.cx(), r.cy(), 20.0 * g.k * 0.7, Align::Center, &fonts.body, TEXT_NORMAL);
}

fn inset(r: Rect, d: f64) -> Rect {
    Rect::new(r.x + d, r.y + d, r.w - 2.0 * d, r.h - 2.0 * d)
}

/// One tile, laid out like Kickoff's KickoffGridDelegate: a 48 px icon centred under `2 x smallSpacing` of padding, the
/// default-font label (at most 2 lines, top-aligned) one font descent below it.
#[allow(clippy::too_many_arguments)]
fn draw_tile(cr: &Context, g: &Geo, t: &layout::TileSize, r: Rect, entry: &Entry, ranges: &[(usize, usize)], icons: &Icons, fonts: &Fonts, scale: f64, state: State) {
    // idle: nothing behind the icon (the game's empty list); hover: the orange card; pressed: the blue selected card
    let look = look_of(state);
    if look != Look::Idle {
        let body = inset(r, 3.0 * g.s);
        paint_card(cr, body, card_art(look), card_u(body));
    }
    // the tile's own sizes: Kickoff's for pins, the launcher's scale for the Apps grid (`Geo::pin_tile` / `app_tile`)
    let (icon, name_px) = (t.icon, t.font_px);
    let icon_rect = Rect::new((r.cx() - icon / 2.0).round(), r.y + 2.0 * t.spacing, icon, icon);
    match icons.pixbuf(entry, icon_device_px(icon, scale)) {
        Some(pixbuf) => blit(cr, &pixbuf, icon_rect, scale),
        // not decoded yet (the opening decodes it a moment later, `Icons::defer`): no "missing icon" square meanwhile
        None if icons.deferring() => {}
        None => {
            cr.rectangle(icon_rect.x, icon_rect.y, icon_rect.w, icon_rect.h);
            draw::set_source(cr, TEXT_NORMAL, 0.35);
            let _ = cr.fill();
        }
    }
    let max_w = r.w - 4.0 * t.spacing;
    let lines = wrap_lines(&entry.name, 2, &|s| draw::measure_text_width(cr, s, &fonts.body, name_px), max_w);
    let color = tile_text(look);
    let label_top = icon_rect.bottom() + t.descent;
    // the matched letters of the Apps tab's matcher: each line drawn again in the highlight colour, clipped to its spans
    let per_line = if ranges.is_empty() { Vec::new() } else { line_ranges(&entry.name, &lines, ranges) };
    for (n, line) in lines.iter().enumerate() {
        let cy = label_top + (n as f64 + 0.5) * t.line_h;
        text_cy(cr, line, r.cx(), cy, name_px, Align::Center, &fonts.body, color);
        let Some(lr) = per_line.get(n).filter(|lr| !lr.is_empty()) else { continue };
        let left = centred_left(cr, line, r.cx(), &fonts.body, name_px);
        let _ = cr.save();
        for (x0, x1) in text_spans(cr, line, lr, left, &fonts.body, name_px) {
            cr.rectangle(x0, cy - t.line_h / 2.0, x1 - x0, t.line_h);
        }
        cr.clip();
        text_cy(cr, line, r.cx(), cy, name_px, Align::Center, &fonts.body, highlight_text(look));
        text_cy(cr, line, r.cx() + 0.5, cy, name_px, Align::Center, &fonts.body, highlight_text(look));
        let _ = cr.restore();
    }
}

/// Where a line drawn centred on `cx` by `draw::draw_text` starts, as the `x` `text_spans` takes for it: half its ink width
/// left of `cx` (one font; `text_spans` then takes off the bearing as `draw_text` does), or half its advance (several fonts).
fn centred_left(cr: &Context, text: &str, cx: f64, font: &str, size: f64) -> f64 {
    let runs = draw::font_runs(text, font);
    if runs.len() > 1 {
        let total: f64 = runs
            .iter()
            .map(|(run, f)| {
                cr.select_font_face(f, gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Normal);
                cr.set_font_size(size);
                cr.text_extents(run).map(|e| e.x_advance()).unwrap_or(0.0)
            })
            .sum();
        cx - total / 2.0
    } else {
        cx - draw::measure_text_width(cr, text, font, size) / 2.0
    }
}

/// The byte `ranges` of `name` moved onto each of its wrapped `lines` (what `wrap_lines` made of it: words joined by one
/// space, a cut line ending in an ellipsis), in that line's own bytes. A line that cannot be found in the name (it had
/// runs of spaces) gets no highlight rather than a wrong one.
pub fn line_ranges(name: &str, lines: &[String], ranges: &[(usize, usize)]) -> Vec<Vec<(usize, usize)>> {
    let mut cursor = 0;
    lines
        .iter()
        .map(|line| {
            let core = line.strip_suffix('…').unwrap_or(line);
            if core.is_empty() {
                return Vec::new();
            }
            let Some(off) = name.get(cursor..).and_then(|rest| rest.find(core)).map(|o| o + cursor) else { return Vec::new() };
            cursor = off + core.len();
            let end = off + core.len();
            ranges.iter().filter_map(|&(a, b)| {
                let (a, b) = (a.max(off), b.min(end));
                (a < b).then(|| (a - off, b - off))
            }).collect()
        })
        .collect()
}

/// One of the game's cards (Files mode), laid out like Kickoff's list rows: the 32 px file-type icon at the left, then
/// three lines the block of which is centred in the card: the type (smallFont), the name (defaultFont), the
/// "folder · when" source (smallFont).
#[allow(clippy::too_many_arguments)]
fn draw_card(cr: &Context, g: &Geo, r: Rect, card: &FileCard, icons: &Icons, fonts: &Fonts, scale: f64, state: State) {
    let look = look_of(state);
    paint_card(cr, r, card_art(look), card_u(r));
    let color = card_text(look);
    let (small, main) = (g.m.small_px, g.m.font_px);
    let pad = 4.0 * g.small_spacing;
    // the recent-files cards' icon follows their size level (the result cards keep `icon_list`)
    let icon_px = g.file_icon;
    let icon_rect = Rect::new(r.x + pad, (r.cy() - icon_px / 2.0).round(), icon_px, icon_px);
    if let Some(pixbuf) = icons.pixbuf_of(&card.icon, &card.icon_key, icon_device_px(icon_px, scale)) {
        blit(cr, &pixbuf, icon_rect, scale);
    }
    let text_x = icon_rect.right() + 2.0 * g.small_spacing;
    // the card's tab (the right-hand art piece) takes about 25 x u of the width
    let text_w = (r.right() - 25.0 * card_u(r) - 3.0 * g.small_spacing - text_x).max(10.0);
    let block = 2.0 * g.small_line_h + g.line_h;
    let top = r.cy() - block / 2.0;
    let (c1, c2, c3) = (top + g.small_line_h / 2.0, top + g.small_line_h + g.line_h / 2.0, top + block - g.small_line_h / 2.0);
    let category = draw::fit_label(cr, "", &card.category, "", &fonts.body, small, text_w);
    text_cy(cr, &category, text_x, c1, small, Align::Left, &fonts.body, color);
    let name = draw::fit_label(cr, "", &card.name, "", &fonts.body, main, text_w);
    text_cy(cr, &name, text_x, c2, main, Align::Left, &fonts.body, color);
    // "folder · when": a long folder name is shortened, never the time
    let source = match card.source.split_once(" · ") {
        Some((folder, when)) => format!("{} · {when}", draw::fit_label(cr, "", folder, &format!(" · {when}"), &fonts.body, small, text_w)),
        None => draw::fit_label(cr, "", &card.source, "", &fonts.body, small, text_w),
    };
    text_cy(cr, &source, text_x, c3, small, Align::Left, &fonts.body, color);
}

/// A search result card: the 32 px icon at the left; the category (top-left), the name (middle) and the subtext
/// (bottom-right).
#[allow(clippy::too_many_arguments)]
fn draw_hit(cr: &Context, g: &Geo, r: Rect, hit: &Hit, icons: &Icons, fonts: &Fonts, scale: f64, state: State) {
    let look = look_of(state);
    paint_card(cr, r, card_art(look), card_u(r));
    let color = card_text(look);
    // never below the system's font sizes (`Geo::hit_font_px`), whatever the launcher's `scale`
    let (small, main) = (g.hit_small_px, g.hit_font_px);
    let (line_h, small_line_h) = (g.hit_line_h, g.hit_small_line_h);
    let pad = 4.0 * g.small_spacing;
    let icon_px = g.icon_list();
    let icon_rect = Rect::new(r.x + pad, (r.cy() - icon_px / 2.0).round(), icon_px, icon_px);
    if let Some(pixbuf) = icons.pixbuf_of(&hit.icon, &hit.icon_key, icon_device_px(icon_px, scale)) {
        blit(cr, &pixbuf, icon_rect, scale);
    }
    let text_x = icon_rect.right() + 2.0 * g.small_spacing;
    let text_right = r.right() - 25.0 * card_u(r) - 3.0 * g.small_spacing;
    let text_w = (text_right - text_x).max(10.0);
    let block = 2.0 * small_line_h + line_h;
    let top = r.cy() - block / 2.0;
    let (c1, c2, c3) = (top + small_line_h / 2.0, top + small_line_h + line_h / 2.0, top + block - small_line_h / 2.0);
    let category = draw::fit_label(cr, "", &hit.category, "", &fonts.body, small, text_w);
    text_cy(cr, &category, text_x, c1, small, Align::Left, &fonts.body, color);
    let name = draw::fit_label(cr, "", &hit.name, "", &fonts.body, main, text_w);
    text_cy(cr, &name, text_x, c2, main, Align::Left, &fonts.body, color);
    // Amalgam's matched letters: the same text drawn again in the highlight colour, clipped to their spans (drawing the
    // pieces apart would move them: draw_text places a text by its own ink). A shortened name keeps only what is shown.
    let shown_len = if name == hit.name { name.len() } else { name.len().saturating_sub('…'.len_utf8()) };
    let ranges: Vec<(usize, usize)> = hit.highlight().iter().map(|&(a, b)| (a.min(shown_len), b.min(shown_len))).filter(|(a, b)| a < b).collect();
    if !ranges.is_empty() {
        let _ = cr.save();
        for (x0, x1) in text_spans(cr, &name, &ranges, text_x, &fonts.body, main) {
            cr.rectangle(x0, r.y, x1 - x0, r.h);
        }
        cr.clip();
        // the highlight colour, and a touch bolder (drawn twice, half a pixel apart), so it shows on the light cards too
        text_cy(cr, &name, text_x, c2, main, Align::Left, &fonts.body, highlight_text(look));
        text_cy(cr, &name, text_x + 0.5, c2, main, Align::Left, &fonts.body, highlight_text(look));
        let _ = cr.restore();
    }
    let subtext = draw::fit_label(cr, "", &hit.subtext, "", &fonts.body, small, text_w);
    text_cy(cr, &subtext, text_right, c3, small, Align::Right, &fonts.body, color);
}

/// The bar's contents: the two omni-gel emblems (`layout::emblem_centres`; turned by `angle`, orange while `hovered`,
/// left out where `skip`) and the two texts (LootBox.value at the left from stage x 455.4, qtySalvage right-aligned to
/// 821, $AeroLight 15 px #ccffff).
#[allow(clippy::too_many_arguments)]
fn draw_bar_content(cr: &Context, g: &Geo, r: Rect, left: &str, right: &str, fonts: &Fonts, angle: [f64; 2], hovered: [bool; 2], skip: [bool; 2]) {
    for (i, (cx, cy)) in layout::emblem_centres(g, r).into_iter().enumerate() {
        if !skip[i] {
            draw_emblem_turned(cr, g.k, cx, cy, angle[i], hovered[i]);
        }
    }
    let ty = r.y + g.k * (575.4 - 550.65);
    text_cy(cr, left, g.sx(455.4 + 2.0), ty, bar_px(g), Align::Left, &fonts.body, TEXT_TITLE);
    text_cy(cr, right, g.sx(821.0 - 2.0), ty, bar_px(g), Align::Right, &fonts.body, TEXT_TITLE);
}

/// Draws `pixbuf` into `r` at full output resolution: resampled to `r` x `scale` device pixels (cached) and marked with
/// that scale, because GTK4 hands a draw function a scale-1 context and replays it at the output's scale (the same
/// trick as `blit` in panel/src/bar.rs).
fn blit(cr: &Context, pixbuf: &Pixbuf, r: Rect, scale: f64) {
    let (pw, ph) = ((r.w * scale).round().max(1.0) as i32, (r.h * scale).round().max(1.0) as i32);
    let Some(surface) = draw::scaled_surface(pixbuf, pw, ph) else { return };
    surface.set_device_scale(scale, scale);
    let _ = cr.save();
    let _ = cr.set_source_surface(&surface, r.x, r.y);
    let _ = cr.paint();
    let _ = cr.restore();
}

/// The frame alone (panel, strips, plate, bar, rails, emblems; Search's bar) on a transparent surface `scale` x the sheet:
/// what the seam check and its preview look at (no icons or text, which do not stretch).
#[cfg(test)]
pub fn render_frame_only(g: &Geo, backing: Backing, scale: f64) -> gtk::cairo::ImageSurface {
    let (w, h) = ((g.sheet_w as f64 * scale).ceil() as i32, (g.sheet_h as f64 * scale).ceil() as i32);
    let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, w, h).unwrap();
    surface.set_device_scale(scale, scale);
    {
        let cr = Context::new(&surface).unwrap();
        let layout = Layout::build(&layout::Input { geo: *g, mode: Mode::Search, pins: 0, apps: 0, files: 0, hits: 0, results: false, scroll: [0.0; 3], emblems: true, files_only: false });
        draw_frame(&cr, g, layout.bar, backing);
        draw_rails(&cr, &layout, backing);
        let cy = layout.bar.y + g.k * (570.3 - 550.65);
        draw_emblem(&cr, g.k, g.sx(436.3), cy);
        draw_emblem(&cr, g.k, g.sx(841.4), cy);
    }
    surface
}

#[cfg(test)]
mod tests {
    use super::*;

    fn width(s: &str) -> f64 {
        s.chars().count() as f64 * 7.0
    }

    fn uri_entry(name: &str) -> crate::data::Entry {
        crate::data::Entry { text: Default::default(), name: name.into(), icon: None, icon_key: String::new(), launch: crate::data::Launch::Uri(format!("file:///{name}")) }
    }

    #[test]
    fn the_arrow_keys_select_in_the_unfiltered_lists_only_once_pressed() {
        let mut ui = Ui::new();
        ui.data.pins = (0..5).map(|i| uri_entry(&format!("pin{i}"))).collect();
        ui.data.apps = (0..9).map(|i| uri_entry(&format!("app{i}"))).collect();
        ui.mode = Mode::Search;
        // an empty query highlights nothing (as Kickoff) ...
        assert_eq!(ui.selected_target(), None);
        assert_eq!(ui.selection_dims(), (ui.geo.tile_grid.cols, 5), "the pins, in the pin grid's columns");
        // ... until an arrow picked a tile
        ui.search.browsing = true;
        ui.search.selected = 3;
        assert_eq!(ui.selected_target(), Some(Target::Pin(3)));
        ui.mode = Mode::Apps;
        assert_eq!(ui.selection_dims(), (ui.geo.app_grid.cols, 9), "all the apps, in the app grid's columns");
        assert_eq!(ui.selected_target(), Some(Target::App(3)));
        ui.mode = Mode::Files;
        assert_eq!(ui.selected_target(), None, "no recent files: nothing to select");
        // a new query (or mode, through the same path) starts again at the first tile, and so does every show (`reset`):
        // Enter right after opening launches the top-left tile, as Kickoff (owner, 2026-11-22)
        ui.mode = Mode::Search;
        ui.search.begin();
        assert_eq!(ui.selected_target(), Some(Target::Pin(0)));
        ui.search.selected = 2;
        ui.search.reset();
        assert_eq!(ui.selected_target(), Some(Target::Pin(0)), "every show selects the top-left tile");
    }

    /// Ctrl+arrows move a pin only with the keys on the pin row: Search, no results, the list focused, a pin selected.
    #[test]
    fn ctrl_arrows_reorder_only_on_the_pin_row() {
        use gtk::gdk::{Key, ModifierType as M};
        use search::{reorder_nav, Focus, Nav};
        let mut ui = Ui::new();
        ui.data.pins = (0..5).map(|i| uri_entry(&format!("pin{i}"))).collect();
        ui.mode = Mode::Search;
        ui.search.reset(); // a show: the keys on the tiles, the first pin selected
        ui.search.selected = 2;
        assert_eq!(ui.pin_row_selection(), Some(2), "every show starts on the pin row");
        let on_row = ui.pin_row_selection().is_some();
        assert_eq!(reorder_nav(Key::Left, M::CONTROL_MASK, on_row), Some(Nav::Left));
        assert_eq!(reorder_nav(Key::Down, M::CONTROL_MASK, on_row), Some(Nav::Down));
        assert_eq!(reorder_nav(Key::KP_Up, M::CONTROL_MASK, on_row), Some(Nav::Up));
        assert_eq!(reorder_nav(Key::Left, M::empty(), on_row), None, "a plain arrow moves the selection, not the pin");
        assert_eq!(reorder_nav(Key::Left, M::CONTROL_MASK | M::SHIFT_MASK, on_row), None, "Ctrl+Shift stays the text selection");
        assert_eq!(reorder_nav(Key::Right, M::CONTROL_MASK | M::ALT_MASK, on_row), None);
        assert_eq!(reorder_nav(Key::a, M::CONTROL_MASK, on_row), None, "Ctrl+A is select-all");
        // the text field has the keys: Ctrl+Left / Right jump by word there (classify_key's Caret), no reorder
        ui.search.focus = Focus::Field;
        assert_eq!(ui.pin_row_selection(), None);
        assert_eq!(reorder_nav(Key::Left, M::CONTROL_MASK, ui.pin_row_selection().is_some()), None);
        // results shown, or another tab: no pin row
        ui.search.focus = Focus::List;
        ui.search.query = "pin".into();
        assert_eq!(ui.pin_row_selection(), None, "results replace the pins");
        ui.search.query.clear();
        ui.mode = Mode::Apps;
        assert_eq!(ui.pin_row_selection(), None, "the Apps grid is not reordered");
        ui.mode = Mode::Search;
        assert_eq!(ui.pin_row_selection(), Some(2));
    }

    /// What Enter runs (`selected_target`) as the keys move between the field and the list (`SearchState::key`).
    #[test]
    fn enter_runs_the_top_result_from_the_field_and_the_selected_card_from_the_list() {
        use search::{Focus, KeyCmd, Nav};
        let mut ui = Ui::new();
        ui.data.pins = (0..5).map(|i| uri_entry(&format!("pin{i}"))).collect();
        ui.mode = Mode::Search;
        let key = |ui: &mut Ui, cmd| {
            let (cols, count) = ui.selection_dims();
            ui.search.key(cmd, cols, count)
        };
        // the unfiltered pins: the field runs nothing, Down picks the first pin, Right the next
        assert_eq!(ui.selected_target(), None, "Enter in the field with no query: nothing");
        key(&mut ui, KeyCmd::Nav(Nav::Down));
        assert_eq!(ui.selected_target(), Some(Target::Pin(0)));
        key(&mut ui, KeyCmd::Nav(Nav::Right));
        assert_eq!(ui.selected_target(), Some(Target::Pin(1)), "Enter in the list: the selected pin");
        key(&mut ui, KeyCmd::Nav(Nav::Up));
        assert_eq!((ui.search.focus, ui.selected_target()), (Focus::Field, Some(Target::Pin(0))), "back in the field: the first pin again");
        // results (as `rebuild` would leave them): the field runs the best match, the list the selected one
        ui.search.query = "pin".into();
        let hit = |i: usize| search::Hit {
            key: format!("k{i}"),
            name: format!("hit{i}"),
            category: String::new(),
            subtext: String::new(),
            icon: None,
            icon_key: String::new(),
            relevance: 1.0,
            source: search::HitSource::Runner { service: "s".into(), path: "/p".into(), id: format!("k{i}"), files: false },
        };
        ui.search.hits = (0..4).map(hit).collect();
        assert!(ui.results_active());
        assert_eq!(ui.selected_target(), Some(Target::Hit(0)), "Enter in the field: the top result");
        key(&mut ui, KeyCmd::Nav(Nav::Down));
        assert_eq!((ui.search.focus, ui.selected_target()), (Focus::List, Some(Target::Hit(0))), "Down: the first result, now in the list");
        key(&mut ui, KeyCmd::Nav(Nav::Right));
        let next = search::move_selection(0, 4, ui.geo.hit_grid.cols, Nav::Right);
        assert_eq!(ui.selected_target(), Some(Target::Hit(next)), "Enter in the list: the selected result");
        key(&mut ui, KeyCmd::Nav(Nav::Up));
        assert_eq!((ui.search.focus, ui.selected_target()), (Focus::Field, Some(Target::Hit(0))), "back in the field: the top result again");
    }

    #[test]
    fn a_click_on_the_plates_text_finds_the_nearest_boundary() {
        let mut ui = Ui::new();
        ui.search.query = "café ✓".into();
        let g = ui.geo;
        let y = g.plate.cy();
        assert_eq!(field_byte_at(&ui, FONT_BODY_FALLBACK, g.plate.x + 1.0, y), Some(0), "the plate's left end: before the text");
        assert_eq!(field_byte_at(&ui, FONT_BODY_FALLBACK, g.plate_text_right() - 1.0, y), Some(ui.search.query.len()), "past the text: its end");
        assert_eq!(field_byte_at(&ui, FONT_BODY_FALLBACK, g.plate_text_right() + 1.0, y), None, "the controls are not text");
        assert_eq!(field_byte_at(&ui, FONT_BODY_FALLBACK, g.plate.x + 30.0, g.plate.y - 1.0), None, "above the plate");
        // every answer is a boundary, and they grow from left to right
        let picks: Vec<usize> = (0..60).map(|i| field_byte_at(&ui, FONT_BODY_FALLBACK, g.plate.x + 24.0 * g.s + i as f64 * 2.0, y).unwrap()).collect();
        assert!(picks.windows(2).all(|w| w[0] <= w[1]), "{picks:?}");
        assert!(picks.iter().all(|&b| search::cluster_bounds(&ui.search.query).contains(&b)));
        ui.search.query.clear();
        assert_eq!(field_byte_at(&ui, FONT_BODY_FALLBACK, g.plate.x + 30.0, y), Some(0));
    }

    #[test]
    fn short_names_stay_on_one_line() {
        assert_eq!(wrap_lines("Steam", 2, &width, 85.0), ["Steam"]);
        assert_eq!(wrap_lines("", 2, &width, 85.0), Vec::<String>::new());
    }

    #[test]
    fn names_wrap_at_spaces_into_two_lines() {
        assert_eq!(wrap_lines("System Settings", 2, &width, 85.0), ["System", "Settings"]);
        assert_eq!(wrap_lines("Plasma System Monitor", 2, &width, 85.0), ["Plasma", "System…"]);
    }

    #[test]
    fn a_name_too_long_for_two_lines_ends_in_an_ellipsis() {
        let lines = wrap_lines("One Two Three Four Five Six", 2, &width, 85.0);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with('…'), "{lines:?}");
        assert!(lines.iter().all(|l| width(l) <= 85.0), "{lines:?}");
    }

    #[test]
    fn one_very_long_word_is_cut() {
        let lines = wrap_lines("jetbrains-pycharm-523c3d57-6e81", 2, &width, 85.0);
        assert!(lines.iter().all(|l| width(l) <= 85.0), "{lines:?}");
        assert!(lines.last().unwrap().ends_with('…'));
    }

    #[test]
    fn bar_texts_per_mode() {
        let today = sort::Sorts::default();
        assert_eq!(bar_texts(Mode::Search, 41, 300, 12, today), ("41 pinned".to_string(), "best match first".to_string()));
        assert_eq!(bar_texts(Mode::Apps, 41, 300, 12, today), ("300 apps".to_string(), "A to Z".to_string()));
        assert_eq!(bar_texts(Mode::Files, 41, 300, 12, today), ("12 recent files".to_string(), "newest first".to_string()));
        // the right text follows the tab's order
        let s = |order, desc| sort::Sort { order, desc };
        let changed = today.with(Mode::Apps, s(sort::Order::MostUsed, false)).with(Mode::Files, s(sort::Order::Largest, true)).with(Mode::Search, s(sort::Order::AToZ, false));
        assert_eq!(bar_texts(Mode::Apps, 41, 300, 12, changed).1, "most used first");
        assert_eq!(bar_texts(Mode::Files, 41, 300, 12, changed).1, "smallest first");
        assert_eq!(bar_texts(Mode::Search, 41, 300, 12, changed).1, "A to Z");
    }

    #[test]
    fn the_emblems_are_hit_targets_also_under_the_open_wheel() {
        let mut ui = Ui::new();
        for mode in Mode::ALL {
            ui.mode = mode;
            let layout = ui.layout();
            let [left, right] = layout::emblem_centres(&ui.geo, layout.bar);
            assert_eq!(layout.hit(left.0, left.1), Some(Target::SortNext), "{mode:?}: the left emblem steps the order");
            assert_eq!(layout.hit(right.0, right.1), Some(Target::SortMenu), "{mode:?}: the right one opens the menu");
            let r = layout::emblem_radius(&ui.geo);
            assert_eq!(layout.hit(left.0 + r * 0.9, left.1), Some(Target::SortNext), "its whole art is the target");
            assert_ne!(layout.hit(left.0 + r * 1.2, left.1), Some(Target::SortNext), "not beyond it");
            assert!(layout.bar.contains(left.0, left.1) && layout.bar.contains(right.0, right.1), "on the bar");
        }
        // the open wheel leaves them usable: their targets are there, a click on one reaches it (the wheel's pick says
        // Outside there, so the pointer handlers ask `hit`), and the pointer reaching one closes the wheel
        for mode in Mode::ALL {
            for level in [wheel::Level::Top, wheel::Level::Session, wheel::Level::Power] {
                ui.mode = mode;
                ui.wheel.go(level);
                let layout = ui.layout();
                let place = layout.wheel.expect("the default has a wheel");
                for (c, target) in layout::emblem_centres(&ui.geo, layout.bar).into_iter().zip([Target::SortNext, Target::SortMenu]) {
                    assert_eq!(wheel::pick(&place, level, c.0, c.1), wheel::Pick::Outside, "{mode:?} {level:?}: the wheel gives way");
                    assert_eq!(layout.hit(c.0, c.1), Some(target), "{mode:?} {level:?}: the click reaches the emblem");
                    let mut st = ui.wheel;
                    assert!(st.follow(&place, c.0, c.1) && !st.is_open(), "{mode:?} {level:?}: reaching it closes the wheel");
                }
            }
        }
    }

    /// Renders the bar with the wheel at rest and open (level 1, Session, Power) at the default scale 0.75 and device scale
    /// 2 to scratch/launcher-wheel-hover/*.png, and checks that the open wheel leaves the emblems' pixels as they are at
    /// rest (drawn, not hidden; no reply text under them). The bar's texts must be gone while open: LOOK at the PNGs.
    /// Needs a display (the icon theme).
    /// `cargo test --release -p normandy-launcher --lib -- --ignored --test-threads=1 render_wheel_hover`
    #[test]
    #[ignore]
    fn render_wheel_hover() {
        use gtk::cairo::{Format, ImageSurface};
        gtk::init().expect("GTK needs a display for the icon theme");
        draw::load_bundled_font();
        let settings = normandy_common::kde_settings::load();
        let icons = Icons::new(&settings.icon_theme);
        let mut ui = Ui::new();
        ui.backdrop = Backdrop::None;
        ui.mode = Mode::Apps;
        // like lib.rs `geo_for` at scale 0.75 (no screen cap)
        let system = layout::Metrics::new(10.0, 8.0, 0.0, None);
        let m = layout::Metrics::new(7.5, 6.0, 0.0, None).with_icon_scale(0.75).with_text_floor((system.font_px, system.small_px));
        ui.geo = Geo::new(&m);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/launcher-wheel-hover");
        std::fs::create_dir_all(&dir).unwrap();
        let scale = 2.0;
        let layout = ui.layout();
        let (w, h) = ((ui.geo.sheet_w as f64 * scale).ceil() as i32, (ui.geo.sheet_h as f64 * scale).ceil() as i32);
        let top = ((layout.bar.y - 24.0 * ui.geo.s) * scale).floor().max(0.0) as i32;
        let render_png = |ui: &Ui, name: &str| -> ImageSurface {
            let layout = ui.layout();
            let surface = ImageSurface::create(Format::ARgb32, w, h).unwrap();
            surface.set_device_scale(scale, scale);
            {
                let cr = Context::new(&surface).unwrap();
                cr.set_source_rgb(0.20, 0.22, 0.24);
                let _ = cr.paint();
                render(&cr, ui, &layout, &icons, &settings.font_family, scale);
            }
            surface.flush();
            let pixbuf = gtk::gdk::pixbuf_get_from_surface(&surface, 0, 0, w, h).expect("surface to pixbuf");
            pixbuf.new_subpixbuf(0, top, w, h - top).savev(dir.join(format!("{name}.png")), "png", &[]).unwrap();
            surface
        };
        let px = |s: &mut ImageSurface, x: f64, y: f64| -> [u8; 4] {
            let stride = s.stride() as usize;
            let d = s.data().unwrap();
            let i = (y * scale) as usize * stride + (x * scale) as usize * 4;
            [d[i], d[i + 1], d[i + 2], d[i + 3]]
        };
        let boxes = layout::emblem_boxes(&ui.geo, layout.bar);
        let mut rest = render_png(&ui, "rest");
        for (name, st) in [
            ("open-top", wheel::State { level: wheel::Level::Top, sel: Some(0), aim: wheel::Aim::Deg(0.0), ..wheel::State::default() }),
            ("open-session", wheel::State { level: wheel::Level::Session, sel: Some(3), aim: wheel::Aim::Deg(180.0), ..wheel::State::default() }),
            ("open-power", wheel::State { level: wheel::Level::Power, sel: Some(1), aim: wheel::Aim::Deg(300.0), ..wheel::State::default() }),
        ] {
            ui.wheel = st;
            let mut open = render_png(&ui, name);
            for b in boxes {
                for i in 0..16 {
                    for j in 0..16 {
                        let (x, y) = (b.x + b.w * (i as f64 + 0.5) / 16.0, b.y + b.h * (j as f64 + 0.5) / 16.0);
                        assert_eq!(px(&mut rest, x, y), px(&mut open, x, y), "{name}: the emblem at ({x}, {y})");
                    }
                }
            }
        }
    }

    #[test]
    fn the_unfiltered_lists_are_shown_in_the_tabs_order() {
        let mut ui = Ui::new();
        ui.data.apps = ["a", "b", "c"].iter().map(|n| uri_entry(n)).collect();
        ui.data.app_installed = vec![10, 30, 20];
        ui.data.files = ["x", "y"]
            .iter()
            .map(|n| FileCard { uri: format!("file:///{n}"), name: n.to_string(), category: String::new(), source: String::new(), icon: None, icon_key: String::new() })
            .collect();
        ui.data.file_meta = vec![(200, 1), (100, 999)];
        ui.refresh_order();
        let apps = |ui: &Ui| (0..3).map(|j| ui.app_at(j).unwrap().name.clone()).collect::<Vec<_>>();
        let files = |ui: &Ui| (0..2).map(|i| ui.file_at(i).unwrap().name.clone()).collect::<Vec<_>>();
        assert_eq!(apps(&ui), ["a", "b", "c"], "A to Z: the data's own order");
        assert_eq!(files(&ui), ["x", "y"], "newest first: the data's own order");
        let stamp = ui.stamp();
        ui.sorts = ui.sorts.with(Mode::Apps, sort::Sort { order: sort::Order::NewestInstalled, desc: false }).with(Mode::Files, sort::Sort { order: sort::Order::Largest, desc: false });
        ui.refresh_order();
        assert_eq!(apps(&ui), ["b", "c", "a"]);
        assert_eq!(files(&ui), ["y", "x"]);
        assert_ne!(ui.stamp(), stamp, "the order is part of the cached sheet");
        // a typed query in Apps: best match, whatever the order
        ui.mode = Mode::Apps;
        ui.search.query = "c".into();
        ui.refresh_local();
        assert_eq!(ui.search.results_sort, Some(sort::Sorts::default().results), "only Search's results take its order");
    }

    #[test]
    fn a_warp_keeps_its_end_pieces_and_stretches_the_middle() {
        let w = Warp { c0: 0.0, c1: 100.0, lo: 10.0, hi: 90.0, s0: 50.0, s1: 450.0, u: 2.0 };
        assert_eq!(w.at(0.0), 50.0);
        assert_eq!(w.at(10.0), 70.0, "the left piece is 10 local px x 2");
        assert_eq!(w.at(90.0), 430.0, "the right piece is 10 local px x 2");
        assert_eq!(w.at(100.0), 450.0);
        assert_eq!(w.at(50.0), 250.0, "the middle is stretched evenly");
    }

    #[test]
    fn a_swf_gradient_matrix_maps_the_unit_square_onto_the_shape() {
        // the card body gradient: u axis 552 px along x, v axis 38.1 px along y, centre (6.65, 0) in shape space
        let m = pattern_matrix(Matrix::identity(), [0.67387, 0.0, 0.0, 0.04648, 6.65, 0.0]);
        // the shape-space point at the end of the u axis is on the unit circle (SWF_R) of the gradient space
        let (x, y) = m.transform_point(6.65 + 0.67387 * SWF_R, 0.0);
        assert!((x - SWF_R).abs() < 1e-9 && y.abs() < 1e-9, "({x}, {y})");
        let (x, y) = m.transform_point(6.65, 0.04648 * SWF_R);
        assert!(x.abs() < 1e-9 && (y - SWF_R).abs() < 1e-9, "({x}, {y})");
    }

    #[test]
    fn power_labels_fit_between_the_end_caps() {
        // the labels use the body face: the real Tigensu_jpn when installed, else the bundled Slider (the fallback render uses)
        draw::load_bundled_font();
        let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 10, 10).unwrap();
        let cr = Context::new(&surface).unwrap();
        let font = pick_family(&cr, FONT_BODY, FONT_BODY_FALLBACK);
        for pt in [8.0, 10.0, 12.5] {
            let g = Geo::new(&layout::Metrics::new(pt, 8.0, 0.0, None));
            let px = power_label_px(&g, &|s, size| draw::measure_text_width(&cr, s, &font, size));
            // the 22 px icon does not scale, so below 10 pt the labels give way a little (they never overflow)
            eprintln!("power label at {pt} pt: {px:.2} px of {:.2}", g.m.font_px);
            assert!(px >= 0.7 * g.m.font_px, "labels stay legible: {px} px in {font} at {pt} pt");
            assert!(px <= g.m.font_px + 1e-9, "never larger than the default font");
            if pt == 10.0 {
                // Kickoff's LeaveButtons size: the full default font at the owner's 10 pt
                assert!((px - g.m.font_px).abs() < 1e-9, "power labels at Kickoff's size: {px:.2} of {:.2}", g.m.font_px);
            }
            let r = g.power_rect(0);
            for (i, b) in layout::POWER.iter().enumerate() {
                let room = power_room(&g, r, layout::power_ends(i));
                let w = draw::measure_text_width(&cr, b.label, &font, px);
                assert!(w <= room + 0.01, "{} is {w:.1} px wide, room {room:.1} ({font} at {px:.1} px, {pt} pt)", b.label);
            }
        }
    }

    #[test]
    fn tile_labels_fit_two_lines_of_the_cell() {
        // Kickoff reserves the height of 2 label lines: icon + descent + 2 lines + the bottom padding is the cell
        for pt in [8.0, 10.0, 12.5, 16.0] {
            let g = Geo::new(&layout::Metrics::new(pt, 8.0, 0.0, None));
            let bottom = 2.0 * g.small_spacing + layout::ICON_TILE + g.descent + 2.0 * g.line_h;
            assert!(bottom + 2.0 * g.small_spacing <= g.cell + 1e-9, "{pt} pt: {bottom} in a cell of {}", g.cell);
        }
    }

    /// Renders the back button in its three states at 4x (the launcher's size) on the game's black, over black, and over a
    /// busy white background, to scratch/launcher-back/ (for the side-by-side with the game's crops).
    /// `cargo test --release -p normandy-launcher -- --ignored render_back_button`
    #[test]
    #[ignore]
    fn render_back_button() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/launcher-back");
        std::fs::create_dir_all(&dir).unwrap();
        for (look, name) in [(Look::Idle, "normal"), (Look::Hover, "hover"), (Look::Selected, "pressed")] {
            let g = Geo::new(&layout::Metrics::reference());
            let (w, h) = (g.back_w + 20.0, g.back_h + 20.0);
            let scale = 4.0;
            let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, (w * scale) as i32, (h * scale) as i32).unwrap();
            surface.set_device_scale(scale, scale);
            let cr = Context::new(&surface).unwrap();
            cr.set_source_rgb(0.0, 0.0, 0.0);
            let _ = cr.paint();
            paint_back_button(&cr, Rect::new(10.0, 10.0, g.back_w, g.back_h), look, Backing::Translucent);
            let pixbuf = gtk::gdk::pixbuf_get_from_surface(&surface, 0, 0, (w * scale) as i32, (h * scale) as i32).expect("surface to pixbuf");
            pixbuf.savev(dir.join(format!("back-{name}.png")), "png", &[]).unwrap();
        }
    }

    #[test]
    fn the_backing_config_is_parsed() {
        assert_eq!(Backing::DEFAULT, Backing::Opaque);
        assert_eq!(backing_from_conf(""), Backing::Opaque, "no file content: the default");
        assert_eq!(backing_from_conf("backing = blur"), Backing::Blur);
        assert_eq!(backing_from_conf("backing=translucent"), Backing::Translucent);
        assert_eq!(backing_from_conf("  backing =   Opaque  # the default"), Backing::Opaque);
        assert_eq!(backing_from_conf("# backing = blur\nfont = x"), Backing::Opaque, "a commented line is ignored");
        assert_eq!(backing_from_conf("backing = sparkly"), Backing::Opaque, "a bad value keeps the default");
        assert_eq!(backing_from_conf("backing = blur\nbacking = sparkly"), Backing::Blur, "a bad later line does not undo a good one");
        assert_eq!(backing_from_conf("backing = blur\nbacking = translucent"), Backing::Translucent, "the last good line wins");
        assert_eq!(backing_from_conf("backing_x = blur\nother = blur"), Backing::Opaque, "only the key `backing` counts");
    }

    #[test]
    fn the_idle_config_is_parsed() {
        assert_eq!(idle_from_conf(""), Idle::Resident, "no file content: today's behaviour");
        assert_eq!(idle_from_conf("idle = trim"), Idle::Trim);
        assert_eq!(idle_from_conf("  idle=TRIM # smaller when hidden"), Idle::Trim);
        assert_eq!(idle_from_conf("idle = resident"), Idle::Resident);
        assert_eq!(idle_from_conf("# idle = trim"), Idle::Resident, "a commented line is ignored");
        assert_eq!(idle_from_conf("idle = sleepy"), Idle::Resident, "a bad value keeps the default");
        assert_eq!(idle_from_conf("idle = trim\nidle = sleepy"), Idle::Trim, "a bad later line does not undo a good one");
        assert_eq!(idle_from_conf("idle = trim\nidle = resident"), Idle::Resident, "the last good line wins");
        assert_eq!(idle_from_conf("idle_x = trim\nblur = trim"), Idle::Resident, "only the key `idle` counts");
    }

    #[test]
    fn the_power_config_is_parsed() {
        use layout::PowerUi;
        assert_eq!(power_from_conf(""), PowerUi::Wheel, "no key: the wheel");
        assert_eq!(power_from_conf("power = rows"), PowerUi::Rows);
        assert_eq!(power_from_conf("  power=BOTH # rows and wheel"), PowerUi::Both);
        assert_eq!(power_from_conf("power = wheel"), PowerUi::Wheel);
        assert_eq!(power_from_conf("# power = rows"), PowerUi::Wheel, "a commented line is ignored");
        assert_eq!(power_from_conf("power = buttons"), PowerUi::Wheel, "an invalid value: the wheel");
        assert_eq!(power_from_conf("power = rows\npower = nope"), PowerUi::Rows, "a bad later line does not undo a good one");
        assert_eq!(power_from_conf("power = rows\npower = both"), PowerUi::Both, "the last good line wins");
        assert!(PowerUi::Both.rows() && PowerUi::Both.wheel() && !PowerUi::Wheel.rows() && !PowerUi::Rows.wheel());
    }

    #[test]
    fn the_amalgam_mode_and_krunner_configs_are_parsed() {
        assert_eq!(ams_mode_from_conf(""), AmsMode::Exact, "no key: Exact");
        assert_eq!(ams_mode_from_conf("width = 900\namalgam_mode = fuzzy"), AmsMode::Fuzzy);
        assert_eq!(ams_mode_from_conf("amalgam_mode=Both # either"), AmsMode::Both);
        assert_eq!(ams_mode_from_conf("# amalgam_mode = fuzzy"), AmsMode::Exact, "a commented line is ignored");
        assert_eq!(ams_mode_from_conf("amalgam_mode = loose"), AmsMode::Exact, "an invalid value: Exact");
        assert_eq!(ams_mode_from_conf("amalgam_mode = both\namalgam_mode = nope"), AmsMode::Both, "a bad later line does not undo a good one");
        assert_eq!(ams_mode_from_conf("amalgam_mode = both\namalgam_mode = exact"), AmsMode::Exact, "the last good line wins");
        assert_eq!(ams_mode_from_conf("mode = fuzzy"), AmsMode::Exact, "only the key amalgam_mode");
        assert_eq!(krunner_from_conf(""), KrunnerUse::Off, "no key: off");
        assert_eq!(krunner_from_conf("krunner = fallback"), KrunnerUse::Fallback);
        assert_eq!(krunner_from_conf("krunner = on"), KrunnerUse::Off, "only off | fallback");
        assert_eq!(krunner_from_conf("krunner = fallback\nkrunner = off"), KrunnerUse::Off);
    }

    #[test]
    fn the_unavailable_state_shows_only_for_a_file_search() {
        let mut ui = Ui::new();
        ui.ams_status = AmsAvail::Unavailable;
        ui.search.query = "abc".into();
        assert!(!ui.ams_unavailable(), "search_files = prompt: Search without the prefix asks no file search");
        ui.search.query = "/abc".into();
        assert!(ui.ams_unavailable(), "the prefix asks for files");
        ui.search.query = "/ab".into();
        assert!(!ui.ams_unavailable(), "two letters after the prefix never asked Amalgam");
        ui.file_search.when = SearchFiles::Always;
        ui.search.query = "ab".into();
        assert!(!ui.ams_unavailable(), "two letters never asked Amalgam");
        ui.search.query = "abc".into();
        assert!(ui.ams_unavailable(), "always: Search asks for files too");
        ui.mode = Mode::Apps;
        assert!(!ui.ams_unavailable(), "Apps asks no file search");
        ui.mode = Mode::Files;
        assert!(ui.ams_unavailable());
        ui.ams_status = AmsAvail::Starting;
        assert!(!ui.ams_unavailable(), "starting: the search waits instead");
        let stamp = ui.stamp();
        ui.ams_mode = AmsMode::Both;
        assert_ne!(ui.stamp(), stamp, "the toggle is part of the cached sheet");
    }

    #[test]
    fn the_files_tab_shows_the_recent_list_until_three_letters_then_asks_amalgam() {
        use crate::search::{plan_search, KrunnerUse};
        let mut ui = Ui::new();
        ui.mode = Mode::Files;
        let plan = |q: &str| plan_search(KrunnerUse::Off, AmsAvail::Ready, &[], Mode::Files, q, AmsMode::Fuzzy, &FileSearch::default());
        for (q, results, amalgam) in [("", false, false), ("a", false, false), ("ab", false, false), ("abc", true, true), ("  abc ", true, true)] {
            ui.search.query = q.into();
            assert_eq!(ui.results_active(), results, "{q:?}: the result cards replace the recent list");
            assert_eq!(plan(q).amalgam, amalgam, "{q:?}: Amalgam's socket is asked");
            assert!(plan(q).runners.is_empty(), "never KRunner while Amalgam is there");
        }
        ui.mode = Mode::Search;
        ui.search.query = "ab".into();
        assert!(ui.results_active(), "Search shows its app hits from two letters, as before");
    }

    #[test]
    fn the_file_search_configs_are_parsed() {
        let fs = |when, prefix: &str| FileSearch { when, prefix: prefix.into() };
        assert_eq!(file_search_from_conf(""), (fs(SearchFiles::Prompt, "/"), vec![]), "no keys: prompt and /");
        assert_eq!(file_search_from_conf("search_files = always\nfiles_prefix = f "), (fs(SearchFiles::Always, "f"), vec![]), "trimmed");
        assert_eq!(file_search_from_conf("files_prefix = ??"), (fs(SearchFiles::Prompt, "??"), vec![]));
        assert_eq!(file_search_from_conf("files_prefix =   "), (fs(SearchFiles::Prompt, "/"), vec!["files_prefix"]), "empty: the default, said");
        assert_eq!(file_search_from_conf("files_prefix = #"), (fs(SearchFiles::Prompt, "/"), vec!["files_prefix"]), "# starts a comment");
        assert_eq!(file_search_from_conf("search_files = never"), (fs(SearchFiles::Prompt, "/"), vec!["search_files"]));
        assert_eq!(file_search_from_conf("files_prefix = ;\nfiles_prefix ="), (fs(SearchFiles::Prompt, ";"), vec![]), "a bad later line does not undo a good one");
        assert_eq!(file_search_from_conf("# files_prefix =\nsearch_files = always\nsearch_files = prompt").0, fs(SearchFiles::Prompt, "/"), "the last good line wins");
    }

    #[test]
    fn search_is_apps_only_until_the_files_prefix() {
        let mut ui = Ui::new();
        // one real (command-line made) GIO app, so it counts as an application (as search.rs's `app_entry`)
        let info = gtk::gio::AppInfo::create_from_commandline("kcalc", Some("Kcalc"), gtk::gio::AppInfoCreateFlags::NONE).unwrap();
        let text = crate::data::AppText { commandline: "kcalc".into(), ..Default::default() };
        ui.data.apps = vec![crate::data::Entry { text, name: "Kcalc".into(), icon: None, icon_key: String::new(), launch: crate::data::Launch::App(info) }];
        let name = ui.data.apps[0].name.clone();
        // without the prefix: the app hits, nothing waits for files, the bar as before
        ui.search.query = name.clone();
        ui.refresh_local();
        assert!(ui.results_active());
        assert!(!ui.search.hits.is_empty(), "{name:?}: the app hits");
        assert!(!ui.files_prefixed());
        assert_eq!(with_files_marker(&ui, true, "1 result".into(), "x".into()), ("1 result".into(), "x".into()));
        // the prefix, under three letters after it: the pins stay, the bar asks for more
        ui.search.query = "/ ab".into();
        ui.refresh_local();
        assert!(ui.files_prefixed());
        assert!(!ui.results_active(), "two letters after the prefix: the pins stay");
        assert_eq!(with_files_marker(&ui, false, "3 pinned".into(), "A to Z".into()), ("Files: type 3 letters".into(), "A to Z".into()));
        // the prefix and the app's name: no app hits (files only), the stripped text goes to Amalgam
        ui.search.query = format!("/{name}");
        ui.refresh_local();
        assert!(ui.results_active());
        assert!(ui.search.hits.is_empty(), "behind the prefix no app hits");
        assert_eq!(with_files_marker(&ui, true, "Searching…".into(), "".into()), ("Files: Searching…".into(), "".into()));
        let sent = search::parse_json(&ui.amalgam_request(9)).unwrap();
        assert_eq!(sent.get("query").and_then(search::Json::as_str), Some(name.as_str()), "the prefix taken off");
        ui.search.query = "/  my notes  ".into();
        let sent = search::parse_json(&ui.amalgam_request(9)).unwrap();
        assert_eq!(sent.get("query").and_then(search::Json::as_str), Some("my notes"), "and the spaces round it");
        // always: the app hits again without the prefix; the prefix still files only
        ui.file_search.when = SearchFiles::Always;
        ui.search.query = name.clone();
        ui.refresh_local();
        assert!(!ui.search.hits.is_empty());
        ui.search.query = format!("/{name}");
        ui.refresh_local();
        assert!(ui.search.hits.is_empty() && ui.files_prefixed());
        // Files: the prefix is taken off too, but the bar is the tab's own; Apps: it is just text
        ui.mode = Mode::Files;
        ui.search.query = "/notes".into();
        assert!(ui.results_active() && !ui.files_prefixed());
        assert_eq!(search::parse_json(&ui.amalgam_request(1)).unwrap().get("query").and_then(search::Json::as_str), Some("notes"));
        ui.search.query = "/ab".into();
        assert!(!ui.results_active(), "Files counts the letters after the prefix");
        ui.mode = Mode::Apps;
        ui.search.query = "/notes".into();
        assert!(!ui.files_prefixed());
        // a custom prefix
        ui.mode = Mode::Search;
        ui.file_search = file_search_from_conf("files_prefix = f ").0;
        ui.search.query = "f notes".into();
        assert!(ui.files_prefixed() && ui.results_active());
        assert_eq!(search::parse_json(&ui.amalgam_request(1)).unwrap().get("query").and_then(search::Json::as_str), Some("notes"));
    }

    #[test]
    fn the_toggle_is_in_every_tab() {
        let mut ui = Ui::new();
        for mode in Mode::ALL {
            ui.mode = mode;
            let layout = ui.layout();
            for m in AmsMode::ALL {
                assert!(layout.rect_of(Target::SearchMode(m)).is_some(), "{mode:?} has the {m:?} button");
            }
        }
    }

    #[test]
    fn highlight_ranges_follow_the_wrapped_lines() {
        let lines = vec!["Visual Studio".to_string(), "Code".to_string()];
        assert_eq!(line_ranges("Visual Studio Code", &lines, &[(0, 1), (7, 8), (14, 18)]), vec![vec![(0, 1), (7, 8)], vec![(0, 4)]]);
        // a range across the line break is cut in two
        assert_eq!(line_ranges("Visual Studio Code", &lines, &[(10, 16)]), vec![vec![(10, 13)], vec![(0, 2)]]);
        // a cut line keeps only what is shown
        let cut = vec!["Visua…".to_string()];
        assert_eq!(line_ranges("Visualisation", &cut, &[(3, 9)]), vec![vec![(3, 5)]]);
        assert_eq!(line_ranges("A  B", &["A B".to_string()], &[(0, 1)]), vec![Vec::<(usize, usize)>::new()], "a line not found is not highlighted");
    }

    #[test]
    fn the_backdrop_config_is_parsed() {
        assert_eq!(Backdrop::DEFAULT, Backdrop::None, "transparent like Kickoff (owner, 2026-11-21)");
        assert_eq!(backdrop_from_conf(""), Backdrop::None);
        assert_eq!(backdrop_from_conf("backdrop = none"), Backdrop::None);
        assert_eq!(backdrop_from_conf("  backdrop=GameOver # the death screen"), Backdrop::GameOver, "still there when asked for");
        assert_eq!(backdrop_from_conf("# backdrop = gameover"), Backdrop::None, "a commented line is ignored");
        assert_eq!(backdrop_from_conf("backdrop = red"), Backdrop::None, "a bad value keeps the default");
        assert_eq!(backdrop_from_conf("backdrop = gameover\nbackdrop = red"), Backdrop::GameOver, "a bad later line does not undo a good one");
        assert_eq!(backdrop_from_conf("backdrop = none\nbacking = blur"), Backdrop::None, "other keys do not count");
        assert_eq!(backing_from_conf("backdrop = none"), Backing::Opaque, "nor does backdrop count as backing");
        assert!((GAMEOVER_GAME_ALPHA - 229.0 / 255.0).abs() < 1e-12 && GAMEOVER_RGB == 0, "shape 1 at rest: black a229");
        assert!(GAMEOVER_ALPHA < GAMEOVER_GAME_ALPHA, "the owner's lighter black lets the blur show through");
    }

    #[test]
    fn the_scroll_is_cut_between_the_title_strip_and_the_lists_and_between_the_lists_and_the_bar() {
        for (extra, extra_h) in [(0.0, 0.0), (388.0, 64.0)] {
            for mode in [Mode::Search, Mode::Apps] {
                let g = Geo::with_extras(&layout::Metrics::reference(), extra, extra_h);
                let (top_end, bottom_start) = scroll_split(&g, g.bar(mode));
                assert_eq!((top_end.fract(), bottom_start.fract()), (0.0, 0.0), "whole logical px");
                // clear of the title strip (it ends at 121.5 x s) and of the first row of tiles (135 x s)
                assert!(top_end > g.plate.y + g.k * (311.3 - 272.75) && top_end < g.pin_view.y, "{top_end}");
                // clear of the bottom strip (it starts 8.85 stage px above the bar) and below the lists
                let view_bottom = if mode == Mode::Search { g.pin_view.bottom() } else { g.main_view.bottom() };
                assert!(bottom_start < g.bar(mode).y - g.k * 8.85 && bottom_start > view_bottom, "{bottom_start} vs {view_bottom}");
                assert!(bottom_start <= g.sheet_h as f64);
            }
        }
    }

    #[test]
    fn the_top_part_starts_on_the_bottom_part_and_rises_by_the_gap() {
        let split = (122.0, 484.0);
        assert_eq!(scroll_shift(split, 0.0, 2.0), 362.0, "rolled up: the top part touches the bottom part");
        assert_eq!(scroll_shift(split, 1.0, 2.0), 0.0, "open: in place");
        assert_eq!(scroll_shift(split, 0.5, 2.0), 181.0);
        // whole device px: at scale 2 a shift is a multiple of 0.5
        for i in 0..=100 {
            let s = scroll_shift(split, i as f64 / 100.0, 2.0);
            assert_eq!((s * 2.0).fract(), 0.0, "{s}");
        }
        // it never rises past its place nor sinks below the bottom part
        assert_eq!(scroll_shift(split, -3.0, 2.0), 362.0);
        assert_eq!(scroll_shift(split, 4.0, 2.0), 0.0);
        // a degenerate split has no gap
        assert_eq!(scroll_shift((300.0, 200.0), 0.0, 1.0), 0.0);
    }

    #[test]
    fn the_rolled_up_scroll_starts_entirely_below_the_screen_and_slides_up_to_its_place() {
        // an 800 px screen, the 768 px sheet centred (top 16), cuts at 122 / 484: the rolled-up scroll spans sheet rows 362..768
        let (surface_h, top, split) = (800.0, 16.0, (122.0, 484.0));
        let rolled_top = top + 362.0;
        let d0 = scroll_slide(surface_h, top, split, 0.0, 2.0, false);
        assert_eq!(rolled_top + d0, surface_h, "its top edge is exactly at the screen's bottom edge: nothing shows");
        assert_eq!(scroll_slide(surface_h, top, split, 1.0, 2.0, false), 0.0, "in place");
        let d: Vec<f64> = (0..=100).map(|i| scroll_slide(surface_h, top, split, i as f64 / 100.0, 2.0, false)).collect();
        assert!(d.windows(2).all(|w| w[1] <= w[0]), "it only rises");
        assert!(d.iter().all(|x| (x * 2.0).fract() == 0.0), "whole device px");
        // the slices carry the slide on top of the shift, and keep their heights
        let f = AnimFrame { left: 0.0, top, sheet: (800.0, 768.0), split, shift: 362.0, reveal: 768.0, slide: d0, fade: 1.0, dim: false };
        let s = scroll_slices(&f);
        assert_eq!(s, vec![(0.0, 122.0, 362.0 + d0), (484.0, 768.0, d0)]);
    }

    #[test]
    fn the_files_only_popup_slides_down_from_the_top_and_unfolds_downward() {
        let split = (122.0, 484.0);
        // the top edge: the folded title/search bar starts entirely above the surface, its bottom edge at the top edge
        assert_eq!(scroll_slide(800.0, 0.0, split, 0.0, 2.0, true), -122.0, "above the top edge");
        assert_eq!(scroll_slide(800.0, 0.0, split, 1.0, 2.0, true), 0.0, "in place");
        let d: Vec<f64> = (0..=100).map(|i| scroll_slide(800.0, 0.0, split, i as f64 / 100.0, 2.0, true)).collect();
        assert!(d.windows(2).all(|w| w[1] >= w[0]), "it only comes down");
        assert!(d.iter().all(|x| (x * 2.0).fract() == 0.0), "whole device px");
        // folded: only the top part (the title/search bar) is revealed; unfold: the sheet is revealed downward from it
        let (top_shift, top_reveal) = scroll_unfold(split, 700.0, 0.0, 2.0, true);
        assert_eq!((top_shift, top_reveal), (0.0, 122.0), "the top part at its place, nothing below it");
        let (_, top_half) = scroll_unfold(split, 700.0, 0.5, 2.0, true);
        assert_eq!(top_half, 411.0, "half the sheet, measured from the top edge");
        assert_eq!(scroll_unfold(split, 700.0, 1.0, 2.0, true), (0.0, 700.0), "the whole sheet");
        // from the bottom the top part moves onto the bottom part as before, and the reveal starts at that seam
        assert_eq!(scroll_unfold(split, 700.0, 0.0, 2.0, false), (362.0, 484.0));
        assert_eq!(scroll_unfold(split, 700.0, 1.0, 2.0, false), (0.0, 700.0));
        // the folded frame carries only the bar, at the top edge
        let folded = AnimFrame { left: 0.0, top: 0.0, sheet: (800.0, 700.0), split, shift: 0.0, reveal: 122.0, slide: 0.0, fade: 1.0, dim: false };
        assert_eq!(scroll_slices(&folded), vec![(0.0, 122.0, 0.0)], "nothing below the title/search bar");
        // half unfolded: the rows from the bar down to the reveal, no bottom part yet
        let half = AnimFrame { reveal: 411.0, ..folded };
        assert_eq!(scroll_slices(&half), vec![(0.0, 122.0, 0.0), (122.0, 411.0, 0.0)]);
        // the factor 0 fold is instant: the caller's fold Anim is Open at once, and Hidden at once
        let mut fold = crate::anim::Anim::new();
        fold.set_factor(0.0);
        assert!(!fold.show(), "nothing moves, no tick clock");
        assert_eq!(fold.phase(), crate::anim::Phase::Open);
        assert_eq!(fold.progress(), 1.0);
        assert!(!fold.hide());
        assert_eq!(fold.phase(), crate::anim::Phase::Hidden);
    }

    #[test]
    fn the_three_slices_tile_the_gap_without_overlap_and_without_scaling() {
        let frame = |shift: f64| AnimFrame { left: 100.0, top: 50.0, sheet: (800.0, 700.0), split: (122.0, 484.0), shift, reveal: 700.0, slide: 0.0, fade: 1.0, dim: false };
        // at rest: top and bottom parts in place, the middle between them, all rows covered once
        assert_eq!(scroll_slices(&frame(0.0)), vec![(0.0, 122.0, 0.0), (122.0, 484.0, 0.0), (484.0, 700.0, 0.0)]);
        // half way: the top part is 181 lower, the middle shows the rows from where the top part now ends down to the bottom part
        assert_eq!(scroll_slices(&frame(181.0)), vec![(0.0, 122.0, 181.0), (303.0, 484.0, 0.0), (484.0, 700.0, 0.0)]);
        // rolled up: the top part ends exactly where the bottom part starts, nothing of the middle shows
        let rolled = scroll_slices(&frame(362.0));
        assert_eq!(rolled, vec![(0.0, 122.0, 362.0), (484.0, 700.0, 0.0)]);
        assert_eq!(122.0 + 362.0, 484.0, "touching");
        // every slice keeps its height (never scaled)
        for shift in [0.0, 100.0, 181.0, 300.0] {
            let s = scroll_slices(&frame(shift));
            assert_eq!(s[0].1 - s[0].0, 122.0);
            assert_eq!(s.last().map(|x| x.1 - x.0), Some(216.0));
        }
    }

    #[test]
    fn the_blur_config_is_parsed() {
        assert_eq!(blur_from_conf(""), BLUR_DEFAULT, "no file content: the default");
        assert!(!BLUR_DEFAULT, "off for now (owner, 2026-11-20)");
        assert!(!blur_from_conf("blur = off"));
        assert!(blur_from_conf("blur=ON # the blur"));
        assert!(!blur_from_conf("  blur =  False"));
        assert!(blur_from_conf("blur = 1"));
        assert!(blur_from_conf("blur = yes"));
        assert_eq!(blur_from_conf("# blur = on"), BLUR_DEFAULT, "a commented line is ignored (the default)");
        assert_eq!(blur_from_conf("blur = maybe"), BLUR_DEFAULT, "a bad value keeps the default");
        assert!(!blur_from_conf("blur = off\nblur = maybe"), "a bad later line does not undo a good one");
        assert!(blur_from_conf("blur = off\nblur = on"), "the last good line wins");
        assert_eq!(blur_from_conf("backing = blur\nblurry = on"), BLUR_DEFAULT, "only the key `blur` counts, backing = blur is another key");
    }

    /// No seam: inside both stretch bands every pixel column of the frame equals its neighbour (within 1 / 255 per
    /// channel), at the base width and wider, for the opaque and the translucent backing. A band in device px is
    /// (l0 .. l1 + extra / 2) and (r0 + extra / 2 .. r1 + extra); one column at each band edge is left out.
    #[test]
    fn the_stretch_bands_have_no_seam() {
        let scale = 2.0;
        for backing in [Backing::Opaque, Backing::Translucent] {
            for extra in [0.0, 100.0, 333.3] {
                let g = Geo::with_extra(&layout::Metrics::reference(), extra);
                let mut surface = render_frame_only(&g, backing, scale);
                surface.flush();
                let (h, stride) = (surface.height() as usize, surface.stride() as usize);
                let data = surface.data().unwrap();
                let w = g.xw;
                let bands = [(w.l0, w.l1 + extra / 2.0), (w.r0 + extra / 2.0, w.r1 + extra)];
                let mut checked = 0;
                for (a, b) in bands {
                    let (c0, c1) = ((a * scale).ceil() as usize + 1, (b * scale).floor() as usize - 2);
                    assert!(c1 > c0 + 10, "a band of some width: {a}..{b}");
                    for c in c0..c1 {
                        for y in 0..h {
                            let (p, q) = (y * stride + c * 4, y * stride + (c + 1) * 4);
                            for ch in 0..4 {
                                let d = (data[p + ch] as i32 - data[q + ch] as i32).abs();
                                assert!(d <= 1, "{backing:?} extra {extra}: columns {c} / {} differ by {d} at row {y}", c + 1);
                            }
                        }
                        checked += 1;
                    }
                }
                assert!(checked > 100, "{checked} columns checked");
                // the top strip's gradient is drawn at every width (it once vanished on a wide sheet): its lit row
                // (local y -276, under the plate) is blue, not the black ground
                let f = frame_geom(&g, g.bar_search);
                let (x, y) = f.t(0.0, -276.0);
                let p = (y * scale) as usize * stride + (x * scale) as usize * 4;
                assert!(data[p] > 40, "{backing:?} extra {extra}: the top strip is lit (blue {})", data[p]);
            }
        }
    }

    /// No seam in the vertical stretch. The panel's glow and the rails' ramps are laid over the new length (re-mapped, not
    /// cut into bands: they are not flat anywhere), so the checks are: (1) what hangs from the top (plate, top strip) is
    /// pixel-identical at every height, and what hangs from the bottom (bar, bottom strip) is identical, moved down by
    /// `extra_h` (central columns, between the rails); (2) between them, and along a rail's straight middle, neighbouring
    /// pixel rows differ by at most 1 / 255 per channel, i.e. no step where the stretch happens, at 0, 100 and 250 px taller.
    #[test]
    fn the_height_stretch_has_no_seam() {
        let scale = 2.0;
        let m = layout::Metrics::reference();
        for backing in [Backing::Opaque, Backing::Translucent] {
            let render = |extra_h: f64| {
                let g = Geo::with_extras(&m, 0.0, extra_h);
                let surface = render_frame_only(&g, backing, scale);
                surface.flush();
                (g, surface)
            };
            let (g0, mut s0) = render(0.0);
            let (stride, d0) = (s0.stride() as usize, s0.data().unwrap().to_vec());
            for extra_h in [0.0, 100.0, 250.0] {
                let (g, mut surface) = render(extra_h);
                assert_eq!(g.sheet_h as f64, g0.sheet_h as f64 + extra_h);
                let d = surface.data().unwrap().to_vec();
                let f = frame_geom(&g, g.bar_search);
                let f0 = frame_geom(&g0, g0.bar_search);
                // central columns (the interior's flat middle, clear of the rails and the emblems)
                let (c0, c1) = ((g.sx(560.0) * scale) as usize, (g.sx(720.0) * scale) as usize);
                // (1) the top: from the top of the sheet down to the panel's top; the bottom: from the bar's top down
                let top_rows = (f.interior.y * scale) as usize - 2;
                let bar_rows = ((g0.bar_search.y * scale) as usize + 2)..(g0.sheet_h as f64 * scale) as usize;
                let shift = (extra_h * scale) as usize;
                assert_eq!(f0.interior.y, f.interior.y, "the panel starts where it did");
                for y in 0..top_rows {
                    for c in c0..c1 {
                        for ch in 0..4 {
                            let (p, q) = (y * stride + c * 4 + ch, y * stride + c * 4 + ch);
                            assert_eq!(d[p], d0[q], "{backing:?} +{extra_h}: top row {y} column {c} unchanged");
                        }
                    }
                }
                for y in bar_rows {
                    for c in c0..c1 {
                        for ch in 0..4 {
                            let (p, q) = ((y + shift) * stride + c * 4 + ch, y * stride + c * 4 + ch);
                            assert_eq!(d[p], d0[q], "{backing:?} +{extra_h}: bar row {y} column {c} only moved down");
                        }
                    }
                }
                // (2) smooth between the top strip and the bar, in the central columns and along a rail's middle
                let rail = Layout::build(&layout::Input { geo: g, mode: Mode::Search, pins: 0, apps: 0, files: 0, hits: 0, results: false, scroll: [0.0; 3], emblems: true, files_only: false }).rails()[0];
                let rail_c = ((rail.x + rail.w / 2.0) * scale) as usize;
                // from under the top strip (local y -272.75) to above the bottom strip (local y 184.8)
                let (y0, y1) = ((f.t(0.0, -272.75).1 * scale) as usize + 4, (f.b(0.0, 184.8).1 * scale) as usize - 4);
                let mut checked = 0;
                for y in y0..y1 {
                    for c in (c0..c1).step_by(7).chain(std::iter::once(rail_c)) {
                        for ch in 0..4 {
                            let (p, q) = (y * stride + c * 4 + ch, (y + 1) * stride + c * 4 + ch);
                            let dd = (d[p] as i32 - d[q] as i32).abs();
                            assert!(dd <= 1, "{backing:?} +{extra_h}: rows {y} / {} differ by {dd} in column {c}", y + 1);
                        }
                        checked += 1;
                    }
                }
                assert!(checked > 1000, "{checked} pixels checked");
            }
        }
    }

    /// A press is on the art when it is on a piece's outline (or a resize grip); anything else of the sheet, and all of the
    /// rest of a full-screen surface, is the backdrop.
    #[test]
    fn the_backdrop_is_whatever_is_outside_the_art() {
        for (extra, extra_h) in [(0.0, 0.0), (200.0, 120.0)] {
            // the power rows (`power = rows`): the case with the most art under the bar
            let g = Geo::with_extras(&layout::Metrics::reference().with_power(layout::PowerUi::Rows), extra, extra_h);
            let input = |mode| layout::Input { geo: g, mode, pins: 3, apps: 3, files: 3, hits: 0, results: false, scroll: [0.0; 3], emblems: true, files_only: false };
            let l = Layout::build(&input(Mode::Search));
            let [left, _] = l.rails();
            assert!(on_art(&l, g.tab_rect(Mode::Apps).cx(), g.tab_rect(Mode::Apps).cy()), "a tab");
            assert!(on_art(&l, g.close.cx(), g.close.cy()), "the back button");
            assert!(on_art(&l, g.plate.cx(), g.plate.cy()), "the plate");
            assert!(on_art(&l, g.power_rect(3).cx(), g.power_rect(3).cy()), "a power button");
            assert!(on_art(&l, g.pin_view.cx(), g.pin_view.cy()), "the interior between the rails");
            assert!(on_art(&l, left.cx(), left.cy()), "a rail");
            assert!(on_art(&l, left.x - 4.0, left.cy()), "a resize grip counts as art");
            assert!(!on_art(&l, -50.0, -50.0), "far outside the sheet (the full-screen backdrop)");
            assert!(!on_art(&l, g.sheet_w as f64 + 300.0, g.sheet_h as f64 / 2.0), "right of the sheet");
            assert!(!on_art(&l, 2.0, g.sheet_h as f64 / 2.0), "the sheet's own transparent margin");
            // the empty stretch of the tab row (between the last tab and the return button), just above the plate
            let gap_x = (g.tab_rect(Mode::Files).right() + g.close.x) / 2.0;
            assert!(!on_art(&l, gap_x, g.plate.y - 4.0), "the gap between the tab row and the plate");
            // the power rows exist only in Search: in Apps the spot of a power button (between the bar and the sheet's
            // bottom, past the bottom grip) is backdrop again
            let apps = Layout::build(&input(Mode::Apps));
            assert!(on_art(&l, g.power_rect(7).cx(), g.power_rect(7).cy()));
            assert!(!on_art(&apps, g.plate.cx(), apps.art_bottom + layout::RESIZE_GRAB * g.s + 0.5), "under the bar and its grip");
        }
    }

    #[test]
    fn the_path_parser_reads_lines_and_curves() {
        let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 10, 10).unwrap();
        let cr = Context::new(&surface).unwrap();
        svg_path(&cr, "M1 1 L5 1 5 5 Q5 8 2 8 Z", &|x, y| (x, y));
        let (x0, y0, x1, y1) = cr.path_extents().unwrap();
        assert_eq!((x0, y0, x1, y1), (1.0, 1.0, 5.0, 8.0));
    }

    #[test]
    fn the_filesearch_from_config_is_parsed() {
        assert_eq!(filesearch_from_conf(""), FilesFrom::Top, "no key: top");
        assert_eq!(filesearch_from_conf("filesearch_from = top"), FilesFrom::Top);
        assert_eq!(filesearch_from_conf("filesearch_from=bottom # drop down? no, rise"), FilesFrom::Bottom);
        assert_eq!(filesearch_from_conf("# filesearch_from = bottom"), FilesFrom::Top, "a comment is ignored");
        assert_eq!(filesearch_from_conf("filesearch_from = left"), FilesFrom::Top, "an invalid value keeps the default");
        assert_eq!(filesearch_from_conf("filesearch_from = bottom\nfilesearch_from = nope"), FilesFrom::Bottom, "a bad later line does not undo a good one");
        assert_eq!(FilesFrom::Top.as_str(), "top");
        assert_eq!(FilesFrom::Bottom.as_str(), "bottom");
    }

    #[test]
    fn the_files_only_popup_switches_modes_and_folds_on_empty_text() {
        let mut ui = Ui::new();
        ui.mode = Mode::Apps;
        ui.set_files_only(true);
        assert_eq!(ui.mode, Mode::Files, "files only: the Files tab");
        assert!(ui.files_folded(), "empty: folded to the title/search bar");
        let scope = ui.scope();
        assert!(!scope.apps && scope.files, "files, never apps");
        ui.search.query = "r".to_string();
        assert!(!ui.files_folded(), "one character: unfolded");
        ui.search.query.clear();
        assert!(ui.files_folded(), "cleared: folded again");
        ui.set_files_only(false);
        assert_eq!(ui.mode, Mode::Search, "back to the normal Search tab");
        assert!(!ui.files_folded());
    }
}
