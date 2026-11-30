//! The Mass Effect 1 loot-screen art the launcher draws with, shared so the desktop layer paints the same cards
//! (moved out of `launcher/src/view.rs` unchanged, only made `pub`; plan docs/plan-desktop-layer.md D4). The shapes are
//! the movie's (ffdec SVG `d` strings in each shape's local space) and the gradients its gradient records (SWF matrix +
//! stops); nothing here is an image of the game.
//!
//! Card states: idle = the normal card, hover = the orange card, pressed or selected = the blue "selected" card with its
//! #93c4e3 hairline (`Look`, `card_art`, `paint_card`). Text colours for each state: `card_text`, `tile_text`.

use gtk::cairo::{Context, Extend, FillRule, Gradient, LineCap, LineJoin, LinearGradient, Matrix, RadialGradient};

use crate::draw::{self, Rgb};

/// Card text: #3199c6 normal, #ff9142 hover (cx r*0+255 g*0+145 b*0+66), #99ffff selected (cx r*0+153 g*0+255 b*0+255).
pub const TEXT_NORMAL: Rgb = hex(0x3199c6);
pub const TEXT_SELECTED: Rgb = hex(0x99ffff);
/// Contrast bumps (the 4.5:1 rule for text; measured on the rendered previews with scratch/panel-me1/contrast.py): the
/// game's colour lightened toward white only as far as needed. Hover text: the game's #ff9142 is 3.3:1 on the orange
/// card. Idle card text: the game's #3199c6 is 3.0:1 on the idle card body (the tiles' idle text is 5.7:1 on the plate, no bump).
pub const TEXT_HOVER: Rgb = hex(0xffbb8a);
pub const TEXT_CARD_IDLE: Rgb = hex(0x73bad8);

pub const fn hex(v: u32) -> Rgb {
    Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

// --- SWF gradients ---------------------------------------------------------------------------------------------------
/// A SWF gradient lives in a square of -16384..16384 twips (= -819.2..819.2 px) that its matrix maps into the shape's
/// local space; a linear one runs along x through the middle, a radial one is the circle of that radius.
pub const SWF_R: f64 = 819.2;
/// The first stop of every radial gradient of the screen (ratio 149/255): everything inside it is flat inner colour.
pub const INNER: f64 = 0.5843137254901961;

#[derive(Clone, Copy)]
pub struct Stop {
    pub at: f64,
    pub rgb: u32,
    pub alpha: f64,
}

pub const fn stop(at: f64, rgb: u32, alpha: f64) -> Stop {
    Stop { at, rgb, alpha }
}

#[derive(Clone, Copy)]
pub enum Ramp {
    Linear,
    Radial,
    /// A SWF focal radial gradient: the circle of radius `SWF_R`, its focus shifted along x by this fraction of the radius.
    Focal(f64),
}

/// One gradient fill of the movie: kind, the SWF matrix [a b c d tx ty] and the stops.
#[derive(Clone, Copy)]
pub struct Paint {
    pub ramp: Ramp,
    pub m: [f64; 6],
    pub stops: &'static [Stop],
}

/// The cairo pattern matrix (user space -> pattern space) of a SWF gradient: the inverse of "gradient square ->
/// shape space (the SWF matrix) -> sheet (`to_sheet`)".
pub fn pattern_matrix(to_sheet: Matrix, m: [f64; 6]) -> Matrix {
    let full = Matrix::multiply(&Matrix::new(m[0], m[1], m[2], m[3], m[4], m[5]), &to_sheet);
    full.try_invert().unwrap_or_else(|_| Matrix::identity())
}

/// Sets `p` as the source of `cr`, with the shape space of the path mapped onto the sheet by `to_sheet`.
pub fn set_paint(cr: &Context, p: &Paint, to_sheet: Matrix) {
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
pub fn svg_path(cr: &Context, d: &str, map: &dyn Fn(f64, f64) -> (f64, f64)) {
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
pub fn trace(cr: &Context, d: &str, map: &dyn Fn(f64, f64) -> (f64, f64)) {
    cr.new_path();
    svg_path(cr, d, map);
}

/// Fills the shape `d` with the gradient `p`.
pub fn fill_shape(cr: &Context, d: &str, map: &dyn Fn(f64, f64) -> (f64, f64), to_sheet: Matrix, p: &Paint) {
    trace(cr, d, map);
    set_paint(cr, p, to_sheet);
    cr.set_fill_rule(FillRule::EvenOdd);
    let _ = cr.fill();
}

pub fn stroke_shape(cr: &Context, d: &str, map: &dyn Fn(f64, f64) -> (f64, f64), rgb: u32, alpha: f64, width: f64) {
    trace(cr, d, map);
    draw::set_source(cr, hex(rgb), alpha);
    cr.set_line_width(width);
    cr.set_line_cap(LineCap::Round);
    cr.set_line_join(LineJoin::Round);
    let _ = cr.stroke();
}

/// A plain scale + shift from a shape's local space to the sheet.
#[derive(Clone, Copy)]
pub struct Aff {
    pub sx: f64,
    pub sy: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Aff {
    pub fn pt(&self, x: f64, y: f64) -> (f64, f64) {
        (self.tx + self.sx * x, self.ty + self.sy * y)
    }

    pub fn matrix(&self) -> Matrix {
        Matrix::new(self.sx, 0.0, 0.0, self.sy, self.tx, self.ty)
    }
}

/// A one-axis map from a shape's local space to the sheet for shapes whose size changes (cards, buttons): the pieces
/// near the two ends (local `c <= lo` and `c >= hi`: chamfers, notches, end caps) keep their local size x `u`, the
/// middle stretches to fill the rest of the sheet extent `s0..s1`.
#[derive(Clone, Copy)]
pub struct Warp {
    pub c0: f64,
    pub c1: f64,
    pub lo: f64,
    pub hi: f64,
    pub s0: f64,
    pub s1: f64,
    pub u: f64,
}

impl Warp {
    pub fn at(&self, c: f64) -> f64 {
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
    pub fn scale(&self) -> f64 {
        (self.s1 - self.s0) / (self.c1 - self.c0)
    }
}

pub fn warp_aff(wx: &Warp, wy: &Warp) -> Aff {
    Aff { sx: wx.scale(), sy: wy.scale(), tx: wx.s0 - wx.c0 * wx.scale(), ty: wy.s0 - wy.c0 * wy.scale() }
}

// --- the cards: PC_Loot sprite 42 (normal = shape 40, selected = shape 41, hover = shape 38) ---------------------------------
/// What differs between the card shapes: the local extent, where the body ends and the tab begins, the two shapes with
/// their gradients, and an optional outline.
pub struct CardArt {
    pub x0: f64,
    pub x1: f64,
    pub y0: f64,
    pub y1: f64,
    pub body_end: f64,
    pub body: &'static str,
    pub tab: &'static str,
    pub body_p: Paint,
    pub tab_p: Paint,
    /// (path, #rrggbb, alpha, hairline)
    pub outline: Option<(&'static str, u32, f64, bool)>,
}

pub const CARD_NORMAL_BODY: [Stop; 2] = [stop(INNER, 0x174868, 0.5019608), stop(1.0, 0x226e8f, 0.57254905)];
pub const CARD_NORMAL_TAB: [Stop; 2] = [stop(INNER, 0x246997, 0.5019608), stop(1.0, 0x84c6e1, 0.57254905)];
pub const CARD_SEL_BODY: [Stop; 2] = [stop(INNER, 0x2c82ba, 0.5019608), stop(1.0, 0x53afd7, 0.57254905)];
pub const CARD_HOVER_BODY: [Stop; 2] = [stop(INNER, 0x753002, 0.5019608), stop(1.0, 0xdc671b, 0.57254905)];
pub const CARD_HOVER_TAB: [Stop; 2] = [stop(INNER, 0xff9142, 0.3529412), stop(1.0, 0xfe944e, 0.7137255)];

/// Normal (idle) card.
pub const CARD_NORMAL: CardArt = CardArt {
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
pub const CARD_SELECTED: CardArt = CardArt {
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
pub const CARD_HOVER: CardArt = CardArt {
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


/// Which of the three card looks a tile or card has.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Look {
    Idle,
    Hover,
    Selected,
}

impl Look {
    /// The look of a tile in a state: pressed beats hovered beats the keyboard's selection (drawn like a pressed card,
    /// unless hovered).
    pub fn of(pressed: bool, hovered: bool, selected: bool) -> Look {
        if pressed {
            Look::Selected
        } else if hovered {
            Look::Hover
        } else if selected {
            Look::Selected
        } else {
            Look::Idle
        }
    }
}

/// The size unit of a card's chamfers and tab: the game's (K) scaled with the card's height, and kept small enough
/// that the tab never takes more than 30 % of a narrow card. `w` x `h` is the card's rectangle.
pub fn card_u(w: f64, h: f64) -> f64 {
    (h / 105.65).min(0.3 * w / 43.0)
}

/// One of the game's cards drawn into the rectangle `x, y, w, h`: the body (left, chamfered at the lower left) and the
/// tab (right, with the notched inner edge), their radial gradients laid over the whole card, then the outline if the
/// state has one.
pub fn paint_card(cr: &Context, x: f64, y: f64, w: f64, h: f64, art: &CardArt, u: f64) {
    let wx = Warp { c0: art.x0, c1: art.x1, lo: art.x0 + 16.1, hi: art.body_end, s0: x, s1: x + w, u };
    let wy = Warp { c0: art.y0, c1: art.y1, lo: -41.35, hi: 38.0, s0: y, s1: y + h, u };
    let map = move |px: f64, py: f64| (wx.at(px), wy.at(py));
    let m = warp_aff(&wx, &wy).matrix();
    fill_shape(cr, art.body, &map, m, &art.body_p);
    fill_shape(cr, art.tab, &map, m, &art.tab_p);
    if let Some((d, rgb, alpha, hairline)) = art.outline {
        stroke_shape(cr, d, &map, rgb, alpha, if hairline { 1.0 } else { u.max(1.0) });
    }
}

pub fn card_art(look: Look) -> &'static CardArt {
    match look {
        Look::Idle => &CARD_NORMAL,
        Look::Hover => &CARD_HOVER,
        Look::Selected => &CARD_SELECTED,
    }
}

pub fn card_text(look: Look) -> Rgb {
    match look {
        Look::Idle => TEXT_CARD_IDLE,
        Look::Hover => TEXT_HOVER,
        Look::Selected => TEXT_SELECTED,
    }
}

/// The tiles' name colour: the card's, except idle, where the text sits on the dark plate and needs no bump.
pub fn tile_text(look: Look) -> Rgb {
    if look == Look::Idle { TEXT_NORMAL } else { card_text(look) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_priority() {
        assert_eq!(Look::of(true, true, false), Look::Selected);
        assert_eq!(Look::of(false, true, true), Look::Hover);
        assert_eq!(Look::of(false, false, true), Look::Selected);
        assert_eq!(Look::of(false, false, false), Look::Idle);
    }

    #[test]
    fn idle_tile_text_is_the_plate_colour() {
        assert_eq!(tile_text(Look::Idle).0, TEXT_NORMAL.0);
        assert_eq!(tile_text(Look::Hover).0, TEXT_HOVER.0);
        assert_eq!(tile_text(Look::Selected).2, TEXT_SELECTED.2);
    }

    #[test]
    fn card_u_is_capped_on_narrow_cards() {
        assert!((card_u(1000.0, 105.65) - 1.0).abs() < 1e-9);
        assert!(card_u(43.0, 105.65) < 0.31);
    }
}
