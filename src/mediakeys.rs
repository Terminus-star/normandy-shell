//! Global keys the HUD handles itself, through KDE's shortcut service.
//!
//! Two separate things live here:
//!
//! 1. The Play/Pause and Pause media keys, OPT-IN. KDE's media-key service (the kded6 module `mprisservice`) acts on
//!    ONE sticky "active" player: the one that last started playing, kept while nothing plays. Nothing outside that
//!    service can change its choice, so picking another target in the HUD's pop-up never changed what the key played.
//!    With the HUD owning the two keys it decides itself (`decide` below). Needs `scripts/media-keys-to-hud.sh enable`.
//! 2. The Left and Right arrow keys WHILE THE MEDIA POP-UP IS UP, always on: they switch the media target without the
//!    pop-up taking the keyboard focus from the page you are in (on Wayland the only way to receive a key without
//!    focus is a global shortcut). They are registered when the pop-up appears and released (`setInactive`) when it
//!    closes, so the arrows reach your page again; for those ~2 s they do NOT.
//!
//! Both go through KDE's `org.kde.KGlobalAccel` (inside kwin_wayland). The calls follow what a KF6 client does on the
//! wire (read from the kglobalaccel / kglobalacceld sources, not captured live): `doRegister` per action, then
//! `setShortcutKeys` with SetPresent|NoAutoloading so the HUD's keys win over anything stored, then `setShortcutKeys`
//! with IsDefault for the default; presses arrive as the signal `globalShortcutPressed(component, action, 0)` on
//! `/component/<unique name with every other character as _>`.
//!
//! Limits, from the same reading: the daemon never checks for a clash (the OLDEST registration wins), it does not
//! watch the registering program (a crashed HUD leaves its keys grabbed; for the arrows that would mean Left and
//! Right do nothing until the HUD runs again, which releases them at every start; `scripts/media-keys-to-hud.sh
//! release-arrows` does the same by hand), and presence is not persisted (the HUD re-registers after a restart).
use crate::media::KeyState;
use gtk::prelude::*;
use gtk::{gio, glib};

/// The HUD's own component in KDE's shortcut registry, as shown in System Settings > Shortcuts.
const COMPONENT: &str = "mass-effect-hud";
const COMPONENT_FRIENDLY: &str = "Mass Effect HUD";
/// Qt::Key_MediaPlay and Qt::Key_MediaPause, as KDE reports them for its own Play/Pause and Pause actions (read
/// with `shortcutKeys`: 16777344 and 16777349).
const KEY_MEDIA_PLAY: i32 = 16_777_344;
const KEY_MEDIA_PAUSE: i32 = 16_777_349;
/// Qt::Key_Left (0x1000012) and Qt::Key_Right (0x1000014).
const KEY_LEFT: i32 = 16_777_234;
const KEY_RIGHT: i32 = 16_777_236;
/// `SetShortcutFlag` of kglobalacceld: SetPresent = 2, NoAutoloading = 4, IsDefault = 8.
const SET_PRESENT: u32 = 2;
const NO_AUTOLOADING: u32 = 4;
const IS_DEFAULT: u32 = 8;
const SERVICE: &str = "org.kde.kglobalaccel";
const CALL_TIMEOUT_MS: i32 = 3000;

/// The media keys the HUD registers when the user opted in: (action id, description, default key).
const ACTIONS: [(&str, &str, i32); 2] =
    [("playpause", "Play/Pause media playback", KEY_MEDIA_PLAY), ("pause", "Pause media playback", KEY_MEDIA_PAUSE)];

/// The arrow keys the HUD holds only while the media pop-up is up.
const ARROWS: [(&str, &str, i32); 2] = [
    ("popup-left", "Previous media target (only while the media pop-up is up)", KEY_LEFT),
    ("popup-right", "Next media target (only while the media pop-up is up)", KEY_RIGHT),
];

/// The opt-in for the media keys: the HUD only registers them (and so only touches KDE's shortcut registry for
/// them) when this file exists. `scripts/media-keys-to-hud.sh enable` creates it together with releasing KDE's own
/// binding, and `disable` removes it, so the two always change together.
pub fn marker_in(config_home: &std::path::Path) -> std::path::PathBuf {
    config_home.join("mass-effect-hud").join("media-keys-owned")
}

/// True when the user has handed the Play/Pause and Pause keys to the HUD.
pub fn enabled() -> bool {
    marker_in(&glib::user_config_dir()).exists()
}

/// The D-Bus object path of a component: "/component/" plus its unique name with every character that is not
/// A-Z, a-z, 0-9 or _ replaced by _ (kglobalacceld's `dbusPath`).
pub fn component_path(unique: &str) -> String {
    let tail: String = unique.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    format!("/component/{tail}")
}

/// The four-string action id the daemon wants: component, action, component name, action description.
fn action_id(action: &str, description: &str) -> Vec<String> {
    vec![COMPONENT.into(), action.into(), COMPONENT_FRIENDLY.into(), description.into()]
}

fn call(bus: &gio::DBusConnection, method: &str, params: glib::Variant) -> Result<glib::Variant, glib::Error> {
    bus.call_sync(
        Some(SERVICE),
        "/kglobalaccel",
        "org.kde.KGlobalAccel",
        method,
        Some(&params),
        None,
        gio::DBusCallFlags::NONE,
        CALL_TIMEOUT_MS,
        gio::Cancellable::NONE,
    )
}

/// The same call without waiting for the answer (for the arrows, which change as the pop-up appears and goes). The
/// daemon handles one connection's calls in the order they were sent.
fn call_later(bus: &gio::DBusConnection, method: &str, params: glib::Variant) {
    bus.call(
        Some(SERVICE),
        "/kglobalaccel",
        "org.kde.KGlobalAccel",
        method,
        Some(&params),
        None,
        gio::DBusCallFlags::NONE,
        CALL_TIMEOUT_MS,
        gio::Cancellable::NONE,
        |_| {},
    );
}

/// One shortcut as the daemon wants it: a list of key sequences, each a list of four Qt key codes (a QKeySequence
/// holds up to four chords; unused ones are 0). Written exactly as the daemon prints KDE's own keys, read with
/// `shortcutKeys`: "1 4 16777344 0 0 0" is one sequence of four codes.
fn keys(code: i32) -> Vec<(Vec<i32>,)> {
    vec![(vec![code, 0, 0, 0],)]
}

/// What a press of one of the HUD's global keys means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// one of the two media keys the HUD owns (only after the opt-in)
    Media(Key),
    /// an arrow key while the pop-up is up: -1 for Left (previous target), +1 for Right (next)
    Arrow(i32),
}

/// Maps the action name of a `globalShortcutPressed` signal onto an event.
fn event_for(action: &str) -> Option<Event> {
    match action {
        "playpause" => Some(Event::Media(Key::PlayPause)),
        "pause" => Some(Event::Media(Key::Pause)),
        "popup-left" => Some(Event::Arrow(-1)),
        "popup-right" => Some(Event::Arrow(1)),
        _ => None,
    }
}

/// Starts listening for presses of the HUD's global keys. This registers nothing and changes nothing in KDE: a
/// press only arrives once a key has been registered (`register_media_keys`, `arrows_on`). The subscription must be
/// kept alive (dropping it cancels it).
pub fn listen(bus: &gio::DBusConnection, on_event: impl Fn(Event) + 'static) -> gio::SignalSubscription {
    bus.subscribe_to_signal(
        Some(SERVICE),
        Some("org.kde.kglobalaccel.Component"),
        Some("globalShortcutPressed"),
        Some(&component_path(COMPONENT)),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            let Some((component, action, _timestamp)) = signal.parameters.get::<(String, String, i64)>() else {
                return;
            };
            if component != COMPONENT {
                return;
            }
            if let Some(event) = event_for(&action) {
                on_event(event);
            }
        },
    )
}

/// Registers the Play/Pause and Pause keys with KDE (the opt-in). The error that stopped it, if any.
pub fn register_media_keys(bus: &gio::DBusConnection) -> Result<(), glib::Error> {
    for (action, description, key) in ACTIONS {
        let id = action_id(action, description);
        call(bus, "doRegister", (id.clone(),).to_variant())?;
        // the active keys: SetPresent|NoAutoloading, so the HUD's keys are used even if something older is stored
        call(bus, "setShortcutKeys", (id.clone(), keys(key), SET_PRESENT | NO_AUTOLOADING).to_variant())?;
        // the default keys (what "reset to default" means in System Settings)
        call(bus, "setShortcutKeys", (id, keys(key), IS_DEFAULT).to_variant())?;
    }
    Ok(())
}

/// The media pop-up appeared: take Left and Right (they stop reaching the page you are in).
pub fn arrows_on(bus: &gio::DBusConnection) {
    for (action, description, key) in ARROWS {
        let id = action_id(action, description);
        call_later(bus, "doRegister", (id.clone(),).to_variant());
        call_later(bus, "setShortcutKeys", (id, keys(key), SET_PRESENT | NO_AUTOLOADING).to_variant());
    }
}

/// The media pop-up is gone (or the HUD just started): give Left and Right back.
pub fn arrows_off(bus: &gio::DBusConnection) {
    for (action, description, _) in ARROWS {
        call_later(bus, "setInactive", (action_id(action, description),).to_variant());
    }
}

/// A clean exit: release every key the HUD holds, waiting for each answer so the calls are not lost.
pub fn release(bus: &gio::DBusConnection) {
    for (action, description, _) in ACTIONS.iter().chain(ARROWS.iter()) {
        let _ = call(bus, "setInactive", (action_id(action, description),).to_variant());
    }
}

/// Which of the two media keys the HUD owns was pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// the Play/Pause key (KDE's `playpausemedia`, Qt::Key_MediaPlay)
    PlayPause,
    /// the Pause key (KDE's `pausemedia`, Qt::Key_MediaPause)
    Pause,
}

/// What a key press does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// pause the shown (selected) playback, which is the one playing
    PauseSelected,
    /// the shown playback is not playing but another is: pause what plays
    PausePlaying,
    /// nothing plays: play the shown playback, i.e. the target picked in the pop-up
    PlaySelected,
    /// nothing is selected (nothing visible) but an entry still exists: toggle the last available one
    ToggleLast,
    /// nothing is selected and no entry exists at all: only pop the widget up, so the key is never silent
    ShowOnly,
    Nothing,
}

impl Action {
    /// Whether the key is expected to pause something. Then the HUD arms the pause detector (`PauseWatch`), which
    /// pops the widget up when the number of playing playbacks really drops.
    pub fn expects_pause(self) -> bool {
        matches!(self, Action::PauseSelected | Action::PausePlaying)
    }

    /// Whether the key can do nothing at all, so the widget opens at once (a press is never silent).
    pub fn pops_up_now(self) -> bool {
        matches!(self, Action::ShowOnly | Action::Nothing)
    }
    // PlaySelected and ToggleLast decide later: `Media::check_started` reports a dead press (nothing playing one
    // second after) and the widget opens then; a Play that works does not open it.
}

/// The rule, as chosen by the user: with the shown playback playing, the key pauses just that one; otherwise it
/// pauses whatever plays; with nothing playing, Play/Pause plays the shown playback. With NOTHING selected,
/// Play/Pause toggles the last available entry (and pops the widget up either way, so it is never silent); the
/// Pause key does nothing when nothing plays.
pub fn decide(key: Key, s: KeyState) -> Action {
    if s.has_selected && s.selected_playing {
        return Action::PauseSelected;
    }
    if s.any_playing {
        return Action::PausePlaying;
    }
    match key {
        Key::PlayPause if s.has_selected => Action::PlaySelected,
        Key::PlayPause if s.last_available => Action::ToggleLast,
        Key::PlayPause => Action::ShowOnly,
        Key::Pause => Action::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A state where an entry exists (`last_available`) whenever one is selected, which is always true in reality.
    fn state(has_selected: bool, selected_playing: bool, any_playing: bool) -> KeyState {
        KeyState { has_selected, selected_playing, any_playing, last_available: true }
    }

    /// Nothing selected and nothing playing; `entry_exists` says whether any entry is left to toggle.
    fn nothing_selected(entry_exists: bool) -> KeyState {
        KeyState { has_selected: false, selected_playing: false, any_playing: false, last_available: entry_exists }
    }

    #[test]
    fn with_the_shown_playback_playing_the_key_pauses_just_that_one() {
        for key in [Key::PlayPause, Key::Pause] {
            assert_eq!(decide(key, state(true, true, true)), Action::PauseSelected);
        }
    }

    #[test]
    fn with_another_playback_playing_the_key_pauses_what_plays() {
        for key in [Key::PlayPause, Key::Pause] {
            assert_eq!(decide(key, state(true, false, true)), Action::PausePlaying, "the shown one is idle, another plays");
        }
    }

    #[test]
    fn with_nothing_playing_play_pause_plays_the_shown_target_and_pause_does_nothing() {
        assert_eq!(decide(Key::PlayPause, state(true, false, false)), Action::PlaySelected);
        assert_eq!(decide(Key::Pause, state(true, false, false)), Action::Nothing);
    }

    #[test]
    fn with_nothing_selected_play_pause_toggles_the_last_available_entry() {
        assert_eq!(decide(Key::PlayPause, nothing_selected(true)), Action::ToggleLast);
    }

    #[test]
    fn with_no_entry_at_all_play_pause_still_pops_the_widget_up() {
        assert_eq!(decide(Key::PlayPause, nothing_selected(false)), Action::ShowOnly);
        assert!(Action::ShowOnly.pops_up_now(), "the key must never be silent");
    }

    #[test]
    fn the_pause_key_does_nothing_when_nothing_plays() {
        assert_eq!(decide(Key::Pause, nothing_selected(true)), Action::Nothing);
        assert_eq!(decide(Key::Pause, nothing_selected(false)), Action::Nothing);
        assert_eq!(decide(Key::Pause, state(true, false, false)), Action::Nothing);
    }

    #[test]
    fn a_playing_playback_always_wins_over_the_fallback() {
        let s = KeyState { has_selected: false, selected_playing: false, any_playing: true, last_available: true };
        for key in [Key::PlayPause, Key::Pause] {
            assert_eq!(decide(key, s), Action::PausePlaying);
        }
    }

    #[test]
    fn the_opt_in_marker_lives_next_to_the_popup_config() {
        let p = marker_in(std::path::Path::new("/home/x/.config"));
        assert_eq!(p, std::path::Path::new("/home/x/.config/mass-effect-hud/media-keys-owned"));
    }

    #[test]
    fn the_component_path_follows_the_daemons_rule() {
        assert_eq!(component_path("mediacontrol"), "/component/mediacontrol");
        assert_eq!(component_path("org.kde.dolphin.desktop"), "/component/org_kde_dolphin_desktop");
        assert_eq!(component_path("mass-effect-hud"), "/component/mass_effect_hud");
        assert_eq!(component_path("a b|c"), "/component/a_b_c");
    }

    #[test]
    fn the_action_ids_have_the_four_strings_the_daemon_requires() {
        for (action, description, _) in ACTIONS.iter().chain(ARROWS.iter()) {
            let id = action_id(action, description);
            assert_eq!(id.len(), 4);
            assert_eq!(id[0], "mass-effect-hud");
            assert_eq!(id[1], *action);
            assert_eq!(id[3], *description);
        }
    }

    #[test]
    fn the_registered_keys_are_the_right_qt_codes_in_the_daemons_nesting() {
        assert_eq!(ACTIONS[0].2, 16_777_344);
        assert_eq!(ACTIONS[1].2, 16_777_349);
        // Qt::Key_Left = 0x01000012, Qt::Key_Right = 0x01000014
        assert_eq!((ARROWS[0].2, ARROWS[1].2), (0x0100_0012, 0x0100_0014));
        assert_eq!(
            keys(16_777_344),
            vec![(vec![16_777_344, 0, 0, 0],)],
            "one key sequence of four codes, as the daemon itself prints it (busctl: 1 4 16777344 0 0 0)"
        );
    }

    #[test]
    fn the_wire_types_match_what_the_daemon_declares() {
        // doRegister(as), setShortcutKeys(asa(ai)u): checked against `busctl introspect org.kde.kglobalaccel /kglobalaccel`
        let id = action_id("playpause", "x");
        assert_eq!((id.clone(),).to_variant().type_().as_str(), "(as)");
        assert_eq!((id, keys(1), 6u32).to_variant().type_().as_str(), "(asa(ai)u)");
    }

    #[test]
    fn a_pressed_action_name_maps_to_the_right_event() {
        assert_eq!(event_for("playpause"), Some(Event::Media(Key::PlayPause)));
        assert_eq!(event_for("pause"), Some(Event::Media(Key::Pause)));
        assert_eq!(event_for("popup-left"), Some(Event::Arrow(-1)));
        assert_eq!(event_for("popup-right"), Some(Event::Arrow(1)));
        assert_eq!(event_for("something-else"), None);
    }

    #[test]
    fn pauses_arm_the_detector_and_keys_with_no_effect_open_the_widget_at_once() {
        for a in [Action::PauseSelected, Action::PausePlaying] {
            assert!(a.expects_pause() && !a.pops_up_now(), "{a:?} waits for the pause");
        }
        for a in [Action::ShowOnly, Action::Nothing] {
            assert!(a.pops_up_now() && !a.expects_pause(), "{a:?} can do nothing, so the widget opens at once");
        }
        for a in [Action::PlaySelected, Action::ToggleLast] {
            assert!(!a.pops_up_now() && !a.expects_pause(), "{a:?} opens the widget only if it turns out dead");
        }
    }
}
