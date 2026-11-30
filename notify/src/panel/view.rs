//! The history panel's content as pure functions (docs/plan-notifications.md section 7; research 3.4, 4.10): which
//! entries show, in which group, where each row goes, and what a click hits. panel.rs is the GTK glue around it.
//!
//! * **Groups** (research 3.4): one per app name + desktop entry + origin name, the group with the newest entry on
//!   top, each group newest first.
//! * **A collapsed group** shows its newest 2, plus every entry that is "fresh" (unread and newer than "last read"),
//!   plus running jobs (S6); the rest sit behind "+N more". An expanded group shows everything ("Show less" folds it).
//!   Fresh is judged on the state **when the panel opened** (`Item::fresh` is filled from a snapshot by the caller):
//!   opening the panel marks the shown rows read (research 4.10), which must not fold them away while it is open.
//! * **Read marking**: opening the panel, or expanding a group, marks the rows it shows read (`to_mark_read`);
//!   closing it moves "last read" to now (the server's `MarkAllRead`).
//! * **Clear**: a group's close button removes all its entries (also the folded ones), an entry's own close button
//!   that entry; the header's clear-all button is the server's `ClearAll` (everything not live, KDE's rule).
//! * **Geometry** (owner, 2026-11-22: KDE's plain history look, not the media cards): a list `PANEL_W` wide. The
//!   header (the do-not-disturb switch on the left, the clear-all icon button on the right; while do-not-disturb is
//!   on, Plasma's reason text under them, so the header grows: `rows` takes its height), then per group a header line (app icon, app name, relative time, configure when configurable, close = clear the
//!   group), its entries (summary, body, image, file rows, action buttons) indented behind a thin vertical line, a
//!   "+N more" / "Show less" row, and a thin separator before the next group. Entries have different heights: the
//!   caller measures the text (`Metrics`) and `entry_geom` places the parts. All in panel pixels from the top of the
//!   content (the caller scrolls).

use std::collections::{HashMap, HashSet};

/// app name, desktop entry, origin name (research 3.4, `notificationgroupingproxymodel.cpp:23-35`).
pub type GroupKey = (String, String, String);

/// research 3.4: a collapsed group shows its newest this many.
pub const COLLAPSED_NEWEST: usize = 2;

/// One history entry as the panel needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: u32,
    pub key: GroupKey,
    /// Wall-clock ms of the last replace, else of creation (what "last read" is compared with).
    pub time: u64,
    pub read: bool,
    /// Unread and newer than "last read" when the panel opened (see the module comment), or since.
    pub fresh: bool,
    pub job_running: bool,
}

/// KDE's unread test for one row: not read and newer than "last read".
pub fn is_fresh(read: bool, time: u64, last_read_ms: u64) -> bool {
    !read && time > last_read_ms
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub key: GroupKey,
    /// Every entry, newest first.
    pub ids: Vec<u32>,
    /// The ones shown, newest first.
    pub shown: Vec<u32>,
    pub expanded: bool,
    /// How many a collapsed view of this group would show (to know whether "Show less" folds anything).
    collapsed_len: usize,
}

impl Group {
    /// Behind "+N more".
    pub fn hidden(&self) -> usize {
        self.ids.len() - self.shown.len()
    }
    /// Expanded and something would fold: "Show less".
    pub fn can_collapse(&self) -> bool {
        self.expanded && self.collapsed_len < self.ids.len()
    }
}

/// The groups of `items`, newest group first; `expanded` = the groups the user opened.
pub fn groups(items: &[Item], expanded: &HashSet<GroupKey>) -> Vec<Group> {
    let mut sorted: Vec<&Item> = items.iter().collect();
    // newest first; the ID breaks ties (it only counts up)
    sorted.sort_by(|a, b| b.time.cmp(&a.time).then(b.id.cmp(&a.id)));
    let mut out: Vec<(GroupKey, Vec<&Item>)> = Vec::new();
    for it in sorted {
        match out.iter_mut().find(|(k, _)| *k == it.key) {
            Some((_, v)) => v.push(it),
            None => out.push((it.key.clone(), vec![it])),
        }
    }
    out.into_iter()
        .map(|(key, mut members)| {
            // S6: running jobs at the top of their group (stable: newest first among them and among the rest)
            members.sort_by_key(|it| !it.job_running);
            // the newest 2 are counted among the rest: a running job does not take one of their places
            let jobs = members.iter().filter(|it| it.job_running).count();
            let collapsed: Vec<u32> =
                members.iter().enumerate().filter(|(i, it)| *i < jobs + COLLAPSED_NEWEST || it.fresh || it.job_running).map(|(_, it)| it.id).collect();
            let open = expanded.contains(&key);
            let ids: Vec<u32> = members.iter().map(|it| it.id).collect();
            Group { collapsed_len: collapsed.len(), shown: if open { ids.clone() } else { collapsed }, ids, expanded: open, key }
        })
        .collect()
}

/// The shown rows that are not read yet: what opening the panel (or expanding a group) marks read.
pub fn to_mark_read(groups: &[Group], items: &[Item]) -> Vec<u32> {
    groups.iter().flat_map(|g| g.shown.iter()).filter(|id| items.iter().any(|it| it.id == **id && !it.read)).copied().collect()
}

// ---- opening and closing ----

/// A `ToggleHistory` that comes this soon after the panel closed itself (focus lost) is the same click: the bell's
/// own click took the focus away first, then asked to toggle. It is ignored, so the click closes the panel instead of
/// reopening it.
pub const TOGGLE_BOUNCE_MS: u64 = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    Open,
    Close,
    Ignore,
}

/// What a `ToggleHistory` does: close an open panel; open a closed one unless it closed itself (focus lost) less than
/// `TOGGLE_BOUNCE_MS` ago. `focus_closed_ms_ago` = how long ago the panel last closed by losing the focus (None:
/// it did not, or it closed another way).
pub fn toggle(open: bool, focus_closed_ms_ago: Option<u64>) -> Toggle {
    match (open, focus_closed_ms_ago) {
        (true, _) => Toggle::Close,
        (false, Some(ms)) if ms < TOGGLE_BOUNCE_MS => Toggle::Ignore,
        (false, _) => Toggle::Open,
    }
}

// ---- the relative time of a group header (KDE's "ago" label) ----

/// What KDE's history header shows for a time (research 4.4: the "ago" label; KDE's own rule, in our words): under
/// a minute "Just now", under an hour "N min ago", the same day the clock time, the day before "Yesterday", else the
/// date. `local(ms)` gives (year, month, day, hour, minute) in local time (glib in the caller, fixed in tests).
pub fn ago_label(now_ms: u64, then_ms: u64, use_24h: bool, local: &dyn Fn(u64) -> (i32, u32, u32, u32, u32)) -> String {
    let mins = now_ms.saturating_sub(then_ms) / 60_000;
    if mins < 1 {
        return "Just now".to_string();
    }
    if mins < 60 {
        return format!("{mins} min ago");
    }
    let (y, m, d, h, min) = local(then_ms);
    let today = local(now_ms);
    let yesterday = local(now_ms.saturating_sub(86_400_000));
    let clock = if use_24h { format!("{h:02}:{min:02}") } else { format!("{}:{min:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" }) };
    if (y, m, d) == (today.0, today.1, today.2) {
        clock
    } else if (y, m, d) == (yesterday.0, yesterday.1, yesterday.2) {
        "Yesterday".to_string()
    } else {
        format!("{y:04}-{m:02}-{d:02}")
    }
}

// ---- the do-not-disturb switch (S5) ----

/// What a click on the switch does (Plasma's `dndCheck`: on press while off the durations menu opens, "shows on top
/// of the switch to hide the fact that it's unchecked until you actually select something"; a click while on
/// switches it off, `revokeInhibitions`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchClick {
    TurnOff,
    OpenMenu,
}

pub fn switch_click(dnd_on: bool) -> SwitchClick {
    if dnd_on {
        SwitchClick::TurnOff
    } else {
        SwitchClick::OpenMenu
    }
}

/// KDE's relative end time (`KCoreAddons.Format.formatRelativeDateTime(…, ShortFormat)`, in our words): "Today at
/// 20:00", "Tomorrow at 06:00", "In two days at 06:00", else the date and time. `local(ms)` as for `ago_label`.
/// (KF's exact wording for dates further away follows the locale; this is an approximation.)
pub fn relative_end(now_ms: u64, then_ms: u64, use_24h: bool, local: &dyn Fn(u64) -> (i32, u32, u32, u32, u32)) -> String {
    let (y, m, d, h, min) = local(then_ms);
    let clock = if use_24h { format!("{h:02}:{min:02}") } else { format!("{}:{min:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" }) };
    let day_of = |ms: u64| {
        let (y, m, d, _, _) = local(ms);
        (y, m, d)
    };
    let day = if (y, m, d) == day_of(now_ms) {
        "Today".to_string()
    } else if (y, m, d) == day_of(now_ms + 86_400_000) {
        "Tomorrow".to_string()
    } else if (y, m, d) == day_of(now_ms + 2 * 86_400_000) {
        "In two days".to_string()
    } else {
        format!("{y:04}-{m:02}-{d:02}")
    };
    format!("{day} at {clock}")
}

/// The line under the switch while do-not-disturb is on (Plasma's `DescriptiveLabel` in FullRepresentation.qml): its
/// sections joined by " · ": "Automatically ends: <when>" (a manual end, `until_unix` > 0), "While <app> is active
/// (<reason>)" for each inhibiting app (a screencast's too: the portal is one), "Screens are mirrored", "Fullscreen
/// app is focused". Empty when off.
pub fn dnd_label(on: bool, until_unix: i64, apps: &[(String, String)], mirrored: bool, fullscreen: bool, ends: &dyn Fn(i64) -> String) -> String {
    if !on {
        return String::new();
    }
    let mut sections = Vec::new();
    if until_unix > 0 {
        sections.push(format!("Automatically ends: {}", ends(until_unix)));
    }
    for (name, reason) in apps {
        sections.push(if reason.is_empty() { format!("While {name} is active") } else { format!("While {name} is active ({reason})") });
    }
    if mirrored {
        sections.push("Screens are mirrored".to_string());
    }
    if fullscreen {
        sections.push("Fullscreen app is focused".to_string());
    }
    sections.join(" \u{b7} ")
}

// ---- geometry ----

pub type Rect = (f64, f64, f64, f64);

pub const PANEL_W: f64 = 380.0;
pub const HEADER_H: f64 = 38.0;
pub const GROUP_H: f64 = 30.0;
pub const MORE_H: f64 = 24.0;
pub const SEP_H: f64 = 9.0;
pub const EMPTY_H: f64 = 60.0;
/// The header's do-not-disturb switch and the clear-all icon button.
pub const DND_RECT: Rect = (10.0, 9.0, 150.0, 20.0);
pub const CLEAR_ALL_RECT: Rect = (PANEL_W - 38.0, 6.0, 28.0, 26.0);
/// The reason text under the switch starts here (Plasma indents it to the switch's label) and is this wide.
pub const DND_LABEL_X: f64 = DND_RECT.0 + 38.0;
pub const DND_LABEL_W: f64 = PANEL_W - DND_LABEL_X - 12.0;
/// The durations menu: rows under the switch, drawn over the list (in content coordinates, like the header).
pub const DND_MENU_X: f64 = DND_RECT.0;
pub const DND_MENU_Y: f64 = DND_RECT.1 + DND_RECT.3 + 4.0;
pub const DND_MENU_W: f64 = 230.0;
pub const DND_MENU_ROW_H: f64 = 26.0;

/// The header's height: the switch row, plus `label_lines` lines of the reason text.
pub fn header_height(label_lines: usize, line_h: f64) -> f64 {
    HEADER_H + label_lines as f64 * line_h
}

/// The durations menu's rows (n entries), top to bottom.
pub fn dnd_menu_rects(n: usize) -> Vec<Rect> {
    (0..n).map(|i| (DND_MENU_X, DND_MENU_Y + 4.0 + i as f64 * DND_MENU_ROW_H, DND_MENU_W, DND_MENU_ROW_H)).collect()
}

/// The menu's frame (its rows plus 4 px above and below).
pub fn dnd_menu_frame(n: usize) -> Rect {
    (DND_MENU_X, DND_MENU_Y, DND_MENU_W, n as f64 * DND_MENU_ROW_H + 8.0)
}

/// Which menu row (content coordinates) is under (x, y).
pub fn dnd_menu_hit(n: usize, x: f64, y: f64) -> Option<usize> {
    dnd_menu_rects(n).iter().position(|&(rx, ry, rw, rh)| x >= rx && x < rx + rw && y >= ry && y < ry + rh)
}
/// A group header's parts (row coordinates): the app icon, the configure and close buttons.
pub const GROUP_ICON_RECT: Rect = (12.0, 7.0, 16.0, 16.0);
pub const GROUP_CONFIGURE_RECT: Rect = (PANEL_W - 62.0, 4.0, 24.0, 22.0);
pub const GROUP_CLOSE_RECT: Rect = (PANEL_W - 34.0, 4.0, 24.0, 22.0);
/// Where an entry's text starts (behind the thin vertical line at `ENTRY_LINE_X`), and its right edge.
pub const ENTRY_X: f64 = 34.0;
pub const ENTRY_LINE_X: f64 = 20.0;
pub const ENTRY_RIGHT: f64 = PANEL_W - 12.0;
pub const ENTRY_CLOSE: f64 = 20.0;
pub const URL_ROW_H: f64 = 22.0;
pub const BUTTON_H: f64 = 26.0;
/// The inline-reply field of an entry (S4: reply from the history), above its buttons.
pub const REPLY_H: f64 = 28.0;
pub const BUTTON_GAP: f64 = 6.0;
pub const BUTTON_MAX_W: f64 = 120.0;
const ENTRY_PAD: f64 = 5.0;

/// What the caller measured for one entry.
#[derive(Clone, Debug, PartialEq)]
pub struct Metrics {
    /// The height of one text line in the KDE font.
    pub line_h: f64,
    pub has_summary: bool,
    pub body_lines: usize,
    /// The image's height once scaled to the text width (0 = none) and its width.
    pub image: (f64, f64),
    pub urls: usize,
    pub buttons: usize,
    /// S6: a running job's progress bar (under the body).
    pub progress: bool,
    /// S4: the reply field is open on this entry (a text row above the buttons).
    pub reply: bool,
}

/// S6: the height of a job's progress row (bar and its label).
pub const PROGRESS_H: f64 = 20.0;

/// Where the parts of one entry go, in entry coordinates (y 0 = the entry's top).
#[derive(Clone, Debug, PartialEq)]
pub struct EntryGeom {
    pub h: f64,
    /// The summary line's top (also the top of the entry's close button).
    pub summary_y: f64,
    pub close: Rect,
    pub body_y: f64,
    pub image: Option<Rect>,
    pub urls: Vec<Rect>,
    pub buttons: Vec<Rect>,
    /// S6: the progress row of a running job.
    pub progress: Option<Rect>,
    /// S4: the open reply field's row.
    pub reply: Option<Rect>,
    /// S4 gate: the body links' boxes (entry coordinates) and their index in the entry's `hrefs`.
    pub links: Vec<(Rect, usize)>,
}

/// The text width an entry has (from `ENTRY_X` to the close button).
pub fn entry_text_w() -> f64 {
    ENTRY_RIGHT - ENTRY_X - ENTRY_CLOSE - 4.0
}

pub fn entry_geom(m: &Metrics) -> EntryGeom {
    let mut y = ENTRY_PAD;
    let summary_y = y;
    let close = (ENTRY_RIGHT - ENTRY_CLOSE, y, ENTRY_CLOSE, ENTRY_CLOSE);
    if m.has_summary {
        y += m.line_h;
    }
    let body_y = y;
    y += m.body_lines as f64 * m.line_h;
    // a line with only the close button still needs its height
    y = y.max(summary_y + ENTRY_CLOSE);
    let progress = m.progress.then(|| {
        y += 4.0;
        let r = (ENTRY_X, y, ENTRY_RIGHT - ENTRY_X, PROGRESS_H);
        y += PROGRESS_H;
        r
    });
    let image = (m.image.0 > 0.0).then(|| {
        y += 4.0;
        let r = (ENTRY_X, y, m.image.1, m.image.0);
        y += m.image.0;
        r
    });
    let urls: Vec<Rect> = (0..m.urls)
        .map(|_| {
            let r = (ENTRY_X, y, ENTRY_RIGHT - ENTRY_X, URL_ROW_H);
            y += URL_ROW_H;
            r
        })
        .collect();
    let reply = m.reply.then(|| {
        y += 4.0;
        let r = (ENTRY_X, y, ENTRY_RIGHT - ENTRY_X, REPLY_H);
        y += REPLY_H;
        r
    });
    let buttons = if m.buttons > 0 {
        y += 4.0;
        let room = ENTRY_RIGHT - ENTRY_X;
        let w = ((room - BUTTON_GAP * (m.buttons as f64 - 1.0)) / m.buttons as f64).min(BUTTON_MAX_W);
        let row = (0..m.buttons).map(|i| (ENTRY_X + i as f64 * (w + BUTTON_GAP), y, w, BUTTON_H)).collect();
        y += BUTTON_H;
        row
    } else {
        Vec::new()
    };
    EntryGeom { h: y + ENTRY_PAD, summary_y, close, body_y, image, urls, buttons, progress, reply, links: Vec::new() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Header,
    /// Nothing in the history.
    Empty,
    /// The header line of group n.
    Group(usize),
    Entry { group: usize, id: u32 },
    /// "+N more" under group n.
    More(usize),
    /// "Show less" under group n.
    Less(usize),
    /// The thin line between two groups.
    Separator,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub row: Row,
    pub y: f64,
    pub h: f64,
}

/// Every row, top to bottom, at its y in the content. `geom` holds each shown entry's geometry; `header_h` is
/// `header_height` (taller while do-not-disturb shows its reason).
pub fn rows(groups: &[Group], geom: &HashMap<u32, EntryGeom>, header_h: f64) -> Vec<Placed> {
    let mut out = vec![Placed { row: Row::Header, y: 0.0, h: header_h }];
    let mut y = header_h;
    let mut push = |row: Row, h: f64, y: &mut f64| {
        out.push(Placed { row, y: *y, h });
        *y += h;
    };
    if groups.is_empty() {
        push(Row::Empty, EMPTY_H, &mut y);
    }
    for (gi, g) in groups.iter().enumerate() {
        if gi > 0 {
            push(Row::Separator, SEP_H, &mut y);
        }
        push(Row::Group(gi), GROUP_H, &mut y);
        for id in &g.shown {
            let h = geom.get(id).map_or(ENTRY_CLOSE + 2.0 * ENTRY_PAD, |g| g.h);
            push(Row::Entry { group: gi, id: *id }, h, &mut y);
        }
        if g.hidden() > 0 {
            push(Row::More(gi), MORE_H, &mut y);
        } else if g.can_collapse() {
            push(Row::Less(gi), MORE_H, &mut y);
        }
    }
    // a little room under the last row
    push(Row::Separator, SEP_H, &mut y);
    out
}

pub fn content_height(rows: &[Placed]) -> f64 {
    rows.last().map_or(0.0, |r| r.y + r.h)
}

/// The scroll offset kept within the content (0 = the top).
pub fn clamp_scroll(offset: f64, content_h: f64, view_h: f64) -> f64 {
    offset.clamp(0.0, (content_h - view_h).max(0.0))
}

/// The scrollbar's thumb (panel coordinates, in the visible view) when the content overflows: (y, h).
pub fn scroll_thumb(scroll: f64, content_h: f64, view_h: f64) -> Option<(f64, f64)> {
    if content_h <= view_h || content_h <= 0.0 {
        return None;
    }
    let h = (view_h * view_h / content_h).max(24.0).min(view_h);
    let y = (view_h - h) * (scroll / (content_h - view_h)).clamp(0.0, 1.0);
    Some((y, h))
}

/// What a click at (x, y) in the content hits.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Hit {
    #[default]
    None,
    ClearAll,
    /// The do-not-disturb switch.
    Dnd,
    /// Row n of the open durations menu (`dnd_menu_hit`; the caller checks the menu before `hit`).
    DndChoice(usize),
    GroupClose(usize),
    GroupConfigure(usize),
    Expand(usize),
    Collapse(usize),
    EntryClose(u32),
    Button(u32, usize),
    /// The open reply field of entry `id` (a click only keeps it open).
    Reply(u32),
    Url(u32, usize),
    /// A body link: the n-th href of entry `id` (`EntryGeom::links`).
    Link(u32, usize),
    /// Elsewhere on an entry: its default action.
    Entry(u32),
}

/// `configurable(gi)` = group gi shows a configure button.
pub fn hit(rows: &[Placed], geom: &HashMap<u32, EntryGeom>, configurable: &dyn Fn(usize) -> bool, x: f64, y: f64) -> Hit {
    let inside = |(rx, ry, rw, rh): Rect, px: f64, py: f64| px >= rx && px < rx + rw && py >= ry && py < ry + rh;
    if !(0.0..PANEL_W).contains(&x) {
        return Hit::None;
    }
    let Some(p) = rows.iter().find(|p| y >= p.y && y < p.y + p.h) else { return Hit::None };
    let ry = y - p.y;
    match p.row {
        Row::Header if inside(CLEAR_ALL_RECT, x, ry) => Hit::ClearAll,
        Row::Header if inside(DND_RECT, x, ry) => Hit::Dnd,
        Row::Group(gi) if inside(GROUP_CLOSE_RECT, x, ry) => Hit::GroupClose(gi),
        Row::Group(gi) if configurable(gi) && inside(GROUP_CONFIGURE_RECT, x, ry) => Hit::GroupConfigure(gi),
        Row::More(gi) => Hit::Expand(gi),
        Row::Less(gi) => Hit::Collapse(gi),
        Row::Entry { id, .. } => {
            let Some(g) = geom.get(&id) else { return Hit::Entry(id) };
            if inside(g.close, x, ry) {
                Hit::EntryClose(id)
            } else if let Some(i) = g.buttons.iter().position(|r| inside(*r, x, ry)) {
                Hit::Button(id, i)
            } else if g.reply.is_some_and(|r| inside(r, x, ry)) {
                Hit::Reply(id)
            } else if let Some(i) = g.urls.iter().position(|r| inside(*r, x, ry)) {
                Hit::Url(id, i)
            } else if let Some((_, i)) = g.links.iter().find(|(r, _)| inside(*r, x, ry)) {
                Hit::Link(id, *i)
            } else {
                Hit::Entry(id)
            }
        }
        _ => Hit::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(app: &str) -> GroupKey {
        (app.to_string(), format!("org.example.{app}"), String::new())
    }

    fn item(id: u32, app: &str, time: u64, read: bool, last_read: u64) -> Item {
        Item { id, key: key(app), time, read, fresh: is_fresh(read, time, last_read), job_running: false }
    }

    fn plain() -> Metrics {
        Metrics { line_h: 16.0, has_summary: true, body_lines: 2, image: (0.0, 0.0), urls: 0, buttons: 0, progress: false, reply: false }
    }

    fn geoms(groups: &[Group], m: &Metrics) -> HashMap<u32, EntryGeom> {
        groups.iter().flat_map(|g| g.shown.iter()).map(|id| (*id, entry_geom(m))).collect()
    }

    // research 3.4: newest 2 + unread newer than last read + running jobs; "+N more" for the rest
    #[test]
    fn a_collapsed_group_shows_its_newest_two_and_the_fresh_ones() {
        let last_read = 300;
        let items = vec![
            item(1, "chat", 100, true, last_read),
            item(2, "chat", 200, false, last_read), // unread but older than last read: not fresh
            item(3, "chat", 400, false, last_read), // fresh
            item(4, "chat", 500, true, last_read),
            item(5, "chat", 600, true, last_read),
            item(6, "mail", 350, true, last_read),
        ];
        let g = groups(&items, &HashSet::new());
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].key, key("chat"), "the group with the newest entry first");
        assert_eq!(g[0].ids, vec![5, 4, 3, 2, 1], "newest first");
        assert_eq!(g[0].shown, vec![5, 4, 3], "newest 2, plus the fresh one");
        assert_eq!(g[0].hidden(), 2);
        // a fresh one deep in the group is shown too
        let mut deep = items.clone();
        deep[0] = item(1, "chat", 310, false, last_read);
        let g = groups(&deep, &HashSet::new());
        assert_eq!(g[0].shown, vec![5, 4, 3, 1]);
        // a running job is always shown, at the top of its group (S6)
        let mut job = items.clone();
        job[1].job_running = true;
        assert_eq!(groups(&job, &HashSet::new())[0].shown, vec![2, 5, 4, 3]);
        assert_eq!(groups(&job, &HashSet::new())[0].ids, vec![2, 5, 4, 3, 1]);
    }

    #[test]
    fn expanding_shows_all_and_collapsing_folds_again() {
        let items: Vec<Item> = (1..=4).map(|i| item(i, "chat", i as u64 * 10, true, 0)).collect();
        let open: HashSet<GroupKey> = [key("chat")].into_iter().collect();
        let g = groups(&items, &open);
        assert_eq!((g[0].shown.len(), g[0].hidden(), g[0].can_collapse()), (4, 0, true));
        let last_row = |g: &[Group]| rows(g, &geoms(g, &plain()), HEADER_H).iter().rev().nth(1).unwrap().row;
        assert_eq!(last_row(&g), Row::Less(0), "Show less under an expanded group");
        assert_eq!(last_row(&groups(&items, &HashSet::new())), Row::More(0));
        // a group of 2 has nothing to fold: no row under it
        assert!(matches!(last_row(&groups(&items[..2], &open)), Row::Entry { .. }));
    }

    // research 4.10: opening marks the shown rows read; fresh is judged from the snapshot, so they stay shown
    #[test]
    fn read_marking_covers_the_shown_rows_only() {
        let items: Vec<Item> = vec![item(1, "chat", 10, true, 0), item(2, "chat", 20, true, 0), item(3, "chat", 30, false, 0)];
        let g = groups(&items, &HashSet::new());
        assert_eq!(g[0].shown, vec![3, 2]);
        assert_eq!(to_mark_read(&g, &items), vec![3]);
        let mut after = items.clone();
        after[2].read = true;
        assert!(after[2].fresh);
        assert_eq!(groups(&after, &HashSet::new())[0].shown, vec![3, 2]);
        assert!(to_mark_read(&groups(&after, &HashSet::new()), &after).is_empty());
    }

    #[test]
    fn an_entry_stacks_summary_body_image_files_and_buttons() {
        let g = entry_geom(&plain());
        assert_eq!((g.summary_y, g.body_y, g.h), (5.0, 21.0, 21.0 + 32.0 + 5.0));
        assert_eq!(g.close, (ENTRY_RIGHT - ENTRY_CLOSE, 5.0, ENTRY_CLOSE, ENTRY_CLOSE));
        let full = entry_geom(&Metrics { image: (90.0, 160.0), urls: 2, buttons: 3, ..plain() });
        let img = full.image.unwrap();
        assert_eq!((img.0, img.1, img.2, img.3), (ENTRY_X, 57.0, 160.0, 90.0), "under the body");
        assert_eq!(full.urls.len(), 2);
        assert_eq!(full.urls[0].1, 147.0);
        assert_eq!(full.urls[1].1, 169.0);
        assert_eq!(full.buttons.len(), 3);
        assert!(full.buttons[2].0 + full.buttons[2].2 <= ENTRY_RIGHT + 1e-9);
        assert!(full.buttons[0].2 <= BUTTON_MAX_W);
        assert_eq!(full.h, 195.0 + BUTTON_H + 5.0);
        // no summary, no body: still as tall as the close button
        let bare = entry_geom(&Metrics { has_summary: false, body_lines: 0, ..plain() });
        assert_eq!(bare.h, 5.0 + ENTRY_CLOSE + 5.0);
    }

    // S6: a running job: title, text, the progress row, then Pause / Cancel
    #[test]
    fn a_running_job_has_a_progress_row_above_its_buttons() {
        let g = entry_geom(&Metrics { progress: true, buttons: 2, ..plain() });
        assert_eq!(g.progress, Some((ENTRY_X, 57.0, ENTRY_RIGHT - ENTRY_X, PROGRESS_H)), "under the body (21 + 32), 4 px gap");
        assert_eq!(g.buttons[0].1, 57.0 + PROGRESS_H + 4.0, "the buttons under the bar");
        assert_eq!(g.h, 57.0 + PROGRESS_H + 4.0 + BUTTON_H + 5.0);
        assert_eq!(entry_geom(&plain()).progress, None);
        // a click on the bar is the entry itself (no default action for a job: nothing happens)
        let items = vec![Item { job_running: true, ..item(7, "dolphin", 5, true, 0) }];
        let gr = groups(&items, &HashSet::new());
        let geom: HashMap<u32, EntryGeom> = [(7, g.clone())].into_iter().collect();
        let r = rows(&gr, &geom, HEADER_H);
        let entry = r.iter().find(|p| p.row == (Row::Entry { group: 0, id: 7 })).unwrap();
        assert_eq!(hit(&r, &geom, &|_| false, ENTRY_X + 10.0, entry.y + 60.0), Hit::Entry(7));
        assert_eq!(hit(&r, &geom, &|_| false, ENTRY_X + 5.0, entry.y + g.buttons[1].1 + 5.0), Hit::Button(7, 0));
    }

    // S4: reply from the history: the field is a text row above the (single) Send button, and a click on it is its own hit
    #[test]
    fn an_open_reply_field_sits_above_the_buttons() {
        let g = entry_geom(&Metrics { reply: true, buttons: 1, ..plain() });
        assert_eq!(g.reply, Some((ENTRY_X, 57.0, ENTRY_RIGHT - ENTRY_X, REPLY_H)), "under the body (21 + 32), 4 px gap");
        assert_eq!(g.buttons[0].1, 57.0 + REPLY_H + 4.0);
        assert_eq!(g.h, 57.0 + REPLY_H + 4.0 + BUTTON_H + 5.0);
        assert_eq!(entry_geom(&plain()).reply, None);
        let items = vec![item(7, "chat", 5, true, 0)];
        let gr = groups(&items, &HashSet::new());
        let geom: HashMap<u32, EntryGeom> = [(7, g.clone())].into_iter().collect();
        let r = rows(&gr, &geom, HEADER_H);
        let entry = r.iter().find(|p| p.row == (Row::Entry { group: 0, id: 7 })).unwrap();
        assert_eq!(hit(&r, &geom, &|_| false, ENTRY_X + 10.0, entry.y + 60.0), Hit::Reply(7));
        assert_eq!(hit(&r, &geom, &|_| false, ENTRY_X + 5.0, entry.y + g.buttons[0].1 + 5.0), Hit::Button(7, 0));
    }

    #[test]
    fn rows_and_hits() {
        let items: Vec<Item> = (1..=3).map(|i| item(i, "chat", i as u64, true, 0)).chain([item(9, "mail", 0, true, 0)]).collect();
        let g = groups(&items, &HashSet::new());
        let m = Metrics { buttons: 1, urls: 1, ..plain() };
        let mut geom = geoms(&g, &m);
        geom.get_mut(&3).unwrap().links.push(((ENTRY_X, 21.0, 30.0, 16.0), 0));
        let r = rows(&g, &geom, HEADER_H);
        assert_eq!(r.iter().map(|p| p.row).collect::<Vec<_>>(), vec![
            Row::Header,
            Row::Group(0),
            Row::Entry { group: 0, id: 3 },
            Row::Entry { group: 0, id: 2 },
            Row::More(0),
            Row::Separator,
            Row::Group(1),
            Row::Entry { group: 1, id: 9 },
            Row::Separator,
        ]);
        let yes = |_: usize| true;
        let no = |_: usize| false;
        assert_eq!(hit(&r, &geom, &no, CLEAR_ALL_RECT.0 + 2.0, 12.0), Hit::ClearAll);
        assert_eq!(hit(&r, &geom, &no, 20.0, 15.0), Hit::Dnd);
        assert_eq!(hit(&r, &geom, &no, GROUP_CLOSE_RECT.0 + 2.0, HEADER_H + 10.0), Hit::GroupClose(0));
        assert_eq!(hit(&r, &geom, &no, GROUP_CONFIGURE_RECT.0 + 2.0, HEADER_H + 10.0), Hit::None, "configure only when configurable");
        assert_eq!(hit(&r, &geom, &yes, GROUP_CONFIGURE_RECT.0 + 2.0, HEADER_H + 10.0), Hit::GroupConfigure(0));
        let e3 = r.iter().find(|p| p.row == (Row::Entry { group: 0, id: 3 })).unwrap();
        let g3 = &geom[&3];
        assert_eq!(hit(&r, &geom, &no, g3.close.0 + 2.0, e3.y + g3.close.1 + 2.0), Hit::EntryClose(3));
        assert_eq!(hit(&r, &geom, &no, g3.buttons[0].0 + 2.0, e3.y + g3.buttons[0].1 + 2.0), Hit::Button(3, 0));
        assert_eq!(hit(&r, &geom, &no, ENTRY_X + 2.0, e3.y + g3.urls[0].1 + 2.0), Hit::Url(3, 0));
        assert_eq!(hit(&r, &geom, &no, ENTRY_X + 2.0, e3.y + g3.body_y + 2.0), Hit::Link(3, 0), "the body link's box");
        assert_eq!(hit(&r, &geom, &no, ENTRY_X + 40.0, e3.y + g3.body_y + 2.0), Hit::Entry(3), "plain body text beside it");
        let more = r.iter().find(|p| p.row == Row::More(0)).unwrap();
        assert_eq!(hit(&r, &geom, &no, 10.0, more.y + 2.0), Hit::Expand(0));
        assert_eq!(hit(&r, &geom, &no, 400.0, 12.0), Hit::None, "outside the panel");
        assert_eq!(rows(&[], &HashMap::new(), HEADER_H).iter().map(|p| p.row).collect::<Vec<_>>(), vec![Row::Header, Row::Empty, Row::Separator]);
    }

    // S5: the switch's two states, the durations menu, the reason text and the taller header
    #[test]
    fn the_do_not_disturb_switch() {
        assert_eq!(switch_click(false), SwitchClick::OpenMenu, "off: the durations menu opens (Plasma: on press)");
        assert_eq!(switch_click(true), SwitchClick::TurnOff, "on: a click switches it off (revokeInhibitions)");
        // the menu: n rows under the switch, hit by row
        let r = dnd_menu_rects(5);
        assert_eq!(r.len(), 5);
        assert_eq!(r[0].1, DND_MENU_Y + 4.0);
        assert_eq!(dnd_menu_hit(5, DND_MENU_X + 5.0, r[2].1 + 1.0), Some(2));
        assert_eq!(dnd_menu_hit(5, DND_MENU_X + DND_MENU_W + 5.0, r[2].1 + 1.0), None, "beside the menu");
        assert_eq!(dnd_menu_hit(5, DND_MENU_X + 5.0, r[4].1 + DND_MENU_ROW_H + 1.0), None, "under it");
        assert_eq!(dnd_menu_frame(5).3, 5.0 * DND_MENU_ROW_H + 8.0);
        // the reason text, Plasma's sections
        let ends = |u: i64| format!("T{u}");
        assert_eq!(dnd_label(false, 99, &[], true, true, &ends), "", "nothing while off");
        assert_eq!(dnd_label(true, 99, &[], false, false, &ends), "Automatically ends: T99");
        let apps = vec![("Kdenlive".to_string(), "Rendering".to_string()), ("Zoom".to_string(), String::new())];
        assert_eq!(
            dnd_label(true, 0, &apps, true, true, &ends),
            "While Kdenlive is active (Rendering) \u{b7} While Zoom is active \u{b7} Screens are mirrored \u{b7} Fullscreen app is focused"
        );
        assert_eq!(header_height(0, 16.0), HEADER_H);
        assert_eq!(header_height(2, 16.0), HEADER_H + 32.0);
        let items = vec![item(1, "chat", 1, true, 0)];
        let g = groups(&items, &HashSet::new());
        let geom = geoms(&g, &plain());
        let tall = rows(&g, &geom, header_height(1, 16.0));
        assert_eq!((tall[0].h, tall[1].y), (HEADER_H + 16.0, HEADER_H + 16.0), "the groups start under the taller header");
        // the end time, relative
        let local = |ms: u64| {
            let day = (ms / 86_400_000) as u32;
            let rest = ms % 86_400_000;
            (2026, 11, day, (rest / 3_600_000) as u32, ((rest % 3_600_000) / 60_000) as u32)
        };
        let day = 86_400_000u64;
        let now = 20 * day + 15 * 3_600_000;
        assert_eq!(relative_end(now, 20 * day + 20 * 3_600_000, true, &local), "Today at 20:00");
        assert_eq!(relative_end(now, 21 * day + 6 * 3_600_000, true, &local), "Tomorrow at 06:00");
        assert_eq!(relative_end(now, 22 * day + 6 * 3_600_000, false, &local), "In two days at 6:00 AM");
        assert_eq!(relative_end(now, 25 * day, true, &local), "2026-11-25 at 00:00");
    }

    #[test]
    fn a_second_toggle_closes_and_a_bell_click_does_not_bounce() {
        assert_eq!(toggle(false, None), Toggle::Open);
        assert_eq!(toggle(true, None), Toggle::Close, "the second ToggleHistory closes");
        assert_eq!(toggle(false, Some(50)), Toggle::Ignore, "the bell click itself took the focus away");
        assert_eq!(toggle(false, Some(5000)), Toggle::Open, "a later click opens it again");
    }

    #[test]
    fn scrolling_and_the_scrollbar() {
        assert_eq!(clamp_scroll(-5.0, 1000.0, 400.0), 0.0);
        assert_eq!(clamp_scroll(900.0, 1000.0, 400.0), 600.0);
        assert_eq!(clamp_scroll(50.0, 300.0, 400.0), 0.0, "shorter than the view: no scrolling");
        assert_eq!(scroll_thumb(0.0, 300.0, 400.0), None, "no overflow, no scrollbar");
        assert_eq!(scroll_thumb(0.0, 1000.0, 400.0), Some((0.0, 160.0)));
        assert_eq!(scroll_thumb(600.0, 1000.0, 400.0), Some((240.0, 160.0)), "at the end: the thumb at the bottom");
    }

    #[test]
    fn the_ago_label() {
        // a fixed "local time": day = ms / 86_400_000, hour/minute from the rest
        let local = |ms: u64| {
            let day = (ms / 86_400_000) as u32;
            let rest = ms % 86_400_000;
            (2026, 11, day, (rest / 3_600_000) as u32, ((rest % 3_600_000) / 60_000) as u32)
        };
        let day = 86_400_000u64;
        let now = 20 * day + 15 * 3_600_000; // day 20, 15:00
        assert_eq!(ago_label(now, now - 30_000, true, &local), "Just now");
        assert_eq!(ago_label(now, now - 25 * 60_000, true, &local), "25 min ago");
        assert_eq!(ago_label(now, 20 * day + 9 * 3_600_000 + 5 * 60_000, true, &local), "09:05", "today: the clock time");
        assert_eq!(ago_label(now, 20 * day + 9 * 3_600_000 + 5 * 60_000, false, &local), "9:05 AM");
        assert_eq!(ago_label(now, 19 * day + 3_600_000, true, &local), "Yesterday");
        assert_eq!(ago_label(now, 12 * day, true, &local), "2026-11-12");
    }
}
