//! The desktop's input rules as a pure state machine (plan D7): selection, single / double click, drag-move, the rubber
//! band, the keyboard and the inline-rename trigger. It knows nothing of GTK: the surface turns gestures into
//! `on_press` / `on_motion` / `on_release` / `on_key` calls and executes the `Command`s that come back. Items are
//! indices into the current list; `Geo` says where they are.

use std::collections::BTreeSet;

use crate::view::FRect;

/// Where the items are on this surface (index = item index; the three slices have the same length).
pub struct Geo<'a> {
    /// The cell rectangle of each item.
    pub cells: &'a [FRect],
    /// The icon + label hit area of each item (clicks outside it but inside the cell are empty space for Plasma's
    /// positioner too; we use the whole cell).
    pub labels: &'a [FRect],
    /// The grid cell (column, row) of each item, for the keyboard and range selection.
    pub grid: &'a [(i32, i32)],
}

impl Geo<'_> {
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// The item under (x, y): the topmost (the last drawn) wins when two share a cell.
    pub fn hit(&self, x: f64, y: f64) -> Option<usize> {
        self.cells.iter().rposition(|c| c.contains(x, y))
    }

    /// Item indices in reading order: by row, then column (the order the keyboard and Shift-ranges walk).
    pub fn reading_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.len()).collect();
        order.sort_by_key(|&i| (self.grid[i].1, self.grid[i].0, i));
        order
    }
}

/// The rules that come from settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cfg {
    /// `kdeglobals [KDE] SingleClick`.
    pub single_click: bool,
    pub double_click_ms: u64,
    /// `locked`: no drag-moving.
    pub locked: bool,
    /// `renameInline`: a click on an already selected item's label starts rename (double-click mode only).
    pub rename_inline: bool,
    /// `empty_space = ours`: empty-space clicks reach us (rubber band, empty menu).
    pub empty_ours: bool,
    /// The pointer must travel this far (px) before a press becomes a drag.
    pub drag_threshold: f64,
}

impl Default for Cfg {
    fn default() -> Self {
        Self { single_click: false, double_click_ms: 400, locked: false, rename_inline: true, empty_ours: false, drag_threshold: 8.0 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Primary,
    Middle,
    Secondary,
}

/// The keys the desktop handles (the surface maps GDK keyvals to these).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Return,
    F2,
    F5,
    Delete,
    Escape,
    Char(char),
}

/// What the surface must do.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Repaint (hover, selection or the band changed).
    Redraw,
    Open(Vec<usize>),
    /// Right-click on items (the selection) or, with `items` empty, on empty space.
    Menu { items: Vec<usize>, at: (f64, f64) },
    /// A drag ended: `item` was dragged by `delta` px from where the press began; `items` (the selection) all move by it.
    Move { item: usize, items: Vec<usize>, delta: (f64, f64) },
    Rename(usize),
    Trash(Vec<usize>),
    Delete(Vec<usize>),
    Copy(Vec<usize>),
    Cut(Vec<usize>),
    Paste,
    Undo,
    Properties(Vec<usize>),
    Refresh,
}

#[derive(Clone, Debug)]
struct Press {
    item: Option<usize>,
    button: Button,
    at: (f64, f64),
    /// Was the item selected (and the only one) before this press? (rename trigger)
    was_sole_selection: bool,
    on_label: bool,
    mods: Mods,
    dragging: bool,
    /// Selection before a rubber band started (kept with Ctrl).
    base: BTreeSet<usize>,
}

/// The state between events.
#[derive(Clone, Debug, Default)]
pub struct State {
    pub selection: BTreeSet<usize>,
    pub anchor: Option<usize>,
    pub hover: Option<usize>,
    press: Option<Press>,
    /// The pointer while dragging (for the drag image / region).
    pub drag_at: Option<(f64, f64)>,
    /// The rubber band rectangle, while one is drawn.
    pub band: Option<FRect>,
    last_click: Option<(usize, u64)>,
}

impl State {
    pub fn is_dragging(&self) -> bool {
        self.press.as_ref().is_some_and(|p| p.dragging)
    }

    /// How far the pointer is from where the press began, while dragging (the surface draws the selection shifted by it).
    pub fn drag_delta(&self) -> Option<(f64, f64)> {
        let (p, at) = (self.press.as_ref()?, self.drag_at?);
        p.dragging.then_some((at.0 - p.at.0, at.1 - p.at.1))
    }

    /// The item a primary press is holding down (drawn pressed until it is a drag or released).
    pub fn pressed_item(&self) -> Option<usize> {
        self.press.as_ref().filter(|p| p.button == Button::Primary && !p.dragging).and_then(|p| p.item)
    }

    pub fn selected(&self) -> Vec<usize> {
        self.selection.iter().copied().collect()
    }

    /// The list changed: keep the selection of the names that are still there. `old` and `new` are the file names.
    pub fn remap(&mut self, old: &[String], new: &[String]) {
        let kept: BTreeSet<usize> = self.selection.iter().filter_map(|&i| old.get(i).and_then(|n| new.iter().position(|m| m == n))).collect();
        self.selection = kept;
        self.anchor = self.anchor.and_then(|a| old.get(a)).and_then(|n| new.iter().position(|m| m == n));
        self.hover = None;
        self.press = None;
        self.drag_at = None;
        self.band = None;
        self.last_click = None;
    }

    /// The pointer left the surface (not while a button is held: the press keeps its grab).
    pub fn on_leave(&mut self) -> Vec<Command> {
        if self.press.is_none() && self.hover.take().is_some() { vec![Command::Redraw] } else { Vec::new() }
    }

    /// Hover and the pending press go away with the keyboard focus; the selection stays (as in Plasma).
    pub fn on_focus_out(&mut self) -> Vec<Command> {
        let changed = self.hover.take().is_some() || self.press.take().is_some() || self.band.take().is_some();
        self.drag_at = None;
        if changed { vec![Command::Redraw] } else { Vec::new() }
    }

    pub fn on_press(&mut self, cfg: &Cfg, geo: &Geo, button: Button, x: f64, y: f64, mods: Mods) -> Vec<Command> {
        let item = geo.hit(x, y);
        let on_label = item.is_some_and(|i| geo.labels[i].contains(x, y));
        let was_sole_selection = item.is_some_and(|i| self.selection.len() == 1 && self.selection.contains(&i));
        let base = self.selection.clone();
        self.press = Some(Press { item, button, at: (x, y), was_sole_selection, on_label, mods, dragging: false, base });
        match (button, item) {
            (Button::Primary, Some(i)) => {
                if mods.ctrl {
                    if !self.selection.remove(&i) {
                        self.selection.insert(i);
                    }
                    self.anchor = Some(i);
                } else if mods.shift {
                    self.select_range(geo, i);
                } else if !self.selection.contains(&i) {
                    self.selection = [i].into();
                    self.anchor = Some(i);
                }
                vec![Command::Redraw]
            }
            (Button::Primary, None) => {
                // only reaches us with `empty_space = ours`; in `plasma` mode the input region excludes empty space
                if cfg.empty_ours && !mods.ctrl && !mods.shift {
                    self.selection.clear();
                    self.anchor = None;
                }
                vec![Command::Redraw]
            }
            (Button::Secondary, Some(i)) => {
                if !self.selection.contains(&i) {
                    self.selection = [i].into();
                    self.anchor = Some(i);
                }
                vec![Command::Redraw, Command::Menu { items: self.selected(), at: (x, y) }]
            }
            (Button::Secondary, None) if cfg.empty_ours => {
                self.selection.clear();
                self.anchor = None;
                vec![Command::Redraw, Command::Menu { items: Vec::new(), at: (x, y) }]
            }
            _ => Vec::new(),
        }
    }

    pub fn on_motion(&mut self, cfg: &Cfg, geo: &Geo, x: f64, y: f64) -> Vec<Command> {
        let mut out = Vec::new();
        if let Some(press) = self.press.as_mut().filter(|p| p.button == Button::Primary) {
            let (dx, dy) = (x - press.at.0, y - press.at.1);
            let far = dx.hypot(dy) >= cfg.drag_threshold;
            if press.item.is_some() && far && !cfg.locked {
                press.dragging = true;
            }
            if press.dragging {
                self.drag_at = Some((x, y));
                return vec![Command::Redraw];
            }
            if press.item.is_none() && cfg.empty_ours && far {
                let band = FRect::new(press.at.0.min(x), press.at.1.min(y), dx.abs(), dy.abs());
                let mut sel = if press.mods.ctrl { press.base.clone() } else { BTreeSet::new() };
                sel.extend((0..geo.len()).filter(|&i| geo.cells[i].intersects(&band)));
                self.selection = sel;
                self.band = Some(band);
                return vec![Command::Redraw];
            }
            return out;
        }
        let hover = geo.hit(x, y);
        if hover != self.hover {
            self.hover = hover;
            out.push(Command::Redraw);
        }
        out
    }

    /// `t_ms` is any monotonic clock in ms (for double-click timing).
    pub fn on_release(&mut self, cfg: &Cfg, _geo: &Geo, x: f64, y: f64, t_ms: u64) -> Vec<Command> {
        let Some(press) = self.press.take() else { return Vec::new() };
        self.drag_at = None;
        let mut out = vec![Command::Redraw];
        if self.band.take().is_some() {
            return out;
        }
        if press.button != Button::Primary {
            return out;
        }
        let Some(item) = press.item else { return out };
        if press.dragging {
            out.push(Command::Move { item, items: self.selected(), delta: (x - press.at.0, y - press.at.1) });
            return out;
        }
        if press.mods.ctrl || press.mods.shift {
            return out;
        }
        // a plain click that did not drag: a click on an unselected item left only it selected (on_press)
        if self.selection.len() > 1 && !press.was_sole_selection {
            // a click on an item of a multi-selection (kept for a possible drag) now narrows it, as Plasma's does
            self.selection = [item].into();
            self.anchor = Some(item);
        }
        let double = self.last_click.is_some_and(|(i, t)| i == item && t_ms.saturating_sub(t) <= cfg.double_click_ms);
        if cfg.single_click {
            self.last_click = None;
            out.push(Command::Open(vec![item]));
        } else if double {
            self.last_click = None;
            out.push(Command::Open(self.selected()));
        } else if cfg.rename_inline && press.was_sole_selection && press.on_label {
            self.last_click = None;
            out.push(Command::Rename(item));
        } else {
            self.last_click = Some((item, t_ms));
        }
        out
    }

    pub fn on_key(&mut self, geo: &Geo, key: Key, mods: Mods) -> Vec<Command> {
        let sel = self.selected();
        let one = |s: &Vec<usize>| if s.len() == 1 { Some(s[0]) } else { None };
        match (key, mods.ctrl, mods.shift, mods.alt) {
            (Key::Up | Key::Down | Key::Left | Key::Right | Key::Home | Key::End, _, shift, _) => {
                let Some(to) = self.step(geo, key) else { return Vec::new() };
                if shift {
                    self.select_range(geo, to);
                } else {
                    self.selection = [to].into();
                    self.anchor = Some(to);
                }
                vec![Command::Redraw]
            }
            (Key::Return, _, _, true) => vec![Command::Properties(sel)],
            (Key::Return, ..) if !sel.is_empty() => vec![Command::Open(sel)],
            (Key::F2, ..) => one(&sel).map(Command::Rename).into_iter().collect(),
            (Key::F5, ..) => vec![Command::Refresh],
            (Key::Delete, _, true, _) if !sel.is_empty() => vec![Command::Delete(sel)],
            (Key::Delete, _, false, _) if !sel.is_empty() => vec![Command::Trash(sel)],
            (Key::Escape, ..) => {
                let had = !self.selection.is_empty() || self.press.is_some() || self.band.is_some();
                self.selection.clear();
                self.anchor = None;
                self.press = None;
                self.band = None;
                self.drag_at = None;
                if had { vec![Command::Redraw] } else { Vec::new() }
            }
            (Key::Char(c), true, _, _) => match c.to_ascii_lowercase() {
                'a' => {
                    self.selection = (0..geo.len()).collect();
                    vec![Command::Redraw]
                }
                'c' if !sel.is_empty() => vec![Command::Copy(sel)],
                'x' if !sel.is_empty() => vec![Command::Cut(sel)],
                'v' => vec![Command::Paste],
                'z' => vec![Command::Undo],
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// Selects every item between the anchor and `to` in reading order (the anchor stays).
    fn select_range(&mut self, geo: &Geo, to: usize) {
        let order = geo.reading_order();
        let anchor = self.anchor.unwrap_or(to);
        let (Some(a), Some(b)) = (order.iter().position(|&i| i == anchor), order.iter().position(|&i| i == to)) else {
            self.selection = [to].into();
            self.anchor = Some(to);
            return;
        };
        self.selection = order[a.min(b)..=a.max(b)].iter().copied().collect();
        self.anchor = Some(anchor);
    }

    /// Where an arrow key goes from the current item (the last one selected; nothing selected: the first in reading
    /// order for a forward key, the last for a backward one).
    fn step(&self, geo: &Geo, key: Key) -> Option<usize> {
        if geo.is_empty() {
            return None;
        }
        let order = geo.reading_order();
        match key {
            Key::Home => return order.first().copied(),
            Key::End => return order.last().copied(),
            _ => {}
        }
        let Some(&cur) = self.selection.iter().next_back() else {
            return if matches!(key, Key::Left | Key::Up) { order.last().copied() } else { order.first().copied() };
        };
        let (c, r) = geo.grid[cur];
        let pos = order.iter().position(|&i| i == cur)?;
        match key {
            // reading order: right = the next item, left = the previous one (wraps to the next / previous row)
            Key::Right => order.get(pos + 1).copied().or(Some(cur)),
            Key::Left => pos.checked_sub(1).and_then(|p| order.get(p).copied()).or(Some(cur)),
            // up / down: the nearest row above / below, the nearest column in it
            Key::Up | Key::Down => {
                let dir = if key == Key::Up { -1 } else { 1 };
                (0..geo.len())
                    .filter(|&i| (geo.grid[i].1 - r) * dir > 0)
                    .min_by_key(|&i| ((geo.grid[i].1 - r).abs(), (geo.grid[i].0 - c).abs(), i))
                    .or(Some(cur))
            }
            _ => None,
        }
    }
}

/// The input region's rectangles for a surface: the items' cells, or the whole surface when `ours` (the surface applies
/// them). `None` = the whole surface.
pub fn region_rects(cells: &[FRect], empty_ours: bool) -> Option<Vec<FRect>> {
    if empty_ours { None } else { Some(cells.to_vec()) }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // the tests set one field of a fresh State
mod tests {
    use super::*;

    /// A 3 x 2 grid of 100 x 100 cells at (col*100, row*100), items 0..6 in reading order.
    struct Fixture {
        cells: Vec<FRect>,
        labels: Vec<FRect>,
        grid: Vec<(i32, i32)>,
    }

    fn fixture(n: usize) -> Fixture {
        let grid: Vec<(i32, i32)> = (0..n as i32).map(|i| (i % 3, i / 3)).collect();
        let cells: Vec<FRect> = grid.iter().map(|&(c, r)| FRect::new(c as f64 * 100.0, r as f64 * 100.0, 100.0, 100.0)).collect();
        // the label is the bottom third of the cell
        let labels = cells.iter().map(|c| FRect::new(c.x, c.y + 66.0, c.w, 34.0)).collect();
        Fixture { cells, labels, grid }
    }

    impl Fixture {
        fn geo(&self) -> Geo<'_> {
            Geo { cells: &self.cells, labels: &self.labels, grid: &self.grid }
        }
    }

    const NONE: Mods = Mods { ctrl: false, shift: false, alt: false };
    const CTRL: Mods = Mods { ctrl: true, shift: false, alt: false };
    const SHIFT: Mods = Mods { ctrl: false, shift: true, alt: false };

    fn click(s: &mut State, cfg: &Cfg, f: &Fixture, x: f64, y: f64, t: u64) -> Vec<Command> {
        s.on_press(cfg, &f.geo(), Button::Primary, x, y, NONE);
        s.on_release(cfg, &f.geo(), x, y, t)
    }

    #[test]
    fn double_click_opens_and_a_slow_second_click_does_not() {
        let (f, cfg, mut s) = (fixture(6), Cfg::default(), State::default());
        assert!(!click(&mut s, &cfg, &f, 50.0, 20.0, 0).iter().any(|c| matches!(c, Command::Open(_))));
        assert_eq!(s.selected(), [0]);
        assert!(click(&mut s, &cfg, &f, 50.0, 20.0, 300).contains(&Command::Open(vec![0])));
        // too slow
        let mut s = State::default();
        click(&mut s, &cfg, &f, 50.0, 20.0, 0);
        assert!(!click(&mut s, &cfg, &f, 50.0, 20.0, 500).iter().any(|c| matches!(c, Command::Open(_))));
        // a different item in between resets it
        let mut s = State::default();
        click(&mut s, &cfg, &f, 50.0, 20.0, 0);
        click(&mut s, &cfg, &f, 150.0, 20.0, 100);
        assert!(!click(&mut s, &cfg, &f, 50.0, 20.0, 200).iter().any(|c| matches!(c, Command::Open(_))));
    }

    #[test]
    fn single_click_opens_at_once() {
        let (f, cfg, mut s) = (fixture(6), Cfg { single_click: true, ..Cfg::default() }, State::default());
        assert!(click(&mut s, &cfg, &f, 50.0, 20.0, 0).contains(&Command::Open(vec![0])));
    }

    #[test]
    fn a_drag_needs_the_threshold_and_moves_the_selection() {
        let (f, cfg, mut s) = (fixture(6), Cfg::default(), State::default());
        s.on_press(&cfg, &f.geo(), Button::Primary, 50.0, 20.0, NONE);
        s.on_motion(&cfg, &f.geo(), 53.0, 22.0);
        assert!(!s.is_dragging(), "3 px is below the threshold");
        s.on_motion(&cfg, &f.geo(), 250.0, 150.0);
        assert!(s.is_dragging());
        let out = s.on_release(&cfg, &f.geo(), 250.0, 150.0, 10);
        assert!(out.contains(&Command::Move { item: 0, items: vec![0], delta: (200.0, 130.0) }), "{out:?}");
        assert!(!out.iter().any(|c| matches!(c, Command::Open(_))));
    }

    #[test]
    fn a_locked_desktop_never_drags() {
        let (f, cfg, mut s) = (fixture(6), Cfg { locked: true, ..Cfg::default() }, State::default());
        s.on_press(&cfg, &f.geo(), Button::Primary, 50.0, 20.0, NONE);
        s.on_motion(&cfg, &f.geo(), 250.0, 150.0);
        assert!(!s.is_dragging());
        assert!(!s.on_release(&cfg, &f.geo(), 250.0, 150.0, 10).iter().any(|c| matches!(c, Command::Move { .. })));
    }

    #[test]
    fn ctrl_toggles_and_shift_selects_a_range_in_reading_order() {
        let (f, cfg, mut s) = (fixture(6), Cfg::default(), State::default());
        click(&mut s, &cfg, &f, 50.0, 20.0, 0); // item 0
        s.on_press(&cfg, &f.geo(), Button::Primary, 250.0, 120.0, CTRL); // item 5
        s.on_release(&cfg, &f.geo(), 250.0, 120.0, 1);
        assert_eq!(s.selected(), [0, 5]);
        s.on_press(&cfg, &f.geo(), Button::Primary, 250.0, 120.0, CTRL); // toggles 5 off
        assert_eq!(s.selected(), [0]);
        // Shift from the anchor 5 to item 1 takes 1..=5 in reading order
        let mut s = State::default();
        click(&mut s, &cfg, &f, 250.0, 120.0, 0);
        s.on_press(&cfg, &f.geo(), Button::Primary, 150.0, 20.0, SHIFT);
        assert_eq!(s.selected(), [1, 2, 3, 4, 5]);
    }

    #[test]
    fn rename_starts_only_from_a_click_on_the_label_of_the_selected_item() {
        let (f, cfg, mut s) = (fixture(6), Cfg::default(), State::default());
        click(&mut s, &cfg, &f, 50.0, 80.0, 0); // select item 0 (a click on its label)
        // a second, slow click on the label: rename
        assert!(click(&mut s, &cfg, &f, 50.0, 80.0, 2000).contains(&Command::Rename(0)));
        // a click on the icon of a selected item: no rename
        let mut s = State::default();
        click(&mut s, &cfg, &f, 50.0, 20.0, 0);
        assert!(!click(&mut s, &cfg, &f, 50.0, 20.0, 2000).iter().any(|c| matches!(c, Command::Rename(_))));
        // never in single-click mode, nor with renameInline off
        for cfg in [Cfg { single_click: true, ..Cfg::default() }, Cfg { rename_inline: false, ..Cfg::default() }] {
            let mut s = State::default();
            click(&mut s, &cfg, &f, 50.0, 80.0, 0);
            assert!(!click(&mut s, &cfg, &f, 50.0, 80.0, 2000).iter().any(|c| matches!(c, Command::Rename(_))));
        }
    }

    #[test]
    fn the_rubber_band_only_exists_in_ours_mode() {
        let f = fixture(6);
        let plasma = Cfg::default();
        let mut s = State::default();
        s.on_press(&plasma, &f.geo(), Button::Primary, 310.0, 10.0, NONE);
        s.on_motion(&plasma, &f.geo(), 10.0, 150.0);
        assert!(s.band.is_none());
        let ours = Cfg { empty_ours: true, ..Cfg::default() };
        let mut s = State::default();
        s.on_press(&ours, &f.geo(), Button::Primary, 310.0, 10.0, NONE); // empty space right of the grid
        s.on_motion(&ours, &f.geo(), 150.0, 150.0);
        assert_eq!(s.selected(), [1, 2, 4, 5]);
        assert!(s.band.is_some());
        s.on_release(&ours, &f.geo(), 150.0, 150.0, 5);
        assert!(s.band.is_none());
        assert_eq!(s.selected(), [1, 2, 4, 5], "the selection stays after the band");
    }

    #[test]
    fn right_click_selects_the_item_and_asks_for_a_menu() {
        let (f, cfg, mut s) = (fixture(6), Cfg::default(), State::default());
        let out = s.on_press(&cfg, &f.geo(), Button::Secondary, 150.0, 20.0, NONE);
        assert!(out.contains(&Command::Menu { items: vec![1], at: (150.0, 20.0) }));
        // inside a multi-selection the selection is kept
        s.selection = [0, 1, 2].into();
        let out = s.on_press(&cfg, &f.geo(), Button::Secondary, 150.0, 20.0, NONE);
        assert!(out.contains(&Command::Menu { items: vec![0, 1, 2], at: (150.0, 20.0) }));
        // empty space: nothing in plasma mode, the empty menu in ours mode
        assert!(s.on_press(&cfg, &f.geo(), Button::Secondary, 350.0, 20.0, NONE).is_empty());
        let ours = Cfg { empty_ours: true, ..cfg };
        let out = s.on_press(&ours, &f.geo(), Button::Secondary, 350.0, 20.0, NONE);
        assert!(out.contains(&Command::Menu { items: vec![], at: (350.0, 20.0) }));
        assert!(s.selection.is_empty());
    }

    #[test]
    fn keys_become_commands() {
        let (f, mut s) = (fixture(6), State::default());
        s.selection = [1].into();
        let k = |s: &mut State, key, m| s.on_key(&f.geo(), key, m);
        assert_eq!(k(&mut s, Key::Return, NONE), [Command::Open(vec![1])]);
        assert_eq!(k(&mut s, Key::Return, Mods { alt: true, ..NONE }), [Command::Properties(vec![1])]);
        assert_eq!(k(&mut s, Key::F2, NONE), [Command::Rename(1)]);
        assert_eq!(k(&mut s, Key::Delete, NONE), [Command::Trash(vec![1])]);
        assert_eq!(k(&mut s, Key::Delete, SHIFT), [Command::Delete(vec![1])]);
        assert_eq!(k(&mut s, Key::Char('c'), CTRL), [Command::Copy(vec![1])]);
        assert_eq!(k(&mut s, Key::Char('x'), CTRL), [Command::Cut(vec![1])]);
        assert_eq!(k(&mut s, Key::Char('v'), CTRL), [Command::Paste]);
        assert_eq!(k(&mut s, Key::Char('z'), CTRL), [Command::Undo]);
        assert_eq!(k(&mut s, Key::F5, NONE), [Command::Refresh]);
        k(&mut s, Key::Char('a'), CTRL);
        assert_eq!(s.selected(), [0, 1, 2, 3, 4, 5]);
        assert_eq!(k(&mut s, Key::Escape, NONE), [Command::Redraw]);
        assert!(s.selection.is_empty());
        // with nothing selected these do nothing
        assert!(k(&mut s, Key::Delete, NONE).is_empty() && k(&mut s, Key::F2, NONE).is_empty() && k(&mut s, Key::Char('c'), CTRL).is_empty());
    }

    #[test]
    fn arrows_walk_the_grid() {
        let (f, mut s) = (fixture(6), State::default());
        s.selection = [1].into();
        s.on_key(&f.geo(), Key::Right, NONE);
        assert_eq!(s.selected(), [2]);
        s.on_key(&f.geo(), Key::Right, NONE); // wraps to the next row
        assert_eq!(s.selected(), [3]);
        s.on_key(&f.geo(), Key::Down, NONE);
        assert_eq!(s.selected(), [3], "no row below: stays");
        s.on_key(&f.geo(), Key::Up, NONE);
        assert_eq!(s.selected(), [0]);
        s.on_key(&f.geo(), Key::End, NONE);
        assert_eq!(s.selected(), [5]);
        s.on_key(&f.geo(), Key::Home, NONE);
        assert_eq!(s.selected(), [0]);
        // Shift+Right extends from the anchor
        s.on_key(&f.geo(), Key::Right, SHIFT);
        s.on_key(&f.geo(), Key::Right, SHIFT);
        assert_eq!(s.selected(), [0, 1, 2]);
        // nothing selected: Right starts at the first item, Left at the last
        let mut s = State::default();
        s.on_key(&f.geo(), Key::Right, NONE);
        assert_eq!(s.selected(), [0]);
        let mut s = State::default();
        s.on_key(&f.geo(), Key::Left, NONE);
        assert_eq!(s.selected(), [5]);
    }

    #[test]
    fn arrows_follow_the_grid_cells_not_the_list_order() {
        // items placed freely: item 0 at (2,0), item 1 at (0,0), item 2 at (1,1)
        let cells = vec![FRect::new(200.0, 0.0, 100.0, 100.0), FRect::new(0.0, 0.0, 100.0, 100.0), FRect::new(100.0, 100.0, 100.0, 100.0)];
        let (labels, grid) = (cells.clone(), vec![(2, 0), (0, 0), (1, 1)]);
        let geo = Geo { cells: &cells, labels: &labels, grid: &grid };
        let mut s = State::default();
        s.selection = [1].into();
        s.on_key(&geo, Key::Right, NONE);
        assert_eq!(s.selected(), [0], "reading order: (0,0) then (2,0) then (1,1)");
        s.on_key(&geo, Key::Down, NONE);
        assert_eq!(s.selected(), [2]);
    }

    #[test]
    fn focus_out_keeps_the_selection_and_drops_hover() {
        let (f, cfg, mut s) = (fixture(6), Cfg::default(), State::default());
        s.on_motion(&cfg, &f.geo(), 50.0, 20.0);
        assert_eq!(s.hover, Some(0));
        s.selection = [2].into();
        assert_eq!(s.on_focus_out(), [Command::Redraw]);
        assert_eq!((s.hover, s.selected()), (None, vec![2]));
        assert!(s.on_focus_out().is_empty());
    }

    #[test]
    fn the_selection_follows_names_when_the_list_changes() {
        let mut s = State::default();
        s.selection = [1, 2].into();
        s.anchor = Some(1);
        let old: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        let new: Vec<String> = ["c", "x", "b"].iter().map(|s| s.to_string()).collect();
        s.remap(&old, &new);
        assert_eq!(s.selected(), [0, 2]);
        assert_eq!(s.anchor, Some(2));
        let gone: Vec<String> = vec!["z".into()];
        s.remap(&new, &gone);
        assert!(s.selection.is_empty() && s.anchor.is_none());
    }

    #[test]
    fn the_input_region_is_the_cells_or_the_whole_surface() {
        let cells = [FRect::new(0.0, 0.0, 10.0, 10.0)];
        assert_eq!(region_rects(&cells, false), Some(cells.to_vec()));
        assert_eq!(region_rects(&cells, true), None);
        assert_eq!(region_rects(&[], false), Some(vec![]), "no items: an empty region, all click-through");
    }
}
