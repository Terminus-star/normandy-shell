//! Grouping window rows by application, for backends that only know individual windows (the planned wlroots ones).
//! The KDE backend gets its groups from libtaskmanager and does not use this.
//!
//! Input is a list of flat rows without groups. Windows of the same application (same `launcher_url` when known, else
//! same `app_id`) become a group when there are two or more of them: a parent row (`is_group`, `child_count`) at the
//! position of the first window, followed by all the application's windows as children, which point back with
//! `parent`. A single window stays a plain row, as in Plasma's icon task manager. Rows that are not windows
//! (launchers, startups) and windows without any app identity are never grouped.

use super::Task;

fn key(t: &Task) -> Option<&str> {
    if !t.is_window || t.is_group {
        return None;
    }
    let k = if !t.launcher_url.is_empty() { &t.launcher_url } else { &t.app_id };
    (!k.is_empty()).then_some(k.as_str())
}

pub fn group_by_app(rows: Vec<Task>) -> Vec<Task> {
    group_by_app_except(rows, &[], &[])
}

/// As [`group_by_app`], but windows whose `app_id` is in `app_ids` or whose `launcher_url` is in `launcher_urls`
/// always stay single rows (Plasma's `groupingAppIdBlacklist` / `groupingLauncherUrlBlacklist`; the owner's docks
/// list `steam_app_431960` so that game's windows are never folded together).
pub fn group_by_app_except(rows: Vec<Task>, app_ids: &[String], launcher_urls: &[String]) -> Vec<Task> {
    fn key_except<'a>(t: &'a Task, app_ids: &[String], urls: &[String]) -> Option<&'a str> {
        let listed = app_ids.iter().any(|a| *a == t.app_id) || (!t.launcher_url.is_empty() && urls.iter().any(|u| *u == t.launcher_url));
        if listed { None } else { key(t) }
    }
    let key = |t: &Task| key_except(t, app_ids, launcher_urls).map(str::to_string);
    let members = |k: &str| rows.iter().filter(|t| key(t).as_deref() == Some(k)).count();
    let mut out: Vec<Task> = Vec::with_capacity(rows.len() + 1);
    let mut done: Vec<String> = Vec::new(); // keys whose group has been written
    for t in &rows {
        match key(t) {
            Some(k) if members(&k) >= 2 => {
                if done.contains(&k) {
                    continue; // already written as a child of its group
                }
                done.push(k.clone());
                let at = out.len();
                let children: Vec<&Task> = rows.iter().filter(|c| key(c).as_deref() == Some(k.as_str())).collect();
                out.push(Task {
                    id: format!("g:{k}"),
                    parent: None,
                    is_window: false,
                    is_group: true,
                    child_count: children.len() as u32,
                    is_active: children.iter().any(|c| c.is_active),
                    title: t.app_name.clone(), // the application describes a group; its windows have their own titles
                    ..t.clone()
                });
                for c in children {
                    out.push(Task { parent: Some(at), ..c.clone() });
                }
            }
            _ => out.push(t.clone()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(id: &str, app: &str) -> Task {
        Task { id: id.into(), app_id: app.into(), launcher_url: format!("applications:{app}.desktop"), is_window: true, title: format!("{id} title"), ..Task::default() }
    }

    #[test]
    fn two_windows_of_one_app_become_a_group() {
        let out = group_by_app(vec![win("w1", "konsole"), win("w2", "konsole")]);
        assert_eq!(out.len(), 3);
        assert!(out[0].is_group && out[0].child_count == 2 && out[0].parent.is_none() && !out[0].is_window);
        assert_eq!((out[1].id.as_str(), out[1].parent), ("w1", Some(0)));
        assert_eq!((out[2].id.as_str(), out[2].parent), ("w2", Some(0)));
    }

    #[test]
    fn a_single_window_is_not_grouped() {
        let out = group_by_app(vec![win("w1", "firefox")]);
        assert_eq!(out.len(), 1);
        assert!(!out[0].is_group && out[0].parent.is_none());
    }

    #[test]
    fn children_stay_contiguous_when_windows_interleave() {
        let out = group_by_app(vec![win("a1", "a"), win("b1", "b"), win("a2", "a"), win("b2", "b"), win("c1", "c")]);
        let ids: Vec<_> = out.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["g:applications:a.desktop", "a1", "a2", "g:applications:b.desktop", "b1", "b2", "c1"]);
        assert_eq!((out[1].parent, out[2].parent), (Some(0), Some(0)));
        assert_eq!((out[4].parent, out[5].parent), (Some(3), Some(3)));
        assert_eq!(out[6].parent, None);
    }

    #[test]
    fn launchers_startups_and_unknown_apps_are_never_grouped() {
        let launcher = Task { id: "l:x".into(), is_launcher: true, launcher_url: "applications:a.desktop".into(), ..Task::default() };
        let anon1 = Task { id: "w1".into(), is_window: true, ..Task::default() };
        let anon2 = Task { id: "w2".into(), is_window: true, ..Task::default() };
        let out = group_by_app(vec![launcher.clone(), launcher, anon1, anon2]);
        assert!(out.iter().all(|t| !t.is_group));
        assert_eq!(out.len(), 4);
    }

    #[test]
    fn blacklisted_apps_stay_single() {
        let game = |id: &str| Task { id: id.into(), app_id: "steam_app_431960".into(), is_window: true, ..Task::default() };
        let rows = vec![game("g1"), game("g2"), win("k1", "konsole"), win("k2", "konsole")];
        let out = group_by_app_except(rows.clone(), &["steam_app_431960".into()], &[]);
        let ids: Vec<_> = out.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["g1", "g2", "g:applications:konsole.desktop", "k1", "k2"], "the game is never grouped, konsole still is");
        let out = group_by_app_except(rows, &[], &["applications:konsole.desktop".into()]);
        let ids: Vec<_> = out.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["g:steam_app_431960", "g1", "g2", "k1", "k2"], "launcher-url blacklist");
    }

    #[test]
    fn the_group_is_active_when_a_child_is() {
        let mut second = win("w2", "konsole");
        second.is_active = true;
        let out = group_by_app(vec![win("w1", "konsole"), second]);
        assert!(out[0].is_active);
        assert!(!out[1].is_group);
    }
}
