//! The right-click menu of the launcher, as DATA: a renderer-agnostic tree (`MenuItem`) built from what Kickoff 6.8 shows
//! (docs/research-kickoff.md section 1; each builder names the Kickoff table row it follows), and `activate`, which turns a
//! chosen item's id into effects (D-Bus calls, processes, file edits). Nothing here draws: the renderer is another process
//! (the system's Kvantum-styled Qt menu, over D-Bus), which gets the tree through `to_variant` and sends the id back.
//!
//! Layers, so tests never touch the system:
//! * `Ctx` is everything the menus depend on (activities, favourite links, panel, kiosk flags ...). `Ctx::probe` reads the
//!   live system (read-only); tests write a `Ctx` by hand.
//! * the builders (`app_menu`, `recent_app_menu`, `favourite_file_menu`, `recent_file_menu`, `runner_menu`) are pure
//!   functions of a `Ctx` and an item.
//! * `plan` turns an item id into `Effect`s (also pure); `activate` = `plan` + `run_effect` (the only part that acts).
//!
//! Labels are raw: Kickoff escapes `&` as `&&` for Qt's mnemonic syntax; that belongs to the Qt renderer.

use std::path::Path;

use gtk::gio::{self, prelude::*};
use gtk::glib;

use crate::data::{self, Launch, MainKickoff, PIN_AGENT, PIN_AGENT_DOCUMENTS};
use crate::layout::Target;
use crate::search::HitSource;
use crate::view::Ui;

// ---------------------------------------------------------------------------------------------------------------
// The model

/// What a row is.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Action,
    Separator,
    /// A disabled heading ("Recent Files", "Open with:").
    Title,
    Submenu(Vec<MenuItem>),
}

/// One row of a menu.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    /// What `activate` gets back (empty for separators and titles).
    pub id: String,
    pub label: String,
    /// A theme icon name, or an absolute file path; empty for none.
    pub icon_name: String,
    pub enabled: bool,
    /// `Some` makes it a check item.
    pub checked: Option<bool>,
    pub kind: Kind,
}

impl MenuItem {
    pub fn action(id: String, label: &str, icon: &str) -> Self {
        Self { id, label: label.to_string(), icon_name: icon.to_string(), enabled: true, checked: None, kind: Kind::Action }
    }
    pub fn check(id: String, label: &str, checked: bool) -> Self {
        Self { checked: Some(checked), ..Self::action(id, label, "") }
    }
    pub fn separator() -> Self {
        Self { id: String::new(), label: String::new(), icon_name: String::new(), enabled: false, checked: None, kind: Kind::Separator }
    }
    pub fn title(label: &str) -> Self {
        Self { id: String::new(), label: label.to_string(), icon_name: String::new(), enabled: false, checked: None, kind: Kind::Title }
    }
    pub fn submenu(label: &str, icon: &str, items: Vec<MenuItem>) -> Self {
        Self { id: String::new(), label: label.to_string(), icon_name: icon.to_string(), enabled: true, checked: None, kind: Kind::Submenu(items) }
    }
    fn is_separator(&self) -> bool {
        self.kind == Kind::Separator
    }
    /// The first part of the id (`fav-add` of `fav-add\x1f<id>`).
    fn verb(&self) -> &str {
        self.id.split(SEP).next().unwrap_or("")
    }
}

/// QMenu drops a separator at the start or the end of a menu and collapses doubled ones; Kickoff's lists contain some (see
/// research 1.0), so the tree is cleaned the same way (submenus too).
pub fn collapse_separators(items: Vec<MenuItem>) -> Vec<MenuItem> {
    let mut out: Vec<MenuItem> = Vec::new();
    for mut item in items {
        if let Kind::Submenu(children) = item.kind {
            item.kind = Kind::Submenu(collapse_separators(children));
        }
        if item.is_separator() && out.last().is_none_or(MenuItem::is_separator) {
            continue;
        }
        out.push(item);
    }
    while out.last().is_some_and(MenuItem::is_separator) {
        out.pop();
    }
    out
}

/// The D-Bus form of a tree: `a(issssbi)`, one row per item, depth first; (parent row or -1, kind `action` | `separator` |
/// `title` | `submenu`, id, label, icon, enabled, checked: -1 not checkable / 0 / 1). Flat, because a recursive structure
/// is awkward in QtDBus.
pub const MENU_SIGNATURE: &str = "a(issssbi)";

type Row = (i32, String, String, String, String, bool, i32);

pub fn to_variant(items: &[MenuItem]) -> glib::Variant {
    fn walk(items: &[MenuItem], parent: i32, rows: &mut Vec<Row>) {
        for item in items {
            let (kind, children) = match &item.kind {
                Kind::Action => ("action", None),
                Kind::Separator => ("separator", None),
                Kind::Title => ("title", None),
                Kind::Submenu(c) => ("submenu", Some(c)),
            };
            let checked = item.checked.map_or(-1, i32::from);
            let at = rows.len() as i32;
            rows.push((parent, kind.to_string(), item.id.clone(), item.label.clone(), item.icon_name.clone(), item.enabled, checked));
            if let Some(c) = children {
                walk(c, at, rows);
            }
        }
    }
    let mut rows: Vec<Row> = Vec::new();
    walk(items, -1, &mut rows);
    rows.to_variant()
}

/// The tree of a `to_variant` value (None if it has another shape).
pub fn from_variant(v: &glib::Variant) -> Option<Vec<MenuItem>> {
    let rows = v.get::<Vec<Row>>()?;
    let item_of = |row: &Row| MenuItem {
        id: row.2.clone(),
        label: row.3.clone(),
        icon_name: row.4.clone(),
        enabled: row.5,
        checked: (row.6 >= 0).then_some(row.6 == 1),
        kind: match row.1.as_str() {
            "separator" => Kind::Separator,
            "title" => Kind::Title,
            "submenu" => Kind::Submenu(Vec::new()),
            _ => Kind::Action,
        },
    };
    fn build(rows: &[Row], parent: i32, item_of: &dyn Fn(&Row) -> MenuItem) -> Vec<MenuItem> {
        rows.iter()
            .enumerate()
            .filter(|(_, r)| r.0 == parent)
            .map(|(i, r)| {
                let mut item = item_of(r);
                if matches!(item.kind, Kind::Submenu(_)) {
                    item.kind = Kind::Submenu(build(rows, i as i32, item_of));
                }
                item
            })
            .collect()
    }
    Some(build(&rows, -1, &item_of))
}

/// The tree as indented text (for the developer print).
pub fn describe(items: &[MenuItem]) -> String {
    fn walk(items: &[MenuItem], depth: usize, out: &mut String) {
        for item in items {
            let pad = "    ".repeat(depth);
            let check = match item.checked {
                Some(true) => "[x] ",
                Some(false) => "[ ] ",
                None => "",
            };
            let line = match &item.kind {
                Kind::Separator => format!("{pad}-----"),
                Kind::Title => format!("{pad}== {} ==", item.label),
                Kind::Action => format!("{pad}{check}{}   [{}]{}", item.label, item.icon_name, if item.enabled { "" } else { " (disabled)" }),
                Kind::Submenu(_) => format!("{pad}{} >   [{}]", item.label, item.icon_name),
            };
            out.push_str(&line);
            out.push('\n');
            if let Kind::Submenu(children) = &item.kind {
                walk(children, depth + 1, out);
            }
        }
    }
    let mut out = String::new();
    walk(items, 0, &mut out);
    out
}

/// `s` as a JSON string literal, quotes included (RFC 8259 section 7): `"` and `\` are escaped, the control characters
/// below U+0020 become `\b \f \n \r \t` or `\u00xx` (the ids contain U+001F, `SEP`), everything else (unicode too) stays
/// as it is: the text is UTF-8 and so is the service's JSON parser.
pub fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The tree as the `items_json` of normandy-menu's `Popup` (menu/README.md): an array of
/// `{"id","label","icon","enabled","kind"[,"checked"][,"children"]}`. `checked` is written only for check items (the service
/// makes an item checkable as soon as the key exists), `children` only for submenus. `&` is NOT escaped here: the service
/// doubles it for Qt itself.
pub fn to_json(items: &[MenuItem]) -> String {
    let mut out = String::from("[");
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let kind = match &item.kind {
            Kind::Action => "action",
            Kind::Separator => "separator",
            Kind::Title => "title",
            Kind::Submenu(_) => "submenu",
        };
        out.push_str(&format!(
            "{{\"id\":{},\"label\":{},\"icon\":{},\"enabled\":{},\"kind\":\"{kind}\"",
            json_string(&item.id),
            json_string(&item.label),
            json_string(&item.icon_name),
            item.enabled
        ));
        if let Some(checked) = item.checked {
            out.push_str(&format!(",\"checked\":{checked}"));
        }
        if let Kind::Submenu(children) = &item.kind {
            out.push_str(",\"children\":");
            out.push_str(&to_json(children));
        }
        out.push('}');
    }
    out.push(']');
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Ids

const SEP: char = '\u{1f}';

fn make_id(verb: &str, args: &[&str]) -> String {
    let mut id = verb.to_string();
    for a in args {
        id.push(SEP);
        id.push_str(a);
    }
    id
}

fn split_id(id: &str) -> Vec<&str> {
    id.split(SEP).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// The things a menu is built for

/// One jump-list action of a desktop file (`[Desktop Action <key>]`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JumpAction {
    pub key: String,
    pub name: String,
    pub icon: String,
}

/// A file an application used lately (the menu's "Recent Files").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecentFile {
    pub url: String,
    pub name: String,
    pub icon: String,
    pub mime: String,
}

/// An application an app menu is built for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppItem {
    /// The desktop id (`org.kde.dolphin.desktop`).
    pub id: String,
    pub path: String,
    /// The jump-list actions with a name (empty when the entry is itself an action).
    pub jump_actions: Vec<JumpAction>,
    /// The entry is a jump-list action (a favourite `applications:x.desktop?action=y`): no jump list, no add-launcher items.
    pub is_action: bool,
    /// Up to 5 files the application used in the current activity, newest first.
    pub recent: Vec<RecentFile>,
}

impl AppItem {
    /// The favourites id Kickoff uses (`applications:<id>`).
    pub fn fav_id(&self) -> String {
        format!("applications:{}", self.id)
    }
    /// The agent name of its recent files in the activity statistics: the storage id without `.desktop`.
    pub fn agent(&self) -> String {
        self.id.strip_suffix(".desktop").unwrap_or(&self.id).to_string()
    }
}

/// An application that can open a file (the "Open with:" entries).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Handler {
    pub id: String,
    pub name: String,
    pub icon: String,
}

/// A file or folder a menu is built for (a favourite, or a recent file).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileItem {
    pub url: String,
    pub is_dir: bool,
    pub handlers: Vec<Handler>,
}

/// One action of a runner (`org.kde.krunner1.Actions()`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunnerAction {
    pub id: String,
    pub text: String,
    pub icon: String,
}

/// A search result's menu input: which runner, and what it offers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunnerHit {
    pub service: String,
    pub path: String,
    pub match_id: String,
    /// `krunner_services` or `krunner_systemsettings` (the only runners whose hits may be applications).
    pub is_services: bool,
    pub actions: Vec<RunnerAction>,
    /// The application behind an `applications:<id>` hit that is not a jump-list action (the services runners).
    pub app: Option<AppItem>,
}

/// A `plasma/kickeractions/*.desktop` action ("Add to Steam").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KickerAction {
    pub key: String,
    pub name: String,
    pub icon: String,
    pub exec: String,
    pub only_for: Vec<String>,
    pub exclude: Vec<String>,
}

/// The task manager of the main panel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskManager {
    pub applet: u32,
    /// The `launchers` it has pinned, as stored (`applications:x.desktop`, `preferred://browser` ...).
    pub pinned: Vec<String>,
}

/// The panel the menu's Kickoff sits in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Panel {
    pub containment: u32,
    pub mutable: bool,
    pub task_manager: Option<TaskManager>,
}

/// Everything the menus depend on besides the item.
#[derive(Clone, Default)]
pub struct Ctx {
    pub current_activity: String,
    /// (id, name) of every activity.
    pub activities: Vec<(String, String)>,
    /// The favourite links: (normalised id, activity: an id, or `:global`).
    pub links: Vec<(String, String)>,
    /// The favourites as shown, in order (normalised ids): what an add / remove changes the order of.
    pub pins: Vec<String>,
    /// SystemImmutable (kiosk): no add-launcher items, no Edit, no Uninstall.
    pub immutable: bool,
    /// A desktop on this screen and activity exists and is Mutable ("Add to Desktop").
    pub desktop_mutable: bool,
    /// The main panel (None: no Kickoff panel found).
    pub panel: Option<Panel>,
    /// The Kickoff whose `ordering` is kept in step (the main panel's).
    pub kickoff: Option<MainKickoff>,
    /// The icon of the application that handles `x-scheme-handler/appstream` (None: there is none: no Uninstall item).
    pub appstream_icon: Option<String>,
    pub kickeractions: Vec<KickerAction>,
    /// `kmenuedit` is installed (Edit Application…); true unless probing found it missing.
    pub kmenuedit: bool,
    /// The launch context of the window the menu belongs to (startup notification / activation token); tests leave it None.
    pub launch_context: Option<gio::AppLaunchContext>,
}

impl Ctx {
    /// Is `id` a favourite now (linked to the current activity or to all)?
    pub fn is_favourite(&self, id: &str) -> bool {
        self.links.iter().any(|(r, a)| r == id && (a == ":global" || a == ":any" || *a == self.current_activity))
    }
    /// The activities `id` is linked to.
    pub fn linked_activities(&self, id: &str) -> Vec<&str> {
        self.links.iter().filter(|(r, _)| r == id).map(|(_, a)| a.as_str()).collect()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The menus (pure)

const ADD_VERBS: [&str; 3] = ["add-desktop", "pin-taskmanager", "add-panel"];

/// Kickoff's favourites items (tools.js `createFavoriteActions`): one Add / Remove with a single activity, else the
/// "Show in Favorites" submenu. `id` is the normalised favourite id.
fn favourite_items(ctx: &Ctx, id: &str) -> Vec<MenuItem> {
    if ctx.activities.len() <= 1 {
        return vec![if ctx.is_favourite(id) {
            MenuItem::action(make_id("fav-remove", &[id]), "Remove from Favorites", "bookmark-remove")
        } else {
            MenuItem::action(make_id("fav-add", &[id]), "Add to Favorites", "bookmark-new")
        }];
    }
    let linked = ctx.linked_activities(id);
    let all = linked.contains(&":global");
    // an item for one activity: unlink it if linked, replace "all" by it if all, else add it
    let activity_item = |activity: &str, name: &str| {
        let here = linked.contains(&activity);
        let verb = if all {
            "fav-set"
        } else if here {
            "fav-remove-from"
        } else {
            "fav-add-to"
        };
        MenuItem::check(make_id(verb, &[id, activity]), name, here && !all)
    };
    let mut sub = vec![MenuItem::check(make_id(if all { "fav-remove-from" } else { "fav-set" }, &[id, ""]), "On All Activities", all)];
    sub.push(activity_item(&ctx.current_activity, "On the Current Activity"));
    sub.push(MenuItem::separator());
    for (activity, name) in &ctx.activities {
        sub.push(activity_item(activity, name));
    }
    vec![MenuItem::submenu("Show in Favorites", "favorite", sub)]
}

/// The QML rule (AbstractKickoffItemDelegate.qml `openActionMenu`): the favourites items go before the first add-launcher
/// item, else after a separator at the end.
fn with_favourites(mut items: Vec<MenuItem>, fav: Vec<MenuItem>) -> Vec<MenuItem> {
    if fav.is_empty() {
        return items;
    }
    if items.is_empty() {
        return fav;
    }
    match items.iter().position(|i| ADD_VERBS.contains(&i.verb())) {
        Some(at) => {
            items.splice(at..at, fav);
        }
        None => {
            items.push(MenuItem::separator());
            items.extend(fav);
        }
    }
    items
}

fn jump_items(app: &AppItem) -> Vec<MenuItem> {
    if app.is_action {
        return Vec::new();
    }
    app.jump_actions.iter().filter(|a| !a.name.is_empty()).map(|a| MenuItem::action(make_id("jump", &[&app.id, &a.key]), &a.name, &a.icon)).collect()
}

/// "Add to Desktop" / "Pin to Task Manager" / "Add to Panel (Widget)" (actionlist.cpp `createAddLauncherActionList`).
/// A pinned entry gets no Pin item and no Panel fallback either: the Panel item only appears when there is no (usable) task
/// manager.
fn add_launcher_items(ctx: &Ctx, app: &AppItem) -> Vec<MenuItem> {
    if ctx.immutable || app.is_action {
        return Vec::new();
    }
    let mut items = Vec::new();
    if ctx.desktop_mutable {
        items.push(MenuItem::action(make_id("add-desktop", &[&app.id]), "Add to Desktop", "list-add"));
    }
    match ctx.panel.as_ref() {
        Some(Panel { task_manager: Some(tm), .. }) => {
            if !tm.pinned.contains(&app.fav_id()) {
                items.push(MenuItem::action(make_id("pin-taskmanager", &[&app.id]), "Pin to Task Manager", "pin"));
            }
        }
        Some(Panel { mutable: true, task_manager: None, .. }) => {
            items.push(MenuItem::action(make_id("add-panel", &[&app.id]), "Add to Panel (Widget)", "list-add"));
        }
        _ => {}
    }
    items
}

/// "Recent Files" title, the files, "Forget Recent Files" (actionlist.cpp `recentDocumentActions`); empty without files.
fn recent_items(app: &AppItem) -> Vec<MenuItem> {
    if app.recent.is_empty() {
        return Vec::new();
    }
    let mut items = vec![MenuItem::title("Recent Files")];
    for f in app.recent.iter().take(5) {
        items.push(MenuItem::action(make_id("recent-open", &[&app.id, &f.url, &f.mime]), &f.name, &f.icon));
    }
    items.push(MenuItem::action(make_id("recent-forget-all-of-app", &[&app.id]), "Forget Recent Files", "edit-clear-history"));
    items
}

/// The `kickeractions` of the system that apply to this application (`X-KDE-OnlyForAppIds` / `X-KDE-ExcludeAppIds`).
fn extra_items(ctx: &Ctx, app: &AppItem) -> Vec<MenuItem> {
    let stem = app.agent();
    ctx.kickeractions
        .iter()
        .filter(|a| (a.only_for.is_empty() || a.only_for.contains(&stem)) && !a.exclude.contains(&stem))
        .map(|a| MenuItem::action(make_id("kicker-action", &[&app.id, &a.key]), &a.name, &a.icon))
        .collect()
}

/// "Edit Application…" and "Uninstall or Manage Add-Ons…" (actionlist.cpp `editApplicationAction`, `appstreamActions`).
fn manage_items(ctx: &Ctx, app: &AppItem) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if ctx.kmenuedit {
        items.push(MenuItem::action(make_id("edit", &[&app.id]), "Edit Application…", "kmenuedit"));
    }
    if let Some(icon) = &ctx.appstream_icon {
        items.push(MenuItem::action(make_id("uninstall", &[&app.id]), "Uninstall or Manage Add-Ons…", icon));
    }
    items
}

/// An application in a grid, list or the favourites (research 1.1; `AppEntry::actions()` plus the favourites items).
pub fn app_menu(ctx: &Ctx, app: &AppItem) -> Vec<MenuItem> {
    let mut items = jump_items(app);
    if !items.is_empty() {
        items.push(MenuItem::separator());
    }
    items.extend(add_launcher_items(ctx, app));
    let recent = recent_items(app);
    if !recent.is_empty() {
        items.extend(recent);
        items.push(MenuItem::separator());
    }
    let extras = extra_items(ctx, app);
    if !extras.is_empty() {
        items.extend(extras);
        items.push(MenuItem::separator());
    }
    if !ctx.immutable {
        items.push(MenuItem::separator());
        items.extend(manage_items(ctx, app));
    }
    collapse_separators(with_favourites(items, favourite_items(ctx, &app.fav_id())))
}

/// An application row of Places > History / Frequently Used (research 1.3).
pub fn recent_app_menu(ctx: &Ctx, app: &AppItem) -> Vec<MenuItem> {
    let mut items = jump_items(app);
    items.extend(recent_items(app));
    if !items.is_empty() {
        items.push(MenuItem::separator());
    }
    items.push(MenuItem::action(make_id("forget-app", &[&app.id]), "Forget Application", "edit-clear-history"));
    items.push(MenuItem::action(make_id("forget-all", &[]), "Forget All", "edit-clear-history"));
    collapse_separators(with_favourites(items, favourite_items(ctx, &app.fav_id())))
}

/// "Open with:" (title, one item per handler, separator) and "Properties" (actionlist.cpp `createActionListForFileItem`).
fn file_items(file: &FileItem) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if !file.handlers.is_empty() {
        items.push(MenuItem::title("Open with:"));
        for h in &file.handlers {
            items.push(MenuItem::action(make_id("open-with", &[&h.id, &file.url]), &h.name, &h.icon));
        }
        items.push(MenuItem::separator());
    }
    items.push(MenuItem::action(make_id("properties", &[&file.url]), "Properties", "document-properties"));
    items
}

/// A favourite file, folder or URL (research 1.2). `fav_id` is its normalised favourite id.
pub fn favourite_file_menu(ctx: &Ctx, file: &FileItem, fav_id: &str) -> Vec<MenuItem> {
    collapse_separators(with_favourites(file_items(file), favourite_items(ctx, fav_id)))
}

/// A file row of Places > History / Frequently Used (research 1.4); `is_place` marks a Places entry ("Forget Folder").
pub fn recent_file_menu(ctx: &Ctx, file: &FileItem, is_place: bool) -> Vec<MenuItem> {
    let mut items = file_items(file);
    items.push(MenuItem::separator());
    items.push(MenuItem::action(make_id("open-containing", &[&file.url]), "Open Containing Folder", "folder-open"));
    let forget = if file.is_dir || is_place { "Forget Folder" } else { "Forget File" };
    items.push(MenuItem::action(make_id("forget-file", &[&file.url]), forget, "edit-clear-history"));
    items.push(MenuItem::action(make_id("forget-all", &[]), "Forget All", "edit-clear-history"));
    collapse_separators(with_favourites(items, favourite_items(ctx, &data::normalize_resource(&file.url))))
}

/// A search result (research 1.7). Services-runner hits that are applications get the application items after the runner's
/// own actions; every other runner's hit has only its own actions (and no favourites item).
pub fn runner_menu(ctx: &Ctx, hit: &RunnerHit) -> Vec<MenuItem> {
    let mut items: Vec<MenuItem> = hit
        .actions
        .iter()
        .map(|a| MenuItem::action(make_id("runner-action", &[&hit.service, &hit.path, &hit.match_id, &a.id]), &a.text, &a.icon))
        .collect();
    let (true, Some(app)) = (hit.is_services, hit.app.as_ref()) else { return collapse_separators(items) };
    if !items.is_empty() {
        items.push(MenuItem::separator());
    }
    let jump = jump_items(app);
    if !jump.is_empty() {
        items.extend(jump);
        items.push(MenuItem::separator());
    }
    let add = add_launcher_items(ctx, app);
    let recent = recent_items(app);
    let needs_separator = !add.is_empty() || !recent.is_empty();
    items.extend(add);
    items.extend(recent);
    if needs_separator {
        items.push(MenuItem::separator());
    }
    let extras = extra_items(ctx, app);
    if !extras.is_empty() {
        items.extend(extras);
        items.push(MenuItem::separator());
    }
    if !ctx.immutable {
        // no separator before these two (unlike the grid menu)
        items.extend(manage_items(ctx, app));
    }
    // only a krunner_services hit has a favourite id (`applications:<id>`)
    collapse_separators(with_favourites(items, favourite_items(ctx, &app.fav_id())))
}

// ---------------------------------------------------------------------------------------------------------------
// From a click on the launcher to a menu

/// What a right-click, long-press or Menu key landed on, decided from the launcher's data alone (no system lookups).
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    /// An application (a pin, a tile of the grid, an application hit): `app_menu`. `fav_id` is its normalised favourite
    /// id, `applications:<id>` with `?action=<name>` for a pinned jump-list action.
    App { fav_id: String },
    /// A pinned file, folder or URL: `favourite_file_menu`.
    FavouriteFile { url: String, fav_id: String },
    /// A card of the recent files: `recent_file_menu`.
    RecentFile { url: String },
    /// A runner's match: `runner_menu` after the runner's `Actions()` (asked over D-Bus, not here).
    Runner { service: String, path: String, match_id: String },
    /// Nothing to show (a button, a `preferred://` pin, a jump-list action hit, an empty slot).
    None,
}

/// Which menu `target` gets. A pin takes its favourite id from `Data::pin_ids`, never from a guess.
pub fn pick_for(ui: &Ui, target: Target) -> Pick {
    let app = |id: Option<glib::GString>| id.map_or(Pick::None, |id| Pick::App { fav_id: format!("applications:{id}") });
    match target {
        Target::Pin(i) => {
            let (Some(entry), Some(fav_id)) = (ui.data.pins.get(i), ui.data.pin_ids.get(i)) else { return Pick::None };
            match (&entry.launch, data::parse_pin(fav_id)) {
                (Launch::Uri(url), _) => Pick::FavouriteFile { url: url.clone(), fav_id: fav_id.clone() },
                (_, data::Pin::App { .. }) => Pick::App { fav_id: fav_id.clone() },
                _ => Pick::None,
            }
        }
        Target::App(i) => match ui.app_at(i).map(|e| &e.launch) {
            Some(Launch::App(a)) => app(a.id()),
            _ => Pick::None,
        },
        Target::Card(i) => ui.file_at(i).map_or(Pick::None, |c| Pick::RecentFile { url: c.uri.clone() }),
        Target::Hit(i) => match ui.search.hits.get(i).map(|h| &h.source) {
            Some(HitSource::App(a)) => app(a.id()),
            Some(HitSource::Runner { service, path, id, .. }) => Pick::Runner { service: service.clone(), path: path.clone(), match_id: id.clone() },
            _ => Pick::None,
        },
        // (the emblems' sort menu is opened by lib.rs `open_menu` before it asks here)
        Target::Tab(_) | Target::Close | Target::Power(_) | Target::SearchMode(_) | Target::Size(_) | Target::SortNext | Target::SortMenu => Pick::None,
    }
}

/// A `Pick` with what the builders need, read from the system.
#[derive(Clone, Debug)]
pub enum Resolved {
    App(AppItem),
    FavouriteFile(FileItem, String),
    RecentFile(FileItem),
    Runner(RunnerHit),
}

/// Reads the system for a pick that has no runner (None for a runner, for `Pick::None`, or an application that is gone).
pub fn resolve(pick: &Pick, ctx: &Ctx) -> Option<Resolved> {
    match pick {
        Pick::App { fav_id } => app_item_for_favourite(fav_id, &ctx.current_activity).map(Resolved::App),
        Pick::FavouriteFile { url, fav_id } => Some(Resolved::FavouriteFile(file_item_for(url), fav_id.clone())),
        Pick::RecentFile { url } => Some(Resolved::RecentFile(file_item_for(url))),
        Pick::Runner { .. } | Pick::None => None,
    }
}

/// The builder each kind of target uses (pure).
pub fn build(ctx: &Ctx, resolved: &Resolved) -> Vec<MenuItem> {
    match resolved {
        Resolved::App(app) => app_menu(ctx, app),
        Resolved::FavouriteFile(file, fav_id) => favourite_file_menu(ctx, file, fav_id),
        Resolved::RecentFile(file) => recent_file_menu(ctx, file, false),
        Resolved::Runner(hit) => runner_menu(ctx, hit),
    }
}

/// The actions of a runner match from the reply of `org.kde.krunner1.Actions()` (`a(sss)`: id, text, icon); none when the
/// runner did not answer.
pub fn runner_actions_of(reply: Option<&glib::Variant>) -> Vec<RunnerAction> {
    reply
        .and_then(|v| v.get::<(Vec<(String, String, String)>,)>())
        .map(|(list,)| list.into_iter().map(|(id, text, icon)| RunnerAction { id, text, icon }).collect())
        .unwrap_or_default()
}

/// Where `Popup` wants the menu, from a point `local` in the launcher's surface.
///
/// `Popup` takes LOGICAL coordinates on the output named in the call (origin: the output's top-left). The launcher is a
/// layer-shell surface of size `surface`, and GTK reports pointer positions relative to that surface, so
/// output point = surface origin + local point. The origin depends on how the launcher is anchored:
/// * full-screen (all four edges anchored, exclusive zone -1): the surface IS the output, the origin is (0, 0);
/// * centred (no anchor): the compositor centres the surface on the output, so the origin is half of what the surface
///   leaves over, rounded (the same rounding as `layout::sheet_offset`). ASSUMPTION, not yet seen live: KWin centres in
///   the whole output, not only in the area the panels leave free; an `output` of None (monitor unknown) uses (0, 0).
pub fn output_point(local: (f64, f64), full_screen: bool, surface: (f64, f64), output: Option<(f64, f64)>) -> (i32, i32) {
    let origin = match (full_screen, output) {
        (false, Some((w, h))) => ((((w - surface.0) / 2.0).round()).max(0.0), (((h - surface.1) / 2.0).round()).max(0.0)),
        _ => (0.0, 0.0),
    };
    ((origin.0 + local.0).round() as i32, (origin.1 + local.1).round() as i32)
}

/// The request ids, and the "a menu is open" guard.
///
/// `open` is what the launcher's passive hide paths (a click on the backdrop, Esc, the window's close request) ask: while
/// a menu is open they do nothing, because the menu's own layer surface holds the keyboard and the pointer. It is cleared by
/// the matching `Closed`, or by the safety timeout when a `Closed` never comes. The CURRENT REQUEST is kept apart from the
/// flag: a user who takes longer than the timeout to choose still gets their `Activated` honoured.
#[derive(Debug, Default)]
pub struct MenuGuard {
    counter: u64,
    /// The newest request still waiting for its `Closed` (None: nothing is waiting).
    current: Option<String>,
    open: bool,
    /// Moves on with every `begin`; a safety timeout armed for an older request does nothing.
    generation: u64,
}

impl MenuGuard {
    /// A new request replaces the one before (the service reports `Closed` for the old one, which no longer matches).
    /// Returns (request id, generation for the safety timeout).
    pub fn begin(&mut self) -> (String, u64) {
        self.counter += 1;
        self.generation += 1;
        let id = format!("launcher-{}", self.counter);
        self.current = Some(id.clone());
        self.open = true;
        (id, self.generation)
    }
    /// Is `id` the request being waited for (so an `Activated` for it is a real choice)?
    pub fn is_current(&self, id: &str) -> bool {
        self.current.as_deref() == Some(id)
    }
    /// The request id while the guard is up (for the `Close` sent when the launcher hides).
    pub fn open_request(&self) -> Option<&str> {
        self.current.as_deref().filter(|_| self.open)
    }
    /// Passive hide paths must not hide the launcher.
    pub fn blocks_hide(&self) -> bool {
        self.open
    }
    /// `Closed(id)`: true when it ends the current request (the guard goes down); an older request's is ignored.
    pub fn closed(&mut self, id: &str) -> bool {
        if !self.is_current(id) {
            return false;
        }
        self.current = None;
        self.open = false;
        true
    }
    /// The Popup call failed: the same as a `Closed` for `id`.
    pub fn failed(&mut self, id: &str) -> bool {
        self.closed(id)
    }
    /// The safety timeout of `generation` fired: puts the guard down if no newer request began. The request stays current.
    pub fn expire(&mut self, generation: u64) -> bool {
        if generation != self.generation || !self.open {
            return false;
        }
        self.open = false;
        true
    }
}

/// How long the guard stays up without a `Closed`.
pub const GUARD_TIMEOUT_MS: u64 = 5000;

// ---------------------------------------------------------------------------------------------------------------
// Effects (planned purely, run by `run_effect`)

/// Whether the launcher's menu closes after the item (Kickoff: favourites, add-launcher and the Forget items keep it open).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    Close,
    KeepOpen,
}

/// One thing an item does to the system.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// A call on the session bus (fire and forget).
    DBus { name: String, path: String, interface: String, method: String, args: Option<glib::Variant> },
    /// Start an installed application, optionally with files / URLs.
    LaunchApp { id: String, uris: Vec<String> },
    /// Run the jump-list action `action` of desktop file `id`.
    LaunchJump { id: String, action: String },
    /// Run an Exec line (a kickeraction) with these URIs for its `%u`.
    RunCommand { commandline: String, name: String, uris: Vec<String> },
    /// Open a file with `id`; an app that does not handle `mime` is replaced by the preferred app for it.
    OpenWith { id: String, uri: String, mime: String },
    /// Open with the default handler.
    OpenUri(String),
    /// Start a program.
    Spawn(Vec<String>),
    /// Set the `ordering` of these groups of kactivitymanagerd-statsrc to `ids` (read-modify-write of the text; the lines
    /// Kickoff itself writes are the same, so this is idempotent).
    SetOrdering { groups: Vec<String>, ids: Vec<String> },
    /// A Plasma script for plasmashell's `evaluateScript`.
    EvalScript(String),
    /// Copy a desktop file into the desktop folder.
    CopyToDesktop { from: String },
    /// Open `appstream://<component of this desktop id>`.
    OpenAppstream { desktop_id: String },
    /// KRecentDocument: forget the files `application` opened (None: all); `url` one file.
    ForgetRecentDocuments { application: Option<String>, url: Option<String>, all: bool },
    /// Forget the statistics of one resource in the current activity (`DeleteStatsForResource`), several resources.
    ForgetResources { activity: String, agent: String, resources: Vec<String> },
    /// Forget the statistics of every file an application used in an activity (looked up when run).
    ForgetFilesOfApp { activity: String, agent: String },
    /// Forget everything Kickoff's History lists (applications and files of the activity, looked up when run).
    ForgetAllHistory { activity: String },
}

fn dbus(name: &str, path: &str, interface: &str, method: &str, args: Option<glib::Variant>) -> Effect {
    Effect::DBus { name: name.to_string(), path: path.to_string(), interface: interface.to_string(), method: method.to_string(), args }
}

const LINKING: (&str, &str, &str) = ("org.kde.ActivityManager", "/ActivityManager/Resources/Linking", "org.kde.ActivityManager.ResourcesLinking");
const SCORING: (&str, &str, &str) = ("org.kde.ActivityManager", "/ActivityManager/Resources/Scoring", "org.kde.ActivityManager.ResourcesScoring");
const FILEMANAGER: (&str, &str, &str) = ("org.freedesktop.FileManager1", "/org/freedesktop/FileManager1", "org.freedesktop.FileManager1");

/// The agent Kickoff links a favourite under (kastatsfavoritesmodel.cpp `agentForUrl`): documents for a file or another
/// URL, applications for `applications:` / `preferred:` ids and `.desktop` files.
pub fn agent_for(id: &str) -> &'static str {
    match data::parse_pin(&data::normalize_resource(id)) {
        data::Pin::File(_) => PIN_AGENT_DOCUMENTS,
        _ => PIN_AGENT,
    }
}

fn link(id: &str, activity: &str) -> Effect {
    dbus(LINKING.0, LINKING.1, LINKING.2, "LinkResourceToActivity", Some((agent_for(id), id, activity).to_variant()))
}

fn unlink(id: &str, activity: &str) -> Effect {
    dbus(LINKING.0, LINKING.1, LINKING.2, "UnlinkResourceFromActivity", Some((agent_for(id), id, activity).to_variant()))
}

/// The groups of kactivitymanagerd-statsrc the main panel's Kickoff keeps its order in (the activity's and the global one).
fn ordering_groups(ctx: &Ctx) -> Vec<String> {
    let Some(k) = &ctx.kickoff else { return Vec::new() };
    let client = data::kickoff_client_id(k.applet);
    vec![format!("Favorites-{client}-{}", ctx.current_activity), format!("Favorites-{client}-global")]
}

/// The effect that saves `ids` (the pins in their new order, after a drag or Ctrl+arrow) as the main Kickoff's `ordering`,
/// in the same groups an add / remove writes. None without a Kickoff panel (no group to keep the order in: the launcher
/// does not move the pin then, as a refresh would put it back), or when the order is unchanged.
pub fn reorder_effect(ctx: &Ctx, ids: &[String]) -> Option<Effect> {
    let groups = ordering_groups(ctx);
    (!groups.is_empty() && ids != ctx.pins.as_slice()).then(|| Effect::SetOrdering { groups, ids: ids.to_vec() })
}

/// The effect that keeps the main Kickoff's `ordering` as Kickoff would have it after the change: `id` appended (add) or
/// dropped (remove). None without a Kickoff panel, or when nothing changes.
fn ordering_effect(ctx: &Ctx, id: &str, present: bool) -> Option<Effect> {
    let groups = ordering_groups(ctx);
    if groups.is_empty() {
        return None;
    }
    let mut ids: Vec<String> = ctx.pins.iter().filter(|p| *p != id).cloned().collect();
    if present {
        ids = ctx.pins.clone();
        if !ids.iter().any(|p| p == id) {
            ids.push(id.to_string());
        }
    }
    (ids != ctx.pins).then_some(Effect::SetOrdering { groups, ids })
}

fn js(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'").replace('\n', "\\n"))
}

/// The Plasma script behind "Pin to Task Manager": append `applications:<id>` to the task manager's `launchers`.
/// UNCONFIRMED against a running Plasma 6.8 (never run here): the scripting API's `widgetById`, `readConfig`,
/// `writeConfig` and `reloadConfig` are used as the Plasma scripting documentation describes them.
pub fn pin_script(panel: u32, task_manager: u32, desktop_id: &str) -> String {
    format!(
        "var w = panelById({panel}).widgetById({task_manager}); w.currentConfigGroup = ['General']; \
         var l = w.readConfig('launchers', []); l.push({}); w.writeConfig('launchers', l); w.reloadConfig();",
        js(&format!("applications:{desktop_id}"))
    )
}

/// The Plasma script behind "Add to Panel (Widget)": an icon widget (`org.kde.plasma.icon`) with the desktop file as its
/// `url` (what Kickoff does for panels). UNCONFIRMED like `pin_script`.
pub fn panel_widget_script(panel: u32, desktop_path: &str) -> String {
    format!(
        "var w = panelById({panel}).addWidget('org.kde.plasma.icon'); w.currentConfigGroup = ['General']; \
         w.writeConfig('url', {}); w.reloadConfig();",
        js(&format!("file://{desktop_path}"))
    )
}

/// What choosing `id` does: the effects, and whether the menu closes. Unknown ids do nothing. Pure: reads `ctx` only.
pub fn plan(id: &str, ctx: &Ctx) -> (Vec<Effect>, Outcome) {
    let parts = split_id(id);
    let arg = |i: usize| parts.get(i).copied().unwrap_or("");
    let mut effects: Vec<Effect> = Vec::new();
    let mut outcome = Outcome::Close;
    match parts[0] {
        "jump" => effects.push(Effect::LaunchJump { id: arg(1).to_string(), action: arg(2).to_string() }),
        "fav-add" => {
            // Kickoff adds it to its model first (which saves the order), then links it to all activities
            effects.extend(ordering_effect(ctx, arg(1), true));
            effects.push(link(arg(1), ":global"));
            outcome = Outcome::KeepOpen;
        }
        "fav-remove" => {
            effects.push(unlink(arg(1), ":any"));
            effects.extend(ordering_effect(ctx, arg(1), false));
            outcome = Outcome::KeepOpen;
        }
        "fav-add-to" => {
            let activity = arg(2);
            if activity == ctx.current_activity || activity == ":global" {
                effects.extend(ordering_effect(ctx, arg(1), true));
            }
            effects.push(link(arg(1), activity));
            outcome = Outcome::KeepOpen;
        }
        "fav-remove-from" => {
            let activity = arg(2);
            effects.push(unlink(arg(1), activity));
            // it stays in the list while it is still linked to the current activity or to all
            let still = ctx.links.iter().any(|(r, a)| r == arg(1) && a != activity && (a == ":global" || *a == ctx.current_activity));
            if !still {
                effects.extend(ordering_effect(ctx, arg(1), false));
            }
            outcome = Outcome::KeepOpen;
        }
        "fav-set" => {
            // unlink from every activity, link to this one ("" = all activities, as Kickoff sends it)
            let activity = arg(2);
            effects.push(unlink(arg(1), ":any"));
            effects.push(link(arg(1), activity));
            if activity.is_empty() || activity == ":global" || activity == ctx.current_activity {
                effects.extend(ordering_effect(ctx, arg(1), true));
            } else {
                effects.extend(ordering_effect(ctx, arg(1), false));
            }
            outcome = Outcome::KeepOpen;
        }
        "add-desktop" => {
            effects.extend(desktop_file_of(arg(1)).map(|from| Effect::CopyToDesktop { from }));
            outcome = Outcome::KeepOpen;
        }
        "pin-taskmanager" => {
            if let Some(Panel { containment, task_manager: Some(tm), .. }) = &ctx.panel {
                effects.push(Effect::EvalScript(pin_script(*containment, tm.applet, arg(1))));
            }
            outcome = Outcome::KeepOpen;
        }
        "add-panel" => {
            if let (Some(panel), Some(path)) = (&ctx.panel, desktop_file_of(arg(1))) {
                effects.push(Effect::EvalScript(panel_widget_script(panel.containment, &path)));
            }
            outcome = Outcome::KeepOpen;
        }
        "recent-open" => effects.push(Effect::OpenWith { id: arg(1).to_string(), uri: arg(2).to_string(), mime: arg(3).to_string() }),
        "recent-forget-all-of-app" => {
            let stem = arg(1).strip_suffix(".desktop").unwrap_or(arg(1)).to_string();
            effects.push(Effect::ForgetRecentDocuments { application: Some(stem.clone()), url: None, all: false });
            effects.push(Effect::ForgetFilesOfApp { activity: ctx.current_activity.clone(), agent: stem });
            outcome = Outcome::KeepOpen;
        }
        "forget-app" => {
            effects.push(Effect::ForgetResources {
                activity: ctx.current_activity.clone(),
                agent: ":any".to_string(),
                resources: vec![format!("applications:{}", arg(1))],
            });
            outcome = Outcome::KeepOpen;
        }
        "forget-file" => {
            effects.push(Effect::ForgetRecentDocuments { application: None, url: Some(arg(1).to_string()), all: false });
            effects.push(Effect::ForgetResources { activity: ctx.current_activity.clone(), agent: ":any".to_string(), resources: vec![arg(1).to_string()] });
            outcome = Outcome::KeepOpen;
        }
        "forget-all" => {
            effects.push(Effect::ForgetRecentDocuments { application: None, url: None, all: true });
            effects.push(Effect::ForgetAllHistory { activity: ctx.current_activity.clone() });
            outcome = Outcome::KeepOpen;
        }
        "edit" => effects.push(Effect::Spawn(vec!["kmenuedit".to_string(), arg(1).to_string()])),
        "uninstall" => effects.push(Effect::OpenAppstream { desktop_id: arg(1).to_string() }),
        "kicker-action" => {
            if let Some(a) = ctx.kickeractions.iter().find(|a| a.key == arg(2)) {
                effects.push(Effect::RunCommand { commandline: a.exec.clone(), name: a.name.clone(), uris: desktop_file_of(arg(1)).into_iter().map(|p| format!("file://{p}")).collect() });
            }
        }
        "open-with" => effects.push(Effect::LaunchApp { id: arg(1).to_string(), uris: vec![arg(2).to_string()] }),
        "properties" => effects.push(dbus(
            FILEMANAGER.0,
            FILEMANAGER.1,
            FILEMANAGER.2,
            "ShowItemProperties",
            Some((vec![arg(1).to_string()], String::new()).to_variant()),
        )),
        "open-containing" => effects.push(dbus(
            FILEMANAGER.0,
            FILEMANAGER.1,
            FILEMANAGER.2,
            "ShowItems",
            Some((vec![arg(1).to_string()], String::new()).to_variant()),
        )),
        "runner-action" => effects.push(dbus(arg(1), arg(2), crate::search::KRUNNER_IFACE, "Run", Some((arg(3), arg(4)).to_variant()))),
        _ => {}
    }
    // Properties keeps the popup open (the dialog belongs to it)
    if parts[0] == "properties" {
        outcome = Outcome::KeepOpen;
    }
    (effects, outcome)
}

/// Does what `id` stands for. The only function of the menu that acts on the system.
pub fn activate(id: &str, ctx: &Ctx) -> Outcome {
    let (effects, outcome) = plan(id, ctx);
    for effect in effects {
        run_effect(&effect, ctx);
    }
    outcome
}

// ---------------------------------------------------------------------------------------------------------------
// Running the effects

fn bus_call(name: &str, path: &str, interface: &str, method: &str, args: Option<&glib::Variant>) {
    let connection = match gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("normandy-launcher: no session bus for {method}: {e}");
            return;
        }
    };
    let what = format!("{interface}.{method}");
    connection.call(Some(name), path, interface, method, args, None, gio::DBusCallFlags::NONE, -1, gio::Cancellable::NONE, move |reply| {
        if let Err(e) = reply {
            eprintln!("normandy-launcher: {what} failed: {e}");
        }
    });
}

/// Starts the app `id` (a desktop id) with `uris` through GIO (None when GIO does not know it).
fn launch_app(id: &str, uris: &[String], ctx: &Ctx) {
    let Some(app) = gio::AppInfo::all().into_iter().find(|a| a.id().is_some_and(|i| i.as_str() == id)) else {
        eprintln!("normandy-launcher: no application {id}");
        return;
    };
    let files: Vec<gio::File> = uris.iter().map(|u| gio::File::for_uri(u)).collect();
    let context = ctx.launch_context.as_ref();
    let result = if files.is_empty() { app.launch(&[], context) } else { app.launch(&files, context) };
    if let Err(e) = result {
        eprintln!("normandy-launcher: could not start {id}: {e}");
    }
}

pub fn run_effect(effect: &Effect, ctx: &Ctx) {
    match effect {
        Effect::DBus { name, path, interface, method, args } => bus_call(name, path, interface, method, args.as_ref()),
        Effect::LaunchApp { id, uris } => launch_app(id, uris, ctx),
        Effect::LaunchJump { id, action } => {
            let item = app_item_for_id(id, &ctx.current_activity);
            if let Some(commandline) = jump_exec(&item.path, action) {
                run_commandline(&commandline, action, &[], ctx);
            }
        }
        Effect::RunCommand { commandline, name, uris } => run_commandline(commandline, name, uris, ctx),
        Effect::OpenWith { id, uri, mime } => {
            // an app that cannot open the file's type is replaced by the preferred one for the type
            let handles = mime.is_empty() || gio::AppInfo::all_for_type(mime).iter().any(|a| a.id().is_some_and(|i| i.as_str() == id));
            let chosen = if handles { Some(id.clone()) } else { gio::AppInfo::default_for_type(mime, false).and_then(|a| a.id().map(|s| s.to_string())) };
            match chosen {
                Some(app) => launch_app(&app, std::slice::from_ref(uri), ctx),
                None => eprintln!("normandy-launcher: nothing opens {mime}"),
            }
        }
        Effect::OpenUri(uri) => {
            if let Err(e) = gio::AppInfo::launch_default_for_uri(uri, ctx.launch_context.as_ref()) {
                eprintln!("normandy-launcher: could not open {uri}: {e}");
            }
        }
        Effect::Spawn(argv) => {
            if let Some((program, args)) = argv.split_first() {
                if let Err(e) = std::process::Command::new(program).args(args).spawn() {
                    eprintln!("normandy-launcher: could not start {program}: {e}");
                }
            }
        }
        Effect::SetOrdering { groups, ids } => {
            let path = data::statsrc_path();
            let Ok(text) = std::fs::read_to_string(&path) else { return };
            let text = data::statsrc_with_ordering(&text, groups, ids);
            if let Err(e) = std::fs::write(&path, text) {
                eprintln!("normandy-launcher: could not write {}: {e}", path.display());
            }
        }
        Effect::EvalScript(script) => bus_call("org.kde.plasmashell", "/PlasmaShell", "org.kde.PlasmaShell", "evaluateScript", Some(&(script.as_str(),).to_variant())),
        Effect::CopyToDesktop { from } => {
            let Some(dir) = glib::user_special_dir(glib::UserDirectory::Desktop) else { return };
            let Some(name) = Path::new(from).file_name() else { return };
            let to = dir.join(name);
            if let Err(e) = std::fs::copy(from, &to) {
                eprintln!("normandy-launcher: could not copy {from} to the desktop: {e}");
                return;
            }
            // Executable, as Kickoff leaves it: KDE uses a .desktop file outside the application folders as a launcher (its
            // icon, its command) only when it is executable, else it shows a generic file icon. The copy kept the source's
            // mode, which can be 0600 or 0644.
            use std::os::unix::fs::PermissionsExt;
            if let Err(e) = std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o755)) {
                eprintln!("normandy-launcher: could not make {} executable: {e}", to.display());
            }
        }
        Effect::OpenAppstream { desktop_id } => {
            if let Some(component) = appstream_component(desktop_id) {
                run_effect(&Effect::OpenUri(format!("appstream://{component}")), ctx);
            }
        }
        Effect::ForgetRecentDocuments { application, url, all } => forget_recent_documents(application.as_deref(), url.as_deref(), *all),
        Effect::ForgetResources { activity, agent, resources } => {
            for resource in resources {
                bus_call(SCORING.0, SCORING.1, SCORING.2, "DeleteStatsForResource", Some(&(activity.as_str(), agent.as_str(), resource.as_str()).to_variant()));
            }
        }
        Effect::ForgetFilesOfApp { activity, agent } => {
            let resources = stats_resources(activity, Some(agent.as_str()), 100, false);
            run_effect(&Effect::ForgetResources { activity: activity.clone(), agent: agent.clone(), resources }, ctx);
        }
        Effect::ForgetAllHistory { activity } => {
            let resources = stats_resources(activity, None, 30, true);
            run_effect(&Effect::ForgetResources { activity: activity.clone(), agent: ":any".to_string(), resources }, ctx);
        }
    }
}

/// Runs an Exec line through GIO (the field codes are filled from `uris`).
fn run_commandline(commandline: &str, name: &str, uris: &[String], ctx: &Ctx) {
    match gio::AppInfo::create_from_commandline(commandline, Some(name), gio::AppInfoCreateFlags::SUPPORTS_URIS) {
        Ok(app) => {
            let files: Vec<gio::File> = uris.iter().map(|u| gio::File::for_uri(u)).collect();
            if let Err(e) = app.launch(&files, ctx.launch_context.as_ref()) {
                eprintln!("normandy-launcher: could not run {commandline:?}: {e}");
            }
        }
        Err(e) => eprintln!("normandy-launcher: bad command {commandline:?}: {e}"),
    }
}

/// The Exec line of `[Desktop Action <key>]` of a desktop file.
fn jump_exec(path: &str, key: &str) -> Option<String> {
    let file = glib::KeyFile::new();
    file.load_from_file(path, glib::KeyFileFlags::NONE).ok()?;
    file.string(&format!("Desktop Action {key}"), "Exec").ok().map(|s| s.to_string())
}

/// ~/.local/share/RecentDocuments: KRecentDocument's folder of one `.desktop` file per recent file (`URL=`,
/// `X-KDE-LastOpenedWith=<storage id>`). Removes the files of an application, one URL, or all. (Absent on this machine.)
fn forget_recent_documents(application: Option<&str>, url: Option<&str>, all: bool) {
    let dir = glib::user_data_dir().join("RecentDocuments");
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "desktop") {
            continue;
        }
        let file = glib::KeyFile::new();
        if file.load_from_file(&path, glib::KeyFileFlags::NONE).is_err() {
            continue;
        }
        let get = |k: &str| file.string("Desktop Entry", k).map(|s| s.to_string()).unwrap_or_default();
        let hit = all || application.is_some_and(|a| get("X-KDE-LastOpenedWith") == a) || url.is_some_and(|u| get("URL") == u);
        if hit {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// File resources of the activity statistics (read-only SQL): `agent` Some = what that application used, newest first.
/// `with_apps` adds the `applications:` resources (what Kickoff's History lists).
fn stats_resources(activity: &str, agent: Option<&str>, limit: usize, with_apps: bool) -> Vec<String> {
    use rusqlite::{Connection, OpenFlags};
    let Ok(conn) = Connection::open_with_flags(data::activity_database(), OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX) else { return Vec::new() };
    let apps = if with_apps { "OR targettedResource LIKE 'applications:%'" } else { "" };
    let sql = format!(
        "SELECT DISTINCT targettedResource FROM ResourceScoreCache WHERE usedActivity = ?1 AND (?2 IS NULL OR initiatingAgent = ?2) \
         AND (targettedResource LIKE '/%' OR targettedResource LIKE 'file:%' {apps}) ORDER BY lastUpdate DESC LIMIT {limit}"
    );
    let Ok(mut statement) = conn.prepare(&sql) else { return Vec::new() };
    let Ok(rows) = statement.query_map(rusqlite::params![activity, agent], |r| r.get::<_, String>(0)) else { return Vec::new() };
    rows.flatten().collect()
}

// ---------------------------------------------------------------------------------------------------------------
// AppStream (the component behind "Uninstall or Manage Add-Ons…")

/// The `<id>` of the AppStream component whose `<launchable type="desktop-id">` is `desktop_id`, from the text of one
/// metainfo file (Kickoff asks the AppStream pool the same: `componentsByLaunchable`).
pub fn component_id_in(xml: &str, desktop_id: &str) -> Option<String> {
    for component in xml.split("<component").skip(1) {
        let wanted = format!(">{desktop_id}</launchable>");
        let has = component.split("</component>").next().is_some_and(|c| c.contains("type=\"desktop-id\"") && c.contains(&wanted));
        if has {
            let id = component.split("<id>").nth(1)?.split("</id>").next()?;
            return Some(id.trim().to_string());
        }
    }
    None
}

/// Looks for the component in the metainfo folders (system and flatpak). None when there is none: then nothing opens, as in
/// Kickoff. (Compressed catalogue files under swcatalog are not read: UNCONFIRMED whether Pamac's catalogue needs them.)
fn appstream_component(desktop_id: &str) -> Option<String> {
    let mut dirs: Vec<std::path::PathBuf> = vec!["/usr/share/metainfo".into(), "/usr/share/appdata".into(), "/var/lib/flatpak/exports/share/metainfo".into()];
    dirs.push(glib::user_data_dir().join("flatpak/exports/share/metainfo"));
    dirs.push(glib::user_data_dir().join("metainfo"));
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            if let Some(found) = std::fs::read_to_string(entry.path()).ok().and_then(|xml| component_id_in(&xml, desktop_id)) {
                return Some(found);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------
// Probing the live system (read-only)

fn call_sync(name: &str, path: &str, interface: &str, method: &str, args: Option<glib::Variant>) -> Option<glib::Variant> {
    let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    connection.call_sync(Some(name), path, interface, method, args.as_ref(), None, gio::DBusCallFlags::NONE, 500, gio::Cancellable::NONE).ok()
}

/// The first icon name of a GIO icon, or its path.
pub fn icon_name_of(icon: Option<gio::Icon>) -> String {
    let Some(icon) = icon else { return String::new() };
    if let Some(themed) = icon.downcast_ref::<gio::ThemedIcon>() {
        return themed.names().first().map(|n| n.to_string()).unwrap_or_default();
    }
    if let Some(file) = icon.downcast_ref::<gio::FileIcon>() {
        return file.file().path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    }
    String::new()
}

fn desktop_file_of(id: &str) -> Option<String> {
    data::desktop_file_of(id).map(|p| p.to_string_lossy().into_owned())
}

/// The jump-list actions of a desktop file, those with a name (`Kicker::jumpListActions`; the special System Settings list
/// of most used modules is not done).
pub fn jump_actions_of(path: &str) -> Vec<JumpAction> {
    let file = glib::KeyFile::new();
    if file.load_from_file(path, glib::KeyFileFlags::NONE).is_err() {
        return Vec::new();
    }
    let list = file.string_list("Desktop Entry", "Actions").map(|l| l.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap_or_default();
    list.into_iter()
        .filter_map(|key| {
            let section = format!("Desktop Action {key}");
            let name = file.locale_string(&section, "Name", None).ok()?.to_string();
            let icon = file.string(&section, "Icon").map(|s| s.to_string()).unwrap_or_default();
            (!name.is_empty()).then_some(JumpAction { key, name, icon })
        })
        .collect()
}

/// A file URL or path as a URL.
fn as_url(resource: &str) -> String {
    if resource.starts_with('/') { gio::File::for_path(resource).uri().to_string() } else { resource.to_string() }
}

/// What an application used lately in `activity`: up to 5 existing regular files, newest first (actionlist.cpp
/// `recentDocumentActions`, read from the statistics database).
pub fn recent_files_of(agent: &str, activity: &str) -> Vec<RecentFile> {
    use rusqlite::{Connection, OpenFlags};
    let Ok(conn) = Connection::open_with_flags(data::activity_database(), OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX) else { return Vec::new() };
    let Ok(mut statement) = conn.prepare(
        "SELECT s.targettedResource, i.mimetype FROM ResourceScoreCache s LEFT JOIN ResourceInfo i ON i.targettedResource = s.targettedResource \
         WHERE s.usedActivity = ?1 AND s.initiatingAgent = ?2 AND (s.targettedResource LIKE '/%' OR s.targettedResource LIKE 'file:%') \
         ORDER BY s.lastUpdate DESC LIMIT 40",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = statement.query_map([activity, agent], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))) else { return Vec::new() };
    let mut out = Vec::new();
    for (resource, mime) in rows.flatten() {
        let url = as_url(&resource);
        let file = gio::File::for_uri(&url);
        let Some(path) = file.path() else { continue };
        if !path.is_file() {
            continue;
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mime = mime.filter(|m| !m.is_empty()).unwrap_or_else(|| gio::content_type_guess(Some(&path), None::<&[u8]>).0.to_string());
        let icon = icon_name_of(Some(gio::content_type_get_icon(&mime)));
        out.push(RecentFile { url, name, icon, mime });
        if out.len() == 5 {
            break;
        }
    }
    out
}

/// The `AppItem` of a desktop id (jump-list actions and recent files read from the system).
pub fn app_item_for_id(id: &str, activity: &str) -> AppItem {
    let path = desktop_file_of(id).unwrap_or_default();
    let mut item = AppItem { id: id.to_string(), jump_actions: jump_actions_of(&path), path, ..AppItem::default() };
    item.recent = recent_files_of(&item.agent(), activity);
    item
}

/// The `AppItem` of a favourite id (`applications:x.desktop[?action=y]`): an action entry has no jump list.
pub fn app_item_for_favourite(fav_id: &str, activity: &str) -> Option<AppItem> {
    match data::parse_pin(fav_id) {
        data::Pin::App { id, action } => {
            let mut item = app_item_for_id(&id, activity);
            if action.is_some() {
                item.is_action = true;
                item.jump_actions.clear();
            }
            Some(item)
        }
        _ => None,
    }
}

/// The applications that open `mime`, best first.
pub fn handlers_for(mime: &str) -> Vec<Handler> {
    gio::AppInfo::all_for_type(mime)
        .into_iter()
        .filter_map(|a| Some(Handler { id: a.id()?.to_string(), name: a.name().to_string(), icon: icon_name_of(a.icon()) }))
        .collect()
}

/// A file or folder URL as a menu input (its type decides who can open it).
pub fn file_item_for(url: &str) -> FileItem {
    let file = gio::File::for_uri(url);
    let info = file.query_info("standard::content-type", gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE).ok();
    let mime = info.and_then(|i| i.content_type()).map(|m| m.to_string()).unwrap_or_default();
    FileItem { url: url.to_string(), is_dir: mime == "inode/directory", handlers: if mime.is_empty() { Vec::new() } else { handlers_for(&mime) } }
}

/// The `plasma/kickeractions/*.desktop` actions of the system (every data dir; a file name found twice counts once).
pub fn kickeractions() -> Vec<KickerAction> {
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for dir in std::iter::once(glib::user_data_dir()).chain(glib::system_data_dirs()) {
        let Ok(entries) = std::fs::read_dir(dir.join("plasma/kickeractions")) else { continue };
        let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if seen.contains(&name) || !name.ends_with(".desktop") {
                continue;
            }
            seen.push(name);
            let file = glib::KeyFile::new();
            if file.load_from_file(&path, glib::KeyFileFlags::NONE).is_err() {
                continue;
            }
            let list = |key: &str| file.string_list("Desktop Entry", key).map(|l| l.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap_or_default();
            let (only_for, exclude) = (list("X-KDE-OnlyForAppIds"), list("X-KDE-ExcludeAppIds"));
            for key in list("Actions") {
                let section = format!("Desktop Action {key}");
                let text = |k: &str| file.string(&section, k).map(|s| s.to_string()).unwrap_or_default();
                let action_name = file.locale_string(&section, "Name", None).map(|s| s.to_string()).unwrap_or_default();
                if !action_name.is_empty() {
                    out.push(KickerAction { key, name: action_name, icon: text("Icon"), exec: text("Exec"), only_for: only_for.clone(), exclude: exclude.clone() });
                }
            }
        }
    }
    out
}

impl Ctx {
    /// Reads the live system (read-only): the activities, the favourite links and their order, the main panel from
    /// plasma-org.kde.plasma.desktop-appletsrc, the appstream handler, the kickeractions.
    pub fn probe() -> Self {
        let installed = gio::AppInfo::all();
        let current_activity = data::current_activity().unwrap_or_default();
        let activities = call_sync("org.kde.ActivityManager", "/ActivityManager/Activities", "org.kde.ActivityManager.Activities", "ListActivities", None)
            .and_then(|v| v.get::<(Vec<String>,)>())
            .map(|(ids,)| ids)
            .unwrap_or_default()
            .into_iter()
            .map(|id| {
                let name = call_sync("org.kde.ActivityManager", "/ActivityManager/Activities", "org.kde.ActivityManager.Activities", "ActivityName", Some((id.as_str(),).to_variant()))
                    .and_then(|v| v.get::<(String,)>())
                    .map(|(n,)| n)
                    .unwrap_or_else(|| id.clone());
                (id, name)
            })
            .collect();
        let links = favourite_links();
        let pins = data::pin_items(&installed).into_iter().map(|(id, _)| id).collect();
        let applets = std::fs::read_to_string(data::appletsrc_path()).unwrap_or_default();
        let kickoff = data::main_kickoff(&applets, data::PRIMARY_SCREEN);
        let panel = kickoff.as_ref().map(|k| Panel {
            containment: k.containment,
            mutable: k.mutable,
            task_manager: k.task_manager.as_ref().map(|(applet, pinned)| TaskManager { applet: *applet, pinned: pinned.clone() }),
        });
        let appstream_icon = gio::AppInfo::default_for_type("x-scheme-handler/appstream", false).map(|a| icon_name_of(a.icon()));
        Self {
            desktop_mutable: data::desktop_mutable(&applets, data::PRIMARY_SCREEN, &current_activity),
            immutable: kickoff.as_ref().is_some_and(|k| k.system_immutable),
            current_activity,
            activities,
            links,
            pins,
            panel,
            kickoff,
            appstream_icon,
            kickeractions: kickeractions(),
            kmenuedit: glib::find_program_in_path("kmenuedit").is_some(),
            launch_context: None,
        }
    }
}

/// The favourite links of the database (both agents, every activity), ids normalised.
fn favourite_links() -> Vec<(String, String)> {
    use rusqlite::{Connection, OpenFlags};
    let Ok(conn) = Connection::open_with_flags(data::activity_database(), OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX) else { return Vec::new() };
    let Ok(mut statement) = conn.prepare("SELECT targettedResource, usedActivity FROM ResourceLink WHERE initiatingAgent IN (?1, ?2) ORDER BY rowid") else { return Vec::new() };
    let Ok(rows) = statement.query_map([PIN_AGENT, PIN_AGENT_DOCUMENTS], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) else { return Vec::new() };
    rows.flatten().map(|(resource, activity)| (data::normalize_resource(&resource), activity)).collect()
}

/// The menu of a search hit's runner: its `Actions()` read from the runner over D-Bus (empty when it does not answer).
pub fn runner_hit_for(service: &str, path: &str, match_id: &str, is_services: bool, app: Option<AppItem>) -> RunnerHit {
    let actions = runner_actions_of(call_sync(service, path, crate::search::KRUNNER_IFACE, "Actions", None).as_ref());
    RunnerHit { service: service.to_string(), path: path.to_string(), match_id: match_id.to_string(), is_services, actions, app }
}

/// The D-Bus call that tells KDE's activity statistics an application was used, as Kickoff reports it
/// (`ResourceInstance::notifyAccessed("applications:<id>", "org.kde.plasma.kicker")`, appentry.cpp:430):
/// `org.kde.ActivityManager.Resources.RegisterResourceEvent(application, windowId = 0, uri, event = Accessed = 0)` on
/// `/ActivityManager/Resources` (the signature was read from the running service; that `notifyAccessed` sends exactly this,
/// with event 0 for Accessed, is from memory of the library, not read from its source: UNCONFIRMED). Kickoff's History and
/// Frequently Used query every agent, so the agent name only has to be a stable one; this is Kickoff's.
pub fn report_launch_call(desktop_id: &str) -> (&'static str, &'static str, &'static str, &'static str, glib::Variant) {
    (
        "org.kde.ActivityManager",
        "/ActivityManager/Resources",
        "org.kde.ActivityManager.Resources",
        "RegisterResourceEvent",
        ("org.kde.plasma.kicker", 0u32, format!("applications:{desktop_id}"), 0u32).to_variant(),
    )
}

// ---------------------------------------------------------------------------------------------------------------
// Tests: conditions and plans only; nothing here acts on the system.

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str) -> AppItem {
        AppItem { id: id.to_string(), path: format!("/usr/share/applications/{id}"), ..AppItem::default() }
    }

    fn labels(items: &[MenuItem]) -> Vec<String> {
        items.iter().map(|i| if i.is_separator() { "-".to_string() } else { i.label.clone() }).collect()
    }

    /// One activity, a mutable desktop, a task manager with nothing pinned, appstream and kmenuedit there.
    fn ctx() -> Ctx {
        Ctx {
            current_activity: "A1".into(),
            activities: vec![("A1".into(), "Default".into())],
            desktop_mutable: true,
            panel: Some(Panel { containment: 359, mutable: true, task_manager: Some(TaskManager { applet: 368, pinned: vec![] }) }),
            kickoff: Some(MainKickoff { containment: 359, applet: 360, task_manager: None, mutable: true, system_immutable: false, ours: false }),
            appstream_icon: Some("org.manjaro.pamac.manager".into()),
            kmenuedit: true,
            ..Ctx::default()
        }
    }

    fn with_jump(mut a: AppItem) -> AppItem {
        a.jump_actions = vec![JumpAction { key: "new".into(), name: "New Window".into(), icon: "window-new".into() }];
        a
    }

    #[test]
    fn a_reorder_is_saved_in_the_main_kickoffs_groups_or_not_at_all() {
        let mut c = ctx();
        c.pins = vec!["applications:a.desktop".into(), "applications:b.desktop".into()];
        let moved: Vec<String> = vec!["applications:b.desktop".into(), "applications:a.desktop".into()];
        let groups = vec!["Favorites-org.kde.plasma.kickoff.favorites.instance-360-A1".to_string(), "Favorites-org.kde.plasma.kickoff.favorites.instance-360-global".to_string()];
        assert_eq!(reorder_effect(&c, &moved), Some(Effect::SetOrdering { groups, ids: moved.clone() }), "the same groups an add / remove writes");
        assert_eq!(reorder_effect(&c, &c.pins.clone()), None, "the same order: nothing written");
        // our panel widget (600) in the Kickoff's place: its groups, under Kickoff's client naming
        c.kickoff = Some(MainKickoff { containment: 359, applet: 600, task_manager: None, mutable: true, system_immutable: false, ours: true });
        let ours = vec!["Favorites-org.kde.plasma.kickoff.favorites.instance-600-A1".to_string(), "Favorites-org.kde.plasma.kickoff.favorites.instance-600-global".to_string()];
        assert_eq!(reorder_effect(&c, &moved), Some(Effect::SetOrdering { groups: ours, ids: moved.clone() }));
        c.kickoff = None;
        assert_eq!(reorder_effect(&c, &moved), None, "no Kickoff panel: nowhere to keep the order, so no move");
    }

    #[test]
    fn app_menu_follows_kickoffs_order() {
        let items = app_menu(&ctx(), &with_jump(app("a.desktop")));
        assert_eq!(
            labels(&items),
            ["New Window", "-", "Add to Favorites", "Add to Desktop", "Pin to Task Manager", "-", "Edit Application…", "Uninstall or Manage Add-Ons…"]
        );
        assert_eq!(items[2].icon_name, "bookmark-new");
        assert_eq!(items[3].icon_name, "list-add");
        assert_eq!(items[4].icon_name, "pin");
        assert_eq!(items[6].icon_name, "kmenuedit");
        assert_eq!(items[7].icon_name, "org.manjaro.pamac.manager", "the icon of the appstream handler");
    }

    #[test]
    fn an_application_that_is_a_favourite_gets_remove() {
        let mut c = ctx();
        c.links = vec![("applications:a.desktop".into(), ":global".into())];
        let items = app_menu(&c, &app("a.desktop"));
        assert!(labels(&items).contains(&"Remove from Favorites".to_string()));
        assert!(!labels(&items).contains(&"Add to Favorites".to_string()));
        c.links = vec![("applications:a.desktop".into(), "OTHER".into())];
        assert!(labels(&app_menu(&c, &app("a.desktop"))).contains(&"Add to Favorites".to_string()), "linked to another activity only: not a favourite here");
    }

    #[test]
    fn a_pinned_app_gets_no_pin_item_and_no_panel_fallback() {
        let mut c = ctx();
        c.panel.as_mut().unwrap().task_manager.as_mut().unwrap().pinned = vec!["applications:a.desktop".into()];
        let l = labels(&app_menu(&c, &app("a.desktop")));
        assert!(!l.contains(&"Pin to Task Manager".to_string()));
        assert!(!l.contains(&"Add to Panel (Widget)".to_string()));
        assert!(l.contains(&"Add to Desktop".to_string()));
    }

    #[test]
    fn without_a_task_manager_the_panel_item_appears_if_the_panel_is_mutable() {
        let mut c = ctx();
        c.panel.as_mut().unwrap().task_manager = None;
        assert!(labels(&app_menu(&c, &app("a.desktop"))).contains(&"Add to Panel (Widget)".to_string()));
        c.panel.as_mut().unwrap().mutable = false;
        assert!(!labels(&app_menu(&c, &app("a.desktop"))).contains(&"Add to Panel (Widget)".to_string()));
        c.panel = None;
        c.desktop_mutable = false;
        assert_eq!(
            labels(&app_menu(&c, &app("a.desktop"))),
            ["Edit Application…", "Uninstall or Manage Add-Ons…", "-", "Add to Favorites"].map(String::from),
            "the favourites item goes after a separator at the end when there is no add item (the leading separator is dropped)"
        );
    }

    #[test]
    fn without_an_appstream_handler_there_is_no_uninstall_item() {
        let mut c = ctx();
        c.appstream_icon = None;
        let l = labels(&app_menu(&c, &app("a.desktop")));
        assert!(l.contains(&"Edit Application…".to_string()));
        assert!(!l.iter().any(|s| s.starts_with("Uninstall")));
    }

    #[test]
    fn a_locked_down_system_removes_edit_uninstall_and_the_add_items() {
        let mut c = ctx();
        c.immutable = true;
        c.kickeractions = vec![KickerAction { key: "addToSteam".into(), name: "Add to Steam".into(), icon: "steam".into(), exec: "add-to-steam -ui %u".into(), ..KickerAction::default() }];
        let l = labels(&app_menu(&c, &with_jump(app("a.desktop"))));
        assert_eq!(l, ["New Window", "-", "Add to Steam", "-", "Add to Favorites"], "jump list, extras, then the favourites item; nothing else");
    }

    #[test]
    fn kickeractions_follow_the_only_for_and_exclude_lists() {
        let mut c = ctx();
        c.kickeractions = vec![
            KickerAction { key: "all".into(), name: "For all".into(), ..KickerAction::default() },
            KickerAction { key: "only".into(), name: "Only b".into(), only_for: vec!["b".into()], ..KickerAction::default() },
            KickerAction { key: "ex".into(), name: "Not a".into(), exclude: vec!["a".into()], ..KickerAction::default() },
        ];
        let l = labels(&app_menu(&c, &app("a.desktop")));
        assert!(l.contains(&"For all".to_string()));
        assert!(!l.contains(&"Only b".to_string()));
        assert!(!l.contains(&"Not a".to_string()));
        assert!(labels(&app_menu(&c, &app("b.desktop"))).contains(&"Only b".to_string()));
    }

    #[test]
    fn recent_files_come_with_a_title_and_forget() {
        let mut a = app("a.desktop");
        a.recent = (1..=3).map(|i| RecentFile { url: format!("file:///f{i}"), name: format!("f{i}.txt"), icon: "text-plain".into(), mime: "text/plain".into() }).collect();
        let l = labels(&app_menu(&ctx(), &a));
        let at = l.iter().position(|s| s == "Recent Files").unwrap();
        assert_eq!(l[at..at + 5], ["Recent Files", "f1.txt", "f2.txt", "f3.txt", "Forget Recent Files"]);
        let items = app_menu(&ctx(), &a);
        assert_eq!(items[at].kind, Kind::Title);
        assert!(!items[at].enabled);
    }

    #[test]
    fn an_action_entry_has_no_jump_list_and_no_add_items() {
        let mut a = with_jump(app("a.desktop"));
        a.is_action = true;
        let l = labels(&app_menu(&ctx(), &a));
        assert_eq!(l, ["Edit Application…", "Uninstall or Manage Add-Ons…", "-", "Add to Favorites"]);
    }

    #[test]
    fn several_activities_give_the_show_in_favorites_submenu() {
        let mut c = ctx();
        c.activities = vec![("A1".into(), "Default".into()), ("A2".into(), "Work".into())];
        c.links = vec![("applications:a.desktop".into(), "A2".into()), ("applications:a.desktop".into(), "A1".into())];
        let items = app_menu(&c, &app("a.desktop"));
        let Kind::Submenu(sub) = &items.iter().find(|i| i.label == "Show in Favorites").unwrap().kind else { panic!("no submenu") };
        assert_eq!(labels(sub), ["On All Activities", "On the Current Activity", "-", "Default", "Work"]);
        assert_eq!(sub.iter().map(|i| i.checked).collect::<Vec<_>>(), [Some(false), Some(true), None, Some(true), Some(true)]);
        assert_eq!(sub[1].verb(), "fav-remove-from", "linked to the current activity: the item unlinks it");
        c.links = vec![("applications:a.desktop".into(), ":global".into())];
        let items = app_menu(&c, &app("a.desktop"));
        let Kind::Submenu(sub) = &items.iter().find(|i| i.label == "Show in Favorites").unwrap().kind else { panic!("no submenu") };
        assert_eq!(sub.iter().map(|i| i.checked).collect::<Vec<_>>(), [Some(true), Some(false), None, Some(false), Some(false)]);
        assert!(sub[1..].iter().filter(|i| i.checked.is_some()).all(|i| i.verb() == "fav-set"), "linked to all: any one activity replaces it");
    }

    #[test]
    fn the_recent_application_menu() {
        let mut a = with_jump(app("a.desktop"));
        a.recent = vec![RecentFile { url: "file:///f".into(), name: "f.txt".into(), icon: "x".into(), mime: "text/plain".into() }];
        let l = labels(&recent_app_menu(&ctx(), &a));
        assert_eq!(l, ["New Window", "Recent Files", "f.txt", "Forget Recent Files", "-", "Forget Application", "Forget All", "-", "Add to Favorites"]);
        assert_eq!(labels(&recent_app_menu(&ctx(), &app("b.desktop"))), ["Forget Application", "Forget All", "-", "Add to Favorites"]);
    }

    fn file(handlers: usize, dir: bool) -> FileItem {
        FileItem {
            url: "file:///home/x/a.txt".into(),
            is_dir: dir,
            handlers: (0..handlers).map(|i| Handler { id: format!("h{i}.desktop"), name: format!("H{i}"), icon: "i".into() }).collect(),
        }
    }

    #[test]
    fn file_menus() {
        assert_eq!(labels(&favourite_file_menu(&ctx(), &file(2, false), "file:///home/x/a.txt")), ["Open with:", "H0", "H1", "-", "Properties", "-", "Add to Favorites"]);
        assert_eq!(labels(&favourite_file_menu(&ctx(), &file(0, false), "file:///home/x/a.txt")), ["Properties", "-", "Add to Favorites"], "no handler: no Open with block");
        assert_eq!(
            labels(&recent_file_menu(&ctx(), &file(1, false), false)),
            ["Open with:", "H0", "-", "Properties", "-", "Open Containing Folder", "Forget File", "Forget All", "-", "Add to Favorites"]
        );
        assert!(labels(&recent_file_menu(&ctx(), &file(1, true), false)).contains(&"Forget Folder".to_string()));
        assert!(labels(&recent_file_menu(&ctx(), &file(1, false), true)).contains(&"Forget Folder".to_string()), "a Places entry");
        let mut c = ctx();
        c.links = vec![("file:///home/x/a.txt".into(), ":global".into())];
        assert!(labels(&recent_file_menu(&c, &file(0, false), false)).contains(&"Remove from Favorites".to_string()));
    }

    #[test]
    fn search_results_use_the_runners_own_actions() {
        let other = RunnerHit {
            service: "org.x".into(),
            path: "/runner".into(),
            match_id: "m1".into(),
            is_services: false,
            actions: vec![RunnerAction { id: "show-in-folder".into(), text: "Open Containing Folder".into(), icon: "folder-open".into() }],
            app: Some(app("a.desktop")),
        };
        assert_eq!(labels(&runner_menu(&ctx(), &other)), ["Open Containing Folder"], "another runner's hit: its actions only, never the application items");
        let services = RunnerHit { is_services: true, actions: vec![], ..other.clone() };
        assert_eq!(
            labels(&runner_menu(&ctx(), &RunnerHit { app: Some(with_jump(app("a.desktop"))), ..services.clone() })),
            ["New Window", "-", "Add to Favorites", "Add to Desktop", "Pin to Task Manager", "-", "Edit Application…", "Uninstall or Manage Add-Ons…"],
            "no separator is added before Edit in a search result, the one after the add items is what separates them"
        );
        let mut c = ctx();
        c.desktop_mutable = false;
        c.panel = None;
        assert_eq!(labels(&runner_menu(&c, &services)), ["Edit Application…", "Uninstall or Manage Add-Ons…", "-", "Add to Favorites"].map(String::from), "no add item: the favourites item follows a separator");
        let action_hit = RunnerHit { app: None, ..services };
        assert!(runner_menu(&ctx(), &action_hit).is_empty(), "a jump-list action hit has no menu");
    }

    #[test]
    fn separators_are_collapsed() {
        let s = MenuItem::separator;
        let a = |l: &str| MenuItem::action(l.to_string(), l, "");
        let sub = MenuItem::submenu("S", "", vec![s(), a("x"), s(), s(), a("y"), s()]);
        let out = collapse_separators(vec![s(), s(), a("a"), s(), s(), a("b"), sub, s(), s()]);
        assert_eq!(labels(&out), ["a", "-", "b", "S"]);
        let Kind::Submenu(children) = &out[3].kind else { panic!() };
        assert_eq!(labels(children), ["x", "-", "y"]);
    }

    #[test]
    fn the_tree_survives_the_dbus_form() {
        let mut c = ctx();
        c.activities = vec![("A1".into(), "Default".into()), ("A2".into(), "Work".into())];
        let items = app_menu(&c, &with_jump(app("a.desktop")));
        let v = to_variant(&items);
        assert_eq!(v.type_().as_str(), MENU_SIGNATURE);
        assert_eq!(from_variant(&v).unwrap(), items);
        assert_eq!(from_variant(&"nope".to_variant()), None);
        let text = describe(&items);
        assert!(text.contains("Show in Favorites >"));
        assert!(text.contains("    [x] On the Current Activity") || text.contains("    [ ] On the Current Activity"));
    }

    #[test]
    fn favourite_actions_plan_the_documented_calls() {
        let mut c = ctx();
        c.pins = vec!["applications:z.desktop".into()];
        let (effects, outcome) = plan(&make_id("fav-add", &["applications:a.desktop"]), &c);
        assert_eq!(outcome, Outcome::KeepOpen);
        assert_eq!(
            effects,
            [
                Effect::SetOrdering {
                    groups: vec!["Favorites-org.kde.plasma.kickoff.favorites.instance-360-A1".into(), "Favorites-org.kde.plasma.kickoff.favorites.instance-360-global".into()],
                    ids: vec!["applications:z.desktop".into(), "applications:a.desktop".into()]
                },
                dbus(LINKING.0, LINKING.1, LINKING.2, "LinkResourceToActivity", Some(("org.kde.plasma.favorites.applications", "applications:a.desktop", ":global").to_variant())),
            ]
        );
        c.pins = vec!["applications:z.desktop".into(), "applications:a.desktop".into()];
        let (effects, _) = plan(&make_id("fav-remove", &["applications:a.desktop"]), &c);
        assert_eq!(effects.len(), 2);
        assert_eq!(effects[0], dbus(LINKING.0, LINKING.1, LINKING.2, "UnlinkResourceFromActivity", Some(("org.kde.plasma.favorites.applications", "applications:a.desktop", ":any").to_variant())));
        assert!(matches!(&effects[1], Effect::SetOrdering { ids, .. } if *ids == ["applications:z.desktop"]));
        // a file is linked under the documents agent
        let (effects, _) = plan(&make_id("fav-add", &["file:///home/x/a.txt"]), &c);
        assert!(effects.iter().any(|e| matches!(e, Effect::DBus { args: Some(a), .. } if a.print(false).contains("org.kde.plasma.favorites.documents"))));
        // no Kickoff panel: no ordering edit
        c.kickoff = None;
        let (effects, _) = plan(&make_id("fav-add", &["applications:q.desktop"]), &c);
        assert_eq!(effects.len(), 1);
    }

    #[test]
    fn the_other_items_plan_their_effects() {
        let mut c = ctx();
        c.kickeractions = vec![KickerAction { key: "addToSteam".into(), name: "Add to Steam".into(), exec: "add-to-steam -ui %u".into(), ..KickerAction::default() }];
        assert_eq!(plan(&make_id("edit", &["a.desktop"]), &c), (vec![Effect::Spawn(vec!["kmenuedit".into(), "a.desktop".into()])], Outcome::Close));
        assert_eq!(plan(&make_id("uninstall", &["a.desktop"]), &c).0, [Effect::OpenAppstream { desktop_id: "a.desktop".into() }]);
        let (effects, outcome) = plan(&make_id("pin-taskmanager", &["a.desktop"]), &c);
        assert_eq!(outcome, Outcome::KeepOpen);
        let Effect::EvalScript(script) = &effects[0] else { panic!("no script") };
        assert!(script.contains("panelById(359).widgetById(368)") && script.contains("'applications:a.desktop'"), "{script}");
        assert_eq!(plan(&make_id("open-with", &["h.desktop", "file:///a.txt"]), &c).0, [Effect::LaunchApp { id: "h.desktop".into(), uris: vec!["file:///a.txt".into()] }]);
        let (effects, outcome) = plan(&make_id("open-containing", &["file:///a.txt"]), &c);
        assert_eq!((effects.len(), outcome), (1, Outcome::Close));
        assert_eq!(plan(&make_id("forget-all", &[]), &c).1, Outcome::KeepOpen);
        assert_eq!(plan("nonsense", &c), (vec![], Outcome::Close));
        assert_eq!(plan("", &c), (vec![], Outcome::Close));
        let (effects, _) = plan(&make_id("runner-action", &["org.x", "/runner", "m1", "show-in-folder"]), &c);
        assert!(matches!(&effects[0], Effect::DBus { name, method, .. } if name == "org.x" && method == "Run"));
    }

    #[test]
    fn scripts_escape_their_strings() {
        assert_eq!(js("it's \\ ok"), "'it\\'s \\\\ ok'");
        assert!(panel_widget_script(359, "/usr/share/applications/a b.desktop").contains("'file:///usr/share/applications/a b.desktop'"));
    }

    #[test]
    fn the_launch_report_uses_kickoffs_agent() {
        let (name, path, interface, method, args) = report_launch_call("a.desktop");
        assert_eq!((name, path, interface, method), ("org.kde.ActivityManager", "/ActivityManager/Resources", "org.kde.ActivityManager.Resources", "RegisterResourceEvent"));
        assert_eq!(args.type_().as_str(), "(susu)");
        assert_eq!(args.print(true), "('org.kde.plasma.kicker', uint32 0, 'applications:a.desktop', uint32 0)");
    }

    #[test]
    fn appstream_components_are_found_by_launchable() {
        let xml = "<components><component type=\"desktop-application\"><id>org.other.App</id><launchable type=\"desktop-id\">other.desktop</launchable></component>\
                   <component type=\"desktop-application\"><id>org.manjaro.Thing</id><launchable type=\"desktop-id\">thing.desktop</launchable></component></components>";
        assert_eq!(component_id_in(xml, "thing.desktop").as_deref(), Some("org.manjaro.Thing"));
        assert_eq!(component_id_in(xml, "other.desktop").as_deref(), Some("org.other.App"));
        assert_eq!(component_id_in(xml, "none.desktop"), None);
    }

    /// DEV TRIGGER, nothing is changed: prints the menus the launcher would show (live data, read-only) to stdout.
    /// `cargo test --release -p normandy-launcher --lib -- --ignored --nocapture --test-threads=1 print_menus`
    #[test]
    #[ignore]
    fn print_menus() {
        gtk::init().expect("GTK needs a display");
        let ctx = Ctx::probe();
        println!("CTX activity={} activities={:?}", ctx.current_activity, ctx.activities);
        println!("CTX panel={:?} desktop_mutable={} immutable={} appstream={:?} kmenuedit={}", ctx.panel, ctx.desktop_mutable, ctx.immutable, ctx.appstream_icon, ctx.kmenuedit);
        println!("CTX kickeractions={:?}", ctx.kickeractions.iter().map(|k| (&k.name, &k.only_for, &k.exclude)).collect::<Vec<_>>());
        let show = |title: &str, items: Vec<MenuItem>| println!("\n### {title}\n{}", describe(&items));
        let item = |id: &str| app_item_for_id(id, &ctx.current_activity);
        show("CLion (grid / list, All Applications)", app_menu(&ctx, &item("jetbrains-clion-6a5633aa-b7c9-4731-bca3-07fad738a4d4.desktop")));
        show("Steam (a favourite, in the grid or the favourites)", app_menu(&ctx, &item("steam.desktop")));
        show("Dolphin as a recent application (History)", recent_app_menu(&ctx, &item("org.kde.dolphin.desktop")));
        let data = crate::data::Data::load();
        if let Some(card) = data.files.first() {
            show(&format!("recent file {}", card.uri), recent_file_menu(&ctx, &file_item_for(&card.uri), false));
        }
        let home = format!("file://{}", glib::home_dir().display());
        show("favourite folder ~", favourite_file_menu(&ctx, &file_item_for(&home), &home));
        // an Amalgam Search hit (a file source runner): the runner's own actions, read live
        if let Some(spec) = crate::search::discover_runners().into_iter().find(|r| r.id == "amalgam-search") {
            let hit = runner_hit_for(&spec.service, &spec.path, "dummy-match", false, None);
            show(&format!("Amalgam Search hit ({} {})", spec.service, spec.path), runner_menu(&ctx, &hit));
        } else {
            println!("\n### Amalgam Search hit: runner not installed");
        }
        // the services runner's hit for an application
        let hit = RunnerHit { service: "org.kde.runners.services".into(), path: "/runner".into(), match_id: "x".into(), is_services: true, actions: vec![], app: Some(item("jetbrains-clion-6a5633aa-b7c9-4731-bca3-07fad738a4d4.desktop")) };
        show("services-runner hit for CLion", runner_menu(&ctx, &hit));
    }

    // --- the wiring to normandy-menu: JSON, which builder, coordinates, the guard. None of this acts on the system. ---

    #[test]
    fn json_strings_are_escaped() {
        assert_eq!(json_string(""), "\"\"");
        assert_eq!(json_string("plain"), "\"plain\"");
        assert_eq!(json_string("say \"hi\""), r#""say \"hi\"""#);
        assert_eq!(json_string("C:\\dir\\file"), r#""C:\\dir\\file""#);
        assert_eq!(json_string("a\nb\rc\td"), r#""a\nb\rc\td""#);
        assert_eq!(json_string("\u{8}\u{c}"), r#""\b\f""#);
        // the other control characters, among them SEP (U+001F) that every id contains, are \u00xx; DEL needs no escape
        assert_eq!(json_string("\u{0}\u{1}\u{1f}\u{7f}"), "\"\\u0000\\u0001\\u001f\u{7f}\"");
        // unicode stays as it is (UTF-8 on the wire), also outside the BMP; the text is not touched otherwise
        assert_eq!(json_string("Édition – 日本語 😀 & more"), "\"Édition – 日本語 😀 & more\"");
        // a backslash before a quote: both are escaped, in this order
        assert_eq!(json_string("\\\""), r#""\\\"""#);
    }

    #[test]
    fn menus_become_the_services_json() {
        let items = vec![
            MenuItem::action("jump\u{1f}new".into(), "New \"Window\"", "window-new"),
            MenuItem::separator(),
            MenuItem::title("Recent Files"),
            MenuItem::check("c".into(), "Pinned", true),
            MenuItem::check("d".into(), "Not pinned", false),
            MenuItem { enabled: false, ..MenuItem::action("x".into(), "Off & away", "") },
            MenuItem::submenu("More", "folder", vec![MenuItem::action("k".into(), "Child", "")]),
        ];
        assert_eq!(
            to_json(&items),
            concat!(
                r#"[{"id":"jump\u001fnew","label":"New \"Window\"","icon":"window-new","enabled":true,"kind":"action"},"#,
                r#"{"id":"","label":"","icon":"","enabled":false,"kind":"separator"},"#,
                r#"{"id":"","label":"Recent Files","icon":"","enabled":false,"kind":"title"},"#,
                r#"{"id":"c","label":"Pinned","icon":"","enabled":true,"kind":"action","checked":true},"#,
                r#"{"id":"d","label":"Not pinned","icon":"","enabled":true,"kind":"action","checked":false},"#,
                r#"{"id":"x","label":"Off & away","icon":"","enabled":false,"kind":"action"},"#,
                r#"{"id":"","label":"More","icon":"folder","enabled":true,"kind":"submenu","children":["#,
                r#"{"id":"k","label":"Child","icon":"","enabled":true,"kind":"action"}]}]"#,
            )
        );
        assert_eq!(to_json(&[]), "[]");
    }

    #[test]
    fn a_real_menu_makes_json_without_raw_control_characters() {
        let items = app_menu(&ctx(), &with_jump(app("a.desktop")));
        let json = to_json(&items);
        assert!(json.starts_with("[{") && json.ends_with("}]"));
        assert!(json.chars().all(|c| c >= ' '), "a raw control character in {json:?}");
        assert!(json.contains("\\u001f"), "the ids keep their separator: {json}");
        // an item without a check state has no "checked" key at all (the service would make it checkable)
        assert!(!json.contains("\"checked\""));
    }

    fn entry(name: &str, launch: Launch) -> crate::data::Entry {
        crate::data::Entry { text: Default::default(), name: name.into(), icon: None, icon_key: String::new(), launch }
    }

    fn hit(source: HitSource) -> crate::search::Hit {
        crate::search::Hit {
            key: "k".into(),
            name: "n".into(),
            category: String::new(),
            subtext: String::new(),
            icon: None,
            icon_key: String::new(),
            relevance: 1.0,
            source,
        }
    }

    fn some_app() -> gio::AppInfo {
        gio::AppInfo::create_from_commandline("true", Some("t"), gio::AppInfoCreateFlags::NONE).expect("an AppInfo")
    }

    #[test]
    fn each_target_gets_its_own_builder() {
        let mut ui = Ui::new();
        let pins = [
            ("applications:a.desktop", Launch::App(some_app())),
            ("applications:b.desktop?action=new", Launch::Action { commandline: "true".into(), name: "New".into() }),
            ("file:///home/x/Documents", Launch::Uri("file:///home/x/Documents".into())),
            ("preferred://browser", Launch::App(some_app())),
        ];
        for (id, launch) in pins {
            ui.data.pin_ids.push(id.to_string());
            ui.data.pins.push(entry(id, launch));
        }
        ui.data.files.push(crate::data::FileCard {
            uri: "file:///home/x/a.txt".into(),
            name: "a.txt".into(),
            category: String::new(),
            source: String::new(),
            icon: None,
            icon_key: String::new(),
        });
        ui.search.hits = vec![
            hit(HitSource::App(some_app())),
            hit(HitSource::Runner { service: "org.kde.krunner".into(), path: "/r".into(), id: "m1".into(), files: false }),
            hit(HitSource::Command { commandline: "true".into(), app_id: "a.desktop".into() }),
        ];

        // pins: an app, a pinned jump-list action (the favourite id keeps the action), a pinned folder
        assert_eq!(pick_for(&ui, Target::Pin(0)), Pick::App { fav_id: "applications:a.desktop".into() });
        assert_eq!(pick_for(&ui, Target::Pin(1)), Pick::App { fav_id: "applications:b.desktop?action=new".into() });
        assert_eq!(
            pick_for(&ui, Target::Pin(2)),
            Pick::FavouriteFile { url: "file:///home/x/Documents".into(), fav_id: "file:///home/x/Documents".into() }
        );
        // preferred:// pins have no menu yet (an AppItem's favourite id is always applications:<id>)
        assert_eq!(pick_for(&ui, Target::Pin(3)), Pick::None);
        assert_eq!(pick_for(&ui, Target::Pin(9)), Pick::None);
        // recent files
        assert_eq!(pick_for(&ui, Target::Card(0)), Pick::RecentFile { url: "file:///home/x/a.txt".into() });
        assert_eq!(pick_for(&ui, Target::Card(1)), Pick::None);
        // search hits: an app hit without a desktop id (the test AppInfo has none) shows nothing; a runner hit is a runner
        // menu; a jump-list action hit has none
        assert_eq!(pick_for(&ui, Target::Hit(0)), Pick::None);
        assert_eq!(pick_for(&ui, Target::Hit(1)), Pick::Runner { service: "org.kde.krunner".into(), path: "/r".into(), match_id: "m1".into() });
        assert_eq!(pick_for(&ui, Target::Hit(2)), Pick::None);
        // buttons never
        assert_eq!(pick_for(&ui, Target::Close), Pick::None);
        assert_eq!(pick_for(&ui, Target::Power(0)), Pick::None);
        assert_eq!(pick_for(&ui, Target::Tab(crate::layout::Mode::Apps)), Pick::None);

        // a tile of the grid and an application hit with a desktop id (taken from this machine's applications, if any)
        if let Some(installed) = gio::AppInfo::all().into_iter().find(|a| a.id().is_some()) {
            let id = installed.id().unwrap().to_string();
            ui.data.apps.push(entry("grid", Launch::App(installed.clone())));
            ui.search.hits = vec![hit(HitSource::App(installed))];
            let expected = Pick::App { fav_id: format!("applications:{id}") };
            assert_eq!(pick_for(&ui, Target::App(0)), expected);
            assert_eq!(pick_for(&ui, Target::Hit(0)), expected);
        }
    }

    #[test]
    fn the_builder_follows_the_kind_of_item() {
        let ctx = ctx();
        let file = FileItem { url: "file:///home/x/a.txt".into(), is_dir: false, handlers: vec![Handler { id: "k.desktop".into(), name: "Kate".into(), icon: "kate".into() }] };
        let a = with_jump(app("a.desktop"));
        let runner = RunnerHit {
            service: "s".into(),
            path: "/p".into(),
            match_id: "m".into(),
            is_services: false,
            actions: vec![RunnerAction { id: "act".into(), text: "Do it".into(), icon: "go".into() }],
            app: None,
        };
        assert_eq!(build(&ctx, &Resolved::App(a.clone())), app_menu(&ctx, &a));
        assert_eq!(build(&ctx, &Resolved::FavouriteFile(file.clone(), "file:///x".into())), favourite_file_menu(&ctx, &file, "file:///x"));
        assert_eq!(build(&ctx, &Resolved::RecentFile(file.clone())), recent_file_menu(&ctx, &file, false));
        assert_eq!(build(&ctx, &Resolved::Runner(runner.clone())), runner_menu(&ctx, &runner));
        // the four really are different menus
        let labels_of = |r: Resolved| labels(&build(&ctx, &r));
        assert!(labels_of(Resolved::RecentFile(file.clone())).contains(&"Forget File".to_string()));
        assert!(!labels_of(Resolved::FavouriteFile(file, "file:///x".into())).contains(&"Forget File".to_string()));
        assert_eq!(labels_of(Resolved::Runner(runner)), ["Do it"]);
    }

    #[test]
    fn runner_actions_are_read_from_the_reply() {
        let reply = (vec![("show".to_string(), "Show in folder".to_string(), "folder".to_string())],).to_variant();
        assert_eq!(runner_actions_of(Some(&reply)), [RunnerAction { id: "show".into(), text: "Show in folder".into(), icon: "folder".into() }]);
        assert!(runner_actions_of(None).is_empty());
        assert!(runner_actions_of(Some(&"not a list".to_variant())).is_empty());
    }

    #[test]
    fn popup_coordinates_are_output_logical() {
        // full-screen: the surface is the output, the point is already the output's
        assert_eq!(output_point((640.4, 400.6), true, (1280.0, 800.0), Some((1280.0, 800.0))), (640, 401));
        assert_eq!(output_point((10.0, 20.0), true, (1280.0, 800.0), None), (10, 20));
        // centred 600 x 400 surface on a 1280 x 800 output: origin (340, 200)
        assert_eq!(output_point((0.0, 0.0), false, (600.0, 400.0), Some((1280.0, 800.0))), (340, 200));
        assert_eq!(output_point((50.0, 60.0), false, (600.0, 400.0), Some((1280.0, 800.0))), (390, 260));
        // an odd leftover rounds like layout::sheet_offset; a surface larger than the output never goes negative
        assert_eq!(output_point((0.0, 0.0), false, (601.0, 400.0), Some((1280.0, 800.0))), (340, 200));
        assert_eq!(output_point((5.0, 5.0), false, (2000.0, 1000.0), Some((1280.0, 800.0))), (5, 5));
        // output unknown: nothing to centre in, the local point is used as it is
        assert_eq!(output_point((50.0, 60.0), false, (600.0, 400.0), None), (50, 60));
    }

    #[test]
    fn the_guard_holds_while_a_menu_is_open() {
        let mut g = MenuGuard::default();
        assert!(!g.blocks_hide());
        assert_eq!(g.open_request(), None);
        let (a, gen_a) = g.begin();
        assert_eq!(a, "launcher-1");
        assert!(g.blocks_hide() && g.is_current(&a));
        assert_eq!(g.open_request(), Some("launcher-1"));
        // the matching Closed puts it down, a second one changes nothing
        assert!(g.closed(&a));
        assert!(!g.blocks_hide() && !g.is_current(&a));
        assert!(!g.closed(&a));
        // a stale safety timeout does nothing either
        assert!(!g.expire(gen_a));
    }

    #[test]
    fn a_replaced_menus_closed_does_not_lower_the_new_guard() {
        let mut g = MenuGuard::default();
        let (old, gen_old) = g.begin();
        let (new, gen_new) = g.begin();
        assert_ne!(old, new);
        // the service reports Closed(old) when the new Popup replaces it
        assert!(!g.closed(&old));
        assert!(g.blocks_hide() && g.is_current(&new) && !g.is_current(&old));
        // the first request's timeout must not drop the guard of the second
        assert!(!g.expire(gen_old));
        assert!(g.blocks_hide());
        assert!(g.expire(gen_new));
        assert!(!g.blocks_hide());
    }

    #[test]
    fn a_slow_choice_after_the_timeout_still_counts() {
        let mut g = MenuGuard::default();
        let (id, generation) = g.begin();
        assert!(g.expire(generation), "5 s without Closed: the guard goes down");
        assert!(!g.blocks_hide() && g.open_request().is_none());
        assert!(g.is_current(&id), "but the request is still the one an Activated belongs to");
        assert!(g.closed(&id));
        assert!(!g.is_current(&id), "after Closed an Activated for it is stale");
    }

    #[test]
    fn a_failed_popup_lowers_the_guard_at_once() {
        let mut g = MenuGuard::default();
        let (id, _) = g.begin();
        assert!(g.failed(&id));
        assert!(!g.blocks_hide() && !g.is_current(&id));
        let (second, _) = g.begin();
        assert!(!g.failed(&id), "the error of an older request is ignored");
        assert!(g.blocks_hide() && g.is_current(&second));
    }

    /// Developer measurement (reads the system, acts on nothing): the time from "a pin was right-clicked" to "the JSON is
    /// ready", with the cached `Ctx` the launcher has at that point. `cargo test --release time_menu -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn time_menu_build() {
        use std::time::Instant;
        gtk::init().expect("GTK needs a display");
        let t = Instant::now();
        let ctx = Ctx::probe();
        println!("Ctx::probe (once per show, after the first frame): {:.2} ms", t.elapsed().as_secs_f64() * 1e3);
        let data = crate::data::Data::load();
        let mut ui = Ui::new();
        ui.data = data;
        let mut worst = 0.0f64;
        for i in 0..ui.data.pins.len() {
            let t = Instant::now();
            let pick = pick_for(&ui, Target::Pin(i));
            let json = resolve(&pick, &ctx).map(|r| to_json(&build(&ctx, &r))).unwrap_or_default();
            let ms = t.elapsed().as_secs_f64() * 1e3;
            worst = worst.max(ms);
            if i == 28 {
                println!("JSON {json}"); // Steam: jump actions, recent files, check items; for `python3 -m json.tool`
            }
            println!("pin {i} {:<28} {:>7.2} ms  {} bytes  {:?}", ui.data.pins[i].name, ms, json.len(), pick);
        }
        println!("worst pin: {worst:.2} ms");
        for i in [0, 40, 120] {
            if ui.app_at(i).is_none() {
                continue;
            }
            let t = Instant::now();
            let pick = pick_for(&ui, Target::App(i));
            let json = resolve(&pick, &ctx).map(|r| to_json(&build(&ctx, &r))).unwrap_or_default();
            println!("app {i} {:<28} {:>7.2} ms  {} bytes", ui.app_at(i).unwrap().name, t.elapsed().as_secs_f64() * 1e3, json.len());
        }
    }
}
