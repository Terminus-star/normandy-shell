//! The window report the tab indicator's KWin script (tab-indicator/kwin-script/watch.js) pushes to every listener:
//! records separated by RS (0x1E). Record 0 is "S" (just switched desktop) or "-", record 1 the connector names of the
//! outputs with a fullscreen window on the current desktop (separated by US, 0x1F), then one record per application
//! window: id US caption US active ("1"/"0") US output US maximized ("1"/"0").

use std::collections::HashSet;

/// The fullscreen-outputs field: the connector names of outputs with a fullscreen window on the current desktop.
pub fn fullscreen_outputs_of(payload: &str) -> Vec<String> {
    payload
        .split('\u{1E}')
        .nth(1)
        .map(|field| field.split('\u{1F}').filter(|s| !s.is_empty()).map(str::to_string).collect())
        .unwrap_or_default()
}

/// Outputs that have at least one application window, from the KWin script's payload: records separated by RS
/// (0x1E); the first two are the "switched" flag and the fullscreen outputs, then one record per window whose 4th
/// field (US-separated, 0x1F) is its output.
pub fn busy_outputs_of(payload: &str) -> HashSet<String> {
    payload
        .split('\u{1E}')
        .skip(2)
        .filter_map(|record| record.split('\u{1F}').nth(3))
        .filter(|output| !output.is_empty())
        .map(str::to_string)
        .collect()
}

/// One application window of the report: the output it is on and whether it is the active window or maximized
/// (both directions; a fullscreen window is reported in the fullscreen field instead). The report holds no minimized windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowInfo {
    pub output: String,
    pub active: bool,
    pub maximized: bool,
}

/// The application windows of the payload (record 2 on): id US caption US active US output [US maximized]. The 5th field
/// ("1"/"0") was added later; an older script without it reads as not maximized.
pub fn windows_of(payload: &str) -> Vec<WindowInfo> {
    payload
        .split('\u{1E}')
        .skip(2)
        .filter_map(|record| {
            let mut f = record.split('\u{1F}').skip(2);
            let active = f.next()? == "1";
            let output = f.next().filter(|o| !o.is_empty())?.to_string();
            Some(WindowInfo { output, active, maximized: f.next() == Some("1") })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fullscreen_outputs_are_read_from_the_tab_indicators_payload() {
        let (rs, us) = ('\u{1E}', '\u{1F}');
        let payload = format!("-{rs}DP-1{us}eDP-1{rs}{{id}}{us}mpv{us}1{us}DP-1");
        assert_eq!(fullscreen_outputs_of(&payload), vec!["DP-1".to_string(), "eDP-1".to_string()]);
        assert!(fullscreen_outputs_of(&format!("S{rs}{rs}{{id}}{us}x{us}0{us}eDP-1")).is_empty(), "no fullscreen window");
        assert!(fullscreen_outputs_of("").is_empty());
    }

    #[test]
    fn busy_outputs_come_from_the_window_records_only() {
        let (rs, us) = ('\u{1E}', '\u{1F}');
        let payload = format!("-{rs}DP-1{rs}{{a}}{us}Konsole{us}1{us}eDP-1{rs}{{b}}{us}Brave{us}0{us}eDP-1");
        assert_eq!(busy_outputs_of(&payload), HashSet::from(["eDP-1".to_string()]), "the fullscreen field is not a window");
        assert!(busy_outputs_of(&format!("S{rs}{rs}")).is_empty(), "an empty desktop");
    }

    #[test]
    fn windows_carry_output_active_and_maximized() {
        let (rs, us) = ('\u{1E}', '\u{1F}');
        let payload = format!("-{rs}DP-1{rs}{{a}}{us}Konsole{us}1{us}eDP-1{us}1{rs}{{b}}{us}Brave{us}0{us}DP-2{us}0{rs}{{c}}{us}Old{us}0{us}DP-2");
        let w = windows_of(&payload);
        assert_eq!(w.len(), 3);
        assert_eq!(w[0], WindowInfo { output: "eDP-1".into(), active: true, maximized: true });
        assert_eq!(w[1], WindowInfo { output: "DP-2".into(), active: false, maximized: false });
        assert!(!w[2].maximized, "a record without the 5th field is not maximized");
        assert!(windows_of(&format!("S{rs}{rs}")).is_empty(), "an empty desktop");
        assert!(windows_of("").is_empty());
    }
}
