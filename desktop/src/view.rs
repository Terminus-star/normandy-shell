//! Drawing the desktop's cells with the launcher's Mass Effect 1 art (plan D6): idle = nothing behind the icon, hover =
//! the orange card, selected / pressed = the blue card with its #93c4e3 hairline (`common::me_art`, the launcher tiles'
//! rule). The icon is the thumbnail or the item's icon chain (`common::icons`, one shared cache), up to four overlay
//! emblems sit in the icon's corners, the label wraps over `textLines` lines with KDE-style break points
//! (`common::draw::wrap_name`) and a 1 px shadow. The geometry functions are pure and unit-tested; the cairo ones are
//! checked by the ignored render test (PNGs in `scratch/desktop-render/`).

use gtk::cairo::Context;
use normandy_common::draw::{self, Align, Rgb};
use normandy_common::icons::{icon_device_px, Icons};
use normandy_common::me_art::{self, card_art, card_u, tile_text, Look};

use crate::model::Item;
use crate::settings::Labels;

/// A rectangle in surface pixels (logical, fractional: cells may be spread by Plasma's extra spacing).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl FRect {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: f64, py: f64) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }

    pub fn intersects(&self, o: &FRect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }

    pub fn inset(&self, d: f64) -> FRect {
        FRect::new(self.x + d, self.y + d, (self.w - 2.0 * d).max(0.0), (self.h - 2.0 * d).max(0.0))
    }

    pub fn cx(&self) -> f64 {
        self.x + self.w / 2.0
    }
}

/// The sizes a cell is laid out with (Plasma's: padding `small_spacing` above the icon, between icon and label and below
/// the label, which is `text_lines` lines of `grid_unit` px).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CellLook {
    pub icon_px: i32,
    pub text_lines: i32,
    pub grid_unit: i32,
    pub small_spacing: i32,
    /// The label font's size in px.
    pub font_px: f64,
}

/// What the pointer and the keyboard did to a cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellState {
    pub hovered: bool,
    pub pressed: bool,
    pub selected: bool,
}

/// Where the icon is drawn inside `cell`: centred, `small_spacing` below the top (rounded to whole pixels, so it is crisp).
pub fn icon_rect(cell: FRect, look: &CellLook) -> FRect {
    let s = look.icon_px as f64;
    FRect::new((cell.cx() - s / 2.0).round(), (cell.y + look.small_spacing as f64).round(), s, s)
}

/// The label's box: under the icon, `small_spacing` apart, the cell's width less padding, `text_lines` lines high.
pub fn label_rect(cell: FRect, look: &CellLook) -> FRect {
    let icon = icon_rect(cell, look);
    let pad = 2.0 * look.small_spacing as f64;
    FRect::new(cell.x + pad / 2.0, icon.y + icon.h + look.small_spacing as f64, (cell.w - pad).max(0.0), (look.grid_unit * look.text_lines) as f64)
}

/// The corner rectangles for `count` overlays on an icon (at most four), in KIconUtils' order: bottom right, bottom left,
/// top left, top right. Each is about half the icon, in the size bands 8, 16, 22, 32 (the largest band that is at most
/// half the icon; D8 checks this against `kiconutils.cpp`, which is not read yet: R11).
pub fn overlay_rects(icon: FRect, count: usize) -> Vec<FRect> {
    let half = icon.w / 2.0;
    let size = [32.0, 22.0, 16.0, 8.0].into_iter().find(|b| *b <= half).unwrap_or(8.0);
    let (r, b) = (icon.x + icon.w - size, icon.y + icon.h - size);
    [(r, b), (icon.x, b), (icon.x, icon.y), (r, icon.y)].into_iter().take(count.min(4)).map(|(x, y)| FRect::new(x, y, size, size)).collect()
}

/// The label as lines no wider than the label box, at most `text_lines` of them (a long name ends in an ellipsis).
pub fn label_lines(name: &str, look: &CellLook, box_w: f64, width_of: &dyn Fn(&str) -> f64) -> Vec<String> {
    draw::wrap_name(name, look.text_lines.max(1) as usize, width_of, box_w)
}

const BAND_EDGE: Rgb = Rgb(0x93, 0xc4, 0xe3);
const BAND_FILL: Rgb = Rgb(0x2c, 0x82, 0xba);
const SHADOW: Rgb = Rgb(0, 0, 0);

/// Draws one cell: the card for hover / selection, the icon, the overlays and the label.
#[allow(clippy::too_many_arguments)]
pub fn draw_cell(cr: &Context, cell: FRect, look: &CellLook, item: &Item, state: CellState, icons: &Icons, font: &str, labels: Labels, scale: f64) {
    let ml = Look::of(state.pressed, state.hovered, state.selected);
    if ml != Look::Idle {
        let body = cell.inset(2.0);
        me_art::paint_card(cr, body.x, body.y, body.w, body.h, card_art(ml), card_u(body.w, body.h));
    }
    let icon = icon_rect(cell, look);
    let px = icon_device_px(look.icon_px as f64, scale);
    // the thumbnail first, then the item's own names, then `unknown` (Icons::chain)
    let mut names: Vec<String> = item.thumb.iter().cloned().collect();
    names.extend(item.icons.iter().cloned());
    let _ = cr.save();
    if item.is_hidden {
        cr.push_group();
    }
    if let Some(pixbuf) = icons.chain(&names, px) {
        // aspect kept: a thumbnail is not square (`from_file_at_size` fitted it into the box)
        let (w, h) = (pixbuf.width() as f64 / scale, pixbuf.height() as f64 / scale);
        draw::blit(cr, &pixbuf, (icon.cx() - w / 2.0).round(), (icon.y + (icon.h - h) / 2.0).round(), w, h, scale);
    }
    for (name, r) in item.overlays.iter().zip(overlay_rects(icon, item.overlays.len())) {
        if let Some(pixbuf) = icons.chain(std::slice::from_ref(name), icon_device_px(r.w, scale)) {
            draw::blit(cr, &pixbuf, r.x, r.y, r.w, r.h, scale);
        }
    }
    if item.is_hidden {
        let _ = cr.pop_group_to_source();
        let _ = cr.paint_with_alpha(0.6);
    }
    let _ = cr.restore();

    let lb = label_rect(cell, look);
    let lines = label_lines(&item.name, look, lb.w, &|s| draw::measure_text_width(cr, s, font, look.font_px));
    let color = match labels {
        Labels::Me1 => tile_text(ml),
        Labels::Plasma => Rgb(255, 255, 255),
    };
    for (n, line) in lines.iter().enumerate() {
        let cy = lb.y + (n as f64 + 0.5) * look.grid_unit as f64;
        let y = cy - 0.35 * look.font_px;
        draw::draw_text(cr, line, lb.cx() + 1.0, y + 1.0, look.font_px, Align::Center, font, SHADOW, 0.8);
        draw::draw_text(cr, line, lb.cx(), y, look.font_px, Align::Center, font, color, 1.0);
    }
}

/// The rubber band: a low-alpha fill of the selection blue and the #93c4e3 hairline.
pub fn draw_rubber_band(cr: &Context, r: FRect) {
    if r.w < 1.0 || r.h < 1.0 {
        return;
    }
    draw::set_source(cr, BAND_FILL, 0.25);
    cr.rectangle(r.x, r.y, r.w, r.h);
    let _ = cr.fill();
    draw::set_source(cr, BAND_EDGE, 1.0);
    cr.set_line_width(1.0);
    cr.rectangle(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0);
    let _ = cr.stroke();
}

/// A drop target highlight: the hover card.
pub fn draw_drop_target(cr: &Context, cell: FRect) {
    let body = cell.inset(2.0);
    me_art::paint_card(cr, body.x, body.y, body.w, body.h, card_art(Look::Hover), card_u(body.w, body.h));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(icon: i32, lines: i32) -> CellLook {
        CellLook { icon_px: icon, text_lines: lines, grid_unit: 18, small_spacing: 4, font_px: 13.0 }
    }

    #[test]
    fn the_icon_and_label_fit_inside_the_plasma_cell() {
        // 32 px / 2 lines: the cell is 32 + 2*18 + 3*4 = 80 high
        let l = look(32, 2);
        let cell = FRect::new(10.0, 20.0, 98.0, 80.0);
        let icon = icon_rect(cell, &l);
        assert_eq!((icon.x, icon.y, icon.w), (10.0 + 33.0, 24.0, 32.0));
        let lb = label_rect(cell, &l);
        assert_eq!(lb.y, 24.0 + 32.0 + 4.0);
        assert!(lb.y + lb.h <= cell.y + cell.h, "the label ends inside the cell: {lb:?}");
        assert!(lb.x >= cell.x && lb.x + lb.w <= cell.x + cell.w);
    }

    #[test]
    fn label_lines_fit_cell() {
        let l = look(32, 2);
        let w = |s: &str| s.chars().count() as f64 * 7.0;
        let box_w = 90.0;
        for name in ["short.txt", "a very long file name with many words in it.txt", "IMG_20240501_123456_holiday_photo_final_v2.jpeg", "日本語のとても長いファイル名のテスト用ファイル.txt"] {
            let lines = label_lines(name, &l, box_w, &w);
            assert!(lines.len() <= 2, "{name}: {lines:?}");
            assert!(lines.iter().all(|s| w(s) <= box_w), "{name}: {lines:?}");
        }
        // three lines of room for a long name
        assert_eq!(label_lines("one two three four five six seven eight nine ten", &look(32, 3), 70.0, &w).len(), 3);
    }

    #[test]
    fn overlay_rects() {
        let icon = FRect::new(0.0, 0.0, 64.0, 64.0);
        let r = super::overlay_rects(icon, 4);
        assert_eq!(r.len(), 4);
        assert_eq!((r[0].x, r[0].y, r[0].w), (32.0, 32.0, 32.0), "first: bottom right, half the icon");
        assert_eq!((r[1].x, r[1].y), (0.0, 32.0), "second: bottom left");
        assert_eq!((r[2].x, r[2].y), (0.0, 0.0), "third: top left");
        assert_eq!((r[3].x, r[3].y), (32.0, 0.0), "fourth: top right");
        // the size bands
        assert_eq!(super::overlay_rects(FRect::new(0.0, 0.0, 32.0, 32.0), 1)[0].w, 16.0);
        assert_eq!(super::overlay_rects(FRect::new(0.0, 0.0, 22.0, 22.0), 1)[0].w, 8.0);
        assert_eq!(super::overlay_rects(FRect::new(0.0, 0.0, 256.0, 256.0), 1)[0].w, 32.0);
        // at most four, none for none
        assert_eq!(super::overlay_rects(icon, 9).len(), 4);
        assert!(super::overlay_rects(icon, 0).is_empty());
    }

    #[test]
    fn rect_helpers() {
        let r = FRect::new(0.0, 0.0, 10.0, 10.0);
        assert!(r.contains(0.0, 0.0) && !r.contains(10.0, 5.0));
        assert!(r.intersects(&FRect::new(9.0, 9.0, 5.0, 5.0)) && !r.intersects(&FRect::new(10.0, 0.0, 5.0, 5.0)));
        assert_eq!(r.inset(2.0), FRect::new(2.0, 2.0, 6.0, 6.0));
    }

    /// Renders cells to `scratch/desktop-render/*.png`: 32 and 64 px, scales 1 and 2, all states, a 3-line overflow, overlays,
    /// a hidden item, a link, a rubber band and both label styles, over a checkerboard. Needs a display for the icon
    /// theme. Run alone (GTK must init on the main thread):
    /// `cargo test --release -p normandy-desktop --lib -- --ignored --exact view::tests::render_cells`
    #[test]
    #[ignore]
    fn render_cells() {
        use gtk::cairo::{Format, ImageSurface};
        gtk::init().expect("GTK needs a display for the icon theme");
        draw::load_bundled_font();
        let settings = normandy_common::kde_settings::load();
        let icons = normandy_common::icons::shared(&settings.icon_theme);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/desktop-render");
        std::fs::create_dir_all(&dir).unwrap();
        let item = |name: &str, icons: &[&str]| Item { name: name.into(), file_name: name.into(), icons: icons.iter().map(|s| s.to_string()).collect(), ..Item::default() };
        for (icon_px, scale, labels, tag) in [(32, 1.0, Labels::Me1, "32-x1-me1"), (64, 2.0, Labels::Me1, "64-x2-me1"), (32, 2.0, Labels::Plasma, "32-x2-plasma")] {
            let cell_w = (icon_px + 36 + 8).max(96) as f64 + 2.0;
            let look = CellLook { icon_px, text_lines: 2, grid_unit: 18, small_spacing: 4, font_px: 13.0 };
            let cell_h = (icon_px + 36 + 12) as f64;
            let cases: Vec<(Item, CellState)> = vec![
                (item("idle.txt", &["text-plain", "text-x-generic"]), CellState::default()),
                (item("hover.txt", &["text-plain"]), CellState { hovered: true, ..Default::default() }),
                (item("selected.txt", &["folder"]), CellState { selected: true, ..Default::default() }),
                (item("pressed.png", &["image-x-generic"]), CellState { pressed: true, ..Default::default() }),
                (item("a-very-long-name-that-overflows-three-lines-of-label-text-for-sure.jpeg", &["text-x-generic"]), CellState::default()),
                (Item { overlays: vec!["emblem-symbolic-link".into(), "emblem-locked".into(), "emblem-important".into(), "emblem-favorite".into()], ..item("overlays", &["folder"]) }, CellState::default()),
                (Item { is_hidden: true, ..item(".hidden", &["text-plain"]) }, CellState::default()),
                (Item { is_link: true, ..item("link", &["text-x-generic"]) }, CellState::default()),
            ];
            let (w, h) = ((cell_w * cases.len() as f64 + 20.0) as i32, (cell_h + 60.0) as i32);
            let surface = ImageSurface::create(Format::ARgb32, (w as f64 * scale) as i32, (h as f64 * scale) as i32).unwrap();
            surface.set_device_scale(scale, scale);
            let cr = Context::new(&surface).unwrap();
            cr.set_source_rgb(0.42, 0.50, 0.38);
            let _ = cr.paint();
            cr.set_source_rgb(0.55, 0.62, 0.50);
            for gy in 0..(h / 24 + 1) {
                for gx in 0..(w / 24 + 1) {
                    if (gx + gy) % 2 == 0 {
                        cr.rectangle(gx as f64 * 24.0, gy as f64 * 24.0, 24.0, 24.0);
                    }
                }
            }
            let _ = cr.fill();
            for (i, (it, st)) in cases.iter().enumerate() {
                draw_cell(&cr, FRect::new(10.0 + i as f64 * cell_w, 10.0, cell_w, cell_h), &look, it, *st, &icons, &settings.font_family, labels, scale);
            }
            draw_rubber_band(&cr, FRect::new(20.0, cell_h + 20.0, 200.0, 30.0));
            drop(cr);
            let pixbuf = gtk::gdk::pixbuf_get_from_surface(&surface, 0, 0, surface.width(), surface.height()).expect("surface to pixbuf");
            pixbuf.savev(dir.join(format!("cells-{tag}.png")), "png", &[]).unwrap();
        }
    }
}
