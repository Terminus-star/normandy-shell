//! How each tab's list is ordered (owner, 2026-11-22; Tettegouche's sort button, layout-spec.md §3 and §4): the Apps grid
//! A to Z / Most used / Newest installed, the recent files Newest / A to Z / Largest, Search's results Best match / A to Z,
//! each also reversed. The LEFT omni-gel emblem of the bar steps to the next order, the RIGHT one opens a menu of them
//! (lib.rs). Everything here is pure (the orders, their texts, launcher.conf, the permutations, the menu's items), except
//! `usage_scores`, which reads KDE's activity database through a connection it is given.
//!
//! An order never changes the data: `Data::apps` stays in the A to Z order `data.rs` sorts it in, `Data::files` newest
//! first; the view walks them through a permutation (`order_apps`, `order_files`). The result cards are sorted in place
//! (`sort_hits`), since they are rebuilt from the replies anyway.

use std::cmp::Ordering;
use std::collections::HashMap;

use gtk::glib;
use rusqlite::Connection;

use crate::layout::Mode;
use crate::menu::MenuItem;
use crate::search::Hit;

/// One way of ordering a list. Which ones a tab offers: `orders`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// By name, with the locale's collation (Kickoff's All Applications order for the apps).
    AToZ,
    /// Apps: KDE's activity statistics, the highest score first (`usage_scores`).
    MostUsed,
    /// Apps: the .desktop file's modification time, the newest first.
    NewestInstalled,
    /// Recent files: when they were last used, the newest first (today's order).
    Newest,
    /// Recent files: the biggest first.
    Largest,
    /// Search results: as the search ranked them (today's order).
    BestMatch,
}

impl Order {
    /// The launcher.conf word.
    pub fn conf(self) -> &'static str {
        match self {
            Order::AToZ => "a-z",
            Order::MostUsed => "most-used",
            Order::NewestInstalled => "newest-installed",
            Order::Newest => "newest",
            Order::Largest => "largest",
            Order::BestMatch => "best",
        }
    }

    /// The menu's name of the order.
    pub fn title(self) -> &'static str {
        match self {
            Order::AToZ => "A to Z",
            Order::MostUsed => "Most used",
            Order::NewestInstalled => "Newest installed",
            Order::Newest => "Newest",
            Order::Largest => "Largest",
            Order::BestMatch => "Best match",
        }
    }

    /// What the bar's right text says (lower case, as the bar's other texts), the other way round when `desc`.
    pub fn bar_text(self, desc: bool) -> &'static str {
        match (self, desc) {
            (Order::AToZ, false) => "A to Z",
            (Order::AToZ, true) => "Z to A",
            (Order::MostUsed, false) => "most used first",
            (Order::MostUsed, true) => "least used first",
            (Order::NewestInstalled | Order::Newest, false) => "newest first",
            (Order::NewestInstalled | Order::Newest, true) => "oldest first",
            (Order::Largest, false) => "largest first",
            (Order::Largest, true) => "smallest first",
            (Order::BestMatch, false) => "best match first",
            (Order::BestMatch, true) => "best match last",
        }
    }
}

/// The orders a tab offers, its default (today's order) first: Search's results, the Apps grid, the recent files.
pub fn orders(mode: Mode) -> &'static [Order] {
    match mode {
        Mode::Search => &[Order::BestMatch, Order::AToZ],
        Mode::Apps => &[Order::AToZ, Order::MostUsed, Order::NewestInstalled],
        Mode::Files => &[Order::Newest, Order::AToZ, Order::Largest],
    }
}

/// One tab's order and whether it is reversed (`desc`: launcher.conf `sort_desc_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub order: Order,
    pub desc: bool,
}

impl Sort {
    pub fn bar_text(self) -> &'static str {
        self.order.bar_text(self.desc)
    }
}

/// The three tabs' orders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sorts {
    pub results: Sort,
    pub apps: Sort,
    pub files: Sort,
}

impl Default for Sorts {
    /// Today's orders: best match, A to Z, newest first.
    fn default() -> Self {
        let first = |mode| Sort { order: orders(mode)[0], desc: false };
        Sorts { results: first(Mode::Search), apps: first(Mode::Apps), files: first(Mode::Files) }
    }
}

impl Sorts {
    pub fn get(self, mode: Mode) -> Sort {
        match mode {
            Mode::Search => self.results,
            Mode::Apps => self.apps,
            Mode::Files => self.files,
        }
    }

    pub fn with(self, mode: Mode, sort: Sort) -> Sorts {
        let mut out = self;
        match mode {
            Mode::Search => out.results = sort,
            Mode::Apps => out.apps = sort,
            Mode::Files => out.files = sort,
        }
        out
    }

    /// The left emblem: `mode`'s next order (after the last, the first again); the direction is kept.
    pub fn next(self, mode: Mode) -> Sorts {
        let sort = self.get(mode);
        let list = orders(mode);
        let i = list.iter().position(|o| *o == sort.order).map_or(0, |i| (i + 1) % list.len());
        self.with(mode, Sort { order: list[i], ..sort })
    }

    /// The launcher.conf keys of `mode`'s order and direction.
    pub fn keys(mode: Mode) -> (&'static str, &'static str) {
        match mode {
            Mode::Search => ("sort_results", "sort_desc_results"),
            Mode::Apps => ("sort_apps", "sort_desc_apps"),
            Mode::Files => ("sort_files", "sort_desc_files"),
        }
    }
}

/// The orders of a launcher.conf text (`sort_apps = a-z | most-used | newest-installed`, `sort_files = newest | a-z |
/// largest`, `sort_results = best | a-z`, `sort_desc_<tab> = on | off`); today's order for a missing or invalid line,
/// or an order the tab does not offer; the last valid line wins.
pub fn sorts_from_conf(text: &str) -> Sorts {
    let mut out = Sorts::default();
    for mode in Mode::ALL {
        let (key, desc_key) = Sorts::keys(mode);
        let order = crate::view::last_conf_value(text, key, |v| orders(mode).iter().copied().find(|o| o.conf() == v.trim().to_ascii_lowercase()));
        let desc = crate::view::last_conf_value(text, desc_key, crate::view::parse_on_off).unwrap_or(false);
        out = out.with(mode, Sort { order: order.unwrap_or(orders(mode)[0]), desc });
    }
    out
}

/// The indices `0..n` ordered by `primary` (its natural direction; the other way round when `desc`), ties in index order
/// (the list's own order, A to Z for the apps, newest first for the files), so equal keys never shuffle.
fn ranked(n: usize, desc: bool, primary: impl Fn(usize, usize) -> Ordering) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..n).collect();
    idx.sort_by(|&a, &b| {
        let p = primary(a, b);
        (if desc { p.reverse() } else { p }).then(a.cmp(&b))
    });
    idx
}

/// The Apps grid's permutation for `sort` over `n` apps in A to Z order: `usage[i]` is app i's score (0 when unused),
/// `installed[i]` its .desktop file's mtime (Unix seconds; 0 when unknown).
pub fn order_apps(sort: Sort, usage: &[f64], installed: &[i64]) -> Vec<usize> {
    let n = usage.len().min(installed.len());
    match sort.order {
        Order::MostUsed => ranked(n, sort.desc, |a, b| usage[b].total_cmp(&usage[a])),
        Order::NewestInstalled => ranked(n, sort.desc, |a, b| installed[b].cmp(&installed[a])),
        // the list is already A to Z (data.rs `load_apps` / `app_sort_key`, the locale's collation)
        _ => ranked(n, sort.desc, |a, b| a.cmp(&b)),
    }
}

/// The recent files' permutation for `sort` over files listed newest first: `names` their display names, `when` the time
/// of their last use and `size` their size in bytes.
pub fn order_files(sort: Sort, names: &[&str], when: &[i64], size: &[u64]) -> Vec<usize> {
    let n = names.len().min(when.len()).min(size.len());
    match sort.order {
        Order::AToZ => {
            let keys: Vec<glib::CollationKey> = names.iter().map(|s| glib::CollationKey::from(*s)).collect();
            ranked(n, sort.desc, |a, b| keys[a].cmp(&keys[b]))
        }
        Order::Largest => ranked(n, sort.desc, |a, b| size[b].cmp(&size[a])),
        _ => ranked(n, sort.desc, |a, b| when[b].cmp(&when[a])),
    }
}

/// The result cards in `sort`: as the search ranked them (best match), or A to Z by their names; reversed when `desc`.
pub fn sort_hits(hits: &mut Vec<Hit>, sort: Sort) {
    let order = match sort.order {
        Order::AToZ => {
            let keys: Vec<glib::CollationKey> = hits.iter().map(|h| glib::CollationKey::from(h.name.as_str())).collect();
            ranked(hits.len(), sort.desc, |a, b| keys[a].cmp(&keys[b]))
        }
        _ if sort.desc => ranked(hits.len(), true, |a, b| a.cmp(&b)),
        _ => return,
    };
    let mut taken: Vec<Option<Hit>> = std::mem::take(hits).into_iter().map(Some).collect();
    *hits = order.into_iter().filter_map(|i| taken[i].take()).collect();
}

/// How much each application was used, from KDE's activity database (kactivitymanagerd's `ResourceScoreCache`: one row
/// per activity, agent and resource, `cachedScore` decaying with time): the scores of each `applications:<id>` resource
/// summed over the agents that reported it (Kickoff, KRunner, the task manager...) in the current activity and the global
/// ones, keyed by desktop id (`org.kde.dolphin.desktop`). With no current activity known, every activity counts. Reads
/// only.
pub fn usage_scores(conn: &Connection, activity: Option<&str>) -> rusqlite::Result<HashMap<String, f64>> {
    let mut statement = conn.prepare(
        "SELECT targettedResource, SUM(cachedScore) FROM ResourceScoreCache \
         WHERE targettedResource LIKE 'applications:%' AND (?1 IS NULL OR usedActivity IN (?1, ':global', ':any')) \
         GROUP BY targettedResource",
    )?;
    let rows = statement.query_map([activity], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<f64>>(1)?)))?;
    let mut out = HashMap::new();
    for row in rows {
        let (resource, score) = row?;
        if let Some(id) = resource.strip_prefix("applications:") {
            *out.entry(id.to_string()).or_insert(0.0) += score.unwrap_or(0.0);
        }
    }
    Ok(out)
}

/// The id separator of the menu's items (as menu.rs uses).
const SEP: char = '\u{1f}';

/// The sort menu of `mode` (the right emblem): a heading, one check item per order (the current one checked; Qt has
/// checkable items, not radio groups, in normandy-menu), a separator, and the two directions named by what they do
/// ("Newest first" / "Oldest first"), the current one checked.
pub fn menu_items(mode: Mode, sort: Sort) -> Vec<MenuItem> {
    let heading = match mode {
        Mode::Search => "Sort search results",
        Mode::Apps => "Sort applications",
        Mode::Files => "Sort recent files",
    };
    let mut items = vec![MenuItem::title(heading)];
    for o in orders(mode) {
        items.push(MenuItem::check(format!("sort{SEP}order{SEP}{}", o.conf()), o.title(), *o == sort.order));
    }
    items.push(MenuItem::separator());
    for desc in [false, true] {
        let text = sort.order.bar_text(desc);
        let label = text[..1].to_uppercase() + &text[1..];
        items.push(MenuItem::check(format!("sort{SEP}dir{SEP}{}", if desc { "desc" } else { "asc" }), &label, sort.desc == desc));
    }
    items
}

/// What a chosen item of `mode`'s sort menu sets (None: not one of its items).
pub fn menu_choice(mode: Mode, sort: Sort, id: &str) -> Option<Sort> {
    let mut parts = id.split(SEP);
    if parts.next() != Some("sort") {
        return None;
    }
    match (parts.next()?, parts.next()?) {
        ("order", word) => orders(mode).iter().copied().find(|o| o.conf() == word).map(|order| Sort { order, ..sort }),
        ("dir", "asc") => Some(Sort { desc: false, ..sort }),
        ("dir", "desc") => Some(Sort { desc: true, ..sort }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(order: Order, desc: bool) -> Sort {
        Sort { order, desc }
    }

    #[test]
    fn the_left_emblem_steps_through_each_tabs_orders_and_wraps() {
        let mut sorts = Sorts::default();
        assert_eq!(sorts.get(Mode::Apps).order, Order::AToZ, "today's orders by default");
        assert_eq!(sorts.get(Mode::Files).order, Order::Newest);
        assert_eq!(sorts.get(Mode::Search).order, Order::BestMatch);
        let mut seen = Vec::new();
        for _ in 0..4 {
            sorts = sorts.next(Mode::Apps);
            seen.push(sorts.apps.order);
        }
        assert_eq!(seen, [Order::MostUsed, Order::NewestInstalled, Order::AToZ, Order::MostUsed]);
        assert_eq!(sorts.files, Sorts::default().files, "the other tabs keep theirs");
        let reversed = Sorts::default().with(Mode::Files, s(Order::Newest, true)).next(Mode::Files);
        assert_eq!(reversed.files, s(Order::AToZ, true), "the direction is kept");
        assert_eq!(Sorts::default().next(Mode::Search).next(Mode::Search).results.order, Order::BestMatch);
    }

    #[test]
    fn the_bar_says_the_order() {
        assert_eq!(s(Order::AToZ, false).bar_text(), "A to Z");
        assert_eq!(s(Order::MostUsed, false).bar_text(), "most used first");
        assert_eq!(s(Order::NewestInstalled, false).bar_text(), "newest first");
        assert_eq!(s(Order::Newest, false).bar_text(), "newest first");
        assert_eq!(s(Order::Largest, false).bar_text(), "largest first");
        assert_eq!(s(Order::BestMatch, false).bar_text(), "best match first");
        assert_eq!(s(Order::AToZ, true).bar_text(), "Z to A");
        assert_eq!(s(Order::Largest, true).bar_text(), "smallest first");
    }

    #[test]
    fn the_orders_are_read_and_written_in_launcher_conf() {
        assert_eq!(sorts_from_conf(""), Sorts::default());
        let conf = "width = 900\nsort_apps = most-used\nsort_desc_apps = on\nsort_files = largest\nsort_results = a-z\n";
        let sorts = sorts_from_conf(conf);
        assert_eq!(sorts.apps, s(Order::MostUsed, true));
        assert_eq!(sorts.files, s(Order::Largest, false));
        assert_eq!(sorts.results, s(Order::AToZ, false));
        assert_eq!(sorts_from_conf("sort_files = most-used\n").files, s(Order::Newest, false), "an order the tab does not offer");
        assert_eq!(sorts_from_conf("sort_apps = nonsense\nsort_desc_apps = maybe\n").apps, Sorts::default().apps);
        assert_eq!(sorts_from_conf("sort_apps = Newest-Installed\n").apps.order, Order::NewestInstalled, "case-insensitive");
        for mode in Mode::ALL {
            for o in orders(mode) {
                let (key, desc_key) = Sorts::keys(mode);
                let text = format!("{key} = {}\n{desc_key} = on\n", o.conf());
                assert_eq!(sorts_from_conf(&text).get(mode), s(*o, true), "{mode:?} {o:?} round-trips");
            }
        }
    }

    #[test]
    fn apps_most_used_and_newest_installed_with_ties_in_a_to_z_order() {
        // apps 0..4 are in A to Z order
        let usage = [0.0, 12.5, 0.0, 40.0, 12.5];
        let installed = [100, 300, 200, 300, 50];
        assert_eq!(order_apps(s(Order::AToZ, false), &usage, &installed), [0, 1, 2, 3, 4]);
        assert_eq!(order_apps(s(Order::AToZ, true), &usage, &installed), [4, 3, 2, 1, 0], "Z to A");
        assert_eq!(order_apps(s(Order::MostUsed, false), &usage, &installed), [3, 1, 4, 0, 2], "ties stay A to Z");
        assert_eq!(order_apps(s(Order::MostUsed, true), &usage, &installed), [0, 2, 1, 4, 3], "least used first, ties still A to Z");
        assert_eq!(order_apps(s(Order::NewestInstalled, false), &usage, &installed), [1, 3, 2, 0, 4]);
        assert_eq!(order_apps(s(Order::NewestInstalled, true), &usage, &installed), [4, 0, 2, 1, 3]);
    }

    #[test]
    fn files_newest_a_to_z_and_largest() {
        // listed newest first, as data.rs reads them
        let names = ["zeta.txt", "Alpha.png", "beta.pdf"];
        let when = [300, 200, 100];
        let size = [10, 5000, 700];
        assert_eq!(order_files(s(Order::Newest, false), &names, &when, &size), [0, 1, 2]);
        assert_eq!(order_files(s(Order::Newest, true), &names, &when, &size), [2, 1, 0], "oldest first");
        assert_eq!(order_files(s(Order::AToZ, false), &names, &when, &size), [1, 2, 0], "the locale's collation: case does not split A and b");
        assert_eq!(order_files(s(Order::Largest, false), &names, &when, &size), [1, 2, 0]);
        assert_eq!(order_files(s(Order::Largest, true), &names, &when, &size), [0, 2, 1]);
    }

    fn hit(name: &str) -> Hit {
        Hit {
            key: name.into(),
            name: name.into(),
            category: String::new(),
            subtext: String::new(),
            icon: None,
            icon_key: String::new(),
            relevance: 0.0,
            source: crate::search::HitSource::Command { commandline: String::new(), app_id: String::new() },
        }
    }

    #[test]
    fn results_best_match_or_a_to_z() {
        let names = |h: &[Hit]| h.iter().map(|h| h.name.clone()).collect::<Vec<_>>();
        // (lower-case names: the test process never calls setlocale, so the collation is the C locale's, bytewise; the
        // launcher runs in the user's locale, which GTK sets up)
        let mut hits = vec![hit("roadmap.md"), hit("rust"), hit("ark")];
        sort_hits(&mut hits, s(Order::BestMatch, false));
        assert_eq!(names(&hits), ["roadmap.md", "rust", "ark"], "best match: the search's own order");
        sort_hits(&mut hits, s(Order::AToZ, false));
        assert_eq!(names(&hits), ["ark", "roadmap.md", "rust"]);
        sort_hits(&mut hits, s(Order::AToZ, true));
        assert_eq!(names(&hits), ["rust", "roadmap.md", "ark"]);
        let mut best = vec![hit("a"), hit("b"), hit("c")];
        sort_hits(&mut best, s(Order::BestMatch, true));
        assert_eq!(names(&best), ["c", "b", "a"], "best match last");
    }

    /// The most-used scores from a fixture database with kactivitymanagerd's real `ResourceScoreCache` schema (read with
    /// `sqlite3 -readonly` from ~/.local/share/kactivitymanagerd/resources/database on 2026-11-22), written to
    /// scratch/launcher-features/ by the test and opened READ-ONLY, as the launcher opens the real one.
    #[test]
    fn most_used_comes_from_the_activity_database() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/launcher-features");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fixture-activity.db");
        {
            let w = Connection::open(&path).unwrap();
            // the test's own fixture from an earlier run is emptied, not deleted
            w.execute_batch(
                "DROP TABLE IF EXISTS ResourceScoreCache;
                 CREATE TABLE ResourceScoreCache (usedActivity TEXT, initiatingAgent TEXT, targettedResource TEXT, scoreType INTEGER, cachedScore FLOAT, firstUpdate INTEGER, lastUpdate INTEGER, PRIMARY KEY(usedActivity, initiatingAgent, targettedResource));
                 INSERT INTO ResourceScoreCache VALUES ('ACT', 'org.kde.plasma.kicker', 'applications:firefox.desktop', 0, 20.0, 1, 2);
                 INSERT INTO ResourceScoreCache VALUES ('ACT', 'org.kde.krunner', 'applications:firefox.desktop', 0, 5.0, 1, 2);
                 INSERT INTO ResourceScoreCache VALUES ('ACT', 'org.kde.libtaskmanager', 'applications:org.kde.dolphin.desktop', 0, 30.0, 1, 2);
                 INSERT INTO ResourceScoreCache VALUES (':global', 'org.kde.plasma.kicker', 'applications:org.kde.konsole.desktop', 0, 7.0, 1, 2);
                 INSERT INTO ResourceScoreCache VALUES ('OTHER', 'org.kde.plasma.kicker', 'applications:steam.desktop', 0, 99.0, 1, 2);
                 INSERT INTO ResourceScoreCache VALUES ('ACT', 'org.kde.dolphin', 'file:///home/x/notes.txt', 0, 50.0, 1, 2);",
            )
            .unwrap();
        }
        let conn = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let scores = usage_scores(&conn, Some("ACT")).unwrap();
        assert_eq!(scores.get("firefox.desktop"), Some(&25.0), "summed over the agents");
        assert_eq!(scores.get("org.kde.dolphin.desktop"), Some(&30.0));
        assert_eq!(scores.get("org.kde.konsole.desktop"), Some(&7.0), "the global activity counts");
        assert_eq!(scores.get("steam.desktop"), None, "another activity does not");
        assert_eq!(scores.len(), 3, "files are not applications");
        let any = usage_scores(&conn, None).unwrap();
        assert_eq!(any.get("steam.desktop"), Some(&99.0), "no current activity known: all of them");
        assert!(conn.execute("DELETE FROM ResourceScoreCache", []).is_err(), "opened read-only");
        // the grid's order from them (apps in A to Z order: dolphin, firefox, konsole, steam)
        let ids = ["org.kde.dolphin.desktop", "firefox.desktop", "org.kde.konsole.desktop", "steam.desktop"];
        let usage: Vec<f64> = ids.iter().map(|id| scores.get(*id).copied().unwrap_or(0.0)).collect();
        assert_eq!(order_apps(s(Order::MostUsed, false), &usage, &[0; 4]), [0, 1, 2, 3]);
    }

    /// Newest installed from real file times: fixture .desktop files in scratch/launcher-features/ with set modification
    /// times, read back the way data.rs reads them (`data::installed_time`).
    #[test]
    fn newest_installed_comes_from_the_desktop_files_times() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/launcher-features/fixture-apps");
        std::fs::create_dir_all(&dir).unwrap();
        let epoch = std::time::UNIX_EPOCH;
        let mut installed = Vec::new();
        for (name, secs) in [("a.desktop", 1_700_000_000u64), ("b.desktop", 1_760_000_000), ("c.desktop", 1_730_000_000)] {
            let path = dir.join(name);
            let f = std::fs::File::create(&path).unwrap();
            f.set_modified(epoch + std::time::Duration::from_secs(secs)).unwrap();
            drop(f);
            installed.push(crate::data::installed_time(&path));
        }
        assert_eq!(installed, [1_700_000_000, 1_760_000_000, 1_730_000_000]);
        assert_eq!(crate::data::installed_time(&dir.join("missing.desktop")), 0, "unknown: 0, so it sorts as the oldest");
        assert_eq!(order_apps(s(Order::NewestInstalled, false), &[0.0; 3], &installed), [1, 2, 0]);
    }

    #[test]
    fn the_sort_menu_checks_the_current_order_and_direction() {
        let items = menu_items(Mode::Files, s(Order::Largest, false));
        let labels: Vec<(&str, Option<bool>)> = items.iter().map(|i| (i.label.as_str(), i.checked)).collect();
        assert_eq!(
            labels,
            [
                ("Sort recent files", None),
                ("Newest", Some(false)),
                ("A to Z", Some(false)),
                ("Largest", Some(true)),
                ("", None),
                ("Largest first", Some(true)),
                ("Smallest first", Some(false)),
            ]
        );
        let apps = menu_items(Mode::Apps, s(Order::AToZ, true));
        assert_eq!(apps.iter().filter(|i| i.checked == Some(true)).map(|i| i.label.as_str()).collect::<Vec<_>>(), ["A to Z", "Z to A"]);
        // what each item sets
        let sort = s(Order::AToZ, false);
        for item in &apps {
            if item.checked.is_some() {
                assert!(menu_choice(Mode::Apps, sort, &item.id).is_some(), "{} is understood", item.label);
            }
        }
        assert_eq!(menu_choice(Mode::Apps, sort, &apps[2].id), Some(s(Order::MostUsed, false)));
        assert_eq!(menu_choice(Mode::Apps, sort, &apps.last().unwrap().id), Some(s(Order::AToZ, true)));
        assert_eq!(menu_choice(Mode::Apps, sort, "sort\u{1f}order\u{1f}largest"), None, "not an Apps order");
        assert_eq!(menu_choice(Mode::Apps, sort, "fav-add\u{1f}x"), None);
    }
}
