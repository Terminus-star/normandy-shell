//! The opening decodes the visible icons while the scroll slides up (`idle = trim`).
//!
//! `idle = trim` drops every decoded icon once the launcher is hidden (lib.rs `Running::trim`). The next opening must not
//! pay for decoding them all at once on its first frames: for its first ~250 ms (progress 0 .. `anim::UNFOLD_START`) the
//! scroll is rolled up and the tiles are not visible anyway. So the opening draws the sheet WITHOUT the missing tile icons
//! (`view::Icons::set_defer`) and decodes the visible ones a few per frame (`step`, with a time budget per frame), then
//! renders the sheet texture once more with them. When the unfold would start before they are all done, the rest are
//! decoded at that moment (`plan`), so a tile is never revealed without its icon. With KDE's animations off there is no
//! rolled-up scroll: the first frame waits for the visible icons.
//!
//! This module is the pure part (no GTK object is needed for it): which icons are visible, and the batching.

use crate::layout::{Layout, Target};
use crate::view::{self, Icons, Ui};

/// What one frame may spend decoding icons (ms). A frame is 5.5 ms at 180 Hz, so the slide still moves every frame or two.
pub const BUDGET_MS: f64 = 4.0;

/// One icon the drawing will ask the cache for: the icon, its cache key and the device px it is cut at.
#[derive(Clone, Debug)]
pub struct IconWant {
    pub icon: Option<gtk::gio::Icon>,
    pub key: String,
    pub px: i32,
}

impl PartialEq for IconWant {
    fn eq(&self, other: &Self) -> bool {
        (&self.key, self.px) == (&other.key, other.px)
    }
}

/// The icons of the tiles, cards and result cards `layout` shows (its items are only the visible ones: the pins and the
/// first screen of the tab's list at scroll 0 after a show), at the tab's size level and device `scale`, in drawing order,
/// each (key, px) once. The px are the drawing's (`view::icon_device_px` of the same logical sizes as `draw_tile`,
/// `draw_card` and `draw_hit`). The power buttons' and the wheel's named icons are not in it (never deferred).
pub fn visible_wants(ui: &Ui, layout: &Layout, scale: f64) -> Vec<IconWant> {
    let g = &layout.geo;
    let mut wants: Vec<IconWant> = Vec::new();
    for item in &layout.items {
        let (icon, key, logical) = match item.target {
            // while a pin is dragged the sheet is drawn without the pins (the drag overlay has its own tiles)
            Target::Pin(_) if ui.dragging_pins => continue,
            Target::Pin(i) => match ui.data.pins.get(i) {
                Some(e) => (&e.icon, &e.icon_key, g.pin_tile.icon),
                None => continue,
            },
            Target::App(i) => match ui.app_at(i) {
                Some(e) => (&e.icon, &e.icon_key, g.app_tile.icon),
                None => continue,
            },
            Target::Card(i) => match ui.file_at(i) {
                Some(c) => (&c.icon, &c.icon_key, g.file_icon),
                None => continue,
            },
            Target::Hit(i) => match ui.search.hits.get(i) {
                Some(h) => (&h.icon, &h.icon_key, g.icon_list()),
                None => continue,
            },
            _ => continue,
        };
        let want = IconWant { icon: icon.clone(), key: key.clone(), px: view::icon_device_px(logical, scale) };
        if !wants.contains(&want) {
            wants.push(want);
        }
    }
    wants
}

/// `visible_wants` less the ones `icons` has looked up already: what is still to decode.
pub fn pending(ui: &Ui, layout: &Layout, icons: &Icons, scale: f64) -> Vec<IconWant> {
    visible_wants(ui, layout, scale).into_iter().filter(|w| !icons.has(&w.key, w.px)).collect()
}

/// What a frame of the opening does with the icons still to decode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Plan {
    /// Decode some, within `BUDGET_MS`.
    Batch,
    /// Decode all of them now: the unfold starts (progress >= `UNFOLD_START`), or nothing animates (KDE's animations off:
    /// the first frame waits for them).
    Flush,
}

pub fn plan(progress: f64, moving: bool) -> Plan {
    if !moving || progress >= crate::anim::UNFOLD_START {
        Plan::Flush
    } else {
        Plan::Batch
    }
}

/// Decodes `pending` in order: at least one, then more until `clock` (ms since the batch began) reaches `budget_ms` (no
/// decode is started after that, so a batch overruns the budget by one decode at most). Returns how many it decoded.
pub fn step(pending: &[IconWant], budget_ms: f64, clock: &mut dyn FnMut() -> f64, decode: &mut dyn FnMut(&IconWant)) -> usize {
    let mut done = 0;
    for want in pending {
        if done > 0 && clock() >= budget_ms {
            break;
        }
        decode(want);
        done += 1;
    }
    done
}

/// What the log says about one opening's decoding: when it began, the frames it took, the icons, the longest frame, and
/// the slowest single decode (one that alone overruns the budget cannot be split: gdk-pixbuf's sandboxed glycin loader
/// starting again after it went idle is the likely one, see docs/roadmap.md).
#[derive(Clone, Copy, Debug)]
pub struct Stats {
    pub started: std::time::Instant,
    pub ticks: usize,
    pub decoded: usize,
    pub longest_ms: f64,
    pub slowest_ms: f64,
}

impl Stats {
    pub fn new() -> Self {
        Stats { started: std::time::Instant::now(), ticks: 0, decoded: 0, longest_ms: 0.0, slowest_ms: 0.0 }
    }

    pub fn add(&mut self, decoded: usize, ms: f64) {
        self.ticks += 1;
        self.decoded += decoded;
        self.longest_ms = self.longest_ms.max(ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Entry, FileCard, Launch};
    use crate::layout::{self, Geo, Mode, Sizes};

    fn entry(n: usize) -> Entry {
        Entry { text: Default::default(), name: format!("app {n}"), icon: None, icon_key: format!("icon-{n}"), launch: Launch::Uri(format!("file:///{n}")) }
    }

    fn card(n: usize) -> FileCard {
        FileCard { uri: format!("file:///f{n}"), name: format!("f{n}"), category: "Text".into(), source: "Documents · now".into(), icon: None, icon_key: format!("mime-{n}") }
    }

    /// A Ui with 40 pins, 200 apps and 60 recent files (pin 0 and app 0 share an icon), at size level `level` everywhere.
    fn ui_at(level: u8) -> Ui {
        let mut ui = Ui::new();
        ui.data.pins = (0..40).map(entry).collect();
        ui.data.apps = (0..200).map(entry).collect();
        ui.data.files = (0..60).map(card).collect();
        ui.geo = Geo::new(&layout::Metrics::reference().with_sizes(Sizes { pins: level, apps: level, files: level }));
        ui.refresh_order();
        ui
    }

    fn items_of(layout: &Layout, f: fn(&Target) -> bool) -> usize {
        layout.items.iter().filter(|it| f(&it.target)).count()
    }

    #[test]
    fn the_visible_set_is_the_tabs_first_screen_at_its_size_level() {
        for level in 0..layout::SIZE_LEVELS {
            for mode in Mode::ALL {
                let mut ui = ui_at(level);
                ui.mode = mode;
                let layout = ui.layout();
                let g = &layout.geo;
                for scale in [1.0, 2.0] {
                    let wants = visible_wants(&ui, &layout, scale);
                    let (shown, logical) = match mode {
                        Mode::Search => (items_of(&layout, |t| matches!(t, Target::Pin(_))), g.pin_tile.icon),
                        Mode::Apps => (items_of(&layout, |t| matches!(t, Target::App(_))), g.app_tile.icon),
                        Mode::Files => (items_of(&layout, |t| matches!(t, Target::Card(_))), g.file_icon),
                    };
                    assert!(shown > 0, "{mode:?} level {level}: something is shown");
                    assert_eq!(wants.len(), shown, "{mode:?} level {level}: one icon per visible tile (all keys differ here)");
                    assert!(wants.len() < 200, "{mode:?} level {level}: the first screen, not the whole list");
                    let px = view::icon_device_px(logical, scale);
                    assert!(wants.iter().all(|w| w.px == px), "{mode:?} level {level} x{scale}: the drawing's px {px}");
                    // the first visible tile is the list's first: scroll 0
                    let first = match mode {
                        Mode::Search => ui.data.pins[0].icon_key.clone(),
                        Mode::Apps => ui.app_at(0).unwrap().icon_key.clone(),
                        Mode::Files => ui.file_at(0).unwrap().icon_key.clone(),
                    };
                    assert_eq!(wants[0].key, first, "{mode:?}: the first tile first");
                }
            }
        }
        // a bigger size level shows bigger icons (and fewer of them)
        let (small, big) = (ui_at(0), ui_at(layout::SIZE_LEVELS - 1));
        let (ws, wb) = (visible_wants(&small, &small.layout(), 2.0), visible_wants(&big, &big.layout(), 2.0));
        assert!(wb[0].px > ws[0].px, "the size level changes the px: {} vs {}", ws[0].px, wb[0].px);
    }

    #[test]
    fn a_shared_icon_is_wanted_once_and_dragged_pins_are_left_out() {
        let mut ui = ui_at(layout::SIZE_DEFAULT);
        ui.data.pins[1].icon_key = ui.data.pins[0].icon_key.clone();
        let layout = ui.layout();
        let n = items_of(&layout, |t| matches!(t, Target::Pin(_)));
        assert_eq!(visible_wants(&ui, &layout, 2.0).len(), n - 1);
        ui.dragging_pins = true;
        assert!(visible_wants(&ui, &ui.layout(), 2.0).is_empty(), "the sheet is drawn without the pins while one is dragged");
    }

    #[test]
    fn a_batch_keeps_to_its_budget_and_the_batches_finish() {
        let wants: Vec<IconWant> = (0..25).map(|n| IconWant { icon: None, key: format!("k{n}"), px: 96 }).collect();
        // each decode takes 1.5 ms on a fake clock
        let mut decoded: Vec<String> = Vec::new();
        let mut ticks = 0;
        while decoded.len() < wants.len() {
            let left: Vec<IconWant> = wants.iter().filter(|w| !decoded.contains(&w.key)).cloned().collect();
            let elapsed = std::cell::Cell::new(0.0);
            let n = step(&left, BUDGET_MS, &mut || elapsed.get(), &mut |w| {
                elapsed.set(elapsed.get() + 1.5);
                decoded.push(w.key.clone());
            });
            ticks += 1;
            assert!(n >= 1, "every frame makes progress");
            // no decode starts at or after the budget: at most one decode past it
            assert!(elapsed.get() < BUDGET_MS + 1.5, "frame {ticks}: {} ms", elapsed.get());
            assert!(ticks < 100);
        }
        assert_eq!(ticks, 9, "3 per frame (1.5 + 1.5 + 1.5 crosses 4 ms): 25 icons in 9 frames");
        assert_eq!(decoded, wants.iter().map(|w| w.key.clone()).collect::<Vec<_>>(), "in drawing order, each once");
        // a decode slower than the budget still gets one per frame
        let mut slow = 0;
        let clock = std::cell::Cell::new(0.0);
        assert_eq!(step(&wants, BUDGET_MS, &mut || clock.get(), &mut |_| { clock.set(clock.get() + 20.0); slow += 1; }), 1);
        assert_eq!(step(&[], BUDGET_MS, &mut || 0.0, &mut |_| unreachable!()), 0, "nothing to do");
    }

    #[test]
    fn the_unfold_start_and_no_animation_flush() {
        assert_eq!(plan(0.0, true), Plan::Batch);
        assert_eq!(plan(crate::anim::UNFOLD_START - 0.01, true), Plan::Batch, "still rolled up");
        assert_eq!(plan(crate::anim::UNFOLD_START, true), Plan::Flush, "the unfold starts: the rest at once");
        assert_eq!(plan(0.9, true), Plan::Flush);
        // KDE's animations off (factor 0): nothing moves, the first frame waits for the icons
        assert_eq!(plan(0.0, false), Plan::Flush);
        assert_eq!(plan(1.0, false), Plan::Flush);
        // a flush decodes everything in one go, whatever the clock says
        let wants: Vec<IconWant> = (0..30).map(|n| IconWant { icon: None, key: format!("k{n}"), px: 96 }).collect();
        let mut n = 0;
        let done = step(&wants, f64::INFINITY, &mut || 1e9, &mut |_| n += 1);
        assert_eq!((done, n), (30, 30));
    }
}
