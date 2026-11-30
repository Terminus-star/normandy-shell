//! Art helpers shared by the HUD's media widget and the notification cards (docs/plan-notifications.md section 5,
//! step S1b). Moved out of the HUD unchanged (src/lib.rs, src/style_me1.rs), so both draw the same pixels:
//!   * `fill_from_right` / `fill_from_left`: fill part of a rectangle with the current source;
//!   * `draw_top_line`: the thin line across the top of the 300 x 130 media art plus the eight stepped lines under its
//!     top-right corner (the media widget's system volume; a card's timeout);
//!   * `background_path`: which file a panel background comes from (the private ME1 render override).
//!
//! `draw_text` and the other text helpers already live in `crate::draw`.

use gtk::cairo::Context;
use gtk::glib;
use std::path::{Path, PathBuf};

/// Fills the right-hand `fraction` of the rectangle with the current source.
pub fn fill_from_right(cr: &Context, x: f64, y: f64, w: f64, h: f64, fraction: f64) {
    let filled = w * fraction.clamp(0.0, 1.0);
    cr.rectangle(x + w - filled, y, filled, h);
    let _ = cr.fill();
}

/// Fills the left-hand `fraction` of the rectangle with the current source (the mirror of `fill_from_right`).
pub fn fill_from_left(cr: &Context, x: f64, y: f64, w: f64, h: f64, fraction: f64) {
    let filled = w * fraction.clamp(0.0, 1.0);
    cr.rectangle(x, y, filled, h);
    let _ = cr.fill();
}

/// Which end of the top line stays put while the level falls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// The media widget's volume, and a notification's timeout (decision M5, flipped by the owner 2026-11-22): the
    /// line keeps its right end and empties toward the right, so the stepped lines at the top right empty last.
    Right,
    /// The line keeps its left end and empties toward the left (KDE's direction; no longer used by the cards).
    Left,
}

/// At what level (in percent) each of the eight stepped lines is full. Step i spans x 255 + 2i .. 300, which is the
/// last (45 - 2i) / 301 of the long line, so these are where the long line's end crosses each step's start.
pub const TOP_LINE_STEP_MAX: [f64; 8] = [15.0, 14.3333, 13.6667, 13.0, 12.3333, 11.6667, 11.0, 10.3333];

/// The media art's top line in panel coordinates (x 0 = the art's left edge), in the current source colour: a 2 px
/// line across the whole width (x -1 .. 300, y 4) filled to `level` (0..1), and the eight short stepped lines under
/// the top-right corner (x 255 + 2i, y 6 + i, width 45 - 2i, 1 px).
///
/// `Anchor::Right` is the HUD's volume line exactly as before: everything fills from the right and the steps fill in
/// turn over the last stretch of the level. `Anchor::Left` mirrors it: the line fills from the left, and the steps
/// (still at the top right, where the line's end passes them) are full above 1 - max and empty in turn as the level
/// drops through the first stretch, each shrinking toward its left end with the line.
pub fn draw_top_line(cr: &Context, level: f64, anchor: Anchor) {
    draw_top_line_width(cr, level, anchor, 300.0);
}

/// `draw_top_line` for art `width` logical px wide (the notification card stretches from 300): the long line keeps its
/// 1 px overhang on the left and ends at the right edge, and the eight stepped lines stay a fixed 45 px wide under the
/// top-right corner (the X pocket is below them). `width` 300 is the HUD's media art exactly as before.
pub fn draw_top_line_width(cr: &Context, level: f64, anchor: Anchor, width: f64) {
    let level = level.clamp(0.0, 1.0);
    let width = width.max(46.0);
    match anchor {
        Anchor::Right => {
            fill_from_right(cr, -1.0, 4.0, width + 1.0, 2.0, level);
            for (i, max) in TOP_LINE_STEP_MAX.iter().enumerate() {
                let step = (level * 100.0).min(*max) / max;
                fill_from_right(cr, width - 45.0 + 2.0 * i as f64, 6.0 + i as f64, 45.0 - 2.0 * i as f64, 1.0, step);
            }
        }
        Anchor::Left => {
            fill_from_left(cr, -1.0, 4.0, width + 1.0, 2.0, level);
            for (i, max) in TOP_LINE_STEP_MAX.iter().enumerate() {
                let step = 1.0 - ((1.0 - level) * 100.0).min(*max) / max;
                fill_from_left(cr, width - 45.0 + 2.0 * i as f64, 6.0 + i as f64, 45.0 - 2.0 * i as f64, 1.0, step);
            }
        }
    }
}

/// Where the panel background `name` (e.g. "media-background.png") is loaded from: for style me1 a private
/// higher-resolution render of the game's art in `$XDG_DATA_HOME/normandy-shell/me1-art/<name>` wins when present (it
/// is never shipped in the repo); otherwise, and always for classic, `asset_dir/<name>`.
pub fn background_path(asset_dir: &Path, name: &str, me1: bool) -> PathBuf {
    let private = glib::user_data_dir().join("normandy-shell/me1-art").join(name);
    if me1 && private.is_file() {
        private
    } else {
        asset_dir.join(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::cairo::{Format, ImageSurface};

    /// Alpha of each pixel of row `y` after drawing the top line at `level` in opaque white (305 px wide, x shifted
    /// by 2 so the line's x -1 is pixel 1).
    fn row_alpha(level: f64, anchor: Anchor, y: i32) -> Vec<u8> {
        let mut surface = ImageSurface::create(Format::ARgb32, 305, 16).unwrap();
        {
            let cr = Context::new(&surface).unwrap();
            cr.translate(2.0, 0.0);
            cr.set_source_rgb(1.0, 1.0, 1.0);
            draw_top_line(&cr, level, anchor);
        }
        surface.flush();
        let stride = surface.stride() as usize;
        let data = surface.data().unwrap();
        (0..305).map(|x| data[y as usize * stride + x * 4 + 3]).collect()
    }

    #[test]
    fn left_anchor_is_the_mirror_of_the_line_and_keeps_the_steps_at_the_top_right() {
        // at 60 % the long line covers its left 60 % (x -1 .. 179.6 -> pixels 1 .. 181) and nothing to the right
        let line = row_alpha(0.6, Anchor::Left, 4);
        assert_eq!(line[1], 255);
        assert_eq!(line[180], 255);
        assert_eq!(line[183], 0);
        // the line has passed x 255: every step is empty
        assert!(row_alpha(0.6, Anchor::Left, 6).iter().all(|&a| a == 0));
        // full: every step is full
        let full = row_alpha(1.0, Anchor::Left, 13);
        assert_eq!(full[2 + 255 + 14], 255);
        assert_eq!(full[2 + 299], 255);
    }

    #[test]
    fn steps_empty_where_the_line_end_passes_them() {
        // at 93 % the end of the long line is at x -1 + 301 * 0.93 = 278.9: step 0 (x 255 .. 300) is cut there too
        let step0 = row_alpha(0.93, Anchor::Left, 6);
        assert_eq!(step0[2 + 270], 255);
        assert_eq!(step0[2 + 282], 0);
    }

    #[test]
    fn the_huds_draw_top_line_is_exactly_the_300px_wide_line() {
        // The HUD still calls `draw_top_line`; it must be pixel-identical to the new width-parametrised function at
        // the media art's own 300 px, so nothing in the HUD changes.
        for level in [0.0, 0.25, 0.6, 0.93, 1.0] {
            for anchor in [Anchor::Left, Anchor::Right] {
                let mut old = ImageSurface::create(Format::ARgb32, 305, 16).unwrap();
                let mut new = ImageSurface::create(Format::ARgb32, 305, 16).unwrap();
                for (surface, width) in [(&mut old, None), (&mut new, Some(300.0))] {
                    let cr = Context::new(surface).unwrap();
                    cr.translate(2.0, 0.0);
                    cr.set_source_rgb(1.0, 1.0, 1.0);
                    match width {
                        Some(w) => draw_top_line_width(&cr, level, anchor, w),
                        None => draw_top_line(&cr, level, anchor),
                    }
                }
                old.flush();
                new.flush();
                assert_eq!(old.data().unwrap().to_vec(), new.data().unwrap().to_vec(), "level {level}, {anchor:?}");
            }
        }
    }

    #[test]
    fn a_wider_top_line_keeps_the_steps_under_the_right_corner() {
        // the same line at 400 px: the long line runs to x 399; step 0 starts at 400 - 45 = 355
        let mut surface = ImageSurface::create(Format::ARgb32, 405, 16).unwrap();
        {
            let cr = Context::new(&surface).unwrap();
            cr.translate(2.0, 0.0);
            cr.set_source_rgb(1.0, 1.0, 1.0);
            draw_top_line_width(&cr, 1.0, Anchor::Right, 400.0);
        }
        surface.flush();
        let stride = surface.stride() as usize;
        let data = surface.data().unwrap();
        let alpha = |x: usize, y: usize| data[y * stride + x * 4 + 3];
        assert_eq!(alpha(2 + 399, 4), 255, "the line reaches the new right edge");
        assert_eq!(alpha(2 + 354, 6), 0, "step 0 still starts under the last 45 px");
        assert_eq!(alpha(2 + 355, 6), 255);
        assert_eq!(alpha(2 + 399, 13), 255, "the X pocket's stepped lines stay at the right");
    }

    #[test]
    fn right_anchor_fills_from_the_right() {
        let line = row_alpha(0.25, Anchor::Right, 4);
        assert_eq!(line[2 + 299], 255);
        assert_eq!(line[2 + 100], 0);
    }

    #[test]
    fn classic_backgrounds_come_from_the_asset_dir() {
        let dir = Path::new("/nonexistent-assets");
        assert_eq!(background_path(dir, "media-background.png", false), dir.join("media-background.png"));
    }
}
