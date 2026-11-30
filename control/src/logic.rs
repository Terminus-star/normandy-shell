//! The decisions of `normandy`, as pure functions (no process, file or D-Bus access), so they can be unit tested:
//! parsing the command line, recognising the components' processes, classifying the running setup, and choosing the
//! list of actions for a command from an observed state. `main.rs` observes the state and carries the actions out.

/// The four programs `normandy` controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Component {
    Hud,
    Panel,
    Tabbar,
    Host,
}

pub const ALL: [Component; 4] = [Component::Hud, Component::Panel, Component::Tabbar, Component::Host];
pub const STANDALONE: [Component; 3] = [Component::Hud, Component::Panel, Component::Tabbar];

impl Component {
    /// The name used on the command line.
    pub fn name(self) -> &'static str {
        match self {
            Component::Hud => "hud",
            Component::Panel => "panel",
            Component::Tabbar => "tabbar",
            Component::Host => "host",
        }
    }

    pub fn from_name(s: &str) -> Option<Component> {
        ALL.into_iter().find(|c| c.name() == s)
    }

    /// The file name of the release binary.
    pub fn binary(self) -> &'static str {
        match self {
            Component::Hud => "normandy-hud",
            Component::Panel => "normandy-panel",
            Component::Tabbar => "normandy-tabbar",
            Component::Host => "normandy-host",
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Component::Hud => "normandy-hud.service",
            Component::Panel => "normandy-panel.service",
            Component::Tabbar => "normandy-tabbar.service",
            Component::Host => "normandy-host.service",
        }
    }

    /// The D-Bus name the program takes at start, so that a second copy quits. The host owns the HUD's app id
    /// (and, as long as nothing else holds them, the three guard names of the standalone programs).
    pub fn guard_name(self) -> &'static str {
        match self {
            Component::Hud => "io.github.terminus_star.NormandyHudService",
            Component::Panel => "io.github.terminus_star.NormandyPanelService",
            Component::Tabbar => "io.github.terminus_star.NormandyTabbarService",
            Component::Host => "io.github.terminus_star.NormandyHud",
        }
    }

    pub fn is_standalone(self) -> bool {
        self != Component::Host
    }

    fn index(self) -> usize {
        ALL.iter().position(|c| *c == self).unwrap()
    }
}

pub const STANDALONE_TARGET: &str = "normandy-standalone.target";

/// Which setup a process list amounts to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setup {
    Standalone,
    Host,
    /// The host and at least one standalone program at once (the standalone ones hold the names, so the host's
    /// modules are off). Happens after a manual start; `mode` repairs it.
    Mixed,
    None,
}

impl Setup {
    pub fn name(self) -> &'static str {
        match self {
            Setup::Standalone => "standalone",
            Setup::Host => "host",
            Setup::Mixed => "mixed",
            Setup::None => "none",
        }
    }
}

/// The PIDs found for each component (empty = not running).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Observed {
    pids: [Vec<u32>; 4],
}

impl Observed {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, c: Component, pid: u32) {
        self.pids[c.index()].push(pid);
    }

    pub fn pids(&self, c: Component) -> &[u32] {
        &self.pids[c.index()]
    }

    pub fn running(&self, c: Component) -> bool {
        !self.pids(c).is_empty()
    }

    pub fn any_standalone(&self) -> bool {
        STANDALONE.iter().any(|c| self.running(*c))
    }

    pub fn setup(&self) -> Setup {
        match (self.running(Component::Host), self.any_standalone()) {
            (false, false) => Setup::None,
            (false, true) => Setup::Standalone,
            (true, false) => Setup::Host,
            (true, true) => Setup::Mixed,
        }
    }
}

/// Which component a process is, from its executable path: the file name must be EXACTLY a component's binary
/// (`normandy-hud` must not match `normandy-host`, nor `normandy-hud-toggle.sh`), and it must sit in a `release`
/// folder (the Cargo workspace's `target/release`) or in /usr/bin (the normandy-shell package). A rebuilt binary
/// shows up in /proc as "<path> (deleted)"; that suffix is ignored (the old copy still runs).
pub fn match_exe(exe: &str) -> Option<Component> {
    let exe = exe.strip_suffix(" (deleted)").unwrap_or(exe);
    let (dir, file) = exe.rsplit_once('/')?;
    if !(dir == "release" || dir.ends_with("/release") || dir == "/usr/bin") {
        return None;
    }
    ALL.into_iter().find(|c| c.binary() == file)
}

/// What the user asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeArg {
    Standalone,
    Host,
    Toggle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Start,
    Stop,
    Restart,
}

/// `normandy notify status|on|off`: the notification takeover tools (plan-notifications section 11, step S8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyVerb {
    Status,
    On,
    Off,
}

/// Which server `notify on` switches to (owner's decision 2026-11-30: the Plasma engine is the default route).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// `normandy-menu --notify-engine --notify-takeover` (libnotificationmanager) with `normandy-notify --backend plasma` in front.
    Plasma,
    /// The all-Rust server: `normandy-notify --backend rust --takeover` (the earlier S8 route, kept).
    Rust,
}

/// The flags after `notify on|off|status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotifyOpts {
    pub route: Route,
    /// Print what would be done, step by step; touch nothing.
    pub dry_run: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    Status,
    Mode(ModeArg),
    Component(Verb, Component),
    Notify(NotifyVerb, NotifyOpts),
    /// `wallpaper status|on|off [--dry-run]`: the verb and whether it is a dry run.
    Wallpaper(NotifyVerb, bool),
    /// `desktop status|on|off [--dry-run]`: the desktop-icon layer (normandy-desktop.service).
    Desktop(NotifyVerb, bool),
    /// `shell status|on|off [--dry-run]`: Plasma's shell out, ours in (docs/plan-shell-switch.md).
    Shell(NotifyVerb, bool),
}

pub const USAGE: &str = "\
normandy - see and switch the Normandy desktop components

usage:
  normandy status                          which setup runs, and each component's state
  normandy mode standalone|host|toggle     switch setup (toggle: to the one that is not running;
                                           nothing running -> standalone)
  normandy start|stop|restart <component>  component: hud, panel, tabbar (standalone) or host (all in one)
  normandy notify status|on|off [--rust] [--dry-run]
                                           notifications: who owns them, or switch to Normandy's server (on: the
                                           Plasma engine in normandy-menu by default, --rust for the all-Rust one)
                                           and back to Plasma's (off); --dry-run only prints the steps;
                                           see control/README.md
  normandy wallpaper status|on|off [--dry-run]
                                           the mpvpaper wallpaper (normandy-wallpaper.service): start, stop or show it;
                                           see wallpaper/README.md
  normandy desktop status|on|off [--dry-run]
                                           the desktop icons (normandy-desktop.service): start, stop or show them;
                                           `on` refuses while plasmashell draws the desktop; see desktop/README.md
  normandy shell status|on|off [--dry-run] the whole switch: plasmashell out, ours in (menu with the notification engine,
                                           OSD host and keys, notifications, panel, desktop, wallpaper, launcher), or the
                                           way back; any failure rolls back; see docs/plan-shell-switch.md
  normandy help                            this text

With the systemd units installed (systemd/README.md) systemd does the work; otherwise the programs from the
folder of this binary (target/release, or /usr/bin from the package) are stopped (SIGTERM) and started directly.";

/// Parses the arguments after the program name. `Err` carries a message for the user.
pub fn parse_args(args: &[String]) -> Result<Command, String> {
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    match a.as_slice() {
        [] | ["help"] | ["-h"] | ["--help"] => Ok(Command::Help),
        ["status"] => Ok(Command::Status),
        ["mode", m] => match *m {
            "standalone" => Ok(Command::Mode(ModeArg::Standalone)),
            "host" => Ok(Command::Mode(ModeArg::Host)),
            "toggle" => Ok(Command::Mode(ModeArg::Toggle)),
            other => Err(format!("unknown mode '{other}' (standalone, host or toggle)")),
        },
        ["mode"] => Err("mode needs an argument: standalone, host or toggle".into()),
        [verb @ ("start" | "stop" | "restart"), comp] => {
            let verb = match *verb {
                "start" => Verb::Start,
                "stop" => Verb::Stop,
                _ => Verb::Restart,
            };
            match Component::from_name(comp) {
                Some(c) => Ok(Command::Component(verb, c)),
                None => Err(format!("unknown component '{comp}' (hud, panel, tabbar or host)")),
            }
        }
        [verb @ ("start" | "stop" | "restart")] => Err(format!("{verb} needs a component: hud, panel, tabbar or host")),
        ["notify", v, flags @ ..] => {
            let mut opts = NotifyOpts { route: Route::Plasma, dry_run: false };
            for f in flags {
                match *f {
                    "--rust" => opts.route = Route::Rust,
                    "--plasma" => opts.route = Route::Plasma,
                    "--dry-run" => opts.dry_run = true,
                    other => return Err(format!("unknown notify option '{other}' (--rust, --plasma or --dry-run)")),
                }
            }
            match *v {
                "status" => Ok(Command::Notify(NotifyVerb::Status, opts)),
                "on" => Ok(Command::Notify(NotifyVerb::On, opts)),
                "off" => Ok(Command::Notify(NotifyVerb::Off, opts)),
                other => Err(format!("unknown notify command '{other}' (status, on or off)")),
            }
        }
        ["notify"] => Err("notify needs an argument: status, on or off".into()),
        ["wallpaper", v, flags @ ..] => {
            let dry_run = match flags {
                [] => false,
                ["--dry-run"] => true,
                [other, ..] => return Err(format!("unknown wallpaper option '{other}' (--dry-run)")),
            };
            match *v {
                "status" => Ok(Command::Wallpaper(NotifyVerb::Status, dry_run)),
                "on" => Ok(Command::Wallpaper(NotifyVerb::On, dry_run)),
                "off" => Ok(Command::Wallpaper(NotifyVerb::Off, dry_run)),
                other => Err(format!("unknown wallpaper command '{other}' (status, on or off)")),
            }
        }
        ["wallpaper"] => Err("wallpaper needs an argument: status, on or off".into()),
        ["desktop", v, flags @ ..] => parse_verb_flags("desktop", v, flags).map(|(v, d)| Command::Desktop(v, d)),
        ["desktop"] => Err("desktop needs an argument: status, on or off".into()),
        ["shell", v, flags @ ..] => parse_verb_flags("shell", v, flags).map(|(v, d)| Command::Shell(v, d)),
        ["shell"] => Err("shell needs an argument: status, on or off".into()),
        [other, ..] => Err(format!("unknown command '{other}'")),
    }
}

/// What to do about the setup: the setup that `toggle` switches to. Nothing running, or a mixed state, -> standalone.
pub fn resolve_toggle(current: Setup) -> Setup {
    match current {
        Setup::Standalone => Setup::Host,
        Setup::Host | Setup::None | Setup::Mixed => Setup::Standalone,
    }
}

/// One step of a plan. `main.rs` carries them out in order and stops at the first failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Tell the user something (also used when there is nothing to do).
    Say(String),
    /// `systemctl --user <verb> <unit>`.
    Systemctl { verb: &'static str, unit: &'static str },
    /// SIGTERM to every process of these components.
    Terminate(Vec<Component>),
    /// Poll (up to 5 s) until these components' processes are gone and their guard names are released.
    WaitReleased(Vec<Component>),
    /// Start these programs detached, then check (up to 5 s) that they took their names.
    Spawn(Vec<Component>),
}

fn say(s: &str) -> Vec<Action> {
    vec![Action::Say(s.to_string())]
}

/// Actions for `normandy mode <target>`. `units` = the systemd units are installed.
pub fn plan_mode(target: ModeArg, st: &Observed, units: bool) -> Vec<Action> {
    let target = match target {
        ModeArg::Toggle => match resolve_toggle(st.setup()) {
            Setup::Host => ModeArg::Host,
            _ => ModeArg::Standalone,
        },
        t => t,
    };
    let setup = st.setup();
    match target {
        ModeArg::Standalone => {
            let missing: Vec<Component> = STANDALONE.iter().copied().filter(|c| !st.running(*c)).collect();
            if setup == Setup::Standalone && missing.is_empty() {
                return say("already standalone: hud, panel and tabbar run");
            }
            if units {
                return vec![Action::Systemctl { verb: "start", unit: STANDALONE_TARGET }];
            }
            let mut plan = Vec::new();
            if st.running(Component::Host) {
                plan.push(Action::Terminate(vec![Component::Host]));
                plan.push(Action::WaitReleased(vec![Component::Host]));
            }
            if !missing.is_empty() {
                plan.push(Action::Spawn(missing));
            }
            plan
        }
        ModeArg::Host => {
            if setup == Setup::Host {
                return say("already host: normandy-host runs");
            }
            if units {
                return vec![Action::Systemctl { verb: "start", unit: Component::Host.unit() }];
            }
            // Mixed: the host's modules are off (the standalone programs hold the names), so it is restarted too.
            let mut stop: Vec<Component> = STANDALONE.iter().copied().filter(|c| st.running(*c)).collect();
            if setup == Setup::Mixed {
                stop.push(Component::Host);
            }
            let mut plan = Vec::new();
            if !stop.is_empty() {
                plan.push(Action::Terminate(stop.clone()));
                plan.push(Action::WaitReleased(stop));
            }
            plan.push(Action::Spawn(vec![Component::Host]));
            plan
        }
        ModeArg::Toggle => unreachable!("resolved above"),
    }
}

/// Actions for `normandy start|stop|restart <component>`.
pub fn plan_component(verb: Verb, c: Component, st: &Observed, units: bool) -> Vec<Action> {
    let host_runs = st.running(Component::Host);
    let stop_direct = |list: Vec<Component>| vec![Action::Terminate(list.clone()), Action::WaitReleased(list)];
    if c.is_standalone() {
        let name = c.name();
        match verb {
            Verb::Start if st.running(c) => say(&format!("{name} already runs")),
            Verb::Start if host_runs => say(&format!(
                "the host already runs the {name} (its guard name is taken); not starting a second copy. \
                 Use 'normandy mode standalone' to switch."
            )),
            Verb::Start if units => vec![Action::Systemctl { verb: "start", unit: c.unit() }],
            Verb::Start => vec![Action::Spawn(vec![c])],
            Verb::Stop if !st.running(c) && host_runs => {
                say(&format!("the {name} is not a separate program here, the host runs it; use 'normandy stop host'"))
            }
            Verb::Stop if !st.running(c) => say(&format!("{name} is not running")),
            Verb::Stop if units => vec![Action::Systemctl { verb: "stop", unit: c.unit() }],
            Verb::Stop => stop_direct(vec![c]),
            Verb::Restart if !st.running(c) && host_runs => {
                say(&format!("the {name} runs inside the host; use 'normandy restart host'"))
            }
            Verb::Restart if units => vec![Action::Systemctl { verb: "restart", unit: c.unit() }],
            Verb::Restart => {
                let mut plan = Vec::new();
                if st.running(c) {
                    plan.extend(stop_direct(vec![c]));
                }
                plan.push(Action::Spawn(vec![c]));
                plan
            }
        }
    } else {
        match verb {
            // Starting the host while standalone programs run is a switch.
            Verb::Start | Verb::Restart if st.any_standalone() => plan_mode(ModeArg::Host, st, units),
            Verb::Start if host_runs => say("host already runs"),
            Verb::Start if units => vec![Action::Systemctl { verb: "start", unit: c.unit() }],
            Verb::Start => vec![Action::Spawn(vec![c])],
            Verb::Stop if !host_runs => say("host is not running"),
            Verb::Stop if units => vec![Action::Systemctl { verb: "stop", unit: c.unit() }],
            Verb::Stop => stop_direct(vec![c]),
            Verb::Restart if units => vec![Action::Systemctl { verb: "restart", unit: c.unit() }],
            Verb::Restart => {
                let mut plan = Vec::new();
                if host_runs {
                    plan.extend(stop_direct(vec![c]));
                }
                plan.push(Action::Spawn(vec![c]));
                plan
            }
        }
    }
}

/// The notification server's unit (installed, deliberately not enabled; systemd/README.md).
pub const NOTIFY_UNIT: &str = "normandy-notify.service";
/// The plasma route's two units (systemd/): the engine (`normandy-menu --notify-engine --notify-takeover`) and the frontend
/// in front of it (`normandy-notify --backend plasma`, which stops with the engine).
pub const ENGINE_UNIT: &str = "normandy-notify-engine.service";
pub const FRONTEND_UNIT: &str = "normandy-notify-frontend.service";
/// Plasma's shell unit: it registers the notification names once, at start (plan-notifications 8.1 F2).
/// The wallpaper's user unit (systemd/normandy-wallpaper.service): it runs `normandy-wallpaper run`.
pub const WALLPAPER_UNIT: &str = "normandy-wallpaper.service";
pub const PLASMA_UNIT: &str = "plasma-plasmashell.service";
pub const FDO_NAME: &str = "org.freedesktop.Notifications";

/// What `--takeover` takes over (plan-notifications 8.1/8.3, S6): our server must own all three when `on` is done.
pub const TAKEN_NAMES: [&str; 3] = [FDO_NAME, "org.kde.JobViewServer", "org.kde.kuiserver"];

/// The names `notify status` reports: the four plasmashell owns today, plus the guard name of our server (S8).
pub const REPORTED_NAMES: [&str; 8] = [
    FDO_NAME,
    "org.kde.JobViewServer",
    "org.kde.kuiserver",
    "org.freedesktop.impl.portal.desktop.plasmanotify",
    "io.github.terminus_star.NormandyNotifyService",
    // the plasma route: the engine, the bell's control name (the frontend) and our portal backend
    ENGINE_NAME,
    CONTROL_NAME,
    PORTAL_NAME,
];
/// The plasma route's own names (menu/dbus/io.github.terminus_star.NormandyNotifications.xml, notify/dbus/io.github.terminus_star.NormandyNotify.xml,
/// notify/src/portal.rs).
pub const ENGINE_NAME: &str = "io.github.terminus_star.NormandyNotifications";
pub const CONTROL_NAME: &str = "io.github.terminus_star.NormandyNotify";
pub const PORTAL_NAME: &str = "org.freedesktop.impl.portal.desktop.normandy";

/// The waits' poll interval, and their limits (plan-notifications section 11). plasmashell once needed 40 s to quit
/// on this machine (its unit's TimeoutSec=40), hence the generous first one.
pub const NOTIFY_POLL_MS: u64 = 100;
pub const FREE_TIMEOUT_MS: u64 = 45_000;
pub const TAKEN_TIMEOUT_MS: u64 = 10_000;
pub const PLASMA_TIMEOUT_MS: u64 = 20_000;

/// Why `notify on` refuses to start, in the order the brief checks them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyRefusal {
    KioJob,
    UnitNotInstalled,
    /// The plasma route needs both of its units.
    UnitsNotInstalled,
}

impl NotifyRefusal {
    pub fn message(self) -> String {
        match self {
            NotifyRefusal::KioJob => "a KIO job is running; wait for the file copy to finish (its progress card \
                                      would be lost while the servers switch)"
                .into(),
            NotifyRefusal::UnitNotInstalled => {
                format!("{NOTIFY_UNIT} is not installed; run the install command in systemd/README.md first")
            }
            NotifyRefusal::UnitsNotInstalled => {
                format!("{ENGINE_UNIT} and {FRONTEND_UNIT} are not both installed; run the install command in systemd/README.md first")
            }
        }
    }
}

/// One step of a `notify on` / `notify off` sequence, carried out in order by main.rs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyStep {
    StopPlasmashell,
    /// Poll until nobody owns `org.freedesktop.Notifications` (up to `FREE_TIMEOUT_MS`).
    WaitNotificationsFree,
    StartNotifier,
    /// Poll until `normandy-notify` owns all of `TAKEN_NAMES` (up to `TAKEN_TIMEOUT_MS`).
    WaitNotifierNames,
    StopNotifier,
    RestartPlasmashell,
    /// Poll until plasmashell owns `org.freedesktop.Notifications` again (up to `PLASMA_TIMEOUT_MS`).
    WaitPlasmaNotifications,
    // ---- the plasma route (S8 for the engine in normandy-menu)
    /// A plain `normandy-menu` (the one the owner runs) holds `io.github.terminus_star.NormandyMenu`: stop it, the engine's replaces it.
    StopPlainMenu,
    StartEngine,
    /// Poll until a normandy-menu process owns all of `TAKEN_NAMES` and `ENGINE_NAME` (up to `TAKEN_TIMEOUT_MS`).
    WaitEngineNames,
    StartFrontend,
    /// Poll until a normandy-notify process owns `CONTROL_NAME` and `PORTAL_NAME` (up to `TAKEN_TIMEOUT_MS`).
    WaitFrontendNames,
    /// Stop everything of ours: the engine unit (the frontend's `Requires=` takes it down too), the frontend unit and the Rust
    /// route's unit. A failed stop does not skip the others (plasmashell must not restart against a live engine); the first
    /// error is reported.
    StopOurs,
    /// After `off`: a plain normandy-menu again (the panel, the tab bar and the launcher use its keys and task services).
    StartPlainMenu,
}

/// What a step does, in words (`--dry-run` prints these; nothing is executed).
pub fn describe_step(step: NotifyStep) -> String {
    match step {
        NotifyStep::StopPlasmashell => format!("systemctl --user stop {PLASMA_UNIT}  (frees the notification, job and kuiserver names)"),
        NotifyStep::WaitNotificationsFree => format!("wait up to {} s until nobody owns {FDO_NAME}", FREE_TIMEOUT_MS / 1000),
        NotifyStep::StartNotifier => format!("systemctl --user start {NOTIFY_UNIT}"),
        NotifyStep::WaitNotifierNames => format!("wait up to {} s until normandy-notify owns {}", TAKEN_TIMEOUT_MS / 1000, TAKEN_NAMES.join(", ")),
        NotifyStep::StopNotifier => format!("systemctl --user stop {NOTIFY_UNIT}"),
        NotifyStep::RestartPlasmashell => format!("systemctl --user restart {PLASMA_UNIT}  (it registers its names only at start)"),
        NotifyStep::WaitPlasmaNotifications => format!("wait up to {} s until plasmashell owns {FDO_NAME} again", PLASMA_TIMEOUT_MS / 1000),
        NotifyStep::StopPlainMenu => "stop the plain normandy-menu (SIGTERM; one without --notify-engine) and wait for io.github.terminus_star.NormandyMenu to be free".into(),
        NotifyStep::StartEngine => format!("systemctl --user start {ENGINE_UNIT}  (normandy-menu --notify-engine --notify-takeover)"),
        NotifyStep::WaitEngineNames => format!("wait up to {} s until normandy-menu owns {}, {ENGINE_NAME}", TAKEN_TIMEOUT_MS / 1000, TAKEN_NAMES.join(", ")),
        NotifyStep::StartFrontend => format!("systemctl --user start {FRONTEND_UNIT}  (normandy-notify --backend plasma)"),
        NotifyStep::WaitFrontendNames => format!("wait up to {} s until normandy-notify owns {CONTROL_NAME} and {PORTAL_NAME}", TAKEN_TIMEOUT_MS / 1000),
        NotifyStep::StopOurs => format!("systemctl --user stop {ENGINE_UNIT}, {FRONTEND_UNIT} and {NOTIFY_UNIT} (each one, whatever the others did)"),
        NotifyStep::StartPlainMenu => "start a plain normandy-menu again (detached, from menu/build)".into(),
    }
}

/// The actions for `notify on` (plan-notifications section 11): refuse first, then stop Plasma, let go of the name,
/// start ours, and wait for it. Starting plasmashell again is NOT a step here: it must happen even when a step above
/// fails, so `run_notify_steps` runs it through `finish_with_restart`.
pub fn plan_notify_on(kio_busy: Option<bool>, unit_installed: bool) -> Result<Vec<NotifyStep>, NotifyRefusal> {
    if kio_busy == Some(true) {
        return Err(NotifyRefusal::KioJob);
    }
    if !unit_installed {
        return Err(NotifyRefusal::UnitNotInstalled);
    }
    Ok(vec![
        NotifyStep::StopPlasmashell,
        NotifyStep::WaitNotificationsFree,
        NotifyStep::StartNotifier,
        NotifyStep::WaitNotifierNames,
    ])
}

/// The plasma route's `notify on`: the same refusals, then Plasma out, the engine in (replacing the plain normandy-menu),
/// our frontend; plasmashell comes back last (through `run_notify_steps`, also after a failure).
pub fn plan_plasma_on(kio_busy: Option<bool>, units_installed: bool) -> Result<Vec<NotifyStep>, NotifyRefusal> {
    if kio_busy == Some(true) {
        return Err(NotifyRefusal::KioJob);
    }
    if !units_installed {
        return Err(NotifyRefusal::UnitsNotInstalled);
    }
    Ok(vec![
        NotifyStep::StopPlasmashell,
        NotifyStep::WaitNotificationsFree,
        NotifyStep::StopPlainMenu,
        NotifyStep::StartEngine,
        NotifyStep::WaitEngineNames,
        NotifyStep::StartFrontend,
        NotifyStep::WaitFrontendNames,
    ])
}

/// The plasma route's `notify off`: everything of ours stops (one step, no stop skips another), plasmashell restarts (it only
/// registers its names at start), a plain normandy-menu is started again for the panel and the tab bar (before the wait: a slow
/// plasmashell must not leave the panel without it), then the wait.
pub fn plan_plasma_off() -> Vec<NotifyStep> {
    vec![NotifyStep::StopOurs, NotifyStep::RestartPlasmashell, NotifyStep::StartPlainMenu, NotifyStep::WaitPlasmaNotifications]
}

/// The actions for `notify off`: stop ours, then restart plasmashell (it only registers its names at start).
pub fn plan_notify_off() -> Vec<NotifyStep> {
    vec![NotifyStep::StopNotifier, NotifyStep::RestartPlasmashell, NotifyStep::WaitPlasmaNotifications]
}

/// The always-restart rule: run the `restart` step whatever the rest of the sequence did, and report both failures.
/// main.rs wraps the steps in this, so plasmashell comes back even when the takeover half failed.
pub fn finish_with_restart(
    steps: Result<(), String>,
    restart: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let restarted = restart();
    match (steps, restarted) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(e), Ok(())) => Err(format!("{e} (plasmashell was started again anyway)")),
        (Ok(()), Err(e)) => Err(format!("could not start plasmashell after the switch: {e}")),
        (Err(e), Err(r)) => Err(format!("{e}; and plasmashell could not be started again: {r}")),
    }
}

/// Runs a `notify on` / `notify off` sequence, with the restart in the right place even on failure (pure, so the rule
/// is testable without touching a unit). Steps before `RestartPlasmashell` (all of them when the sequence has none)
/// run first; the restart then always runs; the steps after it run only when everything before succeeded.
pub fn run_notify_steps(
    steps: &[NotifyStep],
    mut run: impl FnMut(NotifyStep) -> Result<(), String>,
    mut restart: impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    let split = steps.iter().position(|s| *s == NotifyStep::RestartPlasmashell).unwrap_or(steps.len());
    let mut outcome = Ok(());
    for step in &steps[..split] {
        if let Err(e) = run(*step) {
            outcome = Err(e);
            break;
        }
    }
    let outcome = finish_with_restart(outcome, &mut restart);
    if outcome.is_err() {
        return outcome;
    }
    for step in &steps[split..] {
        if *step != NotifyStep::RestartPlasmashell {
            run(*step)?;
        }
    }
    Ok(())
}

/// A polling loop's decision, kept pure so the boundaries are testable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Poll {
    Done,
    Wait,
    TimedOut,
}

/// `done` is checked first: a condition that comes true exactly at the limit counts as done, not as a timeout.
pub fn poll_verdict(done: bool, elapsed_ms: u64, timeout_ms: u64) -> Poll {
    if done {
        Poll::Done
    } else if elapsed_ms >= timeout_ms {
        Poll::TimedOut
    } else {
        Poll::Wait
    }
}

/// True when every name is held by the expected process. An empty list is not "all owned".
pub fn all_owned(checks: &[bool]) -> bool {
    !checks.is_empty() && checks.iter().all(|owned| *owned)
}

/// `systemctl --user show -p LoadState,ActiveState,UnitFileState <unit>`: (installed state, active state, file state).
pub fn parse_unit_states(out: &str) -> (Option<String>, Option<String>, Option<String>) {
    let mut load = None;
    let mut active = None;
    let mut file_state = None;
    for l in out.lines() {
        if let Some(v) = l.strip_prefix("LoadState=") {
            load = Some(v.trim().to_string());
        } else if let Some(v) = l.strip_prefix("ActiveState=") {
            active = Some(v.trim().to_string());
        } else if let Some(v) = l.strip_prefix("UnitFileState=") {
            file_state = Some(v.trim().to_string());
        }
    }
    (load, active, file_state)
}

/// The `notify status` unit line: installed / active / enabled, as the brief asks.
pub fn describe_unit(load: Option<&str>, active: Option<&str>, file_state: Option<&str>) -> String {
    let installed = match load {
        Some("not-found") => "no",
        Some(_) => "yes",
        None => "?",
    };
    let active = match active {
        Some("active") => "yes",
        Some(_) => "no",
        None => "?",
    };
    let enabled = match file_state {
        None => "?".to_string(),
        Some("enabled") | Some("enabled-runtime") => "yes".to_string(),
        Some("") => "no".to_string(),
        Some(other) => format!("no ({other})"),
    };
    format!("installed {installed}, active {active}, enabled {enabled}")
}

/// A name's owner for `notify status`.
pub fn describe_owner(pid: Option<u32>, process: &str) -> String {
    match pid {
        Some(pid) => format!("pid {pid} ({process})"),
        None => "no owner".into(),
    }
}

/// `ListQueuedOwners` prints the current owner first, so a lone `:1.9` is normal, not a second owner.
pub fn describe_queued(owners: &[String]) -> String {
    if owners.is_empty() {
        "queued owners: none".into()
    } else {
        format!("queued owners: {}", owners.join(", "))
    }
}

/// `gdbus call ... GetConnectionUnixProcessID ...` prints `(uint32 2809,)`.
pub fn parse_gdbus_u32(out: &str) -> Option<u32> {
    out.trim().strip_prefix("(uint32 ")?.strip_suffix(",)")?.trim().parse().ok()
}

/// `gdbus call ... ListQueuedOwners ...` prints `([':1.9', ':1.10'],)`; `(@as [],)` is empty.
pub fn parse_gdbus_strings(out: &str) -> Vec<String> {
    out.split('\'').skip(1).step_by(2).map(str::to_string).collect()
}

/// Private memory in kB from /proc/<pid>/smaps_rollup: Private_Clean + Private_Dirty.
pub fn parse_private_kb(smaps_rollup: &str) -> u64 {
    smaps_rollup
        .lines()
        .filter_map(|l| {
            let (key, rest) = l.split_once(':')?;
            if key != "Private_Clean" && key != "Private_Dirty" {
                return None;
            }
            rest.split_whitespace().next()?.parse::<u64>().ok()
        })
        .sum()
}

/// `busctl ... GetConnectionUnixProcessID s <name>` prints "u 1234".
pub fn parse_busctl_pid(out: &str) -> Option<u32> {
    let mut it = out.split_whitespace();
    if it.next()? != "u" {
        return None;
    }
    it.next()?.parse().ok()
}

/// `busctl ... NameHasOwner s <name>` prints "b true" or "b false".
pub fn parse_busctl_bool(out: &str) -> Option<bool> {
    let mut it = out.split_whitespace();
    if it.next()? != "b" {
        return None;
    }
    match it.next()? {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// `systemctl --user show -p ActiveState,NRestarts <unit>`: (state, restarts).
pub fn parse_unit_show(out: &str) -> (Option<String>, Option<u32>) {
    let mut state = None;
    let mut restarts = None;
    for l in out.lines() {
        if let Some(v) = l.strip_prefix("ActiveState=") {
            state = Some(v.trim().to_string());
        } else if let Some(v) = l.strip_prefix("NRestarts=") {
            restarts = v.trim().parse().ok();
        }
    }
    (state, restarts)
}

// ---------------------------------------------------------------- desktop and shell switch (docs/plan-shell-switch.md)

/// The desktop-icon layer's unit (systemd/normandy-desktop.service) and its guard name.
pub const DESKTOP_UNIT: &str = "normandy-desktop.service";
pub const DESKTOP_NAME: &str = "io.github.terminus_star.NormandyDesktopService";
/// `normandy-menu` with the notification engine, the OSD host and the keys agent's flags (clipboard, shortcuts).
pub const SHELL_MENU_UNIT: &str = "normandy-shell-menu.service";
/// `normandy-panel` with its shell-mode flags (shortcuts); it replaces the plain `normandy-panel.service`.
pub const SHELL_PANEL_UNIT: &str = "normandy-shell-panel.service";
/// The launcher is D-Bus activated (no unit): started through this name when nobody owns it.
pub const LAUNCHER_NAME: &str = "io.github.terminus_star.NormandyLauncher";
pub const PLASMA_NAME: &str = "org.kde.plasmashell";
/// Plasma's tray host registers `org.kde.StatusNotifierHost-<pid>-<n>`: matched by prefix.
pub const SNI_HOST_PREFIX: &str = "org.kde.StatusNotifierHost-";

/// The bus names plasmashell may hold that ours must be able to take (the brief's five, plus the job, kuiserver and portal ones).
pub const SHELL_NAMES: [&str; 7] = [
    PLASMA_NAME,
    FDO_NAME,
    "org.kde.JobViewServer",
    "org.kde.kuiserver",
    "org.freedesktop.impl.portal.desktop.plasmanotify",
    "org.kde.klipper",
    "com.canonical.Unity",
];

/// A name `shell on` waits to see freed when plasmashell held it: `SHELL_NAMES` and the tray hosts.
pub fn is_plasma_name(name: &str) -> bool {
    SHELL_NAMES.contains(&name) || name.starts_with(SNI_HOST_PREFIX)
}

/// `[General] enabled` of desktop.conf, as desktop/src/settings.rs reads it: `on` (or `true`), `test`, anything else `off`.
pub fn parse_desktop_enabled(conf: &str) -> &'static str {
    let mut in_general = false;
    for line in conf.lines() {
        let line = line.trim();
        if let Some(group) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            in_general = group == "General";
        } else if in_general {
            if let Some(v) = line.strip_prefix("enabled").and_then(|r| r.trim_start().strip_prefix('=')) {
                return match v.trim() {
                    "on" | "true" => "on",
                    "test" => "test",
                    _ => "off",
                };
            }
        }
    }
    "off"
}

/// Why `desktop on` refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopRefusal {
    UnitNotInstalled,
    /// desktop.conf says `enabled = off`: the program would quit at once.
    ConfOff,
    /// `enabled = on` while plasmashell runs: two sets of icons, and Plasma's input region on top. `shell on` does it in order.
    PlasmaDrawsDesktop,
}

impl DesktopRefusal {
    pub fn message(self) -> String {
        match self {
            DesktopRefusal::UnitNotInstalled => format!("{DESKTOP_UNIT} is not installed; run the install command in systemd/README.md first"),
            DesktopRefusal::ConfOff => "~/.config/normandy-shell/desktop.conf has enabled = off (or no [General] enabled): set `enabled = on` (the real ~/Desktop) or `test` first; see desktop/README.md".into(),
            DesktopRefusal::PlasmaDrawsDesktop => format!("{PLASMA_UNIT} is running and draws the desktop: the icons would be doubled. Use `normandy shell on`, which stops plasmashell first and starts the desktop in order"),
        }
    }
}

/// `desktop on`: refuse, or go. In `test` mode (a scratch folder) plasmashell may run: that is the development set-up.
pub fn plan_desktop_on(unit_installed: bool, plasma_active: bool, conf_enabled: &str) -> Result<(), DesktopRefusal> {
    if !unit_installed {
        Err(DesktopRefusal::UnitNotInstalled)
    } else if conf_enabled == "off" {
        Err(DesktopRefusal::ConfOff)
    } else if conf_enabled == "on" && plasma_active {
        Err(DesktopRefusal::PlasmaDrawsDesktop)
    } else {
        Ok(())
    }
}

/// `<command> status|on|off [--dry-run]`: the verb and whether it is a dry run.
pub fn parse_verb_flags(command: &str, verb: &str, flags: &[&str]) -> Result<(NotifyVerb, bool), String> {
    let dry_run = match flags {
        [] => false,
        ["--dry-run"] => true,
        [other, ..] => return Err(format!("unknown {command} option '{other}' (--dry-run)")),
    };
    match verb {
        "status" => Ok((NotifyVerb::Status, dry_run)),
        "on" => Ok((NotifyVerb::On, dry_run)),
        "off" => Ok((NotifyVerb::Off, dry_run)),
        other => Err(format!("unknown {command} command '{other}' (status, on or off)")),
    }
}

/// Whose names a `WaitNames` step waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NamesOf {
    /// normandy-menu: the notification engine's names, Plasma's job and portal names, and the OSD host's `org.kde.plasmashell`.
    Menu,
    Frontend,
    Panel,
    Desktop,
}

/// (the program's file name, the names it must own).
pub fn names_of(who: NamesOf) -> (&'static str, Vec<&'static str>) {
    match who {
        // org.kde.klipper: the menu's `--clipboard` host (Klipper) must hold it, or clipboard history is gone after the switch
        NamesOf::Menu => ("normandy-menu", TAKEN_NAMES.iter().copied().chain([ENGINE_NAME, PLASMA_NAME, "org.kde.klipper"]).collect()),
        NamesOf::Frontend => ("normandy-notify", vec![CONTROL_NAME, PORTAL_NAME]),
        NamesOf::Panel => ("normandy-panel", vec![Component::Panel.guard_name()]),
        NamesOf::Desktop => ("normandy-desktop", vec![DESKTOP_NAME]),
    }
}

/// One step of `shell on` / `shell off`, carried out in order by main.rs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellStep {
    /// Remember which of the plasma names plasmashell holds, then `systemctl --user stop` it.
    StopPlasmashell,
    /// Poll until those names are free (up to `FREE_TIMEOUT_MS`).
    WaitPlasmaNamesFree,
    /// SIGTERM the plain normandy-menu (one without --notify-engine): the shell menu replaces it.
    StopPlainMenu,
    /// Stop the plain panel (its unit, or the bare process): the shell panel replaces it.
    StopPlainPanel,
    StartUnit(&'static str),
    WaitNames(NamesOf),
    /// 1.5 s after the start the unit must still be active (the program did not quit at once).
    CheckActive(&'static str),
    /// Start the launcher by D-Bus activation unless it runs.
    StartLauncher,
    /// `off` and rollback: stop this unit if it is installed; a failure does not skip the next step.
    StopUnit(&'static str),
    StartPlasmashell,
    StartPlainMenu,
    StartPlainPanel,
    /// Poll until plasmashell owns `org.kde.plasmashell` and the notification name again (up to `PLASMA_TIMEOUT_MS`).
    WaitPlasmaBack,
}

pub fn describe_shell_step(step: ShellStep) -> String {
    match step {
        ShellStep::StopPlasmashell => format!("systemctl --user stop {PLASMA_UNIT}  (an explicit stop is not undone by Restart=on-failure; the unit is not masked)"),
        ShellStep::WaitPlasmaNamesFree => format!("wait up to {} s until the names plasmashell held (shell, notifications, klipper, tray hosts, Unity) are free", FREE_TIMEOUT_MS / 1000),
        ShellStep::StopPlainMenu => "stop the plain normandy-menu (SIGTERM) and wait for io.github.terminus_star.NormandyMenu to be free".into(),
        ShellStep::StopPlainPanel => format!("stop the plain panel ({}, or the bare process)", Component::Panel.unit()),
        ShellStep::StartUnit(u) => format!("systemctl --user start {u}"),
        ShellStep::WaitNames(w) => {
            let (exe, names) = names_of(w);
            format!("wait up to {} s until {exe} owns {}", TAKEN_TIMEOUT_MS / 1000, names.join(", "))
        }
        ShellStep::CheckActive(u) => format!("check that {u} is still active after 1.5 s"),
        ShellStep::StartLauncher => format!("start the launcher through D-Bus activation unless {LAUNCHER_NAME} is owned, and wait for the name"),
        ShellStep::StopUnit(u) => format!("systemctl --user stop {u}  (if installed; each one, whatever the others did)"),
        ShellStep::StartPlasmashell => format!("systemctl --user start {PLASMA_UNIT}"),
        ShellStep::StartPlainMenu => "start a plain normandy-menu again (detached, from menu/build)".into(),
        ShellStep::StartPlainPanel => format!("start the plain panel again ({} or the program directly)", Component::Panel.unit()),
        ShellStep::WaitPlasmaBack => format!("wait up to {} s until plasmashell owns {PLASMA_NAME} and {FDO_NAME} again", PLASMA_TIMEOUT_MS / 1000),
    }
}

/// What `shell on` looks at before it touches anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellFacts {
    pub plasma_active: bool,
    /// `None`: cannot be told (no D-Bus method lists KIO jobs), as in `notify on`.
    pub kio_busy: Option<bool>,
    /// The host (all-in-one) program runs: it holds the panel's guard name.
    pub host_running: bool,
    /// The units of `shell_units` that are not installed.
    pub missing_units: Vec<&'static str>,
    /// `parse_desktop_enabled` of desktop.conf.
    pub desktop_conf: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellRefusal {
    KioJob,
    PlasmaNotRunning,
    HostRunning,
    MissingUnits(Vec<&'static str>),
}

impl ShellRefusal {
    pub fn message(&self) -> String {
        match self {
            ShellRefusal::KioJob => "a KIO job is running; wait for the file copy to finish".into(),
            ShellRefusal::PlasmaNotRunning => format!("{PLASMA_UNIT} is not running: there is nothing to take over (`normandy shell status` shows who runs what; `normandy shell off` brings Plasma back)"),
            ShellRefusal::HostRunning => "normandy-host (all in one) runs and holds the panel's name; run `normandy mode standalone` first".into(),
            ShellRefusal::MissingUnits(u) => format!("not installed: {}; run the install commands in docs/plan-shell-switch.md (section 4) first", u.join(", ")),
        }
    }
}

/// The units `shell on` starts (the desktop's only when it is going to run).
pub fn shell_units(with_desktop: bool) -> Vec<&'static str> {
    let mut v = vec![SHELL_MENU_UNIT, FRONTEND_UNIT, SHELL_PANEL_UNIT, WALLPAPER_UNIT];
    if with_desktop {
        v.push(DESKTOP_UNIT);
    }
    v
}

/// The plan for `shell on`, plus notes for the owner. Plasma goes first (the names must be free for ours), then ours in the order
/// the others depend on: the menu (engine, OSD host, keys) first because the panel and the tab bar use its services, the frontend
/// next, then the panel, the desktop, the wallpaper and the launcher. The desktop only runs with `enabled = on` in desktop.conf.
pub fn plan_shell_on(f: &ShellFacts) -> Result<(Vec<ShellStep>, Vec<String>), ShellRefusal> {
    if f.kio_busy == Some(true) {
        return Err(ShellRefusal::KioJob);
    }
    if !f.plasma_active {
        return Err(ShellRefusal::PlasmaNotRunning);
    }
    if f.host_running {
        return Err(ShellRefusal::HostRunning);
    }
    if !f.missing_units.is_empty() {
        return Err(ShellRefusal::MissingUnits(f.missing_units.clone()));
    }
    let desktop = f.desktop_conf == "on";
    let mut notes = Vec::new();
    if !desktop {
        notes.push(format!("the desktop icons are skipped: desktop.conf has enabled = {} (set `enabled = on` to show ~/Desktop)", f.desktop_conf));
    }
    let mut steps = vec![
        ShellStep::StopPlasmashell,
        ShellStep::WaitPlasmaNamesFree,
        ShellStep::StopPlainMenu,
        ShellStep::StartUnit(SHELL_MENU_UNIT),
        ShellStep::WaitNames(NamesOf::Menu),
        ShellStep::StartUnit(FRONTEND_UNIT),
        ShellStep::WaitNames(NamesOf::Frontend),
        ShellStep::StopPlainPanel,
        ShellStep::StartUnit(SHELL_PANEL_UNIT),
        ShellStep::WaitNames(NamesOf::Panel),
    ];
    if desktop {
        steps.extend([ShellStep::StartUnit(DESKTOP_UNIT), ShellStep::WaitNames(NamesOf::Desktop)]);
    }
    steps.extend([ShellStep::StartUnit(WALLPAPER_UNIT), ShellStep::CheckActive(WALLPAPER_UNIT), ShellStep::StartLauncher]);
    Ok((steps, notes))
}

/// `shell off`, and the rollback of a failed `on`: ours stops (each unit regardless of the others, the menu last because the
/// others use it), plasmashell starts, the plain menu and panel come back, then the wait.
pub fn plan_shell_off() -> Vec<ShellStep> {
    vec![
        ShellStep::StopUnit(DESKTOP_UNIT),
        ShellStep::StopUnit(WALLPAPER_UNIT),
        ShellStep::StopUnit(SHELL_PANEL_UNIT),
        ShellStep::StopUnit(FRONTEND_UNIT),
        ShellStep::StopUnit(SHELL_MENU_UNIT),
        ShellStep::StartPlasmashell,
        ShellStep::StartPlainMenu,
        ShellStep::StartPlainPanel,
        ShellStep::WaitPlasmaBack,
    ]
}

/// Runs `plan_shell_on`'s steps; at the first failure the rollback runs (the `off` steps) and both outcomes are reported.
/// Pure, so the rule is testable without touching a unit.
pub fn run_shell_on(
    steps: &[ShellStep],
    mut run: impl FnMut(ShellStep) -> Result<(), String>,
    rollback: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    for step in steps {
        if let Err(e) = run(*step) {
            return Err(match rollback() {
                Ok(()) => format!("{e} (rolled back: plasmashell is running again)"),
                Err(r) => format!("{e}; and the rollback failed: {r}"),
            });
        }
    }
    Ok(())
}

/// Runs every step whatever the others did (`off`: a stuck stop must not keep plasmashell from starting); all errors are reported.
pub fn run_keep_going(steps: &[ShellStep], mut run: impl FnMut(ShellStep) -> Result<(), String>) -> Result<(), String> {
    let errors: Vec<String> = steps.iter().filter_map(|s| run(*s).err()).collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

/// `shell status`'s verdict from what runs.
pub fn shell_mode(plasma_active: bool, shell_menu_active: bool) -> &'static str {
    match (plasma_active, shell_menu_active) {
        (true, false) => "Plasma (plasmashell runs, ours is off)",
        (false, true) => "Normandy (plasmashell is stopped, our shell runs)",
        (true, true) => "mixed: plasmashell and our shell menu both run (the OSD host refuses while plasmashell runs)",
        (false, false) => "neither plasmashell nor our shell menu runs (`normandy shell off` starts plasmashell)",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    fn obs(running: &[Component]) -> Observed {
        let mut o = Observed::new();
        for (i, c) in running.iter().enumerate() {
            o.add(*c, 100 + i as u32);
        }
        o
    }

    use Component::*;

    #[test]
    fn parses_commands() {
        assert_eq!(parse_args(&[]), Ok(Command::Help));
        assert_eq!(parse_args(&args("help")), Ok(Command::Help));
        assert_eq!(parse_args(&args("status")), Ok(Command::Status));
        assert_eq!(parse_args(&args("mode toggle")), Ok(Command::Mode(ModeArg::Toggle)));
        assert_eq!(parse_args(&args("mode host")), Ok(Command::Mode(ModeArg::Host)));
        assert_eq!(parse_args(&args("mode standalone")), Ok(Command::Mode(ModeArg::Standalone)));
        assert_eq!(parse_args(&args("restart panel")), Ok(Command::Component(Verb::Restart, Panel)));
        assert_eq!(parse_args(&args("stop tabbar")), Ok(Command::Component(Verb::Stop, Tabbar)));
        assert_eq!(parse_args(&args("start host")), Ok(Command::Component(Verb::Start, Host)));
    }

    #[test]
    fn rejects_bad_arguments() {
        assert!(parse_args(&args("mode")).is_err());
        assert!(parse_args(&args("mode sideways")).is_err());
        assert!(parse_args(&args("start")).is_err());
        assert!(parse_args(&args("start clock")).is_err());
        assert!(parse_args(&args("explode")).is_err());
        assert!(parse_args(&args("status extra")).is_err());
    }

    #[test]
    fn exe_match_is_exact() {
        let base = "/home/x/normandy-shell/target/release";
        assert_eq!(match_exe(&format!("{base}/normandy-hud")), Some(Hud));
        assert_eq!(match_exe(&format!("{base}/normandy-host")), Some(Host));
        assert_eq!(match_exe(&format!("{base}/normandy-panel")), Some(Panel));
        assert_eq!(match_exe(&format!("{base}/normandy-tabbar")), Some(Tabbar));
        // substrings and neighbours do not match
        assert_eq!(match_exe(&format!("{base}/normandy-hud-toggle.sh")), None);
        assert_eq!(match_exe(&format!("{base}/normandy-hudx")), None);
        assert_eq!(match_exe(&format!("{base}/xnormandy-hud")), None);
        assert_eq!(match_exe(&format!("{base}/normandy")), None);
        // the package's copies count; other folders do not
        assert_eq!(match_exe("/usr/bin/normandy-hud"), Some(Hud));
        assert_eq!(match_exe("/usr/bin/normandy-hud-toggle.sh"), None);
        assert_eq!(match_exe("/usr/local/bin/normandy-hud"), None);
        assert_eq!(match_exe("/home/x/prerelease/normandy-hud"), None);
        // a binary replaced by a rebuild is still the same component
        assert_eq!(match_exe(&format!("{base}/normandy-hud (deleted)")), Some(Hud));
    }

    #[test]
    fn classifies_setup() {
        assert_eq!(obs(&[]).setup(), Setup::None);
        assert_eq!(obs(&[Hud, Panel, Tabbar]).setup(), Setup::Standalone);
        assert_eq!(obs(&[Panel]).setup(), Setup::Standalone);
        assert_eq!(obs(&[Host]).setup(), Setup::Host);
        assert_eq!(obs(&[Host, Hud]).setup(), Setup::Mixed);
    }

    #[test]
    fn toggle_from_each_state() {
        assert_eq!(resolve_toggle(Setup::Standalone), Setup::Host);
        assert_eq!(resolve_toggle(Setup::Host), Setup::Standalone);
        assert_eq!(resolve_toggle(Setup::None), Setup::Standalone);
        assert_eq!(resolve_toggle(Setup::Mixed), Setup::Standalone);
    }

    #[test]
    fn toggle_plans_direct() {
        let from_standalone = plan_mode(ModeArg::Toggle, &obs(&[Hud, Panel, Tabbar]), false);
        assert_eq!(
            from_standalone,
            vec![
                Action::Terminate(vec![Hud, Panel, Tabbar]),
                Action::WaitReleased(vec![Hud, Panel, Tabbar]),
                Action::Spawn(vec![Host]),
            ]
        );
        let from_host = plan_mode(ModeArg::Toggle, &obs(&[Host]), false);
        assert_eq!(
            from_host,
            vec![
                Action::Terminate(vec![Host]),
                Action::WaitReleased(vec![Host]),
                Action::Spawn(vec![Hud, Panel, Tabbar]),
            ]
        );
        let from_none = plan_mode(ModeArg::Toggle, &obs(&[]), false);
        assert_eq!(from_none, vec![Action::Spawn(vec![Hud, Panel, Tabbar])]);
    }

    #[test]
    fn mode_plans_with_units() {
        assert_eq!(
            plan_mode(ModeArg::Toggle, &obs(&[Host]), true),
            vec![Action::Systemctl { verb: "start", unit: STANDALONE_TARGET }]
        );
        assert_eq!(
            plan_mode(ModeArg::Toggle, &obs(&[Hud, Panel, Tabbar]), true),
            vec![Action::Systemctl { verb: "start", unit: "normandy-host.service" }]
        );
        assert_eq!(
            plan_mode(ModeArg::Toggle, &obs(&[]), true),
            vec![Action::Systemctl { verb: "start", unit: STANDALONE_TARGET }]
        );
    }

    #[test]
    fn mode_when_already_there_does_nothing() {
        assert!(matches!(plan_mode(ModeArg::Standalone, &obs(&[Hud, Panel, Tabbar]), false)[..], [Action::Say(_)]));
        assert!(matches!(plan_mode(ModeArg::Host, &obs(&[Host]), true)[..], [Action::Say(_)]));
    }

    #[test]
    fn mode_standalone_starts_only_missing() {
        assert_eq!(plan_mode(ModeArg::Standalone, &obs(&[Panel]), false), vec![Action::Spawn(vec![Hud, Tabbar])]);
    }

    #[test]
    fn mode_host_from_mixed_restarts_host_too() {
        assert_eq!(
            plan_mode(ModeArg::Host, &obs(&[Host, Hud]), false),
            vec![
                Action::Terminate(vec![Hud, Host]),
                Action::WaitReleased(vec![Hud, Host]),
                Action::Spawn(vec![Host]),
            ]
        );
    }

    #[test]
    fn standalone_start_is_refused_while_host_runs() {
        for c in STANDALONE {
            for units in [false, true] {
                let plan = plan_component(Verb::Start, c, &obs(&[Host]), units);
                assert!(matches!(plan[..], [Action::Say(ref s)] if s.contains("host already runs")), "{plan:?}");
            }
        }
    }

    #[test]
    fn component_start_stop_restart() {
        let st = obs(&[Hud, Panel, Tabbar]);
        assert!(matches!(plan_component(Verb::Start, Panel, &st, false)[..], [Action::Say(_)]));
        assert_eq!(
            plan_component(Verb::Restart, Panel, &st, false),
            vec![Action::Terminate(vec![Panel]), Action::WaitReleased(vec![Panel]), Action::Spawn(vec![Panel])]
        );
        assert_eq!(
            plan_component(Verb::Restart, Panel, &st, true),
            vec![Action::Systemctl { verb: "restart", unit: "normandy-panel.service" }]
        );
        assert_eq!(
            plan_component(Verb::Stop, Tabbar, &st, false),
            vec![Action::Terminate(vec![Tabbar]), Action::WaitReleased(vec![Tabbar])]
        );
        assert_eq!(
            plan_component(Verb::Stop, Tabbar, &st, true),
            vec![Action::Systemctl { verb: "stop", unit: "normandy-tabbar.service" }]
        );
        let none = obs(&[]);
        assert_eq!(plan_component(Verb::Start, Hud, &none, false), vec![Action::Spawn(vec![Hud])]);
        assert_eq!(
            plan_component(Verb::Start, Hud, &none, true),
            vec![Action::Systemctl { verb: "start", unit: "normandy-hud.service" }]
        );
        assert!(matches!(plan_component(Verb::Stop, Hud, &none, false)[..], [Action::Say(_)]));
        assert_eq!(plan_component(Verb::Restart, Hud, &none, false), vec![Action::Spawn(vec![Hud])]);
    }

    #[test]
    fn starting_host_while_standalone_runs_is_a_switch() {
        let st = obs(&[Hud, Panel, Tabbar]);
        assert_eq!(plan_component(Verb::Start, Host, &st, false), plan_mode(ModeArg::Host, &st, false));
        assert_eq!(plan_component(Verb::Start, Host, &st, true), plan_mode(ModeArg::Host, &st, true));
        assert_eq!(plan_component(Verb::Start, Host, &obs(&[]), false), vec![Action::Spawn(vec![Host])]);
        assert_eq!(
            plan_component(Verb::Restart, Host, &obs(&[Host]), false),
            vec![Action::Terminate(vec![Host]), Action::WaitReleased(vec![Host]), Action::Spawn(vec![Host])]
        );
        assert_eq!(
            plan_component(Verb::Stop, Host, &obs(&[Host]), true),
            vec![Action::Systemctl { verb: "stop", unit: "normandy-host.service" }]
        );
    }

    #[test]
    fn parses_smaps_rollup() {
        let text = "55d0-7ffd [rollup]\nRss:               20000 kB\nPss:               12000 kB\n\
                    Shared_Clean:       3000 kB\nPrivate_Clean:      1500 kB\nPrivate_Dirty:     10500 kB\n\
                    Private_Hugetlb:       0 kB\n";
        assert_eq!(parse_private_kb(text), 12000);
        assert_eq!(parse_private_kb(""), 0);
    }

    #[test]
    fn parses_busctl_and_systemctl_output() {
        assert_eq!(parse_busctl_pid("u 4242\n"), Some(4242));
        assert_eq!(parse_busctl_pid("s \"x\""), None);
        assert_eq!(parse_busctl_pid(""), None);
        assert_eq!(parse_busctl_bool("b true\n"), Some(true));
        assert_eq!(parse_busctl_bool("b false\n"), Some(false));
        assert_eq!(parse_busctl_bool("u 3"), None);
        assert_eq!(parse_unit_show("ActiveState=active\nNRestarts=2\n"), (Some("active".into()), Some(2)));
        assert_eq!(parse_unit_show("ActiveState=inactive\n"), (Some("inactive".into()), None));
    }

    #[test]
    fn parses_notify_commands() {
        let plasma = NotifyOpts { route: Route::Plasma, dry_run: false };
        assert_eq!(parse_args(&args("notify status")), Ok(Command::Notify(NotifyVerb::Status, plasma)));
        assert_eq!(parse_args(&args("notify on")), Ok(Command::Notify(NotifyVerb::On, plasma)));
        assert_eq!(parse_args(&args("notify off")), Ok(Command::Notify(NotifyVerb::Off, plasma)));
        assert_eq!(parse_args(&args("notify on --dry-run")), Ok(Command::Notify(NotifyVerb::On, NotifyOpts { dry_run: true, ..plasma })));
        assert_eq!(parse_args(&args("notify off --rust --dry-run")), Ok(Command::Notify(NotifyVerb::Off, NotifyOpts { route: Route::Rust, dry_run: true })));
        assert!(parse_args(&args("notify on --portal-override")).is_err(), "no file-based portal override: see notify/README.md");
        assert_eq!(parse_args(&args("notify on --plasma")), Ok(Command::Notify(NotifyVerb::On, plasma)));
        assert_eq!(parse_args(&args("wallpaper on")), Ok(Command::Wallpaper(NotifyVerb::On, false)));
        assert_eq!(parse_args(&args("wallpaper off --dry-run")), Ok(Command::Wallpaper(NotifyVerb::Off, true)));
        assert_eq!(parse_args(&args("wallpaper status")), Ok(Command::Wallpaper(NotifyVerb::Status, false)));
        assert!(parse_args(&args("wallpaper")).is_err());
        assert!(parse_args(&args("wallpaper on --rust")).is_err());
        assert!(parse_args(&args("wallpaper restart")).is_err());
        assert!(parse_args(&args("notify")).is_err());
        assert!(parse_args(&args("notify sideways")).is_err());
        assert!(parse_args(&args("notify on extra")).is_err());
    }

    #[test]
    fn the_plasma_route_has_its_own_order() {
        assert_eq!(plan_plasma_on(Some(true), true), Err(NotifyRefusal::KioJob));
        assert_eq!(plan_plasma_on(Some(false), false), Err(NotifyRefusal::UnitsNotInstalled));
        // the engine owns the names before plasmashell comes back (F2); the frontend comes with it
        let base = vec![
            NotifyStep::StopPlasmashell,
            NotifyStep::WaitNotificationsFree,
            NotifyStep::StopPlainMenu,
            NotifyStep::StartEngine,
            NotifyStep::WaitEngineNames,
            NotifyStep::StartFrontend,
            NotifyStep::WaitFrontendNames,
        ];
        assert_eq!(plan_plasma_on(None, true), Ok(base));
        // the way back: everything of ours stops in one step, plasmashell restarts, a plain menu for the panel is started BEFORE the
        // wait (a slow plasmashell must not leave the panel without one)
        let off = plan_plasma_off();
        assert_eq!(off, [NotifyStep::StopOurs, NotifyStep::RestartPlasmashell, NotifyStep::StartPlainMenu, NotifyStep::WaitPlasmaNotifications]);
        // every step can be described (what --dry-run prints), and none of the words is empty
        for s in plan_plasma_on(None, true).unwrap().into_iter().chain(off) {
            assert!(!describe_step(s).is_empty());
        }
        // the old route's plans are untouched
        assert_eq!(plan_notify_off(), vec![NotifyStep::StopNotifier, NotifyStep::RestartPlasmashell, NotifyStep::WaitPlasmaNotifications]);
    }

    #[test]
    fn notify_on_refuses_in_the_briefs_order() {
        // A KIO job is checked first, even when the unit is also missing.
        assert_eq!(plan_notify_on(Some(true), true), Err(NotifyRefusal::KioJob));
        assert_eq!(plan_notify_on(Some(true), false), Err(NotifyRefusal::KioJob));
        assert_eq!(plan_notify_on(Some(false), false), Err(NotifyRefusal::UnitNotInstalled));
        // "Cannot tell" (None) is not a refusal: main.rs prints a warning instead.
        assert_eq!(plan_notify_on(None, false), Err(NotifyRefusal::UnitNotInstalled));
        assert!(plan_notify_on(None, true).is_ok());
    }

    #[test]
    fn notify_sequences_are_in_order() {
        assert_eq!(
            plan_notify_on(Some(false), true),
            Ok(vec![
                NotifyStep::StopPlasmashell,
                NotifyStep::WaitNotificationsFree,
                NotifyStep::StartNotifier,
                NotifyStep::WaitNotifierNames,
            ])
        );
        assert_eq!(
            plan_notify_off(),
            vec![NotifyStep::StopNotifier, NotifyStep::RestartPlasmashell, NotifyStep::WaitPlasmaNotifications]
        );
    }

    #[test]
    fn plasmashell_restarts_even_after_a_failed_step() {
        use std::cell::Cell;
        let ran = Cell::new(0);
        let result = finish_with_restart(Err("the notifier did not start".into()), || {
            ran.set(ran.get() + 1);
            Ok(())
        });
        assert_eq!(ran.get(), 1, "the restart must run after a failure");
        let message = result.unwrap_err();
        assert!(message.contains("did not start") && message.contains("started again anyway"), "{message}");

        let ran = Cell::new(0);
        assert_eq!(
            finish_with_restart(Ok(()), || {
                ran.set(ran.get() + 1);
                Ok(())
            }),
            Ok(())
        );
        assert_eq!(ran.get(), 1);

        let both = finish_with_restart(Err("first".into()), || Err("second".into())).unwrap_err();
        assert!(both.contains("first") && both.contains("second"), "{both}");
        let only_restart = finish_with_restart(Ok(()), || Err("second".into())).unwrap_err();
        assert!(only_restart.contains("could not start plasmashell"), "{only_restart}");
    }

    #[test]
    fn notify_sequences_restart_at_the_right_moment() {
        use std::cell::RefCell;
        let log = RefCell::new(Vec::<String>::new());
        let mut run = |step: NotifyStep| {
            log.borrow_mut().push(format!("{step:?}"));
            Ok(())
        };
        let mut restart = || {
            log.borrow_mut().push("restart".into());
            Ok(())
        };

        // `on`: ours takes the names before plasmashell comes back (otherwise it would take them first, F2).
        let on = plan_notify_on(Some(false), true).unwrap();
        assert_eq!(run_notify_steps(&on, &mut run, &mut restart), Ok(()));
        assert_eq!(
            *log.borrow(),
            vec!["StopPlasmashell", "WaitNotificationsFree", "StartNotifier", "WaitNotifierNames", "restart"]
        );

        // `off`: ours stops, plasmashell restarts, and only then the wait starts.
        log.borrow_mut().clear();
        assert_eq!(run_notify_steps(&plan_notify_off(), &mut run, &mut restart), Ok(()));
        assert_eq!(*log.borrow(), vec!["StopNotifier", "restart", "WaitPlasmaNotifications"]);

        // A failed `on` step still restarts plasmashell, and the steps after it are skipped.
        log.borrow_mut().clear();
        let plan = plan_notify_on(Some(false), true).unwrap();
        let result = run_notify_steps(
            &plan,
            |step| {
                log.borrow_mut().push(format!("{step:?}"));
                if step == NotifyStep::WaitNotificationsFree {
                    Err("the name never came free".into())
                } else {
                    Ok(())
                }
            },
            &mut restart,
        );
        assert!(result.unwrap_err().contains("never came free"));
        assert_eq!(*log.borrow(), vec!["StopPlasmashell", "WaitNotificationsFree", "restart"]);

        // A failed `off` stop still restarts plasma, and the wait after it is skipped (the restart decides).
        log.borrow_mut().clear();
        let result = run_notify_steps(
            &plan_notify_off(),
            |step| {
                log.borrow_mut().push(format!("{step:?}"));
                if step == NotifyStep::StopNotifier {
                    Err("could not stop".into())
                } else {
                    Ok(())
                }
            },
            &mut restart,
        );
        assert!(result.unwrap_err().contains("could not stop"));
        assert_eq!(*log.borrow(), vec!["StopNotifier", "restart"]);
    }

    #[test]
    fn polling_boundaries() {
        assert_eq!(poll_verdict(true, 0, 45_000), Poll::Done);
        assert_eq!(poll_verdict(true, 45_000, 45_000), Poll::Done, "done at the limit is done");
        assert_eq!(poll_verdict(false, 0, 45_000), Poll::Wait);
        assert_eq!(poll_verdict(false, 44_999, 45_000), Poll::Wait);
        assert_eq!(poll_verdict(false, 45_000, 45_000), Poll::TimedOut);
        assert_eq!(poll_verdict(false, 90_000, 45_000), Poll::TimedOut);
    }

    #[test]
    fn all_owned_needs_every_name() {
        assert!(all_owned(&[true, true, true]));
        assert!(!all_owned(&[true, false, true]));
        assert!(!all_owned(&[]));
    }

    #[test]
    fn parses_gdbus_output() {
        assert_eq!(parse_gdbus_u32("(uint32 2809,)"), Some(2809));
        assert_eq!(parse_gdbus_u32("(uint32 0,)\n"), Some(0));
        assert_eq!(parse_gdbus_u32("()"), None);
        assert_eq!(parse_gdbus_u32("error"), None);
        assert_eq!(parse_gdbus_strings("([':1.9'],)"), vec![":1.9".to_string()]);
        assert_eq!(parse_gdbus_strings("([':1.9', ':1.10'],)"), vec![":1.9".to_string(), ":1.10".to_string()]);
        assert_eq!(parse_gdbus_strings("(@as [],)"), Vec::<String>::new());
    }

    #[test]
    fn describes_the_service_unit_and_name_owners() {
        let (load, active, file) = parse_unit_states("LoadState=not-found\nActiveState=inactive\nUnitFileState=\n");
        assert_eq!(describe_unit(load.as_deref(), active.as_deref(), file.as_deref()), "installed no, active no, enabled no");
        let (load, active, file) = parse_unit_states("LoadState=loaded\nActiveState=active\nUnitFileState=disabled\n");
        assert_eq!(
            describe_unit(load.as_deref(), active.as_deref(), file.as_deref()),
            "installed yes, active yes, enabled no (disabled)"
        );
        assert_eq!(describe_unit(None, None, None), "installed ?, active ?, enabled ?");
        assert_eq!(describe_owner(Some(2809), "plasmashell"), "pid 2809 (plasmashell)");
        assert_eq!(describe_owner(None, "plasmashell"), "no owner");
        assert_eq!(describe_queued(&[]), "queued owners: none");
        assert_eq!(describe_queued(&[":1.9".to_string()]), "queued owners: :1.9");
    }
}

#[cfg(test)]
mod shell_tests {
    use super::*;

    fn facts() -> ShellFacts {
        ShellFacts { plasma_active: true, kio_busy: None, host_running: false, missing_units: vec![], desktop_conf: "on" }
    }

    #[test]
    fn parses_desktop_and_shell_commands() {
        let a = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        assert_eq!(parse_args(&a("desktop on")), Ok(Command::Desktop(NotifyVerb::On, false)));
        assert_eq!(parse_args(&a("desktop status")), Ok(Command::Desktop(NotifyVerb::Status, false)));
        assert_eq!(parse_args(&a("shell on --dry-run")), Ok(Command::Shell(NotifyVerb::On, true)));
        assert_eq!(parse_args(&a("shell off")), Ok(Command::Shell(NotifyVerb::Off, false)));
        assert!(parse_args(&a("shell")).is_err());
        assert!(parse_args(&a("desktop")).is_err());
        assert!(parse_args(&a("shell on --now")).unwrap_err().contains("--now"));
        assert!(parse_args(&a("shell toggle")).unwrap_err().contains("toggle"));
    }

    #[test]
    fn reads_enabled_from_the_general_group_only() {
        assert_eq!(parse_desktop_enabled(""), "off");
        assert_eq!(parse_desktop_enabled("[General]\nenabled=on\n"), "on");
        assert_eq!(parse_desktop_enabled("[General]\nenabled = true\n"), "on");
        assert_eq!(parse_desktop_enabled("# c\n[General]\nfolder=desktop:/\nenabled=test\n"), "test");
        assert_eq!(parse_desktop_enabled("[General]\nenabled=maybe\n"), "off");
        // the same key in another group does not count
        assert_eq!(parse_desktop_enabled("[Look]\nenabled=on\n[General]\nbackend=auto\n"), "off");
    }

    #[test]
    fn plasma_names_are_the_brief_s_list_and_the_tray_hosts() {
        for n in ["org.kde.plasmashell", FDO_NAME, "org.kde.klipper", "com.canonical.Unity", "org.kde.StatusNotifierHost-1234-1"] {
            assert!(is_plasma_name(n), "{n}");
        }
        for n in ["org.kde.StatusNotifierWatcher", "io.github.terminus_star.NormandyMenu", "org.kde.KWin"] {
            assert!(!is_plasma_name(n), "{n}");
        }
    }

    #[test]
    fn desktop_on_refuses_in_order_and_allows_test_mode_beside_plasma() {
        assert_eq!(plan_desktop_on(false, false, "on"), Err(DesktopRefusal::UnitNotInstalled));
        assert_eq!(plan_desktop_on(true, false, "off"), Err(DesktopRefusal::ConfOff));
        assert_eq!(plan_desktop_on(true, true, "on"), Err(DesktopRefusal::PlasmaDrawsDesktop));
        assert_eq!(plan_desktop_on(true, false, "on"), Ok(()));
        assert_eq!(plan_desktop_on(true, true, "test"), Ok(()));
        assert!(DesktopRefusal::PlasmaDrawsDesktop.message().contains("normandy shell on"));
    }

    #[test]
    fn shell_on_refuses_before_touching_anything() {
        assert_eq!(plan_shell_on(&ShellFacts { kio_busy: Some(true), ..facts() }), Err(ShellRefusal::KioJob));
        assert_eq!(plan_shell_on(&ShellFacts { plasma_active: false, ..facts() }), Err(ShellRefusal::PlasmaNotRunning));
        assert_eq!(plan_shell_on(&ShellFacts { host_running: true, ..facts() }), Err(ShellRefusal::HostRunning));
        let missing = ShellFacts { missing_units: vec![SHELL_MENU_UNIT], ..facts() };
        let e = plan_shell_on(&missing).unwrap_err();
        assert_eq!(e, ShellRefusal::MissingUnits(vec![SHELL_MENU_UNIT]));
        assert!(e.message().contains(SHELL_MENU_UNIT));
    }

    #[test]
    fn shell_on_stops_plasma_first_and_starts_ours_in_dependency_order() {
        let (steps, notes) = plan_shell_on(&facts()).unwrap();
        assert!(notes.is_empty());
        assert_eq!(steps[0], ShellStep::StopPlasmashell);
        assert_eq!(steps[1], ShellStep::WaitPlasmaNamesFree);
        let pos = |s: ShellStep| steps.iter().position(|x| *x == s).unwrap();
        // the menu's services before the frontend and the panel; the panel's name before the desktop; the launcher last
        assert!(pos(ShellStep::StartUnit(SHELL_MENU_UNIT)) < pos(ShellStep::StartUnit(FRONTEND_UNIT)));
        assert!(pos(ShellStep::WaitNames(NamesOf::Menu)) < pos(ShellStep::StartUnit(FRONTEND_UNIT)));
        assert!(pos(ShellStep::StartUnit(FRONTEND_UNIT)) < pos(ShellStep::StartUnit(SHELL_PANEL_UNIT)));
        assert!(pos(ShellStep::WaitNames(NamesOf::Panel)) < pos(ShellStep::StartUnit(DESKTOP_UNIT)));
        assert!(pos(ShellStep::StartUnit(DESKTOP_UNIT)) < pos(ShellStep::StartUnit(WALLPAPER_UNIT)));
        assert_eq!(*steps.last().unwrap(), ShellStep::StartLauncher);
        // the plain menu and panel are stopped before the shell ones start
        assert!(pos(ShellStep::StopPlainMenu) < pos(ShellStep::StartUnit(SHELL_MENU_UNIT)));
        assert!(pos(ShellStep::StopPlainPanel) < pos(ShellStep::StartUnit(SHELL_PANEL_UNIT)));
        // plasmashell is never started by `on` itself: only the rollback does that
        assert!(!steps.contains(&ShellStep::StartPlasmashell));
    }

    #[test]
    fn the_desktop_runs_only_with_enabled_on() {
        for conf in ["off", "test"] {
            let (steps, notes) = plan_shell_on(&ShellFacts { desktop_conf: conf, ..facts() }).unwrap();
            assert!(!steps.contains(&ShellStep::StartUnit(DESKTOP_UNIT)));
            assert!(notes[0].contains(conf));
        }
        assert!(shell_units(true).contains(&DESKTOP_UNIT) && !shell_units(false).contains(&DESKTOP_UNIT));
        // a missing desktop unit does not matter while the desktop is skipped (main.rs asks for `shell_units(false)` then)
        assert_eq!(shell_units(false).len(), 4);
    }

    #[test]
    fn shell_off_stops_every_unit_then_brings_plasma_back_and_waits_last() {
        let off = plan_shell_off();
        let stops = off.iter().filter(|s| matches!(s, ShellStep::StopUnit(_))).count();
        assert_eq!(stops, 5);
        assert_eq!(off.iter().position(|s| *s == ShellStep::StartPlasmashell), Some(stops));
        assert_eq!(*off.last().unwrap(), ShellStep::WaitPlasmaBack);
        // the menu is stopped last of ours (the panel and the frontend use it), and every shell unit is covered
        assert_eq!(off[stops - 1], ShellStep::StopUnit(SHELL_MENU_UNIT));
        for u in shell_units(true) {
            assert!(off.contains(&ShellStep::StopUnit(u)), "{u}");
        }
    }

    #[test]
    fn a_failed_step_rolls_back_and_reports_both() {
        let (steps, _) = plan_shell_on(&facts()).unwrap();
        let mut ran = Vec::new();
        let mut rolled = false;
        let r = run_shell_on(
            &steps,
            |s| {
                ran.push(s);
                if s == ShellStep::WaitNames(NamesOf::Frontend) { Err("frontend names".into()) } else { Ok(()) }
            },
            || {
                rolled = true;
                Ok(())
            },
        );
        assert!(rolled);
        // the steps after the failing one never ran
        assert_eq!(*ran.last().unwrap(), ShellStep::WaitNames(NamesOf::Frontend));
        let e = r.unwrap_err();
        assert!(e.contains("frontend names") && e.contains("rolled back"), "{e}");
        let r = run_shell_on(&steps, |_| Err("boom".into()), || Err("stuck".into()));
        assert_eq!(r.unwrap_err(), "boom; and the rollback failed: stuck");
        // success: no rollback
        let mut rolled = false;
        assert!(run_shell_on(&steps, |_| Ok(()), || { rolled = true; Ok(()) }).is_ok());
        assert!(!rolled);
    }

    #[test]
    fn keep_going_runs_every_step_and_joins_the_errors() {
        let mut ran = 0;
        let r = run_keep_going(&plan_shell_off(), |s| {
            ran += 1;
            match s {
                ShellStep::StopUnit(SHELL_PANEL_UNIT) => Err("panel stuck".into()),
                ShellStep::StopUnit(SHELL_MENU_UNIT) => Err("menu stuck".into()),
                _ => Ok(()),
            }
        });
        assert_eq!(ran, plan_shell_off().len());
        assert_eq!(r.unwrap_err(), "panel stuck; menu stuck");
        assert!(run_keep_going(&plan_shell_off(), |_| Ok(())).is_ok());
    }

    #[test]
    fn every_step_can_be_described_and_the_names_are_known() {
        let (on, _) = plan_shell_on(&facts()).unwrap();
        for s in on.iter().chain(plan_shell_off().iter()) {
            assert!(!describe_shell_step(*s).is_empty());
        }
        let (exe, names) = names_of(NamesOf::Menu);
        assert_eq!(exe, "normandy-menu");
        assert!(names.contains(&FDO_NAME) && names.contains(&ENGINE_NAME) && names.contains(&PLASMA_NAME));
        assert_eq!(names_of(NamesOf::Panel).1, vec!["io.github.terminus_star.NormandyPanelService"]);
        assert!(shell_mode(false, true).starts_with("Normandy") && shell_mode(true, false).starts_with("Plasma"));
    }
}
