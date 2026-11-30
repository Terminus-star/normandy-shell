//! The grid: cells with optional snap (owner decision 2026-11-21). A position is (column, row) in CELL units, so it
//! survives a resolution change; with snap off it may be fractional (between cells). Items without a stored position
//! fill the first free cells in the `FillOrder`. With snap on, a drop goes to the nearest free cell. All pure; the
//! positions themselves live in store.rs.

use std::collections::HashSet;

use crate::model::Item;
use crate::store::{Pos, Positions};

/// The grid's size in cells (from the monitor size / cell size, at least 1x1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub cols: i32,
    pub rows: i32,
}

impl Grid {
    pub fn fit(width: i32, height: i32, cell_w: i32, cell_h: i32) -> Self {
        Self { cols: (width / cell_w.max(1)).max(1), rows: (height / cell_h.max(1)).max(1) }
    }

    /// Keeps a position inside the grid (a stored position from a bigger screen lands on the edge, not off screen).
    pub fn clamp(&self, (c, r): Pos) -> Pos {
        (c.clamp(0.0, (self.cols - 1) as f64), r.clamp(0.0, (self.rows - 1) as f64))
    }

    /// The nearest cell to `target` that is not in `taken`; ties go to the earlier cell in column-major order.
    /// `None` when every cell is taken.
    pub fn nearest_free(&self, target: Pos, taken: &HashSet<(i32, i32)>) -> Option<(i32, i32)> {
        let mut best: Option<((i32, i32), f64)> = None;
        for col in 0..self.cols {
            for row in 0..self.rows {
                if taken.contains(&(col, row)) {
                    continue;
                }
                let d = (col as f64 - target.0).powi(2) + (row as f64 - target.1).powi(2);
                if best.is_none_or(|(_, bd)| d < bd) {
                    best = Some(((col, row), d));
                }
            }
        }
        best.map(|(cell, _)| cell)
    }
}

/// Which way unplaced icons fill the empty cells. Plasma's `arrangement` key: 0 = Rows (the default: left to right, then
/// the next row down), 1 = Columns (top to bottom, then the next column). `rtl` mirrors the horizontal direction (a
/// right-to-left locale starts at the right edge). Prototype B always filled columns first and called that Plasma's
/// default, which it is not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FillOrder {
    pub arrangement: Arrangement,
    pub rtl: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrangement {
    Rows,
    Columns,
}

impl Default for FillOrder {
    fn default() -> Self {
        Self { arrangement: Arrangement::Rows, rtl: false }
    }
}

impl FillOrder {
    pub const COLUMNS: FillOrder = FillOrder { arrangement: Arrangement::Columns, rtl: false };

    /// Every cell of the grid, in the order empty ones get filled.
    pub fn cells(&self, grid: Grid) -> Vec<(i32, i32)> {
        let cols: Vec<i32> = if self.rtl { (0..grid.cols).rev().collect() } else { (0..grid.cols).collect() };
        match self.arrangement {
            Arrangement::Rows => (0..grid.rows).flat_map(|r| cols.iter().map(move |c| (*c, r))).collect(),
            Arrangement::Columns => cols.iter().flat_map(|c| (0..grid.rows).map(move |r| (*c, r))).collect(),
        }
    }
}

/// The cell a position occupies (its rounded cell).
pub fn cell_of((c, r): Pos) -> (i32, i32) {
    (c.round() as i32, r.round() as i32)
}

/// Pixels -> cell units, and snapped if asked.
pub fn to_cells(x: f64, y: f64, cell_w: f64, cell_h: f64, snap: bool) -> Pos {
    let p = (x / cell_w, y / cell_h);
    if snap { (p.0.round(), p.1.round()) } else { p }
}

/// Where every item goes, in the order of `names`. Stored items first (clamped into the grid; with snap, a collision
/// moves the later one to the nearest free cell), then the rest into the first free cells in `order`. When the grid
/// is full, the rest stack on the last cell (still visible, never lost).
pub fn layout(names: &[String], store: &Positions, grid: Grid, snap: bool, order: FillOrder) -> Vec<Pos> {
    let mut taken = HashSet::new();
    let mut out: Vec<Option<Pos>> = vec![None; names.len()];
    for (i, name) in names.iter().enumerate() {
        let Some(p) = store.get(name) else { continue };
        let p = grid.clamp(p);
        let p = if snap {
            let cell = cell_of(p);
            let cell = if taken.contains(&cell) { grid.nearest_free(p, &taken).unwrap_or(cell) } else { cell };
            (cell.0 as f64, cell.1 as f64)
        } else {
            p
        };
        taken.insert(cell_of(p));
        out[i] = Some(p);
    }
    let last = ((grid.cols - 1) as f64, (grid.rows - 1) as f64);
    let mut free = order.cells(grid).into_iter();
    for slot in out.iter_mut().filter(|s| s.is_none()) {
        let cell = free.by_ref().find(|c| !taken.contains(c));
        let p = cell.map(|(c, r)| (c as f64, r as f64)).unwrap_or(last);
        taken.insert(cell_of(p));
        *slot = Some(p);
    }
    out.into_iter().map(|p| p.unwrap_or(last)).collect()
}

/// A drop of `name` at `pos` (cell units): with snap, onto the nearest cell no OTHER item occupies.
pub fn drop_at(store: &mut Positions, name: &str, pos: Pos, others: &HashSet<(i32, i32)>, grid: Grid, snap: bool) -> Pos {
    let pos = grid.clamp(pos);
    let pos = if snap {
        let cell = grid.nearest_free(pos, others).unwrap_or(cell_of(pos));
        (cell.0 as f64, cell.1 as f64)
    } else {
        pos
    };
    store.set(name, pos);
    pos
}

/// Folder View's cell size (plan F7; `FolderView.qml` `cellWidth` / `cellHeight` / `calcExtraSpacing`, read from the
/// installed QML). All whole pixels, as QML's `Math.floor` makes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellMetrics {
    pub w: i32,
    pub h: i32,
    /// How many whole cells fit the available area.
    pub cols: i32,
    pub rows: i32,
}

impl CellMetrics {
    /// `icon_px` the icon size, `label_width` 0..=2, `text_lines` the label's lines, `grid_unit` Kirigami's gridUnit (the
    /// font's height in px), `small_spacing` Kirigami's smallSpacing (4), `avail_w` x `avail_h` the area (the surface).
    /// The width is `max(icon + 2 gridUnit + 2 smallSpacing, 16 (2 labelWidth + 4))` (16 = Kirigami's small icon size) and
    /// the height `icon + gridUnit textLines + 3 smallSpacing`; what is left of the area after the whole cells is spread
    /// evenly over the columns (rows), rounded down, so the grid fills the screen.
    pub fn plasma(icon_px: i32, label_width: i32, text_lines: i32, grid_unit: i32, small_spacing: i32, avail_w: i32, avail_h: i32) -> Self {
        let min_w = (icon_px + 2 * grid_unit + 2 * small_spacing).max(16 * (label_width * 2 + 4));
        let min_h = icon_px + grid_unit * text_lines + small_spacing * 3;
        let (w, cols) = spread(min_w, avail_w);
        let (h, rows) = spread(min_h, avail_h);
        Self { w, h, cols, rows }
    }

    pub fn grid(&self) -> Grid {
        Grid { cols: self.cols.max(1), rows: self.rows.max(1) }
    }
}

/// `calcExtraSpacing`: (cell size with the spread, whole cells that fit); no area yet = the minimum, one cell.
fn spread(min: i32, avail: i32) -> (i32, i32) {
    let min = min.max(1);
    let count = avail / min;
    if count < 1 {
        return (min, 1);
    }
    (min + (avail - count * min).max(0) / count, count)
}

/// Case-insensitive "natural" order: runs of digits compare as numbers (`file2` before `file10`), the rest by lower-case
/// characters (what `KDirSortFilterProxyModel` does with `QCollator` numeric mode; no locale tables here).
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut a, mut b) = (a.chars().flat_map(char::to_lowercase).peekable(), b.chars().flat_map(char::to_lowercase).peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let run = |it: &mut std::iter::Peekable<_>| -> String {
                    let mut s = String::new();
                    while let Some(c) = it.next_if(|c: &char| c.is_ascii_digit()) {
                        s.push(c);
                    }
                    s
                };
                let (x, y) = (run(&mut a), run(&mut b));
                let (x, y) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
                match x.len().cmp(&y.len()).then_with(|| x.cmp(y)) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
            (Some(x), Some(y)) => {
                a.next();
                b.next();
                if x != y {
                    return x.cmp(&y);
                }
            }
        }
    }
}

/// The order a sorted desktop (`sortMode >= 0`) shows its items in: indices into `items`. Modes are KDirModel's columns
/// (0 Name, 1 Size, 2 Modified, 6 Type = the extension); descending reverses within the folders / files groups, folders
/// stay first with `dirs_first` (as Plasma's proxy does).
pub fn sort_order(items: &[Item], sort_mode: i32, desc: bool, dirs_first: bool) -> Vec<usize> {
    let ext = |i: &Item| i.file_name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&x, &y| {
        let (a, b) = (&items[x], &items[y]);
        let by_mode = match sort_mode {
            1 => a.size.cmp(&b.size),
            2 => a.mtime.cmp(&b.mtime),
            6 => ext(a).cmp(&ext(b)),
            _ => std::cmp::Ordering::Equal,
        }
        .then_with(|| natural_cmp(&a.name, &b.name));
        let by_mode = if desc { by_mode.reverse() } else { by_mode };
        if dirs_first { b.is_dir.cmp(&a.is_dir).then(by_mode) } else { by_mode }
    });
    order
}

/// Positions for a sorted desktop: no stored positions, the item at rank `n` of `order` takes the `n`th cell of the fill
/// order (the rest stack on the last cell when the grid is full). `out[i]` belongs to item `i`.
pub fn layout_sorted(order: &[usize], grid: Grid, fill: FillOrder) -> Vec<Pos> {
    let cells = fill.cells(grid);
    let last = ((grid.cols - 1) as f64, (grid.rows - 1) as f64);
    let mut out = vec![last; order.len()];
    for (rank, &item) in order.iter().enumerate() {
        if let (Some(slot), Some(&(c, r))) = (out.get_mut(item), cells.get(rank)) {
            *slot = (c as f64, r as f64);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn grid_fits_the_monitor() {
        assert_eq!(Grid::fit(1920, 1080, 96, 104), Grid { cols: 20, rows: 10 });
        assert_eq!(Grid::fit(10, 10, 96, 104), Grid { cols: 1, rows: 1 });
    }

    #[test]
    fn snap_rounds_to_the_nearest_cell() {
        assert_eq!(to_cells(150.0, 50.0, 100.0, 100.0, true), (2.0, 1.0));
        assert_eq!(to_cells(149.0, 49.0, 100.0, 100.0, true), (1.0, 0.0));
        assert_eq!(to_cells(150.0, 50.0, 100.0, 100.0, false), (1.5, 0.5));
    }

    // B's fill order was columns first; these three keep B's expectations by asking for it explicitly (the default is Rows now)
    #[test]
    fn new_items_fill_columns_first() {
        let g = Grid { cols: 3, rows: 2 };
        let l = layout(&names(&["a", "b", "c", "d"]), &Positions::default(), g, true, FillOrder::COLUMNS);
        assert_eq!(l, [(0.0, 0.0), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0)]);
    }

    #[test]
    fn rows_fill_order() {
        let g = Grid { cols: 3, rows: 2 };
        let four = names(&["a", "b", "c", "d"]);
        let empty = Positions::default();
        // the default is Rows, left to right
        assert_eq!(FillOrder::default(), FillOrder { arrangement: Arrangement::Rows, rtl: false });
        assert_eq!(layout(&four, &empty, g, true, FillOrder::default()), [(0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (0.0, 1.0)]);
        // Columns: B's order
        assert_eq!(layout(&four, &empty, g, true, FillOrder::COLUMNS), [(0.0, 0.0), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0)]);
        // right to left mirrors the columns
        let rtl_rows = FillOrder { arrangement: Arrangement::Rows, rtl: true };
        assert_eq!(layout(&four, &empty, g, true, rtl_rows), [(2.0, 0.0), (1.0, 0.0), (0.0, 0.0), (2.0, 1.0)]);
        let rtl_cols = FillOrder { arrangement: Arrangement::Columns, rtl: true };
        assert_eq!(layout(&four, &empty, g, true, rtl_cols), [(2.0, 0.0), (2.0, 1.0), (1.0, 0.0), (1.0, 1.0)]);
        // a stored icon is skipped over, in either order
        let mut s = Positions::default();
        s.set("b", (1.0, 0.0));
        assert_eq!(layout(&names(&["a", "b", "c"]), &s, g, true, FillOrder::default()), [(0.0, 0.0), (1.0, 0.0), (2.0, 0.0)]);
    }

    #[test]
    fn stored_items_keep_their_cell_and_new_ones_go_around_them() {
        let g = Grid { cols: 3, rows: 2 };
        let mut s = Positions::default();
        s.set("b", (0.0, 0.0));
        let l = layout(&names(&["a", "b"]), &s, g, true, FillOrder::COLUMNS);
        assert_eq!(l, [(0.0, 1.0), (0.0, 0.0)]);
    }

    #[test]
    fn with_snap_a_collision_moves_to_the_nearest_free_cell() {
        let g = Grid { cols: 3, rows: 3 };
        let mut s = Positions::default();
        s.set("a", (1.0, 1.0));
        s.set("b", (1.2, 0.9)); // same rounded cell as a
        let l = layout(&names(&["a", "b"]), &s, g, true, FillOrder::default());
        assert_eq!(l[0], (1.0, 1.0));
        assert_eq!(l[1], (2.0, 1.0)); // (2,1) is 0.65 away from (1.2, 0.9); (1,0) is 0.85
    }

    #[test]
    fn without_snap_positions_stay_fractional() {
        let g = Grid { cols: 3, rows: 3 };
        let mut s = Positions::default();
        s.set("a", (1.4, 0.6));
        assert_eq!(layout(&names(&["a"]), &s, g, false, FillOrder::default()), [(1.4, 0.6)]);
    }

    #[test]
    fn off_grid_positions_are_clamped() {
        let g = Grid { cols: 3, rows: 2 };
        let mut s = Positions::default();
        s.set("a", (40.0, -3.0));
        assert_eq!(layout(&names(&["a"]), &s, g, true, FillOrder::default()), [(2.0, 0.0)]);
    }

    #[test]
    fn a_full_grid_stacks_the_rest_on_the_last_cell() {
        let g = Grid { cols: 1, rows: 2 };
        let l = layout(&names(&["a", "b", "c"]), &Positions::default(), g, true, FillOrder::COLUMNS);
        assert_eq!(l, [(0.0, 0.0), (0.0, 1.0), (0.0, 1.0)]);
    }

    #[test]
    fn drop_with_snap_avoids_others() {
        let g = Grid { cols: 3, rows: 3 };
        let mut s = Positions::default();
        let others: HashSet<_> = [(1, 1)].into();
        assert_eq!(drop_at(&mut s, "x", (1.1, 1.1), &others, g, true), (1.0, 2.0));
        assert_eq!(s.get("x"), Some((1.0, 2.0)));
        assert_eq!(drop_at(&mut s, "x", (0.3, 0.2), &others, g, false), (0.3, 0.2));
    }

    #[test]
    fn plasma_cells_match_the_measured_numbers() {
        // 358: 32 px, labelWidth 1, 2 lines, a 10 pt font (gridUnit 18): 32+36+8 = 76 < 96, so 96 wide; at 1280 wide that
        // is 13 columns with 32 px left over, 2 px more per column
        let m = CellMetrics::plasma(32, 1, 2, 18, 4, 1280, 800);
        assert_eq!((m.cols, m.w), (13, 98));
        // height 32 + 18*2 + 12 = 80: 10 rows exactly, nothing to spread
        assert_eq!((m.rows, m.h), (10, 80));
        // 447's defaults (64 px): 64+36+8 = 108 wide, 11 columns, 92 left over: +8 each
        let m = CellMetrics::plasma(64, 1, 2, 18, 4, 1280, 800);
        assert_eq!((m.cols, m.w), (11, 116));
        assert_eq!(m.grid(), Grid { cols: 11, rows: m.rows });
        // wide labels raise the minimum: 16 * (2*2+4) = 128
        assert_eq!(CellMetrics::plasma(32, 2, 2, 18, 4, 128, 80).w, 128);
        // no area yet: one minimum cell, never zero
        let m = CellMetrics::plasma(32, 1, 2, 18, 4, 0, 0);
        assert_eq!((m.cols, m.rows, m.w), (1, 1, 96));
    }

    #[test]
    fn natural_order_counts_digit_runs() {
        use std::cmp::Ordering::*;
        assert_eq!(natural_cmp("file2", "file10"), Less);
        assert_eq!(natural_cmp("File", "file"), Equal);
        assert_eq!(natural_cmp("a007", "a7"), Equal);
        assert_eq!(natural_cmp("a", "ab"), Less);
        assert_eq!(natural_cmp("b", "a10"), Greater);
    }

    fn item(name: &str, is_dir: bool, size: u64, mtime: u64) -> Item {
        Item { name: name.into(), file_name: name.into(), is_dir, size, mtime, ..Item::default() }
    }

    #[test]
    fn sorted_flow_puts_folders_first_and_honours_descending() {
        let items = [item("b.txt", false, 5, 1), item("Zeta", true, 0, 3), item("a.txt", false, 9, 2), item("alpha", true, 0, 4)];
        let names = |o: Vec<usize>| o.into_iter().map(|i| items[i].name.clone()).collect::<Vec<_>>();
        assert_eq!(names(sort_order(&items, 0, false, true)), ["alpha", "Zeta", "a.txt", "b.txt"]);
        assert_eq!(names(sort_order(&items, 0, true, true)), ["Zeta", "alpha", "b.txt", "a.txt"], "descending, folders still first");
        assert_eq!(names(sort_order(&items, 0, false, false)), ["a.txt", "alpha", "b.txt", "Zeta"]);
        assert_eq!(names(sort_order(&items, 1, true, false)), ["a.txt", "b.txt", "Zeta", "alpha"]);
        assert_eq!(names(sort_order(&items, 2, false, false)), ["b.txt", "a.txt", "Zeta", "alpha"]);
    }

    #[test]
    fn sorted_layout_fills_rows_and_stacks_the_overflow() {
        let g = Grid { cols: 2, rows: 2 };
        // item 2 ranks first, then 0, then 1
        assert_eq!(layout_sorted(&[2, 0, 1], g, FillOrder::default()), [(1.0, 0.0), (0.0, 1.0), (0.0, 0.0)]);
        assert_eq!(layout_sorted(&[0, 1, 2], Grid { cols: 1, rows: 2 }, FillOrder::default()), [(0.0, 0.0), (0.0, 1.0), (0.0, 1.0)]);
    }
}
