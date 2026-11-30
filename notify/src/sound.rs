//! Notification sounds (plan N12, owner 2026-11-29): a card that appears plays its `sound-file` or `sound-name`, as Plasma's
//! popups do (research 4.8: libcanberra, in the `[Sounds] Theme` of kdeglobals).
//!
//! * **What plays** (`sound_for`, pure): a local `sound-file` first, else the `sound-name` event looked up in the sound
//!   theme. Nothing when `suppress-sound` is set, while Do Not Disturb is on (Plasma mutes the notification stream then;
//!   the plan says we simply skip it), or when the notification carries neither hint (jobs never do).
//! * **How** (`Canberra`): libcanberra's C API through a few `extern "C"` declarations; the library is the one KDE and GTK
//!   already load (LGPL-2.1-or-later). `ca_context_play` returns at once; libcanberra plays on its own thread.
//! * **The theme** is read from `~/.config/kdeglobals` when the player is first needed (`ocean`, KDE's default, when unset)
//!   and handed to libcanberra, which does not read KDE's config itself.
//!
//! Only the main thread plays (the player lives in a thread-local); a missing libcanberra context just means no sound.

use std::cell::RefCell;
use std::ffi::{c_char, c_int, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use gio::prelude::FileExt;
use normandy_common::kde_settings::parse_kconfig;

use crate::spec::Notification;

/// What a card plays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sound {
    /// A local sound file.
    File(PathBuf),
    /// An event name of the sound theme (`message-new-instant`, `dialog-warning`, ...).
    Event(String),
}

/// KDE's own default when kdeglobals names no `[Sounds] Theme`.
const DEFAULT_THEME: &str = "ocean";

/// The sound a card for `n` plays, or None (see the module comment). A `sound-file` that is not a local path (a remote
/// URL) is not played; the `sound-name` is tried instead.
pub fn sound_for(n: &Notification, dnd_on: bool) -> Option<Sound> {
    if dnd_on || n.suppress_sound {
        return None;
    }
    if let Some(path) = local_path(&n.sound_file) {
        return Some(Sound::File(path));
    }
    let name = n.sound_name.trim();
    (!name.is_empty()).then(|| Sound::Event(name.to_string()))
}

/// `s` as a local path: an absolute path, or a `file:` URL (decoded by GIO). Anything else (`http:`, relative, empty) is None.
fn local_path(s: &str) -> Option<PathBuf> {
    let s = s.trim();
    if s.starts_with('/') {
        Some(PathBuf::from(s))
    } else if s.len() > 5 && s[..5].eq_ignore_ascii_case("file:") {
        gio::File::for_uri(s).path()
    } else {
        None
    }
}

/// `[Sounds] Theme` in the text of a kdeglobals file.
pub fn theme_in(kdeglobals: &str) -> String {
    parse_kconfig(kdeglobals).get("Sounds").and_then(|g| g.get("Theme")).filter(|t| !t.is_empty()).cloned().unwrap_or_else(|| DEFAULT_THEME.to_string())
}

fn theme() -> String {
    theme_in(&std::fs::read_to_string(glib::user_config_dir().join("kdeglobals")).unwrap_or_default())
}

/// libcanberra's context type, opaque.
#[repr(C)]
struct CaContext {
    _private: [u8; 0],
}

#[link(name = "canberra")]
extern "C" {
    fn ca_context_create(c: *mut *mut CaContext) -> c_int;
    fn ca_context_destroy(c: *mut CaContext) -> c_int;
    // Both of these take `key, value, ..., NULL` pairs of C strings after their fixed arguments.
    fn ca_context_change_props(c: *mut CaContext, ...) -> c_int;
    fn ca_context_play(c: *mut CaContext, id: u32, ...) -> c_int;
}

/// One libcanberra context, destroyed on drop.
pub struct Canberra {
    ctx: *mut CaContext,
}

impl Canberra {
    /// A context for `theme`; None when libcanberra cannot make one (no memory, an invalid theme name).
    pub fn new(theme: &str) -> Option<Canberra> {
        let mut ctx: *mut CaContext = std::ptr::null_mut();
        // SAFETY: `ctx` is a valid place for the out pointer; libcanberra either fills it or leaves it null.
        if unsafe { ca_context_create(&mut ctx) } != 0 || ctx.is_null() {
            return None;
        }
        // From here `Drop` frees the context on every path out.
        let canberra = Canberra { ctx };
        let theme = CString::new(theme).ok()?;
        // SAFETY: `ctx` is live; the call reads NUL-terminated strings that outlive it (literals and `theme`) up to the
        // NULL terminator and copies them.
        unsafe {
            ca_context_change_props(
                ctx,
                c"application.name".as_ptr(),
                c"Normandy Notify".as_ptr(),
                c"application.id".as_ptr(),
                c"io.github.terminus_star.NormandyNotify".as_ptr(),
                c"canberra.xdg-theme.name".as_ptr(),
                theme.as_ptr(),
                std::ptr::null::<c_char>(),
            );
        }
        Some(canberra)
    }

    /// Starts `sound`; it plays in the background. False when libcanberra refused (no such event, no sound server).
    pub fn play(&self, sound: &Sound) -> bool {
        let (key, value): (&std::ffi::CStr, CString) = match sound {
            Sound::File(path) => match CString::new(path.as_os_str().as_bytes()) {
                Ok(v) => (c"media.filename", v),
                Err(_) => return false,
            },
            Sound::Event(name) => match CString::new(name.as_str()) {
                Ok(v) => (c"event.id", v),
                Err(_) => return false,
            },
        };
        // SAFETY: `self.ctx` is live (created in `new`, destroyed only in `drop`); the strings are NUL-terminated, outlive
        // the call (which copies them) and end with the NULL terminator libcanberra's variadic list needs.
        unsafe { ca_context_play(self.ctx, 0, key.as_ptr(), value.as_ptr(), std::ptr::null::<c_char>()) == 0 }
    }
}

impl Drop for Canberra {
    fn drop(&mut self) {
        // SAFETY: `ctx` came from `ca_context_create` and is destroyed exactly once, here.
        unsafe {
            ca_context_destroy(self.ctx);
        }
    }
}

thread_local! {
    /// The player, made on first use. `Some(None)`: libcanberra gave no context, so nothing is tried again.
    static PLAYER: RefCell<Option<Option<Canberra>>> = const { RefCell::new(None) };
}

/// Plays the sound of the card that has just appeared for `n`, if it has one (`sound_for`). Failures are only logged, by
/// kind: a file's path is not written to the log.
pub fn play_for(n: &Notification, dnd_on: bool) {
    let Some(sound) = sound_for(n, dnd_on) else { return };
    PLAYER.with(|cell| {
        let mut player = cell.borrow_mut();
        let player = player.get_or_insert_with(|| {
            let made = Canberra::new(&theme());
            if made.is_none() {
                eprintln!("normandy-notify: libcanberra gave no context; notification sounds are off");
            }
            made
        });
        if let Some(player) = player {
            if !player.play(&sound) {
                match &sound {
                    Sound::Event(name) => eprintln!("normandy-notify: could not play the sound {name:?}"),
                    Sound::File(_) => eprintln!("normandy-notify: could not play a notification's sound file"),
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::{parse, NotifyInput};
    use glib::prelude::ToVariant;

    fn note(hints: Vec<(&str, glib::Variant)>) -> Notification {
        let hints = hints.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        parse(&NotifyInput { app_name: "app".into(), summary: "s".into(), hints, expire_timeout: -1, ..Default::default() }, None, None, &|_| false)
    }

    #[test]
    fn a_file_beats_a_name_and_a_name_is_played_when_there_is_no_usable_file() {
        let both = note(vec![("sound-file", "/usr/share/sounds/a.oga".to_variant()), ("sound-name", "bell".to_variant())]);
        assert_eq!(sound_for(&both, false), Some(Sound::File("/usr/share/sounds/a.oga".into())));
        let name = note(vec![("sound-name", "message-new-instant".to_variant())]);
        assert_eq!(sound_for(&name, false), Some(Sound::Event("message-new-instant".into())));
        let remote = note(vec![("sound-file", "https://x.example/a.oga".to_variant()), ("sound-name", "bell".to_variant())]);
        assert_eq!(sound_for(&remote, false), Some(Sound::Event("bell".into())), "a remote file is not fetched, the name is used");
        let remote_only = note(vec![("sound-file", "https://x.example/a.oga".to_variant())]);
        assert_eq!(sound_for(&remote_only, false), None);
    }

    #[test]
    fn nothing_plays_when_suppressed_under_dnd_or_without_a_hint() {
        let loud = vec![("sound-name", "bell".to_variant())];
        assert_eq!(sound_for(&note(loud.clone()), true), None, "Do Not Disturb");
        let mut suppressed = loud;
        suppressed.push(("suppress-sound", true.to_variant()));
        assert_eq!(sound_for(&note(suppressed), false), None, "suppress-sound");
        assert_eq!(sound_for(&note(vec![]), false), None, "no hint, as for every job");
        assert_eq!(sound_for(&note(vec![("sound-name", "  ".to_variant())]), false), None, "a blank name");
    }

    #[test]
    fn only_local_paths_count_as_a_sound_file() {
        assert_eq!(local_path("/a/b.oga"), Some(PathBuf::from("/a/b.oga")));
        assert_eq!(local_path("  /a/b.oga "), Some(PathBuf::from("/a/b.oga")));
        assert_eq!(local_path("file:///a/My%20Sounds/b.oga"), Some(PathBuf::from("/a/My Sounds/b.oga")), "a file URL is decoded");
        assert_eq!(local_path("FILE:///a/b.oga"), Some(PathBuf::from("/a/b.oga")));
        for no in ["", "b.oga", "../b.oga", "http://x/a.oga", "smb://host/a.oga"] {
            assert_eq!(local_path(no), None, "{no:?}");
        }
    }

    #[test]
    fn the_theme_comes_from_kdeglobals_and_defaults_to_kdes_own() {
        assert_eq!(theme_in("[General]\nColorScheme=X\n[Sounds]\nTheme=steam\n"), "steam");
        assert_eq!(theme_in("[Sounds]\nTheme=\n"), "ocean");
        assert_eq!(theme_in("[General]\nx=1\n"), "ocean");
        assert_eq!(theme_in(""), "ocean");
    }

    #[test]
    fn a_context_can_be_made_and_dropped_without_a_sound_server() {
        // Making a context opens no audio connection; only playing does.
        let c = Canberra::new("ocean").expect("libcanberra makes a context");
        drop(c);
        assert!(Canberra::new("a\0b").is_none(), "a theme name with a NUL is refused, not passed to C");
    }

    /// Plays the theme's "bell" for real (needs a sound server and the speakers on): `cargo test -p normandy-notify -- --ignored bell`.
    #[test]
    #[ignore]
    fn bell_is_audible() {
        let c = Canberra::new(&theme()).expect("context");
        assert!(c.play(&Sound::Event("bell".into())), "libcanberra refused the bell");
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
}
