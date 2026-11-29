//! Search: what the title plate's text finds. Applications are matched in memory (instantly, on every key); files come
//! from Amalgam Search over its Unix socket (the "Amalgam Search over its Unix socket" section below). KRunner's
//! runners below are only a fallback now (launcher.conf `krunner = fallback`, off by default). They are KRunner's
//! out-of-process D-Bus runners (interface `org.kde.krunner1`: `Match(s) -> a(sssida{sv})`,
//! `Run(ss)`, `SetActivationToken(s)`), found by reading the runners' .desktop files in `krunner/dbusplugins` of the data
//! directories and honouring `~/.config/krunnerrc` (a runner switched off there is not asked). Amalgam Search registers
//! itself the same way and is the file source; Baloo is only asked when krunnerrc does not disable it.
//!
//! Nothing here blocks: the runners are called with GIO's asynchronous D-Bus calls (a timeout each), after a short debounce,
//! and every reply carries the generation of the query it answers, so a late reply of an older query is ignored.
//! The pure parts (parsing, ranking, merging, the generation counter, the keyboard logic) are unit-tested.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use gtk::gio::{self, prelude::*};
use gtk::{gdk, glib};

use crate::data::{Data, Launch};

/// Search starts at this many characters (a runner may ask for more: `RunnerSpec::min_letters`).
pub const MIN_QUERY: usize = 2;
/// How long typing must pause before the runners are asked (apps are matched at once).
pub const DEBOUNCE_MS: u64 = 70;
/// How long one runner may take to answer (Amalgam's first answer after a long idle takes about 200 ms).
pub const RUNNER_TIMEOUT_MS: i32 = 400;
/// At most this many hits are taken from one runner / from the applications.
pub const MAX_PER_RUNNER: usize = 20;
pub const MAX_APPS: usize = 12;
/// Key events this soon after a show are ignored (the Meta+Space of the shortcut can still be arriving).
pub const IGNORE_KEYS_MS: u128 = 150;
pub const KRUNNER_IFACE: &str = "org.kde.krunner1";

// ---------------------------------------------------------------------------------------------------------------
// The runners

/// One D-Bus runner as its .desktop file describes it.
#[derive(Clone, Debug, PartialEq)]
pub struct RunnerSpec {
    /// X-KDE-PluginInfo-Name: also the key of krunnerrc's `[Plugins]` switch (`<id>Enabled`).
    pub id: String,
    /// The (unlocalised) Name: the category of its hits when they name none.
    pub title: String,
    /// The bus name; it may end with `*` (a wildcard: browser integration names itself `...browser_integration.<pid>`).
    pub service: String,
    pub path: String,
    pub min_letters: usize,
    pub enabled_by_default: bool,
}

impl RunnerSpec {
    pub fn is_wildcard(&self) -> bool {
        self.service.ends_with('*')
    }

    /// Whether this runner is a file source (its hits are files / folders, and the Files mode asks only these).
    pub fn is_file_source(&self) -> bool {
        matches!(self.id.as_str(), "amalgam-search" | "baloosearch")
    }
}

/// A runner from the text of its .desktop file; None when it is not a D-Bus runner or lacks its bus name / path / id.
/// Only the plain keys count: a localised one (`Name[de]`) is skipped.
pub fn parse_runner(text: &str) -> Option<RunnerSpec> {
    let mut in_entry = false;
    let (mut id, mut title, mut service, mut path, mut api) = (None, None, None, None, None);
    let (mut min_letters, mut enabled_by_default) = (0usize, true);
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim().to_string();
        match key.trim() {
            "X-KDE-PluginInfo-Name" => id = Some(value),
            "Name" => title = Some(value),
            "X-Plasma-DBusRunner-Service" => service = Some(value),
            "X-Plasma-DBusRunner-Path" => path = Some(value),
            "X-Plasma-API" => api = Some(value),
            "X-Plasma-Runner-Min-Letter-Count" => min_letters = value.parse().unwrap_or(0),
            "X-KDE-PluginInfo-EnabledByDefault" => enabled_by_default = value != "false",
            _ => {}
        }
    }
    if !api?.starts_with("DBus") {
        return None;
    }
    let id = id.filter(|s| !s.is_empty())?;
    Some(RunnerSpec {
        title: title.filter(|s| !s.is_empty()).unwrap_or_else(|| id.clone()),
        id,
        service: service.filter(|s| !s.is_empty())?,
        path: path.filter(|s| !s.is_empty())?,
        min_letters,
        enabled_by_default,
    })
}

/// Whether krunnerrc switches the runner `id` on: its `[Plugins]` line `<id>Enabled=true|false` wins, else `default`.
pub fn runner_enabled(krunnerrc: &str, id: &str, default: bool) -> bool {
    let wanted = format!("{id}Enabled");
    let mut in_plugins = false;
    let mut found = None;
    for line in krunnerrc.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_plugins = line == "[Plugins]";
        } else if in_plugins {
            if let Some((key, value)) = line.split_once('=') {
                if key.trim() == wanted {
                    found = Some(value.trim().eq_ignore_ascii_case("true"));
                }
            }
        }
    }
    found.unwrap_or(default)
}

/// The enabled runners, in the order they are asked and shown: file sources first, then by id. A runner file in the user's
/// data directory hides a system one of the same file name.
pub fn discover_runners() -> Vec<RunnerSpec> {
    let mut dirs = vec![glib::user_data_dir()];
    dirs.extend(glib::system_data_dirs());
    let rc = std::fs::read_to_string(glib::user_config_dir().join("krunnerrc")).unwrap_or_default();
    let mut seen: HashSet<std::ffi::OsString> = HashSet::new();
    let mut found: Vec<RunnerSpec> = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir.join("krunner/dbusplugins")) else { continue };
        let mut files: Vec<_> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "desktop")).collect();
        files.sort();
        for file in files {
            let Some(name) = file.file_name().map(|n| n.to_os_string()) else { continue };
            if !seen.insert(name) {
                continue;
            }
            let Some(spec) = std::fs::read_to_string(&file).ok().and_then(|t| parse_runner(&t)) else { continue };
            if runner_enabled(&rc, &spec.id, spec.enabled_by_default) {
                found.push(spec);
            } else {
                eprintln!("normandy-launcher: runner {} is switched off in krunnerrc; not asked", spec.id);
            }
        }
    }
    found.sort_by(|a, b| b.is_file_source().cmp(&a.is_file_source()).then_with(|| a.id.cmp(&b.id)));
    found
}

/// The bus names a wildcard `pattern` (`prefix*`) stands for among `names` (unique `:1.23` names never match).
pub fn expand_wildcard(pattern: &str, names: &[String]) -> Vec<String> {
    let prefix = pattern.trim_end_matches('*');
    names.iter().filter(|n| !n.starts_with(':') && n.starts_with(prefix)).cloned().collect()
}

/// The runners to ask for `query` (their order numbers kept): none under `MIN_QUERY` characters; a runner wanting more
/// letters waits; the Files mode asks only the file sources; Apps asks none.
pub fn plan_runners(runners: &[RunnerSpec], mode: crate::layout::Mode, query: &str) -> Vec<(usize, RunnerSpec)> {
    use crate::layout::Mode;
    let n = query.trim().chars().count();
    if n < MIN_QUERY || mode == Mode::Apps {
        return Vec::new();
    }
    runners
        .iter()
        .cloned()
        .enumerate()
        .filter(|(_, r)| n >= r.min_letters && (mode == Mode::Search || r.is_file_source()))
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// The hits

/// What running a hit does.
#[derive(Clone)]
pub enum HitSource {
    /// An installed application, launched like a tile.
    App(gio::AppInfo),
    /// A match of a runner: `Run(id, action)` on its service. `files`: the runner is a file source (it can show the file in
    /// its folder).
    Runner { service: String, path: String, id: String, files: bool },
    /// A jump-list action of an application: its Exec line is run through GIO.
    Command { commandline: String, app_id: String },
    /// A file or folder from Amalgam's socket: opened with its default handler, shown in its folder with Shift+Enter.
    /// `path` holds the raw bytes (Linux names need not be UTF-8); `ranges` are the matched parts of the hit's NAME as
    /// byte ranges of the displayed `Hit::name` (see `display_name`), for the highlight.
    File { path: std::path::PathBuf, folder: bool, ranges: Vec<(usize, usize)> },
}

/// One result card.
#[derive(Clone)]
pub struct Hit {
    /// What identifies the thing (its URL, or the app / runner id): the merge keeps one hit per key.
    pub key: String,
    pub name: String,
    /// Top-left of the card: Application / File / Folder, or the runner's own category.
    pub category: String,
    /// Bottom-right of the card (a folder path, a URL...).
    pub subtext: String,
    pub icon: Option<gio::Icon>,
    pub icon_key: String,
    pub relevance: f64,
    pub source: HitSource,
}

impl Hit {
    /// Whether "Open Containing Folder" exists for this hit.
    pub fn can_show_in_folder(&self) -> bool {
        matches!(self.source, HitSource::Runner { files: true, .. } | HitSource::File { .. })
    }

    /// The matched ranges of the name to highlight (byte ranges of `name`; none for hits that carry none).
    pub fn highlight(&self) -> &[(usize, usize)] {
        match &self.source {
            HitSource::File { ranges, .. } => ranges,
            _ => &[],
        }
    }
}

/// The key of a match: its first URL without a trailing slash, else the runner's service and the match id.
pub fn url_key(urls: &[String], service: &str, id: &str) -> String {
    match urls.first() {
        Some(u) if !u.is_empty() => u.trim_end_matches('/').to_string(),
        _ if id.contains("://") => id.trim_end_matches('/').to_string(),
        _ => format!("{service}:{id}"),
    }
}

/// The top-left text of a hit: File / Folder for a file source (by its icon name), else the runner's category property,
/// else the runner's title.
pub fn category_of(files: bool, icon_name: &str, property: &str, title: &str) -> String {
    if files {
        let folder = icon_name.starts_with("folder") || icon_name.starts_with("inode-directory");
        return if folder { "Folder" } else { "File" }.to_string();
    }
    if !property.is_empty() { property.to_string() } else { title.to_string() }
}

/// A GIO icon for an icon name or an absolute path (the generic file icon follows a named one the theme lacks).
pub fn icon_from_name(name: &str) -> gio::Icon {
    if name.starts_with('/') {
        gio::FileIcon::new(&gio::File::for_path(name)).upcast()
    } else if name.is_empty() {
        gio::ThemedIcon::new("text-x-generic").upcast()
    } else {
        gio::ThemedIcon::from_names(&[name, "text-x-generic"]).upcast()
    }
}

fn icon_key(icon: &Option<gio::Icon>) -> String {
    icon.as_ref().and_then(IconExt::to_string).map(|s| s.to_string()).unwrap_or_default()
}

type RawMatch = (String, String, String, i32, f64, HashMap<String, glib::Variant>);

/// The hits of a `Match` reply `(a(sssida{sv}))` from the bus name `service` of runner `spec`.
pub fn parse_matches(reply: &glib::Variant, spec: &RunnerSpec, service: &str) -> Vec<Hit> {
    let Some((raw,)) = reply.get::<(Vec<RawMatch>,)>() else { return Vec::new() };
    raw.into_iter()
        .take(MAX_PER_RUNNER)
        .map(|(id, text, icon_name, _kind, relevance, props)| {
            let urls = props.get("urls").and_then(|v| v.get::<Vec<String>>()).unwrap_or_default();
            let text_prop = |k: &str| props.get(k).and_then(|v| v.get::<String>()).unwrap_or_default();
            let (subtext, category) = (text_prop("subtext"), text_prop("category"));
            let icon = Some(icon_from_name(&icon_name));
            Hit {
                key: url_key(&urls, service, &id),
                category: category_of(spec.is_file_source(), &icon_name, &category, &spec.title),
                name: text,
                subtext,
                icon_key: icon_key(&icon),
                icon,
                relevance,
                source: HitSource::Runner { service: service.to_string(), path: spec.path.clone(), id, files: spec.is_file_source() },
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// Applications (the behaviour of KRunner's services runner, written afresh)

/// The texts of one application a query is matched against.
pub struct AppFields<'a> {
    pub name: &'a str,
    /// The untranslated `Name`.
    pub name_plain: &'a str,
    pub generic: &'a str,
    pub keywords: &'a [String],
    pub categories: &'a [String],
}

/// How an application matched: a tier (0 low: categories / actions, 1 middle: fields, 2 high: the exact name) and a score
/// inside it. Compared tier first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AppMatch {
    pub tier: u8,
    pub score: f64,
}

impl AppMatch {
    /// One number that sorts like (tier, score): the tier in the thousands.
    pub fn relevance(self) -> f64 {
        self.tier as f64 * 1.0e12 + self.score
    }
}

/// The Levenshtein distance of two strings.
fn levenshtein(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push((prev[j] + usize::from(ca != cb)).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Where `word` occurs in `field`, allowing one edit (a typo) when the word has 3 or more characters: the edits (0 or 1),
/// the length of the part matched and its start.
fn fuzzy(word: &[char], field: &[char]) -> Option<(usize, usize, usize)> {
    let n = word.len();
    if n == 0 {
        return None;
    }
    if let Some(p) = field.windows(n).position(|w| w == word) {
        return Some((0, n, p));
    }
    if n < 3 {
        return None;
    }
    for start in 0..field.len() {
        for len in [n, n - 1, n + 1] {
            if start + len <= field.len() && levenshtein(word, &field[start..start + len]) == 1 {
                return Some((1, len, start));
            }
        }
    }
    None
}

/// A word against one field: (score, matched without edits, matched at the field's start). The score is the closeness
/// (fewer edits are better), plus 4 when perfect, 3 when the match is as long as the word, 2 at the start, plus the
/// Levenshtein similarity of the word and the whole field.
fn word_score(word: &[char], field: &[char]) -> Option<(f64, bool, bool)> {
    let (edits, len, pos) = fuzzy(word, field)?;
    let n = word.len() as f64;
    let mut score = (1.0 - edits as f64 / n) * 10.0;
    if edits == 0 {
        score += 4.0;
    }
    if len >= word.len() {
        score += 3.0;
    }
    if pos == 0 {
        score += 2.0;
    }
    score += (1.0 - levenshtein(word, field) as f64 / word.len().max(field.len()) as f64) * 10.0;
    Some((score, edits == 0, pos == 0))
}

/// A field's contribution: every word must match inside it, else nothing. 110 x weight when a word starts the field, 100 x
/// weight when a word matched perfectly, plus the words' scores x weight.
fn field_total(words: &[Vec<char>], text: &str, weight: f64) -> Option<f64> {
    let field: Vec<char> = text.to_lowercase().chars().collect();
    let (mut sum, mut starts, mut perfect) = (0.0, false, false);
    for w in words {
        let (s, p, st) = word_score(w, &field)?;
        sum += s;
        perfect |= p;
        starts |= st;
    }
    Some((if starts { 110.0 } else { 0.0 } * weight) + (if perfect { 100.0 } else { 0.0 } * weight) + sum * weight)
}

/// The keywords field is strict: for every word some keyword must start with it (and so contain all of it).
fn keywords_total(words: &[Vec<char>], keywords: &[String], weight: f64) -> Option<f64> {
    let (mut sum, mut starts, mut perfect) = (0.0, false, false);
    for w in words {
        let best = keywords
            .iter()
            .map(|k| k.to_lowercase().chars().collect::<Vec<char>>())
            .filter(|k| k.starts_with(w))
            .filter_map(|k| word_score(w, &k))
            .max_by(|a, b| a.0.total_cmp(&b.0))?;
        sum += best.0;
        perfect |= best.1;
        starts |= best.2;
    }
    Some((if starts { 110.0 } else { 0.0 } * weight) + (if perfect { 100.0 } else { 0.0 } * weight) + sum * weight)
}

/// How well `query` matches an application (None: not at all). The whole name equal to the query is the top tier. Else
/// every query word must match within a field for that field to count (name 100, untranslated name 75, generic name 50,
/// keywords 25), and the score is the fields' total over their number. Else, from 5 characters on, every word being part of
/// a category (0.4, 0.6 when a category is the query, +0.04).
pub fn score_app(query: &str, f: &AppFields) -> Option<AppMatch> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    if f.name.to_lowercase() == q {
        return Some(AppMatch { tier: 2, score: 1.0e9 });
    }
    let words: Vec<Vec<char>> = q.split_whitespace().map(|w| w.chars().collect()).collect();
    let mut contributions: Vec<f64> = Vec::new();
    contributions.extend(field_total(&words, f.name, 100.0));
    if !f.name_plain.is_empty() {
        contributions.extend(field_total(&words, f.name_plain, 75.0));
    }
    if !f.generic.is_empty() {
        contributions.extend(field_total(&words, f.generic, 50.0));
    }
    contributions.extend(keywords_total(&words, f.keywords, 25.0));
    if !contributions.is_empty() {
        return Some(AppMatch { tier: 1, score: contributions.iter().sum::<f64>() / contributions.len() as f64 });
    }
    if q.chars().count() >= 5 {
        let cats: Vec<String> = f.categories.iter().map(|c| c.to_lowercase()).collect();
        if q.split_whitespace().all(|w| cats.iter().any(|c| c.contains(w))) {
            let base = if cats.iter().any(|c| *c == q) { 0.6 } else { 0.4 };
            return Some(AppMatch { tier: 0, score: base + 0.04 });
        }
    }
    None
}

/// How a jump-list action's name matches `query` (from 3 characters on): inside it 0.5, +0.05 at its start, equal 0.65 and
/// the top tier.
pub fn score_action(query: &str, action: &str) -> Option<AppMatch> {
    let q = query.trim().to_lowercase();
    if q.chars().count() < 3 {
        return None;
    }
    let a = action.to_lowercase();
    if a == q {
        Some(AppMatch { tier: 2, score: 0.65 })
    } else if a.starts_with(&q) {
        Some(AppMatch { tier: 0, score: 0.55 })
    } else if a.contains(&q) {
        Some(AppMatch { tier: 0, score: 0.5 })
    } else {
        None
    }
}

/// One thing the applications offer for a query: the application (index into the data's list), or one of its actions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AppItem {
    App(usize),
    Action { app: usize, action: usize },
}

fn app_fields(e: &crate::data::Entry) -> AppFields<'_> {
    AppFields { name: &e.name, name_plain: &e.text.name_plain, generic: &e.text.generic, keywords: &e.text.keywords, categories: &e.text.categories }
}

/// The data's applications (and, with `actions`, their jump-list actions) matching `query`, best first (ties by name). An
/// application whose Exec line was already seen (a better-ranked twin) is left out.
pub fn rank_items(query: &str, data: &Data, actions: bool) -> Vec<(AppItem, AppMatch)> {
    let mut found: Vec<(AppItem, AppMatch)> = Vec::new();
    for (i, e) in data.apps.iter().enumerate() {
        if !matches!(e.launch, Launch::App(_)) {
            continue;
        }
        if let Some(m) = score_app(query, &app_fields(e)) {
            found.push((AppItem::App(i), m));
        }
        if actions {
            for (a, (name, _)) in e.text.actions.iter().enumerate() {
                if let Some(m) = score_action(query, name) {
                    found.push((AppItem::Action { app: i, action: a }, m));
                }
            }
        }
    }
    let name_of = |it: &AppItem| match it {
        AppItem::App(i) | AppItem::Action { app: i, .. } => data.apps[*i].name.to_lowercase(),
    };
    found.sort_by(|a, b| b.1.tier.cmp(&a.1.tier).then_with(|| b.1.score.total_cmp(&a.1.score)).then_with(|| name_of(&a.0).cmp(&name_of(&b.0))));
    let mut seen: HashSet<String> = HashSet::new();
    found.retain(|(item, _)| match item {
        AppItem::App(i) => {
            let c = &data.apps[*i].text.commandline;
            c.is_empty() || seen.insert(c.clone())
        }
        AppItem::Action { .. } => true,
    });
    found
}

// --- the Apps tab's matcher: Exact | Fuzzy | Both ------------------------------------------------------------------
// ONE narrow seam (`match_apps`): the Apps tab asks only it, and gets indices, scores and the name's matched byte ranges.
// Amalgam is to learn app search (owner, 2026-11-22); this function is then the one place a `search_apps` socket call
// replaces, without touching the drawing, the highlight, the sorting or the keys.

/// One application the Apps tab's matcher found.
#[derive(Clone, Debug, PartialEq)]
pub struct AppHit {
    /// Index into `Data::apps`.
    pub index: usize,
    /// Higher is better (only comparable within one call).
    pub score: f64,
    /// `[start, end)` byte ranges of the app's NAME that matched (sorted, merged; on character boundaries).
    pub ranges: Vec<(usize, usize)>,
}

/// The name's characters with their byte offsets, each lower-cased to one character (so positions stay those of the
/// original name, whatever lower-casing does to the byte lengths).
fn lowered(text: &str) -> Vec<(usize, char, usize)> {
    text.char_indices().map(|(i, c)| (i, c.to_lowercase().next().unwrap_or(c), c.len_utf8())).collect()
}

/// Sorted, merged byte ranges.
fn merge_ranges(mut ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    ranges.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (a, b) in ranges {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// Where each word of `query` first occurs in `name` (case-insensitive), as byte ranges of `name`: the highlight of an
/// Exact match. A word that matched another field (keywords, generic name) or only with a typo has no range.
pub fn word_ranges(query: &str, name: &str) -> Vec<(usize, usize)> {
    let chars = lowered(name);
    let mut out = Vec::new();
    for word in query.split_whitespace() {
        let w: Vec<char> = word.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
        if w.is_empty() || w.len() > chars.len() {
            continue;
        }
        if let Some(p) = chars.windows(w.len()).position(|win| win.iter().map(|c| c.1).eq(w.iter().copied())) {
            let last = chars[p + w.len() - 1];
            out.push((chars[p].0, last.0 + last.2));
        }
    }
    merge_ranges(out)
}

/// Whether the character at `i` starts a word: the first one, one after a non-alphanumeric character, or an upper-case
/// letter after a lower-case one (`VirtualBox`).
fn word_start(text: &[char], i: usize) -> bool {
    i == 0 || !text[i - 1].is_alphanumeric() || (text[i].is_uppercase() && text[i - 1].is_lowercase())
}

/// Fuzzy = the query's letters IN ORDER somewhere in `text` (a subsequence; spaces in the query are ignored,
/// case-insensitive). None when they are not all there. The score rewards what people mean: 1 per letter, +2 for a letter
/// right after the previous one (a run), +3 for a letter that starts a word; a little off for every letter skipped
/// between two matches (0.05) and for a late start (0.02 per character). Of all the ways the letters can be placed, the
/// best scoring one is found (dynamic programming: for each query letter and each place in the text, the best score of
/// the letters so far ending there; linear in the text per letter, because the gap penalty is linear). Returns (score,
/// matched byte ranges of `text`).
pub fn subsequence(query: &str, text: &str) -> Option<(f64, Vec<(usize, usize)>)> {
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
    let low = lowered(text);
    let (m, n) = (q.len(), low.len());
    if m == 0 || m > n {
        return None;
    }
    let orig: Vec<char> = text.chars().collect();
    const GAP: f64 = 0.05;
    let bonus = |j: usize| 1.0 + if word_start(&orig, j) { 3.0 } else { 0.0 };
    // best[i][j]: the best score of q[..=i] with q[i] on text[j]; from[i][j]: where q[i - 1] then was
    let mut best = vec![vec![f64::NEG_INFINITY; n]; m];
    let mut from = vec![vec![0usize; n]; m];
    for j in 0..n {
        if low[j].1 == q[0] {
            best[0][j] = bonus(j) - 0.02 * j as f64;
        }
    }
    for i in 1..m {
        // the best `best[i - 1][k] + GAP * k` over k <= j - 2 (a jump over j - k - 1 letters costs GAP each)
        let mut run: (f64, usize) = (f64::NEG_INFINITY, 0);
        for j in 1..n {
            if j >= 2 {
                let v = best[i - 1][j - 2] + GAP * (j - 2) as f64;
                if v > run.0 {
                    run = (v, j - 2);
                }
            }
            if low[j].1 != q[i] {
                continue;
            }
            let (adjacent, gap) = (best[i - 1][j - 1] + 2.0, run.0 - GAP * (j - 1) as f64);
            let (score, k) = if adjacent >= gap { (adjacent, j - 1) } else { (gap, run.1) };
            if score > f64::NEG_INFINITY {
                best[i][j] = score + bonus(j);
                from[i][j] = k;
            }
        }
    }
    let (mut j, score) = best[m - 1].iter().copied().enumerate().filter(|(_, s)| s.is_finite()).fold((0, f64::NEG_INFINITY), |a, b| if b.1 > a.1 { b } else { a });
    if !score.is_finite() {
        return None;
    }
    let mut picked = vec![j; m];
    for i in (1..m).rev() {
        j = from[i][j];
        picked[i - 1] = j;
    }
    let ranges = merge_ranges(picked.iter().map(|&p| (low[p].0, low[p].0 + low[p].2)).collect());
    Some((score, ranges))
}

/// The Apps tab's matches for `query` in `mode`, best first:
/// * Exact: today's matching (KRunner's services scoring, `rank_items`: name, word starts, substrings, keywords, one typo),
///   the name's occurrences of the query words highlighted;
/// * Fuzzy: the letters in order (`subsequence`) in the name, by its score, ties in the list's (A to Z) order;
/// * Both: the Exact matches first (in their order), then the Fuzzy-only ones.
///
/// Like `rank_items`, only real applications count and a twin with the same Exec line is left out.
pub fn match_apps(query: &str, mode: AmsMode, data: &Data) -> Vec<AppHit> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    let exact = || -> Vec<AppHit> {
        rank_items(query, data, false)
            .into_iter()
            .filter_map(|(it, m)| match it {
                AppItem::App(i) => Some(AppHit { index: i, score: m.relevance(), ranges: word_ranges(query, &data.apps[i].name) }),
                AppItem::Action { .. } => None,
            })
            .collect()
    };
    let fuzzy = || -> Vec<AppHit> {
        let mut found: Vec<AppHit> = data
            .apps
            .iter()
            .enumerate()
            .filter(|(_, e)| matches!(e.launch, Launch::App(_)))
            .filter_map(|(i, e)| subsequence(query, &e.name).map(|(score, ranges)| AppHit { index: i, score, ranges }))
            .collect();
        found.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.index.cmp(&b.index)));
        let mut seen: HashSet<String> = HashSet::new();
        found.retain(|h| {
            let c = &data.apps[h.index].text.commandline;
            c.is_empty() || seen.insert(c.clone())
        });
        found
    };
    match mode {
        AmsMode::Exact => exact(),
        AmsMode::Fuzzy => fuzzy(),
        AmsMode::Both => {
            let mut out = exact();
            let have: HashSet<usize> = out.iter().map(|h| h.index).collect();
            out.extend(fuzzy().into_iter().filter(|h| !have.contains(&h.index)));
            out
        }
    }
}

/// The application hits for `query`: at most `MAX_APPS`, best first. The subtext is Kickoff's second line (the comment, else
/// the generic name; nothing when that is just the name); an action reads "<Action> - <App>".
pub fn app_hits(query: &str, data: &Data) -> Vec<Hit> {
    rank_items(query, data, true)
        .into_iter()
        .take(MAX_APPS)
        .filter_map(|(item, m)| {
            let (i, action) = match item {
                AppItem::App(i) => (i, None),
                AppItem::Action { app, action } => (app, Some(action)),
            };
            let e = data.apps.get(i)?;
            let Launch::App(app) = &e.launch else { return None };
            let id = app.id().map(|s| s.to_string()).unwrap_or_else(|| e.name.clone());
            let subtext = if e.text.description != e.name { e.text.description.clone() } else { String::new() };
            let (key, name, category, source) = match action {
                None => (format!("app:{id}"), e.name.clone(), "Application", HitSource::App(app.clone())),
                Some(a) => {
                    let (aname, exec) = e.text.actions.get(a)?;
                    (format!("action:{id}:{a}"), format!("{aname} - {}", e.name), "Action", HitSource::Command { commandline: exec.clone(), app_id: id.clone() })
                }
            };
            Some(Hit { key, name, category: category.to_string(), subtext, icon: e.icon.clone(), icon_key: e.icon_key.clone(), relevance: m.relevance(), source })
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// The state of a search

/// What the plate's text has found so far.
#[derive(Default)]
pub struct SearchState {
    pub query: String,
    /// Counts the queries: a reply that carries an older number is ignored (`accept`).
    pub gen: u64,
    /// The merged list the cards show (`rebuild`).
    pub hits: Vec<Hit>,
    pub selected: usize,
    /// `selected` shows in an unfiltered list (the pins, all the apps, the recent files). True from the start, a new query
    /// or mode (`begin`), a show / hide (`reset`) and going back to the field, all at the first tile, so Enter right after
    /// opening launches the top-left tile, as Kickoff (owner, 2026-11-22; it used to stay false until Down). Only a
    /// `Default` value (before the first `reset`) is false.
    pub browsing: bool,
    /// The cursor and selection in `query` (`TextField`), and whether the keys go to the field or the list (`key`).
    pub field: TextField,
    pub focus: Focus,
    /// How far the field's text is scrolled left (px) so its cursor stays in view: kept from one drawing to the next by
    /// `view::draw_title` (a Cell: drawing only reads the state otherwise).
    pub text_scroll: std::cell::Cell<f64>,
    /// Runners (or the wildcard's names) that have not answered yet.
    pub pending: usize,
    /// Apps mode: the applications that match (indices into the data's list); None: all of them.
    pub app_filter: Option<Vec<usize>>,
    /// The matched byte ranges of each filtered app's name (same order and length as `app_filter`): the tile highlight.
    pub app_ranges: Vec<Vec<(usize, usize)>>,
    /// The order of the result cards (Search's sort: best match or A to Z; `rebuild` applies it). Kept across `reset`.
    pub results_sort: Option<crate::sort::Sort>,
    apps: Vec<Hit>,
    groups: BTreeMap<usize, (bool, Vec<Hit>)>,
}

impl SearchState {
    /// Characters of the query (spaces at the ends do not count).
    pub fn qlen(&self) -> usize {
        self.query.trim().chars().count()
    }

    /// A new query begins: older replies no longer count, the runners' hits are dropped, the keys go to the text field.
    /// Returns the new generation.
    pub fn begin(&mut self) -> u64 {
        self.gen += 1;
        self.groups.clear();
        self.pending = 0;
        self.selected = 0;
        self.browsing = true;
        // the keys go to the tiles, empty query or not: the first card is selected and Left / Right move over the cards
        // at once (owner, 2026-11-26; before, text sent the keys to the field and Down was needed first). The text is
        // edited after Up from the top row (`key`), or by typing, which returns to the field and edits at its cursor.
        self.focus = Focus::List;
        self.rebuild();
        self.gen
    }

    /// Everything is forgotten (a show / hide): the generation still moves on, so nothing old can land. The first tile is
    /// selected again (`browsing`).
    pub fn reset(&mut self) {
        let (gen, sort) = (self.gen + 1, self.results_sort);
        *self = Self::default();
        self.gen = gen;
        self.results_sort = sort;
        self.browsing = true;
        // every show starts on the tiles (the query is empty): the arrows move over the pins at once, typing goes to
        // the field (`key` -> `to_field`)
        self.focus = Focus::List;
    }

    /// Whether a reply of generation `gen` still answers the current query.
    pub fn accept(&self, gen: u64) -> bool {
        gen == self.gen
    }

    pub fn set_apps(&mut self, apps: Vec<Hit>) {
        self.apps = apps;
        self.rebuild();
    }

    /// A runner (order number `order`) answered: its hits join the list (a wildcard's names add to the same group).
    pub fn add_hits(&mut self, order: usize, files: bool, hits: Vec<Hit>) {
        self.groups.entry(order).or_insert_with(|| (files, Vec::new())).1.extend(hits);
        self.rebuild();
    }

    pub fn rebuild(&mut self) {
        let groups: Vec<(usize, Vec<Hit>)> = self.groups.iter().map(|(o, (_, h))| (*o, h.clone())).collect();
        self.hits = merge(&self.apps, &groups);
        if let Some(sort) = self.results_sort {
            crate::sort::sort_hits(&mut self.hits, sort);
        }
        if self.selected >= self.hits.len() {
            self.selected = self.hits.len().saturating_sub(1);
        }
    }
}

/// The list the cards show: the applications (best first), then each runner's hits in the order of the runners (the file
/// sources come first), each group best first; a hit whose key was seen before is dropped.
pub fn merge(apps: &[Hit], groups: &[(usize, Vec<Hit>)]) -> Vec<Hit> {
    let mut out: Vec<Hit> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut ordered: Vec<&(usize, Vec<Hit>)> = groups.iter().collect();
    ordered.sort_by_key(|g| g.0);
    let mut push_group = |hits: &[Hit], out: &mut Vec<Hit>| {
        let mut sorted: Vec<&Hit> = hits.iter().collect();
        sorted.sort_by(|a, b| b.relevance.total_cmp(&a.relevance));
        for h in sorted {
            if seen.insert(h.key.clone()) {
                out.push(h.clone());
            }
        }
    };
    push_group(apps, &mut out);
    for (_, hits) in ordered {
        push_group(hits, &mut out);
    }
    out
}

/// The two texts of the bar while results are shown: the count, and what is going on / what Shift+Enter would do.
pub fn result_bar_texts(count: usize, pending: usize, selected_is_file: bool) -> (String, String) {
    let left = match (count, pending) {
        (0, p) if p > 0 => "Searching…".to_string(),
        (0, _) => "No results".to_string(),
        (1, _) => "1 result".to_string(),
        (n, _) => format!("{n} results"),
    };
    let right = if pending > 0 {
        "searching…".to_string()
    } else if selected_is_file {
        "Shift+Enter: show in folder".to_string()
    } else {
        String::new()
    };
    (left, right)
}

// ---------------------------------------------------------------------------------------------------------------
// The keyboard

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Left,
    Right,
    Up,
    Down,
}

/// What a key press means to the launcher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCmd {
    Escape,
    Enter { shift: bool },
    /// Backspace (`word`: Ctrl+Backspace, the word before the cursor) and Delete (Ctrl+Delete, the word after it).
    Backspace { word: bool },
    Delete { word: bool },
    /// An arrow key without Shift / Ctrl: the cursor in the field, the selection in the list (`SearchState::key`).
    Nav(Nav),
    /// A cursor move in the text field: Home / End, Ctrl+Left / Right (a word), with Shift (`extend`) the selection grows.
    Caret { motion: Motion, extend: bool },
    /// Ctrl+A, Ctrl+C (Ctrl+Insert), Ctrl+X (Shift+Delete), Ctrl+V (Shift+Insert).
    SelectAll,
    Copy,
    Cut,
    Paste,
    Text(char),
    /// Tab (forward) or Shift+Tab (`back`): the next / previous mode tab, as a click on it.
    Tab { back: bool },
    /// Ctrl+plus / Ctrl+equal, Ctrl+minus, Ctrl+0: the tab's icon size one level bigger, smaller, back to the default.
    Zoom(crate::layout::SizeCmd),
    Other,
}

impl KeyCmd {
    /// The arrow of an arrow key, whatever Shift / Ctrl did to it (the power wheel steps on every arrow, as before).
    pub fn arrow(self) -> Option<Nav> {
        match self {
            KeyCmd::Nav(nav) => Some(nav),
            KeyCmd::Caret { motion: Motion::Left | Motion::WordLeft, .. } => Some(Nav::Left),
            KeyCmd::Caret { motion: Motion::Right | Motion::WordRight, .. } => Some(Nav::Right),
            _ => None,
        }
    }
}

/// The icon-size shortcut of a key with Ctrl held (and no Alt / Meta / Super), if it is one: Ctrl+plus or Ctrl+equal
/// (plus is Shift+equal on most layouts), Ctrl+minus, Ctrl+0, on the main keys or the keypad.
fn zoom_key(key: gdk::Key, mods: gdk::ModifierType) -> Option<crate::layout::SizeCmd> {
    use crate::layout::SizeCmd;
    let others = gdk::ModifierType::ALT_MASK | gdk::ModifierType::META_MASK | gdk::ModifierType::SUPER_MASK;
    if !mods.contains(gdk::ModifierType::CONTROL_MASK) || mods.intersects(others) {
        return None;
    }
    match key {
        gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add => Some(SizeCmd::Bigger),
        gdk::Key::minus | gdk::Key::underscore | gdk::Key::KP_Subtract => Some(SizeCmd::Smaller),
        gdk::Key::_0 | gdk::Key::KP_0 => Some(SizeCmd::Reset),
        _ => None,
    }
}

/// Reads a key press: Escape, Enter (Shift for the secondary action), Backspace / Delete (Ctrl: a word), the arrows (Shift /
/// Ctrl on Left / Right, and Home / End: the text cursor), the clipboard and select-all shortcuts, Tab / Shift+Tab (without
/// Ctrl / Alt / Meta / Super), a printable character without those held, or anything else.
pub fn classify_key(key: gdk::Key, mods: gdk::ModifierType) -> KeyCmd {
    let command = mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::META_MASK | gdk::ModifierType::SUPER_MASK);
    let others = mods.intersects(gdk::ModifierType::ALT_MASK | gdk::ModifierType::META_MASK | gdk::ModifierType::SUPER_MASK);
    let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK) && !others;
    let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
    if let Some(cmd) = zoom_key(key, mods) {
        return KeyCmd::Zoom(cmd);
    }
    // Ctrl+A / C / X / V, whatever the case (Caps Lock, Shift)
    if ctrl {
        match key.to_lower() {
            gdk::Key::a => return KeyCmd::SelectAll,
            gdk::Key::c => return KeyCmd::Copy,
            gdk::Key::x => return KeyCmd::Cut,
            gdk::Key::v => return KeyCmd::Paste,
            _ => {}
        }
    }
    match key {
        // Shift+Tab arrives as ISO_Left_Tab (with Shift held) from XKB; a plain Tab with Shift is taken as backwards too
        gdk::Key::Tab | gdk::Key::KP_Tab if !command => KeyCmd::Tab { back: shift },
        gdk::Key::ISO_Left_Tab if !command => KeyCmd::Tab { back: true },
        gdk::Key::Escape => KeyCmd::Escape,
        gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => KeyCmd::Enter { shift },
        gdk::Key::BackSpace => KeyCmd::Backspace { word: ctrl },
        // GTK's other clipboard keys: Shift+Delete cuts, Ctrl+Insert copies, Shift+Insert pastes
        gdk::Key::Delete | gdk::Key::KP_Delete if shift && !command => KeyCmd::Cut,
        gdk::Key::Delete | gdk::Key::KP_Delete => KeyCmd::Delete { word: ctrl },
        gdk::Key::Insert | gdk::Key::KP_Insert if ctrl && !shift => KeyCmd::Copy,
        gdk::Key::Insert | gdk::Key::KP_Insert if shift && !command => KeyCmd::Paste,
        gdk::Key::Home | gdk::Key::KP_Home if !others => KeyCmd::Caret { motion: Motion::Home, extend: shift },
        gdk::Key::End | gdk::Key::KP_End if !others => KeyCmd::Caret { motion: Motion::End, extend: shift },
        // Left / Right with Shift or Ctrl move the text cursor; plain (or with Alt...) they are arrows, as before
        gdk::Key::Left if (ctrl || shift) && !others => KeyCmd::Caret { motion: if ctrl { Motion::WordLeft } else { Motion::Left }, extend: shift },
        gdk::Key::Right if (ctrl || shift) && !others => KeyCmd::Caret { motion: if ctrl { Motion::WordRight } else { Motion::Right }, extend: shift },
        gdk::Key::Left => KeyCmd::Nav(Nav::Left),
        gdk::Key::Right => KeyCmd::Nav(Nav::Right),
        gdk::Key::Up => KeyCmd::Nav(Nav::Up),
        gdk::Key::Down => KeyCmd::Nav(Nav::Down),
        _ => match key.to_unicode() {
            Some(c) if !c.is_control() && !command => KeyCmd::Text(c),
            _ => KeyCmd::Other,
        },
    }
}

/// Ctrl+Left / Right / Up / Down (no Shift, Alt, Meta, Super) moves the selected pin one place that way, but only while
/// the keys are on the pin row (`on_pin_row`: Search, no results shown, the list has the focus, a pin is selected).
/// Anywhere else None: the key means what `classify_key` says (in the text field Ctrl+Left / Right still jump by word).
pub fn reorder_nav(key: gdk::Key, mods: gdk::ModifierType, on_pin_row: bool) -> Option<Nav> {
    let others = gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::META_MASK | gdk::ModifierType::SUPER_MASK;
    if !on_pin_row || !mods.contains(gdk::ModifierType::CONTROL_MASK) || mods.intersects(others) {
        return None;
    }
    match key {
        gdk::Key::Left | gdk::Key::KP_Left => Some(Nav::Left),
        gdk::Key::Right | gdk::Key::KP_Right => Some(Nav::Right),
        gdk::Key::Up | gdk::Key::KP_Up => Some(Nav::Up),
        gdk::Key::Down | gdk::Key::KP_Down => Some(Nav::Down),
        _ => None,
    }
}

/// The mode a Tab / Shift+Tab press switches to from `mode` (Search -> Apps -> Files -> Search, `back` the other way);
/// None while the power wheel is open (it owns the keys then).
pub fn tab_target(mode: crate::layout::Mode, back: bool, wheel_open: bool) -> Option<crate::layout::Mode> {
    (!wheel_open).then(|| mode.cycled(back))
}

/// Whether a key event `since_show_ms` after the show is to be ignored (None: the launcher was never shown).
pub fn ignore_key_after_show(since_show_ms: Option<u128>) -> bool {
    since_show_ms.is_some_and(|ms| ms < IGNORE_KEYS_MS)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscAction {
    /// Empty the query (and show the resting view again).
    Clear,
    Hide,
}

/// Escape clears the query first, then hides.
pub fn esc_action(query_is_empty: bool) -> EscAction {
    if query_is_empty { EscAction::Hide } else { EscAction::Clear }
}

/// The selected card after an arrow key in a grid of `cols` columns holding `count` cards. Every row and every column is
/// a loop (owner, 2026-11-21): Left / Right wrap within the row (a shorter last row over its own cards only), Up / Down
/// within the column (a column the shorter last row does not reach ends one row higher).
pub fn move_selection(selected: usize, count: usize, cols: usize, nav: Nav) -> usize {
    if count == 0 {
        return 0;
    }
    let cols = cols.max(1);
    let sel = selected.min(count - 1);
    let (row, col) = (sel / cols, sel % cols);
    let row_start = row * cols;
    let row_len = cols.min(count - row_start);
    // the lowest row that has a card in this column
    let last_row = (count - 1 - col) / cols;
    match nav {
        Nav::Left => if col == 0 { row_start + row_len - 1 } else { sel - 1 },
        Nav::Right => if col + 1 == row_len { row_start } else { sel + 1 },
        Nav::Up => if row == 0 { last_row * cols + col } else { sel - cols },
        Nav::Down => if row == last_row { col } else { sel + cols },
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The search field's text: a cursor and a selection over `SearchState::query`

/// Where a cursor move goes: one character (a grapheme cluster, `cluster_bounds`), one word, or an end of the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Home,
    End,
}

/// Which part of the launcher the keys go to: the text field of the title plate (the cursor blinks there), or the list
/// under it (the arrows move the selected card). Down goes into the list, Up from its top row back to the field, and any
/// typing returns to the field (owner, 2026-11-22).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Focus {
    #[default]
    Field,
    List,
}

/// The cursor and the selection of a one-line text field, over a text kept elsewhere (`SearchState::query`, which code
/// all over the launcher reads and sometimes writes directly). Both are byte indices into the text; the selection is the
/// span between `anchor` (where it started) and `cursor` (the end that moves). Every read clamps them to the text as it
/// is now (its length, a character boundary), so a text changed behind its back (cleared, set by a test) never makes a
/// slice panic.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextField {
    pub cursor: usize,
    pub anchor: Option<usize>,
}

/// `i` brought inside `text` and down to a character boundary.
fn floor_char(text: &str, i: usize) -> usize {
    let mut i = i.min(text.len());
    while !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// A character that belongs to the one before it on screen (an approximation of Unicode's grapheme "Extend" without a
/// crate for it): the combining marks of the common blocks, variation selectors, emoji skin tones and tags, the zero-width
/// joiners.
fn is_extend(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036F | 0x0483..=0x0489 | 0x0591..=0x05BD | 0x0610..=0x061A | 0x064B..=0x065F | 0x0670
        | 0x0E31 | 0x0E34..=0x0E3A | 0x0E47..=0x0E4E | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x200C..=0x200D
        | 0x20D0..=0x20FF | 0x302A..=0x302F | 0x3099..=0x309A | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F
        | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F | 0xE0100..=0xE01EF)
}

/// The places between the grapheme clusters of `text` (byte indices, 0 and `text.len()` included): a character with its
/// combining marks, or a run of emoji joined by zero-width joiners, is one step of the cursor and one Backspace.
pub fn cluster_bounds(text: &str) -> Vec<usize> {
    let mut out = vec![0];
    let mut prev: Option<char> = None;
    for (i, c) in text.char_indices() {
        let joins = prev.is_some_and(|p| p == '\u{200d}') || is_extend(c);
        if i > 0 && !joins {
            out.push(i);
        }
        prev = Some(c);
    }
    if !text.is_empty() {
        out.push(text.len());
    }
    out
}

/// Part of a word, for Ctrl+arrows and Ctrl+Backspace: letters, digits and their marks (spaces and punctuation are not).
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || is_extend(c)
}

/// Ctrl+Right from `i`: past what is not a word, then past the word (its end), as GTK's entry does.
fn word_right(text: &str, i: usize) -> usize {
    let mut chars = text[i..].char_indices().map(|(j, c)| (i + j, c)).peekable();
    while chars.next_if(|&(_, c)| !is_word(c)).is_some() {}
    while chars.next_if(|&(_, c)| is_word(c)).is_some() {}
    chars.peek().map_or(text.len(), |&(j, _)| j)
}

/// Ctrl+Left from `i`: back past what is not a word, then back to the start of the word.
fn word_left(text: &str, i: usize) -> usize {
    let mut chars = text[..i].char_indices().rev().peekable();
    let mut at = i;
    while let Some((j, _)) = chars.next_if(|&(_, c)| !is_word(c)) {
        at = j;
    }
    while let Some((j, _)) = chars.next_if(|&(_, c)| is_word(c)) {
        at = j;
    }
    at
}

impl TextField {
    /// The cursor, inside `text` and on a character boundary.
    pub fn cursor_in(&self, text: &str) -> usize {
        floor_char(text, self.cursor)
    }

    /// The selected bytes `start..end` of `text` (None: nothing selected, or an empty span).
    pub fn selection(&self, text: &str) -> Option<(usize, usize)> {
        let (a, c) = (floor_char(text, self.anchor?), self.cursor_in(text));
        (a != c).then(|| (a.min(c), a.max(c)))
    }

    /// The selected text, if any (what Ctrl+C copies).
    pub fn selected_text<'a>(&self, text: &'a str) -> Option<&'a str> {
        self.selection(text).map(|(a, b)| &text[a..b])
    }

    /// Removes the selection from `text` (the cursor where it was); false if nothing was selected.
    fn delete_selection(&mut self, text: &mut String) -> bool {
        let sel = self.selection(text);
        self.anchor = None;
        match sel {
            Some((a, b)) => {
                text.replace_range(a..b, "");
                self.cursor = a;
                true
            }
            None => false,
        }
    }

    /// Types `s` at the cursor, in place of the selection if there is one; the cursor ends after it.
    pub fn insert(&mut self, text: &mut String, s: &str) {
        self.delete_selection(text);
        let c = self.cursor_in(text);
        text.insert_str(c, s);
        self.cursor = c + s.len();
    }

    /// Backspace: the selection, else the grapheme (`word`: the word, Ctrl+Backspace) before the cursor. Whether the text
    /// changed.
    pub fn backspace(&mut self, text: &mut String, word: bool) -> bool {
        if self.delete_selection(text) {
            return true;
        }
        let c = self.cursor_in(text);
        let start = if word { word_left(text, c) } else { cluster_bounds(text).into_iter().rev().find(|&b| b < c).unwrap_or(0) };
        text.replace_range(start..c, "");
        self.cursor = start;
        start < c
    }

    /// Delete: the selection, else the grapheme (`word`: the word, Ctrl+Delete) after the cursor. Whether the text changed.
    pub fn delete(&mut self, text: &mut String, word: bool) -> bool {
        if self.delete_selection(text) {
            return true;
        }
        let c = self.cursor_in(text);
        let end = if word { word_right(text, c) } else { cluster_bounds(text).into_iter().find(|&b| b > c).unwrap_or(text.len()) };
        text.replace_range(c..end, "");
        self.cursor = c;
        end > c
    }

    /// Moves the cursor. Without `extend` a selection is dropped first, and Left / Right only collapse it to its own left /
    /// right edge (as GTK does); with `extend` (Shift) the selection grows or shrinks from where it started.
    pub fn move_to(&mut self, text: &str, motion: Motion, extend: bool) {
        let c = self.cursor_in(text);
        if !extend {
            if let Some((a, b)) = self.selection(text) {
                if matches!(motion, Motion::Left | Motion::Right) {
                    self.cursor = if motion == Motion::Left { a } else { b };
                    self.anchor = None;
                    return;
                }
            }
            self.anchor = None;
        } else if self.anchor.is_none() {
            self.anchor = Some(c);
        }
        self.cursor = match motion {
            Motion::Left => cluster_bounds(text).into_iter().rev().find(|&b| b < c).unwrap_or(0),
            Motion::Right => cluster_bounds(text).into_iter().find(|&b| b > c).unwrap_or(text.len()),
            Motion::WordLeft => word_left(text, c),
            Motion::WordRight => word_right(text, c),
            Motion::Home => 0,
            Motion::End => text.len(),
        };
    }

    /// Ctrl+A: the whole text selected, the cursor at its end.
    pub fn select_all(&mut self, text: &str) {
        self.anchor = Some(0);
        self.cursor = text.len();
    }

    /// A click: the cursor at the grapheme boundary nearest `byte`, nothing selected.
    pub fn place(&mut self, text: &str, byte: usize) {
        let byte = byte.min(text.len());
        self.cursor = cluster_bounds(text).into_iter().min_by_key(|&b| b.abs_diff(byte)).unwrap_or(0);
        self.anchor = None;
    }
}

/// Pasted text made fit for a one-line field: each line break (CR LF, LF or CR) and tab becomes a space, other control
/// characters are dropped.
pub fn paste_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                chars.next_if_eq(&'\n');
                out.push(' ');
            }
            '\n' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// What the window does after `SearchState::key`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyOutcome {
    /// The key changed nothing.
    Nothing,
    /// Only the cursor, the selection or the focus changed: a redraw.
    Redraw,
    /// The text changed: search again (`query_changed`, which also redraws).
    TextChanged,
    /// The list's selected card is now this one: scroll it into view and redraw.
    Select(usize),
    /// Put this on the clipboard (Ctrl+C); nothing else changed.
    Copy(String),
    /// Put this on the clipboard, and the text changed (Ctrl+X).
    Cut(String),
    /// Read the clipboard; its text goes in through `SearchState::paste` when it arrives.
    Paste,
}

impl SearchState {
    /// The keys leave the list for the text field: the list's own selection goes back to the first tile (the results to
    /// their best match), as a new query would, so Enter from the field launches the top-left tile.
    fn to_field(&mut self) {
        if self.focus == Focus::List {
            self.focus = Focus::Field;
            self.browsing = true;
            self.selected = 0;
        }
    }

    /// What a key does to the text field and the list (everything but Escape, Enter, Tab and the zoom keys, which the window
    /// handles as before): `cols` x `count` is the list the arrows move over (`Ui::selection_dims`).
    ///
    /// In the field: Left / Right / Home / End / Ctrl+arrows move the cursor (Shift selects), Down goes into the list at its
    /// first card, Up does nothing. In the list: the arrows move the selection as `move_selection` does (every row and
    /// column wraps), except Up on the top row, which goes back to the field. Typing, Backspace, Delete, a cursor move,
    /// select-all, cut and paste from the list go back to the field first and edit at its cursor.
    pub fn key(&mut self, cmd: KeyCmd, cols: usize, count: usize) -> KeyOutcome {
        let cols = cols.max(1);
        match cmd {
            KeyCmd::Text(c) => {
                self.to_field();
                self.field.insert(&mut self.query, c.encode_utf8(&mut [0; 4]));
                KeyOutcome::TextChanged
            }
            KeyCmd::Backspace { word } | KeyCmd::Delete { word } => {
                let left = self.focus == Focus::List;
                self.to_field();
                let changed = if matches!(cmd, KeyCmd::Backspace { .. }) { self.field.backspace(&mut self.query, word) } else { self.field.delete(&mut self.query, word) };
                if changed {
                    KeyOutcome::TextChanged
                } else if left {
                    KeyOutcome::Redraw
                } else {
                    KeyOutcome::Nothing
                }
            }
            KeyCmd::Caret { motion, extend } => {
                self.to_field();
                self.field.move_to(&self.query, motion, extend);
                KeyOutcome::Redraw
            }
            KeyCmd::SelectAll => {
                self.to_field();
                self.field.select_all(&self.query);
                KeyOutcome::Redraw
            }
            KeyCmd::Copy => self.field.selected_text(&self.query).map_or(KeyOutcome::Nothing, |s| KeyOutcome::Copy(s.to_string())),
            KeyCmd::Cut => match self.field.selected_text(&self.query).map(str::to_string) {
                Some(s) => {
                    self.to_field();
                    self.field.delete_selection(&mut self.query);
                    KeyOutcome::Cut(s)
                }
                None => KeyOutcome::Nothing,
            },
            KeyCmd::Paste => KeyOutcome::Paste,
            KeyCmd::Nav(nav) => match self.focus {
                Focus::Field => match nav {
                    Nav::Left | Nav::Right => {
                        self.field.move_to(&self.query, if nav == Nav::Left { Motion::Left } else { Motion::Right }, false);
                        KeyOutcome::Redraw
                    }
                    Nav::Down if count > 0 => {
                        // the selection is not shown in the list: dropped, so typing there later edits at the cursor
                        self.field.anchor = None;
                        self.focus = Focus::List;
                        self.browsing = true;
                        self.selected = 0;
                        KeyOutcome::Select(0)
                    }
                    _ => KeyOutcome::Nothing,
                },
                Focus::List if count == 0 || (nav == Nav::Up && self.selected.min(count - 1) < cols) => {
                    self.to_field();
                    // with no card to move over (nothing found yet), Left / Right are the caret's, as in the field
                    if count == 0 && matches!(nav, Nav::Left | Nav::Right) {
                        self.field.move_to(&self.query, if nav == Nav::Left { Motion::Left } else { Motion::Right }, false);
                    }
                    KeyOutcome::Redraw
                }
                Focus::List => {
                    let new = move_selection(self.selected, count, cols, nav);
                    self.selected = new;
                    self.browsing = true;
                    KeyOutcome::Select(new)
                }
            },
            _ => KeyOutcome::Nothing,
        }
    }

    /// Clipboard text arriving after Ctrl+V: made one line (`paste_text`) and typed at the cursor, in the field. Whether the
    /// text changed.
    pub fn paste(&mut self, raw: &str) -> bool {
        let s = paste_text(raw);
        self.to_field();
        if s.is_empty() && self.field.selection(&self.query).is_none() {
            return false;
        }
        self.field.insert(&mut self.query, &s);
        true
    }

    /// A click on the plate's text: the field takes the keys, the cursor goes to the boundary nearest `byte`.
    pub fn place_cursor(&mut self, byte: usize) {
        self.to_field();
        self.field.place(&self.query, byte);
    }
}

/// The scroll offset that brings a row (`top`..`bottom` in the list's own coordinates) into a window `view_h` tall.
pub fn scroll_to_show(scroll: f64, top: f64, bottom: f64, view_h: f64, max: f64) -> f64 {
    let wanted = if top < scroll {
        top
    } else if bottom > scroll + view_h {
        bottom - view_h
    } else {
        scroll
    };
    wanted.clamp(0.0, max.max(0.0))
}

// ---------------------------------------------------------------------------------------------------------------
// Talking to the runners (asynchronous; the replies come back on the main loop)

/// What the runners' calls report.
pub enum Event {
    /// Runner `order` answered with these hits (`files`: it is a file source).
    Hits(usize, bool, Vec<Hit>),
    /// A runner failed or timed out (it counts as answered).
    Failed,
    /// The number of expected answers changed by this much (a wildcard became its real names).
    Pending(isize),
}

/// Asks every runner of `plan` to `Match` its query (each runner its own: see `plan_search`), without blocking: each
/// answer (or failure) is reported to `sink` on the main loop. A cancelled `cancel` ends the calls early (their replies
/// are then reported as failures).
pub fn query_runners(plan: &[(usize, RunnerSpec, String)], cancel: &gio::Cancellable, sink: Rc<dyn Fn(Event)>) {
    let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        for _ in plan {
            sink(Event::Failed);
        }
        return;
    };
    for (order, spec, query) in plan {
        if spec.is_wildcard() {
            let (conn2, spec2, query2, cancel2, sink2, order2) = (conn.clone(), spec.clone(), query.to_string(), cancel.clone(), Rc::clone(&sink), *order);
            conn.call(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "ListNames",
                None,
                None,
                gio::DBusCallFlags::NONE,
                RUNNER_TIMEOUT_MS,
                Some(cancel),
                move |reply| {
                    let names: Vec<String> = reply.ok().and_then(|v| v.get::<(Vec<String>,)>()).map(|(n,)| n).unwrap_or_default();
                    let found = expand_wildcard(&spec2.service, &names);
                    sink2(Event::Pending(found.len() as isize - 1));
                    for name in found {
                        match_one(&conn2, &spec2, &name, order2, &query2, &cancel2, Rc::clone(&sink2));
                    }
                },
            );
        } else {
            match_one(&conn, spec, &spec.service, *order, query, cancel, Rc::clone(&sink));
        }
    }
}

/// The text a runner is asked for. Amalgam's own krunner1 runner (only asked with `krunner = fallback`) gets the plain
/// words `fuzzy:`-prefixed in the Fuzzy mode (`krunner_query`); Both is Exact there; every other runner the text as typed.
pub fn runner_query(spec: &RunnerSpec, query: &str, mode: AmsMode) -> String {
    if spec.id == "amalgam-search" { krunner_query(query, mode) } else { query.to_string() }
}

fn match_one(conn: &gio::DBusConnection, spec: &RunnerSpec, service: &str, order: usize, query: &str, cancel: &gio::Cancellable, sink: Rc<dyn Fn(Event)>) {
    let (spec2, service2) = (spec.clone(), service.to_string());
    conn.call(
        Some(service),
        &spec.path,
        KRUNNER_IFACE,
        "Match",
        Some(&(query,).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        RUNNER_TIMEOUT_MS,
        Some(cancel),
        move |reply| match reply {
            Ok(v) => sink(Event::Hits(order, spec2.is_file_source(), parse_matches(&v, &spec2, &service2))),
            Err(e) => {
                if !e.matches(gio::IOErrorEnum::Cancelled) {
                    eprintln!("normandy-launcher: runner {} did not answer: {e}", spec2.id);
                }
                sink(Event::Failed);
            }
        },
    );
}

/// Runs a match: `SetActivationToken(token)` first when there is one (so the opened window may take focus), then
/// `Run(id, action)` ("" opens it; "show-in-folder" is Amalgam's Open Containing Folder). Fire-and-forget.
pub fn run_on_runner(service: &str, path: &str, id: &str, action: &str, token: Option<String>) {
    let session = gio::BusType::Session;
    let (service2, path2, id2, action2) = (service.to_string(), path.to_string(), id.to_string(), action.to_string());
    let run = move || crate::call(session, &service2, &path2, KRUNNER_IFACE, "Run", Some((id2, action2).to_variant()));
    match token.filter(|t| !t.is_empty()) {
        Some(t) => crate::call_then(session, service, path, KRUNNER_IFACE, "SetActivationToken", Some((t,).to_variant()), run),
        None => run(),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Amalgam Search over its Unix socket (~/Projects/amalgam-search/docs/socket-protocol.md; roadmap "Launcher search
// backends", owner 2026-11-21). One JSON line per connection each way. KRunner is only a fallback (`krunner = fallback`).

/// File search starts at this many characters (as Amalgam's krunner1 runner asked for).
pub const AMS_MIN_QUERY: usize = 3;
/// Every search asks the same session, so a newer request stops an older one that still runs on the server.
pub const AMS_SESSION: &str = "launcher";
/// `ams daemon` stops by itself after this long without requests (a safety net should the launcher miss a hide).
pub const AMS_IDLE_EXIT_SECS: &str = "120";
/// While the started server comes up: how often the socket is tried, and how long it may take in all.
pub const AMS_POLL_MS: u64 = 40;
pub const AMS_START_TIMEOUT_MS: u64 = 2000;
/// One search request (connect, send, the whole answer).
pub const AMS_REQUEST_TIMEOUT_MS: u64 = 3000;
/// After `shutdown` was sent, the child gets this long to exit before it is sent SIGTERM.
pub const AMS_STOP_GRACE_MS: u64 = 3000;
/// The group number of Amalgam's hits (the runners, only asked as a fallback, are numbered from 1).
pub const AMS_ORDER: usize = 0;

/// How Amalgam matches plain words (launcher.conf `amalgam_mode`, the toggle at the right of the title plate).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AmsMode {
    #[default]
    Exact,
    Fuzzy,
    Both,
}

impl AmsMode {
    pub const ALL: [AmsMode; 3] = [AmsMode::Exact, AmsMode::Fuzzy, AmsMode::Both];

    /// `exact` / `fuzzy` / `both` (case-insensitive), None for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "exact" => Some(Self::Exact),
            "fuzzy" => Some(Self::Fuzzy),
            "both" => Some(Self::Both),
            _ => None,
        }
    }

    /// The protocol's (and launcher.conf's) word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Fuzzy => "fuzzy",
            Self::Both => "both",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Exact => "Exact",
            Self::Fuzzy => "Fuzzy",
            Self::Both => "Both",
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

/// Whether KRunner's D-Bus runners are ever asked (launcher.conf `krunner = off | fallback`). Off (the default): never,
/// Amalgam's own krunner1 runner included. Fallback: only when Amalgam's socket cannot be had.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KrunnerUse {
    #[default]
    Off,
    Fallback,
}

impl KrunnerUse {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "fallback" => Some(Self::Fallback),
            _ => None,
        }
    }
}

/// Whether a query in the Search tab looks for files too (launcher.conf `search_files = prompt | always`; owner,
/// 2026-11-22). Prompt (the default): apps only, files only when asked for with the files prefix (`FileSearch`).
/// Always: apps and files mixed, as before; the prefix still makes a query files only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchFiles {
    #[default]
    Prompt,
    Always,
}

impl SearchFiles {
    /// `prompt` / `always` (case-insensitive), None for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "prompt" => Some(Self::Prompt),
            "always" => Some(Self::Always),
            _ => None,
        }
    }

    /// launcher.conf's word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Always => "always",
        }
    }
}

/// The text that starts a files-only query (launcher.conf `files_prefix`).
pub const FILES_PREFIX_DEFAULT: &str = "/";

/// A `files_prefix` value: any text, whitespace-trimmed (so `f ` is `f`); None when nothing is left.
pub fn parse_files_prefix(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// How file search is asked for: `search_files` and `files_prefix` together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSearch {
    pub when: SearchFiles,
    pub prefix: String,
}

impl Default for FileSearch {
    fn default() -> Self {
        Self { when: SearchFiles::default(), prefix: FILES_PREFIX_DEFAULT.to_string() }
    }
}

/// What one query of one tab looks for (`FileSearch::scope`): the apps, the files, and the text the files are searched
/// for (the query, or what follows the prefix).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope<'a> {
    pub apps: bool,
    pub files: bool,
    /// The Search tab and the prefix typed: a files-only search (the bar says so).
    pub forced: bool,
    pub text: &'a str,
}

impl Scope<'_> {
    /// Characters of the file text (spaces at the ends do not count): what `AMS_MIN_QUERY` is held to.
    pub fn file_len(&self) -> usize {
        self.text.trim().chars().count()
    }
}

impl FileSearch {
    /// `query` without the prefix, when it starts with it (spaces before the prefix are allowed): exactly one prefix is
    /// taken off, and the spaces after it (`//etc` -> `/etc`, `/ notes` -> `notes`).
    pub fn strip<'a>(&self, query: &'a str) -> Option<&'a str> {
        if self.prefix.is_empty() {
            return None;
        }
        query.trim_start().strip_prefix(self.prefix.as_str()).map(str::trim_start)
    }

    /// What `query` looks for in `mode`. Apps: the apps (the prefix is just text there). Files: the files, the prefix
    /// taken off if typed (not needed there). Search: with the prefix, the files only; without it, the apps, and with
    /// `search_files = always` the files too.
    pub fn scope<'a>(&self, mode: crate::layout::Mode, query: &'a str) -> Scope<'a> {
        use crate::layout::Mode;
        let stripped = self.strip(query);
        match mode {
            Mode::Apps => Scope { apps: true, files: false, forced: false, text: query },
            Mode::Files => Scope { apps: false, files: true, forced: false, text: stripped.unwrap_or(query) },
            Mode::Search => match stripped {
                Some(text) => Scope { apps: false, files: true, forced: true, text },
                None => Scope { apps: true, files: self.when == SearchFiles::Always, forced: false, text: query },
            },
        }
    }
}

/// What the launcher knows of Amalgam's socket right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AmsAvail {
    /// Being looked for or started (a search waits for it).
    #[default]
    Starting,
    Ready,
    /// No server could be had this time (the start failed or timed out).
    Unavailable,
}

/// A plain word for KRunner's `fuzzy:` prefix: no quotes, no colon (a filter or an existing `fuzzy:`), not a `!`
/// negation, no wildcard / path / operator character (`* ? / | < >`), and at least 2 characters.
fn plain_word(word: &str) -> bool {
    !word.contains(['"', ':', '*', '?', '/', '|', '<', '>']) && !word.starts_with('!') && word.chars().count() >= 2
}

/// The query for Amalgam's krunner1 runner (the fallback): in the Fuzzy mode every plain word (`plain_word`) outside
/// quoted text gets `fuzzy:` in front; Exact and Both (which krunner1 cannot do) send the text as typed. The spaces are
/// kept as they were; a quote opened and not closed runs to the end.
pub fn krunner_query(query: &str, mode: AmsMode) -> String {
    if mode != AmsMode::Fuzzy {
        return query.to_string();
    }
    let mut out = String::with_capacity(query.len() + 16);
    let mut word = String::new();
    let mut quoted = false;
    let flush = |word: &mut String, out: &mut String| {
        if plain_word(word) {
            out.push_str("fuzzy:");
        }
        out.push_str(word);
        word.clear();
    };
    for c in query.chars() {
        if c == '"' {
            quoted = !quoted;
            word.push(c);
        } else if c.is_whitespace() && !quoted {
            flush(&mut word, &mut out);
            out.push(c);
        } else {
            word.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

/// What one search asks for: Amalgam's socket (`amalgam`), and the runners with the text each gets (only as KRunner's
/// fallback). Runner order numbers start at 1 (`AMS_ORDER` is Amalgam's group).
#[derive(Clone, Debug, Default)]
pub struct SearchPlan {
    pub amalgam: bool,
    pub runners: Vec<(usize, RunnerSpec, String)>,
}

impl SearchPlan {
    /// How many answers the plan waits for.
    pub fn expected(&self) -> usize {
        self.runners.len() + usize::from(self.amalgam)
    }
}

/// The backends for `query`: nothing when it looks for no files (`FileSearch::scope`: Apps; Search without the prefix
/// under `search_files = prompt`); else Amalgam from `AMS_MIN_QUERY` characters of the file text unless it is
/// unavailable (while it starts, the search waits for it); the runners (`plan_runners`) only with `krunner = fallback`
/// and Amalgam unavailable: every runner alongside the apps (Search, `always`), the file sources only for files only.
pub fn plan_search(krunner: KrunnerUse, avail: AmsAvail, runners: &[RunnerSpec], mode: crate::layout::Mode, query: &str, ams_mode: AmsMode, files: &FileSearch) -> SearchPlan {
    use crate::layout::Mode;
    let scope = files.scope(mode, query);
    if !scope.files {
        return SearchPlan::default();
    }
    let amalgam = avail != AmsAvail::Unavailable && scope.file_len() >= AMS_MIN_QUERY;
    let runner_mode = if scope.apps { mode } else { Mode::Files };
    let runners = if krunner == KrunnerUse::Fallback && avail == AmsAvail::Unavailable {
        plan_runners(runners, runner_mode, scope.text).into_iter().map(|(o, r)| (o + 1, r.clone(), runner_query(&r, scope.text, ams_mode))).collect()
    } else {
        Vec::new()
    };
    SearchPlan { amalgam, runners }
}

/// The request line of a search for `query` (`id` is echoed back; the generation of the query).
pub fn search_request(query: &str, mode: AmsMode, limit: usize, id: u64) -> String {
    format!(
        "{{\"command\":\"search\",\"query\":\"{}\",\"sort\":\"Relevance\",\"descending\":false,\"limit\":{limit},\"offset\":0,\"mode\":\"{}\",\"session\":\"{AMS_SESSION}\",\"id\":{id},\"details\":true,\"recent\":true}}\n",
        normandy_common::menu_client::escape_json(query),
        mode.as_str()
    )
}

/// Asks the server to save and stop (it removes its socket).
pub const SHUTDOWN_REQUEST: &str = "{\"command\":\"shutdown\"}\n";

// --- a small JSON reader, for the server's answers only (no JSON crate in the tree) -----------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    /// The member `key` of an object (the last one, if repeated); None for anything else.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(members) => members.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        if let Json::Num(n) = self { Some(*n) } else { None }
    }

    /// A whole number from 0 up (within f64's exact integers).
    pub fn as_u64(&self) -> Option<u64> {
        self.as_f64().filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n <= 9_007_199_254_740_992.0).map(|n| n as u64)
    }

    pub fn as_str(&self) -> Option<&str> {
        if let Json::Str(s) = self { Some(s) } else { None }
    }

    pub fn as_array(&self) -> Option<&[Json]> {
        if let Json::Arr(a) = self { Some(a) } else { None }
    }
}

/// Parses one JSON text (RFC 8259: objects, arrays, strings with every escape incl. surrogate pairs, numbers,
/// true / false / null), nested at most 64 deep; anything after it but white space is an error.
pub fn parse_json(text: &str) -> Result<Json, String> {
    let mut p = JsonParser { b: text.as_bytes(), i: 0, depth: 0 };
    let v = p.value()?;
    p.ws();
    if p.i != p.b.len() {
        return Err(format!("trailing characters at {}", p.i));
    }
    Ok(v)
}

struct JsonParser<'a> {
    b: &'a [u8],
    i: usize,
    depth: usize,
}

impl JsonParser<'_> {
    fn ws(&mut self) {
        while matches!(self.b.get(self.i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> Result<(), String> {
        if self.b.get(self.i) == Some(&c) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("expected '{}' at {}", c as char, self.i))
        }
    }

    fn literal(&mut self, word: &str, v: Json) -> Result<Json, String> {
        if self.b[self.i..].starts_with(word.as_bytes()) {
            self.i += word.len();
            Ok(v)
        } else {
            Err(format!("bad literal at {}", self.i))
        }
    }

    fn value(&mut self) -> Result<Json, String> {
        self.ws();
        match self.b.get(self.i) {
            Some(b'{') | Some(b'[') if self.depth >= 64 => Err("nested too deep".into()),
            Some(b'{') => {
                self.depth += 1;
                self.i += 1;
                let mut members = Vec::new();
                self.ws();
                if self.b.get(self.i) == Some(&b'}') {
                    self.i += 1;
                } else {
                    loop {
                        self.ws();
                        let key = self.string()?;
                        self.ws();
                        self.eat(b':')?;
                        let v = self.value()?;
                        members.push((key, v));
                        self.ws();
                        match self.b.get(self.i) {
                            Some(b',') => self.i += 1,
                            Some(b'}') => {
                                self.i += 1;
                                break;
                            }
                            _ => return Err(format!("expected ',' or '}}' at {}", self.i)),
                        }
                    }
                }
                self.depth -= 1;
                Ok(Json::Obj(members))
            }
            Some(b'[') => {
                self.depth += 1;
                self.i += 1;
                let mut items = Vec::new();
                self.ws();
                if self.b.get(self.i) == Some(&b']') {
                    self.i += 1;
                } else {
                    loop {
                        items.push(self.value()?);
                        self.ws();
                        match self.b.get(self.i) {
                            Some(b',') => self.i += 1,
                            Some(b']') => {
                                self.i += 1;
                                break;
                            }
                            _ => return Err(format!("expected ',' or ']' at {}", self.i)),
                        }
                    }
                }
                self.depth -= 1;
                Ok(Json::Arr(items))
            }
            Some(b'"') => self.string().map(Json::Str),
            Some(b't') => self.literal("true", Json::Bool(true)),
            Some(b'f') => self.literal("false", Json::Bool(false)),
            Some(b'n') => self.literal("null", Json::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err(format!("unexpected character at {}", self.i)),
        }
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.i;
        let digits = |p: &mut Self| {
            let s = p.i;
            while matches!(p.b.get(p.i), Some(b'0'..=b'9')) {
                p.i += 1;
            }
            p.i > s
        };
        if self.b.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        if self.b.get(self.i) == Some(&b'0') {
            self.i += 1;
        } else if !digits(self) {
            return Err(format!("bad number at {start}"));
        }
        if self.b.get(self.i) == Some(&b'.') {
            self.i += 1;
            if !digits(self) {
                return Err(format!("bad fraction at {start}"));
            }
        }
        if matches!(self.b.get(self.i), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.b.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !digits(self) {
                return Err(format!("bad exponent at {start}"));
            }
        }
        // the slice is ASCII digits and signs only, so it is valid UTF-8
        let text = std::str::from_utf8(&self.b[start..self.i]).map_err(|e| e.to_string())?;
        text.parse::<f64>().map(Json::Num).map_err(|e| format!("bad number at {start}: {e}"))
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let h = self.b.get(self.i..self.i + 4).ok_or("short \\u escape")?;
        let s = std::str::from_utf8(h).map_err(|e| e.to_string())?;
        let v = u32::from_str_radix(s, 16).map_err(|_| format!("bad \\u escape at {}", self.i))?;
        self.i += 4;
        Ok(v)
    }

    fn string(&mut self) -> Result<String, String> {
        self.eat(b'"')?;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let Some(&c) = self.b.get(self.i) else { return Err("unterminated string".into()) };
            self.i += 1;
            match c {
                b'"' => break,
                b'\\' => {
                    let Some(&e) = self.b.get(self.i) else { return Err("unterminated escape".into()) };
                    self.i += 1;
                    let ch = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{08}',
                        b'f' => '\u{0c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hi = self.hex4()?;
                            let code = if (0xd800..0xdc00).contains(&hi) && self.b[self.i..].starts_with(b"\\u") {
                                let save = self.i;
                                self.i += 2;
                                let lo = self.hex4()?;
                                if (0xdc00..0xe000).contains(&lo) {
                                    0x10000 + ((hi - 0xd800) << 10) + (lo - 0xdc00)
                                } else {
                                    self.i = save; // a lone high surrogate, then another escape
                                    hi
                                }
                            } else {
                                hi
                            };
                            char::from_u32(code).unwrap_or('\u{fffd}')
                        }
                        _ => return Err(format!("bad escape at {}", self.i - 1)),
                    };
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
                c if c < 0x20 => return Err(format!("control character in a string at {}", self.i - 1)),
                c => out.push(c),
            }
        }
        // the input was a &str and escapes add whole characters, so this is valid UTF-8
        String::from_utf8(out).map_err(|e| e.to_string())
    }
}

// --- the answers -------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Folder,
    Link,
    Other,
}

/// One result of a search reply, with its `details` (when the reply had them).
#[derive(Clone, Debug, PartialEq)]
pub struct AmsEntry {
    /// The raw path bytes.
    pub path: Vec<u8>,
    /// Where the name begins in `path` (kept inside it).
    pub name_start: usize,
    pub kind: EntryKind,
    pub score: Option<f64>,
    /// `[start, end)` byte ranges of the name (`path[name_start..]`) that matched; empty ones dropped, kept inside it.
    pub ranges: Vec<(usize, usize)>,
    pub mime: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AmsReply {
    Results { id: Option<u64>, total: u64, entries: Vec<AmsEntry> },
    /// The server's `error` (a bad query; `"Query cancelled"` when a newer request of the session stopped this one).
    Error(String),
}

/// The server's text when a newer request of the same session stopped this one: no answer, not a failure.
pub const AMS_CANCELLED: &str = "Query cancelled";

/// Reads a reply line. A non-null `error` wins; else `search` must hold `entries` (each with a byte-array `path`);
/// `details` may be missing, null, or shorter than the entries (those then have no score, ranges or MIME type).
pub fn parse_reply(line: &str) -> Result<AmsReply, String> {
    let v = parse_json(line.trim())?;
    if let Some(e) = v.get("error").and_then(Json::as_str) {
        return Ok(AmsReply::Error(e.to_string()));
    }
    let search = v.get("search").filter(|s| **s != Json::Null).ok_or("no search in the reply")?;
    let raw = search.get("entries").and_then(Json::as_array).ok_or("no entries in the reply")?;
    let details: &[Json] = search.get("details").and_then(Json::as_array).unwrap_or(&[]);
    let mut entries = Vec::with_capacity(raw.len());
    for (i, e) in raw.iter().enumerate() {
        let bytes = e.get("path").and_then(Json::as_array).ok_or("an entry has no path")?;
        let path = bytes.iter().map(|b| b.as_u64().filter(|b| *b <= 255).map(|b| b as u8)).collect::<Option<Vec<u8>>>().ok_or("a path byte is not 0..255")?;
        let name_start = e.get("name_start").and_then(Json::as_u64).map_or(0, |n| (n as usize).min(path.len()));
        let kind = match e.get("kind").and_then(Json::as_str) {
            Some("file") => EntryKind::File,
            Some("folder") => EntryKind::Folder,
            Some("link") => EntryKind::Link,
            _ => EntryKind::Other,
        };
        let d = details.get(i);
        let name_len = path.len() - name_start;
        let ranges = d
            .and_then(|d| d.get("ranges"))
            .and_then(Json::as_array)
            .map(|rs| {
                rs.iter()
                    .filter_map(|r| {
                        let r = r.as_array()?;
                        let (a, b) = (r.first()?.as_u64()? as usize, r.get(1)?.as_u64()? as usize);
                        let (a, b) = (a.min(name_len), b.min(name_len));
                        (a < b).then_some((a, b))
                    })
                    .collect()
            })
            .unwrap_or_default();
        entries.push(AmsEntry {
            path,
            name_start,
            kind,
            score: d.and_then(|d| d.get("score")).and_then(Json::as_f64),
            ranges,
            mime: d.and_then(|d| d.get("mime")).and_then(Json::as_str).map(str::to_string),
        });
    }
    Ok(AmsReply::Results { id: search.get("id").and_then(Json::as_u64), total: search.get("total").and_then(Json::as_u64).unwrap_or(entries.len() as u64), entries })
}

// --- the Apps tab through Amalgam's `search_apps` (roadmap "Amalgam app search (agreed contract)") ---------------
// The local matcher (`match_apps`) still answers first, at once, on every key; Amalgam's answer, a few ms later, replaces
// it when it comes (`apps_outcome`). So typing works whatever the socket does: not ready yet, gone, slow or erroring.

/// The Apps tab's own session: a newer app search stops an older one still running on the server, never a file search
/// (those keep `AMS_SESSION`; sessions are independent, socket-protocol.md).
pub const AMS_APPS_SESSION: &str = "launcher-apps";
/// At most this many apps per answer (the local filter has no limit either; ~236 apps here).
pub const AMS_APPS_LIMIT: usize = 2000;
/// An app search not answered by then is given up (the local matches stay; search_apps takes ~5 ms).
pub const AMS_APPS_TIMEOUT_MS: u64 = 500;

/// The request line of an app search (`id`: the query's generation, echoed back).
pub fn apps_request(query: &str, mode: AmsMode, id: u64) -> String {
    format!(
        "{{\"command\":\"search_apps\",\"query\":\"{}\",\"mode\":\"{}\",\"sort\":\"relevance\",\"descending\":false,\"limit\":{AMS_APPS_LIMIT},\"offset\":0,\"actions\":false,\"details\":true,\"session\":\"{AMS_APPS_SESSION}\",\"id\":{id}}}\n",
        normandy_common::menu_client::escape_json(query),
        mode.as_str()
    )
}

/// Whether the Apps tab asks Amalgam for `query`: in Apps, with text, and only once its socket answers (`Ready`). While
/// it is still being looked for or started (the 2 s start window) or unavailable, the local matcher alone answers.
pub fn apps_from_amalgam(mode: crate::layout::Mode, query: &str, avail: AmsAvail) -> bool {
    mode == crate::layout::Mode::Apps && !query.trim().is_empty() && avail == AmsAvail::Ready
}

/// One item of a `search_apps` answer, as far as the launcher needs it (it keeps its own `Data` for launching, icons,
/// pins and menus: the item only says WHICH app, in what order, and what of its name matched).
#[derive(Clone, Debug, PartialEq)]
pub struct AmsApp {
    /// The desktop-file id (`org.kde.kate.desktop`).
    pub id: String,
    /// The localised name the ranges are in.
    pub name: String,
    /// `detail.ranges`: `[start, end)` byte ranges of `name` (unchecked; see `checked_ranges`).
    pub ranges: Vec<(usize, usize)>,
    /// A jump-list action that matched (never asked for: `actions` is false), not the app itself.
    pub action: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AppsReply {
    /// The items, the echoed id, and `status.apps.count` (how many apps Amalgam knows).
    Items { id: Option<u64>, items: Vec<AmsApp>, count: Option<u64> },
    Error(String),
}

/// Reads a `search_apps` reply line: a non-null `error` wins; else `apps.items` (each with a string `id`).
pub fn parse_apps_reply(line: &str) -> Result<AppsReply, String> {
    let v = parse_json(line.trim())?;
    if let Some(e) = v.get("error").and_then(Json::as_str) {
        return Ok(AppsReply::Error(e.to_string()));
    }
    let apps = v.get("apps").filter(|a| **a != Json::Null).ok_or("no apps in the reply")?;
    let raw = apps.get("items").and_then(Json::as_array).ok_or("no items in the reply")?;
    let mut items = Vec::with_capacity(raw.len());
    for it in raw {
        let id = it.get("id").and_then(Json::as_str).ok_or("an item has no id")?;
        let ranges = it
            .get("detail")
            .and_then(|d| d.get("ranges"))
            .and_then(Json::as_array)
            .map(|rs| {
                rs.iter()
                    .filter_map(|r| {
                        let r = r.as_array()?;
                        Some((r.first()?.as_u64()? as usize, r.get(1)?.as_u64()? as usize))
                    })
                    .collect()
            })
            .unwrap_or_default();
        items.push(AmsApp {
            id: id.to_string(),
            name: it.get("name").and_then(Json::as_str).unwrap_or("").to_string(),
            ranges,
            action: it.get("action").is_some_and(|a| *a != Json::Null),
        });
    }
    let count = v.get("status").and_then(|s| s.get("apps")).and_then(|a| a.get("count")).and_then(Json::as_u64);
    Ok(AppsReply::Items { id: apps.get("id").and_then(Json::as_u64), items, count })
}

/// Amalgam's highlight, if it fits the name we show: `theirs` (the name it matched) must be exactly `ours`, and every range
/// non-empty, inside the name and on character boundaries. Sorted and merged; None when anything is off (the data is
/// another program's: never trusted to index our string).
pub fn checked_ranges(ours: &str, theirs: &str, ranges: &[(usize, usize)]) -> Option<Vec<(usize, usize)>> {
    let fits = ours == theirs && ranges.iter().all(|&(a, b)| a < b && b <= ours.len() && ours.is_char_boundary(a) && ours.is_char_boundary(b));
    fits.then(|| merge_ranges(ranges.to_vec()))
}

/// Our own highlight of `name`, as the local matcher gives it: the query's words (Exact); the letters in order when that
/// finds none (Fuzzy and Both, whose fuzzy-only matches have no whole word in the name).
fn own_ranges(query: &str, mode: AmsMode, name: &str) -> Vec<(usize, usize)> {
    let words = word_ranges(query, name);
    if !words.is_empty() || mode == AmsMode::Exact {
        return words;
    }
    subsequence(query, name).map(|m| m.1).unwrap_or_default()
}

/// Amalgam's items as the Apps tab's hits, in Amalgam's order: each item is the app of `Data::apps` with the same desktop
/// id (`ids[i]`, "" for none), its highlight Amalgam's when it fits (`checked_ranges`, non-empty), else our own. Items not
/// in our list are left out and returned (to be logged); actions and repeats are skipped. `score` counts down (the order).
pub fn map_ams_apps(items: &[AmsApp], ids: &[String], names: &[&str], query: &str, mode: AmsMode) -> (Vec<AppHit>, Vec<String>) {
    let index: HashMap<&str, usize> = ids.iter().enumerate().filter(|(_, id)| !id.is_empty()).map(|(i, id)| (id.as_str(), i)).collect();
    let (mut hits, mut unknown) = (Vec::with_capacity(items.len()), Vec::new());
    let mut seen: HashSet<usize> = HashSet::new();
    let n = items.len();
    for (k, it) in items.iter().enumerate() {
        if it.action {
            continue;
        }
        let Some(&i) = index.get(it.id.as_str()) else {
            unknown.push(it.id.clone());
            continue;
        };
        if !seen.insert(i) {
            continue;
        }
        let name = names.get(i).copied().unwrap_or("");
        let ranges = checked_ranges(name, &it.name, &it.ranges).filter(|r| !r.is_empty()).unwrap_or_else(|| own_ranges(query, mode, name));
        hits.push(AppHit { index: i, score: (n - k) as f64, ranges });
    }
    (hits, unknown)
}

/// The desktop id of each app of `data` (same order; "" for an entry that is not an installed application) and its name.
pub fn app_ids_and_names(data: &Data) -> (Vec<String>, Vec<&str>) {
    ((0..data.apps.len()).map(|i| data.app_id(i)).collect(), data.apps.iter().map(|e| e.name.as_str()).collect())
}

/// What to do with an app search's answer.
#[derive(Clone, Debug, PartialEq)]
pub enum AppsOutcome {
    /// Show these hits (Amalgam answered); `unknown`: its ids we do not have; `count`: how many apps it knows.
    Use { hits: Vec<AppHit>, unknown: Vec<String>, count: Option<u64> },
    /// Amalgam did not answer usefully (`why`, for the log): the local matches already shown stay.
    Local(String),
    /// Nothing to do: the query (or the tab) moved on, the id is an older one, or a newer request cancelled it.
    Drop,
}

/// The pure decision for an app search's answer (`answer`: the reply line, or why there is none). `current`: the query
/// it was sent for is still the one typed, in the Apps tab (the generation and the tab; see `SearchState::accept`).
pub fn apps_outcome(answer: Result<&str, String>, gen: u64, current: bool, query: &str, mode: AmsMode, ids: &[String], names: &[&str]) -> AppsOutcome {
    if !current {
        return AppsOutcome::Drop;
    }
    let line = match answer {
        Ok(line) => line,
        Err(why) => return AppsOutcome::Local(why),
    };
    match parse_apps_reply(line) {
        Ok(AppsReply::Items { id: Some(id), .. }) if id != gen => AppsOutcome::Drop,
        Ok(AppsReply::Items { items, count, .. }) => {
            let (hits, unknown) = map_ams_apps(&items, ids, names, query, mode);
            AppsOutcome::Use { hits, unknown, count }
        }
        Ok(AppsReply::Error(e)) if e == AMS_CANCELLED => AppsOutcome::Drop,
        Ok(AppsReply::Error(e)) => AppsOutcome::Local(format!("Amalgam: {e}")),
        Err(e) => AppsOutcome::Local(format!("unreadable reply: {e}")),
    }
}

/// The name bytes as display text (invalid UTF-8 becomes U+FFFD, as `from_utf8_lossy` does) and `ranges` (byte ranges of
/// the bytes) moved onto that text: sorted, merged, and widened to whole characters (a range that starts or ends inside
/// a character covers all of it).
pub fn display_name(bytes: &[u8], ranges: &[(usize, usize)]) -> (String, Vec<(usize, usize)>) {
    let mut text = String::with_capacity(bytes.len());
    // map[i]: where raw byte i starts in `text`; map[len]: the end
    let mut map: Vec<usize> = Vec::with_capacity(bytes.len() + 1);
    for chunk in bytes.utf8_chunks() {
        for j in 0..chunk.valid().len() {
            map.push(text.len() + j);
        }
        text.push_str(chunk.valid());
        if !chunk.invalid().is_empty() {
            for _ in chunk.invalid() {
                map.push(text.len());
            }
            text.push('\u{fffd}');
        }
    }
    map.push(text.len());
    let floor = |mut i: usize| {
        while !text.is_char_boundary(i) {
            i -= 1;
        }
        i
    };
    let ceil = |mut i: usize| {
        while !text.is_char_boundary(i) {
            i += 1;
        }
        i
    };
    let mut out: Vec<(usize, usize)> = ranges
        .iter()
        .filter(|(a, b)| a < b)
        .map(|&(a, b)| {
            let (a, b) = (a.min(bytes.len()), b.min(bytes.len()));
            // a range ending inside an invalid sequence still covers its whole replacement character
            let end = if b > 0 && b < bytes.len() && map[b] == map[b - 1] { ceil(map[b] + 1) } else { ceil(map[b]) };
            (floor(map[a]), end.min(text.len()))
        })
        .filter(|(a, b)| a < b)
        .collect();
    out.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(out.len());
    for (a, b) in out {
        match merged.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    (text, merged)
}

/// `path` for the card's bottom line: the folder the entry is in, with the home folder as `~`.
fn folder_text(folder: &[u8], home: &[u8]) -> String {
    let folder = match folder {
        [] => b"/".as_slice(),
        [rest @ .., b'/'] if !rest.is_empty() => rest,
        f => f,
    };
    let home = home.strip_suffix(b"/").unwrap_or(home);
    let shown = match folder.strip_prefix(home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with(b"/")) => [b"~".as_slice(), rest].concat(),
        _ => folder.to_vec(),
    };
    String::from_utf8_lossy(&shown).into_owned()
}

/// The result cards for a reply's entries, in the server's order (its Relevance; `relevance` counts down so `merge`
/// keeps it). The key is the file's URI, like the runners' file hits, so the same file is never shown twice.
pub fn ams_hits(entries: &[AmsEntry], home: &std::path::Path) -> Vec<Hit> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let n = entries.len();
    entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let (name, ranges) = display_name(&e.path[e.name_start..], &e.ranges);
            let path = std::path::PathBuf::from(std::ffi::OsString::from_vec(e.path.clone()));
            let folder = e.kind == EntryKind::Folder;
            let icon: gio::Icon = match (folder, e.mime.as_deref()) {
                (true, _) => gio::ThemedIcon::from_names(&["folder", "inode-directory"]).upcast(),
                (false, Some(mime)) => gio::content_type_get_icon(mime),
                (false, None) => icon_from_name(""),
            };
            let icon = Some(icon);
            let category = match e.kind {
                EntryKind::Folder => "Folder",
                EntryKind::Link => "Link",
                EntryKind::File | EntryKind::Other => "File",
            };
            Hit {
                key: gio::File::for_path(&path).uri().trim_end_matches('/').to_string(),
                subtext: folder_text(&e.path[..e.name_start], home.as_os_str().as_bytes()),
                name: if name.is_empty() { String::from_utf8_lossy(&e.path).into_owned() } else { name },
                category: category.to_string(),
                icon_key: icon_key(&icon),
                icon,
                relevance: (n - i) as f64,
                source: HitSource::File { path, folder, ranges },
            }
        })
        .collect()
}

// --- who runs the server: the pure state machine (the launcher's glue runs its commands) -------------------------

/// Our `ams daemon` child, as far as the state machine knows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Child {
    #[default]
    None,
    /// Spawned, its socket has not answered yet.
    Starting,
    /// Its socket answered (the peer of a connection was our child's pid).
    Up,
    /// Told to stop (`shutdown` or SIGTERM); a new server waits until it has exited.
    Stopping,
}

/// What the glue must do next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerCmd {
    /// Try to connect to the socket now (answer with `probed`).
    Probe,
    /// The same, `AMS_POLL_MS` from now (while our child starts).
    ProbeSoon,
    /// Start `ams daemon` (answer with `spawn_failed` if it could not be started), arm the `AMS_START_TIMEOUT_MS` timer,
    /// and look at the socket `AMS_POLL_MS` later (that look counts as the probe in flight).
    Spawn,
    /// Send `{"command":"shutdown"}` to OUR child's socket (the glue checks the peer pid once more).
    Shutdown,
    /// Send our child SIGTERM (a clean stop too since Amalgam's 2026-11-21 update).
    Terminate,
    /// The socket answers: a search waiting for it goes now.
    Ready,
    /// No server this time: a waiting search falls back (or shows "Amalgam unavailable").
    Unavailable,
}

/// Who owns Amalgam's server while the launcher is open, as a pure state machine (`launcher/src/lib.rs` runs its
/// commands). The rules (owner, 2026-11-21): the server runs only while the launcher is shown; a socket that already
/// answers is used as is and never shut down (it belongs to an Amalgam window, TUI or daemon); our own child is started
/// only when no socket answers, never while one does, never twice at once, and stopped when the launcher has hidden.
/// "Ours" is decided by the socket's peer pid (SO_PEERCRED) being our child's pid, not by who answered first.
#[derive(Debug, Default)]
pub struct ServerLife {
    shown: bool,
    child: Child,
    probing: bool,
    /// A socket answered that is not our child's.
    foreign: bool,
    avail: AmsAvail,
    /// This show already had a failed start (could not spawn, timed out, or the child exited before it answered): no
    /// new spawn until the next show, so a broken `ams` is not started again on every key.
    start_failed: bool,
}

impl ServerLife {
    pub fn avail(&self) -> AmsAvail {
        self.avail
    }

    #[cfg_attr(not(test), allow(dead_code))] // the glue keeps the child itself; the tests read the machine's view
    pub fn child(&self) -> Child {
        self.child
    }

    /// Whether the socket that answers is someone else's (never shut down).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn foreign(&self) -> bool {
        self.foreign
    }

    fn probe(&mut self) -> Vec<ServerCmd> {
        if self.probing {
            return Vec::new();
        }
        self.probing = true;
        vec![ServerCmd::Probe]
    }

    /// The launcher starts showing (with the unfold): find the socket, or start a server.
    pub fn show(&mut self) -> Vec<ServerCmd> {
        self.shown = true;
        self.start_failed = false;
        match self.child {
            // shown again before the fold finished: nothing was stopped
            Child::Up => {
                self.avail = AmsAvail::Ready;
                Vec::new()
            }
            // still starting, or still stopping: wait for it (`probed` / `child_exited`)
            Child::Starting | Child::Stopping => {
                self.avail = AmsAvail::Starting;
                Vec::new()
            }
            Child::None => {
                self.avail = AmsAvail::Starting;
                self.foreign = false;
                self.probe()
            }
        }
    }

    /// A probe ended: `answered` (the socket accepted a connection), `ours` (its peer is our child).
    pub fn probed(&mut self, answered: bool, ours: bool) -> Vec<ServerCmd> {
        self.probing = false;
        if !self.shown || self.child == Child::Stopping {
            return Vec::new();
        }
        if answered {
            if ours && matches!(self.child, Child::Starting | Child::Up) {
                self.child = Child::Up;
                self.foreign = false;
            } else {
                // someone else's server (our child, if one is starting, will see it and exit by itself)
                self.foreign = true;
            }
            self.avail = AmsAvail::Ready;
            return vec![ServerCmd::Ready];
        }
        match self.child {
            Child::None if self.start_failed => {
                self.avail = AmsAvail::Unavailable;
                vec![ServerCmd::Unavailable]
            }
            Child::None => {
                self.child = Child::Starting;
                self.avail = AmsAvail::Starting;
                // the spawn starts the polling itself (its first look `AMS_POLL_MS` later): one poll chain only
                self.probing = true;
                vec![ServerCmd::Spawn]
            }
            // keep trying until it answers or the start timer gives up
            Child::Starting if self.avail == AmsAvail::Unavailable => Vec::new(),
            Child::Starting | Child::Up => {
                self.avail = AmsAvail::Starting;
                self.probing = true;
                vec![ServerCmd::ProbeSoon]
            }
            Child::Stopping => Vec::new(),
        }
    }

    /// The spawn itself failed (no such file, ...).
    pub fn spawn_failed(&mut self) -> Vec<ServerCmd> {
        self.child = Child::None;
        self.probing = false;
        self.start_failed = true;
        self.avail = AmsAvail::Unavailable;
        vec![ServerCmd::Unavailable]
    }

    /// `AMS_START_TIMEOUT_MS` after the spawn: if it still has not answered, this show goes without it. The child is left
    /// running (it is stopped after the hide like any of ours) but no longer polled, and no search asks it until the next
    /// show, so a server that comes up later than 2 s goes unused this time.
    pub fn start_timed_out(&mut self) -> Vec<ServerCmd> {
        if self.child != Child::Starting || self.avail == AmsAvail::Ready {
            return Vec::new();
        }
        self.start_failed = true;
        self.avail = AmsAvail::Unavailable;
        vec![ServerCmd::Unavailable]
    }

    /// Our child exited (shut down, SIGTERM, its idle exit, a crash, or exit 2: another server was there).
    pub fn child_exited(&mut self) -> Vec<ServerCmd> {
        let was = std::mem::take(&mut self.child);
        if was == Child::Starting {
            self.start_failed = true;
        }
        if !self.shown || (self.foreign && self.avail == AmsAvail::Ready) {
            return Vec::new();
        }
        // shown: look again (a reshow during the shutdown starts a new server now; an idle exit restarts it)
        self.avail = AmsAvail::Starting;
        self.foreign = false;
        self.probing = false;
        self.probe()
    }

    /// A search could not connect: the server went away (its idle exit, or a foreign one closed). Look again; the glue
    /// retries that search once when `Ready` comes.
    pub fn search_failed(&mut self) -> Vec<ServerCmd> {
        if !self.shown || self.child == Child::Stopping {
            return Vec::new();
        }
        self.avail = AmsAvail::Starting;
        self.foreign = false;
        self.probe()
    }

    /// The launcher has finished hiding (the fold is over): our child stops; a foreign server is left alone.
    pub fn hidden(&mut self) -> Vec<ServerCmd> {
        self.shown = false;
        self.foreign = false;
        self.probing = false;
        self.avail = AmsAvail::Starting;
        match self.child {
            Child::Up => {
                self.child = Child::Stopping;
                vec![ServerCmd::Shutdown]
            }
            Child::Starting => {
                self.child = Child::Stopping;
                vec![ServerCmd::Terminate]
            }
            Child::None | Child::Stopping => Vec::new(),
        }
    }

    /// The module stops (its window goes): our child, if any, is sent SIGTERM at once.
    pub fn stop(&mut self) -> Vec<ServerCmd> {
        self.shown = false;
        match self.child {
            Child::Up | Child::Starting | Child::Stopping => {
                self.child = Child::Stopping;
                vec![ServerCmd::Terminate]
            }
            Child::None => Vec::new(),
        }
    }
}

// --- the socket (asynchronous, on the main loop) -----------------------------------------------------------------

/// Where the socket is when `ams paths` has not said (Amalgam's `store::default_dir`: $XDG_CACHE_HOME/amalgam-search;
/// the protocol's long-path rule moves it under $XDG_RUNTIME_DIR, which only `ams paths` knows the name of).
pub fn default_socket_path() -> std::path::PathBuf {
    glib::user_cache_dir().join("amalgam-search").join("search.sock")
}

/// The `search_socket` of `ams paths`'s JSON output.
pub fn socket_from_paths_output(text: &str) -> Option<std::path::PathBuf> {
    parse_json(text.trim()).ok()?.get("search_socket")?.as_str().filter(|s| s.starts_with('/')).map(std::path::PathBuf::from)
}

/// Why a request failed.
#[derive(Debug)]
pub enum AmsError {
    /// Nothing accepted the connection (no server, or a stale socket file).
    Connect(glib::Error),
    /// Connected, but sending or reading failed.
    Io(String),
}

impl std::fmt::Display for AmsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AmsError::Connect(e) => write!(f, "could not connect: {e}"),
            AmsError::Io(e) => f.write_str(e),
        }
    }
}

/// Connects to the socket; the connection and the server's pid (SO_PEERCRED; None if it cannot be read).
async fn ams_connect(path: &std::path::Path) -> Result<(gio::SocketConnection, Option<i32>), glib::Error> {
    let client = gio::SocketClient::new();
    let address = gio::UnixSocketAddress::new(path);
    let conn = client.connect_future(&address).await?;
    let pid = conn.socket().credentials().ok().and_then(|c| c.unix_pid().ok());
    Ok((conn, pid))
}

/// Whether the socket accepts a connection now, and the server's pid. The connection is closed at once, unused.
pub async fn ams_probe(path: std::path::PathBuf) -> Option<Option<i32>> {
    let (conn, pid) = ams_connect(&path).await.ok()?;
    let _ = conn.close_future(glib::Priority::DEFAULT).await;
    Some(pid)
}

/// Sends one request line and reads the one answer line (the server then closes). `expect_pid`: only send when the
/// server's pid is this one (the shutdown, which must never reach someone else's server).
pub async fn ams_exchange(path: std::path::PathBuf, request: String, expect_pid: Option<i32>) -> Result<String, AmsError> {
    let (conn, pid) = ams_connect(&path).await.map_err(AmsError::Connect)?;
    if expect_pid.is_some() && pid != expect_pid {
        let _ = conn.close_future(glib::Priority::DEFAULT).await;
        return Err(AmsError::Io(format!("the socket's server is pid {pid:?}, not our child {expect_pid:?}; nothing sent")));
    }
    conn.output_stream().write_all_future(request.into_bytes(), glib::Priority::DEFAULT).await.map_err(|(_, e)| AmsError::Io(e.to_string()))?;
    let input = gio::DataInputStream::new(&conn.input_stream());
    let line = input.read_line_utf8_future(glib::Priority::DEFAULT).await.map_err(|e| AmsError::Io(e.to_string()))?;
    let _ = conn.close_future(glib::Priority::DEFAULT).await;
    line.map(|l| l.to_string()).ok_or_else(|| AmsError::Io("the server closed without an answer".into()))
}

/// Starts `ams daemon --exit-when-idle 120` (foreground, no fork; never `--root`): stdout / stderr to /dev/null, stdin
/// /dev/null (GSubprocess's default), and tied to the launcher with PR_SET_PDEATHSIG (`tie_to_parent`), so the kernel
/// sends it SIGTERM if the launcher dies in any way.
pub fn spawn_ams() -> Result<gio::Subprocess, glib::Error> {
    let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE);
    normandy_common::audio::tie_to_parent(&launcher);
    let ams = ams_binary();
    launcher.spawn(&[ams.as_os_str(), std::ffi::OsStr::new("daemon"), std::ffi::OsStr::new("--exit-when-idle"), std::ffi::OsStr::new(AMS_IDLE_EXIT_SECS)])
}

/// Where `resolve_ams` found `ams` (logged once at the start).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AmsFrom {
    /// launcher.conf `ams = /path` (taken as given, even if the file is missing: the spawn error then names it).
    Conf,
    /// `ams` on $PATH.
    Path,
    /// Not on $PATH, but ~/.local/bin/ams exists (a D-Bus-activated launcher may not have ~/.local/bin on its PATH).
    LocalBin,
    /// Nowhere: plain `ams`, which will fail to start with a clear message.
    NotFound,
}

/// The `ams = /path` line of a launcher.conf text (the last non-empty one wins; a leading `~/` is the home folder).
pub fn ams_from_conf(text: &str, home: &std::path::Path) -> Option<std::path::PathBuf> {
    crate::view::last_conf_value(text, "ams", |v| {
        let v = v.trim();
        if v.is_empty() {
            None
        } else if let Some(rest) = v.strip_prefix("~/") {
            Some(home.join(rest))
        } else {
            Some(std::path::PathBuf::from(v))
        }
    })
}

/// Lookup order for `ams`: the launcher.conf override, then `ams` on $PATH (`on_path`), then ~/.local/bin/ams if
/// `local_bin_exists`, else plain `ams`. Pure, so it is tested without touching the machine.
pub fn resolve_ams(
    conf: &str,
    home: &std::path::Path,
    on_path: impl Fn(&str) -> Option<std::path::PathBuf>,
    local_bin_exists: impl Fn(&std::path::Path) -> bool,
) -> (std::path::PathBuf, AmsFrom) {
    if let Some(p) = ams_from_conf(conf, home) {
        return (p, AmsFrom::Conf);
    }
    if let Some(p) = on_path("ams") {
        return (p, AmsFrom::Path);
    }
    let local = home.join(".local/bin/ams");
    if local_bin_exists(&local) {
        return (local, AmsFrom::LocalBin);
    }
    (std::path::PathBuf::from("ams"), AmsFrom::NotFound)
}

/// The `ams` to run, looked up once (launcher.conf `ams = /path`, else `ams` on $PATH via `glib::find_program_in_path`,
/// else ~/.local/bin/ams) and logged once.
pub fn ams_binary() -> std::path::PathBuf {
    static FOUND: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    FOUND
        .get_or_init(|| {
            let home = glib::home_dir();
            let (path, from) = resolve_ams(&crate::load_conf(), &home, |name| glib::find_program_in_path(name), |p| p.is_file());
            eprintln!("normandy-launcher: ams = {} ({from:?}; launcher.conf `ams = /path` overrides, else $PATH)", path.display());
            path
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    const AMALGAM: &str = "[Desktop Entry]\nName=Amalgam Search\nName[de]=Amalgam Suche\nType=Service\n\
        X-KDE-PluginInfo-Name=amalgam-search\nX-KDE-PluginInfo-EnabledByDefault=true\nX-Plasma-API=DBus\n\
        X-Plasma-DBusRunner-Service=io.github.terminus_star.Amalgam.SearchProvider\n\
        X-Plasma-DBusRunner-Path=/io/github/terminus_star/Amalgam/KRunner\nX-Plasma-Runner-Min-Letter-Count=3\n";

    const TABS: &str = "[Desktop Entry]\nName=Browser Tabs\nX-KDE-PluginInfo-Name=browsertabs\nX-Plasma-API=DBus\n\
        X-Plasma-DBusRunner-Service=org.kde.plasma.browser_integration*\nX-Plasma-DBusRunner-Path=/TabsRunner\n";

    fn spec(id: &str) -> RunnerSpec {
        RunnerSpec { id: id.into(), title: id.into(), service: format!("org.test.{id}"), path: "/runner".into(), min_letters: 0, enabled_by_default: true }
    }

    fn hit(key: &str, name: &str, relevance: f64) -> Hit {
        Hit {
            key: key.into(),
            name: name.into(),
            category: "File".into(),
            subtext: String::new(),
            icon: None,
            icon_key: String::new(),
            relevance,
            source: HitSource::Runner { service: "s".into(), path: "/p".into(), id: key.into(), files: true },
        }
    }

    #[test]
    fn runner_files_are_parsed() {
        let r = parse_runner(AMALGAM).unwrap();
        assert_eq!((r.id.as_str(), r.title.as_str(), r.min_letters), ("amalgam-search", "Amalgam Search", 3), "the localised Name is skipped");
        assert_eq!(r.service, "io.github.terminus_star.Amalgam.SearchProvider");
        assert_eq!(r.path, "/io/github/terminus_star/Amalgam/KRunner");
        assert!(!r.is_wildcard() && r.is_file_source() && r.enabled_by_default);
        let tabs = parse_runner(TABS).unwrap();
        assert!(tabs.is_wildcard(), "the browser integration name ends with *");
        assert_eq!((tabs.min_letters, tabs.is_file_source()), (0, false));
        assert_eq!(parse_runner("[Desktop Entry]\nX-Plasma-API=Plasma\nX-KDE-PluginInfo-Name=x\n"), None, "not a D-Bus runner");
        assert_eq!(parse_runner("[Desktop Entry]\nX-Plasma-API=DBus\nX-KDE-PluginInfo-Name=x\n"), None, "no bus name");
        assert!(parse_runner("[Other]\nX-Plasma-API=DBus\n").is_none());
        let off = parse_runner(&AMALGAM.replace("EnabledByDefault=true", "EnabledByDefault=false")).unwrap();
        assert!(!off.enabled_by_default);
    }

    #[test]
    fn ams_is_found_by_override_then_path_then_local_bin() {
        use std::path::{Path, PathBuf};
        let home = Path::new("/h");
        // the override line
        assert_eq!(ams_from_conf("", home), None);
        assert_eq!(ams_from_conf("ams =", home), None, "empty value");
        assert_eq!(ams_from_conf("width = 9", home), None);
        assert_eq!(ams_from_conf("ams = /opt/ams # mine", home), Some(PathBuf::from("/opt/ams")));
        assert_eq!(ams_from_conf("ams = ~/bin/ams", home), Some(PathBuf::from("/h/bin/ams")), "~/ is the home folder");
        assert_eq!(ams_from_conf("ams = /a\nams = /b", home), Some(PathBuf::from("/b")), "last wins");
        assert_eq!(ams_from_conf("ams = /a\nams =", home), Some(PathBuf::from("/a")), "an empty later line changes nothing");
        assert_eq!(ams_from_conf("# ams = /a", home), None, "commented out");
        assert_eq!(ams_from_conf("amalgam_mode = fuzzy", home), None, "only the key ams");
        // the order
        let path = |n: &str| (n == "ams").then(|| PathBuf::from("/usr/bin/ams"));
        let none = |_: &str| None;
        let yes = |_: &Path| true;
        let no = |_: &Path| false;
        assert_eq!(resolve_ams("ams = /x/ams", home, path, yes), (PathBuf::from("/x/ams"), AmsFrom::Conf), "override beats PATH");
        assert_eq!(resolve_ams("", home, path, yes), (PathBuf::from("/usr/bin/ams"), AmsFrom::Path), "PATH beats ~/.local/bin");
        assert_eq!(resolve_ams("", home, none, yes), (PathBuf::from("/h/.local/bin/ams"), AmsFrom::LocalBin));
        assert_eq!(resolve_ams("", home, none, no), (PathBuf::from("ams"), AmsFrom::NotFound));
    }

    #[test]
    fn krunnerrc_switches_runners() {
        let rc = "[General]\nbaloosearchEnabled=true\n\n[Plugins]\nbaloosearchEnabled=false\nwindowsEnabled = true\n";
        assert!(!runner_enabled(rc, "baloosearch", true), "off in [Plugins]; the same key in another group does not count");
        assert!(runner_enabled(rc, "windows", false), "on in [Plugins] over a default of off");
        assert!(runner_enabled(rc, "amalgam-search", true), "no line: the default");
        assert!(!runner_enabled(rc, "browsertabs", false));
        assert!(runner_enabled("", "x", true));
    }

    #[test]
    fn wildcard_services_match_by_prefix() {
        let names: Vec<String> = ["org.kde.KWin", ":1.20", "org.kde.plasma.browser_integration.4242", "org.kde.plasma.browser_integration", "org.kde.plasma.browser_integrationX.9", "org.other"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(expand_wildcard("org.kde.plasma.browser_integration*", &names), ["org.kde.plasma.browser_integration.4242", "org.kde.plasma.browser_integration", "org.kde.plasma.browser_integrationX.9"]);
        assert!(expand_wildcard("org.nothing*", &names).is_empty());
    }

    #[test]
    fn the_plan_follows_mode_length_and_minimum_letters() {
        use crate::layout::Mode;
        let mut amalgam = spec("amalgam-search");
        amalgam.min_letters = 3;
        let runners = vec![amalgam, spec("windows")];
        assert!(plan_runners(&runners, Mode::Search, "a").is_empty(), "under two characters nothing is asked");
        assert_eq!(plan_runners(&runners, Mode::Search, "ab").len(), 1, "Amalgam waits for its third letter");
        assert_eq!(plan_runners(&runners, Mode::Search, " abc ").len(), 2);
        assert_eq!(plan_runners(&runners, Mode::Files, "abc").iter().map(|(o, _)| *o).collect::<Vec<_>>(), [0], "Files asks the file sources only");
        assert!(plan_runners(&runners, Mode::Apps, "abc").is_empty(), "Apps asks no runner");
    }

    #[test]
    fn matches_are_parsed() {
        let mut props: HashMap<String, glib::Variant> = HashMap::new();
        props.insert("category".into(), "Files".to_variant());
        props.insert("subtext".into(), "~/Projects/amalgam-search".to_variant());
        props.insert("urls".into(), vec!["file:///home/x/a.md".to_string()].to_variant());
        let raw: Vec<RawMatch> = vec![("file:///home/x/a.md".into(), "a.md".into(), "text-markdown".into(), 30, 0.9, props)];
        let reply = (raw,).to_variant();
        let hits = parse_matches(&reply, &parse_runner(AMALGAM).unwrap(), "io.github.terminus_star.Amalgam.SearchProvider");
        assert_eq!(hits.len(), 1);
        let h = &hits[0];
        assert_eq!((h.name.as_str(), h.category.as_str(), h.subtext.as_str()), ("a.md", "File", "~/Projects/amalgam-search"));
        assert_eq!(h.key, "file:///home/x/a.md");
        assert!(h.can_show_in_folder() && (h.relevance - 0.9).abs() < 1e-9);
        assert!(parse_matches(&"junk".to_variant(), &spec("x"), "s").is_empty(), "a reply of another shape gives nothing");
    }

    #[test]
    fn categories_and_keys() {
        assert_eq!(category_of(true, "folder-documents", "Files", "Amalgam"), "Folder");
        assert_eq!(category_of(true, "inode-directory", "", "Amalgam"), "Folder");
        assert_eq!(category_of(true, "text-markdown", "Files", "Amalgam"), "File");
        assert_eq!(category_of(false, "x", "Tab", "Browser Tabs"), "Tab");
        assert_eq!(category_of(false, "x", "", "Browser Tabs"), "Browser Tabs");
        assert_eq!(url_key(&["file:///a/b/".to_string()], "s", "id"), "file:///a/b");
        assert_eq!(url_key(&[], "s", "file:///a/b"), "file:///a/b");
        assert_eq!(url_key(&[], "svc", "42"), "svc:42");
    }

    fn fields<'a>(name: &'a str, generic: &'a str, keywords: &'a [String], categories: &'a [String]) -> AppFields<'a> {
        AppFields { name, name_plain: name, generic, keywords, categories }
    }

    fn score(query: &str, f: &AppFields) -> f64 {
        score_app(query, f).map_or(-1.0, |m| m.relevance())
    }

    #[test]
    fn the_scorer_follows_the_services_runner() {
        let none: Vec<String> = vec![];
        let fire_kw = vec!["firewall".to_string(), "network".to_string()];
        let firefox = fields("Firefox", "Web Browser", &none, &none);
        let fw = fields("Network Guard", "Security", &fire_kw, &none);
        assert_eq!(score_app("firefox", &firefox).unwrap().tier, 2, "the whole name is the top tier");
        assert_eq!(score_app("FIREFOX", &firefox).unwrap().tier, 2, "case does not matter");
        assert!(score("fire", &firefox) > score("fire", &fw), "a name starting with the word beats a keyword");
        assert!(score_app("fire", &fw).is_some(), "the keyword is found at all");
        assert!(score_app("firfox", &firefox).is_some_and(|m| m.tier == 1), "one typo still finds it");
        assert!(score_app("frfx", &firefox).is_none(), "more than one edit does not");
        assert!(score("firefox", &firefox) > score("firfox", &firefox));
        let editor = fields("Kate", "Text Editor", &none, &none);
        assert!(score_app("text edit", &editor).is_some(), "two words found in the generic name");
        assert!(score_app("text zzz", &editor).is_none(), "every word must match in one field");
        let kw = vec!["terminal".to_string()];
        let konsole = fields("Konsole", "", &kw, &none);
        assert!(score_app("term", &konsole).is_some(), "a keyword starting with the word");
        assert!(score_app("inal", &konsole).is_none(), "keywords are strict: they must start with the word");
        assert!(score_app("   ", &firefox).is_none());
    }

    #[test]
    fn categories_and_actions_have_length_limits() {
        let none: Vec<String> = vec![];
        let cats = vec!["Network".to_string(), "WebBrowser".to_string()];
        let f = fields("Zzz", "", &none, &cats);
        assert!(score_app("netw", &f).is_none(), "under five characters categories are ignored");
        let m = score_app("network", &f).unwrap();
        assert_eq!(m.tier, 0);
        assert!((m.score - 0.64).abs() < 1e-9, "a category equal to the query: 0.6 + 0.04");
        assert!((score_app("webb", &fields("Zzz", "", &none, &["webbrowser".to_string()])).map_or(0.0, |m| m.score)).abs() < 1e-9, "four characters: still nothing");
        assert!((score_app("brows", &f).unwrap().score - 0.44).abs() < 1e-9, "inside a category: 0.4 + 0.04");
        assert!(score_action("ne", "New Window").is_none(), "under three characters actions are ignored");
        assert_eq!(score_action("new", "New Window"), Some(AppMatch { tier: 0, score: 0.55 }), "at the start");
        assert_eq!(score_action("win", "New Window"), Some(AppMatch { tier: 0, score: 0.5 }), "inside");
        assert_eq!(score_action("new window", "New Window"), Some(AppMatch { tier: 2, score: 0.65 }), "equal: high tier");
        assert!(score_action("zzz", "New Window").is_none());
    }

    #[test]
    fn fuzzy_matching_and_distances() {
        let c = |s: &str| s.chars().collect::<Vec<char>>();
        assert_eq!(levenshtein(&c("kitten"), &c("sitting")), 3);
        assert_eq!(levenshtein(&c(""), &c("abc")), 3);
        assert_eq!(fuzzy(&c("fox"), &c("firefox")), Some((0, 3, 4)));
        assert_eq!(fuzzy(&c("firfox"), &c("firefox")).map(|f| f.0), Some(1));
        assert_eq!(fuzzy(&c("fx"), &c("firefox")), None, "a short word is never fuzzy");
        assert_eq!(fuzzy(&c("xyz"), &c("firefox")), None);
    }

    #[test]
    fn merging_groups_and_deduplicating() {
        let apps = vec![hit("app:a", "A", 1.0), hit("app:b", "B", 0.99)];
        let files = vec![hit("file:///x", "x-low", 0.2), hit("file:///y", "y", 0.8), hit("file:///app", "dup", 0.5)];
        let others = vec![hit("win:1", "w", 0.5), hit("file:///y", "y again", 0.9)];
        let merged = merge(&apps, &[(2, others), (1, files)]);
        let names: Vec<&str> = merged.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names, ["A", "B", "y", "dup", "x-low", "w"], "apps, then the lower-numbered runner best first, then the next; 'y again' (same URL) is dropped");
        let same = merge(&[hit("file:///z", "from app list", 1.0)], &[(1, vec![hit("file:///z", "from files", 1.0)])]);
        assert_eq!(same.len(), 1);
        assert_eq!(same[0].name, "from app list", "the earlier group wins");
    }

    #[test]
    fn late_replies_are_ignored_by_generation() {
        let mut s = SearchState::default();
        let first = s.begin();
        s.pending = 2;
        let second = s.begin();
        assert_ne!(first, second);
        assert!(!s.accept(first), "an answer to the older query");
        assert!(s.accept(second));
        s.add_hits(1, true, vec![hit("file:///a", "a", 1.0)]);
        assert_eq!(s.hits.len(), 1);
        s.begin();
        assert!(s.hits.is_empty(), "a new query drops the old hits");
        let before = s.gen;
        s.query = "abc".into();
        s.reset();
        assert!(s.gen > before && s.query.is_empty(), "reset forgets everything but moves the generation on");
        assert!(!s.accept(before));
    }

    #[test]
    fn the_selection_stays_inside_the_list() {
        let mut s = SearchState::default();
        s.selected = 5;
        s.add_hits(0, true, vec![hit("a", "a", 1.0), hit("b", "b", 0.5)]);
        assert_eq!(s.selected, 1, "the selection is kept inside a shorter list");
    }

    #[test]
    fn arrows_move_the_selection_in_a_grid() {
        // 7 cards, 2 columns: rows (0 1) (2 3) (4 5) (6)
        assert_eq!(move_selection(0, 7, 2, Nav::Right), 1);
        assert_eq!(move_selection(1, 7, 2, Nav::Right), 0, "right wraps to the row's first card");
        assert_eq!(move_selection(0, 7, 2, Nav::Left), 1, "left wraps to the row's last card");
        assert_eq!(move_selection(6, 7, 2, Nav::Right), 6, "the shorter last row (one card) wraps onto itself");
        assert_eq!(move_selection(6, 7, 2, Nav::Left), 6);
        assert_eq!(move_selection(3, 7, 2, Nav::Up), 1);
        assert_eq!(move_selection(1, 7, 2, Nav::Up), 5, "up from the top: the column's lowest card (row 4 has no column 1)");
        assert_eq!(move_selection(0, 7, 2, Nav::Up), 6, "column 0 reaches the last row");
        assert_eq!(move_selection(2, 7, 2, Nav::Down), 4);
        assert_eq!(move_selection(5, 7, 2, Nav::Down), 1, "down from the column's lowest card: its top");
        assert_eq!(move_selection(6, 7, 2, Nav::Down), 0);
        assert_eq!(move_selection(0, 0, 2, Nav::Down), 0, "nothing to select");
        assert_eq!(move_selection(9, 3, 2, Nav::Left), 2, "a stale index is first brought inside (2, alone in row 1), then wraps onto itself");
        // a wider grid: 10 cards, 4 columns: rows (0 1 2 3) (4 5 6 7) (8 9)
        assert_eq!(move_selection(9, 10, 4, Nav::Right), 8, "the last row wraps over its own two cards");
        assert_eq!(move_selection(7, 10, 4, Nav::Right), 4);
        assert_eq!(move_selection(3, 10, 4, Nav::Up), 7, "column 3 ends a row higher");
        assert_eq!(move_selection(1, 10, 4, Nav::Up), 9);
        assert_eq!(move_selection(7, 10, 4, Nav::Down), 3);
        assert_eq!(move_selection(0, 1, 4, Nav::Down), 0, "a single card stays");
    }

    #[test]
    fn scrolling_follows_the_selection() {
        // rows 80 tall in a 200 tall window, scrolled to 0
        assert_eq!(scroll_to_show(0.0, 0.0, 80.0, 200.0, 300.0), 0.0);
        assert_eq!(scroll_to_show(0.0, 240.0, 320.0, 200.0, 300.0), 120.0, "a row below: its bottom meets the window's");
        assert_eq!(scroll_to_show(200.0, 80.0, 160.0, 200.0, 300.0), 80.0, "a row above: its top meets the window's");
        assert_eq!(scroll_to_show(50.0, 100.0, 180.0, 200.0, 300.0), 50.0, "already visible");
        assert_eq!(scroll_to_show(0.0, 900.0, 980.0, 200.0, 300.0), 300.0, "never past the end");
    }

    #[test]
    fn keys_are_classified() {
        let none = gdk::ModifierType::empty();
        assert_eq!(classify_key(gdk::Key::Escape, none), KeyCmd::Escape);
        assert_eq!(classify_key(gdk::Key::Return, none), KeyCmd::Enter { shift: false });
        assert_eq!(classify_key(gdk::Key::KP_Enter, gdk::ModifierType::SHIFT_MASK), KeyCmd::Enter { shift: true });
        assert_eq!(classify_key(gdk::Key::BackSpace, none), KeyCmd::Backspace { word: false });
        assert_eq!(classify_key(gdk::Key::Down, none), KeyCmd::Nav(Nav::Down));
        assert_eq!(classify_key(gdk::Key::a, none), KeyCmd::Text('a'));
        assert_eq!(classify_key(gdk::Key::A, gdk::ModifierType::SHIFT_MASK), KeyCmd::Text('A'));
        assert_eq!(classify_key(gdk::Key::space, none), KeyCmd::Text(' '));
        assert_eq!(classify_key(gdk::Key::b, gdk::ModifierType::CONTROL_MASK), KeyCmd::Other, "a shortcut is not text");
        assert_eq!(classify_key(gdk::Key::space, gdk::ModifierType::SUPER_MASK), KeyCmd::Other, "nor is Meta+Space");
        assert_eq!(classify_key(gdk::Key::Tab, none), KeyCmd::Tab { back: false });
        assert_eq!(classify_key(gdk::Key::Shift_L, none), KeyCmd::Other);
    }

    #[test]
    fn the_text_field_keys_are_classified_with_and_without_shift_and_ctrl() {
        use gdk::ModifierType as M;
        let (none, shift, ctrl, alt) = (M::empty(), M::SHIFT_MASK, M::CONTROL_MASK, M::ALT_MASK);
        let caret = |motion, extend| KeyCmd::Caret { motion, extend };
        // Backspace / Delete, Ctrl: a word
        assert_eq!(classify_key(gdk::Key::BackSpace, ctrl), KeyCmd::Backspace { word: true });
        assert_eq!(classify_key(gdk::Key::BackSpace, shift), KeyCmd::Backspace { word: false }, "Shift+Backspace is Backspace");
        assert_eq!(classify_key(gdk::Key::Delete, none), KeyCmd::Delete { word: false });
        assert_eq!(classify_key(gdk::Key::KP_Delete, ctrl), KeyCmd::Delete { word: true });
        // plain arrows stay arrows (the list, the wheel); Shift / Ctrl on Left / Right move the text cursor
        assert_eq!(classify_key(gdk::Key::Left, none), KeyCmd::Nav(Nav::Left));
        assert_eq!(classify_key(gdk::Key::Right, none), KeyCmd::Nav(Nav::Right));
        assert_eq!(classify_key(gdk::Key::Left, shift), caret(Motion::Left, true));
        assert_eq!(classify_key(gdk::Key::Right, shift), caret(Motion::Right, true));
        assert_eq!(classify_key(gdk::Key::Left, ctrl), caret(Motion::WordLeft, false));
        assert_eq!(classify_key(gdk::Key::Right, ctrl | shift), caret(Motion::WordRight, true));
        assert_eq!(classify_key(gdk::Key::Left, alt), KeyCmd::Nav(Nav::Left), "Alt+Left is still an arrow");
        assert_eq!(classify_key(gdk::Key::Up, shift), KeyCmd::Nav(Nav::Up), "Up / Down have no text meaning");
        assert_eq!(classify_key(gdk::Key::Down, ctrl), KeyCmd::Nav(Nav::Down));
        assert_eq!(classify_key(gdk::Key::Home, none), caret(Motion::Home, false));
        assert_eq!(classify_key(gdk::Key::End, shift), caret(Motion::End, true));
        assert_eq!(classify_key(gdk::Key::KP_Home, none), caret(Motion::Home, false));
        assert_eq!(classify_key(gdk::Key::Home, alt), KeyCmd::Other);
        // the wheel steps on every arrow, with Shift / Ctrl too
        assert_eq!(classify_key(gdk::Key::Left, ctrl | shift).arrow(), Some(Nav::Left));
        assert_eq!(classify_key(gdk::Key::Right, shift).arrow(), Some(Nav::Right));
        assert_eq!(classify_key(gdk::Key::Home, none).arrow(), None);
        // select-all and the clipboard, in either case, Shift or not; GTK's Insert / Delete forms
        assert_eq!(classify_key(gdk::Key::a, ctrl), KeyCmd::SelectAll);
        assert_eq!(classify_key(gdk::Key::A, ctrl | shift), KeyCmd::SelectAll, "Caps Lock / Shift do not matter");
        assert_eq!(classify_key(gdk::Key::c, ctrl), KeyCmd::Copy);
        assert_eq!(classify_key(gdk::Key::x, ctrl), KeyCmd::Cut);
        assert_eq!(classify_key(gdk::Key::V, ctrl), KeyCmd::Paste);
        assert_eq!(classify_key(gdk::Key::v, ctrl | shift), KeyCmd::Paste);
        assert_eq!(classify_key(gdk::Key::v, ctrl | alt), KeyCmd::Other, "Ctrl+Alt+V is not ours");
        assert_eq!(classify_key(gdk::Key::Insert, ctrl), KeyCmd::Copy);
        assert_eq!(classify_key(gdk::Key::Insert, shift), KeyCmd::Paste);
        assert_eq!(classify_key(gdk::Key::Delete, shift), KeyCmd::Cut);
        assert_eq!(classify_key(gdk::Key::Insert, none), KeyCmd::Other);
        // the zoom keys still win
        assert_eq!(classify_key(gdk::Key::minus, ctrl), KeyCmd::Zoom(crate::layout::SizeCmd::Smaller));
    }

    /// A field with the cursor at `cursor` (and the selection's anchor).
    fn field(cursor: usize, anchor: Option<usize>) -> TextField {
        TextField { cursor, anchor }
    }

    #[test]
    fn typing_inserts_at_the_cursor_and_replaces_the_selection() {
        let mut t = String::from("caf");
        let mut f = field(3, None);
        f.insert(&mut t, "é");
        assert_eq!((t.as_str(), f.cursor), ("café", 5), "a 2-byte character: the cursor after its bytes");
        f.move_to(&t, Motion::Home, false);
        f.insert(&mut t, "un ");
        assert_eq!((t.as_str(), f.cursor), ("un café", 3));
        // the selection "café" (bytes 3..8) replaced by one character
        let mut f = field(8, Some(3));
        f.insert(&mut t, "✓");
        assert_eq!((t.as_str(), f.cursor, f.anchor), ("un ✓", 6, None));
    }

    #[test]
    fn backspace_and_delete_take_the_selection_or_one_grapheme() {
        let mut t = String::from("café ✓");
        let mut f = field(t.len(), None);
        assert!(f.backspace(&mut t, false));
        assert_eq!((t.as_str(), f.cursor), ("café ", 6), "the 3-byte check mark went whole");
        f.move_to(&t, Motion::Left, false);
        assert_eq!(f.cursor, 5);
        f.move_to(&t, Motion::Left, false);
        assert_eq!(f.cursor, 3, "Left steps over é's two bytes");
        assert!(f.delete(&mut t, false));
        assert_eq!((t.as_str(), f.cursor), ("caf ", 3));
        // nothing before the start, nothing after the end
        let mut f = field(0, None);
        assert!(!f.backspace(&mut t, false));
        f.move_to(&t, Motion::End, false);
        assert!(!f.delete(&mut t, false));
        assert_eq!(t, "caf ");
        // a selection goes first, whichever key
        let mut t = String::from("hello world");
        let mut f = field(0, Some(6));
        assert!(f.delete(&mut t, false));
        assert_eq!((t.as_str(), f.cursor, f.anchor), ("world", 0, None));
        let mut f = field(5, Some(2));
        assert!(f.backspace(&mut t, true), "Ctrl+Backspace with a selection takes the selection only");
        assert_eq!(t, "wo");
        // a decomposed é (e + combining acute) is one grapheme
        let mut t = String::from("cafe\u{301}");
        let mut f = field(t.len(), None);
        f.backspace(&mut t, false);
        assert_eq!(t, "caf");
        assert_eq!(cluster_bounds("e\u{301}x"), vec![0, 3, 4]);
        assert_eq!(cluster_bounds(""), vec![0]);
    }

    #[test]
    fn the_word_keys_skip_spaces_then_a_word() {
        let t = "open  file.txt now";
        let mut f = field(0, None);
        let mut stops = Vec::new();
        for _ in 0..5 {
            f.move_to(t, Motion::WordRight, false);
            stops.push(f.cursor);
        }
        assert_eq!(stops, [4, 10, 14, 18, 18], "word ends: open, file, txt, now, then the end stays");
        let mut back = Vec::new();
        for _ in 0..5 {
            f.move_to(t, Motion::WordLeft, false);
            back.push(f.cursor);
        }
        assert_eq!(back, [15, 11, 6, 0, 0], "word starts going back");
        // Ctrl+Backspace / Ctrl+Delete take a word (and the spaces before / after it)
        let mut s = String::from("café ✓ crème");
        let mut f = field(s.len(), None);
        assert!(f.backspace(&mut s, true));
        assert_eq!(s, "café ✓ ", "the word before the cursor");
        assert!(f.backspace(&mut s, true));
        assert_eq!(s, "", "✓ is not a word: skipped with the spaces, then café");
        let mut s = String::from("one two");
        let mut f = field(0, None);
        assert!(f.delete(&mut s, true));
        assert_eq!((s.as_str(), f.cursor), (" two", 0));
    }

    #[test]
    fn shift_extends_and_plain_moves_collapse_the_selection() {
        let t = "café ✓";
        let mut f = field(0, None);
        f.move_to(t, Motion::Right, true);
        f.move_to(t, Motion::Right, true);
        assert_eq!(f.selection(t), Some((0, 2)));
        f.move_to(t, Motion::WordRight, true);
        assert_eq!(f.selected_text(t), Some("café"), "Shift+Ctrl+Right grows it to the word's end");
        f.move_to(t, Motion::End, true);
        assert_eq!(f.selected_text(t), Some("café ✓"));
        f.move_to(t, Motion::Home, true);
        assert_eq!(f.selection(t), None, "back over the anchor: nothing selected");
        // Left / Right collapse to the selection's edge first
        let mut f = field(5, Some(1));
        f.move_to(t, Motion::Left, false);
        assert_eq!((f.cursor, f.anchor), (1, None));
        let mut f = field(1, Some(5));
        f.move_to(t, Motion::Right, false);
        assert_eq!((f.cursor, f.anchor), (5, None));
        // the other moves drop it and move from the cursor
        let mut f = field(1, Some(5));
        f.move_to(t, Motion::End, false);
        assert_eq!((f.cursor, f.anchor), (t.len(), None));
        // Ctrl+A
        let mut f = field(2, None);
        f.select_all(t);
        assert_eq!(f.selected_text(t), Some(t));
        // a click lands on the nearest grapheme boundary
        f.place(t, 4);
        assert_eq!((f.cursor, f.anchor), (3, None), "inside é: the nearer of 3 and 5");
        f.place(t, 99);
        assert_eq!(f.cursor, t.len());
    }

    #[test]
    fn a_text_changed_behind_the_fields_back_never_breaks_it() {
        let mut t = String::from("café");
        let mut f = field(4, Some(99)); // 4 is inside é
        assert_eq!(f.cursor_in(&t), 3);
        assert_eq!(f.selection(&t), Some((3, 5)));
        t.clear();
        assert_eq!((f.cursor_in(&t), f.selection(&t)), (0, None));
        f.insert(&mut t, "x");
        assert_eq!((t.as_str(), f.cursor), ("x", 1));
    }

    #[test]
    fn pasted_text_becomes_one_line() {
        assert_eq!(paste_text("one\ntwo"), "one two");
        assert_eq!(paste_text("one\r\ntwo\rthree"), "one two three", "CR LF is one break");
        assert_eq!(paste_text("a\tb\u{7}c"), "a bc", "a tab is a space, a bell is dropped");
        assert_eq!(paste_text("café ✓\n"), "café ✓ ");
        let mut s = SearchState::default();
        s.query = "ab".into();
        s.field = field(1, None);
        assert!(s.paste("x\ny"));
        assert_eq!((s.query.as_str(), s.field.cursor), ("ax yb", 4));
        assert!(!s.paste(""), "nothing to paste and nothing selected: no change");
    }

    /// A search state with `query`, the cursor at its end, the keys in the field.
    fn state(query: &str) -> SearchState {
        let mut s = SearchState::default();
        s.query = query.into();
        s.field = field(query.len(), None);
        s
    }

    /// Owner, 2026-11-22: every show starts on the tiles with the first one selected, so the arrows move over the pins at
    /// once and Enter launches the top-left one; typing goes to the field; emptying the query returns to the tiles.
    #[test]
    fn a_show_starts_on_the_tiles_and_typing_moves_to_the_field() {
        let (cols, count) = (4, 8);
        let mut s = SearchState::default();
        s.reset();
        assert_eq!((s.focus, s.browsing, s.selected), (Focus::List, true, 0), "the top-left tile, keys on the tiles");
        // the arrows navigate the pins straight away (Right is the next tile, not the text cursor)
        assert_eq!(s.key(KeyCmd::Nav(Nav::Right), cols, count), KeyOutcome::Select(1));
        assert_eq!(s.key(KeyCmd::Nav(Nav::Down), cols, count), KeyOutcome::Select(5));
        // typing moves to the field and types there
        assert_eq!(s.key(KeyCmd::Text('f'), cols, count), KeyOutcome::TextChanged);
        assert_eq!((s.focus, s.query.as_str()), (Focus::Field, "f"));
        s.begin(); // what the window does after a text change
        assert_eq!((s.focus, s.selected, s.browsing), (Focus::List, 0, true), "with text too, the keys are on the first card (owner, 2026-11-26)");
        // Left / Right then move over the cards at once, not the text cursor
        assert_eq!(s.key(KeyCmd::Nav(Nav::Right), cols, count), KeyOutcome::Select(1));
        // Up from the top row is the way to the text
        s.key(KeyCmd::Nav(Nav::Left), cols, count);
        assert_eq!(s.key(KeyCmd::Nav(Nav::Up), cols, count), KeyOutcome::Redraw);
        assert_eq!(s.focus, Focus::Field);
        // deleting it all: the next `begin` puts the keys back on the tiles
        assert_eq!(s.key(KeyCmd::Backspace { word: false }, cols, count), KeyOutcome::TextChanged);
        s.begin();
        assert_eq!((s.focus, s.selected), (Focus::List, 0), "empty again: back on the tiles at the first one");
    }

    #[test]
    fn down_goes_into_the_list_and_up_from_its_top_row_back_to_the_field() {
        // 7 cards in 3 columns (rows 0..3: 0 1 2 / 3 4 5 / 6)
        let (cols, count) = (3, 7);
        let mut s = state("ab");
        assert_eq!(s.focus, Focus::Field);
        assert_eq!(s.key(KeyCmd::Nav(Nav::Up), cols, count), KeyOutcome::Nothing, "Up in the field does nothing");
        assert_eq!(s.key(KeyCmd::Nav(Nav::Down), cols, count), KeyOutcome::Select(0), "Down: the list's first card");
        assert_eq!((s.focus, s.browsing, s.selected), (Focus::List, true, 0));
        // in the list the arrows wrap as before ...
        assert_eq!(s.key(KeyCmd::Nav(Nav::Left), cols, count), KeyOutcome::Select(2), "Left wraps in the row");
        assert_eq!(s.key(KeyCmd::Nav(Nav::Right), cols, count), KeyOutcome::Select(0), "Right wraps in the row");
        assert_eq!(s.key(KeyCmd::Nav(Nav::Down), cols, count), KeyOutcome::Select(3));
        assert_eq!(s.key(KeyCmd::Nav(Nav::Down), cols, count), KeyOutcome::Select(6));
        assert_eq!(s.key(KeyCmd::Nav(Nav::Down), cols, count), KeyOutcome::Select(0), "Down at the bottom wraps to the top");
        assert_eq!(s.key(KeyCmd::Nav(Nav::Right), cols, count), KeyOutcome::Select(1));
        // ... except Up on the top row: back to the field (owner, 2026-11-22; it wrapped to the bottom before)
        assert_eq!(s.key(KeyCmd::Nav(Nav::Up), cols, count), KeyOutcome::Redraw);
        assert_eq!((s.focus, s.browsing, s.selected), (Focus::Field, true, 0), "back to the first tile, as Enter from the field runs it");
        // in the field Left / Right move the cursor, not the list
        assert_eq!(s.key(KeyCmd::Nav(Nav::Left), cols, count), KeyOutcome::Redraw);
        assert_eq!((s.field.cursor, s.selected, s.focus), (1, 0, Focus::Field));
        // Up from a lower row moves up in the list
        s.key(KeyCmd::Nav(Nav::Down), cols, count);
        s.key(KeyCmd::Nav(Nav::Down), cols, count);
        assert_eq!(s.key(KeyCmd::Nav(Nav::Up), cols, count), KeyOutcome::Select(0));
        // an empty list: Down stays in the field
        let mut s = state("ab");
        assert_eq!(s.key(KeyCmd::Nav(Nav::Down), cols, 0), KeyOutcome::Nothing);
        assert_eq!(s.focus, Focus::Field);
    }

    #[test]
    fn typing_in_the_list_goes_back_to_the_field_at_its_cursor() {
        let (cols, count) = (3, 7);
        let mut s = state("cfe");
        s.key(KeyCmd::Nav(Nav::Left), cols, count);
        s.key(KeyCmd::Nav(Nav::Left), cols, count); // the cursor after "c"
        s.key(KeyCmd::Nav(Nav::Down), cols, count);
        s.key(KeyCmd::Nav(Nav::Right), cols, count);
        assert_eq!((s.focus, s.selected), (Focus::List, 1));
        assert_eq!(s.key(KeyCmd::Text('a'), cols, count), KeyOutcome::TextChanged);
        assert_eq!((s.query.as_str(), s.field.cursor, s.focus), ("cafe", 2, Focus::Field), "typed where the cursor was");
        // Backspace from the list too
        s.key(KeyCmd::Nav(Nav::Down), cols, count);
        assert_eq!(s.key(KeyCmd::Backspace { word: false }, cols, count), KeyOutcome::TextChanged);
        assert_eq!((s.query.as_str(), s.focus), ("cfe", Focus::Field));
        // a Backspace with nothing before the cursor still brings the keys back (a redraw, no new search)
        s.key(KeyCmd::Caret { motion: Motion::Home, extend: false }, cols, count);
        s.key(KeyCmd::Nav(Nav::Down), cols, count);
        assert_eq!(s.key(KeyCmd::Backspace { word: false }, cols, count), KeyOutcome::Redraw);
        assert_eq!(s.focus, Focus::Field);
        assert_eq!(s.key(KeyCmd::Backspace { word: false }, cols, count), KeyOutcome::Nothing, "in the field: nothing to do");
        // a cursor key from the list goes to the field and moves there
        s.key(KeyCmd::Nav(Nav::Down), cols, count);
        assert_eq!(s.key(KeyCmd::Caret { motion: Motion::End, extend: false }, cols, count), KeyOutcome::Redraw);
        assert_eq!((s.focus, s.field.cursor), (Focus::Field, 3));
        // a new query (or mode) puts the keys on the list's first card, text or not
        s.key(KeyCmd::Nav(Nav::Down), cols, count);
        s.begin();
        assert_eq!((s.focus, s.selected), (Focus::List, 0));
    }

    #[test]
    fn with_no_cards_left_and_right_still_move_the_text_cursor() {
        let mut s = state("abc");
        s.begin(); // a search whose answers have not come yet: the keys are on the (empty) list
        assert_eq!(s.focus, Focus::List);
        let before = s.field.cursor;
        assert_eq!(s.key(KeyCmd::Nav(Nav::Left), 3, 0), KeyOutcome::Redraw);
        assert_eq!((s.focus, s.field.cursor < before), (Focus::Field, true), "the caret moved, in the field");
    }

    #[test]
    fn the_clipboard_keys_and_select_all() {
        let mut s = state("café ✓");
        assert_eq!(s.key(KeyCmd::Copy, 1, 0), KeyOutcome::Nothing, "nothing selected: nothing copied");
        assert_eq!(s.key(KeyCmd::SelectAll, 1, 0), KeyOutcome::Redraw);
        assert_eq!(s.key(KeyCmd::Copy, 1, 0), KeyOutcome::Copy("café ✓".into()));
        assert_eq!(s.query, "café ✓", "copying changes nothing");
        s.key(KeyCmd::Caret { motion: Motion::End, extend: false }, 1, 0);
        s.key(KeyCmd::Caret { motion: Motion::Left, extend: true }, 1, 0);
        assert_eq!(s.key(KeyCmd::Cut, 1, 0), KeyOutcome::Cut("✓".into()));
        assert_eq!((s.query.as_str(), s.field.cursor), ("café ", 6));
        assert_eq!(s.key(KeyCmd::Cut, 1, 0), KeyOutcome::Nothing);
        assert_eq!(s.key(KeyCmd::Paste, 1, 0), KeyOutcome::Paste, "the window reads the clipboard");
        assert_eq!(s.key(KeyCmd::Other, 1, 0), KeyOutcome::Nothing);
        // a selection does not follow the keys into the list: Ctrl+A, Down, then Ctrl+C copies nothing and typing inserts
        s.key(KeyCmd::SelectAll, 3, 7);
        s.key(KeyCmd::Nav(Nav::Down), 3, 7);
        assert_eq!(s.key(KeyCmd::Copy, 3, 7), KeyOutcome::Nothing);
        s.key(KeyCmd::Text('x'), 3, 7);
        assert_eq!((s.query.as_str(), s.focus), ("café x", Focus::Field), "typed at the cursor, nothing replaced");
    }

    #[test]
    fn tab_and_shift_tab_are_read_and_ctrl_tab_is_not_theirs() {
        let none = gdk::ModifierType::empty();
        let shift = gdk::ModifierType::SHIFT_MASK;
        assert_eq!(classify_key(gdk::Key::Tab, none), KeyCmd::Tab { back: false });
        assert_eq!(classify_key(gdk::Key::ISO_Left_Tab, shift), KeyCmd::Tab { back: true }, "Shift+Tab as XKB sends it");
        assert_eq!(classify_key(gdk::Key::Tab, shift), KeyCmd::Tab { back: true });
        assert_eq!(classify_key(gdk::Key::Tab, gdk::ModifierType::CONTROL_MASK), KeyCmd::Other, "Ctrl+Tab is left alone");
        assert_eq!(classify_key(gdk::Key::ISO_Left_Tab, gdk::ModifierType::ALT_MASK | shift), KeyCmd::Other);
    }

    /// A fixture app: a real (command-line made) GIO app, so it counts as an application.
    fn app_entry(name: &str, cmd: &str) -> crate::data::Entry {
        let info = gio::AppInfo::create_from_commandline(cmd, Some(name), gio::AppInfoCreateFlags::NONE).unwrap();
        let text = crate::data::AppText { commandline: cmd.to_string(), ..Default::default() };
        crate::data::Entry { text, name: name.into(), icon: None, icon_key: String::new(), launch: Launch::App(info) }
    }

    #[test]
    fn fuzzy_is_the_letters_in_order_with_their_byte_ranges() {
        assert_eq!(subsequence("ffx", "Firefox").map(|m| m.1), Some(vec![(0, 1), (4, 5), (6, 7)]));
        assert_eq!(subsequence("xf", "Firefox"), None, "out of order is no match");
        assert_eq!(subsequence("fz", "Firefox"), None, "a missing letter is no match");
        assert_eq!(subsequence("FIRE", "firefox").map(|m| m.1), Some(vec![(0, 4)]), "case-insensitive, one run");
        assert_eq!(subsequence("vs code", "Visual Studio Code").map(|m| m.1), Some(vec![(0, 1), (7, 8), (14, 18)]), "spaces in the query are ignored");
        // byte ranges of the ORIGINAL name, on character boundaries
        assert_eq!(subsequence("ét", "Éditeur de texte").map(|m| m.1), Some(vec![(0, 2), (12, 13)]), "É is two bytes; the t that starts a word wins");
        assert_eq!(subsequence("", "Firefox"), None);
    }

    #[test]
    fn fuzzy_scores_runs_and_word_starts_higher() {
        let s = |q: &str, t: &str| subsequence(q, t).unwrap().0;
        assert!(s("kon", "Konsole") > s("kon", "KDE Connect"), "a run at the start beats letters spread out");
        assert!(s("vb", "VirtualBox") > s("vb", "Vivaldi Browser Beta X"), "a camel-case word start counts like a word start");
        assert!(s("code", "Code") > s("code", "Xcode"), "the start of the name beats the middle");
        // the best start wins: "fox" at the end of "Firefox Foxit" is a run either way, but the word start "Fox" wins
        assert_eq!(subsequence("fox", "Firefox Foxit").map(|m| m.1), Some(vec![(8, 11)]));
    }

    #[test]
    fn match_apps_exact_fuzzy_and_both() {
        let data = Data { apps: vec![app_entry("KDE Connect", "kdeconnect-app"), app_entry("Kcalc", "kcalc"), app_entry("Dolphin", "dolphin")], ..Default::default() };
        let idx = |hits: &[AppHit]| hits.iter().map(|h| h.index).collect::<Vec<_>>();
        let exact = match_apps("kc", AmsMode::Exact, &data);
        assert_eq!(idx(&exact), [1], "Exact: the substring only");
        assert_eq!(exact[0].ranges, [(0, 2)]);
        let fuzzy = match_apps("kc", AmsMode::Fuzzy, &data);
        assert_eq!(idx(&fuzzy), [0, 1], "Fuzzy: both, by score (two word starts beat a run of two)");
        assert_eq!(fuzzy[0].ranges, [(0, 1), (4, 5)]);
        let both = match_apps("kc", AmsMode::Both, &data);
        assert_eq!(idx(&both), [1, 0], "Both: the exact match first, then the fuzzy-only one");
        assert_eq!(both[1].ranges, [(0, 1), (4, 5)], "each keeps its own highlight");
        assert!(match_apps("  ", AmsMode::Both, &data).is_empty());
        assert!(match_apps("zq", AmsMode::Fuzzy, &data).is_empty());
    }

    /// A `search_apps` reply line with these (id, name, ranges) items, `id` echoed and `count` apps known.
    fn apps_reply(id: u64, items: &[(&str, &str, &[(usize, usize)])], count: u64) -> String {
        let items: Vec<String> = items
            .iter()
            .map(|(i, n, r)| {
                let r: Vec<String> = r.iter().map(|(a, b)| format!("[{a},{b}]")).collect();
                format!("{{\"id\":\"{i}\",\"path\":\"/usr/share/applications/{i}\",\"name\":\"{n}\",\"detail\":{{\"score\":1.0,\"tier\":1,\"field\":\"name\",\"ranges\":[{}]}}}}", r.join(","))
            })
            .collect();
        format!("{{\"apps\":{{\"items\":[{}],\"total\":{},\"elapsed_ms\":0.4,\"id\":{id}}},\"status\":{{\"apps\":{{\"phase\":\"ready\",\"count\":{count},\"watching\":true}}}},\"error\":null}}", items.join(","), items.len())
    }

    #[test]
    fn the_app_search_request_uses_its_own_session_and_echoes_the_generation() {
        let r = apps_request("text \"edit", AmsMode::Both, 42);
        assert!(r.ends_with('\n') && !r[..r.len() - 1].contains('\n'), "one line");
        let v = parse_json(&r).unwrap();
        assert_eq!(v.get("command").and_then(Json::as_str), Some("search_apps"));
        assert_eq!(v.get("query").and_then(Json::as_str), Some("text \"edit"), "escaped and read back");
        assert_eq!(v.get("mode").and_then(Json::as_str), Some("both"));
        assert_eq!(v.get("session").and_then(Json::as_str), Some("launcher-apps"), "not the files' session");
        assert_ne!(AMS_APPS_SESSION, AMS_SESSION);
        assert_eq!(v.get("id").and_then(Json::as_u64), Some(42));
        assert_eq!(v.get("actions"), Some(&Json::Bool(false)));
        assert_eq!(v.get("details"), Some(&Json::Bool(true)));
        assert_eq!(v.get("limit").and_then(Json::as_u64), Some(AMS_APPS_LIMIT as u64));
    }

    #[test]
    fn the_apps_tab_asks_amalgam_only_when_its_socket_answers() {
        use crate::layout::Mode;
        assert!(apps_from_amalgam(Mode::Apps, "fir", AmsAvail::Ready));
        assert!(!apps_from_amalgam(Mode::Apps, "fir", AmsAvail::Starting), "still in the start window: the local matcher");
        assert!(!apps_from_amalgam(Mode::Apps, "fir", AmsAvail::Unavailable), "no server: the local matcher");
        assert!(!apps_from_amalgam(Mode::Apps, "  ", AmsAvail::Ready), "no text: the whole grid, in our own order");
        assert!(!apps_from_amalgam(Mode::Search, "fir", AmsAvail::Ready), "Search's app hits stay local");
        assert!(!apps_from_amalgam(Mode::Files, "fir", AmsAvail::Ready));
    }

    #[test]
    fn amalgam_items_map_to_our_apps_by_desktop_id() {
        let ids: Vec<String> = ["firefox.desktop", "", "org.kde.konsole.desktop", "steam.desktop"].iter().map(|s| s.to_string()).collect();
        let names = ["Firefox", "Pinned file", "Konsole", "Steam"];
        let item = |id: &str, name: &str, ranges: Vec<(usize, usize)>| AmsApp { id: id.into(), name: name.into(), ranges, action: false };
        let items = vec![
            item("steam.desktop", "Steam", vec![(0, 2)]),
            item("ghost.desktop", "Ghost", vec![]),
            item("firefox.desktop", "Firefox", vec![(0, 3)]),
            AmsApp { action: true, ..item("org.kde.konsole.desktop", "Konsole", vec![]) },
            item("steam.desktop", "Steam", vec![]),
        ];
        let (hits, unknown) = map_ams_apps(&items, &ids, &names, "st", AmsMode::Exact);
        assert_eq!(hits.iter().map(|h| h.index).collect::<Vec<_>>(), [3, 0], "Amalgam's order; the action and the repeat are skipped");
        assert!(hits[0].score > hits[1].score, "the score keeps the order");
        assert_eq!(unknown, ["ghost.desktop"], "an id we do not have is left out and reported");
        assert_eq!(hits[0].ranges, [(0, 2)], "Amalgam's highlight when it fits");
        assert!(map_ams_apps(&items, &[], &[], "st", AmsMode::Exact).0.is_empty(), "an empty list knows no ids");
    }

    #[test]
    fn amalgam_ranges_are_used_only_when_they_fit_our_name() {
        assert_eq!(checked_ranges("Visual Studio Code", "Visual Studio Code", &[(7, 13), (0, 3)]), Some(vec![(0, 3), (7, 13)]), "sorted");
        assert_eq!(checked_ranges("Firefox", "Firefox", &[(0, 3), (2, 5)]), Some(vec![(0, 5)]), "merged");
        assert_eq!(checked_ranges("Firefox", "Firefox Web Browser", &[(0, 3)]), None, "another name: ours are computed");
        assert_eq!(checked_ranges("Firefox", "Firefox", &[(0, 8)]), None, "past the end");
        assert_eq!(checked_ranges("Firefox", "Firefox", &[(3, 3)]), None, "empty");
        assert_eq!(checked_ranges("Éditeur", "Éditeur", &[(1, 3)]), None, "inside the two bytes of É");
        assert_eq!(checked_ranges("Éditeur", "Éditeur", &[(0, 2)]), Some(vec![(0, 2)]));
        // the fall-back highlight in the mapping: our word ranges, or (Fuzzy, Both) the letters in order
        let ids = vec!["code.desktop".to_string()];
        let names = ["Visual Studio Code"];
        let wrong = [AmsApp { id: "code.desktop".into(), name: "VS Code".into(), ranges: vec![(0, 2)], action: false }];
        assert_eq!(map_ams_apps(&wrong, &ids, &names, "studio", AmsMode::Exact).0[0].ranges, [(7, 13)], "the name differs: our word_ranges");
        assert_eq!(map_ams_apps(&wrong, &ids, &names, "vsc", AmsMode::Fuzzy).0[0].ranges, [(0, 1), (7, 8), (14, 15)], "fuzzy: our letters in order");
        let none = [AmsApp { ranges: vec![], name: "Visual Studio Code".into(), ..wrong[0].clone() }];
        assert_eq!(map_ams_apps(&none, &ids, &names, "studio", AmsMode::Exact).0[0].ranges, [(7, 13)], "no ranges given: ours");
    }

    #[test]
    fn a_late_or_cancelled_app_answer_is_dropped_and_a_failure_keeps_the_local_matches() {
        let ids = vec!["firefox.desktop".to_string()];
        let names = ["Firefox"];
        let line = apps_reply(7, &[("firefox.desktop", "Firefox", &[(0, 3)])], 236);
        let outcome = |answer: Result<&str, String>, gen: u64, current: bool| apps_outcome(answer, gen, current, "fir", AmsMode::Exact, &ids, &names);
        match outcome(Ok(&line), 7, true) {
            AppsOutcome::Use { hits, unknown, count } => {
                assert_eq!((hits.len(), hits[0].index, hits[0].ranges.clone()), (1, 0, vec![(0, 3)]));
                assert!(unknown.is_empty());
                assert_eq!(count, Some(236));
            }
            other => panic!("expected Use, got {other:?}"),
        }
        // stale: the query moved on (generation or tab), or the echoed id is another one
        assert_eq!(outcome(Ok(&line), 7, false), AppsOutcome::Drop, "the query or the tab moved on");
        assert_eq!(outcome(Ok(&line), 8, true), AppsOutcome::Drop, "an older id");
        let cancelled = "{\"apps\":null,\"status\":{},\"error\":\"Query cancelled\"}";
        assert_eq!(outcome(Ok(cancelled), 7, true), AppsOutcome::Drop, "a newer request of the session stopped it");
        // failures: the local matches stay
        assert!(matches!(outcome(Err("could not connect".into()), 7, true), AppsOutcome::Local(w) if w.contains("connect")));
        assert!(matches!(outcome(Ok("{\"apps\":null,\"error\":\"unknown command\"}"), 7, true), AppsOutcome::Local(w) if w.contains("unknown command")));
        assert!(matches!(outcome(Ok("not json"), 7, true), AppsOutcome::Local(w) if w.contains("unreadable")));
        assert!(matches!(outcome(Ok("{\"search\":{}}"), 7, true), AppsOutcome::Local(_)), "an answer without apps (an old server)");
        assert_eq!(outcome(Err("timeout".into()), 7, false), AppsOutcome::Drop, "a stale failure is not even logged");
        // no id echoed: taken as the current one
        let no_id = line.replace(",\"id\":7", "");
        assert!(matches!(outcome(Ok(&no_id), 7, true), AppsOutcome::Use { .. }));
    }

    /// The Amalgam switch held to our previous results: for a few queries, the top of `match_apps` (the local matcher)
    /// and of Amalgam's `search_apps` in each mode, side by side (printed, not asserted), and the ids each side has that
    /// the other lacks (an empty query lists every app). Read-only; needs the running server's socket and this
    /// session's apps. `cargo test --release -p normandy-launcher --lib -- --ignored --nocapture compare_local_and_amalgam_apps`
    #[test]
    #[ignore]
    fn compare_local_and_amalgam_apps() {
        use std::io::{BufRead, BufReader, Write};
        let socket = std::process::Command::new(ams_binary())
            .arg("paths")
            .output()
            .ok()
            .and_then(|o| socket_from_paths_output(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_else(default_socket_path);
        let ask = |query: &str, mode: AmsMode, id: u64| -> Option<Vec<AmsApp>> {
            let mut s = std::os::unix::net::UnixStream::connect(&socket).ok()?;
            s.set_read_timeout(Some(std::time::Duration::from_secs(12))).ok()?;
            let request = apps_request(query, mode, id).replace(AMS_APPS_SESSION, "launcher-apps-compare");
            s.write_all(request.as_bytes()).ok()?;
            let mut line = String::new();
            BufReader::new(s).read_line(&mut line).ok()?;
            match parse_apps_reply(&line) {
                Ok(AppsReply::Items { items, .. }) => Some(items),
                other => {
                    println!("unexpected reply: {other:?}");
                    None
                }
            }
        };
        gtk::init().expect("GTK needs a display (Data::load reads the recent files through it)");
        let data = Data::load();
        let (ids, names) = app_ids_and_names(&data);
        let Some(all) = ask("", AmsMode::Exact, 1) else {
            println!("no Amalgam socket answered at {}; nothing to compare", socket.display());
            return;
        };
        let theirs: HashSet<&str> = all.iter().map(|a| a.id.as_str()).collect();
        let ours: HashSet<&str> = ids.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
        let mut only_ours: Vec<&&str> = ours.difference(&theirs).collect();
        let mut only_theirs: Vec<&&str> = theirs.difference(&ours).collect();
        only_ours.sort();
        only_theirs.sort();
        println!("socket {}; launcher apps {} (ids {}), Amalgam apps {}", socket.display(), data.apps.len(), ours.len(), all.len());
        println!("in the launcher, missing from search_apps: {only_ours:?}");
        println!("in search_apps, missing from the launcher: {only_theirs:?}");
        let top = |hits: &[AppHit]| hits.iter().take(6).map(|h| data.apps[h.index].name.clone()).collect::<Vec<_>>().join(" | ");
        let mut id = 2;
        for mode in AmsMode::ALL {
            for q in ["fir", "kon", "steam", "sttng", "set"] {
                id += 1;
                let local = match_apps(q, mode, &data);
                let Some(items) = ask(q, mode, id) else { continue };
                let (amalgam, unknown) = map_ams_apps(&items, &ids, &names, q, mode);
                let same = local.iter().map(|h| h.index).eq(amalgam.iter().map(|h| h.index));
                println!("{:5} {q:6} {} local {:3}: {}", mode.as_str(), if same { "same " } else { "DIFF " }, local.len(), top(&local));
                println!("{:5} {q:6}       amalgam {:3}: {}{}", "", amalgam.len(), top(&amalgam), if unknown.is_empty() { String::new() } else { format!("  (unknown ids: {unknown:?})") });
            }
        }
    }

    #[test]
    fn exact_highlights_where_each_word_occurs_in_the_name() {
        assert_eq!(word_ranges("studio vis", "Visual Studio Code"), [(0, 3), (7, 13)]);
        assert_eq!(word_ranges("browser", "Firefox"), Vec::<(usize, usize)>::new(), "matched elsewhere (keywords): no highlight");
        assert_eq!(word_ranges("ÉDI", "Éditeur"), [(0, 4)]);
    }

    #[test]
    fn ctrl_plus_minus_and_zero_are_the_size_keys() {
        use crate::layout::SizeCmd;
        let ctrl = gdk::ModifierType::CONTROL_MASK;
        let shift = gdk::ModifierType::SHIFT_MASK;
        assert_eq!(classify_key(gdk::Key::equal, ctrl), KeyCmd::Zoom(SizeCmd::Bigger), "Ctrl+= (the + key without Shift)");
        assert_eq!(classify_key(gdk::Key::plus, ctrl | shift), KeyCmd::Zoom(SizeCmd::Bigger), "Ctrl+Shift+= is Ctrl+plus");
        assert_eq!(classify_key(gdk::Key::KP_Add, ctrl), KeyCmd::Zoom(SizeCmd::Bigger));
        assert_eq!(classify_key(gdk::Key::minus, ctrl), KeyCmd::Zoom(SizeCmd::Smaller));
        assert_eq!(classify_key(gdk::Key::KP_Subtract, ctrl), KeyCmd::Zoom(SizeCmd::Smaller));
        assert_eq!(classify_key(gdk::Key::_0, ctrl), KeyCmd::Zoom(SizeCmd::Reset));
        assert_eq!(classify_key(gdk::Key::KP_0, ctrl), KeyCmd::Zoom(SizeCmd::Reset));
        assert_eq!(classify_key(gdk::Key::minus, gdk::ModifierType::empty()), KeyCmd::Text('-'), "without Ctrl it is typed");
        assert_eq!(classify_key(gdk::Key::_0, gdk::ModifierType::empty()), KeyCmd::Text('0'));
        assert_eq!(classify_key(gdk::Key::minus, ctrl | gdk::ModifierType::ALT_MASK), KeyCmd::Other, "Ctrl+Alt+minus is not ours");
    }

    #[test]
    fn tab_cycles_the_modes_forward_and_back_and_wraps() {
        use crate::layout::Mode;
        assert_eq!(tab_target(Mode::Search, false, false), Some(Mode::Apps));
        assert_eq!(tab_target(Mode::Apps, false, false), Some(Mode::Files));
        assert_eq!(tab_target(Mode::Files, false, false), Some(Mode::Search), "wraps to the first tab");
        assert_eq!(tab_target(Mode::Search, true, false), Some(Mode::Files), "Shift+Tab wraps to the last tab");
        assert_eq!(tab_target(Mode::Files, true, false), Some(Mode::Apps));
        assert_eq!(tab_target(Mode::Apps, true, false), Some(Mode::Search));
        for mode in Mode::ALL {
            assert_eq!(tab_target(mode, false, true), None, "the open power wheel owns the keys");
            assert_eq!(tab_target(mode, true, true), None);
        }
    }

    #[test]
    fn escape_clears_then_hides_and_early_keys_are_ignored() {
        assert_eq!(esc_action(false), EscAction::Clear);
        assert_eq!(esc_action(true), EscAction::Hide);
        assert!(ignore_key_after_show(Some(0)));
        assert!(ignore_key_after_show(Some(149)));
        assert!(!ignore_key_after_show(Some(150)));
        assert!(!ignore_key_after_show(None), "never shown: nothing to wait for");
    }

    #[test]
    fn the_bar_and_the_plate_text() {
        assert_eq!(result_bar_texts(0, 2, false), ("Searching…".to_string(), "searching…".to_string()));
        assert_eq!(result_bar_texts(0, 0, false).0, "No results");
        assert_eq!(result_bar_texts(1, 0, false).0, "1 result");
        assert_eq!(result_bar_texts(5, 0, true), ("5 results".to_string(), "Shift+Enter: show in folder".to_string()));
    }

    /// Asks Amalgam Search (a D-Bus-activated runner) to Match "search-amalgam-handoff" and prints what comes back.
    /// `cargo test --release -p normandy-launcher -- --ignored --nocapture amalgam_match`
    #[test]
    #[ignore]
    fn amalgam_match() {
        let spec = discover_runners().into_iter().find(|r| r.id == "amalgam-search").expect("amalgam-search is not an enabled runner");
        let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).unwrap();
        let t = std::time::Instant::now();
        let reply = conn
            .call_sync(Some(&spec.service), &spec.path, KRUNNER_IFACE, "Match", Some(&("search-amalgam-handoff",).to_variant()), None, gio::DBusCallFlags::NONE, 5000, gio::Cancellable::NONE)
            .expect("Match failed");
        println!("Match answered in {:?}", t.elapsed());
        let hits = parse_matches(&reply, &spec, &spec.service);
        for h in &hits {
            println!("{:<10} {:<34} {}  (relevance {}, key {})", h.category, h.name, h.subtext, h.relevance, h.key);
        }
        assert!(hits.iter().any(|h| h.name == "search-amalgam-handoff.md"));
    }

    // --- Amalgam over its socket ---

    #[test]
    fn the_krunner_fallback_prefixes_only_plain_words() {
        let f = |q: &str| krunner_query(q, AmsMode::Fuzzy);
        assert_eq!(f("my notes"), "fuzzy:my fuzzy:notes");
        assert_eq!(f("\"my notes\" plan"), "\"my notes\" fuzzy:plan", "quoted text spans the space and stays exact");
        assert_eq!(f("\"open quote rest"), "\"open quote rest", "an unclosed quote runs to the end");
        assert_eq!(f("ext:md notes"), "ext:md fuzzy:notes", "a filter (a colon) is left alone");
        assert_eq!(f("fuzzy:abc def"), "fuzzy:abc fuzzy:def", "an existing fuzzy: is not doubled");
        assert_eq!(f("!temp notes"), "!temp fuzzy:notes", "a negation is left alone");
        assert_eq!(f("*.md a?c src/main notes"), "*.md a?c src/main fuzzy:notes", "wildcards and paths are left alone");
        assert_eq!(f("foo|bar a | b <x> c>d"), "foo|bar a | b <x> c>d", "operators and one-letter words are left alone");
        assert_eq!(f("x notes"), "x fuzzy:notes", "one letter is not a word to prefix");
        assert_eq!(f("é éa"), "é fuzzy:éa", "letters are counted, not bytes");
        assert_eq!(f("  two   words "), "  fuzzy:two   fuzzy:words ", "the spaces are kept as typed");
        assert_eq!(f(""), "");
        assert_eq!(krunner_query("my notes", AmsMode::Exact), "my notes");
        assert_eq!(krunner_query("my notes", AmsMode::Both), "my notes", "Both is Exact on krunner1");
        let amalgam = RunnerSpec { id: "amalgam-search".into(), ..spec("x") };
        assert_eq!(runner_query(&amalgam, "my notes", AmsMode::Fuzzy), "fuzzy:my fuzzy:notes");
        assert_eq!(runner_query(&spec("windows"), "my notes", AmsMode::Fuzzy), "my notes", "other runners get the text as typed");
    }

    #[test]
    fn the_json_reader_reads_the_whole_grammar() {
        let v = parse_json(r#" {"a": [1, -2.5, 3e2, -9223372036854775808], "s": "x\"y\\\/\n\u00e9\ud83d\ude00", "t": true, "f": false, "n": null, "o": {}} "#).unwrap();
        let a = v.get("a").and_then(Json::as_array).unwrap();
        assert_eq!(a.iter().map(|x| x.as_f64().unwrap()).collect::<Vec<_>>(), [1.0, -2.5, 300.0, -9.223372036854776e18]);
        assert_eq!(v.get("s").and_then(Json::as_str), Some("x\"y\\/\né😀"), "escapes, \\u and a surrogate pair");
        assert_eq!((v.get("t"), v.get("f"), v.get("n")), (Some(&Json::Bool(true)), Some(&Json::Bool(false)), Some(&Json::Null)));
        assert_eq!(v.get("o"), Some(&Json::Obj(vec![])));
        assert_eq!(v.get("missing"), None);
        assert_eq!(parse_json(r#""\ud83d""#).unwrap(), Json::Str("\u{fffd}".into()), "a lone surrogate becomes U+FFFD");
        assert_eq!(parse_json("[]").unwrap(), Json::Arr(vec![]));
        assert_eq!(Json::Num(-1.0).as_u64(), None);
        assert_eq!(Json::Num(1.5).as_u64(), None);
        assert_eq!(Json::Num(255.0).as_u64(), Some(255));
        for bad in ["", "{", "[1,]", "{\"a\" 1}", "\"open", "01", "1.", "-", "tru", "[1] x", "\"tab\there\"", "{\"a\":1,}", "\"\\q\""] {
            assert!(parse_json(bad).is_err(), "{bad:?} is not JSON");
        }
        assert!(parse_json(&"[".repeat(100)).is_err(), "nested too deep");
        assert!(parse_json(&format!("{}{}", "[".repeat(60), "]".repeat(60))).is_ok());
    }

    const REPLY: &str = r#"{"search": {"entries": [{"path": [47, 104, 47, 97, 45, 110, 111, 116, 101, 115, 46, 109, 100], "name_start": 3, "kind": "file", "size": 266092, "modified": 1793996333, "created": -9223372036854775808, "items": 0}, {"path": [47, 104, 47, 255, 120, 121], "name_start": 3, "kind": "folder", "size": 0, "modified": 1, "created": 2, "items": 4}], "total": 44, "generation": 2450, "elapsed_ms": 1.8, "id": 7, "details": [{"score": 117, "ranges": [[0, 1], [2, 7], [9, 99], [5, 5]], "mime": "text/markdown"}, {"score": -3, "ranges": [[0, 2]], "mime": "inode/directory"}]}, "status": {"phase": "idle", "entries": 3901423, "nested": {"x": [1, {"y": null}]}}, "error": null}"#;

    #[test]
    fn replies_are_parsed_with_byte_paths_and_details() {
        let AmsReply::Results { id, total, entries } = parse_reply(REPLY).unwrap() else { panic!("results expected") };
        assert_eq!((id, total, entries.len()), (Some(7), 44, 2));
        let a = &entries[0];
        assert_eq!((a.path.as_slice(), a.name_start, a.kind), (b"/h/a-notes.md".as_slice(), 3, EntryKind::File));
        assert_eq!(a.score, Some(117.0));
        assert_eq!(a.ranges, [(0, 1), (2, 7), (9, 10)], "kept inside the name (10 bytes); an empty range dropped");
        assert_eq!(a.mime.as_deref(), Some("text/markdown"));
        let b = &entries[1];
        assert_eq!((b.path.as_slice(), b.kind, b.score), (b"/h/\xffxy".as_slice(), EntryKind::Folder, Some(-3.0)), "a non-UTF-8 path, a negative score");
        // no details at all, or null, or fewer than the entries
        let no_details = REPLY.replace(r#""details": [{"score": 117, "ranges": [[0, 1], [2, 7], [9, 99], [5, 5]], "mime": "text/markdown"}, {"score": -3, "ranges": [[0, 2]], "mime": "inode/directory"}]"#, r#""details": null"#);
        let AmsReply::Results { entries, .. } = parse_reply(&no_details).unwrap() else { panic!() };
        assert!(entries.iter().all(|e| e.score.is_none() && e.ranges.is_empty() && e.mime.is_none()), "details null");
        let short = REPLY.replace(r#", {"score": -3, "ranges": [[0, 2]], "mime": "inode/directory"}"#, "");
        let AmsReply::Results { entries, .. } = parse_reply(&short).unwrap() else { panic!() };
        assert_eq!((entries[0].score, entries[1].score, entries[1].mime.clone()), (Some(117.0), None, None), "details shorter than the entries");
        let missing = r#"{"search": {"entries": [{"path": [47, 120], "name_start": 1, "kind": "link"}], "total": 1}, "error": null}"#;
        let AmsReply::Results { id, entries, .. } = parse_reply(missing).unwrap() else { panic!() };
        assert_eq!((id, entries[0].kind, entries[0].mime.clone()), (None, EntryKind::Link, None), "no id, no details key, no mime");
        assert_eq!(parse_reply(r#"{"search": null, "status": {}, "error": "Bad query: x"}"#).unwrap(), AmsReply::Error("Bad query: x".into()));
        assert_eq!(parse_reply(r#"{"search": null, "error": "Query cancelled"}"#).unwrap(), AmsReply::Error(AMS_CANCELLED.into()));
        assert!(parse_reply(r#"{"search": null, "error": null}"#).is_err(), "neither results nor an error");
        assert!(parse_reply(r#"{"search": {"entries": [{"path": [47, 256]}]}, "error": null}"#).is_err(), "a path byte above 255");
        assert!(parse_reply(r#"{"search": {"entries": [{"path": "/x"}]}, "error": null}"#).is_err(), "a path that is not bytes");
        let past = r#"{"search": {"entries": [{"path": [47, 120], "name_start": 9, "kind": "file"}]}, "error": null}"#;
        let AmsReply::Results { entries, .. } = parse_reply(past).unwrap() else { panic!() };
        assert_eq!(entries[0].name_start, 2, "a name start past the path is kept inside it");
    }

    #[test]
    fn names_are_decoded_and_ranges_follow_the_text() {
        assert_eq!(display_name(b"a-notes.md", &[(2, 7), (0, 1)]), ("a-notes.md".to_string(), vec![(0, 1), (2, 7)]), "sorted");
        assert_eq!(display_name(b"abcdef", &[(0, 3), (2, 5), (5, 6)]).1, [(0, 6)], "overlapping and touching ranges merge");
        // one invalid byte (0xff) becomes U+FFFD (3 bytes): what follows moves by 2
        let (text, r) = display_name(b"\xffxy", &[(1, 3)]);
        assert_eq!((text.as_str(), r.as_slice()), ("\u{fffd}xy", [(3, 5)].as_slice()));
        assert_eq!(display_name(b"\xffxy", &[(0, 1)]).1, [(0, 3)], "the invalid byte itself is its whole replacement character");
        assert_eq!(display_name(b"a\xe2\x82z", &[(1, 2)]).1, [(1, 4)], "a range ending inside an invalid sequence covers its replacement");
        // a range that cuts into a character (é is 2 bytes) is widened to the whole character
        let (text, r) = display_name("née.txt".as_bytes(), &[(2, 3)]);
        assert_eq!((text.as_str(), r.as_slice()), ("née.txt", [(1, 3)].as_slice()));
        assert_eq!(display_name(b"abc", &[(2, 2), (3, 1)]).1, [], "empty and backwards ranges are dropped");
        assert_eq!(display_name(b"abc", &[(1, 99)]).1, [(1, 3)], "kept inside the name");
    }

    #[test]
    fn entries_become_file_cards() {
        let AmsReply::Results { entries, .. } = parse_reply(&REPLY.replace("[47, 104, 47,", "[47, 104, 111, 109, 101, 47, 120, 47,").replace("\"name_start\": 3", "\"name_start\": 8")).unwrap() else { panic!() };
        // entry 0: /home/x/a-notes.md (name at 8), entry 1: /home/x/\xffxy
        let hits = ams_hits(&entries, std::path::Path::new("/home/x"));
        assert_eq!(hits.len(), 2);
        let (a, b) = (&hits[0], &hits[1]);
        assert_eq!((a.name.as_str(), a.category.as_str(), a.subtext.as_str()), ("a-notes.md", "File", "~"));
        assert_eq!(a.key, "file:///home/x/a-notes.md");
        assert_eq!(a.highlight(), [(0, 1), (2, 7), (9, 10)]);
        assert!(a.can_show_in_folder() && a.relevance > b.relevance, "the server's order is kept");
        assert_eq!((b.name.as_str(), b.category.as_str()), ("\u{fffd}xy", "Folder"));
        assert_eq!(b.highlight(), [(0, 4)], "[0, 2) of the raw bytes: the replacement character and x");
        let HitSource::File { path, folder, .. } = &b.source else { panic!("a file hit") };
        use std::os::unix::ffi::OsStrExt;
        assert_eq!((path.as_os_str().as_bytes(), *folder), (b"/home/x/\xffxy".as_slice(), true), "the raw bytes open the file");
        assert_eq!(b.key, "file:///home/x/%FFxy", "the URI escapes the byte");
    }

    #[test]
    fn the_folder_line_shortens_the_home_folder() {
        assert_eq!(folder_text(b"/home/x/Projects/", b"/home/x"), "~/Projects");
        assert_eq!(folder_text(b"/home/x/", b"/home/x/"), "~");
        assert_eq!(folder_text(b"/home/xy/", b"/home/x"), "/home/xy", "a longer name is not the home folder");
        assert_eq!(folder_text(b"/", b"/home/x"), "/");
        assert_eq!(folder_text(b"", b"/home/x"), "/");
        assert_eq!(folder_text(b"/srv/\xff/", b""), "/srv/\u{fffd}", "no home: shown as it is, decoded for display");
    }

    #[test]
    fn the_request_carries_every_mandatory_field() {
        let line = search_request("say \"hi\" \\ \n", AmsMode::Fuzzy, 20, 42);
        assert!(line.ends_with("}\n") && line.matches('\n').count() == 1, "one line, newline-terminated");
        let v = parse_json(&line).unwrap();
        assert_eq!(v.get("command").and_then(Json::as_str), Some("search"), "the protocol's tag");
        assert_eq!(v.get("query").and_then(Json::as_str), Some("say \"hi\" \\ \n"), "quotes, backslashes and control characters escaped");
        assert_eq!(v.get("sort").and_then(Json::as_str), Some("Relevance"));
        assert_eq!(v.get("descending"), Some(&Json::Bool(false)));
        assert_eq!((v.get("limit").and_then(Json::as_u64), v.get("offset").and_then(Json::as_u64)), (Some(20), Some(0)));
        assert_eq!(v.get("mode").and_then(Json::as_str), Some("fuzzy"));
        assert_eq!(v.get("session").and_then(Json::as_str), Some("launcher"));
        assert_eq!(v.get("id").and_then(Json::as_u64), Some(42));
        assert_eq!((v.get("details"), v.get("recent")), (Some(&Json::Bool(true)), Some(&Json::Bool(true))));
        for m in AmsMode::ALL {
            assert_eq!(parse_json(&search_request("x", m, 1, 1)).unwrap().get("mode").and_then(Json::as_str), Some(m.as_str()));
        }
        assert_eq!(parse_json(SHUTDOWN_REQUEST).unwrap().get("command").and_then(Json::as_str), Some("shutdown"));
    }

    #[test]
    fn the_modes_parse() {
        assert_eq!(AmsMode::parse(" Fuzzy "), Some(AmsMode::Fuzzy));
        assert_eq!(AmsMode::parse("BOTH"), Some(AmsMode::Both));
        assert_eq!(AmsMode::parse("exact"), Some(AmsMode::Exact));
        assert_eq!(AmsMode::parse("fuzz"), None);
        assert_eq!(AmsMode::default(), AmsMode::Exact);
        assert!(AmsMode::ALL.iter().all(|m| AmsMode::parse(m.as_str()) == Some(*m) && AmsMode::ALL[m.index()] == *m));
        assert_eq!(KrunnerUse::parse("Fallback"), Some(KrunnerUse::Fallback));
        assert_eq!(KrunnerUse::parse("on"), None, "only off | fallback");
        assert_eq!(KrunnerUse::default(), KrunnerUse::Off);
        assert_eq!(socket_from_paths_output("{\n  \"data_dir\": \"/c/a\",\n  \"search_socket\": \"/c/a/search.sock\"\n}\n"), Some("/c/a/search.sock".into()));
        assert_eq!(socket_from_paths_output("{\"search_socket\": \"relative\"}"), None);
        assert_eq!(socket_from_paths_output("not json"), None);
    }

    /// `search_files = always` (Search mixes apps and files, as before the prompt default).
    #[test]
    fn with_search_files_always_krunner_is_asked_only_as_a_fallback() {
        use crate::layout::Mode;
        let mut amalgam = spec("amalgam-search");
        amalgam.min_letters = 3;
        let runners = vec![amalgam, spec("windows")];
        let always = FileSearch { when: SearchFiles::Always, ..FileSearch::default() };
        let plan = |k, a, m, q| plan_search(k, a, &runners, m, q, AmsMode::Fuzzy, &always);
        use AmsAvail::*;
        use KrunnerUse::*;
        for avail in [Starting, Ready, Unavailable] {
            assert!(plan(Off, avail, Mode::Search, "notes").runners.is_empty(), "off: no runner ever ({avail:?})");
            assert_eq!(plan(Off, avail, Mode::Search, "notes").amalgam, avail != Unavailable);
            assert_eq!(plan(Fallback, avail, Mode::Apps, "notes").expected(), 0, "Apps asks nothing");
        }
        assert!(plan(Fallback, Ready, Mode::Search, "notes").runners.is_empty(), "fallback, socket there: no runner");
        assert!(plan(Fallback, Starting, Mode::Search, "notes").runners.is_empty(), "fallback, socket starting: the search waits for it");
        let fb = plan(Fallback, Unavailable, Mode::Search, "my notes");
        assert!(!fb.amalgam);
        assert_eq!(fb.runners.iter().map(|(o, r, q)| (*o, r.id.as_str(), q.as_str())).collect::<Vec<_>>(), [(1, "amalgam-search", "fuzzy:my fuzzy:notes"), (2, "windows", "my notes")], "orders from 1; Amalgam's runner gets fuzzy:");
        assert_eq!(plan(Fallback, Unavailable, Mode::Files, "my notes").runners.len(), 1, "Files: the file sources only");
        assert!(!plan(Off, Ready, Mode::Search, "ab").amalgam, "under three letters no file search");
        assert!(plan(Off, Ready, Mode::Files, " abc ").amalgam);
        assert_eq!(plan(Fallback, Unavailable, Mode::Search, "ab").runners.len(), 1, "the windows runner still from 2 letters");
        assert_eq!(plan(Off, Ready, Mode::Search, "notes").expected(), 1);
    }

    #[test]
    fn the_files_prefix_and_setting_parse() {
        assert_eq!(SearchFiles::parse(" Always "), Some(SearchFiles::Always));
        assert_eq!(SearchFiles::parse("PROMPT"), Some(SearchFiles::Prompt));
        assert_eq!(SearchFiles::parse("never"), None);
        assert_eq!(SearchFiles::default(), SearchFiles::Prompt, "files only when asked for");
        for w in [SearchFiles::Prompt, SearchFiles::Always] {
            assert_eq!(SearchFiles::parse(w.as_str()), Some(w));
        }
        assert_eq!(FileSearch::default().prefix, "/");
        assert_eq!(parse_files_prefix(" / "), Some("/".into()));
        assert_eq!(parse_files_prefix("f "), Some("f".into()), "whitespace-trimmed");
        assert_eq!(parse_files_prefix("??"), Some("??".into()), "any text");
        assert_eq!(parse_files_prefix(""), None);
        assert_eq!(parse_files_prefix("   "), None, "only spaces: invalid");
    }

    #[test]
    fn the_prefix_is_taken_off_once_with_the_spaces_after_it() {
        let fs = FileSearch::default();
        assert_eq!(fs.strip("/notes"), Some("notes"));
        assert_eq!(fs.strip("/  my notes "), Some("my notes "), "the spaces after the prefix go, the rest stays");
        assert_eq!(fs.strip("//etc"), Some("/etc"), "exactly one prefix");
        assert_eq!(fs.strip("  /notes"), Some("notes"), "spaces before the prefix are allowed");
        assert_eq!(fs.strip("/"), Some(""));
        assert_eq!(fs.strip("no/tes"), None, "only at the start");
        assert_eq!(fs.strip(""), None);
        let f = FileSearch { prefix: parse_files_prefix("f ").unwrap(), ..FileSearch::default() };
        assert_eq!(f.strip("f notes"), Some("notes"));
        assert_eq!(f.strip("firefox"), Some("irefox"), "a letter prefix takes every query starting with it");
        assert_eq!(FileSearch { prefix: String::new(), ..FileSearch::default() }.strip("/notes"), None, "no prefix, never");
    }

    #[test]
    fn plan_search_per_mode_setting_prefix_and_length() {
        use crate::layout::Mode;
        let mut amalgam = spec("amalgam-search");
        amalgam.min_letters = 3;
        let runners = vec![amalgam, spec("windows")];
        let prompt = FileSearch::default();
        let always = FileSearch { when: SearchFiles::Always, ..FileSearch::default() };
        use AmsAvail::*;
        use KrunnerUse::*;
        // (setting, mode, query) -> (Amalgam asked, the fallback's runners with Amalgam unavailable: (id, text))
        type Row<'a> = (&'a FileSearch, Mode, &'a str, bool, Vec<(&'a str, &'a str)>);
        let rows: Vec<Row> = vec![
            // prompt, Search: apps only without the prefix, at any length; files only with it, from 3 letters after it
            (&prompt, Mode::Search, "ab", false, vec![]),
            (&prompt, Mode::Search, "notes", false, vec![]),
            (&prompt, Mode::Search, "/ab", false, vec![]),
            (&prompt, Mode::Search, "/notes", true, vec![("amalgam-search", "fuzzy:notes")]),
            (&prompt, Mode::Search, "/ my notes", true, vec![("amalgam-search", "fuzzy:my fuzzy:notes")]),
            // always, Search: mixed as before; the prefix still makes it files only (the file sources only)
            (&always, Mode::Search, "ab", false, vec![("windows", "ab")]),
            (&always, Mode::Search, "notes", true, vec![("amalgam-search", "fuzzy:notes"), ("windows", "notes")]),
            (&always, Mode::Search, "/ab", false, vec![]),
            (&always, Mode::Search, "/notes", true, vec![("amalgam-search", "fuzzy:notes")]),
            // Files: as before in either setting; a typed prefix is taken off too
            (&prompt, Mode::Files, "ab", false, vec![]),
            (&prompt, Mode::Files, "notes", true, vec![("amalgam-search", "fuzzy:notes")]),
            (&prompt, Mode::Files, "/ab", false, vec![]),
            (&always, Mode::Files, "/notes", true, vec![("amalgam-search", "fuzzy:notes")]),
            // Apps: never a file search, the prefix is just text
            (&prompt, Mode::Apps, "notes", false, vec![]),
            (&always, Mode::Apps, "/notes", false, vec![]),
        ];
        for (fs, mode, q, amalgam, fallback) in rows {
            let ready = plan_search(Off, Ready, &runners, mode, q, AmsMode::Fuzzy, fs);
            assert_eq!(ready.amalgam, amalgam, "{:?} {mode:?} {q:?}: Amalgam", fs.when);
            assert!(ready.runners.is_empty(), "{:?} {mode:?} {q:?}: krunner = off asks no runner", fs.when);
            let fb = plan_search(Fallback, Unavailable, &runners, mode, q, AmsMode::Fuzzy, fs);
            assert!(!fb.amalgam);
            let got: Vec<(&str, &str)> = fb.runners.iter().map(|(_, r, t)| (r.id.as_str(), t.as_str())).collect();
            assert_eq!(got, fallback, "{:?} {mode:?} {q:?}: the fallback's runners and their text", fs.when);
        }
    }

    #[test]
    fn the_scope_of_each_tab() {
        use crate::layout::Mode;
        let (prompt, always) = (FileSearch::default(), FileSearch { when: SearchFiles::Always, ..FileSearch::default() });
        let s = |apps, files, forced, text| Scope { apps, files, forced, text };
        assert_eq!(prompt.scope(Mode::Search, "kate"), s(true, false, false, "kate"));
        assert_eq!(always.scope(Mode::Search, "kate"), s(true, true, false, "kate"));
        assert_eq!(prompt.scope(Mode::Search, "/kate"), s(false, true, true, "kate"));
        assert_eq!(always.scope(Mode::Search, "/kate"), s(false, true, true, "kate"));
        assert_eq!(prompt.scope(Mode::Files, "/kate"), s(false, true, false, "kate"), "Files: taken off, not 'forced'");
        assert_eq!(prompt.scope(Mode::Apps, "/kate"), s(true, false, false, "/kate"));
        assert_eq!(prompt.scope(Mode::Search, "/ kate ").file_len(), 4);
    }

    use ServerCmd::*;

    fn up(life: &mut ServerLife) {
        assert_eq!(life.show(), [Probe]);
        assert_eq!(life.probed(false, false), [Spawn], "nothing answers: our child is started");
        assert_eq!(life.probed(false, false), [ProbeSoon], "still starting: try again soon, never a second spawn");
        assert_eq!(life.probed(true, true), [Ready]);
        assert_eq!((life.child(), life.avail(), life.foreign()), (Child::Up, AmsAvail::Ready, false));
    }

    #[test]
    fn our_server_starts_on_show_and_stops_after_the_hide() {
        let mut life = ServerLife::default();
        up(&mut life);
        assert_eq!(life.hidden(), [Shutdown], "ours: shut down once hidden");
        assert_eq!(life.child(), Child::Stopping);
        assert_eq!(life.child_exited(), [], "hidden: nothing more");
        assert_eq!(life.child(), Child::None);
        up(&mut life); // the next show starts it again
    }

    #[test]
    fn a_server_that_was_there_is_used_and_never_shut_down() {
        let mut life = ServerLife::default();
        assert_eq!(life.show(), [Probe]);
        assert_eq!(life.probed(true, false), [Ready], "a socket answers (a window, the TUI, a daemon): used as is");
        assert_eq!((life.child(), life.foreign()), (Child::None, true));
        assert_eq!(life.hidden(), [], "not ours: never shut down");
        // our child starting while someone else's server appears (the race): theirs is used, ours exits by itself (exit 2)
        assert_eq!(life.show(), [Probe]);
        assert_eq!(life.probed(false, false), [Spawn]);
        assert_eq!(life.probed(true, false), [Ready], "the answer came from another pid");
        assert_eq!(life.child(), Child::Starting, "ours never answered");
        assert_eq!(life.child_exited(), [], "ours went (exit 2): the foreign one stays in use");
        assert_eq!(life.hidden(), [], "and it is not shut down");
    }

    #[test]
    fn never_two_spawns() {
        let mut life = ServerLife::default();
        assert_eq!(life.show(), [Probe]);
        assert_eq!(life.probed(false, false), [Spawn]);
        // a failed search while ours starts: the spawn's own poll is the probe in flight; never a second spawn
        assert_eq!(life.search_failed(), [], "one probe at a time");
        assert_eq!(life.probed(false, false), [ProbeSoon]);
        assert_eq!(life.search_failed(), [], "the poll is still running");
        assert_eq!(life.probed(false, false), [ProbeSoon]);
        assert_eq!(life.show(), [], "a show while it starts waits for it");
        assert_eq!(life.probed(false, false), [ProbeSoon]);
        let spawns = [life.probed(false, false), life.probed(false, false)].concat();
        assert!(!spawns.contains(&Spawn));
    }

    #[test]
    fn a_reshow_during_the_shutdown_waits_for_the_exit_then_starts_again() {
        let mut life = ServerLife::default();
        up(&mut life);
        assert_eq!(life.hidden(), [Shutdown]);
        assert_eq!(life.show(), [], "shown again before ours has exited: wait");
        assert_eq!(life.avail(), AmsAvail::Starting, "a search typed now waits");
        assert_eq!(life.probed(true, true), [], "the dying socket is not adopted");
        assert_eq!(life.child_exited(), [Probe], "gone: look again");
        assert_eq!(life.probed(false, false), [Spawn], "then a new one");
        assert_eq!(life.probed(true, true), [Ready]);
    }

    #[test]
    fn a_hide_while_starting_terminates_and_the_idle_exit_restarts() {
        let mut life = ServerLife::default();
        assert_eq!(life.show(), [Probe]);
        assert_eq!(life.probed(false, false), [Spawn]);
        assert_eq!(life.hidden(), [Terminate], "no socket to send shutdown to: SIGTERM (a clean stop)");
        assert_eq!(life.probed(true, true), [], "a late answer while hidden is ignored");
        assert_eq!(life.child_exited(), []);
        // shown for longer than the idle exit: ours exits by itself, the next search looks again and restarts it
        up(&mut life);
        assert_eq!(life.child_exited(), [Probe]);
        assert_eq!(life.probed(false, false), [Spawn], "it had answered before, so a restart is allowed");
        assert_eq!(life.probed(true, true), [Ready]);
        assert_eq!(life.stop(), [Terminate], "the module stops: SIGTERM");
    }

    #[test]
    fn a_failed_start_is_not_retried_until_the_next_show() {
        let mut life = ServerLife::default();
        assert_eq!(life.show(), [Probe]);
        assert_eq!(life.probed(false, false), [Spawn]);
        assert_eq!(life.spawn_failed(), [Unavailable]);
        assert_eq!(life.avail(), AmsAvail::Unavailable);
        assert_eq!(life.search_failed(), [Probe]);
        assert_eq!(life.probed(false, false), [Unavailable], "no second spawn this show");
        assert_eq!(life.hidden(), []);
        // the next show tries again; this time the start times out
        assert_eq!(life.show(), [Probe]);
        assert_eq!(life.probed(false, false), [Spawn]);
        assert_eq!(life.start_timed_out(), [Unavailable]);
        assert_eq!(life.probed(false, false), [], "no more polling after the time-out");
        assert_eq!(life.probed(true, true), [Ready], "a probe that still lands after the time-out is taken");
        assert_eq!(life.start_timed_out(), [], "a late timer changes nothing");
        // a child that exits before ever answering counts as a failed start
        let mut life = ServerLife::default();
        assert_eq!(life.show(), [Probe]);
        assert_eq!(life.probed(false, false), [Spawn]);
        assert_eq!(life.child_exited(), [Probe]);
        assert_eq!(life.probed(false, false), [Unavailable], "not started again on every key");
    }

    /// The real socket client against a fake server (a thread with a std `UnixListener`; no `ams` is involved) on a
    /// socket in scratch/launcher-amalgam/: the probe reads the peer pid (SO_PEERCRED: this very process), a search line
    /// arrives intact and the canned reply parses, and a shutdown whose expected pid is not the server's sends NOTHING.
    /// Ignored because every run leaves its socket file there (the folder is listed in docs/safe-to-delete.md).
    /// `cargo test --release -p normandy-launcher --lib -- --ignored --exact search::tests::the_socket_client_against_a_fake_server`
    #[test]
    #[ignore]
    fn the_socket_client_against_a_fake_server() {
        use std::io::{BufRead, BufReader, Read, Write};
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/launcher-amalgam");
        std::fs::create_dir_all(&dir).unwrap();
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis();
        let path = dir.join(format!("fake-server-{stamp}.sock"));
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let accept = || {
                let (s, _) = listener.accept().unwrap();
                s.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
                s
            };
            // 1: the probe connects and closes without a byte
            let mut probe = Vec::new();
            accept().read_to_end(&mut probe).unwrap();
            // 2: a search: one line in, one line out
            let s = accept();
            let mut line = String::new();
            BufReader::new(&s).read_line(&mut line).unwrap();
            (&s).write_all(format!("{REPLY}\n").as_bytes()).unwrap();
            drop(s);
            // 3: a shutdown meant for another pid: nothing may arrive
            let mut got = Vec::new();
            accept().read_to_end(&mut got).unwrap();
            (probe, line, got)
        });
        let ctx = glib::MainContext::default();
        let me = std::process::id() as i32;
        assert_eq!(ctx.block_on(ams_probe(path.clone())), Some(Some(me)), "the peer pid is the server's (this process)");
        let request = search_request("my notes", AmsMode::Fuzzy, 20, 7);
        let line = ctx.block_on(ams_exchange(path.clone(), request.clone(), None)).expect("the search");
        assert!(matches!(parse_reply(&line), Ok(AmsReply::Results { id: Some(7), .. })), "the reply parses: {line:.80}");
        let refused = ctx.block_on(ams_exchange(path.clone(), SHUTDOWN_REQUEST.to_string(), Some(me + 1)));
        assert!(matches!(refused, Err(AmsError::Io(_))), "a server that is not our child is refused");
        let (probe, sent, got) = server.join().unwrap();
        assert!(probe.is_empty(), "the probe sends nothing");
        assert_eq!(sent, request, "the search line arrived intact");
        assert!(got.is_empty(), "not a byte of the shutdown reached the other server");
        assert!(ctx.block_on(ams_probe(path)).is_none(), "the listener is gone: nothing answers (a stale socket file)");
    }

    /// Talks to an ALREADY RUNNING Amalgam socket (a window, the TUI or a daemon), if there is one at the default path:
    /// one search, never a shutdown, nothing started. Skips (passes) when nothing answers.
    /// `cargo test --release -p normandy-launcher --lib -- --ignored --exact search::tests::a_running_socket_answers`
    #[test]
    #[ignore]
    fn a_running_socket_answers() {
        let path = default_socket_path();
        let ctx = glib::MainContext::default();
        let Some(pid) = ctx.block_on(ams_probe(path.clone())) else {
            println!("no Amalgam socket answers at {}: skipped", path.display());
            return;
        };
        println!("socket {} answers, server pid {pid:?}", path.display());
        let t = std::time::Instant::now();
        let line = ctx.block_on(ams_exchange(path, search_request("launcher", AmsMode::Both, 5, 99), None)).expect("the search failed");
        println!("answered in {:?}", t.elapsed());
        match parse_reply(&line).expect("an unreadable reply") {
            AmsReply::Results { id, total, entries } => {
                assert_eq!(id, Some(99), "the id is echoed");
                println!("{total} found");
                for h in ams_hits(&entries, &glib::home_dir()) {
                    println!("{:<7} {:<40} {}  ranges {:?}", h.category, h.name, h.subtext, h.highlight());
                }
            }
            AmsReply::Error(e) => panic!("the server said: {e}"),
        }
    }
}
