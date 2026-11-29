//! Feature modules the HUD can host inside its own process, switched on and off at runtime. Each module also exists
//! as its own program (the fallback): the panel (panel/, `normandy-panel`) and, once converted, the tab bar.
//! A module that is off has no windows, timers or D-Bus names, so it costs (almost) no memory; its code is only paged
//! in when it runs. A module guards itself with its own D-Bus name, so the HUD's copy and the standalone program never
//! both run it.
//!
//!   gapplication action io.github.terminus_star.NormandyHud module "'shell on'"      (also: off, toggle)
//!
//! Which modules are on is remembered in ~/.config/normandy-shell/modules (one name per line) and restored at start.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gtk::{glib, Application};
use normandy_panel::PanelModule;

/// The modules the HUD knows, by the name used in the `module` action and the config file.
pub const NAMES: &[&str] = &["shell"];

#[derive(Debug, PartialEq)]
pub enum Command {
    On,
    Off,
    Toggle,
}

/// Parses the `module` action's text: "<name> on|off|toggle". None for anything else.
pub fn parse_command(text: &str) -> Option<(String, Command)> {
    let mut words = text.split_whitespace();
    let name = words.next()?.to_string();
    let command = match words.next()? {
        "on" => Command::On,
        "off" => Command::Off,
        "toggle" => Command::Toggle,
        _ => return None,
    };
    (NAMES.contains(&name.as_str()) && words.next().is_none()).then_some((name, command))
}

/// The remembered set, from the config file's lines (unknown names and blank lines ignored).
pub fn parse_enabled(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| NAMES.contains(l)).map(str::to_string).collect()
}

fn config_path() -> PathBuf {
    glib::user_config_dir().join("normandy-shell").join("modules")
}

#[derive(Default)]
pub struct Modules {
    shell: RefCell<Option<Rc<PanelModule>>>,
}

impl Modules {
    /// Starts the modules remembered as on.
    pub fn restore(&self, app: &Application) {
        let enabled = std::fs::read_to_string(config_path()).map(|t| parse_enabled(&t)).unwrap_or_default();
        for name in enabled {
            self.set(app, &name, true);
        }
    }

    pub fn command(&self, app: &Application, text: &str) {
        let Some((name, command)) = parse_command(text) else {
            eprintln!("normandy-hud: module: expected \"<{}> on|off|toggle\", got {text:?}", NAMES.join("|"));
            return;
        };
        let on = match command {
            Command::On => true,
            Command::Off => false,
            Command::Toggle => !self.is_on(&name),
        };
        self.set(app, &name, on);
        self.save();
    }

    fn is_on(&self, name: &str) -> bool {
        match name {
            "shell" => self.shell.borrow().is_some(),
            _ => false,
        }
    }

    fn set(&self, app: &Application, name: &str, on: bool) {
        match (name, on) {
            ("shell", true) if self.shell.borrow().is_none() => {
                *self.shell.borrow_mut() = Some(PanelModule::start(app));
            }
            ("shell", false) => {
                if let Some(m) = self.shell.borrow_mut().take() {
                    m.stop();
                }
            }
            _ => {}
        }
    }

    /// Stops every running module (the HUD is quitting): their names go back, so a fallback copy can take over.
    pub fn stop_all(&self) {
        if let Some(m) = self.shell.borrow_mut().take() {
            m.stop();
        }
    }

    fn save(&self) {
        let enabled: Vec<&str> = NAMES.iter().copied().filter(|n| self.is_on(n)).collect();
        let path = config_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(&path, enabled.join("\n") + "\n") {
            eprintln!("normandy-hud: could not save {}: {e}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_commands_are_parsed() {
        assert_eq!(parse_command("shell on"), Some(("shell".into(), Command::On)));
        assert_eq!(parse_command("shell toggle"), Some(("shell".into(), Command::Toggle)));
        assert_eq!(parse_command(" shell   off "), Some(("shell".into(), Command::Off)));
        assert_eq!(parse_command("shell"), None, "a command is required");
        assert_eq!(parse_command("dock on"), None, "unknown module");
        assert_eq!(parse_command("shell on now"), None, "nothing after the command");
    }

    #[test]
    fn the_remembered_set_ignores_unknown_lines() {
        assert_eq!(parse_enabled("shell\n\nold-module\n"), vec!["shell".to_string()]);
        assert!(parse_enabled("").is_empty());
    }
}
