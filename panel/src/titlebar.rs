//! The Application Title Bar widget (plan A9): the active window's icon and title, and its minimise / maximise / close buttons, on
//! a panel. Behaviour reference (no code copied): Plasma's "Application Title Bar" applet as the owner has it on 473 (two
//! instances: icon + title, filling up to 440 px, over every screen; and the three buttons, for this screen's window) and on 359
//! (the maximise button). Title = the window's application GENERIC name ("Web Browser"), then its name, then the window title.
//! Mouse: a double click on the title maximises / restores, a middle click closes, the wheel up maximises and down minimises.
//! Dragging the title to move the window is deferred (decision D9).
//!
//! `pick_active`, the texts and every mouse rule are pure and tested; `TitleBar` is the GTK part: its own `TaskView` (every
//! window, no pins, no grouping), the drawing and the performing of the actions.

use std::rc::Rc;

use gtk::cairo::Context;
use normandy_common::draw::{self, draw_text, Align};
use normandy_common::tasks::view::{shared_source, TaskView};
use normandy_common::tasks::{GroupMode, Task, TaskAction, ViewOptions};

use crate::bar::{PanelBar, Rect};
use crate::defs::PanelDef;
use crate::layout::{self, Slot};
use crate::paint::{blit, draw_highlight, draw_tinted, Look};

/// What a title bar widget shows.
#[derive(Clone, Debug, PartialEq)]
pub struct TitleCfg {
    /// The icon and the title text.
    pub label: bool,
    /// The longest the label gets, px (Plasma's maximum width).
    pub max_len: f64,
    pub minimize: bool,
    pub maximize: bool,
    pub close: bool,
    /// Only this screen's windows (the buttons); the label follows the active window on any screen.
    pub this_screen_only: bool,
}

impl TitleCfg {
    /// The icon and title, up to `max_len` px, for the active window of any screen.
    pub fn label(max_len: f64) -> TitleCfg {
        TitleCfg { label: true, max_len, minimize: false, maximize: false, close: false, this_screen_only: false }
    }

    /// Some of the three buttons, for this screen's active window.
    pub fn buttons(minimize: bool, maximize: bool, close: bool) -> TitleCfg {
        TitleCfg { label: false, max_len: 0.0, minimize, maximize, close, this_screen_only: true }
    }

    /// The buttons in their order (minimise, maximise, close).
    pub fn button_list(&self) -> Vec<TitleButton> {
        [(self.minimize, TitleButton::Minimize), (self.maximize, TitleButton::Maximize), (self.close, TitleButton::Close)]
            .into_iter()
            .filter_map(|(on, b)| on.then_some(b))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleButton {
    Minimize,
    Maximize,
    Close,
}

/// The window the title bar shows: the first window row that is active (group and launcher rows never are).
pub fn pick_active(rows: &[Task]) -> Option<&Task> {
    rows.iter().find(|t| t.is_window && t.is_active)
}

/// The label: the application's generic name, else its name, else the window's title.
pub fn label_text(task: &Task) -> String {
    [&task.generic_name, &task.app_name, &task.title].into_iter().find(|s| !s.is_empty()).cloned().unwrap_or_default()
}

/// `text` shortened with "…" so that `measure` finds it no wider than `max_w`; "" when not even the mark fits.
pub fn elide(text: &str, max_w: f64, measure: &dyn Fn(&str) -> f64) -> String {
    if measure(text) <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    for keep in (0..chars.len()).rev() {
        let candidate: String = chars[..keep].iter().collect::<String>().trim_end().to_string() + "…";
        if measure(&candidate) <= max_w {
            return candidate;
        }
    }
    String::new()
}

/// Whether the window can do what the button does.
pub fn button_enabled(task: Option<&Task>, b: TitleButton) -> bool {
    task.is_some_and(|t| match b {
        TitleButton::Minimize => t.minimizable,
        TitleButton::Maximize => t.maximizable,
        TitleButton::Close => t.closable,
    })
}

pub fn button_action(b: TitleButton) -> TaskAction {
    match b {
        TitleButton::Minimize => TaskAction::ToggleMinimized,
        TitleButton::Maximize => TaskAction::ToggleMaximized,
        TitleButton::Close => TaskAction::Close,
    }
}

/// The icon a button shows: the maximise button becomes "restore" while the window is maximised.
pub fn button_icon(b: TitleButton, task: Option<&Task>) -> &'static str {
    match b {
        TitleButton::Minimize => "window-minimize-symbolic",
        TitleButton::Maximize if task.is_some_and(|t| t.is_maximized) => "window-restore-symbolic",
        TitleButton::Maximize => "window-maximize-symbolic",
        TitleButton::Close => "window-close-symbolic",
    }
}

/// A press released on the label (`button` 1 / 2 / 3, `n_press` the click count of the gesture): double click maximises or
/// restores, middle closes, nothing else.
pub fn label_click(button: u32, n_press: i32, task: Option<&Task>) -> Option<TaskAction> {
    let t = task?;
    match button {
        1 if n_press == 2 && t.maximizable => Some(TaskAction::ToggleMaximized),
        2 if t.closable => Some(TaskAction::Close),
        _ => None,
    }
}

/// The wheel (GTK's `dy`: negative = up) over the title: up maximises a window that is not maximised, down minimises one that is
/// not minimised.
pub fn label_wheel(dy: f64, task: Option<&Task>) -> Option<TaskAction> {
    let t = task?;
    if dy < 0.0 && t.maximizable && !t.is_maximized {
        Some(TaskAction::ToggleMaximized)
    } else if dy > 0.0 && t.minimizable && !t.is_minimized {
        Some(TaskAction::ToggleMinimized)
    } else {
        None
    }
}

/// The size of one button's cell on a panel `thickness` thick.
pub fn button_cell(thickness: f64) -> f64 {
    (thickness - 6.0).max(16.0)
}

/// What a title bar's view asks the task service for: every window (this screen's only for the buttons), ungrouped, no pins.
pub fn options_for(cfg: &TitleCfg, connector: &str) -> ViewOptions {
    ViewOptions {
        screen: connector.to_string(),
        filter_by_screen: cfg.this_screen_only,
        group_mode: GroupMode::None,
        ..ViewOptions::default()
    }
}

/// One title bar widget of a panel window.
pub struct TitleBar {
    def: Rc<PanelDef>,
    cfg: TitleCfg,
    view: TaskView,
}

impl TitleBar {
    /// None without a task service. `on_change` is called after the window list changed (the title may have).
    pub fn new(def: &Rc<PanelDef>, index: usize, cfg: &TitleCfg, connector: &str, on_change: Rc<dyn Fn()>) -> Option<TitleBar> {
        let view = TaskView::open(shared_source()?, &format!("title-{}-{index}", def.id), options_for(cfg, connector), on_change);
        Some(TitleBar { def: Rc::clone(def), cfg: cfg.clone(), view })
    }

    /// The window the widget acts on now (`pick_active` of its view).
    pub fn active(&self) -> Option<Task> {
        pick_active(&self.view.tasks()).cloned()
    }

    /// Which button lies `along` px into the slot (the buttons share it equally); None past them or on the label.
    pub fn button_at(&self, slot_len: f64, along: f64) -> Option<usize> {
        let n = self.cfg.button_list().len();
        if self.cfg.label || n == 0 || slot_len <= 0.0 || along < 0.0 || along >= slot_len {
            return None;
        }
        Some(((along / (slot_len / n as f64)) as usize).min(n - 1))
    }

    /// Draws the label or the buttons into `slot`; `hover` is the button under the pointer.
    pub fn draw(&self, cr: &Context, slot: &Slot, bar: &PanelBar, hover: Option<usize>, scale: f64) {
        let (x, y, w, h) = layout::rect(&self.def, slot);
        let r = Rect { x, y, w, h };
        let (pal, font) = (&bar.palette, bar.font());
        let task = self.active();
        if self.cfg.label {
            let Some(task) = task else { return };
            let size = (self.def.thickness - 12.0).max(12.0);
            let px = (size * scale).round() as i32;
            let icon = if !task.icon_name.is_empty() { bar.icons.get(&task.icon_name, px) } else { None }
                .or_else(|| if task.icon_path.is_empty() { None } else { bar.icons.get_file(&task.icon_path, px) });
            let mut text_x = r.x + 4.0;
            if let Some(p) = icon {
                blit(cr, &p, Rect { x: text_x, y: r.cy() - size / 2.0, w: size, h: size }, 1.0, scale);
                text_x += size + 6.0;
            }
            let font_px = 14.0;
            let text = elide(&label_text(&task), (r.x + r.w - text_x - 4.0).max(0.0), &|s| draw::measure_text_width(cr, s, &font, font_px));
            draw_text(cr, &text, text_x, r.cy() - font_px / 2.0 - 1.0, font_px, Align::Left, &font, pal.clock_text, 1.0);
            return;
        }
        let buttons = self.cfg.button_list();
        let cell = r.w / buttons.len().max(1) as f64;
        for (i, b) in buttons.iter().enumerate() {
            let cr_rect = Rect { x: r.x + i as f64 * cell, y: r.y, w: cell, h: r.h };
            let enabled = button_enabled(task.as_ref(), *b);
            if hover == Some(i) && enabled {
                draw_highlight(cr, cr_rect, Look::Hover, pal);
            }
            let size = (self.def.thickness - 14.0).max(12.0);
            if let Some(p) = bar.icons.get(button_icon(*b, task.as_ref()), (size * scale).round() as i32) {
                // a window-less or incapable button is drawn dim: the deactivated state
                cr.push_group();
                draw_tinted(cr, &p, cr_rect, size, pal.icon_ink, scale);
                let _ = cr.pop_group_to_source();
                let _ = cr.paint_with_alpha(if enabled { 1.0 } else { 0.35 });
            }
        }
    }

    /// A press released on the label (`n_press` the click count) or on button `button_index`.
    pub fn press(&self, button: u32, n_press: i32, button_index: Option<usize>) {
        let Some(task) = self.active() else { return };
        let action = match button_index {
            Some(i) if button == 1 => {
                let Some(b) = self.cfg.button_list().get(i).copied() else { return };
                button_enabled(Some(&task), b).then(|| button_action(b))
            }
            Some(_) => None,
            None if self.cfg.label => label_click(button, n_press, Some(&task)),
            None => None,
        };
        if let Some(action) = action {
            self.view.action(&task.id, action);
        }
    }

    /// The wheel over the label.
    pub fn wheel(&self, dy: f64) {
        if !self.cfg.label {
            return;
        }
        let Some(task) = self.active() else { return };
        if let Some(action) = label_wheel(dy, Some(&task)) {
            self.view.action(&task.id, action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(id: &str, active: bool) -> Task {
        Task {
            id: id.into(),
            is_window: true,
            is_active: active,
            closable: true,
            minimizable: true,
            maximizable: true,
            app_name: "Firefox".into(),
            title: "Docs - Firefox".into(),
            ..Task::default()
        }
    }

    #[test]
    fn the_active_window_is_the_first_active_window_row_never_a_group_or_launcher() {
        let group = Task { id: "g:x".into(), is_group: true, is_active: true, ..Task::default() };
        let launcher = Task { id: "l:x".into(), is_launcher: true, is_active: true, ..Task::default() };
        let rows = [group, launcher, win("w:1", false), win("w:2", true), win("w:3", true)];
        assert_eq!(pick_active(&rows).map(|t| t.id.as_str()), Some("w:2"));
        assert!(pick_active(&[win("w:1", false)]).is_none(), "nothing active: the deactivated state");
        assert!(pick_active(&[]).is_none());
    }

    #[test]
    fn the_label_is_the_generic_name_then_the_name_then_the_title() {
        let mut t = win("w:1", true);
        assert_eq!(label_text(&t), "Firefox");
        t.generic_name = "Web Browser".into();
        assert_eq!(label_text(&t), "Web Browser");
        t.generic_name.clear();
        t.app_name.clear();
        assert_eq!(label_text(&t), "Docs - Firefox");
    }

    #[test]
    fn a_long_label_is_cut_with_an_ellipsis_to_fit_and_a_short_one_is_kept() {
        let ten_px_a_char = |s: &str| s.chars().count() as f64 * 10.0;
        assert_eq!(elide("Web Browser", 200.0, &ten_px_a_char), "Web Browser");
        let cut = elide("Web Browser", 70.0, &ten_px_a_char);
        assert_eq!(cut, "Web Br…");
        assert!(ten_px_a_char(&cut) <= 70.0);
        assert_eq!(elide("Web Browser", 5.0, &ten_px_a_char), "", "not even the mark fits");
    }

    #[test]
    fn buttons_follow_what_the_window_can_do_and_the_maximise_button_turns_into_restore() {
        let mut t = win("w:1", true);
        assert!(button_enabled(Some(&t), TitleButton::Minimize));
        t.closable = false;
        assert!(!button_enabled(Some(&t), TitleButton::Close));
        assert!(!button_enabled(None, TitleButton::Maximize), "no window: all dim");
        assert_eq!(button_icon(TitleButton::Maximize, Some(&t)), "window-maximize-symbolic");
        t.is_maximized = true;
        assert_eq!(button_icon(TitleButton::Maximize, Some(&t)), "window-restore-symbolic");
        assert_eq!(button_action(TitleButton::Close), TaskAction::Close);
        let cfg = TitleCfg::buttons(true, true, true);
        assert_eq!(cfg.button_list(), [TitleButton::Minimize, TitleButton::Maximize, TitleButton::Close]);
        assert_eq!(TitleCfg::buttons(false, true, false).button_list(), [TitleButton::Maximize], "359's single maximise button");
        assert!(cfg.this_screen_only && !TitleCfg::label(440.0).this_screen_only);
    }

    #[test]
    fn the_title_answers_a_double_click_a_middle_click_and_the_wheel_as_the_applet_does() {
        let t = win("w:1", true);
        assert_eq!(label_click(1, 1, Some(&t)), None, "a single click does nothing");
        assert_eq!(label_click(1, 2, Some(&t)), Some(TaskAction::ToggleMaximized));
        assert_eq!(label_click(2, 1, Some(&t)), Some(TaskAction::Close));
        assert_eq!(label_click(3, 1, Some(&t)), None);
        assert_eq!(label_click(1, 2, None), None);
        assert_eq!(label_wheel(-1.0, Some(&t)), Some(TaskAction::ToggleMaximized), "up maximises");
        assert_eq!(label_wheel(1.0, Some(&t)), Some(TaskAction::ToggleMinimized), "down minimises");
        let maxed = Task { is_maximized: true, ..t.clone() };
        assert_eq!(label_wheel(-1.0, Some(&maxed)), None, "already maximised");
        let gone = Task { is_minimized: true, ..t };
        assert_eq!(label_wheel(1.0, Some(&gone)), None, "already minimised");
    }

    #[test]
    fn the_label_follows_every_screen_and_the_buttons_only_this_one() {
        let label = options_for(&TitleCfg::label(440.0), "eDP-1");
        let buttons = options_for(&TitleCfg::buttons(true, true, true), "eDP-1");
        assert!(!label.filter_by_screen && buttons.filter_by_screen);
        assert_eq!(label.group_mode, GroupMode::None);
        assert!(label.launchers.is_empty());
        assert_eq!(button_cell(30.0), 24.0, "473's 30 px panel: 24 px buttons");
    }
}
