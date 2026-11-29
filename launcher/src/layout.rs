//! The launcher's geometry: where everything sits inside the sheet (logical pixels), computed from plain numbers so it
//! can be unit-tested and shared by drawing and mouse hit-testing. The horizontal positions are the game's own loot
//! screen (Mass Effect 1 "Recovered Items" movie, a 1280 x 720 stage) times `K`, centred on the sheet (stage x 640 is the
//! sheet's middle); the vertical stack is re-laid: the pieces keep the game's sizes x `K` and only the list between the
//! title plate and the bottom bar is shorter than in the game.
//!
//! Everything scales with the system's font size, like KDE's Kickoff: `Metrics` turns the point sizes of System Settings
//! into logical px and a UI scale `s` (1.0 at the default 10 pt = 13.33 px), and `Geo::new` derives every size from it.
//! The sheet at s = 1 is 840 x 704 with `K` = 1.7. Icon sizes do NOT scale (Kirigami's iconSizes are fixed): 48 for the
//! tiles, 32 for the cards, 22 for the power buttons.

use crate::wheel;

/// The default font (10 pt at 96 dpi) in logical px: the size at which the scale is 1.
pub const REF_FONT_PX: f64 = 40.0 / 3.0;
/// The sheet at s = 1 (also the base of the fit-on-screen cap).
pub const BASE_W: f64 = 840.0;
pub const BASE_H: f64 = 704.0;
/// Sheet px per stage px at s = 1: the game's loot block (rails to rails, 470 stage px) becomes 799 sheet px.
pub const BASE_K: f64 = 1.7;
/// The title plate's top-corner cut, horizontally, in the art's units (FR_PLATE in view.rs: -223.55 -> -214.2 and
/// 207.75 -> 217.1, both 9.35); x `k` on screen.
pub const PLATE_CHAMFER: f64 = 9.35;
/// Kirigami.Units.iconSizes.large / medium / smallMedium: fixed logical sizes, whatever the font.
pub const ICON_TILE: f64 = 48.0;
pub const ICON_LIST: f64 = 32.0;
pub const ICON_POWER: f64 = 22.0;
/// Fraction of the screen the sheet may fill at most.
const SCREEN_FILL: f64 = 0.96;

/// Qt's point -> logical px: pt * dpi / 72, with the dpi System Settings forces (kcmfonts forceFontDPI) when it is above 0,
/// else 96.
pub fn pt_to_px(pt: f64, forced_dpi: f64) -> f64 {
    let dpi = if forced_dpi > 0.0 { forced_dpi } else { 96.0 };
    pt * dpi / 72.0
}

/// The largest scale at which the sheet (840 x 704 at s = 1) fits a screen of `w` x `h` logical px.
pub fn max_scale(w: f64, h: f64) -> f64 {
    (w / BASE_W).min(h / BASE_H) * SCREEN_FILL
}

/// The extra width (logical px, >= 0) for a requested sheet width `width` (None: the base width) at scale `s`: never
/// narrower than the base sheet (840 x s), never wider than `SCREEN_FILL` of the screen width `screen_w` (if known).
pub fn extra_for_width(width: Option<f64>, s: f64, screen_w: Option<f64>) -> f64 {
    let base = BASE_W * s;
    let max = screen_w.map_or(f64::INFINITY, |w| w * SCREEN_FILL).max(base);
    width.unwrap_or(base).clamp(base, max) - base
}

/// The sheet width a resize drag asks for: the window stays centred, so the pointer at `x` (px from the sheet's left edge,
/// the sheet being `cur_w` wide) wants the edge it holds at `margin` px beyond it, on both sides of the middle.
pub fn drag_width(x: f64, cur_w: f64, margin: f64) -> f64 {
    2.0 * ((x - cur_w / 2.0).abs() + margin)
}

/// The extra height (logical px, >= 0) for a requested sheet height `height` (None: the base height `base_h`, which is
/// 704 x s plus what the fonts add): never shorter than the base sheet, never taller than `SCREEN_FILL` of the output's
/// height `screen_h` (if known). The vertical twin of `extra_for_width`.
pub fn extra_for_height(height: Option<f64>, base_h: f64, screen_h: Option<f64>) -> f64 {
    let max = screen_h.map_or(f64::INFINITY, |h| h * SCREEN_FILL).max(base_h);
    height.unwrap_or(base_h).clamp(base_h, max) - base_h
}

/// The sheet height a resize drag asks for: the same maths as `drag_width`, on the vertical axis (`y` and `cur_h` are
/// the pointer's y and the height of the area the sheet is centred in: the SURFACE, not the sheet).
pub fn drag_height(y: f64, cur_h: f64, margin: f64) -> f64 {
    drag_width(y, cur_h, margin)
}

/// How far the pointer `p` was inside the sheet's edge when a resize drag began (negative: outside it), on one axis:
/// the sheet (`sheet_len` long) is centred in a surface `surface_len` long, and `p` is measured from the surface's start.
pub fn drag_margin(p: f64, surface_len: f64, sheet_len: f64) -> f64 {
    sheet_len / 2.0 - (p - surface_len / 2.0).abs()
}

/// Where the sheet's top-left corner sits in the surface (logical px, whole): with the full-screen death-screen backdrop
/// the sheet is centred in the surface (rounded to whole px so the art's lines stay crisp); otherwise the surface IS the
/// sheet and nothing moves.
pub fn sheet_offset(full_screen: bool, surface: (f64, f64), sheet: (f64, f64)) -> (f64, f64) {
    if !full_screen {
        return (0.0, 0.0);
    }
    (((surface.0 - sheet.0) / 2.0).round().max(0.0), ((surface.1 - sheet.1) / 2.0).round().max(0.0))
}

/// `sheet_offset`, except that a sheet `from_top` hangs from the surface's top edge (centred horizontally, y = 0): the
/// files-only pop-up from the top. From the bottom it is the normal centred sheet.
pub fn sheet_offset_from(full_screen: bool, surface: (f64, f64), sheet: (f64, f64), from_top: bool) -> (f64, f64) {
    if !full_screen {
        return (0.0, 0.0);
    }
    let (x, y) = sheet_offset(true, surface, sheet);
    (x, if from_top { 0.0 } else { y })
}

/// A surface point in sheet coordinates (what `Layout` hit-tests): the offset taken off.
pub fn to_sheet(p: (f64, f64), offset: (f64, f64)) -> (f64, f64) {
    (p.0 - offset.0, p.1 - offset.1)
}

/// Whether (x, y) is inside the polygon `poly` (even-odd rule).
pub fn polygon_contains(poly: &[(f64, f64)], x: f64, y: f64) -> bool {
    let mut inside = false;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        if (a.1 > y) != (b.1 > y) && x < a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            inside = !inside;
        }
    }
    inside
}

/// Which sides of the sheet a resize grip (the pointer's place) holds. Two sides at once (one horizontal, one vertical) is
/// a corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Grip {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

impl Grip {
    pub fn horizontal(self) -> bool {
        self.left || self.right
    }

    pub fn vertical(self) -> bool {
        self.top || self.bottom
    }

    pub fn any(self) -> bool {
        self.horizontal() || self.vertical()
    }

    /// The cursor name: ew / ns for an edge, nwse / nesw for the corners (top-left and bottom-right lean the same way).
    pub fn cursor(self) -> Option<&'static str> {
        match (self.horizontal(), self.vertical()) {
            (false, false) => None,
            (true, false) => Some("ew-resize"),
            (false, true) => Some("ns-resize"),
            (true, true) => Some(if self.left == self.top { "nwse-resize" } else { "nesw-resize" }),
        }
    }
}

/// The two stretch bands (stage x) where the sheet widens: every frame piece is uniform along x there (no bevel, notch,
/// corner or horizontal gradient step). In the frame's local x (stage 643.45 = 0): left -60.5..-41 (between the left lit
/// half's gradient end at -61 and the bar notch at -40.4), right 33..53 (between the notch at 32.6 and the right lit
/// half's gradient start at 53.2); both inside the strips' straight middle (-175.75..168.8) and the interior backdrop's
/// flat part (-69..53.8).
pub const BAND_L: (f64, f64) = (643.45 - 60.5, 643.45 - 41.0);
pub const BAND_R: (f64, f64) = (643.45 + 33.0, 643.45 + 53.0);

/// The horizontal stretch of the sheet (sheet x of the base layout -> sheet x of the wider one): left of the left band
/// nothing moves; each band widens by half the extra width; between the bands (the centre features: notch, title) things
/// move by half of it; right of the right band by all of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct XWarp {
    pub l0: f64,
    pub l1: f64,
    pub r0: f64,
    pub r1: f64,
    pub extra: f64,
}

impl XWarp {
    pub fn at(&self, x: f64) -> f64 {
        let h = self.extra / 2.0;
        if x <= self.l0 {
            x
        } else if x < self.l1 {
            self.l0 + (x - self.l0) * (self.l1 - self.l0 + h) / (self.l1 - self.l0)
        } else if x <= self.r0 {
            x + h
        } else if x < self.r1 {
            self.r0 + h + (x - self.r0) * (self.r1 - self.r0 + h) / (self.r1 - self.r0)
        } else {
            x + self.extra
        }
    }
}

/// The font sizes (logical px) and the UI scale everything derives from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// The UI scale: default font px / 13.33, limited so the sheet fits the screen.
    pub s: f64,
    /// Kirigami.Theme.defaultFont's size and Kirigami.Theme.smallFont's size (both scaled down by the same factor as `s`
    /// when the fit-on-screen cap bites, so text and geometry stay in proportion).
    pub font_px: f64,
    pub small_px: f64,
    /// The icons' size factor: 1 = Kickoff's fixed icon sizes (48 / 32 / 22 px, which do not follow the font in KDE); the
    /// launcher's own `scale` (launcher.conf) sets it so the icons shrink with everything else (`with_icon_scale`).
    pub icon_scale: f64,
    /// The system's font sizes (default, small) before the launcher's own `scale`: the search results' text never goes
    /// below them (owner, 2026-11-21). Equal to `font_px` / `small_px` unless `with_text_floor` sets them.
    pub text_floor: (f64, f64),
    /// How the session / power actions are offered (launcher.conf `power`): it decides whether the two button rows take
    /// room under Search's bar, so the sheet's height depends on it.
    pub power: PowerUi,
    /// The icon-size level of each tab's list (launcher.conf `size_pins` / `size_apps` / `size_files`; `Sizes`).
    pub sizes: Sizes,
}

/// How many icon-size levels each list has (nine, about 10 % apart), and the one that is today's size (level 3).
pub const SIZE_LEVELS: u8 = 9;
pub const SIZE_DEFAULT: u8 = 3;
/// Cell width and icon of each level relative to today's size (level 3). The ends are Tettegouche's smallest and largest
/// pairs, cell 96 / icon 36 and 196 / 96, against today's 126 / 52 (layout-spec.md §3); between them the steps are
/// geometric (each level the previous times a constant): 3 steps from the smallest up to 1.0 and 5 from 1.0 to the
/// largest, so 1.0 is exactly representable and every step is about the same percentage.
/// CELL_RATIO: 0.7619 0.8342 0.9133 1.0 1.0924 1.1933 1.3036 1.4240 1.5556 (steps 9.5 % below the default, 9.2 % above).
/// ICON_RATIO: 0.6923 0.7826 0.8846 1.0 1.1305 1.2779 1.4446 1.6331 1.8462 (steps 13.0 %: the icon's range is wider).
pub const CELL_RATIO: [f64; 9] = [
    96.0 / 126.0,
    0.834194121883,
    0.913342280793,
    1.0,
    1.092388464140,
    1.193312556587,
    1.303560870929,
    1.423994857708,
    196.0 / 126.0,
];
pub const ICON_RATIO: [f64; 9] = [
    36.0 / 52.0,
    0.782587256080,
    0.884639619325,
    1.0,
    1.130455777787,
    1.277930265531,
    1.444643652278,
    1.633105763561,
    96.0 / 52.0,
];
/// The cell ratios of the earlier four-level scale (launcher.conf without `size_scale`), only to map a saved level to the
/// nearest level of the new one (`migrate_level`).
const OLD_CELL_RATIO: [f64; 4] = [96.0 / 126.0, 1.0, 156.0 / 126.0, 196.0 / 126.0];
/// The launcher.conf `size_scale` value of the nine-level scale; its absence means the old four-level one.
pub const SIZE_SCALE: u8 = 9;

/// The new level whose cell ratio is nearest to that of `old` on the four-level scale (the first of two equally near; a
/// level beyond the old scale is invalid: None). Old 0, 1, 2, 3 become 0, 3, 5, 8.
pub fn migrate_level(old: u8) -> Option<u8> {
    let ratio = *OLD_CELL_RATIO.get(old as usize)?;
    (0..SIZE_LEVELS).min_by(|a, b| (CELL_RATIO[*a as usize] - ratio).abs().total_cmp(&(CELL_RATIO[*b as usize] - ratio).abs()))
}

/// A step of the size controls: the pill's − and + halves, Ctrl+minus / Ctrl+plus; Ctrl+0 resets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeCmd {
    Smaller,
    Bigger,
    Reset,
}

/// The icon-size level (0..`SIZE_LEVELS`) of each tab's list: Search's pins, the Apps grid, the Files cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sizes {
    pub pins: u8,
    pub apps: u8,
    pub files: u8,
}

impl Default for Sizes {
    fn default() -> Self {
        Sizes { pins: SIZE_DEFAULT, apps: SIZE_DEFAULT, files: SIZE_DEFAULT }
    }
}

impl Sizes {
    /// The level of `mode`'s list.
    pub fn get(self, mode: Mode) -> u8 {
        match mode {
            Mode::Search => self.pins,
            Mode::Apps => self.apps,
            Mode::Files => self.files,
        }
    }

    /// `cmd` applied to `mode`'s list, kept within the levels (the other lists unchanged).
    pub fn apply(self, mode: Mode, cmd: SizeCmd) -> Sizes {
        let level = self.get(mode);
        let new = match cmd {
            SizeCmd::Smaller => level.saturating_sub(1),
            SizeCmd::Bigger => (level + 1).min(SIZE_LEVELS - 1),
            SizeCmd::Reset => SIZE_DEFAULT,
        };
        let mut out = self;
        match mode {
            Mode::Search => out.pins = new,
            Mode::Apps => out.apps = new,
            Mode::Files => out.files = new,
        }
        out
    }

    /// Whether `cmd` would change `mode`'s level (the pill's half is drawn inactive when not).
    pub fn can(self, mode: Mode, cmd: SizeCmd) -> bool {
        self.apply(mode, cmd) != self
    }

    /// The launcher.conf key of `mode`'s level.
    pub fn key(mode: Mode) -> &'static str {
        match mode {
            Mode::Search => "size_pins",
            Mode::Apps => "size_apps",
            Mode::Files => "size_files",
        }
    }
}

/// launcher.conf `power = wheel | rows | both`: the conversation wheel in the bar's gap (`wheel.rs`), the two rows of
/// buttons under Search's bar (the earlier look; the gap stays black), or both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerUi {
    Wheel,
    Rows,
    Both,
}

impl PowerUi {
    /// Owner, 2026-11-21: the wheel.
    pub const DEFAULT: PowerUi = PowerUi::Wheel;

    /// The config value (case-insensitive), None for anything else.
    pub fn parse(s: &str) -> Option<PowerUi> {
        match s.trim().to_ascii_lowercase().as_str() {
            "wheel" => Some(PowerUi::Wheel),
            "rows" => Some(PowerUi::Rows),
            "both" => Some(PowerUi::Both),
            _ => None,
        }
    }

    /// The two button rows are laid out (under Search's bar).
    pub fn rows(self) -> bool {
        matches!(self, PowerUi::Rows | PowerUi::Both)
    }

    /// The wheel is in the bar's gap.
    pub fn wheel(self) -> bool {
        matches!(self, PowerUi::Wheel | PowerUi::Both)
    }
}

impl Metrics {
    /// s = 1: the owner's 10 pt font and 8 pt small font at 96 dpi (what the tests use).
    pub fn reference() -> Metrics {
        Metrics::new(10.0, 8.0, 0.0, None)
    }

    /// From the point sizes of System Settings; `screen` is the smallest monitor's logical size, if known.
    pub fn new(font_pt: f64, small_pt: f64, forced_dpi: f64, screen: Option<(f64, f64)>) -> Metrics {
        let (font_px, small_px) = (pt_to_px(font_pt, forced_dpi), pt_to_px(small_pt, forced_dpi));
        let wanted = (font_px / REF_FONT_PX).max(0.5);
        let s = match screen {
            Some((w, h)) => wanted.min(max_scale(w, h).max(0.3)),
            None => wanted,
        };
        // the text follows the (possibly capped) scale
        let shrink = s / (font_px / REF_FONT_PX);
        let (font_px, small_px) = (font_px * shrink, small_px * shrink);
        Metrics { s, font_px, small_px, icon_scale: 1.0, text_floor: (font_px, small_px), power: PowerUi::DEFAULT, sizes: Sizes::default() }
    }

    /// The same metrics with the session / power actions offered as `power`.
    pub fn with_power(self, power: PowerUi) -> Metrics {
        Metrics { power, ..self }
    }

    /// The same metrics with the lists at the icon-size levels `sizes`.
    pub fn with_sizes(self, sizes: Sizes) -> Metrics {
        Metrics { sizes, ..self }
    }

    /// The same metrics with the icons at `factor` times Kickoff's sizes.
    pub fn with_icon_scale(self, factor: f64) -> Metrics {
        Metrics { icon_scale: factor, ..self }
    }

    /// The same metrics with the search results' text kept at least at `floor` (the system's default and small font px).
    pub fn with_text_floor(self, floor: (f64, f64)) -> Metrics {
        Metrics { text_floor: floor, ..self }
    }
}

/// Every size of the launcher at one scale. `Copy`, rebuilt whenever the font settings change.
#[derive(Clone, Copy, Debug)]
pub struct Geo {
    pub m: Metrics,
    pub s: f64,
    /// Sheet px per stage px (`BASE_K` x s).
    pub k: f64,
    /// How much wider than the base sheet (840 x s) the launcher is (the user's resize), and the stretch that spreads it.
    pub extra: f64,
    pub xw: XWarp,
    /// How much taller than the base sheet the launcher is (the user's vertical resize). The panel, the rails and the list
    /// areas stretch by it; the title plate, tabs and top strip stay, the bar and the power rows move down by it.
    #[cfg_attr(not(test), allow(dead_code))] // the sizes derived from it are what the program reads
    pub extra_h: f64,
    pub sheet_w: i32,
    pub sheet_h: i32,
    /// The scrolling list / cards: the game's card column (stage x 424.9..840.3); right of it sits the scrollbar.
    #[cfg_attr(not(test), allow(dead_code))] // the views carry them; only the tests read the numbers
    pub inset: f64,
    #[cfg_attr(not(test), allow(dead_code))]
    pub inner_w: f64,
    /// Kirigami's line metrics for the default font: one text line's height, the font's descent, and smallSpacing
    /// (a quarter of the line height).
    pub line_h: f64,
    pub descent: f64,
    pub small_spacing: f64,
    /// The line height of the small font.
    pub small_line_h: f64,
    /// Kickoff's grid cell (KickoffSingleton.gridCellSize): square.
    #[cfg_attr(not(test), allow(dead_code))]
    pub cell: f64,
    pub tile_grid: Grid,
    pub file_grid: Grid,
    /// Search result cards: two columns, four rows in the short view.
    pub hit_grid: Grid,
    /// The result cards' text: the default and small font px and their line heights, never below the system's font sizes
    /// (`Metrics::text_floor`), so a small launcher `scale` does not make results hard to read.
    pub hit_font_px: f64,
    pub hit_small_px: f64,
    pub hit_line_h: f64,
    pub hit_small_line_h: f64,
    /// The PINNED tiles at Kickoff's sizes whatever the launcher's `scale` (owner, 2026-11-21): the fixed 48 px icon and the
    /// system font. `cell` and `tile_grid` are theirs.
    pub pin_tile: TileSize,
    /// The Apps grid's tiles at the launcher's (compact) `scale`, and their grid (owner: "keep the apps grid compact").
    pub app_tile: TileSize,
    pub app_grid: Grid,
    pub tab_row: Rect,
    pub plate: Rect,
    pub close: Rect,
    /// Search mode's Exact | Fuzzy | Both toggle at the right end of the title plate (one game button each, in
    /// `AmsMode::ALL` order), inside the plate's chamfered corner like the tab row, as tall as the tabs.
    pub ams_toggle: [Rect; 3],
    /// The [ − | + ] icon-size pill left of the toggle (the − half cut at the left, the + half at the right), as tall.
    pub size_pill: [Rect; 2],
    /// The Files cards' icon at their size level (the default level 3: `icon_list`).
    pub file_icon: f64,
    #[cfg_attr(not(test), allow(dead_code))]
    pub back_w: f64,
    #[cfg_attr(not(test), allow(dead_code))]
    pub back_h: f64,
    pub pin_view: Rect,
    pub main_view: Rect,
    pub bar_search: Rect,
    pub bar_other: Rect,
    pub pwr_x: f64,
    pub pwr_y: f64,
    pub pwr_w: f64,
    pub pwr_h: f64,
    pub pwr_gap_x: f64,
    pub pwr_gap_y: f64,
    /// How far one wheel notch scrolls (80 px at s = 1).
    pub scroll_step: f64,
}

/// A line of text in a font of `px` logical px: Qt's font metrics height is about 1.36 x the size.
fn line_height(px: f64) -> f64 {
    (px * 1.362).round()
}

/// Kickoff's grid cell: KickoffGridDelegate's implicit height = 2 x (2 x smallSpacing) padding + the icon + spacing (the
/// font's descent) + two label lines (the label reserves the height of 2 lines).
pub fn kickoff_cell(line_h: f64, descent: f64, small_spacing: f64, icon: f64) -> f64 {
    4.0 * small_spacing + icon + descent + 2.0 * line_h
}

/// One kind of app tile's sizes: the icon, the label font and its line metrics, and the square cell they make.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileSize {
    pub icon: f64,
    pub font_px: f64,
    pub line_h: f64,
    pub descent: f64,
    /// Kirigami's smallSpacing for the label font (a quarter of its line height).
    pub spacing: f64,
    /// The cell's height (KickoffGridDelegate's: the padding, the icon and two label lines) and its width (the same at
    /// the default level 3: square, as Kickoff; the other size levels scale the width by `CELL_RATIO`).
    pub cell: f64,
    pub cell_w: f64,
}

impl TileSize {
    /// The tile for a label font of `font_px` and an icon of `icon` px, laid out like KickoffGridDelegate.
    pub fn new(font_px: f64, icon: f64) -> TileSize {
        let line_h = line_height(font_px);
        let descent = (font_px * 0.293).round();
        let spacing = (line_h / 4.0).floor();
        let cell = kickoff_cell(line_h, descent, spacing, icon);
        TileSize { icon, font_px, line_h, descent, spacing, cell, cell_w: cell }
    }

    /// The tile at icon-size `level` when the default level is `TileSize::new(font_px, icon)`: the icon times `ICON_RATIO`, the cell's
    /// width times `CELL_RATIO` (whole px), its height what the icon and two label lines need (the label font stays).
    pub fn at_level(font_px: f64, icon: f64, level: u8) -> TileSize {
        let base = TileSize::new(font_px, icon);
        let l = (level.min(SIZE_LEVELS - 1)) as usize;
        if l == SIZE_DEFAULT as usize {
            return base;
        }
        let mut t = TileSize::new(font_px, (icon * ICON_RATIO[l]).round());
        t.cell_w = (base.cell * CELL_RATIO[l]).round();
        t
    }

    /// Columns of these tiles across `inner_w` (floor(width / cell width), at least one), the block centred.
    fn grid(&self, inner_w: f64) -> Grid {
        let cols = ((inner_w / self.cell_w).floor() as usize).max(1);
        Grid { cols, cell_w: self.cell_w, cell_h: self.cell, gap_x: 0.0, gap_y: 0.0, off_x: (inner_w - cols as f64 * self.cell_w) / 2.0 }
    }
}

impl Geo {

    /// The list / card icon size (Kickoff's 32 px times `Metrics::icon_scale`).
    pub fn icon_list(&self) -> f64 {
        ICON_LIST * self.m.icon_scale
    }

    /// The power buttons' icon size (Kickoff's 22 px times `Metrics::icon_scale`).
    pub fn icon_power(&self) -> f64 {
        ICON_POWER * self.m.icon_scale
    }

    /// The base sheet (840 x s wide).
    pub fn new(m: &Metrics) -> Geo {
        Geo::with_extra(m, 0.0)
    }

    /// The sheet `extra` logical px wider than the base (the user's horizontal resize; height unchanged). Everything that
    /// spans the width grows by `extra`; the grids recompute their columns.
    pub fn with_extra(m: &Metrics, extra: f64) -> Geo {
        Geo::with_extras(m, extra, 0.0)
    }

    /// The base sheet's height (what `extra_h` is counted from; the fonts can make it a little more than 704 x s).
    pub fn base_height(m: &Metrics) -> f64 {
        Geo::with_extras(m, 0.0, 0.0).sheet_h as f64
    }

    /// The sheet `extra` logical px wider and `extra_h` taller than the base (the user's resize). Everything that spans the
    /// width grows by `extra`; the grids recompute their columns; the list areas grow by `extra_h`, and what sits under
    /// them (the bar, the power rows) moves down by it.
    pub fn with_extras(m: &Metrics, extra: f64, extra_h: f64) -> Geo {
        let extra = extra.max(0.0);
        let extra_h = extra_h.max(0.0);
        let s = m.s;
        let k = BASE_K * s;
        let bx = |x: f64| BASE_W / 2.0 * s + k * (x - 640.0);
        let xw = XWarp { l0: bx(BAND_L.0), l1: bx(BAND_L.1), r0: bx(BAND_R.0), r1: bx(BAND_R.1), extra };
        let line_h = line_height(m.font_px);
        let descent = (m.font_px * 0.293).round();
        let small_spacing = (line_h / 4.0).floor();
        let small_line_h = line_height(m.small_px);
        // pinned tiles at Kickoff's sizes (the system font, never below it, and the fixed 48 px icon); the Apps grid's
        // tiles at the launcher's scale (its font and its scaled icon)
        // each at its tab's icon-size level (the default level 3: the sizes above)
        let pin_tile = TileSize::at_level(m.font_px.max(m.text_floor.0), ICON_TILE, m.sizes.pins);
        let app_tile = TileSize::at_level(m.font_px, ICON_TILE * m.icon_scale, m.sizes.apps);
        let cell = pin_tile.cell;
        let (inset, inner_w) = (54.0 * s, 706.0 * s + extra);

        // columns = floor(available width / cell); the block of columns is centred in the list's width
        let tile_grid = pin_tile.grid(inner_w);
        let app_grid = app_tile.grid(inner_w);

        // cards: icon + three text lines (category, name, source); at least 80 x s tall, three or so across (the default level 3; the
        // other levels scale the narrowest card, its least height and its icon like the tiles)
        let (gap_x, gap_y) = (12.0 * s, 10.0 * s);
        let fl = (m.sizes.files.min(SIZE_LEVELS - 1)) as usize;
        let file_icon = if fl == SIZE_DEFAULT as usize { ICON_LIST * m.icon_scale } else { (ICON_LIST * m.icon_scale * ICON_RATIO[fl]).round() };
        let card_cols = (((inner_w + gap_x) / (200.0 * s * CELL_RATIO[fl] + gap_x)).floor() as usize).max(1);
        let card_h = (80.0 * s * CELL_RATIO[fl]).max(line_h + 2.0 * small_line_h + 4.0 * small_spacing).max(file_icon + 4.0 * small_spacing);
        let file_grid = Grid {
            cols: card_cols,
            cell_w: (inner_w - (card_cols as f64 - 1.0) * gap_x) / card_cols as f64,
            cell_h: card_h,
            gap_x,
            gap_y,
            off_x: 0.0,
        };

        // the result cards' text at least at the system's sizes: the cards grow to fit it
        let (hit_font_px, hit_small_px) = (m.font_px.max(m.text_floor.0), m.small_px.max(m.text_floor.1));
        let (hit_line_h, hit_small_line_h) = (line_height(hit_font_px), line_height(hit_small_px));
        let hit_min_h = hit_line_h + 2.0 * hit_small_line_h + 4.0 * small_spacing;
        let hit_h = ((336.0 * s - 3.0 * gap_y) / 4.0).floor().max(hit_min_h);
        let hit_grid = Grid { cols: 2, cell_w: (inner_w - gap_x) / 2.0, cell_h: hit_h, gap_x, gap_y, off_x: 0.0 };

        let back_s = 0.9490051 * k;
        let (back_w, back_h) = (79.9 * back_s, 26.9 * back_s);
        // the mode tabs as tall as the return button beside them (43.4 x s; they were 32 x s), so they are the same size and
        // touch friendly (owner, 2026-11-21); `tab_rect` widens them by the same factor. Bottom at 55.4 x s: above the plate.
        // the tabs and the return button stand inside the plate's chamfered top corners (owner, 2026-11-21): the row starts
        // and ends where the plate's flat top edge does, instead of protruding past the 45 degree cuts
        let chamfer = PLATE_CHAMFER * k;
        let tab_row = Rect::new(45.8 * s + chamfer, 12.0 * s, 749.1 * s + extra - 2.0 * chamfer, back_h);
        let plate = Rect::new(45.8 * s, 56.0 * s, 749.1 * s + extra, 46.5 * s);
        let close = Rect::new(tab_row.right() - back_w, tab_row.y + (tab_row.h - back_h) / 2.0, back_w, back_h);
        // the search-mode toggle: right-aligned where the plate's flat top edge ends (its chamfer), vertically centred on
        // the plate, the tabs' height; the end buttons are wider (their 45 degree cut takes room at the bottom corner)
        let ams_toggle = {
            let (h, gap) = (back_h.min(plate.h), AMS_GAP * s);
            let y = plate.y + (plate.h - h) / 2.0;
            let (w_end, w_mid) = (AMS_END_W * s, AMS_MID_W * s);
            let x2 = plate.right() - chamfer - w_end;
            let x1 = x2 - gap - w_mid;
            let x0 = x1 - gap - w_end;
            [Rect::new(x0, y, w_end, h), Rect::new(x1, y, w_mid, h), Rect::new(x2, y, w_end, h)]
        };
        // the size pill: two cut-end buttons, `SIZE_PILL_GAP` left of the toggle, the toggle's gap between its halves
        let size_pill = {
            let (t, w, gap) = (ams_toggle[0], SIZE_BTN_W * s, AMS_GAP * s);
            let x1 = t.x - SIZE_PILL_GAP * s - w;
            [Rect::new(x1 - gap - w, t.y, w, t.h), Rect::new(x1, t.y, w, t.h)]
        };
        // without the power rows (launcher.conf `power = wheel`) every mode is laid out like Search without them: the bar
        // at Search's height and the lists as tall as Search's pins, so the sheet loses the rows' height (a shared sheet:
        // Apps and Files cannot keep a taller one)
        let rows = m.power.rows();
        let pin_view = Rect::new(inset, 135.0 * s, inner_w, 336.0 * s + extra_h);
        let main_view = Rect::new(inset, 135.0 * s, inner_w, if rows { 464.0 } else { 336.0 } * s + extra_h);
        let bar_h = 66.9 * s;
        let bar_search = Rect::new(40.7 * s, 499.5 * s + extra_h, 756.8 * s + extra, bar_h);
        let bar_other = if rows { Rect::new(40.7 * s, 627.5 * s + extra_h, 756.8 * s + extra, bar_h) } else { bar_search };

        // the session / power buttons: 22 px icon + a line of text + padding, but never slimmer than the art wants (40 x s)
        let (pwr_gap_x, pwr_gap_y) = (4.0 * s, 10.0 * s);
        let pwr_h = (40.0 * s).max((ICON_POWER * m.icon_scale).max(line_h) + 4.0 * small_spacing);
        let pwr_y = 592.0 * s + extra_h;
        let pwr_w = (plate.w - (PWR_COLS as f64 - 1.0) * pwr_gap_x) / PWR_COLS as f64;
        // with the rows: under them; without: the bar and the same foot under it as Apps' bar has with the rows
        // (704 - 694.4 px at s = 1), room for the bottom resize grip
        let sheet_h = if rows { (pwr_y + 2.0 * pwr_h + pwr_gap_y + 22.0 * s).ceil() } else { (bar_search.bottom() + BAR_FOOT * s).ceil() } as i32;

        Geo {
            m: *m,
            s,
            k,
            extra,
            xw,
            extra_h,
            sheet_w: (BASE_W * s + extra).ceil() as i32,
            sheet_h,
            inset,
            inner_w,
            line_h,
            descent,
            small_spacing,
            small_line_h,
            cell,
            tile_grid,
            file_grid,
            hit_grid,
            hit_font_px,
            hit_small_px,
            hit_line_h,
            hit_small_line_h,
            pin_tile,
            app_tile,
            app_grid,
            tab_row,
            plate,
            close,
            ams_toggle,
            size_pill,
            file_icon,
            back_w,
            back_h,
            pin_view,
            main_view,
            bar_search,
            bar_other,
            pwr_x: plate.x,
            pwr_y,
            pwr_w,
            pwr_h,
            pwr_gap_x,
            pwr_gap_y,
            scroll_step: 80.0 * s,
        }
    }

    /// Where the plate's text must end: the left edge of the controls at the plate's right end.
    pub fn plate_text_right(&self) -> f64 {
        self.size_pill[0].x
    }

    /// Stage x to sheet x of the base (unstretched) sheet: the origin for art laid out in a piece's local space, whose
    /// points then go through `xw`.
    pub fn bx(&self, x: f64) -> f64 {
        BASE_W / 2.0 * self.s + self.k * (x - 640.0)
    }

    /// Stage x to sheet x (with the stretch: right of the bands everything moves by `extra`).
    pub fn sx(&self, x: f64) -> f64 {
        self.xw.at(self.bx(x))
    }

    /// The bar of a mode: Search keeps its pins short to make room for the power buttons under the bar (with no power rows,
    /// `power = wheel`, every mode's bar is Search's).
    pub fn bar(&self, mode: Mode) -> Rect {
        if mode == Mode::Search { self.bar_search } else { self.bar_other }
    }

    /// Button `i` of the power table (row i / 4, column i % 4).
    pub fn power_rect(&self, i: usize) -> Rect {
        let (col, row) = ((i % PWR_COLS) as f64, (i / PWR_COLS) as f64);
        Rect::new(self.pwr_x + col * (self.pwr_w + self.pwr_gap_x), self.pwr_y + row * (self.pwr_h + self.pwr_gap_y), self.pwr_w, self.pwr_h)
    }

    pub fn tab_rect(&self, mode: Mode) -> Rect {
        // widths and gaps at the game's 32-px-tall proportions, grown with the row's height (the return button's)
        const WIDTHS: [f64; 3] = [96.0, 84.0, 84.0];
        let grow = self.tab_row.h / (32.0 * self.s);
        let x: f64 = self.tab_row.x + WIDTHS[..mode.index()].iter().map(|w| (w + 6.0) * self.s * grow).sum::<f64>();
        Rect::new(x, self.tab_row.y, WIDTHS[mode.index()] * self.s * grow, self.tab_row.h)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Search,
    Apps,
    Files,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Search, Mode::Apps, Mode::Files];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Search => "Search",
            Mode::Apps => "Apps",
            Mode::Files => "Files",
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }

    /// The next tab to the right (`back`: to the left), wrapping round: what Tab / Shift+Tab switch to.
    pub fn cycled(self, back: bool) -> Mode {
        let n = Mode::ALL.len();
        Mode::ALL[(self.index() + if back { n - 1 } else { 1 }) % n]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: f64, py: f64) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }

    pub fn intersects(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }

    pub fn cx(&self) -> f64 {
        self.x + self.w / 2.0
    }

    pub fn cy(&self) -> f64 {
        self.y + self.h / 2.0
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    pub fn right(&self) -> f64 {
        self.x + self.w
    }
}

/// A regular grid of equal cells, filled left to right, then downward.
#[derive(Clone, Copy, Debug)]
pub struct Grid {
    pub cols: usize,
    pub cell_w: f64,
    pub cell_h: f64,
    pub gap_x: f64,
    pub gap_y: f64,
    /// Shift of the whole block to the right (centres the columns in a wider list).
    pub off_x: f64,
}

impl Grid {
    /// Rows needed for `n` cells.
    pub fn rows(&self, n: usize) -> usize {
        n.div_ceil(self.cols.max(1))
    }

    /// Height of the whole block of `n` cells.
    pub fn height(&self, n: usize) -> f64 {
        match self.rows(n) {
            0 => 0.0,
            r => r as f64 * self.cell_h + (r - 1) as f64 * self.gap_y,
        }
    }

    /// Cell `i`, with the grid's top-left corner at (ox, oy).
    pub fn rect(&self, i: usize, ox: f64, oy: f64) -> Rect {
        let (col, row) = (i % self.cols.max(1), i / self.cols.max(1));
        Rect::new(ox + self.off_x + col as f64 * (self.cell_w + self.gap_x), oy + row as f64 * (self.cell_h + self.gap_y), self.cell_w, self.cell_h)
    }

    /// The cell a dragged tile drops into at (x, y), in a grid of `count` cells with its top-left corner at (ox, oy): the
    /// column and row under the point, held inside the grid (left of it is the first column, under the last row is the
    /// last row; a gap counts with the cell before it). Cells are numbered as the arrow keys walk them (left to right,
    /// then the next row), and a point past the last cell of a short last row gives the last cell.
    pub fn slot_at(&self, count: usize, ox: f64, oy: f64, x: f64, y: f64) -> usize {
        if count == 0 {
            return 0;
        }
        let cols = self.cols.max(1);
        let (pitch_x, pitch_y) = (self.cell_w + self.gap_x, self.cell_h + self.gap_y);
        let col = if pitch_x > 0.0 { ((x - ox - self.off_x) / pitch_x).floor().clamp(0.0, (cols - 1) as f64) as usize } else { 0 };
        let row = if pitch_y > 0.0 { ((y - oy) / pitch_y).floor().clamp(0.0, (self.rows(count) - 1) as f64) as usize } else { 0 };
        (row * cols + col).min(count - 1)
    }
}

// The pieces' positions at s = 1 (all in `Geo::new`): the mode tabs above the plate (the game's button art, small) with the
// close button at the far end; the game's title plate (stage x 419.9..860.55, y 45.7..73.05 -> 749.1 x 46.5); the game's
// back / return button (PCOptions sprite 187: 79.9 x 26.9 local px, matrix scale 0.9490051, drawn at `k` times that) used as
// the close button (right edge on the plate's right edge, centred on the tab row); the list 13.2 px under the strip below the
// plate (Search shows the pins in the short view, Apps and Files use the tall one as the bar sits at the very bottom); the
// bar (the game's 39.35 stage px = 66.9, the strip above it hangs 15 px over its top edge, x 40.7..797.5).
//
// The session and power buttons (Search's resting view) replace the game's two stacked buttons: two rows of four, as wide as
// the title plate, 40 tall (more if the 22 px icon and a line of text need it), 4 px between columns and 10 between rows.
// Row 1 is the session (Lock .. Switch User), row 2 the power (Sleep .. Shut Down).
pub const PWR_COLS: usize = 4;
/// The sheet's foot under the bar when there are no power rows (x s): what Apps' bar had under it at s = 1 (704 - 694.4).
pub const BAR_FOOT: f64 = 9.6;
/// How much of the back button's width the 45 degree cut at the bottom left takes (27 of 79.9 local px).
pub const BACK_CUT: f64 = 27.0 / 79.9;
/// The Exact | Fuzzy | Both toggle's buttons at s = 1: the two cut-end buttons, the middle one, the gap between them (the
/// power rows' 4 px).
pub const AMS_END_W: f64 = 100.0;
pub const AMS_MID_W: f64 = 76.0;
pub const AMS_GAP: f64 = 4.0;
/// Each half of the [ − | + ] size pill at s = 1, and its distance from the toggle.
pub const SIZE_BTN_W: f64 = 72.0;
pub const SIZE_PILL_GAP: f64 = 12.0;

/// The ends of the size pill's half for `cmd`: − cut at the left, + at the right.
pub fn size_ends(cmd: SizeCmd) -> Ends {
    if cmd == SizeCmd::Smaller { Ends::Left } else { Ends::Right }
}

/// The ends of the toggle's button for `mode`: the first cut at the left, the last at the right (like a power row).
pub fn ams_ends(mode: crate::search::AmsMode) -> Ends {
    match mode.index() {
        0 => Ends::Left,
        2 => Ends::Right,
        _ => Ends::Straight,
    }
}

/// What a session / power button does (see `activate` in lib.rs for the D-Bus call behind each).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Lock,
    LogOut,
    SaveSession,
    SwitchUser,
    Sleep,
    Hibernate,
    Restart,
    ShutDown,
}

/// One button of the session / power rows: its action, label and icon names (the first one the theme has is used).
#[derive(Clone, Copy, Debug)]
pub struct PowerButton {
    pub action: Action,
    pub label: &'static str,
    pub icons: &'static [&'static str],
}

/// The table, in reading order: indices 0..4 are the session row, 4..8 the power row.
pub const POWER: [PowerButton; 8] = [
    PowerButton { action: Action::Lock, label: "Lock", icons: &["system-lock-screen"] },
    PowerButton { action: Action::LogOut, label: "Log Out", icons: &["system-log-out"] },
    // system-save-session is missing in the owner's theme, so media-floppy follows
    PowerButton { action: Action::SaveSession, label: "Save Session", icons: &["system-save-session", "media-floppy"] },
    PowerButton { action: Action::SwitchUser, label: "Switch User", icons: &["system-switch-user"] },
    PowerButton { action: Action::Sleep, label: "Sleep", icons: &["system-suspend"] },
    PowerButton { action: Action::Hibernate, label: "Hibernate", icons: &["system-suspend-hibernate"] },
    PowerButton { action: Action::Restart, label: "Restart", icons: &["system-reboot"] },
    PowerButton { action: Action::ShutDown, label: "Shut Down", icons: &["system-shutdown"] },
];

/// Which ends of a game button are cut at 45 degrees (the bottom corner removed, cut depth = the button's height), like
/// the HUD's Prev / Play / Next sprites: the left end of a row, the right end of a row, a middle button has neither. A
/// standalone button takes the left-angled shape (the game's back / return button).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ends {
    Straight,
    Left,
    Right,
}

/// The ends of power button `i`: column 0 angled left, the last column angled right, the columns between straight.
pub fn power_ends(i: usize) -> Ends {
    match i % PWR_COLS {
        0 => Ends::Left,
        c if c == PWR_COLS - 1 => Ends::Right,
        _ => Ends::Straight,
    }
}

/// The four corners (top-left, top-right, bottom-right, bottom-left) of a button `r` with the given ends.
pub fn button_corners(r: Rect, ends: Ends) -> [(f64, f64); 4] {
    let cut = r.h.min(r.w);
    let bl = if ends == Ends::Left { r.x + cut } else { r.x };
    let br = if ends == Ends::Right { r.right() - cut } else { r.right() };
    [(r.x, r.y), (r.right(), r.y), (br, r.bottom()), (bl, r.bottom())]
}

/// Whether (px, py) is inside the button's trapezoid: the rectangle less the cut-away corner(s).
pub fn button_contains(r: Rect, ends: Ends, px: f64, py: f64) -> bool {
    if !r.contains(px, py) {
        return false;
    }
    let cut = r.h.min(r.w);
    let dy = py - r.y; // 0 at the top, h at the bottom
    let k = cut * dy / r.h; // how far the diagonal has moved in from the end at this height
    match ends {
        Ends::Left => px >= r.x + k,
        Ends::Right => px <= r.right() - k,
        Ends::Straight => true,
    }
}

/// The ends a target is drawn with (only the power buttons are game buttons of this kind; the back button has its own
/// outline, see `back_contains`).
pub fn ends_of(target: Target) -> Ends {
    match target {
        Target::Power(i) => power_ends(i),
        Target::SearchMode(m) => ams_ends(m),
        Target::Size(cmd) => size_ends(cmd),
        _ => Ends::Straight,
    }
}

/// Whether (px, py) is inside the back button `r`'s real outline: the rectangle less the 45 degree cut at the bottom left
/// (the diagonal runs from the top-left corner to `BACK_CUT` of the width along the bottom edge).
pub fn back_contains(r: Rect, px: f64, py: f64) -> bool {
    if !r.contains(px, py) {
        return false;
    }
    px >= r.x + BACK_CUT * r.w * (py - r.y) / r.h
}

/// Whether (px, py) is on the thing `target` occupying `r` (its real outline).
fn shape_contains(target: Target, r: Rect, px: f64, py: f64) -> bool {
    match target {
        Target::Close => back_contains(r, px, py),
        _ => button_contains(r, ends_of(target), px, py),
    }
}

/// Whole-pixel rectangles (x, y, w, h) that cover the polygon `poly` (any simple polygon): horizontal bands `step` px tall on
/// the integer grid, each as wide as the polygon is at the band's middle (rounded outward), neighbouring bands of the same
/// extent merged. A compositor's region is a union of rectangles, so this turns a cut corner into a short staircase.
pub fn polygon_rects(poly: &[(f64, f64)], step: i32) -> Vec<(i32, i32, i32, i32)> {
    let mut out: Vec<(i32, i32, i32, i32)> = Vec::new();
    if poly.len() < 3 || step < 1 {
        return out;
    }
    let ymin = poly.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let ymax = poly.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
    let mut y = ymin.floor() as i32;
    while (y as f64) < ymax {
        // the scan line through the band's middle, kept inside the polygon's own extent
        let mid = (y as f64 + step as f64 / 2.0).clamp(ymin + 1e-6, ymax - 1e-6);
        let mut xs: Vec<f64> = Vec::new();
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            if (a.1 <= mid && mid < b.1) || (b.1 <= mid && mid < a.1) {
                xs.push(a.0 + (mid - a.1) / (b.1 - a.1) * (b.0 - a.0));
            }
        }
        xs.sort_by(|p, q| p.total_cmp(q));
        for pair in xs.chunks_exact(2) {
            let (x0, x1) = (pair[0].floor() as i32, pair[1].ceil() as i32);
            if x1 <= x0 {
                continue;
            }
            match out.iter_mut().rev().find(|r| r.1 + r.3 == y && r.0 == x0 && r.2 == x1 - x0) {
                Some(r) => r.3 += step,
                None => out.push((x0, y, x1 - x0, step)),
            }
        }
        y += step;
    }
    out
}

/// Something the pointer can hover or click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Tab(Mode),
    Close,
    Pin(usize),
    App(usize),
    Card(usize),
    /// Search result card `i` of the search state's merged list.
    Hit(usize),
    /// Button `i` of `POWER`.
    Power(usize),
    /// A button of the Exact | Fuzzy | Both toggle (Amalgam's matching; the Apps tab's own matcher).
    SearchMode(crate::search::AmsMode),
    /// A half of the [ − | + ] icon-size pill (`SizeCmd::Smaller` or `Bigger`).
    Size(SizeCmd),
    /// The bar's LEFT omni-gel emblem: the tab's next sort order (a long press: the sort menu).
    SortNext,
    /// The bar's RIGHT omni-gel emblem: the sort menu.
    SortMenu,
}

/// The two omni-gel emblems of the bar `bar` (stage centres x 436.3 and 841.4, y 570.3; the bar's top is stage y 550.65):
/// their centres, left then right. The one place the drawing and the hit test take them from.
pub fn emblem_centres(g: &Geo, bar: Rect) -> [(f64, f64); 2] {
    let cy = bar.y + g.k * (570.3 - 550.65);
    [(g.sx(436.3), cy), (g.sx(841.4), cy)]
}

/// The emblem's radius (sheet px): its art is 27.25 stage units from the centre, drawn at 0.598 (view.rs `draw_emblem`).
pub fn emblem_radius(g: &Geo) -> f64 {
    27.25 * 0.598 * g.k
}

/// The two emblems' hit boxes (left, right): the square around their round art (a finger needs the whole of it). The one
/// source for the SortNext / SortMenu targets and for the power wheel's exclusion (`wheel::Place::exclude`).
pub fn emblem_boxes(g: &Geo, bar: Rect) -> [Rect; 2] {
    let r = emblem_radius(g);
    emblem_centres(g, bar).map(|(cx, cy)| Rect::new(cx - r, cy - r, 2.0 * r, 2.0 * r))
}

/// A hit area: the thing's rectangle (scrolled into place) and the window it may only be seen / hit through.
#[derive(Clone, Copy, Debug)]
pub struct Item {
    pub rect: Rect,
    pub clip: Rect,
    pub target: Target,
}

/// The numbers the layout depends on.
#[derive(Clone, Copy, Debug)]
pub struct Input {
    pub geo: Geo,
    pub mode: Mode,
    pub pins: usize,
    pub apps: usize,
    pub files: usize,
    /// The result cards, and whether they replace the resting view (Search and Files modes).
    pub hits: usize,
    pub results: bool,
    /// The requested scroll offsets (px) of the pinned tiles, the app grid and the file list.
    pub scroll: [f64; 3],
    /// The bar's emblems can be clicked (the program always sets it; the open power wheel leaves them usable and closes
    /// when the pointer reaches one).
    pub emblems: bool,
    /// The files-only pop-up: no mode tabs and no power wheel (its results are files and its bar is the title/search bar).
    pub files_only: bool,
}

pub struct Layout {
    /// The sizes this layout was built from (the drawing reads them from here).
    pub geo: Geo,
    pub items: Vec<Item>,
    /// The scrolling window of the current mode (None: nothing scrolls) and how far it can scroll.
    pub view: Option<Rect>,
    pub max_scroll: f64,
    /// The scroll offset actually used (the request limited to 0..=max_scroll).
    pub scroll: f64,
    /// The grid of the list shown (for `reveal`).
    pub grid: Grid,
    pub bar: Rect,
    /// The lowest y of the art of the current mode (the power rows in Search, else the bar): the bottom resize grip lies
    /// just under it.
    pub art_bottom: f64,
    /// The power wheel in the bar's gap (None with `power = rows`).
    pub wheel: Option<wheel::Place>,
}

/// Scroll offset slot of the current mode (Search scrolls its pinned tiles).
pub fn scroll_slot(mode: Mode) -> usize {
    mode.index()
}

impl Layout {
    pub fn build(input: &Input) -> Layout {
        let g = input.geo;
        let mut items: Vec<Item> = Vec::new();
        let whole = Rect::new(0.0, 0.0, g.sheet_w as f64, g.sheet_h as f64);
        if !input.files_only {
            for mode in Mode::ALL {
                items.push(Item { rect: g.tab_rect(mode), clip: whole, target: Target::Tab(mode) });
            }
        }
        items.push(Item { rect: g.close, clip: whole, target: Target::Close });
        // the Exact | Fuzzy | Both toggle in every tab (Apps: the launcher's own matcher; Search and Files: Amalgam's)
        for m in crate::search::AmsMode::ALL {
            items.push(Item { rect: g.ams_toggle[m.index()], clip: whole, target: Target::SearchMode(m) });
        }
        // the icon-size pill of the tab's list, left of the toggle
        for (i, cmd) in [SizeCmd::Smaller, SizeCmd::Bigger].into_iter().enumerate() {
            items.push(Item { rect: g.size_pill[i], clip: whole, target: Target::Size(cmd) });
        }

        let showing_hits = input.results && input.mode != Mode::Apps;
        let (view, grid, count): (Rect, Grid, usize) = match input.mode {
            Mode::Search if showing_hits => (g.pin_view, g.hit_grid, input.hits),
            Mode::Search => (g.pin_view, g.tile_grid, input.pins),
            Mode::Apps => (g.main_view, g.app_grid, input.apps),
            Mode::Files if showing_hits => (g.main_view, g.hit_grid, input.hits),
            Mode::Files => (g.main_view, g.file_grid, input.files),
        };
        let max_scroll = (grid.height(count) - view.h).max(0.0);
        let scroll = input.scroll[scroll_slot(input.mode)].clamp(0.0, max_scroll);
        let mut push_scrolled = |i: usize, target: Target| {
            let rect = grid.rect(i, view.x, view.y - scroll);
            if rect.intersects(&view) {
                items.push(Item { rect, clip: view, target });
            }
        };
        for i in 0..count {
            match input.mode {
                _ if showing_hits => push_scrolled(i, Target::Hit(i)),
                Mode::Search => push_scrolled(i, Target::Pin(i)),
                Mode::Apps => push_scrolled(i, Target::App(i)),
                Mode::Files => push_scrolled(i, Target::Card(i)),
            }
        }

        let power_rows = input.mode == Mode::Search && g.m.power.rows();
        if power_rows {
            for i in 0..POWER.len() {
                items.push(Item { rect: g.power_rect(i), clip: whole, target: Target::Power(i) });
            }
        }
        let bar = g.bar(input.mode);
        if input.emblems {
            for (rect, target) in emblem_boxes(&g, bar).into_iter().zip([Target::SortNext, Target::SortMenu]) {
                items.push(Item { rect, clip: whole, target });
            }
        }
        let art_bottom = if power_rows { g.power_rect(POWER.len() - 1).bottom() } else { bar.bottom() };
        let wheel = if input.files_only { None } else { g.m.power.wheel().then(|| wheel_place(&g, bar)) };
        Layout { geo: g, items, view: Some(view), max_scroll, scroll, grid, bar, art_bottom, wheel }
    }

    /// The thing under (x, y), if any. Later items win (nothing overlaps, so this only matters at borders).
    pub fn hit(&self, x: f64, y: f64) -> Option<Target> {
        self.items.iter().rev().find(|it| it.clip.contains(x, y) && shape_contains(it.target, it.rect, x, y)).map(|it| it.target)
    }

    /// The scroll offset that brings cell `index` of the list into its window (the current offset when it is visible).
    pub fn reveal(&self, index: usize) -> f64 {
        let Some(view) = self.view else { return self.scroll };
        let r = self.grid.rect(index, 0.0, 0.0);
        crate::search::scroll_to_show(self.scroll, r.y, r.bottom(), view.h, self.max_scroll)
    }

    /// The first cell of the row at the top of the list's window (what a size change keeps in view).
    pub fn first_visible(&self) -> usize {
        let pitch = self.grid.cell_h + self.grid.gap_y;
        if pitch <= 0.0 {
            return 0;
        }
        (self.scroll / pitch).floor() as usize * self.grid.cols.max(1)
    }

    /// The scroll offset that puts the row of cell `index` at the top of the window, kept within 0..=max_scroll.
    pub fn top_of(&self, index: usize) -> f64 {
        self.grid.rect(index, 0.0, 0.0).y.clamp(0.0, self.max_scroll)
    }

    /// The pin slot a tile dragged in Search's pinned list drops into at (x, y) (`Grid::slot_at` on the scrolled list).
    pub fn pin_slot(&self, pins: usize, x: f64, y: f64) -> usize {
        let Some(view) = self.view else { return 0 };
        self.grid.slot_at(pins, view.x, view.y - self.scroll, x, y)
    }

    /// Where pin slot `i` is drawn now (the scrolled list; whether it is visible or not).
    pub fn pin_rect(&self, i: usize) -> Option<Rect> {
        let view = self.view?;
        Some(self.grid.rect(i, view.x, view.y - self.scroll))
    }

    pub fn rect_of(&self, target: Target) -> Option<Rect> {
        self.items.iter().find(|it| it.target == target).map(|it| it.rect)
    }

    /// The two side rails (stage x 405.4 and 857.9, 17.1 stage px across) from under the plate down into the bar.
    pub fn rails(&self) -> [Rect; 2] {
        let g = &self.geo;
        let top = g.plate.y + g.k * (55.4 - 45.7);
        let bottom = self.bar.y + g.k * (581.4 - 550.65);
        [g.sx(405.4), g.sx(857.9)].map(|x| Rect::new(x, top, 17.1 * g.k, bottom - top))
    }

    /// Whether (x, y) is on a resize edge: `RESIZE_GRAB` x s px along the outer side of either rail (plus the rail's
    /// outermost `RESIZE_INSIDE` x s px, so the edge of the art itself can be taken too).
    #[cfg_attr(not(test), allow(dead_code))] // the program asks `resize_grip`, which adds the top / bottom grips and the corners
    pub fn on_resize_edge(&self, x: f64, y: f64) -> bool {
        let s = self.geo.s;
        let [l, r] = self.rails();
        if y < l.y || y >= l.bottom() {
            return false;
        }
        (x >= l.x - RESIZE_GRAB * s && x < l.x + RESIZE_INSIDE * s) || (x >= r.right() - RESIZE_INSIDE * s && x < r.right() + RESIZE_GRAB * s)
    }

    /// The resize grip at (x, y) (sheet coordinates). The side zones are those of `on_resize_edge`, but run from the top
    /// zone's top down to the bottom zone's bottom, so the corners can be taken. The top zone is the `RESIZE_GRAB` x s
    /// strip just above the tab row, the bottom zone the same strip just under the lowest art (the power rows, in Search),
    /// both as wide as the rails' outer edges plus the side grip. (The rails' end caps are not used: they sit inside the
    /// art, where a press must stay a press on the art.)
    pub fn resize_grip(&self, x: f64, y: f64) -> Grip {
        let s = self.geo.s;
        let [l, r] = self.rails();
        let (top_y, tab_y) = (self.geo.tab_row.y - RESIZE_GRAB * s, self.geo.tab_row.y);
        let bottom_y = self.art_bottom;
        let in_x = x >= l.x - RESIZE_GRAB * s && x < r.right() + RESIZE_GRAB * s;
        let in_y = y >= top_y && y < bottom_y + RESIZE_GRAB * s;
        Grip {
            left: in_y && x >= l.x - RESIZE_GRAB * s && x < l.x + RESIZE_INSIDE * s,
            right: in_y && x >= r.right() - RESIZE_INSIDE * s && x < r.right() + RESIZE_GRAB * s,
            top: in_x && y >= top_y && y < tab_y,
            bottom: in_x && y >= bottom_y && y < bottom_y + RESIZE_GRAB * s,
        }
    }
}

// --- the power wheel in the bar's black gap -------------------------------------------------------------------------------
// The bar's two lit halves (FR_BAR_L / FR_BAR_R in view.rs, the bar's local space: stage x 643.45 = 0, the bar's top at
// y 193.65) leave a black gap between them: x -40.4..32.6 down to y 220.55, narrowing to -30.4..22.6 at the bottom
// (y 230.55..233). The wheel's ring (111 x 66.5 stage px) is scaled to the narrow width less a little margin and centred
// on the gap's middle (x -3.9), its top `WHEEL_TOP` under the bar's top; the "Power and session" label goes under it.
/// The gap's middle and its narrow (bottom) edges, bar-local x.
pub const WHEEL_GAP_X: f64 = -3.9;
pub const WHEEL_GAP_BOTTOM: (f64, f64) = (-30.4, 22.6);
/// The ring's width in bar-local px (the 53 px narrow gap less 2 x 2 px), i.e. bar-local px per stage px of the wheel.
pub const WHEEL_W: f64 = 49.0 / 111.0;
/// The ring's top under the bar's top (bar-local px).
pub const WHEEL_TOP: f64 = 1.5;
/// A reply's text box (its hit area, and where a longer text is cut) is at most this many times the text size long.
pub const WHEEL_LABEL_EMS: f64 = 8.0;

/// Where the wheel sits on the sheet for the bar `bar` (any mode): the hub, the scale (`u` = sheet px per stage px of the
/// wheel = `k` x `WHEEL_W`, so it follows the launcher's scale), the closed wheel's area, each slot's arm and text box (the
/// text boxes run from the text's start to the panel's inner edge, so a long label is cut there), and the text sizes.
pub fn wheel_place(g: &Geo, bar: Rect) -> wheel::Place {
    use crate::wheel::{ARM_BOUNDS, RING_BOUNDS, ROW_PITCH, TEXT_PX, TEXT_X, TEXT_Y};
    // bar-local -> sheet, like view.rs `FrameGeom::b`
    let at = |x: f64, y: f64| (g.xw.at(g.bx(643.45) + g.k * x), bar.y + g.k * (y - 193.65));
    let hub = at(WHEEL_GAP_X, 193.65 + WHEEL_TOP - RING_BOUNDS.1 * WHEEL_W);
    let u = g.k * WHEEL_W;
    let zero = Rect::new(0.0, 0.0, 0.0, 0.0);
    let mut p = wheel::Place {
        hub,
        u,
        ring: zero,
        rest: zero,
        trigger: zero,
        rest_cy: 0.0,
        arms: [zero; 6],
        labels: [zero; 6],
        exclude: [zero; 2],
        text_px: (TEXT_PX * u).max(g.m.text_floor.1),
        rest_px: g.m.small_px.max(g.m.text_floor.1),
    };
    p.ring = p.rect(RING_BOUNDS);
    // the label under the ring sits between the ring and the bar's bottom edge (local 233)
    let bottom = at(WHEEL_GAP_BOTTOM.1, 233.0);
    p.rest_cy = (p.ring.bottom() + bottom.1) / 2.0;
    // the panel's inner edges (the rails' inner sides), a little in
    let (left, right) = (g.sx(405.4) + 17.1 * g.k + 4.0 * g.s, g.sx(857.9) - 4.0 * g.s);
    let halo = 3.25;
    for s in 0..6 {
        let b = ARM_BOUNDS[s];
        p.arms[s] = p.rect((b.0 - halo, b.1 - halo, b.2 + halo, b.3 + halo));
        let (top, end) = (p.pt(0.0, TEXT_Y[s] - ROW_PITCH / 2.0).1, p.pt(0.0, TEXT_Y[s] + ROW_PITCH / 2.0).1);
        let start = p.pt(TEXT_X[s] + if TEXT_X[s] > 0.0 { -2.0 } else { 2.0 }, 0.0).0;
        // as long as the longest reply needs ("Save Session" is about 6 x the text size), so the empty bar beyond a label
        // is not the label
        let reach = WHEEL_LABEL_EMS * p.text_px;
        let (bx0, bx1) = if TEXT_X[s] > 0.0 { (start, right.min(start + reach)) } else { (left.max(start - reach), start) };
        p.labels[s] = Rect::new(bx0, top, (bx1 - bx0).max(0.0), end - top);
    }
    // the hover area (owner, 2026-11-22): the whole bar (both lit halves and the gap) plus the strip above it up to the
    // top reply row's tops, across the panel's inner width; the emblems are cut out of it by `pick` (`exclude`)
    let top = p.labels[4].y.min(p.labels[5].y).min(p.ring.y);
    let (x0, x1) = (left.min(p.ring.x), right.max(p.ring.right()));
    let y1 = bar.bottom().max(bottom.1);
    p.rest = Rect::new(x0, top, x1 - x0, y1 - top);
    // the trigger (owner, 2026-11-22): only the black gap opens the closed wheel, so the contact is intentional; the gap's
    // wide part (local x -40.4..32.6, from the bar's top) down to the bar's bottom edge, which covers the ring and its label
    let (g0, g1) = (at(-40.4, 193.65), at(32.6, 233.0));
    let (t0, t1) = (g0.1.min(p.ring.y), g1.1.max(bottom.1));
    p.trigger = Rect::new(g0.0, t0, g1.0 - g0.0, t1 - t0);
    p.exclude = emblem_boxes(g, bar);
    p
}

/// The resize grip: this many px (x s) outside each rail, and this many inside its outer edge.
pub const RESIZE_GRAB: f64 = 8.0;
pub const RESIZE_INSIDE: f64 = 3.0;

#[cfg(test)]
mod tests {
    use super::*;

    /// The layout at s = 1 (the owner's 10 pt font).
    fn g1() -> Geo {
        Geo::new(&Metrics::reference())
    }

    /// The reference metrics with the two power rows (`power = rows`): the layout the row tests were written for.
    fn m_rows() -> Metrics {
        Metrics::reference().with_power(PowerUi::Rows)
    }

    fn rows1() -> Geo {
        Geo::new(&m_rows())
    }

    fn input_at(geo: Geo, mode: Mode, pins: usize, apps: usize, files: usize, scroll: f64) -> Input {
        Input { geo, mode, pins, apps, files, hits: 0, results: false, scroll: [scroll; 3], emblems: true, files_only: false }
    }

    fn input(mode: Mode, pins: usize, apps: usize, files: usize, scroll: f64) -> Input {
        input_at(g1(), mode, pins, apps, files, scroll)
    }

    #[test]
    fn points_become_logical_px_like_qt() {
        assert!((pt_to_px(10.0, 0.0) - 13.333_333).abs() < 1e-5, "10 pt at the default 96 dpi");
        assert!((pt_to_px(8.0, 0.0) - 10.666_667).abs() < 1e-5);
        assert!((pt_to_px(10.0, 120.0) - 16.666_667).abs() < 1e-5, "forceFontDPI = 120");
        assert_eq!(pt_to_px(9.0, 72.0), 9.0, "72 dpi: a point is a pixel");
        assert!((pt_to_px(10.0, -5.0) - 13.333_333).abs() < 1e-5, "a negative dpi is not forced");
    }

    #[test]
    fn the_scale_follows_the_font_and_is_one_at_ten_points() {
        let m = Metrics::reference();
        assert_eq!((m.s, m.font_px), (1.0, REF_FONT_PX));
        assert!((m.small_px - 10.666_667).abs() < 1e-5);
        let big = Metrics::new(12.5, 10.0, 0.0, None);
        assert!((big.s - 1.25).abs() < 1e-9, "12.5 pt is 1.25 x 10 pt");
        let dpi = Metrics::new(10.0, 8.0, 120.0, None);
        assert!((dpi.s - 1.25).abs() < 1e-9, "forceFontDPI = 120 scales like a 12.5 pt font");
    }

    #[test]
    fn the_scale_is_capped_so_the_sheet_fits_the_screen() {
        // 1440 x 900 logical (the laptop at scale 2): the sheet at s may fill 96 % of the height at most
        let cap = max_scale(1440.0, 900.0);
        assert!((cap - 900.0 / 704.0 * 0.96).abs() < 1e-9 && cap < 1.25);
        let m = Metrics::new(12.5, 8.0, 0.0, Some((1440.0, 900.0)));
        assert!((m.s - cap).abs() < 1e-9, "wanted 1.25, got the cap");
        let g = Geo::new(&m);
        assert!(g.sheet_w <= 1440 && g.sheet_h <= 900, "{} x {}", g.sheet_w, g.sheet_h);
        assert!((m.font_px / m.s - REF_FONT_PX).abs() < 1e-9, "the text shrinks with the cap");
        let roomy = Metrics::new(12.5, 8.0, 0.0, Some((3840.0, 2160.0)));
        assert!((roomy.s - 1.25).abs() < 1e-9, "no cap on a big screen");
    }

    #[test]
    fn kickoffs_cell_at_ten_points_is_104_square() {
        let g = g1();
        // smallSpacing 4: 2 x (2 x 4) padding + 48 icon + 4 descent + 2 lines of 18
        assert_eq!((g.line_h, g.descent, g.small_spacing), (18.0, 4.0, 4.0));
        assert_eq!(g.cell, 16.0 + 48.0 + 4.0 + 36.0);
        assert_eq!(g.cell, 104.0);
        assert_eq!((g.tile_grid.cell_w, g.tile_grid.cell_h), (104.0, 104.0), "square like Kickoff");
    }

    #[test]
    fn icons_keep_their_kirigami_sizes_at_any_scale() {
        for pt in [8.0, 10.0, 12.5, 16.0] {
            let g = Geo::new(&Metrics::new(pt, 8.0, 0.0, None));
            // the cell grows with the text only; the icon inside it is the fixed 48
            assert_eq!(g.cell - (4.0 * g.small_spacing + g.descent + 2.0 * g.line_h), ICON_TILE, "{pt} pt");
        }
        assert_eq!((ICON_TILE, ICON_LIST, ICON_POWER), (48.0, 32.0, 22.0));
    }

    #[test]
    fn columns_are_the_width_over_the_cell_and_centred() {
        let g = g1();
        assert_eq!(g.tile_grid.cols, 6, "floor(706 / 104)");
        let r0 = g.tile_grid.rect(0, g.inset, 128.0);
        let r5 = g.tile_grid.rect(5, g.inset, 128.0);
        let r6 = g.tile_grid.rect(6, g.inset, 128.0);
        assert_eq!((r0.x, r0.y, r0.w, r0.h), (g.inset + 41.0, 128.0, 104.0, 104.0), "(706 - 624) / 2 = 41 on each side");
        assert_eq!(r5.x + r5.w, g.inset + g.inner_w - 41.0);
        assert_eq!((r6.x, r6.y), (r0.x, 128.0 + 104.0), "the seventh wraps to the second row");
        let big = Geo::new(&Metrics::new(12.5, 8.0, 0.0, None));
        assert_eq!(big.tile_grid.cols, (big.inner_w / big.cell).floor() as usize);
        assert!(big.tile_grid.cols as f64 * big.cell <= big.inner_w);
    }

    #[test]
    fn rows_for_counts() {
        let tiles = g1().tile_grid;
        assert_eq!(tiles.rows(0), 0);
        assert_eq!(tiles.rows(1), 1);
        assert_eq!(tiles.rows(6), 1);
        assert_eq!(tiles.rows(7), 2);
        assert_eq!(tiles.rows(40), 7);
        assert_eq!(tiles.height(0), 0.0);
        assert_eq!(tiles.height(7), 208.0);
        let cards = g1().file_grid;
        assert_eq!(cards.cols, 3);
        assert_eq!(cards.height(6), 2.0 * 80.0 + 10.0);
    }

    #[test]
    fn file_cards_fill_the_width() {
        let g = g1();
        let last = g.file_grid.rect(2, g.inset, 128.0);
        assert!((last.x + last.w - (g.inset + g.inner_w)).abs() < 1e-9);
        assert_eq!(g.file_grid.rect(3, g.inset, 128.0).y, 128.0 + 80.0 + 10.0);
    }

    #[test]
    fn the_game_horizontals_map_within_a_pixel() {
        // stage x 424.9 / 840.3 (cards), 419.9 / 860.55 (plate), 479.5 / 800.5 (buttons), 416.9 / 862.05 (bar)
        let g = g1();
        let near = |a: f64, b: f64| assert!((a - b).abs() <= 1.0, "{a} vs {b}");
        near(g.sx(424.9), g.inset);
        near(g.sx(840.3), g.inset + g.inner_w);
        near(g.sx(419.9), g.plate.x);
        near(g.sx(860.55), g.plate.x + g.plate.w);
        near(g.sx(416.9), g.bar_search.x);
        near(g.sx(862.05), g.bar_search.x + g.bar_search.w);
        // with the power rows 704 tall; with the wheel (the default) they and their height are gone: the bar at Search's
        // height (499.5 + 66.9) and the foot under it
        assert_eq!((rows1().sheet_w, rows1().sheet_h), (840, 704), "the sheet at s = 1 with the power rows");
        assert_eq!((g.sheet_w, g.sheet_h), (840, 576), "the sheet at s = 1 with the wheel");
    }

    #[test]
    fn at_a_larger_scale_every_piece_scales_with_it() {
        let (a, b) = (g1(), Geo::new(&Metrics::new(12.5, 8.0, 0.0, None)));
        assert!((b.s - 1.25).abs() < 1e-9);
        let near = |x: f64, y: f64, what: &str| assert!((x * 1.25 - y).abs() <= 1.0, "{what}: {x} x 1.25 vs {y}");
        let pairs = [
            ("tab row", a.tab_row, b.tab_row),
            ("plate", a.plate, b.plate),
            ("close", a.close, b.close),
            ("pin view", a.pin_view, b.pin_view),
            ("main view", a.main_view, b.main_view),
            ("bar search", a.bar_search, b.bar_search),
            ("bar other", a.bar_other, b.bar_other),
            ("power 0", a.power_rect(0), b.power_rect(0)),
            ("power 7", a.power_rect(7), b.power_rect(7)),
            ("tab 2", a.tab_rect(Mode::Files), b.tab_rect(Mode::Files)),
        ];
        for (name, p, q) in pairs {
            near(p.x, q.x, name);
            near(p.y, q.y, name);
            near(p.w, q.w, name);
            near(p.h, q.h, name);
        }
        near(a.sheet_w as f64, b.sheet_w as f64, "sheet w");
        near(a.sheet_h as f64, b.sheet_h as f64, "sheet h");
        near(a.inset, b.inset, "inset");
        near(a.inner_w, b.inner_w, "inner width");
        near(a.scroll_step, b.scroll_step, "scroll step");
        near(a.sx(500.0), b.sx(500.0), "stage x");
        // the cards scale too (their height is at least 80 x s)
        near(a.file_grid.cell_h, b.file_grid.cell_h, "card height");
        // the layout built from it scales the same way
        let (la, lb) = (Layout::build(&input_at(a, Mode::Search, 3, 3, 3, 0.0)), Layout::build(&input_at(b, Mode::Search, 3, 3, 3, 0.0)));
        near(la.bar.y, lb.bar.y, "layout bar");
    }

    #[test]
    fn power_buttons_are_tall_enough_for_the_icon_and_a_line_of_text() {
        for pt in [6.0, 8.0, 10.0, 12.5, 16.0] {
            let g = Geo::new(&Metrics::new(pt, 8.0, 0.0, None).with_power(PowerUi::Rows));
            assert!(g.pwr_h >= ICON_POWER + 4.0 * g.small_spacing, "{pt} pt: {}", g.pwr_h);
            assert!(g.pwr_h >= g.line_h);
            assert!(g.power_rect(7).bottom() <= g.sheet_h as f64, "{pt} pt: the rows fit the sheet");
        }
        assert_eq!(g1().pwr_h, 40.0);
    }

    #[test]
    fn the_resting_view_fits_the_sheet_without_overlap() {
        let l = Layout::build(&input(Mode::Search, 40, 300, 30, 0.0));
        assert!(!l.items.iter().any(|it| matches!(it.target, Target::Card(_))), "Search shows pinned apps only");
        for g in [rows1(), Geo::new(&Metrics::new(12.5, 8.0, 0.0, None).with_power(PowerUi::Rows)), Geo::new(&Metrics::new(8.0, 8.0, 0.0, None).with_power(PowerUi::Rows))] {
            assert!(g.tab_row.bottom() <= g.plate.y);
            assert!(g.plate.bottom() <= g.pin_view.y);
            assert!(g.pin_view.bottom() <= g.bar_search.y - 6.0 * g.s, "the bar's crown sits 6 px above its body");
            assert!(g.bar_search.bottom() <= g.pwr_y);
            assert!(g.power_rect(7).bottom() <= g.sheet_h as f64);
            assert!(g.bar_other.bottom() <= g.sheet_h as f64);
            assert!(g.main_view.bottom() <= g.bar_other.y - 6.0 * g.s);
            let l = Layout::build(&input_at(g, Mode::Search, 40, 300, 30, 0.0));
            for it in &l.items {
                assert!(it.rect.x >= 0.0 && it.rect.x + it.rect.w <= g.sheet_w as f64, "{:?} inside the sheet horizontally", it.target);
            }
        }
    }

    #[test]
    fn eight_power_buttons_in_two_rows_of_four() {
        let l = Layout::build(&input_at(rows1(), Mode::Search, 3, 3, 3, 0.0));
        let rects: Vec<Rect> = (0..8).map(|i| l.rect_of(Target::Power(i)).expect("present in Search")).collect();
        assert_eq!(POWER.len(), 8);
        let g = rows1();
        let sheet = Rect::new(0.0, 0.0, g.sheet_w as f64, g.sheet_h as f64);
        for (i, a) in rects.iter().enumerate() {
            assert!(a.x >= sheet.x && a.right() <= sheet.w && a.y >= sheet.y && a.bottom() <= sheet.h, "{i} inside the sheet");
            assert!(a.y >= g.bar_search.bottom(), "{i} below the bar");
            for b in &rects[i + 1..] {
                assert!(!a.intersects(b), "{a:?} overlaps {b:?}");
            }
        }
        assert!(rects[..4].iter().all(|r| r.y == rects[0].y) && rects[4..].iter().all(|r| r.y == rects[4].y));
        assert!(rects[4].y > rects[0].bottom(), "row 2 is under row 1");
        assert!(rects.windows(2).take(3).all(|w| w[1].x > w[0].right()), "columns left to right with a gap");
        assert_eq!((rects[0].x, rects[3].right()), (g.plate.x, g.plate.right()), "the rows are as wide as the title plate");
        assert_eq!(POWER[0].action, Action::Lock);
        assert_eq!(POWER[3].action, Action::SwitchUser);
        assert_eq!(POWER[4].action, Action::Sleep);
        assert_eq!(POWER[7].action, Action::ShutDown);
    }

    #[test]
    fn power_ends_follow_the_column() {
        let ends: Vec<Ends> = (0..8).map(power_ends).collect();
        let row = [Ends::Left, Ends::Straight, Ends::Straight, Ends::Right];
        assert_eq!(&ends[..4], &row, "session row");
        assert_eq!(&ends[4..], &row, "power row");
        assert_eq!(ends_of(Target::Close), Ends::Straight, "the back button has its own outline (back_contains)");
        assert_eq!(ends_of(Target::Tab(Mode::Apps)), Ends::Straight);
    }

    #[test]
    fn the_cut_corner_is_not_hit() {
        let r = Rect::new(100.0, 10.0, 80.0, 40.0);
        // left cut: the diagonal runs from (100, 10) to (140, 50)
        assert!(!button_contains(r, Ends::Left, 102.0, 48.0), "bottom-left corner is cut away");
        assert!(button_contains(r, Ends::Left, 102.0, 12.0), "top-left corner is kept");
        assert!(button_contains(r, Ends::Left, 125.0, 30.0), "inside the diagonal");
        assert!(!button_contains(r, Ends::Left, 115.0, 30.0), "outside the diagonal");
        assert!(button_contains(r, Ends::Left, 178.0, 48.0), "bottom-right corner is kept");
        // right cut: the diagonal runs from (180, 10) to (140, 50)
        assert!(!button_contains(r, Ends::Right, 178.0, 48.0));
        assert!(button_contains(r, Ends::Right, 102.0, 48.0));
        assert!(button_contains(r, Ends::Straight, 102.0, 48.0) && button_contains(r, Ends::Straight, 178.0, 48.0));
        assert!(!button_contains(r, Ends::Straight, 90.0, 30.0), "outside the rectangle");
    }

    #[test]
    fn the_back_button_is_hit_on_its_real_outline() {
        let g = g1();
        let r = g.close;
        assert!((r.w - 79.9 * 0.9490051 * BASE_K).abs() < 1e-9 && (r.h - 26.9 * 0.9490051 * BASE_K).abs() < 1e-9, "the game's size x K");
        assert!((r.right() - (g.plate.right() - PLATE_CHAMFER * g.k)).abs() < 1e-9, "right edge at the title plate's chamfer");
        assert!(r.bottom() <= g.plate.y, "it stays above the title plate");
        assert!(back_contains(r, r.x + 8.0, r.y + 3.0), "top-left corner is kept");
        assert!(!back_contains(r, r.x + 3.0, r.bottom() - 3.0), "bottom-left corner is cut away");
        assert!(back_contains(r, r.x + BACK_CUT * r.w + 3.0, r.bottom() - 3.0), "just inside the diagonal at the bottom");
        assert!(back_contains(r, r.right() - 1.0, r.bottom() - 1.0), "bottom-right corner is kept");
        assert!(!back_contains(r, r.x - 1.0, r.y + 5.0), "outside the rectangle");
        let l = Layout::build(&input(Mode::Search, 3, 3, 3, 0.0));
        assert_eq!(l.hit(r.x + 3.0, r.bottom() - 3.0), None, "the cut corner hits nothing");
        assert_eq!(l.hit(r.cx(), r.cy()), Some(Target::Close));
    }

    #[test]
    fn a_polygon_becomes_bands_of_rectangles() {
        // a plain rectangle: one rectangle, the bands merged
        let rect = [(10.0, 4.0), (50.0, 4.0), (50.0, 20.0), (10.0, 20.0)];
        assert_eq!(polygon_rects(&rect, 2), vec![(10, 4, 40, 16)]);
        // the back button's shape: the bottom-left corner is cut at 45 degrees
        let cut = [(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (20.0, 20.0)];
        let rects = polygon_rects(&cut, 2);
        let covers = |px: i32, py: i32| rects.iter().any(|r| px >= r.0 && px < r.0 + r.2 && py >= r.1 && py < r.1 + r.3);
        assert!(covers(2, 1) && covers(39, 19) && covers(25, 19), "the kept parts are covered");
        assert!(!covers(2, 18) && !covers(10, 15), "the cut-away corner is not (within the 2 px step)");
        assert!(rects.len() > 5, "the diagonal is a staircase: {rects:?}");
        // a degenerate polygon covers nothing
        assert!(polygon_rects(&[(0.0, 0.0), (5.0, 5.0)], 2).is_empty());
    }

    #[test]
    fn scrolling_is_limited_and_culls_tiles() {
        // 40 pins = 7 rows of 104 = 728 px in a 336 px window.
        let l = Layout::build(&input(Mode::Search, 40, 0, 0, 0.0));
        assert_eq!(l.max_scroll, 728.0 - 336.0);
        let visible_pins = l.items.iter().filter(|it| matches!(it.target, Target::Pin(_))).count();
        assert_eq!(visible_pins, 24, "three whole rows and the top of the fourth (312 < 336) are in the window; 4 x 6 tiles");
        let far = Layout::build(&input(Mode::Search, 40, 0, 0, 10_000.0));
        assert_eq!(far.scroll, far.max_scroll, "over-scrolling stops at the end");
        let negative = Layout::build(&input(Mode::Search, 40, 0, 0, -50.0));
        assert_eq!(negative.scroll, 0.0);
        let few = Layout::build(&input(Mode::Search, 5, 0, 0, 100.0));
        assert_eq!(few.max_scroll, 0.0, "nothing to scroll when everything fits");
    }

    #[test]
    fn hit_testing_respects_the_clip() {
        let l = Layout::build(&input_at(rows1(), Mode::Search, 40, 0, 12, 0.0));
        let g = rows1();
        assert_eq!(l.hit(100.0, 140.0), Some(Target::Pin(0)));
        assert_eq!(l.hit(g.inset + 5.0, 140.0), None, "the margin left of the centred columns");
        assert_eq!(l.hit(520.0, 260.0), Some(Target::Pin(10)), "row 1, column 4");
        assert_eq!(l.hit(60.0, 600.0), Some(Target::Power(0)), "Lock, top left");
        assert_eq!(l.hit(700.0, 670.0), Some(Target::Power(7)), "Shut Down, bottom right");
        assert_eq!(l.hit(300.0, 634.0), None, "the gap between the two rows");
        assert_eq!(l.hit(g.power_rect(0).x + g.pwr_w + 2.0, 600.0), None, "the gap between two columns");
        assert_eq!(l.hit(10.0, 600.0), None, "empty transparent space launches nothing");
        assert_eq!(l.hit(770.0, 30.0), Some(Target::Close));
        assert_eq!(l.hit(70.0, 30.0), Some(Target::Tab(Mode::Search)));
        assert_eq!(l.hit(g.tab_rect(Mode::Apps).cx(), 30.0), Some(Target::Tab(Mode::Apps)));
        assert_eq!(l.hit(500.0, 30.0), None);
        // the tabs are as tall as the return button, and still above the plate
        assert_eq!(g.tab_rect(Mode::Search).h, g.close.h, "same height as the return button");
        assert!(g.tab_rect(Mode::Files).bottom() <= g.plate.y, "above the plate");
        assert!(g.tab_rect(Mode::Files).right() < g.close.x, "clear of the return button");
        // ... and inside the plate's chamfered top corners: from where its flat top edge starts to where it ends
        let cut = PLATE_CHAMFER * g.k;
        assert!((g.tab_rect(Mode::Search).x - (g.plate.x + cut)).abs() < 1e-9, "the first tab starts at the left chamfer");
        assert!((g.close.right() - (g.plate.right() - cut)).abs() < 1e-9, "the return button ends at the right chamfer");
        // a tile of the fourth row sticks out of the window at scroll 0 but is invisible there, so it cannot be hit
        let scrolled = Layout::build(&input_at(rows1(), Mode::Search, 40, 0, 12, 100.0));
        assert_eq!(scrolled.hit(100.0, 479.0), None, "below the window, above the bar");
        assert_eq!(scrolled.hit(100.0, 137.0), Some(Target::Pin(0)), "row 0 is still partly visible at scroll 100");
    }

    #[test]
    fn a_dragged_pin_drops_into_the_cell_under_the_pointer_held_inside_the_grid() {
        let l = Layout::build(&input_at(rows1(), Mode::Search, 14, 0, 0, 0.0));
        let cols = l.grid.cols;
        assert_eq!(cols, 6);
        let centre = |i: usize| l.pin_rect(i).map(|r| (r.cx(), r.y + r.h / 2.0)).unwrap();
        for i in 0..14 {
            let (x, y) = centre(i);
            assert_eq!(l.pin_slot(14, x, y), i, "the centre of cell {i} is cell {i}");
            assert_eq!(l.hit(x, y), Some(Target::Pin(i)), "the same cell the hit test finds");
        }
        let first = l.pin_rect(0).unwrap();
        assert_eq!(l.pin_slot(14, first.x - 200.0, first.y + 1.0), 0, "left of the grid: the first column");
        assert_eq!(l.pin_slot(14, first.x + 10_000.0, first.y + 1.0), cols - 1, "right of it: the last column of that row");
        assert_eq!(l.pin_slot(14, first.x + 1.0, first.y - 500.0), 0, "above: the first row");
        // 14 cells: rows of 6, 6, 2; under the last row, its column; past the last cell of the short row, the last cell
        let (x1, _) = centre(1);
        assert_eq!(l.pin_slot(14, x1, 10_000.0), 13, "under the grid, column 1 of the last row = cell 13");
        let (x5, y12) = (centre(5).0, centre(12).1);
        assert_eq!(l.pin_slot(14, x5, y12), 13, "the empty end of the short last row: the last cell");
        assert_eq!(l.pin_slot(0, 0.0, 0.0), 0);
        // scrolled: the cell under the point moves with the list
        let scrolled = Layout::build(&input_at(rows1(), Mode::Search, 40, 0, 0, 100.0));
        let (x, y) = scrolled.pin_rect(7).map(|r| (r.cx(), r.y + r.h / 2.0)).unwrap();
        assert_eq!(scrolled.pin_slot(40, x, y), 7);
    }

    #[test]
    fn the_stretch_widens_only_the_two_bands() {
        let g = Geo::with_extra(&Metrics::reference(), 100.0);
        let w = g.xw;
        assert_eq!(w.at(w.l0 - 5.0), w.l0 - 5.0, "left of the left band nothing moves");
        assert_eq!(w.at(w.l1), w.l1 + 50.0, "the left band grows by half the extra width");
        assert!((w.at((w.l1 + w.r0) / 2.0) - ((w.l1 + w.r0) / 2.0 + 50.0)).abs() < 1e-9, "the centre moves by half");
        assert!((w.at(w.r1) - (w.r1 + 100.0)).abs() < 1e-9, "the right band grows by the other half");
        assert_eq!(w.at(800.0), 900.0, "right of the bands everything moves by the extra width");
        // monotonic and continuous
        let mut last = w.at(0.0);
        for i in 1..=8400 {
            let x = i as f64 / 10.0;
            let y = w.at(x);
            assert!(y >= last && y - last < 10.0, "at {x}");
            last = y;
        }
        assert_eq!(Geo::new(&Metrics::reference()).xw.at(500.0), 500.0, "no extra width: no stretch");
    }

    #[test]
    fn a_wider_sheet_widens_every_spanning_piece() {
        let (a, b) = (g1(), Geo::with_extra(&Metrics::reference(), 333.3));
        assert_eq!(b.sheet_w, (840.0_f64 + 333.3).ceil() as i32);
        assert_eq!(b.sheet_h, a.sheet_h, "the height stays");
        for (name, p, q) in [("plate", a.plate, b.plate), ("bar", a.bar_search, b.bar_search), ("main view", a.main_view, b.main_view)] {
            assert_eq!(p.x, q.x, "{name} keeps its left edge");
            assert!((q.w - p.w - 333.3).abs() < 1e-9, "{name} is 333.3 wider");
        }
        assert!((b.close.right() - (b.plate.right() - PLATE_CHAMFER * b.k)).abs() < 1e-9, "the close button stays at the plate's right chamfer");
        assert!((b.sx(857.9) - a.sx(857.9) - 333.3).abs() < 1e-9, "the right rail moves by the extra width");
        assert_eq!(b.sx(405.4), a.sx(405.4), "the left rail stays");
        // the grids follow Kickoff: columns = floor(width / cell), the block centred
        assert_eq!(b.tile_grid.cols, (b.inner_w / b.cell).floor() as usize);
        assert!(b.tile_grid.cols > a.tile_grid.cols);
        assert!((b.tile_grid.off_x - (b.inner_w - b.tile_grid.cols as f64 * b.cell) / 2.0).abs() < 1e-9);
        // the power rows stay as wide as the plate
        assert!((b.power_rect(7).right() - b.plate.right()).abs() < 1e-9);
        let l = Layout::build(&input_at(b, Mode::Search, 40, 300, 30, 0.0));
        for it in &l.items {
            assert!(it.rect.x >= 0.0 && it.rect.right() <= b.sheet_w as f64, "{:?} inside the wider sheet", it.target);
        }
    }

    #[test]
    fn the_width_is_kept_between_the_base_and_the_screen() {
        assert_eq!(extra_for_width(None, 1.0, Some(1920.0)), 0.0, "no width: the base");
        assert_eq!(extra_for_width(Some(600.0), 1.0, Some(1920.0)), 0.0, "never narrower than the base");
        assert_eq!(extra_for_width(Some(1000.0), 1.0, Some(1920.0)), 160.0);
        assert!((extra_for_width(Some(5000.0), 1.0, Some(1920.0)) - (1920.0 * 0.96 - 840.0)).abs() < 1e-9, "96 % of the screen at most");
        assert_eq!(extra_for_width(Some(5000.0), 1.0, None), 4160.0, "no screen known: no cap");
        assert_eq!(extra_for_width(Some(1000.0), 1.25, Some(800.0)), 0.0, "a screen narrower than the base: the base");
    }

    #[test]
    fn a_drag_width_is_symmetric_about_the_middle() {
        // the sheet 840 wide, the pointer grabbed 4 px outside the right edge's art: margin = 420 - |844 - 420| = -4
        assert_eq!(drag_width(844.0, 840.0, -4.0), 840.0, "no movement: no change");
        assert_eq!(drag_width(894.0, 840.0, -4.0), 940.0, "50 px to the right: 100 px wider (50 each side)");
        assert_eq!(drag_width(-54.0, 840.0, -4.0), 940.0, "the same on the left edge");
        // after the window grew to 940 and re-centred, the same screen point is 50 px further right in the window
        assert_eq!(drag_width(944.0, 940.0, -4.0), 940.0, "the re-centring does not feed back");
    }

    #[test]
    fn the_resize_edges_are_beside_the_rails() {
        for extra in [0.0, 200.0] {
            let l = Layout::build(&input_at(Geo::with_extra(&Metrics::reference(), extra), Mode::Search, 3, 3, 3, 0.0));
            let [left, right] = l.rails();
            let y = left.cy();
            assert!(l.on_resize_edge(left.x - 4.0, y), "just outside the left rail");
            assert!(l.on_resize_edge(right.right() + 4.0, y), "just outside the right rail ({extra})");
            assert!(!l.on_resize_edge(left.x - 10.0, y) && !l.on_resize_edge(right.right() + 10.0, y), "beyond the grip");
            assert!(!l.on_resize_edge(left.cx() + 6.0, y), "the rail's inner part is not an edge");
            assert!(!l.on_resize_edge(left.x - 4.0, left.y - 2.0), "not above the rail");
            assert_eq!(l.hit(left.x - 4.0, y), None, "the grip covers no button");
        }
    }

    #[test]
    fn the_height_is_kept_between_the_base_and_the_output() {
        assert_eq!(Geo::base_height(&Metrics::reference()), 576.0, "with the wheel");
        let base = Geo::base_height(&m_rows());
        assert_eq!(base, 704.0);
        assert_eq!(extra_for_height(None, base, Some(900.0)), 0.0, "no height: the base");
        assert_eq!(extra_for_height(Some(500.0), base, Some(900.0)), 0.0, "never shorter than the base");
        assert_eq!(extra_for_height(Some(800.0), base, Some(1080.0)), 96.0);
        assert!((extra_for_height(Some(5000.0), base, Some(1080.0)) - (1080.0 * 0.96 - 704.0)).abs() < 1e-9, "96 % of the output at most");
        assert_eq!(extra_for_height(Some(5000.0), base, None), 4296.0, "no output known: no cap");
        assert_eq!(extra_for_height(Some(900.0), base, Some(600.0)), 0.0, "an output shorter than the base: the base");
    }

    #[test]
    fn a_taller_sheet_grows_the_lists_and_moves_what_hangs_below() {
        let (a, b) = (g1(), Geo::with_extras(&Metrics::reference(), 0.0, 120.0));
        assert_eq!(b.sheet_h, a.sheet_h + 120);
        assert_eq!((a.extra_h, b.extra_h), (0.0, 120.0));
        assert_eq!(b.sheet_w, a.sheet_w, "the width stays");
        // the title plate, the tabs and the back button stay; the lists grow; the bars and the power rows move down
        assert_eq!((b.plate, b.tab_row, b.close), (a.plate, a.tab_row, a.close));
        assert_eq!(b.pin_view.h, a.pin_view.h + 120.0);
        assert_eq!(b.main_view.h, a.main_view.h + 120.0);
        assert_eq!(b.bar_search.y, a.bar_search.y + 120.0);
        assert_eq!(b.bar_other.y, a.bar_other.y + 120.0);
        for i in 0..POWER.len() {
            assert_eq!(b.power_rect(i).y, a.power_rect(i).y + 120.0);
            assert_eq!(b.power_rect(i).h, a.power_rect(i).h, "the buttons keep their size");
        }
        // more rows are visible and the scroll limit follows: 40 tiles, cell 80 px, columns = floor(706 / cell)
        let (la, lb) = (Layout::build(&input_at(a, Mode::Apps, 0, 40, 0, 0.0)), Layout::build(&input_at(b, Mode::Apps, 0, 40, 0, 1e9)));
        assert_eq!(la.max_scroll - lb.max_scroll, 120.0, "the scroll range shrinks by what the list grew");
        let visible = |l: &Layout| l.items.iter().filter(|it| matches!(it.target, Target::App(_))).count();
        assert!(visible(&lb) >= visible(&la), "at least as many tiles in view");
        assert_eq!(Geo::with_extras(&Metrics::reference(), 0.0, -5.0).sheet_h, a.sheet_h, "never shorter than the base");
    }

    #[test]
    fn a_drag_height_is_symmetric_about_the_surface_middle() {
        // a 900 px tall surface, a 704 px sheet in it, the pointer grabbed on the bottom grip 4 px under the sheet's art edge
        let margin = drag_margin(450.0 + 352.0 + 4.0, 900.0, 704.0);
        assert_eq!(margin, -4.0, "4 px outside the edge");
        assert_eq!(drag_height(450.0 + 352.0 + 4.0, 900.0, margin), 704.0, "no movement: no change");
        assert_eq!(drag_height(450.0 + 352.0 + 54.0, 900.0, margin), 804.0, "50 px down: 100 px taller (50 each side)");
        assert_eq!(drag_height(450.0 - 352.0 - 54.0, 900.0, margin), 804.0, "the same from the top edge");
        assert_eq!(drag_margin(450.0 - 352.0 - 4.0, 900.0, 704.0), -4.0, "the top edge gives the same margin");
        // the centre is the SURFACE's middle: the same pointer measured from the sheet's own middle (offset 98 px) differs
        let off = sheet_offset(true, (1440.0, 900.0), (840.0, 704.0));
        assert_eq!(off, (300.0, 98.0));
        let (sx, sy) = to_sheet((300.0 + 840.0 + 4.0, 98.0 + 352.0), off);
        assert_eq!((sx, sy), (844.0, 352.0));
        assert_eq!(drag_margin(300.0 + 840.0 + 4.0, 1440.0, 840.0), -4.0, "horizontal: the surface centre is 720");
        assert_eq!(drag_width(300.0 + 840.0 + 54.0, 1440.0, -4.0), 940.0);
    }

    #[test]
    fn the_sheet_is_centred_in_a_full_screen_surface() {
        assert_eq!(sheet_offset(true, (1440.0, 900.0), (840.0, 704.0)), (300.0, 98.0));
        assert_eq!(sheet_offset(true, (1440.0, 900.0), (841.0, 705.0)), (300.0, 98.0), "rounded to whole px (299.5, 97.5 -> away from zero)");
        assert_eq!(sheet_offset(true, (1000.0, 700.0), (1000.0, 700.0)), (0.0, 0.0));
        assert_eq!(sheet_offset(true, (800.0, 600.0), (840.0, 704.0)), (0.0, 0.0), "a sheet larger than the surface is not pushed off");
        assert_eq!(sheet_offset(false, (1440.0, 900.0), (840.0, 704.0)), (0.0, 0.0), "no backdrop: the window is the sheet");
        // pointer -> sheet: a point on the sheet's top-left corner is (0, 0); a point on the surface's middle is the sheet's
        let off = sheet_offset(true, (1440.0, 900.0), (840.0, 704.0));
        assert_eq!(to_sheet((300.0, 98.0), off), (0.0, 0.0));
        assert_eq!(to_sheet((720.0, 450.0), off), (420.0, 352.0));
        // and hit-testing through it: Lock (power 0) is where the sheet says, shifted by the offset on the surface
        let l = Layout::build(&input_at(rows1(), Mode::Search, 3, 3, 3, 0.0));
        let r = rows1().power_rect(0);
        assert_eq!(l.hit(to_sheet((300.0 + r.cx(), 98.0 + r.cy()), off).0, to_sheet((300.0 + r.cx(), 98.0 + r.cy()), off).1), Some(Target::Power(0)));
        assert_eq!(l.hit(r.cx(), r.cy()), Some(Target::Power(0)), "without the offset it is the same sheet point");
        assert_ne!(l.hit(to_sheet((r.cx(), r.cy()), off).0, to_sheet((r.cx(), r.cy()), off).1), Some(Target::Power(0)), "an unshifted surface point misses it");
    }

    #[test]
    fn the_files_only_popup_hangs_from_the_top_and_has_no_tabs_or_wheel() {
        assert_eq!(sheet_offset_from(true, (1440.0, 900.0), (840.0, 704.0), true), (300.0, 0.0), "flush with the top edge");
        assert_eq!(sheet_offset_from(true, (1440.0, 900.0), (840.0, 704.0), false), (300.0, 98.0), "the normal centred sheet");
        assert_eq!(sheet_offset_from(false, (1440.0, 900.0), (840.0, 704.0), true), (0.0, 0.0), "the window is the sheet");
        let mut input = input_at(rows1(), Mode::Files, 3, 3, 7, 0.0);
        input.files_only = true;
        let l = Layout::build(&input);
        for mode in Mode::ALL {
            assert_eq!(l.rect_of(Target::Tab(mode)), None, "{mode:?}: no tab is drawn or clickable");
        }
        assert!(l.wheel.is_none(), "the power wheel is off in this mode");
        assert!(l.rect_of(Target::Close).is_some(), "the close button stays");
        assert!(l.rect_of(Target::SortNext).is_some(), "the bar's emblems stay");
    }

    #[test]
    fn with_the_wheel_the_power_rows_and_their_height_are_gone() {
        let g = g1();
        assert_eq!(g.m.power, PowerUi::Wheel, "the default");
        let l = Layout::build(&input(Mode::Search, 3, 3, 3, 0.0));
        assert!(!l.items.iter().any(|it| matches!(it.target, Target::Power(_))), "no rows laid out, so none drawn or hit");
        assert_eq!(l.art_bottom, l.bar.bottom(), "the bottom grip is under the bar");
        assert!(l.resize_grip(g.sheet_w as f64 / 2.0, l.art_bottom + 4.0).bottom);
        assert!(l.art_bottom + RESIZE_GRAB * g.s <= g.sheet_h as f64, "the grip fits the sheet");
        // every mode the same: the bar at Search's height, the lists as tall as Search's pins
        assert_eq!((g.bar_other, g.main_view), (g.bar_search, g.pin_view));
        assert_eq!(g.sheet_h as f64, (g.bar_search.bottom() + BAR_FOOT * g.s).ceil());
        assert!(g.sheet_h < rows1().sheet_h);
        // both: the rows and the wheel; rows: no wheel
        let both = Layout::build(&input_at(Geo::new(&Metrics::reference().with_power(PowerUi::Both)), Mode::Search, 3, 3, 3, 0.0));
        assert!(both.wheel.is_some() && both.rect_of(Target::Power(7)).is_some());
        assert!(Layout::build(&input_at(rows1(), Mode::Search, 3, 3, 3, 0.0)).wheel.is_none());
        // a label picks its own slot
        let p = l.wheel.expect("the default has a wheel");
        let y = p.pt(0.0, wheel::TEXT_Y[0]).1;
        assert!(matches!(wheel::pick(&p, wheel::Level::Power, p.labels[0].x + 4.0 * g.s, y), wheel::Pick::Open { slot: Some(0), .. }));
    }

    #[test]
    fn the_empty_bar_beside_the_emblems_aims_by_the_angle_from_the_hub() {
        // Outside the ring, the arms and the text boxes the open wheel picks by the angle from the hub (as on the ring):
        // the far bar inside the emblems reads as the middle row's side, so a click there chooses that reply (the
        // reply is lit while the pointer is there, so what a click does is shown)
        use wheel::{Level, Pick};
        let g = g1();
        let l = Layout::build(&input(Mode::Search, 3, 3, 3, 0.0));
        let p = l.wheel.expect("the default has a wheel");
        let [bl, br] = p.exclude;
        let mid = l.bar.y + l.bar.h / 2.0;
        let (far_left, far_right) = (bl.right() + 2.0 * g.s, br.x - 2.0 * g.s);
        let slot = |level, x| match wheel::pick(&p, level, x, mid) {
            Pick::Open { slot, .. } => slot,
            other => panic!("{level:?} at {x}: {other:?}"),
        };
        assert_eq!((slot(Level::Top, far_left), slot(Level::Top, far_right)), (Some(3), Some(0)), "Session / Power");
        assert_eq!((slot(Level::Session, far_left), slot(Level::Session, far_right)), (Some(3), Some(0)), "Log Out / Back");
        assert_eq!((slot(Level::Power, far_left), slot(Level::Power, far_right)), (Some(3), Some(0)), "Back / Hibernate");
    }

    /// Points of the wheel's hover area (`Place::rest`) on a grid, less the emblems' boxes.
    fn rest_samples(p: &wheel::Place) -> Vec<(f64, f64)> {
        let mut out = Vec::new();
        for i in 0..=40 {
            for j in 0..=8 {
                let x = p.rest.x + 0.5 + (p.rest.w - 1.0) * i as f64 / 40.0;
                let y = p.rest.y + 0.5 + (p.rest.h - 1.0) * j as f64 / 8.0;
                if !p.exclude.iter().any(|r| r.contains(x, y)) {
                    out.push((x, y));
                }
            }
        }
        out
    }

    #[test]
    fn the_gap_opens_the_wheel_the_whole_bar_and_strip_keep_it_open_never_the_emblems() {
        use wheel::{Level, Pick};
        for (pt, extra) in [(7.5, 0.0), (10.0, 0.0), (12.5, 0.0), (7.5, 300.0)] {
            let g = Geo::with_extra(&Metrics::new(pt, 6.0, 0.0, None), extra);
            for mode in Mode::ALL {
                let l = Layout::build(&input_at(g, mode, 3, 3, 3, 0.0));
                let p = l.wheel.expect("the default has a wheel");
                let at = format!("{pt} pt +{extra} {mode:?}");
                // the area: the bar's full height and the strip above it up to the top reply row, the panel's inner width
                assert!(p.rest.y <= p.labels[4].y + 1e-9 && p.rest.y <= p.labels[5].y + 1e-9, "{at}: up to the top row");
                assert!(p.rest.y < l.bar.y && p.rest.bottom() >= l.bar.bottom() - 1e-9, "{at}: {:?} vs the bar {:?}", p.rest, l.bar);
                let [el, er] = emblem_centres(&g, l.bar);
                assert!(p.rest.contains(el.0, el.1) && p.rest.contains(er.0, er.1), "{at}: the emblems lie in it (and are cut out)");
                assert_eq!(p.exclude, emblem_boxes(&g, l.bar), "{at}: the same boxes as the emblems' targets");
                assert_eq!(Some(p.exclude[0]), l.rect_of(Target::SortNext));
                assert_eq!(Some(p.exclude[1]), l.rect_of(Target::SortMenu));
                // only the black gap (with the ring) OPENS the closed wheel (owner, 2026-11-22: intentional contact); the lit
                // halves and the strip above do not, but they keep an open wheel open
                let mid = l.bar.y + l.bar.h / 2.0;
                let strip = (p.rest.y + l.bar.y) / 2.0;
                assert!(p.trigger.contains(p.hub.0, mid) && p.trigger.w < l.bar.w / 4.0, "{at}: the trigger is the gap: {:?}", p.trigger);
                for (x, y, what) in [(p.hub.0, l.bar.bottom() - 1.0, "the gap under the ring"), (p.ring.x + 2.0, p.hub.1, "the ring"), (p.hub.0, mid, "the gap's middle")] {
                    assert_eq!(wheel::pick(&p, Level::Rest, x, y), Pick::Rest, "{at}: {what} opens it");
                }
                for (x, y, what) in [
                    ((el.0 + p.ring.x) / 2.0, mid, "the left lit half"),
                    ((er.0 + p.ring.right()) / 2.0, mid, "the right lit half"),
                    ((el.0 + p.ring.x) / 2.0, strip, "the strip above the left half"),
                    ((er.0 + p.ring.right()) / 2.0, strip, "the strip above the right half"),
                ] {
                    assert_eq!(wheel::pick(&p, Level::Rest, x, y), Pick::Outside, "{at}: {what} does not open it");
                    assert_ne!(wheel::pick(&p, Level::Top, x, y), Pick::Outside, "{at}: {what} keeps it open");
                }
                // every point of the area (less the emblems) keeps the open wheel open at every level; at rest only the
                // trigger and the ring open it
                for (x, y) in rest_samples(&p) {
                    let opens = p.trigger.contains(x, y) || p.ring.contains(x, y);
                    assert_eq!(wheel::pick(&p, Level::Rest, x, y) == Pick::Rest, opens, "{at}: ({x}, {y})");
                    for level in [Level::Top, Level::Session, Level::Power] {
                        assert_ne!(wheel::pick(&p, level, x, y), Pick::Outside, "{at} {level:?}: ({x}, {y})");
                    }
                }
                // the emblems' boxes are never the wheel, closed or open (their centres, and just inside their corners)
                for b in p.exclude {
                    for (x, y) in [(b.x + b.w / 2.0, b.y + b.h / 2.0), (b.x + 0.5, b.y + 0.5), (b.right() - 0.5, b.bottom() - 0.5)] {
                        for level in [Level::Rest, Level::Top, Level::Session, Level::Power] {
                            assert_eq!(wheel::pick(&p, level, x, y), Pick::Outside, "{at} {level:?}: the emblem at ({x}, {y})");
                        }
                    }
                }
                // outside the area (above the top row, below the bar, beyond the panel's inner edges): closed
                for (x, y) in [(p.hub.0, p.rest.y - 2.0), (p.hub.0, p.rest.bottom() + 2.0), (p.rest.x - 2.0, mid), (p.rest.right() + 2.0, mid)] {
                    if p.arms.iter().chain(p.labels.iter()).any(|r| r.contains(x, y)) {
                        continue;
                    }
                    assert_eq!(wheel::pick(&p, Level::Rest, x, y), Pick::Outside, "{at}: ({x}, {y})");
                }
                // nothing else the pointer can hover or click lies under it (over the wheel nothing else is hovered), and
                // no resize grip
                for it in l.items.iter().filter(|it| !matches!(it.target, Target::SortNext | Target::SortMenu)) {
                    assert!(!it.rect.intersects(&p.rest) || !it.clip.intersects(&p.rest), "{at}: {:?} {:?} under {:?}", it.target, it.rect, p.rest);
                }
                for (x, y) in rest_samples(&p) {
                    assert_eq!(l.resize_grip(x, y), Grip::default(), "{at}: a grip at ({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn the_wheel_fits_the_bars_gap_at_any_scale_and_width() {
        for (pt, extra) in [(7.5, 0.0), (10.0, 0.0), (12.5, 0.0), (7.5, 300.0)] {
            let g = Geo::with_extra(&Metrics::new(pt, 6.0, 0.0, None), extra);
            for mode in Mode::ALL {
                let l = Layout::build(&input_at(g, mode, 3, 3, 3, 0.0));
                let p = l.wheel.expect("the default has a wheel");
                assert!((p.u - g.k * WHEEL_W).abs() < 1e-9, "the wheel follows the scale");
                // the ring between the lit halves' inner edges at the bottom (local -30.4 / 22.6) and inside the bar
                let at = |x: f64| g.xw.at(g.bx(643.45) + g.k * x);
                assert!(p.ring.x >= at(WHEEL_GAP_BOTTOM.0) && p.ring.right() <= at(WHEEL_GAP_BOTTOM.1), "{pt} pt +{extra}: {:?}", p.ring);
                assert!(p.ring.y >= l.bar.y && p.ring.bottom() < l.bar.bottom());
                assert!(p.rest_cy > p.ring.bottom() && p.rest_cy < l.bar.bottom(), "the label under the ring, in the bar");
                // the text boxes stay inside the panel, so inside the sheet
                for b in p.labels {
                    assert!(b.x >= 0.0 && b.right() <= g.sheet_w as f64 && b.w > 0.0, "{b:?}");
                }
                assert!(p.text_px >= g.m.text_floor.1, "never below the system's small font");
            }
        }
    }

    #[test]
    fn a_polygon_contains_its_inside_only() {
        let tri = [(0.0, 0.0), (10.0, 0.0), (0.0, 10.0)];
        assert!(polygon_contains(&tri, 2.0, 2.0));
        assert!(!polygon_contains(&tri, 8.0, 8.0), "beyond the hypotenuse");
        assert!(!polygon_contains(&tri, -1.0, 2.0) && !polygon_contains(&tri, 2.0, 11.0));
        assert!(!polygon_contains(&[], 0.0, 0.0));
    }

    #[test]
    fn the_resize_grips_are_the_edges_and_the_corners() {
        for (extra, extra_h) in [(0.0, 0.0), (200.0, 120.0)] {
            let g = Geo::with_extras(&m_rows(), extra, extra_h);
            let l = Layout::build(&input_at(g, Mode::Search, 3, 3, 3, 0.0));
            let [left, right] = l.rails();
            let (top, bottom) = (g.tab_row.y, l.art_bottom);
            assert_eq!(bottom, g.power_rect(7).bottom(), "Search: under the power rows");
            let cx = g.sheet_w as f64 / 2.0;
            let only = |left, right, top, bottom| Grip { left, right, top, bottom };
            assert_eq!(l.resize_grip(cx, top - 4.0), only(false, false, true, false), "just above the tab row");
            assert_eq!(l.resize_grip(cx, bottom + 4.0), only(false, false, false, true), "just under the power rows");
            assert_eq!(l.resize_grip(left.x - 4.0, left.cy()), only(true, false, false, false), "the left edge");
            assert_eq!(l.resize_grip(right.right() + 4.0, left.cy()), only(false, true, false, false), "the right edge");
            assert_eq!(l.resize_grip(left.x - 4.0, top - 4.0), only(true, false, true, false), "top-left corner");
            assert_eq!(l.resize_grip(right.right() + 4.0, top - 4.0), only(false, true, true, false), "top-right corner");
            assert_eq!(l.resize_grip(left.x - 4.0, bottom + 4.0), only(true, false, false, true), "bottom-left corner");
            assert_eq!(l.resize_grip(right.right() + 4.0, bottom + 4.0), only(false, true, false, true), "bottom-right corner");
            assert!(!l.resize_grip(cx, top - 9.0 * g.s).any(), "beyond the grip, above");
            assert!(!l.resize_grip(cx, bottom + 9.0 * g.s).any(), "beyond the grip, below");
            assert!(!l.resize_grip(cx, g.tab_row.cy()).any(), "the tab row is not a grip");
            assert!(!l.resize_grip(cx, g.power_rect(0).cy()).any(), "nor are the power rows");
            assert_eq!(l.hit(cx, top - 4.0), None, "a grip covers no button");
            // Apps has no power rows: its bottom grip lies under the bar
            let apps = Layout::build(&input_at(g, Mode::Apps, 3, 3, 3, 0.0));
            assert_eq!(apps.art_bottom, g.bar_other.bottom());
            assert!(apps.resize_grip(cx, apps.art_bottom + 4.0).bottom);
        }
        let none = Grip::default();
        assert_eq!(none.cursor(), None);
        assert_eq!(Grip { left: true, ..none }.cursor(), Some("ew-resize"));
        assert_eq!(Grip { right: true, ..none }.cursor(), Some("ew-resize"));
        assert_eq!(Grip { top: true, ..none }.cursor(), Some("ns-resize"));
        assert_eq!(Grip { bottom: true, ..none }.cursor(), Some("ns-resize"));
        assert_eq!(Grip { left: true, top: true, ..none }.cursor(), Some("nwse-resize"));
        assert_eq!(Grip { right: true, bottom: true, ..none }.cursor(), Some("nwse-resize"));
        assert_eq!(Grip { right: true, top: true, ..none }.cursor(), Some("nesw-resize"));
        assert_eq!(Grip { left: true, bottom: true, ..none }.cursor(), Some("nesw-resize"));
    }

    #[test]
    fn modes_choose_their_grid() {
        let apps = Layout::build(&input(Mode::Apps, 40, 13, 30, 0.0));
        assert!(apps.items.iter().any(|it| it.target == Target::App(12)));
        assert!(!apps.items.iter().any(|it| matches!(it.target, Target::Pin(_) | Target::Power(_))));
        assert_eq!(apps.bar, g1().bar_other);
        let files = Layout::build(&input(Mode::Files, 40, 13, 30, 0.0));
        assert!(files.items.iter().any(|it| it.target == Target::Card(5)));
        assert_eq!(files.view, Some(g1().main_view));
    }

    #[test]
    fn the_default_level_is_todays_size_and_the_others_follow_the_ratios() {
        for (font, icon) in [(40.0 / 3.0, 48.0), (10.0, 36.0)] {
            let base = TileSize::new(font, icon);
            assert_eq!(TileSize::at_level(font, icon, SIZE_DEFAULT), base, "the default level changes nothing");
            assert_eq!(base.cell_w, base.cell, "square at the default level, as Kickoff");
            let mut last = 0.0;
            for level in 0..SIZE_LEVELS {
                let t = TileSize::at_level(font, icon, level);
                let l = level as usize;
                assert!((t.icon - (icon * ICON_RATIO[l]).round()).abs() < 1e-9 || level == SIZE_DEFAULT, "icon of level {level}");
                assert!((t.cell_w - (base.cell * CELL_RATIO[l]).round()).abs() < 1e-9 || level == SIZE_DEFAULT, "cell width of level {level}");
                assert_eq!(t.cell, kickoff_cell(t.line_h, t.descent, t.spacing, t.icon), "the height fits the icon and two lines");
                assert_eq!(t.font_px, font, "the label font stays");
                assert!(t.cell_w > last, "each level is bigger");
                last = t.cell_w;
            }
            assert_eq!(TileSize::at_level(font, icon, 20), TileSize::at_level(font, icon, 8), "beyond the last level: the last");
        }
        // at s = 1 the pins' default level is Kickoff's 104 px cell with the 48 px icon (the owner's choice)
        let pins = TileSize::at_level(40.0 / 3.0, ICON_TILE, SIZE_DEFAULT);
        assert_eq!((pins.cell, pins.icon), (104.0, 48.0));
        assert_eq!((TileSize::at_level(40.0 / 3.0, ICON_TILE, 0).icon, TileSize::at_level(40.0 / 3.0, ICON_TILE, 8).icon), (33.0, 89.0), "the ends are the old ends");
    }

    #[test]
    fn the_nine_levels_are_geometric_steps_between_the_old_ends() {
        assert_eq!((SIZE_LEVELS, SIZE_DEFAULT), (9, 3));
        assert_eq!((CELL_RATIO.len(), ICON_RATIO.len()), (9, 9));
        for (table, lo, hi) in [(CELL_RATIO, 96.0 / 126.0, 196.0 / 126.0), (ICON_RATIO, 36.0 / 52.0, 96.0 / 52.0)] {
            assert_eq!(table[SIZE_DEFAULT as usize], 1.0, "today's size, exactly");
            assert_eq!((table[0], table[8]), (lo, hi), "the ends are today's smallest and largest");
            let steps: Vec<f64> = table.windows(2).map(|w| w[1] / w[0]).collect();
            assert!(steps.iter().all(|s| *s > 1.0), "monotonic");
            // geometric: equal steps below the default (3 of them) and equal steps above it (5)
            assert!(steps[..3].iter().all(|s| (s - steps[0]).abs() < 1e-9), "{steps:?}");
            assert!(steps[3..].iter().all(|s| (s - steps[3]).abs() < 1e-9), "{steps:?}");
            assert!((steps[0].powi(3) * lo - 1.0).abs() < 1e-9 && (steps[3].powi(5) - hi).abs() < 1e-9);
        }
        for w in CELL_RATIO.windows(2) {
            let step = w[1] / w[0] - 1.0;
            assert!((0.09..0.10).contains(&step), "cell steps are 9-10 %: {step}");
        }
    }

    #[test]
    fn the_old_levels_map_to_the_nearest_new_ones() {
        assert_eq!([0, 1, 2, 3].map(|l| migrate_level(l).unwrap()), [0, 3, 5, 8]);
        assert_eq!(migrate_level(4), None, "not a level of the old scale");
        assert_eq!(migrate_level(200), None);
    }

    #[test]
    fn each_tab_lays_out_its_own_level_and_the_columns_follow() {
        let m = Metrics::reference();
        let base = Geo::new(&m);
        for level in 0..SIZE_LEVELS {
            let g = Geo::new(&m.with_sizes(Sizes { pins: SIZE_DEFAULT, apps: level, files: SIZE_DEFAULT }));
            assert_eq!(g.app_grid.cols, ((g.inner_w / g.app_tile.cell_w).floor() as usize).max(1), "columns = floor(width / cell)");
            assert_eq!(g.app_grid.cell_w, g.app_tile.cell_w);
            assert_eq!(g.tile_grid.cols, base.tile_grid.cols, "the pins keep their level");
            assert_eq!(g.file_grid.cols, base.file_grid.cols, "the files keep theirs");
        }
        let cols: Vec<usize> = (0..SIZE_LEVELS).map(|l| Geo::new(&m.with_sizes(Sizes { apps: l, ..Sizes::default() })).app_grid.cols).collect();
        assert!(cols.windows(2).all(|w| w[0] >= w[1]) && cols[0] > cols[8], "a bigger level never has more columns: {cols:?}");
        let file_cols: Vec<usize> = (0..SIZE_LEVELS).map(|l| Geo::new(&m.with_sizes(Sizes { files: l, ..Sizes::default() })).file_grid.cols).collect();
        assert!(file_cols.windows(2).all(|w| w[0] >= w[1]) && file_cols[0] > file_cols[8], "{file_cols:?}");
        let small = Geo::new(&m.with_sizes(Sizes { apps: 0, ..Sizes::default() }));
        let big = Geo::new(&m.with_sizes(Sizes { apps: 8, ..Sizes::default() }));
        assert!(small.app_grid.cols > base.app_grid.cols && big.app_grid.cols < base.app_grid.cols, "{} {} {}", small.app_grid.cols, base.app_grid.cols, big.app_grid.cols);
        // Files: the narrowest card, the least height and the icon scale; the default level is today's
        assert_eq!(base.file_icon, base.icon_list());
        let f0 = Geo::new(&m.with_sizes(Sizes { files: 0, ..Sizes::default() }));
        let f3 = Geo::new(&m.with_sizes(Sizes { files: 8, ..Sizes::default() }));
        assert!(f0.file_grid.cols > base.file_grid.cols && f3.file_grid.cols < base.file_grid.cols);
        assert!(f0.file_icon < base.file_icon && f3.file_icon > base.file_icon);
        assert!(f3.file_grid.cell_h >= f3.file_icon + 4.0 * f3.small_spacing, "the big icon fits the card");
        assert!(f0.file_grid.cell_h >= f0.line_h + 2.0 * f0.small_line_h + 4.0 * f0.small_spacing, "the three lines still fit a small card");
        let pins0 = Geo::new(&m.with_sizes(Sizes { pins: 0, ..Sizes::default() }));
        assert!(pins0.tile_grid.cols > base.tile_grid.cols);
        // the sheet itself does not change size with the levels
        assert_eq!((big.sheet_w, big.sheet_h), (base.sheet_w, base.sheet_h));
    }

    #[test]
    fn size_steps_stay_within_the_levels() {
        let s = Sizes::default();
        assert_eq!(s, Sizes { pins: 3, apps: 3, files: 3 });
        let bigger = s.apply(Mode::Apps, SizeCmd::Bigger);
        assert_eq!(bigger, Sizes { apps: 4, ..s }, "only the tab's own list");
        let top = (0..10).fold(s, |s, _| s.apply(Mode::Apps, SizeCmd::Bigger));
        assert_eq!(top.apps, 8, "the pill's + dims at level 8");
        assert_eq!(top.apply(Mode::Apps, SizeCmd::Bigger), top, "no level above the last");
        assert!(!top.can(Mode::Apps, SizeCmd::Bigger) && top.can(Mode::Apps, SizeCmd::Smaller));
        let bottom = (0..10).fold(s, |s, _| s.apply(Mode::Files, SizeCmd::Smaller));
        assert_eq!(bottom.files, 0, "the pill's − dims at level 0");
        assert_eq!(bottom.apply(Mode::Files, SizeCmd::Smaller), bottom, "none below the first");
        assert!(!bottom.can(Mode::Files, SizeCmd::Smaller));
        assert_eq!(top.apply(Mode::Apps, SizeCmd::Reset), s, "Ctrl+0: the default level 3");
        assert_eq!(bottom.apply(Mode::Files, SizeCmd::Reset).files, 3);
        assert!(!s.can(Mode::Search, SizeCmd::Reset), "already the default");
        assert_eq!(s.apply(Mode::Search, SizeCmd::Smaller).get(Mode::Search), 2);
        assert_eq!([Sizes::key(Mode::Search), Sizes::key(Mode::Apps), Sizes::key(Mode::Files)], ["size_pins", "size_apps", "size_files"]);
    }

    #[test]
    fn a_size_change_keeps_the_row_and_clamps_the_scroll() {
        let m = Metrics::reference();
        let g1 = Geo::new(&m);
        let at = |g: Geo, scroll: f64| Layout::build(&input_at(g, Mode::Apps, 0, 200, 0, scroll));
        let before = at(g1, 450.0);
        let first = before.first_visible();
        let row = (before.scroll / before.grid.cell_h).floor() as usize;
        assert_eq!(first, row * before.grid.cols, "the first tile of the top row");
        let g3 = Geo::new(&m.with_sizes(Sizes { apps: 8, ..Sizes::default() }));
        let after = at(g3, 0.0);
        let top = after.top_of(first);
        assert_eq!(top, after.grid.rect(first, 0.0, 0.0).y.min(after.max_scroll), "that tile's row at the top");
        assert!(top <= after.max_scroll && top >= 0.0);
        // near the end the scroll is limited to the new list's end
        let few = Layout::build(&input_at(g3, Mode::Apps, 0, 12, 0, 0.0));
        assert_eq!(few.top_of(11), few.max_scroll.min(few.grid.rect(11, 0.0, 0.0).y));
        assert_eq!(Layout::build(&input_at(g1, Mode::Apps, 0, 3, 0, 0.0)).top_of(2), 0.0, "a list that fits never scrolls");
    }

    #[test]
    fn the_size_pill_sits_left_of_the_toggle_and_its_halves_are_hit() {
        for g in [g1(), Geo::with_extras(&Metrics::new(7.5, 6.0, 0.0, None).with_icon_scale(0.75), 0.0, 0.0)] {
            let [minus, plus] = g.size_pill;
            assert!(minus.right() < plus.x && plus.right() < g.ams_toggle[0].x, "in order, apart, left of the toggle");
            assert!(minus.x > g.plate.x + PLATE_CHAMFER * g.k, "inside the plate");
            for r in [minus, plus] {
                assert!((r.h - g.ams_toggle[0].h).abs() < 1e-9 && (r.y - g.ams_toggle[0].y).abs() < 1e-9, "as tall as the toggle (touch)");
            }
            assert_eq!(g.plate_text_right(), minus.x, "the typed text ends before the pill");
            for mode in Mode::ALL {
                let l = Layout::build(&input_at(g, mode, 3, 4, 5, 0.0));
                assert_eq!(l.hit(minus.cx(), minus.cy()), Some(Target::Size(SizeCmd::Smaller)));
                assert_eq!(l.hit(plus.cx(), plus.cy()), Some(Target::Size(SizeCmd::Bigger)));
                assert_eq!(l.hit(minus.x + 1.0, minus.bottom() - 1.0), None, "the − half's cut corner");
                assert_eq!(l.hit(plus.right() - 1.0, plus.bottom() - 1.0), None, "the + half's cut corner");
            }
        }
    }

    #[test]
    fn the_search_mode_toggle_sits_inside_the_plates_right_chamfer() {
        use crate::search::AmsMode;
        for g in [g1(), Geo::with_extras(&Metrics::new(10.0, 8.0, 0.0, None).with_icon_scale(0.75), 300.0, 0.0)] {
            let t = g.ams_toggle;
            assert!((t[2].right() - (g.plate.right() - PLATE_CHAMFER * g.k)).abs() < 1e-9, "the right end where the plate's flat top ends");
            assert!(t[0].x > g.plate.x + PLATE_CHAMFER * g.k);
            for r in t {
                assert!(r.y >= g.plate.y && r.bottom() <= g.plate.bottom(), "inside the plate's height");
                assert!((r.h - g.close.h).abs() < 1e-9, "as tall as the tabs and the return button (touch)");
            }
            assert!(t[0].right() < t[1].x && t[1].right() < t[2].x, "in order, apart");
            let search = Layout::build(&input_at(g, Mode::Search, 3, 0, 0, 0.0));
            for m in AmsMode::ALL {
                let r = t[m.index()];
                assert_eq!(search.hit(r.cx(), r.cy()), Some(Target::SearchMode(m)));
            }
            // the cut corners are not the buttons
            assert_eq!(search.hit(t[0].x + 1.0, t[0].bottom() - 1.0), None, "the first button's cut bottom-left corner");
            assert_eq!(search.hit(t[2].right() - 1.0, t[2].bottom() - 1.0), None, "the last button's cut bottom-right corner");
            assert_eq!(ends_of(Target::SearchMode(AmsMode::Fuzzy)), Ends::Straight);
            for mode in [Mode::Apps, Mode::Files] {
                let l = Layout::build(&input_at(g, mode, 3, 4, 5, 0.0));
                for m in AmsMode::ALL {
                    let r = t[m.index()];
                    assert_eq!(l.hit(r.cx(), r.cy()), Some(Target::SearchMode(m)), "in every tab since 2026-11-22");
                }
            }
        }
    }
}
