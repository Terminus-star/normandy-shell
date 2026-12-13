//! MPRIS media-player client: finds every player on the session bus, tracks what each one is
//! playing, and sends transport commands (play/pause, next, previous) to the selected one.
//!
//! Event-driven, no polling: the bus tells us when a player appears or disappears
//! (NameOwnerChanged), when its properties change (PropertiesChanged) and when it seeks
//! (Seeked). MPRIS has no "position changed" signal, so the playback position is stored as
//! (value at the last signal, when it was taken) and extrapolated with the playback rate
//! while the state is Playing - the caller only has to redraw, nothing here ticks.
//!
//! All I/O is asynchronous on the GLib main loop (`call_future` + `spawn_future_local`), so a
//! player that hangs can't freeze the HUD; everything here runs on the main thread.

use gdk_pixbuf::Pixbuf;
use gtk::gio::{self, prelude::*};
use gtk::glib;
use std::cell::{Cell, Ref, RefCell};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use crate::compositor::{self, WindowHint};

const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";
// playerctld is a proxy that re-exports whichever real player was active last; listing it
// next to the real players would show the same track twice.
const PLAYERCTLD: &str = "org.mpris.MediaPlayer2.playerctld";
const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";
/// MPRIS-PRIME's own developer/tab-management interface (host: `Dev`): Discard, Forget, ReloadExtension.
const DEV_IFACE: &str = "org.mpris_prime.Dev";
/// Bus-name prefix of every MPRIS-PRIME tab entry.
const PRIME_PREFIX: &str = "org.mpris.MediaPlayer2.mpris_prime.";
const ROOT_IFACE: &str = "org.mpris.MediaPlayer2";
const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";
const BUS_NAME: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
const CALL_TIMEOUT_MS: i32 = 2000;
/// How long after the MPRIS `Raise` calls the compositor is asked to focus the window: a
/// browser needs a moment to switch tabs first, and the window title the compositor matches on
/// changes with the tab.
const RAISE_SETTLE_MS: u64 = 150;
/// The HUD-run loop (see `MediaState::soft_loop_due`): how often the end of the video is checked,
/// how long before the end it jumps back, and how long it ignores the same video afterwards.
const SOFT_LOOP_TICK_MS: u64 = 250;
/// How long after Play the HUD waits for something to be playing before it falls back to the last playback that was.
const FALLBACK_CHECK_MS: u64 = 1000;
/// How often a press that is waiting for a tab to wake is checked again.
const WAKE_POLL_MS: u64 = 500;
/// How long a Play for a tab that is loading, being woken or not responding is waited for before it counts as dead
/// (the extension itself gives up reviving a tab after 20 s).
const WAKE_PATIENCE: Duration = Duration::from_secs(30);
/// How long a tab that still reports "asleep" after a Play is waited for: its wake-up should start within moments.
const ASLEEP_PATIENCE: Duration = Duration::from_secs(5);
/// How long a tab that reports ready (or an entry of another program) is given to start playing after a Play. A
/// healthy page can take two or three seconds (buffering, an ad, a slow network); it is not "dead" before this.
const READY_PATIENCE: Duration = Duration::from_secs(4);
/// A ready tab that did not start in `READY_PATIENCE` gets one strike; a second one within this window makes the press
/// count as dead and lets the selection fall back. One slow start must not move the selection away from a good page.
const STRIKE_WINDOW: Duration = Duration::from_secs(120);
/// How many playbacks `MediaState::played` remembers.
const PLAYED_KEEP: usize = 8;
/// How long a playback that started nothing is kept out of the fallbacks.
const DEAD_MEMORY: Duration = Duration::from_secs(600);
const SOFT_LOOP_LEAD_US: i64 = 800_000;
const SOFT_LOOP_COOLDOWN: Duration = Duration::from_secs(5);

/// Side length, in pixels, cover art is decoded to. The panel shows it at half this size, so
/// it stays sharp on a 2x display; it is stretched to a square like the original skin does.
const ART_PX: i32 = 140;

type Props = HashMap<String, glib::Variant>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Playing,
    Paused,
    Stopped,
}

/// MPRIS `LoopStatus`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Loop {
    None,
    Track,
    Playlist,
}

impl Loop {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "None" => Some(Self::None),
            "Track" => Some(Self::Track),
            "Playlist" => Some(Self::Playlist),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Track => "Track",
            Self::Playlist => "Playlist",
        }
    }

    /// The order a repeated press steps through: playlist -> video (track) -> off -> playlist.
    pub fn next(self) -> Self {
        match self {
            Self::None => Self::Playlist,
            Self::Playlist => Self::Track,
            Self::Track => Self::None,
        }
    }

    /// Like `next`, but for a playback that may have no playlist: then "loop the playlist" means
    /// nothing, so the first press goes straight to looping the video (video -> off -> video).
    pub fn next_in(self, playlist: bool) -> Self {
        match (self, playlist) {
            (Self::None, false) => Self::Track,
            (Self::Playlist, false) => Self::None,
            _ => self.next(),
        }
    }
}

/// What a browser tab says it can do, from the `prime:can_loop` / `prime:can_shuffle` /
/// `prime:can_playlist_loop` metadata keys of an MPRIS-PRIME entry (the browser extension). MPRIS has
/// no property for these, and an entry that merely HAS `LoopStatus` / `Shuffle` looks capable even
/// on a page where the buttons would do nothing, so for such an entry these keys decide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PrimeCaps {
    loop_: bool,
    shuffle: bool,
    playlist_loop: bool,
}

pub struct Player {
    /// Well-known bus name, e.g. `org.mpris.MediaPlayer2.firefox.instance_1_735`. Unique per
    /// running player and what commands are addressed to.
    pub bus_name: String,
    /// The unique connection name (":1.735") that currently owns `bus_name`. Signals carry
    /// THIS as their sender, never the well-known name, so it is how signals find their player.
    owner: String,
    pub identity: String,
    /// MPRIS `DesktopEntry` ("brave-browser"): the app's desktop-file id, which is usually also
    /// its window's class / app id, so it is how the compositor backends find the window.
    desktop_entry: String,
    /// The player says it can be told to quit (MPRIS `CanQuit`): the widget's X then offers `Quit` (see `quittable`).
    can_quit: bool,
    pub status: Status,
    pub title: String,
    pub artist: String,
    pub album: String,
    art_url: String,
    pub art: Option<Pixbuf>,
    /// A download of `art_url` is in flight / already failed, so it isn't started again on
    /// every property change.
    art_fetching: bool,
    art_failed: bool,
    /// When `art_url` last changed: which entry's cover is the freshest (see `pick_art`).
    art_changed: Instant,
    pub length_us: i64,
    /// `kde:pid` of the metadata (set by plasma-browser-integration): the PID of the browser it
    /// speaks for, which is how its entry is matched to the browser's own native entry.
    kde_pid: Option<u32>,
    /// `mprisence:browser` of the metadata ("chromium" / "firefox"), set by the bridge only.
    browser_tag: String,
    /// PID of the process that owns this entry's bus connection.
    conn_pid: Option<u32>,
    /// MPRIS CanGoNext / CanGoPrevious: browsers and single-track players often report false.
    pub can_next: bool,
    pub can_previous: bool,
    /// What can_next / can_previous last said while the player was Playing. Browsers drop both
    /// to false while PAUSED even inside a playlist, so the buttons use this while paused.
    skip_next_when_playing: bool,
    skip_previous_when_playing: bool,
    /// MPRIS CanSeek, and `mpris:trackid` (the object path SetPosition needs).
    can_seek: bool,
    trackid: String,
    /// LoopStatus / Shuffle as reported; None when the player doesn't have the property.
    loop_status: Option<Loop>,
    shuffle: Option<bool>,
    /// MPRIS Volume (0.0..=1.0) of this player's own output, as reported; None when the player has no such property.
    volume: Option<f64>,
    /// The `prime:can_*` capability keys of an MPRIS-PRIME entry; None for every other entry.
    prime: Option<PrimeCaps>,
    /// `prime:pid` of an MPRIS-PRIME entry: the browser process the tab belongs to, which is how the
    /// browser's own entry and Plasma Integration's are recognised as the same browser's (see `superseded`).
    prime_pid: Option<u32>,
    /// `prime:phase` of an MPRIS-PRIME entry: what the BROWSER says about the tab ("ready", "loading", "asleep",
    /// "reviving", "stuck"); empty for every other entry.
    phase: String,
    /// `xesam:url` of the metadata (browser entries): a YouTube playlist has `list=` in it.
    url: String,
    /// A bridge entry's title as it arrived (a doubling collapsed): tells "the same text sent again"
    /// from a new title, whose glued-on previous title `strip_stale_prefix` removes. `title` is the cleaned one.
    raw_title: String,
    /// A loop the HUD runs itself for a playback no entry can loop (see `MediaState::soft_loop_due`),
    /// and when it last jumped back, so one end of the video causes one jump.
    soft_loop: bool,
    soft_jump: Option<Instant>,
    position_us: i64,
    stamp: Instant,
    rate: f64,
}

/// Where an entry comes from. Browsers show up on the bus several times at once, and each
/// source knows different things: see MediaState::current_view for how they are combined.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// mprisence's browser bridge: one entry per tab, with art URL, but cannot skip.
    Bridge,
    /// plasma-browser-integration: clean title and a local art file, cannot skip.
    Pbi,
    /// The player itself (Brave/Floorp's own entry, Spotify, ...): can skip, often no art.
    Native,
}

impl Player {
    /// An entry that is not worth listing as a playback:
    /// - stopped with no title and no length: browsers keep their own entry on the bus after
    ///   the last media tab closes, as exactly this;
    /// - a bridge entry with no track length: the bridge falls back to scraping the page title
    ///   and site name for pages that have no media session (seen live: a Floorp tab reporting
    ///   "Playing" with no length, no artist and the page title) while the browser's own entry
    ///   disagreed. Real tracks the bridge knows about carry a length. Cost: a bridge-only live
    ///   stream (no length) isn't listed; the browser's own entry still covers it.
    fn is_blank(&self) -> bool {
        let empty = self.status == Status::Stopped && self.title.is_empty() && self.length_us <= 0;
        let unknown_bridge_page = self.kind() == Kind::Bridge && self.length_us <= 0;
        empty || unknown_bridge_page
    }

    fn kind(&self) -> Kind {
        if self.bus_name.contains("mprisence_web") {
            Kind::Bridge
        } else if self.kde_pid.is_some() || self.bus_name.contains("plasma-browser-integration") {
            Kind::Pbi
        } else {
            Kind::Native
        }
    }

    fn new(bus_name: String, owner: String, identity: String) -> Self {
        Self {
            bus_name,
            owner,
            identity,
            desktop_entry: String::new(),
            can_quit: false,
            status: Status::Stopped,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            art_url: String::new(),
            art: None,
            art_fetching: false,
            art_failed: false,
            art_changed: Instant::now(),
            length_us: 0,
            kde_pid: None,
            browser_tag: String::new(),
            conn_pid: None,
            can_next: true,
            can_previous: true,
            skip_next_when_playing: false,
            skip_previous_when_playing: false,
            can_seek: false,
            trackid: String::new(),
            loop_status: None,
            shuffle: None,
            volume: None,
            prime: None,
            prime_pid: None,
            phase: String::new(),
            url: String::new(),
            raw_title: String::new(),
            soft_loop: false,
            soft_jump: None,
            position_us: 0,
            stamp: Instant::now(),
            rate: 1.0,
        }
    }

    fn position_now_us(&self) -> f64 {
        let mut pos = self.position_us as f64;
        if self.status == Status::Playing {
            pos += self.stamp.elapsed().as_micros() as f64 * self.rate;
        }
        pos
    }

    /// Where playback is now, in microseconds (extrapolated while playing).
    pub fn position_now(&self) -> i64 {
        self.position_now_us() as i64
    }

    /// Loop and shuffle are used only from entries known to act on them. The mprisence bridge
    /// reports LoopStatus="None" and Shuffle=false but ignores writes (tried live: the value
    /// read back unchanged), so offering the buttons on its account would be a dead control.
    ///
    /// An MPRIS-PRIME entry states what its tab can really do (`prime:can_*`), and that decides:
    /// the property being there proves nothing, since the host exposes both on every tab.
    fn supports_loop(&self) -> bool {
        match self.prime {
            Some(caps) => caps.loop_ && self.loop_status.is_some(),
            None => self.loop_status.is_some() && self.kind() != Kind::Bridge,
        }
    }

    fn supports_shuffle(&self) -> bool {
        match self.prime {
            Some(caps) => caps.shuffle && self.shuffle.is_some(),
            None => self.shuffle.is_some() && self.kind() != Kind::Bridge,
        }
    }

    /// This entry plays from a playlist: its page url has a `list=` (YouTube), or it was seen
    /// able to skip (browsers report CanGoNext/CanGoPrevious true only inside a playlist). An
    /// MPRIS-PRIME entry says so itself: it reports Next/Previous as available on almost every tab
    /// (a plain page can skip to its end), which says nothing about a playlist.
    fn in_playlist(&self) -> bool {
        match self.prime {
            Some(caps) => caps.playlist_loop,
            None => self.url.contains("list=") || self.skip_next() || self.skip_previous(),
        }
    }

    /// Playback progress 0.0..=1.0, or None when the player reports no usable length (live
    /// streams, or a player that never sets `mpris:length`).
    pub fn progress(&self) -> Option<f64> {
        if self.length_us <= 0 {
            return None;
        }
        Some((self.position_now_us() / self.length_us as f64).clamp(0.0, 1.0))
    }

    /// Freezes the extrapolated position into the stored one. Must run BEFORE the status or
    /// rate changes: otherwise the time already elapsed would be re-counted at the new rate
    /// (or, on a pause, the position would keep running forward from the old stamp).
    fn rebase(&mut self) {
        self.position_us = self.position_now_us() as i64;
        self.stamp = Instant::now();
    }

    fn set_position(&mut self, us: i64) {
        self.position_us = us;
        self.stamp = Instant::now();
    }

    /// Applies a property dictionary (a full GetAll result, or the changed part of a
    /// PropertiesChanged). Returns true when the position should be re-read from the player,
    /// i.e. the status or the track changed - the signal itself doesn't carry the new position.
    fn apply(&mut self, props: &Props) -> bool {
        let mut refetch = false;
        for (key, value) in props {
            match key.as_str() {
                "PlaybackStatus" => {
                    if let Some(s) = value.get::<String>() {
                        self.rebase();
                        self.status = match s.as_str() {
                            "Playing" => Status::Playing,
                            "Paused" => Status::Paused,
                            _ => Status::Stopped,
                        };
                        refetch = true;
                    }
                }
                "Rate" => {
                    if let Some(r) = value.get::<f64>() {
                        self.rebase();
                        self.rate = r;
                    }
                }
                "Position" => {
                    if let Some(us) = value.get::<i64>() {
                        self.set_position(us);
                    }
                }
                "CanSeek" => self.can_seek = value.get::<bool>().unwrap_or(false),
                "LoopStatus" => self.loop_status = value.get::<String>().and_then(|s| Loop::parse(&s)),
                "Shuffle" => self.shuffle = value.get::<bool>(),
                "Volume" => self.volume = value.get::<f64>().filter(|v| v.is_finite()),
                "CanGoNext" => self.can_next = value.get::<bool>().unwrap_or(true),
                "CanGoPrevious" => self.can_previous = value.get::<bool>().unwrap_or(true),
                "Metadata" => {
                    self.apply_metadata(value);
                    refetch = true;
                }
                _ => {}
            }
        }
        // After the loop, so the order of PlaybackStatus and CanGo* inside one batch can't matter.
        if self.status == Status::Playing {
            self.skip_next_when_playing = self.can_next;
            self.skip_previous_when_playing = self.can_previous;
        }
        refetch
    }

    /// Whether Next / Previous should be offered: what the player says, or, while it is merely
    /// paused, what it said last time it was playing (it reports false for a pause).
    pub fn skip_next(&self) -> bool {
        self.can_next || (self.status == Status::Paused && self.skip_next_when_playing)
    }

    pub fn skip_previous(&self) -> bool {
        self.can_previous || (self.status == Status::Paused && self.skip_previous_when_playing)
    }

    fn apply_metadata(&mut self, value: &glib::Variant) {
        let Some(md) = value.get::<Props>() else {
            return;
        };
        let text = |key: &str| md.get(key).and_then(|v| v.get::<String>()).unwrap_or_default();
        let title = text("xesam:title");
        if self.kind() == Kind::Bridge {
            let raw = undouble_title(&title);
            // The same bridge text again (a position or status update re-sends the metadata) keeps
            // the cleaned title; a new one may have the previous title glued in front of it.
            if raw != self.raw_title || self.title.is_empty() {
                self.title = strip_stale_prefix(&self.title, &raw);
                self.raw_title = raw;
            }
        } else {
            self.title = title;
        }
        self.album = text("xesam:album");
        // The bridge's own browser tag, or the one an MPRIS-PRIME entry carries ("brave", ...).
        self.browser_tag = Some(text("mprisence:browser")).filter(|t| !t.is_empty()).unwrap_or_else(|| text("prime:browser"));
        self.prime_pid = md.get("prime:pid").and_then(|v| v.get::<u32>());
        self.phase = text("prime:phase");
        // The tab's capabilities, only on an MPRIS-PRIME entry (any of the keys present marks it).
        let flag = |key: &str| md.get(key).and_then(|v| v.get::<bool>());
        self.prime = match (flag("prime:can_loop"), flag("prime:can_shuffle"), flag("prime:can_playlist_loop")) {
            (None, None, None) => None,
            (l, s, p) => Some(PrimeCaps { loop_: l.unwrap_or(false), shuffle: s.unwrap_or(false), playlist_loop: p.unwrap_or(false) }),
        };
        // mpris:trackid is an object path ('o'), not a string, so read it with str().
        let trackid = md.get("mpris:trackid").and_then(|v| v.str().map(String::from)).unwrap_or_default();
        let url = text("xesam:url");
        // A different video (the bridge's track id and the page url both change with it, e.g. when
        // YouTube autoplays the next one) ends a loop the HUD is running for this one.
        if (!self.trackid.is_empty() && self.trackid != trackid) || (!self.url.is_empty() && self.url != url) {
            self.soft_loop = false;
        }
        self.trackid = trackid;
        self.url = url;
        self.kde_pid = md.get("kde:pid").and_then(|v| v.get::<i32>()).and_then(|n| u32::try_from(n).ok());
        // xesam:artist is an array of strings in the spec, but some players send a plain string.
        self.artist = md
            .get("xesam:artist")
            .and_then(|v| v.get::<Vec<String>>().map(|a| a.join(", ")).or_else(|| v.get::<String>()))
            .unwrap_or_default();
        // mpris:length is an int64 in the spec; tolerate the unsigned/32-bit variants seen in the wild.
        self.length_us = md
            .get("mpris:length")
            .and_then(|v| {
                v.get::<i64>()
                    .or_else(|| v.get::<u64>().map(|n| n as i64))
                    .or_else(|| v.get::<i32>().map(i64::from))
                    .or_else(|| v.get::<u32>().map(i64::from))
            })
            .unwrap_or(0);

        let art_url = text("mpris:artUrl");
        if art_url != self.art_url {
            // Local files load right away; https URLs are downloaded by Media::ensure_art.
            self.art = load_art(&art_url);
            self.art_url = art_url;
            self.art_fetching = false;
            self.art_failed = false;
            self.art_changed = Instant::now();
        }
    }

    /// An https cover that is still to be downloaded (or is downloading): there is no picture
    /// YET, as opposed to a file cover that failed to load or a download that failed.
    fn art_pending(&self) -> bool {
        self.art.is_none() && !self.art_failed && self.art_url.starts_with("https://")
    }
}

/// Entries whose art changed within this long of each other count as updating together.
const ART_TIE: Duration = Duration::from_secs(1);

/// The cover to show: the one from the entry whose art URL changed most recently, because an
/// entry that keeps an older URL is describing an earlier track (plasma-browser-integration
/// updates the title first and the artwork later, so for a while it has the new title with the
/// old cover). Entries changing within `ART_TIE` of the freshest tie, and the order of `members`
/// breaks the tie. If the freshest tier has no picture yet (an https download in flight) there is
/// no cover rather than an older entry's; if its pictures all failed, the next tier is tried.
fn pick_art(members: &[&Player]) -> Option<Pixbuf> {
    let mut left: Vec<&Player> = members.iter().copied().filter(|p| !p.art_url.is_empty()).collect();
    while let Some(newest) = left.iter().map(|p| p.art_changed).max() {
        let (tier, rest): (Vec<&Player>, Vec<&Player>) =
            left.into_iter().partition(|p| newest.duration_since(p.art_changed) <= ART_TIE);
        if let Some(art) = tier.iter().find_map(|p| p.art.clone()) {
            return Some(art);
        }
        if tier.iter().any(|p| p.art_pending()) {
            return None;
        }
        left = rest;
    }
    None
}

/// Where a relative seek lands: `pos + delta`, kept inside 0..=length (a seek to exactly the end
/// would just finish the track, so it stops a little short of it).
fn relative_seek_target(pos: i64, delta: i64, length: i64) -> i64 {
    (pos + delta).clamp(0, (length - 500_000).max(0))
}

/// "m:ss", or "h:mm:ss" from one hour up. Negative values show as zero.
pub fn format_clock(us: i64) -> String {
    let total = (us.max(0) / 1_000_000) as u64;
    let (h, m, sec) = (total / 3600, (total / 60) % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{sec:02}")
    } else {
        format!("{m}:{sec:02}")
    }
}

/// The bridge can glue the PREVIOUS title of a playlist in front of the new one (seen live: a tab that
/// moved to the next item sent "Violet Evergarden Ost - Never Coming Back (1 Hour Extended)[東方]
/// Touhou Alternative Hiphop Chillout Mix" for the Touhou mix, and the widget, which cuts long
/// titles, only showed the Violet Evergarden part). When the title the HUD had for this entry is the
/// start of the new one and nothing separates them, only the rest is the new title.
///
/// The conditions keep real titles safe: "Song" then "Song (Remix)" has a space at the join, and a
/// rest shorter than 3 characters ("Song" then "Song2") is not a title.
fn strip_stale_prefix(previous: &str, new: &str) -> String {
    if previous.chars().count() >= 3 && new.len() > previous.len() && new.starts_with(previous) {
        let rest = &new[previous.len()..];
        if !rest.starts_with(char::is_whitespace) && rest.chars().count() >= 3 {
            return rest.to_string();
        }
    }
    new.to_string()
}

/// Some bridges send the title twice back to back, differing only in case ("Song (feat. X)Song
/// (feat. x)"). Returns one copy when the text is exactly such a doubling, otherwise unchanged.
fn undouble_title(title: &str) -> String {
    for (k, _) in title.char_indices().skip(3) {
        let (left, right) = title.split_at(k);
        if left.to_lowercase() == right.to_lowercase() {
            return left.to_string();
        }
    }
    title.to_string()
}

/// The video id of a YouTube page url (`watch?v=ID...` or `youtu.be/ID`), if it is one.
fn youtube_id(url: &str) -> Option<String> {
    let id = if let Some(rest) = url.split_once("v=").map(|(_, r)| r) {
        rest
    } else {
        url.split_once("youtu.be/")?.1
    };
    let id: String = id.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    (id.len() >= 6).then_some(id)
}

/// A title reduced to what identifies the content, for comparing the entries of one playback:
/// lower case, without the " - YouTube" tail a browser's own entry adds.
fn title_key(title: &str) -> String {
    let mut key = title.trim().to_lowercase();
    for tail in [" - youtube music", " - youtube"] {
        if let Some(stripped) = key.strip_suffix(tail) {
            key = stripped.trim_end().to_string();
        }
    }
    key
}

/// Whether two titles describe the same thing: equal once normalised, or one contained in the
/// other ("Feather" in "Nujabes - Feather"). Empty or very short keys agree with nothing.
fn titles_agree(a: &str, b: &str) -> bool {
    let (a, b) = (title_key(a), title_key(b));
    a.chars().count() >= 3 && b.chars().count() >= 3 && (a == b || a.contains(&b) || b.contains(&a))
}

/// Cover art from a local `file://` URL (what plasma-browser-integration provides). Anything
/// else is None here: https art is downloaded to a local file by `fetch_art` and loaded from
/// there, and with no art at all the panel shows the skin's ring placeholder.
fn load_art(url: &str) -> Option<Pixbuf> {
    if !url.starts_with("file://") {
        return None;
    }
    load_art_file(&gio::File::for_uri(url).path()?)
}

/// Downloads an `https://` art URL (once; later calls reuse the file) and loads it. Uses the
/// `curl` binary because GIO here has no HTTP backend. Locked down: https only (also across
/// redirects), at most 5 MB, 10 s, no shell involved, arguments passed as a list. The file goes
/// in the runtime dir (tmpfs, emptied at logout), named by a hash of the URL.
async fn fetch_art(url: &str) -> Option<Pixbuf> {
    if !url.starts_with("https://") {
        return None;
    }
    let dir = glib::user_runtime_dir().join("normandy-hud-art");
    std::fs::create_dir_all(&dir).ok()?;
    let mut hasher = DefaultHasher::new();
    url.hash(&mut hasher);
    let file = dir.join(format!("{:016x}.img", hasher.finish()));
    if !file.exists() {
        let part = file.with_extension("part");
        let argv: Vec<&OsStr> = vec![
            OsStr::new("curl"),
            OsStr::new("--silent"),
            OsStr::new("--fail"),
            OsStr::new("--location"),
            OsStr::new("--proto"),
            OsStr::new("=https"),
            OsStr::new("--proto-redir"),
            OsStr::new("=https"),
            OsStr::new("--max-time"),
            OsStr::new("10"),
            OsStr::new("--max-filesize"),
            OsStr::new("5000000"),
            OsStr::new("--output"),
            part.as_os_str(),
            OsStr::new("--url"),
            OsStr::new(url),
        ];
        let child = gio::Subprocess::newv(&argv, gio::SubprocessFlags::STDERR_SILENCE).ok()?;
        child.wait_check_future().await.ok()?;
        std::fs::rename(&part, &file).ok()?;
    }
    load_art_file(&file)
}

fn load_art_file(path: &Path) -> Option<Pixbuf> {
    // Decoded at native size (not pre-scaled to a square): the black bars have to be found
    // and removed first, otherwise a 4:3 thumbnail with bars gets squashed into the square.
    let full = Pixbuf::from_file(path).ok()?;
    let (x, y, w, h) = art_crop_rect(&full);
    let content = full.new_subpixbuf(x, y, w, h);
    // Centre-crop to a square rather than stretching, so the picture is never distorted.
    let side = w.min(h);
    let square = content.new_subpixbuf((w - side) / 2, (h - side) / 2, side, side);
    square.scale_simple(ART_PX, ART_PX, gdk_pixbuf::InterpType::Bilinear)
}

/// Largest channel value still counted as "black" when looking for letterbox bars. Bars in
/// JPEG thumbnails aren't pure 0 (compression noise), so a small margin is needed.
const BLACK_MAX: u8 = 24;
/// A row/column is a bar when at most this share of its pixels is non-black (a few stray
/// pixels, e.g. a watermark, shouldn't keep a bar alive).
const BAR_NONBLACK_TOLERANCE: f64 = 0.02;
/// If removing the bars would leave less than this share of the image's area, the picture is
/// treated as genuinely dark artwork and left whole.
const MIN_CONTENT_AREA_SHARE: f64 = 0.4;

fn art_crop_rect(pixbuf: &Pixbuf) -> (i32, i32, i32, i32) {
    let bytes = pixbuf.read_pixel_bytes();
    content_rect(
        &bytes,
        pixbuf.width() as usize,
        pixbuf.height() as usize,
        pixbuf.rowstride() as usize,
        pixbuf.n_channels() as usize,
    )
}

/// The (x, y, w, h) of the picture inside any black bars on its edges, found by walking
/// inward from each side until a row/column has real content. Returns the whole image when
/// there are no bars, when it is all black, or when cropping would remove too much (see
/// MIN_CONTENT_AREA_SHARE). Works on raw pixel bytes so it can be unit-tested.
fn content_rect(px: &[u8], w: usize, h: usize, rowstride: usize, channels: usize) -> (i32, i32, i32, i32) {
    let whole = (0, 0, w as i32, h as i32);
    if w == 0 || h == 0 || channels < 3 {
        return whole;
    }
    let dark = |x: usize, y: usize| {
        let i = y * rowstride + x * channels;
        px[i] <= BLACK_MAX && px[i + 1] <= BLACK_MAX && px[i + 2] <= BLACK_MAX
    };
    // Is this row (restricted to columns x0..x1) all black, give or take the tolerance?
    let row_is_bar = |y: usize, x0: usize, x1: usize| {
        let lit = (x0..x1).filter(|&x| !dark(x, y)).count();
        (lit as f64) <= BAR_NONBLACK_TOLERANCE * (x1 - x0) as f64
    };
    let col_is_bar = |x: usize, y0: usize, y1: usize| {
        let lit = (y0..y1).filter(|&y| !dark(x, y)).count();
        (lit as f64) <= BAR_NONBLACK_TOLERANCE * (y1 - y0) as f64
    };

    let mut top = 0;
    while top < h && row_is_bar(top, 0, w) {
        top += 1;
    }
    if top == h {
        return whole; // all black
    }
    let mut bottom = h; // exclusive
    while bottom > top + 1 && row_is_bar(bottom - 1, 0, w) {
        bottom -= 1;
    }
    let mut left = 0;
    while left < w && col_is_bar(left, top, bottom) {
        left += 1;
    }
    let mut right = w; // exclusive
    while right > left + 1 && col_is_bar(right - 1, top, bottom) {
        right -= 1;
    }

    let (cw, ch) = (right - left, bottom - top);
    if ((cw * ch) as f64) < MIN_CONTENT_AREA_SHARE * (w * h) as f64 {
        return whole;
    }
    (left as i32, top as i32, cw as i32, ch as i32)
}

/// Track lengths of the same playback differ between entries: the bridge cuts the length to
/// whole milliseconds (308105000 vs the browser's 308105578), and plasma-browser-integration
/// was seen reporting it rounded to whole SECONDS for a moment after a track change (260000000
/// vs 260109931, then the exact value ~0.2 s later; with a 100 ms tolerance that briefly showed
/// one track as two playbacks). 1 s covers that; entries are also required to be the same
/// browser (see `same_session`), so a coincidence needs two different tracks of one browser to
/// be within a second of each other.
const LENGTH_TOLERANCE_US: i64 = 1_000_000;

/// Two entries are the same playback session when they carry the same (non-zero) track
/// length (within LENGTH_TOLERANCE_US) AND either one is a bridge entry or they are the same browser, i.e. the extension
/// entry's `kde:pid` is the PID that owns the other entry. (A track length equal to the
/// microsecond is a very strong signal; without the extra condition two unrelated players
/// that happen to share a length would be merged.)
fn same_session(a: &Player, b: &Player) -> bool {
    let linked = |pbi: &Player, other: &Player| pbi.kde_pid.is_some() && pbi.kde_pid == other.conn_pid;
    let same_browser = linked(a, b) || linked(b, a);
    // The extension entry's length can be plain wrong (seen live: 116 s and a matching
    // position of 87 s, against 4524 s for Brave's own entry and the bridge, for the same
    // titled video), which split one playback into two. The extension's own PID link to the
    // other entry plus an agreeing title is stronger evidence than the length, so it wins.
    if same_browser && titles_agree(&a.title, &b.title) {
        return true;
    }
    if a.length_us <= 0 || (a.length_us - b.length_us).abs() > LENGTH_TOLERANCE_US {
        return false;
    }
    if a.kind() == Kind::Bridge || b.kind() == Kind::Bridge {
        return browsers_compatible(a, b);
    }
    same_browser
}

/// "chromium" or "firefox" when it can be told: from the bridge's own tag, or from the
/// browser name in a native entry's bus name. None when unknown (extension entry, other apps).
fn browser_family(p: &Player) -> Option<&'static str> {
    let hint = if p.browser_tag.is_empty() { p.bus_name.to_lowercase() } else { p.browser_tag.to_lowercase() };
    if hint.contains("firefox") || hint.contains("floorp") {
        Some("firefox")
    } else if ["chrom", "brave", "vivaldi", "opera", "edge"].iter().any(|n| hint.contains(n)) {
        Some("chromium")
    } else {
        None
    }
}

/// An entry the widget's X may send `Quit` to: it says it can quit, and it is not a web browser. Quitting a browser
/// would close every tab and window it has, so a browser entry (its own, or a plasma-browser-integration / mprisence
/// bridge entry) never qualifies; browser tabs are closed through MPRIS-PRIME's `CloseTab` instead.
fn quittable(p: &Player) -> bool {
    let named_browser = || {
        let names = format!("{} {}", p.desktop_entry, p.identity).to_lowercase();
        ["firefox", "floorp", "chrom", "brave", "vivaldi", "opera", "edge", "librewolf", "zen"].iter().any(|n| names.contains(n))
    };
    p.can_quit && p.kind() == Kind::Native && browser_family(p).is_none() && !named_browser()
}

/// Two entries can only be one playback if they are not known to be different browsers
/// (a Firefox-family player playing the same-length track as a Chromium tab is a coincidence).
fn browsers_compatible(a: &Player, b: &Player) -> bool {
    match (browser_family(a), browser_family(b)) {
        (Some(x), Some(y)) => x == y,
        _ => true,
    }
}

fn group_status(players: &[Player], group: &[usize]) -> Status {
    let any = |s: Status| group.iter().any(|&i| players[i].status == s);
    if any(Status::Playing) {
        Status::Playing
    } else if any(Status::Paused) {
        Status::Paused
    } else {
        Status::Stopped
    }
}

/// The three facts the HUD's own Play/Pause and Pause keys decide from (see `mediakeys::decide`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyState {
    /// a playback is selected (shown in the widget)
    pub has_selected: bool,
    /// the selected playback is playing
    pub selected_playing: bool,
    /// at least one playback, selected or not, is playing
    pub any_playing: bool,
    /// some entry exists that the Play/Pause key can toggle even though nothing is selected
    pub last_available: bool,
}

/// What the widget shows for the selected playback: the best of every merged entry.
pub struct View {
    pub identity: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art: Option<Pixbuf>,
    pub status: Status,
    pub progress: Option<f64>,
    /// Position and length (microseconds) of the entry the progress comes from; length is 0
    /// when unknown.
    pub position_us: i64,
    pub length_us: i64,
    /// Some entry can seek and the length is known: enables the +-10 s buttons.
    pub can_seek: bool,
    pub can_next: bool,
    pub can_previous: bool,
    /// None = no entry of this playback supports it (the button is dimmed).
    pub loop_mode: Option<Loop>,
    pub shuffle: Option<bool>,
    /// The shown player's own volume (0.0..=1.0); None = no entry of this playback exposes it (no slider is offered).
    pub volume: Option<f64>,
    /// What the browser says about the tab: "ready", "loading", "asleep", "reviving" or "stuck". Empty when the
    /// playback is not a browser tab of MPRIS-PRIME (nothing is known, and the tab buttons are not offered).
    pub phase: String,
    /// The X button can close it: an MPRIS-PRIME tab (the browser closes the tab) or mpv (it quits).
    pub closable: bool,
}

/// The volume (0.0..=1.0) that x (widget pixels) means on a slider spanning `x0` to `x0 + width`; clamped, so a drag that
/// leaves the slider sideways still means silent or full.
pub fn volume_at(x: f64, x0: f64, width: f64) -> f64 {
    if width <= 0.0 || !x.is_finite() {
        return 0.0;
    }
    ((x - x0) / width).clamp(0.0, 1.0)
}

/// The words the browser extension reports for a tab (`prime:phase`).
fn phase_known(phase: &str) -> bool {
    matches!(phase, "ready" | "loading" | "asleep" | "reviving" | "stuck")
}

/// A phase in which a tab may be about to start playing on its own: asleep (a Play wakes it), loading, being woken or
/// not responding. A Play sent to such a tab is waited for instead of being given up on after a second.
pub fn phase_is_waking(phase: &str) -> bool {
    matches!(phase, "asleep" | "loading" | "reviving" | "stuck")
}

/// A phase that is a wait in progress: the widget shows the orbiting circle for these.
pub fn phase_is_busy(phase: &str) -> bool {
    matches!(phase, "loading" | "reviving" | "stuck")
}

/// The line the widget shows instead of the album while the tab is not simply ready, so downtime is visible: what
/// the browser reports (`prime:phase`) in words. None for "ready", for an unknown word and for no report at all.
pub fn phase_label(phase: &str) -> Option<&'static str> {
    match phase {
        "loading" => Some("Tab is loading..."),
        "asleep" => Some("Tab is asleep, Play wakes it"),
        "reviving" => Some("Waking the tab, please wait..."),
        "stuck" => Some("Tab is not responding..."),
        _ => None,
    }
}

/// See `MediaState::raise_plan`.
pub struct RaisePlan {
    /// Bus names that get the MPRIS `Raise` call.
    pub mpris_targets: Vec<String>,
    pub window: WindowHint,
}

/// The MPRIS name mpv-mpris publishes (a suffix ".instance<pid>" is added when several mpv run).
const MPV_BUS_NAME: &str = "org.mpris.MediaPlayer2.mpv";

/// True for mpv-mpris's bus name, with or without its ".instance-..." suffix.
fn is_mpv_name(name: &str) -> bool {
    name == MPV_BUS_NAME || name.strip_prefix(MPV_BUS_NAME).is_some_and(|rest| rest.starts_with('.'))
}

/// What one mpv window reported about itself (`assets/mpv/normandy-shell.lua`): MPRIS has no notion of focus or of
/// which monitor a window is on, so the script tells the HUD directly (`MediaState::set_mpv_state`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MpvWindow {
    pub focused: bool,
    pub fullscreen: bool,
    /// The outputs the window is on ("DP-1", ...), the same names GDK gives a monitor's connector.
    pub displays: Vec<String>,
}

/// Parses one report of the mpv script: "<pid> focused|unfocused fullscreen|windowed <displays>" (displays comma
/// separated, "-" when unknown), or "<pid> gone". Returns the pid and the window, None for the window when it is gone.
/// None for text that is not a report.
pub fn parse_mpv_state(text: &str) -> Option<(u32, Option<MpvWindow>)> {
    let mut words = text.split_whitespace();
    let pid: u32 = words.next()?.parse().ok()?;
    let focus = words.next()?;
    if focus == "gone" {
        return Some((pid, None));
    }
    let focused = match focus {
        "focused" => true,
        "unfocused" => false,
        _ => return None,
    };
    let fullscreen = match words.next()? {
        "fullscreen" => true,
        "windowed" => false,
        _ => return None,
    };
    let displays = match words.next() {
        None | Some("-") => Vec::new(),
        Some(list) => list.split(',').filter(|d| !d.is_empty()).map(str::to_string).collect(),
    };
    Some((pid, Some(MpvWindow { focused, fullscreen, displays })))
}

#[derive(Default)]
pub struct MediaState {
    /// Every running entry, sorted by bus name. One playback can appear as several entries
    /// (see `groups`); the selector walks playbacks, not entries.
    pub players: Vec<Player>,
    /// Bus name of one entry of the selected playback (any member will do: the playback is
    /// found by looking up which group contains it).
    selected: Option<String>,
    /// Bus name of the entry that was last SHOWN (selected while it still had something to show). It outlives the
    /// selection: when the last media is stopped and blank nothing is selected any more, but the Play/Pause key can
    /// still toggle this entry (`last_available_target`).
    last_seen: Option<String>,
    /// One bus name per playback that was seen Playing, most recent first (at most `PLAYED_KEEP`). Unlike `last_seen`
    /// it only follows real playback, so it names what really worked: the Play/Pause key falls back to the first of
    /// these that is still usable and has not just failed (`fallback_target`), pausing selects the front one
    /// (`select_last_playing`), and the automatic re-pick prefers it over the first paused entry by bus name.
    played: Vec<String>,
    /// Entries that were sent Play and started nothing, with when (`mark_dead`). They are skipped as fallbacks for
    /// `DEAD_MEMORY`, or until they play for real again.
    dead: HashMap<String, Instant>,
    /// Entries that were sent Play, were ready, and did not start within `READY_PATIENCE`, with when (a first strike).
    strikes: HashMap<String, Instant>,
    /// mpv windows by process id, as their script reports them (see `MpvWindow`).
    mpv: HashMap<u32, MpvWindow>,
    /// The outputs that have a fullscreen window on the CURRENT virtual desktop, as KWin reports them (through the tab
    /// indicator's KWin script, see `set_desktop_fullscreen_outputs`). None until a first report: then mpv's own report
    /// decides alone.
    desktop_fullscreen_outputs: Option<Vec<String>>,
    /// True once the user has picked a playback by hand: auto-follow of "whichever is playing"
    /// then stops until that playback goes away.
    manual: bool,
    /// The clean title of each YouTube video the HUD has seen described by a non-bridge entry (the
    /// extension gives the page's own title, with the video id in its url), by video id. A tab that
    /// only the bridge sees can have the wrong title glued on (`strip_stale_prefix`) and no
    /// extension entry to read the right one from; this remembers it from when there was one.
    known_titles: HashMap<String, String>,
}

/// When an MPRIS-PRIME entry exists for a browser, the browser's own entry, Plasma Integration's and the
/// mprisence bridge's for that SAME browser are hidden: ours describes every tab separately and
/// completely, while the others each see part of it (the browser's own entry follows one tab at a time).
/// Set to false for the old behaviour, where every source is merged: that code is all still here.
/// Without an MPRIS-PRIME entry nothing is hidden, so the widget keeps working on a machine without it.
const PREFER_MPRIS_PRIME: bool = true;

impl MediaState {
    /// Whether `p` is hidden because an MPRIS-PRIME entry covers the same browser (see `PREFER_MPRIS_PRIME`).
    fn superseded(&self, p: &Player) -> bool {
        self.superseded_with(PREFER_MPRIS_PRIME, p)
    }

    fn superseded_with(&self, prefer: bool, p: &Player) -> bool {
        if !prefer || p.prime.is_some() {
            return false;
        }
        let mut ours = self.players.iter().filter(|q| q.prime.is_some() && !q.is_blank());
        match p.kind() {
            // the browser's own entry: its bus connection is the browser process itself
            Kind::Native => p.conn_pid.is_some_and(|pid| ours.any(|q| q.prime_pid == Some(pid))),
            // Plasma Integration states the browser's pid in `kde:pid`
            Kind::Pbi => p.kde_pid.is_some_and(|pid| ours.any(|q| q.prime_pid == Some(pid))),
            // the bridge only knows the browser family
            Kind::Bridge => browser_family(p).is_some_and(|f| ours.any(|q| browser_family(q) == Some(f))),
        }
    }

    /// Entries grouped into playbacks (indices into `players`), ordered by first member.
    fn groups(&self) -> Vec<Vec<usize>> {
        let n = self.players.len();
        let mut root: Vec<usize> = (0..n).collect();
        fn find(root: &mut [usize], mut i: usize) -> usize {
            while root[i] != i {
                root[i] = root[root[i]];
                i = root[i];
            }
            i
        }
        for i in 0..n {
            for j in i + 1..n {
                if same_session(&self.players[i], &self.players[j]) {
                    let (a, b) = (find(&mut root, i), find(&mut root, j));
                    if a != b {
                        root[a.max(b)] = a.min(b);
                    }
                }
            }
        }
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let mut slot: HashMap<usize, usize> = HashMap::new();
        for i in 0..n {
            if self.players[i].is_blank() || self.superseded(&self.players[i]) {
                continue;
            }
            let r = find(&mut root, i);
            let g = *slot.entry(r).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[g].push(i);
        }
        groups
    }

    fn selected_index(&self) -> Option<usize> {
        let name = self.selected.as_ref()?;
        self.players.iter().position(|p| &p.bus_name == name)
    }

    fn current_group(&self) -> Option<Vec<usize>> {
        let idx = self.selected_index()?;
        self.groups().into_iter().find(|g| g.contains(&idx))
    }

    /// The members that supply the TEXT and cover of the selected playback, in order of
    /// preference (extension, bridge, native), without an entry that contradicts the rest.
    ///
    /// plasma-browser-integration can keep describing an earlier track (seen live: it still said
    /// "Nujabes - Voice of Autumn" with that album's cover after YouTube had moved on to a 66
    /// minute mix, while Brave's own entry and the mprisence bridge both said "Super Eurobeat Mix").
    /// Position and length were right, so only the seek bar matched what was playing. An entry
    /// is left out when no other entry's title agrees with it (`titles_agree`) while at least two
    /// OTHER entries agree with each other: then it is the odd one out. With fewer entries there
    /// is no majority and the normal preference order stands.
    fn text_members(&self) -> Vec<&Player> {
        let members = self.members_by(&[Kind::Pbi, Kind::Bridge, Kind::Native]);
        // owned (bus name, title) pairs of the entries that have a title, so the check below does
        // not borrow `members`, which is consumed at the end
        let titled: Vec<(String, String)> =
            members.iter().filter(|p| !p.title.is_empty()).map(|p| (p.bus_name.clone(), p.title.clone())).collect();
        let odd_one_out = |p: &Player| -> bool {
            let others: Vec<&str> = titled.iter().filter(|(name, _)| *name != p.bus_name).map(|(_, t)| t.as_str()).collect();
            let unsupported = !p.title.is_empty() && others.iter().all(|o| !titles_agree(&p.title, o));
            let others_agree = others.iter().enumerate().any(|(i, a)| others[i + 1..].iter().any(|b| titles_agree(a, b)));
            others.len() >= 2 && unsupported && others_agree
        };
        members.into_iter().filter(|p| !odd_one_out(p)).collect()
    }

    /// The members whose clock (length, position, seeking) is used, in order of preference
    /// (native, extension, bridge), without an entry whose length contradicts the rest: the same
    /// odd-one-out rule as `text_members`, with "agree" meaning within `LENGTH_TOLERANCE_US`.
    /// Seen live: the extension entry said 116 s for a video the other two gave as 4524 s.
    /// Entries without a length don't vote. With fewer than three lengths there is no majority
    /// and the normal preference order stands.
    fn timing_members(&self) -> Vec<&Player> {
        let members = self.members_by(&[Kind::Native, Kind::Pbi, Kind::Bridge]);
        let lengths: Vec<(String, i64)> =
            members.iter().filter(|p| p.length_us > 0).map(|p| (p.bus_name.clone(), p.length_us)).collect();
        let agree = |a: i64, b: i64| (a - b).abs() <= LENGTH_TOLERANCE_US;
        let odd_one_out = |p: &Player| -> bool {
            let others: Vec<i64> = lengths.iter().filter(|(name, _)| *name != p.bus_name).map(|(_, l)| *l).collect();
            let unsupported = p.length_us > 0 && others.iter().all(|&o| !agree(p.length_us, o));
            let others_agree = others.iter().enumerate().any(|(i, &a)| others[i + 1..].iter().any(|&b| agree(a, b)));
            others.len() >= 2 && unsupported && others_agree
        };
        members.into_iter().filter(|p| !odd_one_out(p)).collect()
    }

    /// Notes the clean title of every YouTube video a non-bridge entry describes right now
    /// (see `known_titles`). Runs on every change of an entry.
    fn remember_titles(&mut self) {
        for p in &self.players {
            if p.kind() != Kind::Bridge && !p.title.is_empty() {
                if let Some(id) = youtube_id(&p.url) {
                    self.known_titles.insert(id, p.title.clone());
                }
            }
        }
    }

    /// The title to show for an entry: its own, except that a bridge entry whose title contains
    /// the title the HUD knows for the same video (a stale one glued in front) shows the known one.
    fn display_title(&self, p: &Player) -> String {
        if p.kind() == Kind::Bridge {
            if let Some(known) = youtube_id(&p.url).and_then(|id| self.known_titles.get(&id)) {
                if p.title != *known && p.title.contains(known.as_str()) {
                    return known.clone();
                }
            }
        }
        p.title.clone()
    }

    /// Whether "loop the playlist" means anything for the selected playback. A browser playback
    /// only has a playlist when its url has `list=` or an entry was seen able to skip; any other
    /// player (Spotify, VLC, ...) keeps the full playlist -> video -> off cycle.
    pub fn loop_playlist_available(&self) -> bool {
        let members = self.members_by(&[Kind::Native, Kind::Pbi, Kind::Bridge]);
        let browser = members.iter().any(|p| p.kind() != Kind::Native || browser_family(p).is_some());
        !browser || members.iter().any(|p| p.in_playlist())
    }

    /// The selected playback can be looped by the HUD itself: no entry can loop, but one can seek.
    fn soft_loop_capable(&self) -> bool {
        let members = self.members_by(&[Kind::Native, Kind::Pbi, Kind::Bridge]);
        !members.iter().any(|p| p.supports_loop()) && self.timing_members().iter().any(|p| p.can_seek && p.length_us > 0)
    }

    /// Whether any playback has a HUD-run loop switched on: only then does the soft-loop clock need to run.
    pub fn soft_loop_on(&self) -> bool {
        self.players.iter().any(|p| p.soft_loop)
    }

    /// The loops the HUD runs itself that have reached the end of the video and must jump back to
    /// the start now, as (bus name of the entry to seek, its track id, its position). Covers every
    /// playback, selected or not: a second tab keeps looping while another one is shown.
    ///
    /// A browser's own loop cannot be switched from here for a tab that only the mprisence bridge
    /// sees (it ignores `LoopStatus` writes), so the HUD does the looping: while the flag is on and
    /// the video plays, it seeks to 0 SOFT_LOOP_LEAD_US before the end. One jump per end
    /// (SOFT_LOOP_COOLDOWN), and a different video ends it (`apply_metadata`).
    pub fn soft_loop_due(&self) -> Vec<(String, String, i64)> {
        let mut due = Vec::new();
        for group in self.groups() {
            if !group.iter().any(|&i| self.players[i].soft_loop) || group_status(&self.players, &group) != Status::Playing {
                continue;
            }
            let seeker = [Kind::Native, Kind::Pbi, Kind::Bridge]
                .iter()
                .flat_map(|k| group.iter().map(|&i| &self.players[i]).filter(move |p| p.kind() == *k))
                .find(|p| p.can_seek && p.length_us > 0);
            let Some(p) = seeker else { continue };
            let position = p.position_now();
            let cooled = p.soft_jump.map_or(true, |t| t.elapsed() > SOFT_LOOP_COOLDOWN);
            if p.length_us - position <= SOFT_LOOP_LEAD_US && cooled {
                due.push((p.bus_name.clone(), p.trackid.clone(), position));
            }
        }
        due
    }

    /// Members of the selected playback ordered by `order` (kinds not listed are dropped).
    fn members_by(&self, order: &[Kind]) -> Vec<&Player> {
        let Some(group) = self.current_group() else {
            return Vec::new();
        };
        order
            .iter()
            .flat_map(|k| group.iter().map(|&i| &self.players[i]).filter(move |p| p.kind() == *k))
            .collect()
    }

    /// The selected playback, combining its entries: each text field comes from the first
    /// entry that has it in the order extension (clean title, "Artist - Topic") > bridge >
    /// native (raw page title); art from the first entry that has any; progress from the
    /// native entry (the real player's own clock) before the others; skipping is possible if
    /// ANY entry can skip.
    pub fn current_view(&self) -> Option<View> {
        let group = self.current_group()?;
        let text = self.text_members();
        let clock = self.members_by(&[Kind::Native, Kind::Pbi, Kind::Bridge]);
        let first = |field: fn(&Player) -> &str| {
            text.iter().map(|p| field(p)).find(|s| !s.is_empty()).unwrap_or("").to_string()
        };
        // The name of the browser/app: from a non-bridge entry of this playback if there is one.
        // A playback made only of bridge entries (a second tab) would otherwise be labelled with
        // the bridge's generic site name ("Firefox", "Youtube"), so it borrows the identity of
        // the real browser's own entry of the same family ("Ablaze floorp", "Brave").
        let identity = clock
            .iter()
            .find(|p| p.kind() != Kind::Bridge)
            .map(|p| p.identity.clone())
            .or_else(|| {
                let family = text.first().and_then(|b| browser_family(b))?;
                self.players
                    .iter()
                    .find(|p| p.kind() == Kind::Native && browser_family(p) == Some(family))
                    .map(|p| p.identity.clone())
            })
            .or_else(|| text.first().map(|p| p.identity.clone()))
            .unwrap_or_default();
        let timing = self.timing_members();
        let timed = timing.iter().find(|p| p.progress().is_some());
        // Loop: what an entry that can loop reports; with none, the HUD's own loop (off or on) when
        // some entry can seek, else None (the button is dimmed).
        let real_loop = clock.iter().find(|p| p.supports_loop()).and_then(|p| p.loop_status);
        let soft_capable = !clock.iter().any(|p| p.supports_loop()) && timing.iter().any(|p| p.can_seek && p.length_us > 0);
        let loop_mode = real_loop.or_else(|| soft_capable.then(|| if clock.iter().any(|p| p.soft_loop) { Loop::Track } else { Loop::None }));
        Some(View {
            identity,
            title: text.iter().find(|p| !p.title.is_empty()).map(|p| self.display_title(p)).unwrap_or_default(),
            artist: first(|p| p.artist.as_str()),
            album: first(|p| p.album.as_str()),
            art: pick_art(&text),
            status: group_status(&self.players, &group),
            progress: timed.and_then(|p| p.progress()),
            position_us: timed.map_or(0, |p| p.position_now()),
            length_us: timed.map_or(0, |p| p.length_us),
            can_seek: timing.iter().any(|p| p.can_seek && p.length_us > 0),
            loop_mode,
            shuffle: clock.iter().find(|p| p.supports_shuffle()).and_then(|p| p.shuffle),
            volume: self.target_for("Volume").and_then(|name| clock.iter().find(|p| p.bus_name == name)).and_then(|p| p.volume).map(|v| v.clamp(0.0, 1.0)),
            can_next: group.iter().any(|&i| self.players[i].skip_next()),
            can_previous: group.iter().any(|&i| self.players[i].skip_previous()),
            // the first entry of the playback that reports a wait or sleep, else "ready" when one reports at all
            // (only MPRIS-PRIME entries report)
            phase: {
                let reported = || group.iter().map(|&i| self.players[i].phase.as_str()).filter(|p| phase_known(p));
                reported().find(|p| phase_label(p).is_some()).or_else(|| reported().next()).unwrap_or("").to_string()
            },
            closable: group.iter().any(|&i| self.players[i].bus_name.starts_with(PRIME_PREFIX) || quittable(&self.players[i])),
        })
    }

    /// The MPRIS-PRIME tab entry of the selected playback, the one the tab buttons (discard, remove) talk to.
    /// None for a playback that is not a browser tab of MPRIS-PRIME.
    pub fn prime_target(&self) -> Option<String> {
        let group = self.current_group()?;
        group.iter().map(|&i| &self.players[i].bus_name).find(|n| n.starts_with(PRIME_PREFIX)).cloned()
    }

    /// What the browser says about the tab behind `name` (one of its bus names): the same choice as `View::phase`.
    /// Empty when it is not an MPRIS-PRIME tab, or is gone or blank.
    pub fn phase_of(&self, name: &str) -> String {
        let Some(group) = self.usable_group_of(name) else { return String::new() };
        let reported = || group.iter().map(|&i| self.players[i].phase.as_str()).filter(|p| phase_known(p));
        reported().find(|p| phase_label(p).is_some()).or_else(|| reported().next()).unwrap_or("").to_string()
    }

    /// Takes one report of the mpv script (`parse_mpv_state`). False for text that is not a report.
    pub fn set_mpv_state(&mut self, text: &str) -> bool {
        let Some((pid, window)) = parse_mpv_state(text) else { return false };
        match window {
            Some(w) => self.mpv.insert(pid, w),
            None => self.mpv.remove(&pid),
        };
        true
    }

    /// The media entry of the mpv window that has the keyboard focus, if one does and mpv-mpris publishes it: the
    /// plugin runs inside mpv, so its bus connection belongs to mpv's own process id.
    pub fn focused_mpv_entry(&self) -> Option<String> {
        let (&pid, _) = self.mpv.iter().find(|(_, w)| w.focused)?;
        let groups = self.groups();
        self.players
            .iter()
            .enumerate()
            .find(|(i, p)| p.conn_pid == Some(pid) && groups.iter().any(|g| g.contains(i)))
            .map(|(_, p)| p.bus_name.clone())
    }

    /// The process id of the selected playback if it is an mpv (mpv-mpris publishes "org.mpris.MediaPlayer2.mpv", or
    /// "...mpv.instance<pid>" when several run; the plugin runs inside mpv, so its connection's pid is mpv's).
    pub fn selected_mpv_pid(&self) -> Option<u32> {
        self.members_by(&[Kind::Native]).into_iter().find(|p| is_mpv_name(&p.bus_name)).and_then(|p| p.conn_pid)
    }

    /// The entry of the selected playback the X button sends `Quit` to (see `quittable`), if any.
    pub fn quit_target(&self) -> Option<String> {
        self.members_by(&[Kind::Native]).into_iter().find(|p| quittable(p)).map(|p| p.bus_name.clone())
    }

    /// The outputs a fullscreen mpv covers right now and that you can SEE: the HUD keeps its pop-up off those monitors.
    /// mpv says it is fullscreen and on which outputs, but not on which virtual desktop; KWin says which outputs have a
    /// fullscreen window on the desktop you are on. An output counts only when both agree, so a fullscreen mpv left on
    /// another desktop does not stop the pop-up. Without any KWin report yet, mpv's report decides alone.
    pub fn fullscreen_mpv_displays(&self) -> Vec<String> {
        let visible = |d: &String| self.desktop_fullscreen_outputs.as_ref().is_none_or(|outs| outs.contains(d));
        self.mpv.values().filter(|w| w.fullscreen).flat_map(|w| w.displays.iter().cloned()).filter(visible).collect()
    }

    /// KWin's report of which outputs have a fullscreen window on the current desktop.
    pub fn set_desktop_fullscreen_outputs(&mut self, outputs: Vec<String>) {
        self.desktop_fullscreen_outputs = Some(outputs);
    }

    /// Which bus name a command should go to: Next/Previous to an entry that says it can skip
    /// (the native one), loop/shuffle/seek to the first entry that supports them, play/pause to the bridge entry when there is one (it addresses that
    /// exact tab) and otherwise to the first entry.
    pub fn target_for(&self, method: &str) -> Option<String> {
        let members = self.members_by(&[Kind::Native, Kind::Pbi, Kind::Bridge]);
        let timing = self.timing_members();
        let pick = match method {
            "Next" => members.iter().find(|p| p.skip_next()),
            "Previous" => members.iter().find(|p| p.skip_previous()),
            "Loop" => members.iter().find(|p| p.supports_loop()),
            "Shuffle" => members.iter().find(|p| p.supports_shuffle()),
            // The player's own Volume; a bridge entry is the browser tab's stand-in and is not trusted to have one.
            "Volume" => members.iter().find(|p| p.volume.is_some() && p.kind() != Kind::Bridge),
            "Seek" => timing.iter().find(|p| p.can_seek && p.length_us > 0),
            _ => members.iter().find(|p| p.kind() == Kind::Bridge).or(members.first()),
        };
        pick.map(|p| p.bus_name.clone())
    }

    /// The shown playback has an entry whose own Volume the slider can set.
    pub fn volume_available(&self) -> bool {
        self.target_for("Volume").is_some()
    }

    /// Where a `set_volume(volume)` goes and with what value: the entry `target_for("Volume")` picks, and `volume`
    /// clamped to 0..=1. None when nothing exposes Volume, `volume` is not a number, or the player already has this
    /// volume (within half a percent), so a drag does not send a D-Bus call for every pixel.
    fn plan_volume(&self, volume: f64) -> Option<(String, f64)> {
        if !volume.is_finite() {
            return None;
        }
        let volume = volume.clamp(0.0, 1.0);
        let name = self.target_for("Volume")?;
        let current = self.players.iter().find(|p| p.bus_name == name)?.volume?;
        ((current - volume).abs() >= 0.005).then_some((name, volume))
    }

    /// What a click on the cover does for the selected playback: which entries get an MPRIS
    /// `Raise` (tab-addressing entries first: the bridge's, then plasma-browser-integration's,
    /// then the player's own), and what the compositor needs to find the window.
    ///
    /// The window is described by the app's own entry (PID of its bus connection, desktop id,
    /// name); a playback made only of a bridge tab borrows those from the browser's own entry of
    /// the same family, as `current_view` does for the name. A bridge entry's connection is the
    /// bridge's helper process, never the browser, so its PID is not used.
    pub fn raise_plan(&self) -> Option<RaisePlan> {
        let members = self.members_by(&[Kind::Bridge, Kind::Pbi, Kind::Native]);
        let first = members.first()?;
        let app = members
            .iter()
            .find(|p| p.kind() == Kind::Native)
            .or_else(|| members.iter().find(|p| p.kind() == Kind::Pbi))
            .copied()
            .or_else(|| {
                let family = browser_family(first)?;
                self.players.iter().find(|p| p.kind() == Kind::Native && browser_family(p) == Some(family))
            });
        let pid = app.and_then(|p| p.conn_pid).or_else(|| members.iter().find_map(|p| p.kde_pid));
        let title = self
            .text_members()
            .iter()
            .map(|p| p.title.as_str())
            .find(|t| !t.is_empty())
            .unwrap_or("")
            .to_string();
        Some(RaisePlan {
            mpris_targets: members.iter().map(|p| p.bus_name.clone()).collect(),
            window: WindowHint {
                pid,
                app_id: app.map(|p| p.desktop_entry.clone()).unwrap_or_default(),
                identity: app.map(|p| p.identity.clone()).unwrap_or_else(|| first.identity.clone()),
                title,
            },
        })
    }

    /// (1-based position of the selected playback, how many playbacks there are).
    pub fn selection(&self) -> Option<(usize, usize)> {
        let idx = self.selected_index()?;
        let groups = self.groups();
        let pos = groups.iter().position(|g| g.contains(&idx))?;
        Some((pos + 1, groups.len()))
    }

    pub fn is_playing(&self) -> bool {
        self.current_group().is_some_and(|g| group_status(&self.players, &g) == Status::Playing)
    }

    /// What the Play/Pause and Pause keys need to know: is a playback selected, is it playing, is anything?
    pub fn key_state(&self) -> KeyState {
        KeyState {
            has_selected: self.current_group().is_some(),
            selected_playing: self.is_playing(),
            any_playing: self.playing_playbacks() > 0,
            last_available: self.last_available_target().is_some(),
        }
    }

    /// The bus names to send Pause to so that EVERY playing playback pauses: one entry per playing playback, chosen
    /// as `target_for`'s default does (the bridge entry, which addresses that exact tab, else the first entry).
    pub fn pause_targets_of_playing(&self) -> Vec<String> {
        self.groups()
            .into_iter()
            .filter(|g| group_status(&self.players, g) == Status::Playing)
            .filter_map(|g| {
                let ordered: Vec<&Player> = [Kind::Native, Kind::Pbi, Kind::Bridge]
                    .iter()
                    .flat_map(|k| g.iter().map(|&i| &self.players[i]).filter(move |p| p.kind() == *k))
                    .collect();
                ordered.iter().find(|p| p.kind() == Kind::Bridge).or(ordered.first()).map(|p| p.bus_name.clone())
            })
            .collect()
    }

    /// How many playbacks are playing right now, across ALL players (not just the selected one). Entries of one
    /// browser tab are merged first, so a tab described by three entries counts once. The pop-up compares this
    /// number before and after a media key to tell a pause from a resume.
    pub fn playing_playbacks(&self) -> usize {
        self.groups().iter().filter(|g| group_status(&self.players, g) == Status::Playing).count()
    }

    /// Repairs the selection after any change: forgets a playback that went away, and - unless
    /// the user chose one by hand - follows whichever playback is currently playing.
    fn reselect(&mut self) {
        self.remember_titles();
        // remember every playback that is playing (blank entries are not in `groups`, so these are all usable ones)
        for group in self.groups().into_iter().rev() {
            if group_status(&self.players, &group) == Status::Playing {
                self.note_played(&group);
            }
        }
        // remember what was last shown, before the selection can be dropped below
        if self.current_group().is_some() {
            self.last_seen = self.selected.clone();
        }
        // The selection is dropped when its entry is gone OR has turned blank (the last media
        // tab closed): either way there is nothing to show for it any more.
        if self.current_group().is_none() {
            self.selected = None;
            self.manual = false;
        }
        if self.manual || self.is_playing() {
            return;
        }
        // Nothing selected is playing: prefer a playing playback, then a paused one (it has a
        // track to show; a stopped one is blank), but never move off a selection that is
        // already paused.
        let groups = self.groups();
        let status = |g: &Vec<usize>| group_status(&self.players, g);
        let pick = groups.iter().find(|g| status(g) == Status::Playing).or_else(|| {
            if self.current_group().is_some_and(|g| group_status(&self.players, &g) != Status::Stopped) {
                return None;
            }
            // The most recent playback that really played comes first; the first paused entry BY BUS NAME is the
            // oldest tab, which is often the dead one, so it is only the last resort and skips failed entries.
            let recent = self.played.iter().find_map(|name| {
                let i = self.players.iter().position(|p| &p.bus_name == name)?;
                groups.iter().find(|g| g.contains(&i))
            });
            let alive = |g: &&Vec<usize>| status(g) == Status::Paused && !g.iter().any(|&i| self.is_dead(&self.players[i].bus_name));
            recent
                .filter(alive)
                .or_else(|| groups.iter().find(alive))
                .or_else(|| groups.iter().find(|g| status(g) == Status::Paused))
                .or_else(|| if self.selected.is_none() { groups.first() } else { None })
        });
        if let Some(g) = pick {
            self.selected = Some(self.players[g[0]].bus_name.clone());
            self.last_seen = self.selected.clone();
        }
    }

    fn cycle(&mut self, delta: i32) {
        let groups = self.groups();
        let n = groups.len() as i32;
        if n == 0 {
            return;
        }
        let idx = self.selected_index();
        let current = idx.and_then(|i| groups.iter().position(|g| g.contains(&i))).unwrap_or(0) as i32;
        let next = (current + delta).rem_euclid(n) as usize;
        self.selected = Some(self.players[groups[next][0]].bus_name.clone());
        self.last_seen = self.selected.clone();
        self.manual = true;
    }

    /// The entry the Play/Pause key can still toggle when no playback is selected (nothing visible, for example
    /// the last media was stopped and went blank): the entry that was last shown if it still exists on the bus,
    /// else the newest entry there is (the list is sorted by bus name and a browser tab's name grows with its tab
    /// id, so the last one is the most recently created; this is a guess). None when no entry exists at all.
    pub fn last_available_target(&self) -> Option<String> {
        if let Some(name) = &self.last_seen {
            if self.players.iter().any(|p| &p.bus_name == name) {
                return Some(name.clone());
            }
        }
        self.players.last().map(|p| p.bus_name.clone())
    }

    /// What became of a Play sent to `failed`, `elapsed` after it was sent (see `Media::schedule_check`). The fallback
    /// is deliberately hard to trigger, because a slow but healthy page must keep the selection:
    ///   Started: something plays (and any strike against the entry is cleared);
    ///   Wait:    its tab is waking (asleep, loading, being woken, not responding) and the patience is not used up:
    ///            the entry stays selected and there is NO fallback;
    ///   Pending: a ready tab (or another program's entry) that has not started yet, within `READY_PATIENCE`;
    ///   Doubt:   it did not start in `READY_PATIENCE`, for the first time: only the widget is shown, nothing changes;
    ///   Dead:    strong evidence: a tab that was waking and did not make it, or a second doubt within
    ///            `STRIKE_WINDOW`. `failed` is marked dead and the selection moves to the fallback, if there is one.
    pub fn judge_press(&mut self, failed: &str, elapsed: Duration) -> PressVerdict {
        if self.playing_playbacks() > 0 {
            self.strikes.remove(failed);
            return PressVerdict::Started;
        }
        let phase = self.phase_of(failed);
        if phase_is_waking(&phase) {
            let patience = if phase == "asleep" { ASLEEP_PATIENCE } else { WAKE_PATIENCE };
            if elapsed < patience {
                self.select_named(failed);
                return PressVerdict::Wait;
            }
            return self.declare_dead(failed);
        }
        if elapsed < READY_PATIENCE {
            return PressVerdict::Pending;
        }
        let second_strike = self.strikes.get(failed).is_some_and(|since| since.elapsed() < STRIKE_WINDOW);
        if second_strike {
            return self.declare_dead(failed);
        }
        self.strikes.insert(failed.to_string(), Instant::now());
        PressVerdict::Doubt
    }

    fn declare_dead(&mut self, failed: &str) -> PressVerdict {
        self.strikes.remove(failed);
        self.mark_dead(failed); // asked to play and did not: keep it out of the fallbacks for a while
        if let Some(name) = self.fallback_target(failed) {
            self.select_named(&name);
        }
        PressVerdict::Dead
    }

    /// The playback to fall back to when `failed` (an entry that was sent Play) did not start: the most recently played
    /// one that still exists, is not blank (it has a title and a length, else it is not in `groups`), is not the
    /// playback `failed` belongs to and did not itself just fail (`dead`). One of its bus names, or None.
    pub fn fallback_target(&self, failed: &str) -> Option<String> {
        let failed_idx = self.players.iter().position(|p| p.bus_name == failed);
        self.played.iter().find_map(|name| {
            let group = self.usable_group_of(name)?;
            if failed_idx.is_some_and(|i| group.contains(&i)) {
                return None;
            }
            if group.iter().any(|&i| self.is_dead(&self.players[i].bus_name)) {
                return None;
            }
            Some(self.players[group[0]].bus_name.clone())
        })
    }

    /// The (non-blank) playback `name` belongs to, as indices into `players`.
    fn usable_group_of(&self, name: &str) -> Option<Vec<usize>> {
        let idx = self.players.iter().position(|p| p.bus_name == name)?;
        self.groups().into_iter().find(|g| g.contains(&idx))
    }

    /// Records that a playback is playing now: it goes to the front of `played`, and it is no longer dead.
    fn note_played(&mut self, group: &[usize]) {
        let names: Vec<String> = group.iter().map(|&i| self.players[i].bus_name.clone()).collect();
        self.played.retain(|n| !names.contains(n));
        self.played.insert(0, names[0].clone());
        self.played.truncate(PLAYED_KEEP);
        for n in &names {
            self.dead.remove(n);
        }
    }

    /// Whether `name` was sent Play recently and started nothing.
    fn is_dead(&self, name: &str) -> bool {
        self.dead.get(name).is_some_and(|since| since.elapsed() < DEAD_MEMORY)
    }

    /// Records that a Play sent to `name` started nothing.
    pub fn mark_dead(&mut self, name: &str) {
        self.dead.insert(name.to_string(), Instant::now());
    }

    /// Selects the playback `name` belongs to and holds it by hand (`manual`), so auto-follow does not move off it.
    /// False when it no longer exists or is blank.
    pub fn select_named(&mut self, name: &str) -> bool {
        if self.usable_group_of(name).is_none() {
            return false;
        }
        self.selected = Some(name.to_string());
        self.last_seen = Some(name.to_string());
        self.manual = true;
        true
    }

    /// Selects the playback that was playing most recently. Used after a pause: the next Play/Pause must resume what
    /// was just paused, not an unrelated entry the widget happened to be showing. False when none is usable.
    pub fn select_last_playing(&mut self) -> bool {
        let Some(name) = self.played.first().cloned() else { return false };
        self.select_named(&name)
    }
}

/// The outcome of checking a Play that was sent to an entry (`MediaState::judge_press`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PressVerdict {
    Started,
    /// the tab is waking: hold the entry, show the widget, no fallback
    Wait,
    /// a ready tab that has not started yet: keep checking quietly (nothing is shown or changed)
    Pending,
    /// a ready tab did not start in time, for the first time: show the widget, but leave the selection alone
    Doubt,
    /// strong evidence it is dead: mark it, fall back to the last playable entry, show the widget
    Dead,
}

pub struct Media {
    connection: gio::DBusConnection,
    state: RefCell<MediaState>,
    on_change: Box<dyn Fn()>,
    /// The live D-Bus signal subscriptions (dropping one cancels it).
    subscriptions: RefCell<Vec<gio::SignalSubscription>>,
    /// Set when a Play did not start anything within `FALLBACK_CHECK_MS` (see `check_started`); the owner reads it
    /// with `take_dead_press` to show the widget, so a dead press is never silent.
    dead_press: Cell<bool>,
    /// The entry a Play was sent to while its tab is asleep, loading or being woken, until it plays, gives up or is
    /// declared dead (`watch_start`). While set, the owner keeps the widget popped up and the entry selected.
    waiting: RefCell<Option<String>>,
    /// The soft-loop clock (`ensure_soft_loop_timer`), kept so `shutdown` can remove it. Only runs while a HUD-run loop is on.
    soft_loop_timer: RefCell<Option<glib::SourceId>>,
    /// This client itself, weakly, so a method can start a timer that calls back into it.
    me: Weak<Media>,
}

impl Media {
    /// Stops the soft-loop clock and drops the D-Bus signal subscriptions, so nothing reaches this client any more.
    pub fn shutdown(&self) {
        if let Some(id) = self.soft_loop_timer.borrow_mut().take() {
            id.remove();
        }
        self.subscriptions.borrow_mut().clear();
    }

    /// True once after a fallback happened, then false again.
    /// True while a Play is waiting for a tab to wake up (see `waiting`).
    pub fn is_waking(&self) -> bool {
        self.waiting.borrow().is_some()
    }

    pub fn take_dead_press(&self) -> bool {
        self.dead_press.replace(false)
    }

    /// Connects to the session bus and starts tracking players. `on_change` runs on the main
    /// loop after every state change, so the owner can queue redraws. None when there is no
    /// session bus (the widget then just shows "No player").
    pub fn start(on_change: impl Fn() + 'static) -> Option<Rc<Self>> {
        let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
        let media = Rc::new_cyclic(|me| Self {
            connection,
            state: RefCell::new(MediaState::default()),
            on_change: Box::new(on_change),
            subscriptions: RefCell::new(Vec::new()),
            dead_press: Cell::new(false),
            waiting: RefCell::new(None),
            soft_loop_timer: RefCell::new(None),
            me: me.clone(),
        });
        media.subscribe();
        media.discover();
        // No soft-loop clock yet: `toggle_soft_loop` starts it when a HUD-run loop is switched on.
        Some(media)
    }

    /// How many playbacks are playing now, or None if the state is being modified at this very moment (the
    /// on_change callback can run inside such a moment, and then a normal borrow would panic; the next change
    /// event reports the number again).
    pub fn playing_playbacks(&self) -> Option<usize> {
        self.state.try_borrow().ok().map(|s| s.playing_playbacks())
    }

    pub fn state(&self) -> Ref<'_, MediaState> {
        self.state.borrow()
    }

    pub fn play_pause(&self) {
        self.command("PlayPause");
    }

    /// Skips go to an entry that says it can skip (MediaState::target_for); the widget dims the
    /// buttons in the same cases (View::can_next), so a click is never silently swallowed.
    pub fn next(&self) {
        self.command("Next");
    }

    pub fn previous(&self) {
        self.command("Previous");
    }

    /// Steps the loop mode: playlist -> video -> off, or just video -> off when the playback has no
    /// playlist. With no entry that can loop it toggles the HUD's own loop instead (see
    /// `MediaState::soft_loop_due`); does nothing when nothing can seek either.
    pub fn cycle_loop(&self) {
        let (name, next) = {
            let st = self.state.borrow();
            let Some(name) = st.target_for("Loop") else {
                drop(st);
                self.toggle_soft_loop();
                return;
            };
            let current = st.players.iter().find(|p| p.bus_name == name).and_then(|p| p.loop_status).unwrap_or(Loop::None);
            (name, current.next_in(st.loop_playlist_available()))
        };
        self.set_property(&name, "LoopStatus", next.as_str().to_variant());
        // Show the new mode at once; the player's own PropertiesChanged confirms or corrects it.
        if let Some(p) = self.state.borrow_mut().players.iter_mut().find(|p| p.bus_name == name) {
            p.loop_status = Some(next);
        }
        self.changed();
    }

    /// Turns the HUD's own loop on or off for the selected playback (all of its entries carry the flag).
    fn toggle_soft_loop(&self) {
        {
            let mut st = self.state.borrow_mut();
            if !st.soft_loop_capable() {
                return;
            }
            let Some(group) = st.current_group() else { return };
            let on = !group.iter().any(|&i| st.players[i].soft_loop);
            for &i in &group {
                st.players[i].soft_loop = on;
                st.players[i].soft_jump = None;
            }
        }
        if self.state.borrow().soft_loop_on() {
            self.ensure_soft_loop_timer();
        }
        self.changed();
    }

    /// Starts the soft-loop clock unless it runs: every SOFT_LOOP_TICK_MS it jumps the playbacks whose HUD-run loop reached
    /// the end (`soft_loop_tick`), and it stops by itself once no playback has one (switched off, or a different video ended
    /// it, see `apply_metadata`), so an idle HUD has no 4-a-second wakeup. A weak reference: it never keeps `Media` alive.
    fn ensure_soft_loop_timer(&self) {
        if self.soft_loop_timer.borrow().is_some() {
            return;
        }
        let weak = self.me.clone();
        let timer = glib::timeout_add_local(Duration::from_millis(SOFT_LOOP_TICK_MS), move || {
            let Some(media) = weak.upgrade() else { return glib::ControlFlow::Break };
            media.soft_loop_tick();
            if media.state.borrow().soft_loop_on() {
                glib::ControlFlow::Continue
            } else {
                // returning Break ends the source; forget its id so `shutdown` does not remove it a second time
                *media.soft_loop_timer.borrow_mut() = None;
                glib::ControlFlow::Break
            }
        });
        *self.soft_loop_timer.borrow_mut() = Some(timer);
    }

    /// Runs every SOFT_LOOP_TICK_MS: jumps the playbacks whose HUD-run loop reached the end back to 0.
    fn soft_loop_tick(&self) {
        let due = self.state.borrow().soft_loop_due();
        for (name, trackid, position) in due {
            // SetPosition when the entry gave a track id, else a relative Seek back by the position.
            let (method, params) = match glib::variant::ObjectPath::try_from(trackid.as_str()) {
                Ok(path) if !trackid.is_empty() => ("SetPosition", (path, 0i64).to_variant()),
                _ => ("Seek", (-position,).to_variant()),
            };
            self.connection.call(
                Some(&name),
                MPRIS_PATH,
                PLAYER_IFACE,
                method,
                Some(&params),
                None,
                gio::DBusCallFlags::NONE,
                CALL_TIMEOUT_MS,
                gio::Cancellable::NONE,
                |_| {},
            );
            if let Some(p) = self.state.borrow_mut().players.iter_mut().find(|p| p.bus_name == name) {
                p.set_position(0);
                p.soft_jump = Some(Instant::now());
            }
            self.changed();
        }
    }

    pub fn toggle_shuffle(&self) {
        let (name, next) = {
            let st = self.state.borrow();
            let Some(name) = st.target_for("Shuffle") else { return };
            let current = st.players.iter().find(|p| p.bus_name == name).and_then(|p| p.shuffle).unwrap_or(false);
            (name, !current)
        };
        self.set_property(&name, "Shuffle", next.to_variant());
        if let Some(p) = self.state.borrow_mut().players.iter_mut().find(|p| p.bus_name == name) {
            p.shuffle = Some(next);
        }
        self.changed();
    }

    /// Sets the shown player's own volume (MPRIS Volume), `volume` clamped to 0..=1. Does nothing when no entry
    /// exposes the property. The change is shown at once; the player's PropertiesChanged confirms or corrects it.
    pub fn set_volume(&self, volume: f64) {
        let Some((name, volume)) = self.state.borrow().plan_volume(volume) else { return };
        self.set_property(&name, "Volume", volume.to_variant());
        if let Some(p) = self.state.borrow_mut().players.iter_mut().find(|p| p.bus_name == name) {
            p.volume = Some(volume);
        }
        self.changed();
    }

    /// Jumps to `fraction` (0..=1) of the track. Does nothing when no entry can seek.
    pub fn seek_fraction(&self, fraction: f64) {
        self.seek_with(|len, _pos| (fraction.clamp(0.0, 1.0) * len as f64) as i64);
    }

    /// Moves playback by `delta_us` (negative = back), staying inside the track.
    pub fn seek_by(&self, delta_us: i64) {
        self.seek_with(|len, pos| relative_seek_target(pos, delta_us, len));
    }

    /// Seeks to the position `target(length, current_position)` (microseconds), via
    /// SetPosition when the player gave a track id and a relative Seek otherwise.
    fn seek_with(&self, target: impl Fn(i64, i64) -> i64) {
        let (name, trackid, target_us, current_us) = {
            let st = self.state.borrow();
            let Some(name) = st.target_for("Seek") else { return };
            let Some(p) = st.players.iter().find(|p| p.bus_name == name) else { return };
            let current = p.position_now();
            (name, p.trackid.clone(), target(p.length_us, current), current)
        };
        let (method, params) = match glib::variant::ObjectPath::try_from(trackid.as_str()) {
            Ok(path) if !trackid.is_empty() => ("SetPosition", (path, target_us).to_variant()),
            _ => ("Seek", (target_us - current_us,).to_variant()),
        };
        self.connection.call(
            Some(&name),
            MPRIS_PATH,
            PLAYER_IFACE,
            method,
            Some(&params),
            None,
            gio::DBusCallFlags::NONE,
            CALL_TIMEOUT_MS,
            gio::Cancellable::NONE,
            |_| {},
        );
        // The bar jumps immediately instead of waiting for the player's Seeked signal.
        if let Some(p) = self.state.borrow_mut().players.iter_mut().find(|p| p.bus_name == name) {
            p.set_position(target_us);
        }
        self.changed();
    }

    /// Properties.Set on the player interface (the value goes in a variant of a variant).
    fn set_property(&self, name: &str, property: &str, value: glib::Variant) {
        let params = (PLAYER_IFACE.to_string(), property.to_string(), value).to_variant();
        self.connection.call(
            Some(name),
            MPRIS_PATH,
            PROPS_IFACE,
            "Set",
            Some(&params),
            None,
            gio::DBusCallFlags::NONE,
            CALL_TIMEOUT_MS,
            gio::Cancellable::NONE,
            |_| {},
        );
    }

    /// Brings the selected playback's app to the front, on the right tab when it is a browser.
    ///
    /// Two steps, because neither is enough alone. First MPRIS `Raise` on the playback's
    /// entries: standard and the same on every desktop, it asks the player itself (a browser
    /// extension switches to the tab there). Then, a moment later, the compositor is asked to
    /// focus the window (see `compositor`): `Raise` alone often only flashes the taskbar entry
    /// on Wayland, since an app cannot demand focus without an activation token. Does nothing
    /// when no playback is selected.
    pub fn raise_selected(self: &Rc<Self>) {
        let Some(plan) = self.state.borrow().raise_plan() else { return };
        for name in &plan.mpris_targets {
            self.connection.call(
                Some(name),
                MPRIS_PATH,
                ROOT_IFACE,
                "Raise",
                None,
                None,
                gio::DBusCallFlags::NONE,
                CALL_TIMEOUT_MS,
                gio::Cancellable::NONE,
                |_| {},
            );
        }
        let (connection, window) = (self.connection.clone(), plan.window);
        glib::timeout_add_local_once(Duration::from_millis(RAISE_SETTLE_MS), move || {
            compositor::focus(&connection, window);
        });
    }

    /// Minimizes the selected playback's window if it is an mpv (`minimized` true), or brings it back as it was
    /// (false). The media keys do this for mpv: a key pause hides the film, the Play key returns it.
    pub fn set_selected_mpv_minimized(&self, minimized: bool) {
        let Some(pid) = self.state.try_borrow().ok().and_then(|s| s.selected_mpv_pid()) else { return };
        compositor::set_minimized(&self.connection, pid, minimized);
    }

    /// A report from the mpv script (see `MediaState::set_mpv_state`).
    pub fn set_mpv_state(&self, text: &str) {
        let Ok(mut state) = self.state.try_borrow_mut() else { return };
        if state.set_mpv_state(text) {
            drop(state);
            (self.on_change)();
        }
    }

    /// Selects the focused mpv window's entry, so the media keys act on it. False when no mpv has the focus (or it is
    /// not on the bus: mpv-mpris missing).
    pub fn select_focused_mpv(&self) -> bool {
        let Ok(mut state) = self.state.try_borrow_mut() else { return false };
        match state.focused_mpv_entry() {
            Some(name) => state.select_named(&name),
            None => false,
        }
    }

    /// KWin's report of the outputs with a fullscreen window on the current desktop (see `MediaState`).
    pub fn set_desktop_fullscreen_outputs(&self, outputs: Vec<String>) {
        if let Ok(mut state) = self.state.try_borrow_mut() {
            state.set_desktop_fullscreen_outputs(outputs);
        }
    }

    /// The outputs a fullscreen mpv covers (see `MediaState::fullscreen_mpv_displays`).
    pub fn fullscreen_mpv_displays(&self) -> Vec<String> {
        self.state.try_borrow().map(|s| s.fullscreen_mpv_displays()).unwrap_or_default()
    }

    /// The HUD's "sleep" button: the browser discards the selected tab now (frees its memory; Play wakes it).
    /// Does nothing for a playback that is not an MPRIS-PRIME tab.
    pub fn discard_selected(&self) {
        self.call_dev("Discard");
    }

    /// The HUD's X button: closes the selected tab in the browser (Ctrl+Shift+T there brings it back). It used to only
    /// hide the entry (`Forget`), which a tab that was still playing undid at once.
    pub fn close_selected(&self) {
        let (tab, quit) = {
            let state = self.state.borrow();
            (state.prime_target(), state.quit_target())
        };
        if tab.is_some() {
            self.call_dev("CloseTab");
        } else if let Some(name) = quit {
            // MPRIS's standard Quit, for a player that says it can quit (mpv exits as if you pressed q in it).
            self.connection.call(
                Some(&name),
                MPRIS_PATH,
                ROOT_IFACE,
                "Quit",
                None,
                None,
                gio::DBusCallFlags::NONE,
                CALL_TIMEOUT_MS,
                gio::Cancellable::NONE,
                |_| {},
            );
        }
    }

    fn call_dev(&self, method: &str) {
        let Some(name) = self.state.borrow().prime_target() else { return };
        self.connection.call(
            Some(&name),
            MPRIS_PATH,
            DEV_IFACE,
            method,
            None,
            None,
            gio::DBusCallFlags::NONE,
            CALL_TIMEOUT_MS,
            gio::Cancellable::NONE,
            |_| {},
        );
    }

    /// Selects the next (+1) or previous (-1) player, wrapping around.
    pub fn cycle_player(&self, delta: i32) {
        self.state.borrow_mut().cycle(delta);
        self.changed();
    }

    fn changed(&self) {
        (self.on_change)();
    }

    /// Fire-and-forget: the player answers with a PropertiesChanged that updates the state.
    /// The target entry is chosen by MediaState::target_for; a skip with nobody able to skip
    /// has no target and is dropped.
    fn command(&self, method: &str) {
        let Some(name) = self.state.borrow().target_for(method) else {
            return;
        };
        self.call_player(&name, method);
    }

    /// Sends one argument-less MPRIS Player method to one bus name, without waiting for the reply.
    fn call_player(&self, name: &str, method: &str) {
        self.connection.call(
            Some(name),
            MPRIS_PATH,
            PLAYER_IFACE,
            method,
            None,
            None,
            gio::DBusCallFlags::NONE,
            CALL_TIMEOUT_MS,
            gio::Cancellable::NONE,
            |_| {},
        );
    }

    /// The HUD's Play/Pause and Pause keys (mediakeys.rs): pause the selected playback.
    pub fn pause_selected(&self) {
        self.command("Pause");
    }

    /// Play the selected playback (the target picked in the pop-up). If nothing is playing a second later (the
    /// entry was dead, or a sleeping tab did not wake), play the last playback seen Playing instead.
    pub fn play_selected(self: &Rc<Self>) {
        let Some(name) = self.state.borrow().target_for("Play") else { return };
        self.call_player(&name, "Play");
        self.watch_start(name);
    }

    /// Nothing is selected: toggle (PlayPause) the last available entry, so the key still does something, with
    /// the same watching and fallback as `play_selected`. Returns whether there was an entry to send it to.
    pub fn toggle_last(self: &Rc<Self>) -> bool {
        let Some(name) = self.state.borrow().last_available_target() else { return false };
        self.call_player(&name, "PlayPause");
        self.watch_start(name);
        true
    }

    /// Starts watching a Play that was just sent to `name`. If its tab is asleep, loading or being woken, the entry is
    /// SELECTED and held, and `is_waking` turns true at once, so the owner keeps the widget up on it for the whole
    /// wake-up. Then the first check runs after `FALLBACK_CHECK_MS`.
    fn watch_start(self: &Rc<Self>, name: String) {
        let phase = self.state.borrow().phase_of(&name);
        if phase_is_waking(&phase) {
            self.state.borrow_mut().select_named(&name);
            *self.waiting.borrow_mut() = Some(name.clone());
            (self.on_change)();
        }
        self.schedule_check(name, Instant::now(), FALLBACK_CHECK_MS);
    }

    /// One check of a Play (`since` = when it was sent), after `delay_ms`:
    ///   - something plays: it worked, the wait (if any) ends;
    ///   - the tab is waking (`phase_is_waking`) and the patience (`WAKE_PATIENCE`, `ASLEEP_PATIENCE`) is not used up:
    ///     keep the entry selected and look again in `WAKE_POLL_MS`; NO fallback, the tab is being woken;
    ///   - otherwise the press was dead: the owner shows the widget, and the selection moves to
    ///     `MediaState::fallback_target` (the last playback seen playing). That entry is only SELECTED, not played: no
    ///     command is sent to it, so the tab that was asked to play is the only one that can start.
    /// `glib::timeout_add_local_once` runs on the main loop; the weak reference lets it do nothing if `Media` is gone.
    fn schedule_check(self: &Rc<Self>, failed: String, since: Instant, delay_ms: u64) {
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(delay_ms), move || {
            let Some(this) = weak.upgrade() else { return };
            let verdict = {
                let Ok(mut state) = this.state.try_borrow_mut() else {
                    // the state is being modified at this very moment: look again shortly instead of dropping the check
                    this.schedule_check(failed, since, 250);
                    return;
                };
                state.judge_press(&failed, since.elapsed())
            };
            let waiting_here = |this: &Media| this.waiting.borrow().as_deref() == Some(failed.as_str());
            match verdict {
                PressVerdict::Wait => {
                    *this.waiting.borrow_mut() = Some(failed.clone());
                    (this.on_change)();
                    this.schedule_check(failed, since, WAKE_POLL_MS);
                }
                // a ready tab that may still start: look again, change and show nothing
                PressVerdict::Pending => this.schedule_check(failed, since, WAKE_POLL_MS),
                // slow for the first time: the widget shows (a press is never silent), the selection stays
                PressVerdict::Doubt => {
                    this.dead_press.set(true);
                    (this.on_change)();
                }
                PressVerdict::Started => {
                    if waiting_here(&this) {
                        *this.waiting.borrow_mut() = None;
                        (this.on_change)();
                    }
                }
                PressVerdict::Dead => {
                    if waiting_here(&this) {
                        *this.waiting.borrow_mut() = None;
                    }
                    this.dead_press.set(true); // nothing started: the owner shows the widget, with or without a fallback
                    (this.on_change)();
                }
            }
        });
    }

    /// Pause every playing playback (one entry each), then select the one that was playing so the next
    /// Play/Pause resumes it rather than an unrelated entry the widget was showing.
    pub fn pause_playing(&self) {
        let names = self.state.borrow().pause_targets_of_playing();
        for name in names {
            self.call_player(&name, "Pause");
        }
        if self.state.borrow_mut().select_last_playing() {
            (self.on_change)();
        }
    }

    /// What the Play/Pause and Pause keys decide from, or None while the state is being modified.
    pub fn key_state(&self) -> Option<KeyState> {
        self.state.try_borrow().ok().map(|s| s.key_state())
    }

    fn subscribe(self: &Rc<Self>) {
        // A SignalSubscription unsubscribes when dropped, and so does its weak form: they MUST be
        // kept alive in `self.subscriptions` or no signal ever arrives (an earlier version
        // dropped them right away and the widget never saw a player appear, change or vanish).
        let mut subs = Vec::new();
        let weak = Rc::downgrade(self);
        subs.push(self.connection.subscribe_to_signal(
            Some(BUS_NAME),
            Some(BUS_NAME),
            Some("NameOwnerChanged"),
            Some(BUS_PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                let Some(this) = weak.upgrade() else { return };
                let Some((name, _old, new_owner)) = signal.parameters.get::<(String, String, String)>() else {
                    return;
                };
                if !is_player_name(&name) {
                    return;
                }
                if new_owner.is_empty() {
                    this.remove_player(&name);
                } else {
                    this.add_player(name);
                }
            },
        ));

        let weak = Rc::downgrade(self);
        subs.push(self.connection.subscribe_to_signal(
            None,
            Some(PROPS_IFACE),
            Some("PropertiesChanged"),
            Some(MPRIS_PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                let Some(this) = weak.upgrade() else { return };
                let Some((iface, changed, _invalidated)) =
                    signal.parameters.get::<(String, Props, Vec<String>)>()
                else {
                    return;
                };
                if iface == PLAYER_IFACE {
                    this.properties_changed(signal.sender_name, &changed);
                }
            },
        ));

        let weak = Rc::downgrade(self);
        subs.push(self.connection.subscribe_to_signal(
            None,
            Some(PLAYER_IFACE),
            Some("Seeked"),
            Some(MPRIS_PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                let Some(this) = weak.upgrade() else { return };
                let Some((us,)) = signal.parameters.get::<(i64,)>() else { return };
                {
                    let mut st = this.state.borrow_mut();
                    if let Some(p) = st.players.iter_mut().find(|p| p.owner == signal.sender_name) {
                        p.set_position(us);
                    }
                }
                this.changed();
            },
        ));
        *self.subscriptions.borrow_mut() = subs;
    }

    /// Adds every player already running. (Players that start later arrive as NameOwnerChanged.)
    fn discover(self: &Rc<Self>) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let Ok(reply) = this
                .connection
                .call_future(
                    Some(BUS_NAME),
                    BUS_PATH,
                    BUS_NAME,
                    "ListNames",
                    None,
                    None,
                    gio::DBusCallFlags::NONE,
                    CALL_TIMEOUT_MS,
                )
                .await
            else {
                return;
            };
            let Some((names,)) = reply.get::<(Vec<String>,)>() else { return };
            for name in names.into_iter().filter(|n| is_player_name(n)) {
                this.add_player(name);
            }
        });
    }

    fn add_player(self: &Rc<Self>, name: String) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let Some(owner) = name_owner(&this.connection, &name).await else { return };
            let Some(props) = get_all(&this.connection, &name).await else { return };
            let identity = get_prop(&this.connection, &name, ROOT_IFACE, "Identity")
                .await
                .and_then(|v| v.get::<String>())
                .unwrap_or_else(|| name.trim_start_matches(MPRIS_PREFIX).to_string());

            let desktop_entry = get_prop(&this.connection, &name, ROOT_IFACE, "DesktopEntry")
                .await
                .and_then(|v| v.get::<String>())
                .unwrap_or_default();
            let can_quit = get_prop(&this.connection, &name, ROOT_IFACE, "CanQuit")
                .await
                .and_then(|v| v.get::<bool>())
                .unwrap_or(false);
            let conn_pid = connection_pid(&this.connection, &owner).await;
            let mut player = Player::new(name.clone(), owner, identity);
            player.desktop_entry = desktop_entry;
            player.can_quit = can_quit;
            player.conn_pid = conn_pid;
            player.apply(&props);
            {
                let mut st = this.state.borrow_mut();
                st.players.retain(|p| p.bus_name != name);
                st.players.push(player);
                st.players.sort_by(|a, b| a.bus_name.cmp(&b.bus_name));
                st.reselect();
            }
            this.changed();
            this.ensure_art(&name);
        });
    }

    fn remove_player(self: &Rc<Self>, name: &str) {
        {
            let mut st = self.state.borrow_mut();
            // If the entry being removed is the one remembered as selected but the playback has
            // other entries (e.g. the bridge entry of a tab whose native entry stays), keep the
            // selection on one of those instead of dropping it.
            if st.selected.as_deref() == Some(name) {
                let peer = st
                    .current_group()
                    .and_then(|g| g.into_iter().find(|&i| st.players[i].bus_name != name))
                    .map(|i| st.players[i].bus_name.clone());
                if peer.is_some() {
                    st.selected = peer;
                }
            }
            st.players.retain(|p| p.bus_name != name);
            st.reselect();
        }
        self.changed();
    }

    /// Starts downloading this entry's art if it is an https URL that has no picture yet and
    /// hasn't been tried. Re-checks when the download ends in case the track changed meanwhile.
    fn ensure_art(self: &Rc<Self>, bus_name: &str) {
        let url = {
            let mut st = self.state.borrow_mut();
            let Some(p) = st.players.iter_mut().find(|p| p.bus_name == bus_name) else {
                return;
            };
            if p.art.is_some() || p.art_fetching || p.art_failed || !p.art_url.starts_with("https://") {
                return;
            }
            p.art_fetching = true;
            p.art_url.clone()
        };
        let this = Rc::clone(self);
        let bus_name = bus_name.to_string();
        glib::spawn_future_local(async move {
            let art = fetch_art(&url).await;
            {
                let mut st = this.state.borrow_mut();
                if let Some(p) = st.players.iter_mut().find(|p| p.bus_name == bus_name) {
                    // Only if the track didn't change while downloading (a changed URL already
                    // reset these flags and is handled by its own call).
                    if p.art_url == url {
                        p.art_fetching = false;
                        p.art_failed = art.is_none();
                        p.art = art;
                    }
                }
            }
            this.changed();
            this.ensure_art(&bus_name);
        });
    }

    fn properties_changed(self: &Rc<Self>, sender: &str, changed: &Props) {
        let (refetch, bus_name) = {
            let mut st = self.state.borrow_mut();
            let Some(player) = st.players.iter_mut().find(|p| p.owner == sender) else {
                return;
            };
            let refetch = player.apply(changed);
            let bus_name = player.bus_name.clone();
            st.reselect();
            (refetch, bus_name)
        };
        self.changed();
        self.ensure_art(&bus_name);

        if refetch {
            // The new position isn't in the signal; ask for it once.
            let this = Rc::clone(self);
            glib::spawn_future_local(async move {
                let Some(us) = get_prop(&this.connection, &bus_name, PLAYER_IFACE, "Position")
                    .await
                    .and_then(|v| v.get::<i64>())
                else {
                    return;
                };
                {
                    let mut st = this.state.borrow_mut();
                    if let Some(p) = st.players.iter_mut().find(|p| p.bus_name == bus_name) {
                        p.set_position(us);
                    }
                }
                this.changed();
            });
        }
    }
}

fn is_player_name(name: &str) -> bool {
    name.starts_with(MPRIS_PREFIX) && name != PLAYERCTLD
}

async fn name_owner(conn: &gio::DBusConnection, name: &str) -> Option<String> {
    let params = (name.to_string(),).to_variant();
    let reply = conn
        .call_future(
            Some(BUS_NAME),
            BUS_PATH,
            BUS_NAME,
            "GetNameOwner",
            Some(&params),
            None,
            gio::DBusCallFlags::NONE,
            CALL_TIMEOUT_MS,
        )
        .await
        .ok()?;
    reply.get::<(String,)>().map(|(owner,)| owner)
}

/// PID of the process behind a unique bus name (":1.99"), used to tell which entries belong
/// to the same browser.
async fn connection_pid(conn: &gio::DBusConnection, owner: &str) -> Option<u32> {
    let params = (owner.to_string(),).to_variant();
    let reply = conn
        .call_future(
            Some(BUS_NAME),
            BUS_PATH,
            BUS_NAME,
            "GetConnectionUnixProcessID",
            Some(&params),
            None,
            gio::DBusCallFlags::NONE,
            CALL_TIMEOUT_MS,
        )
        .await
        .ok()?;
    reply.get::<(u32,)>().map(|(pid,)| pid)
}

async fn get_all(conn: &gio::DBusConnection, name: &str) -> Option<Props> {
    let params = (PLAYER_IFACE.to_string(),).to_variant();
    let reply = conn
        .call_future(
            Some(name),
            MPRIS_PATH,
            PROPS_IFACE,
            "GetAll",
            Some(&params),
            None,
            gio::DBusCallFlags::NONE,
            CALL_TIMEOUT_MS,
        )
        .await
        .ok()?;
    reply.get::<(Props,)>().map(|(props,)| props)
}

async fn get_prop(conn: &gio::DBusConnection, name: &str, iface: &str, prop: &str) -> Option<glib::Variant> {
    let params = (iface.to_string(), prop.to_string()).to_variant();
    let reply = conn
        .call_future(
            Some(name),
            MPRIS_PATH,
            PROPS_IFACE,
            "Get",
            Some(&params),
            None,
            gio::DBusCallFlags::NONE,
            CALL_TIMEOUT_MS,
        )
        .await
        .ok()?;
    reply.get::<(glib::Variant,)>().map(|(value,)| value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(entries: Vec<(&str, glib::Variant)>) -> Props {
        entries.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
    }

    fn metadata(title: &str, artist: &[&str], length: i64) -> glib::Variant {
        let artists: Vec<String> = artist.iter().map(|s| s.to_string()).collect();
        props(vec![
            ("xesam:title", title.to_variant()),
            ("xesam:artist", artists.to_variant()),
            ("xesam:album", "An Album".to_variant()),
            ("mpris:length", length.to_variant()),
        ])
        .to_variant()
    }

    fn player() -> Player {
        Player::new("org.mpris.MediaPlayer2.test".into(), ":1.1".into(), "Test".into())
    }

    #[test]
    fn parses_metadata_and_status() {
        let mut p = player();
        let refetch = p.apply(&props(vec![
            ("PlaybackStatus", "Playing".to_variant()),
            ("Metadata", metadata("Song", &["A", "B"], 200_000_000)),
        ]));
        assert!(refetch, "a status/metadata change must ask for a fresh position");
        assert_eq!(p.status, Status::Playing);
        assert_eq!(p.title, "Song");
        assert_eq!(p.artist, "A, B");
        assert_eq!(p.album, "An Album");
        assert_eq!(p.length_us, 200_000_000);
    }

    /// Metadata of an MPRIS-PRIME entry: the usual keys plus the browser tag and the capability flags.
    fn prime_metadata(can_loop: bool, can_shuffle: bool, can_playlist_loop: bool) -> glib::Variant {
        props(vec![
            ("xesam:title", "Song".to_variant()),
            ("mpris:length", 200_000_000i64.to_variant()),
            ("prime:browser", "brave".to_variant()),
            ("prime:can_loop", can_loop.to_variant()),
            ("prime:can_shuffle", can_shuffle.to_variant()),
            ("prime:can_playlist_loop", can_playlist_loop.to_variant()),
        ])
        .to_variant()
    }

    #[test]
    fn mpris_prime_capability_keys_are_read_from_the_metadata() {
        let mut p = player();
        assert_eq!(p.prime, None, "an ordinary entry has none");
        p.apply(&props(vec![("Metadata", prime_metadata(true, false, true))]));
        assert_eq!(p.prime, Some(PrimeCaps { loop_: true, shuffle: false, playlist_loop: true }));
        assert_eq!(browser_family(&p), Some("chromium"), "its browser tag says which browser it is");
        p.apply(&props(vec![("Metadata", metadata("Song", &["A"], 200_000_000))]));
        assert_eq!(p.prime, None, "metadata without the keys clears it again");
    }

    #[test]
    fn an_mpris_prime_entry_decides_loop_and_shuffle_by_its_own_flags() {
        let mut p = Player::new("org.mpris.MediaPlayer2.mpris_prime.p1_t2".into(), ":1.9".into(), "youtube.com".into());
        // The host exposes both properties on every tab, so merely having them proves nothing.
        p.loop_status = Some(Loop::None);
        p.shuffle = Some(false);
        p.can_next = true; // MPRIS-PRIME reports Next as available on almost every tab
        assert!(p.supports_loop() && p.supports_shuffle(), "without flags it is judged like any entry");

        p.prime = Some(PrimeCaps { loop_: true, shuffle: false, playlist_loop: false });
        assert!(p.supports_loop());
        assert!(!p.supports_shuffle(), "a tab without a shuffle control must not light the button");
        assert!(!p.in_playlist(), "being able to skip says nothing about a playlist for such an entry");

        p.prime = Some(PrimeCaps { loop_: false, shuffle: false, playlist_loop: false });
        assert!(!p.supports_loop(), "a Web Audio tab cannot loop");

        p.prime = Some(PrimeCaps { loop_: true, shuffle: true, playlist_loop: true });
        assert!(p.supports_loop() && p.supports_shuffle() && p.in_playlist());
        // and without the properties there is nothing to write to, flags or not
        p.shuffle = None;
        assert!(!p.supports_shuffle());
    }

    #[test]
    fn an_mpris_prime_entry_hides_the_other_sources_of_the_same_browser_only() {
        let mut native = entry("org.mpris.MediaPlayer2.brave.instance1", ":1.1", 100_000_000, Status::Playing);
        native.conn_pid = Some(100);
        let mut pbi = entry("org.mpris.MediaPlayer2.plasma-browser-integration", ":1.2", 100_000_000, Status::Playing);
        pbi.kde_pid = Some(100);
        let mut ours = entry("org.mpris.MediaPlayer2.mpris_prime.p100_t7", ":1.3", 100_000_000, Status::Playing);
        ours.prime = Some(PrimeCaps { loop_: true, shuffle: false, playlist_loop: false });
        ours.prime_pid = Some(100);
        ours.browser_tag = "brave".into();
        let mut other = entry("org.mpris.MediaPlayer2.firefox.instance2", ":1.4", 50_000_000, Status::Playing);
        other.conn_pid = Some(200);

        let mut st = MediaState::default();
        st.players = vec![native, pbi, ours, other];
        let shown: Vec<usize> = st.groups().into_iter().flatten().collect();
        assert_eq!(shown, vec![2, 3], "ours and another browser's entry stay; Brave's own and Plasma Integration's go");
        assert!(!st.superseded_with(false, &st.players[0]), "with the switch off nothing is hidden");
        assert!(!st.superseded_with(true, &st.players[2]), "an MPRIS-PRIME entry is never hidden by itself");

        // Without an MPRIS-PRIME entry nothing is hidden: the widget works on a machine without it.
        st.players.remove(2);
        let shown: Vec<usize> = st.groups().into_iter().flatten().collect();
        assert_eq!(shown, vec![0, 1, 2], "the old sources are all still listed");

        // An MPRIS-PRIME entry that is blank (no media) hides nothing either.
        let mut empty = entry("org.mpris.MediaPlayer2.mpris_prime.p100_t9", ":1.5", 0, Status::Stopped);
        empty.prime = Some(PrimeCaps { loop_: false, shuffle: false, playlist_loop: false });
        empty.prime_pid = Some(100);
        st.players.push(empty);
        assert!(!st.superseded(&st.players[0]), "a blank MPRIS-PRIME entry does not hide the browser's own");
    }

    #[test]
    fn artist_may_be_a_plain_string() {
        let mut p = player();
        let md = props(vec![("xesam:artist", "Solo".to_variant())]).to_variant();
        p.apply(&props(vec![("Metadata", md)]));
        assert_eq!(p.artist, "Solo");
    }

    #[test]
    fn progress_is_frozen_while_paused_and_none_without_length() {
        let mut p = player();
        assert!(p.progress().is_none());
        p.apply(&props(vec![("Metadata", metadata("S", &["A"], 100_000_000))]));
        p.apply(&props(vec![("Position", 25_000_000i64.to_variant())]));
        p.status = Status::Paused;
        let progress = p.progress().expect("length known");
        assert!((progress - 0.25).abs() < 1e-9, "paused progress must not drift: {progress}");
    }

    #[test]
    fn selection_follows_the_playing_player_until_picked_by_hand() {
        let mut st = MediaState::default();
        let mut a = Player::new("a".into(), ":1.1".into(), "A".into());
        let mut b = Player::new("b".into(), ":1.2".into(), "B".into());
        a.title = "A".into();
        b.title = "B".into();
        a.status = Status::Paused;
        b.status = Status::Playing;
        st.players = vec![a, b];
        st.reselect();
        assert_eq!(st.selection(), Some((2, 2)), "auto mode picks the playing player");

        st.cycle(-1);
        assert_eq!(st.selection(), Some((1, 2)));
        st.players[0].status = Status::Paused;
        st.players[1].status = Status::Playing;
        st.reselect();
        assert_eq!(st.selection(), Some((1, 2)), "a manual pick is not overridden");

        st.players.remove(0);
        st.reselect();
        assert_eq!(st.selection(), Some((1, 1)), "a vanished selection falls back to auto");
    }

    #[test]
    fn playing_playbacks_counts_every_player_that_is_playing() {
        let mut st = MediaState::default();
        assert_eq!(st.playing_playbacks(), 0);
        let mut a = Player::new("a".into(), ":1.1".into(), "A".into());
        let mut b = Player::new("b".into(), ":1.2".into(), "B".into());
        a.title = "A".into();
        b.title = "B".into();
        a.status = Status::Playing;
        b.status = Status::Playing;
        st.players = vec![a, b];
        st.reselect();
        assert_eq!(st.playing_playbacks(), 2, "both count, not only the selected one");
        st.players[0].status = Status::Paused;
        assert_eq!(st.playing_playbacks(), 1, "pausing one drops the count by one");
        st.players[1].status = Status::Stopped;
        assert_eq!(st.playing_playbacks(), 0);
    }

    #[test]
    fn the_last_available_target_is_the_last_shown_entry_else_the_newest_entry() {
        let mut st = MediaState::default();
        assert_eq!(st.last_available_target(), None, "no entry at all");
        let mut a = Player::new("a".into(), ":1.1".into(), "A".into());
        let mut b = Player::new("b".into(), ":1.2".into(), "B".into());
        a.title = "A".into();
        b.title = "B".into();
        a.status = Status::Playing;
        b.status = Status::Paused;
        st.players = vec![a, b];
        st.reselect(); // auto picks the playing one, "a"
        assert!(st.key_state().has_selected && st.key_state().last_available);
        assert_eq!(st.last_available_target().as_deref(), Some("a"));

        // everything stops and goes blank (stopped, no title, no length): nothing is selected any more ...
        for p in st.players.iter_mut() {
            p.status = Status::Stopped;
            p.title.clear();
        }
        st.reselect();
        let k = st.key_state();
        assert!(!k.has_selected && !k.any_playing, "nothing selected, nothing playing");
        // ... but the key can still toggle the entry that was last shown
        assert!(k.last_available);
        assert_eq!(st.last_available_target().as_deref(), Some("a"));

        // the remembered entry goes away: the newest remaining entry takes over
        st.players.remove(0);
        assert_eq!(st.last_available_target().as_deref(), Some("b"));
        st.players.clear();
        assert_eq!(st.last_available_target(), None);
        assert!(!st.key_state().last_available);
    }

    #[test]
    fn the_fallback_is_the_last_playback_seen_playing_and_never_the_failed_one() {
        let mut st = MediaState::default();
        let mut a = Player::new("a".into(), ":1.1".into(), "A".into());
        let mut b = Player::new("b".into(), ":1.2".into(), "B".into());
        a.title = "A".into();
        b.title = "B".into();
        a.status = Status::Playing;
        b.status = Status::Paused;
        st.players = vec![a, b];
        st.reselect(); // "a" plays: remembered
        assert_eq!(st.fallback_target("b").as_deref(), Some("a"));
        assert_eq!(st.fallback_target("a"), None, "the entry that failed is not its own fallback");

        // "a" pauses, the user picks "b" by hand: the fallback is still "a"
        st.players[0].status = Status::Paused;
        st.cycle(1);
        st.reselect();
        assert_eq!(st.selected.as_deref(), Some("b"));
        assert_eq!(st.fallback_target("b").as_deref(), Some("a"));

        // "a" goes blank: nothing usable to fall back to
        st.players[0].status = Status::Stopped;
        st.players[0].title.clear();
        assert_eq!(st.fallback_target("b"), None);
    }

    #[test]
    fn select_last_playing_moves_the_selection_back_to_what_was_playing() {
        let mut st = MediaState::default();
        let mut a = Player::new("a".into(), ":1.1".into(), "A".into());
        let mut b = Player::new("b".into(), ":1.2".into(), "B".into());
        a.title = "A".into();
        b.title = "B".into();
        a.status = Status::Playing;
        b.status = Status::Paused;
        st.players = vec![a, b];
        st.reselect();
        st.cycle(1); // the user looks at "b", which is not playing
        assert_eq!(st.selected.as_deref(), Some("b"));
        st.players[0].status = Status::Paused; // "a" gets paused by the key
        assert!(st.select_last_playing());
        assert_eq!(st.selected.as_deref(), Some("a"));
        st.reselect();
        assert_eq!(st.selected.as_deref(), Some("a"), "held by hand: auto-follow does not move off it");
        st.players.remove(0);
        assert!(!st.select_last_playing(), "the playback is gone");
    }

    #[test]
    fn the_tab_phase_reaches_the_view_and_has_a_label_unless_ready() {
        let mut st = MediaState::default();
        let mut tab = Player::new("org.mpris.MediaPlayer2.mpris_prime.p1_t7".into(), ":1.1".into(), "Youtube".into());
        tab.title = "T".into();
        tab.length_us = 1_000_000;
        tab.status = Status::Paused;
        st.players = vec![tab];
        st.reselect();
        assert_eq!(st.current_view().unwrap().phase, "", "no report: nothing known, no tab buttons");
        // (word, shown as a text line, expected view phase)
        for (word, labelled, expected) in [
            ("loading", true, "loading"),
            ("asleep", true, "asleep"),
            ("reviving", true, "reviving"),
            ("stuck", true, "stuck"),
            ("ready", false, "ready"),
            ("???", false, ""),
        ] {
            st.players[0].phase = word.to_string();
            assert_eq!(phase_label(word).is_some(), labelled, "{word}");
            assert_eq!(st.current_view().unwrap().phase, expected, "{word}");
        }
        assert!(phase_is_busy("loading") && phase_is_busy("reviving") && phase_is_busy("stuck"));
        assert!(!phase_is_busy("ready") && !phase_is_busy("asleep") && !phase_is_busy(""));
    }

    #[test]
    fn the_tab_buttons_talk_to_the_selected_mpris_prime_entry_only() {
        let mut st = MediaState::default();
        let mut tab = Player::new("org.mpris.MediaPlayer2.mpris_prime.p1_t7".into(), ":1.1".into(), "Youtube".into());
        let mut other = Player::new("org.mpris.MediaPlayer2.spotify".into(), ":1.2".into(), "Spotify".into());
        for p in [&mut tab, &mut other] {
            p.title = "T".into();
            p.length_us = 1_000_000;
            p.status = Status::Paused;
        }
        st.players = vec![other, tab];
        st.selected = Some("org.mpris.MediaPlayer2.spotify".into());
        assert_eq!(st.prime_target(), None, "a player that is not a browser tab has no tab buttons");
        st.selected = Some("org.mpris.MediaPlayer2.mpris_prime.p1_t7".into());
        assert_eq!(st.prime_target().as_deref(), Some("org.mpris.MediaPlayer2.mpris_prime.p1_t7"));
    }

    #[test]
    fn the_mpv_script_reports_are_parsed() {
        assert_eq!(
            parse_mpv_state("4242 focused fullscreen DP-1,HDMI-A-1"),
            Some((4242, Some(MpvWindow { focused: true, fullscreen: true, displays: vec!["DP-1".into(), "HDMI-A-1".into()] })))
        );
        assert_eq!(parse_mpv_state("7 unfocused windowed -"), Some((7, Some(MpvWindow::default()))));
        assert_eq!(parse_mpv_state("7 unfocused windowed"), Some((7, Some(MpvWindow::default()))), "displays may be missing");
        assert_eq!(parse_mpv_state("7 gone"), Some((7, None)));
        assert_eq!(parse_mpv_state("seven focused fullscreen"), None);
        assert_eq!(parse_mpv_state("7 sleepy fullscreen"), None);
        assert_eq!(parse_mpv_state(""), None);
    }

    #[test]
    fn the_focused_mpv_is_found_by_its_process_and_its_fullscreen_display_is_listed() {
        let mut st = MediaState::default();
        let mut mpv = Player::new("org.mpris.MediaPlayer2.mpv".into(), ":1.9".into(), "mpv".into());
        mpv.title = "Film".into();
        mpv.length_us = 1_000_000;
        mpv.status = Status::Paused;
        mpv.conn_pid = Some(4242);
        mpv.can_quit = true;
        let mut tab = Player::new("org.mpris.MediaPlayer2.mpris_prime.p1_t7".into(), ":1.1".into(), "Youtube".into());
        tab.title = "Song".into();
        tab.length_us = 1_000_000;
        tab.status = Status::Playing;
        st.players = vec![mpv, tab];
        st.reselect();
        assert_eq!(st.focused_mpv_entry(), None, "no report yet: mpv gets no priority");
        assert!(st.set_mpv_state("4242 unfocused fullscreen DP-1"));
        assert_eq!(st.focused_mpv_entry(), None, "fullscreen but not focused: no priority");
        assert_eq!(st.fullscreen_mpv_displays(), vec!["DP-1".to_string()], "but its monitor gets no pop-up");
        assert!(st.set_mpv_state("4242 focused fullscreen DP-1"));
        assert_eq!(st.focused_mpv_entry().as_deref(), Some("org.mpris.MediaPlayer2.mpv"));
        // KWin: the current desktop has a fullscreen window on DP-1 -> still hidden there; it moves to another desktop
        // (KWin reports no fullscreen output on the desktop you are on) -> the pop-up shows again
        st.set_desktop_fullscreen_outputs(vec!["DP-1".into()]);
        assert_eq!(st.fullscreen_mpv_displays(), vec!["DP-1".to_string()], "fullscreen on the desktop you are on");
        st.set_desktop_fullscreen_outputs(vec![]);
        assert!(st.fullscreen_mpv_displays().is_empty(), "you switched to another desktop: the pop-up shows");
        st.set_desktop_fullscreen_outputs(vec!["HDMI-A-1".into()]);
        assert!(st.fullscreen_mpv_displays().is_empty(), "a fullscreen window on another monitor does not count for DP-1");
        st.set_desktop_fullscreen_outputs(vec!["DP-1".into()]);
        assert!(st.set_mpv_state("4242 focused windowed DP-1"));
        assert!(st.fullscreen_mpv_displays().is_empty(), "windowed: the pop-up may show there again");
        assert!(st.select_named("org.mpris.MediaPlayer2.mpv"), "what Media::select_focused_mpv does on a key press");
        assert_eq!(st.selected_mpv_pid(), Some(4242), "mpv is selected");
        assert!(st.current_view().is_some_and(|v| v.closable), "the X is offered for mpv");
        assert_eq!(st.quit_target().as_deref(), Some("org.mpris.MediaPlayer2.mpv"));
        assert!(is_mpv_name("org.mpris.MediaPlayer2.mpv.instance-eoPpjTbJ"));
        assert!(!is_mpv_name("org.mpris.MediaPlayer2.mpvlike"), "only mpv itself");
        assert!(st.select_named("org.mpris.MediaPlayer2.mpris_prime.p1_t7"));
        assert_eq!(st.selected_mpv_pid(), None, "a browser tab is not mpv");
        assert!(st.set_mpv_state("4242 gone"));
        assert_eq!(st.focused_mpv_entry(), None);
        assert!(!st.set_mpv_state("nonsense"));
    }

    #[test]
    fn any_player_that_can_quit_gets_the_x_but_never_a_browser() {
        let player = |bus: &str, identity: &str, desktop: &str, can_quit: bool| {
            let mut p = Player::new(bus.into(), ":1.5".into(), identity.into());
            p.desktop_entry = desktop.into();
            p.can_quit = can_quit;
            p
        };
        assert!(quittable(&player("org.mpris.MediaPlayer2.spotify", "Spotify", "spotify", true)));
        assert!(quittable(&player("org.mpris.MediaPlayer2.vlc", "VLC media player", "vlc", true)));
        assert!(!quittable(&player("org.mpris.MediaPlayer2.vlc", "VLC media player", "vlc", false)), "it must say it can quit");
        assert!(!quittable(&player("org.mpris.MediaPlayer2.brave", "Brave", "brave-browser", true)), "a browser's own entry");
        assert!(!quittable(&player("org.mpris.MediaPlayer2.firefox.instance_1_2", "Mozilla Firefox", "firefox", true)));
        assert!(!quittable(&player("org.mpris.MediaPlayer2.zen", "Zen", "zen", true)), "matched by its name too");
        assert!(
            !quittable(&player("org.mpris.MediaPlayer2.plasma-browser-integration", "Brave", "", true)),
            "a browser bridge entry"
        );

        let mut st = MediaState::default();
        let mut spotify = player("org.mpris.MediaPlayer2.spotify", "Spotify", "spotify", true);
        spotify.title = "Song".into();
        spotify.length_us = 1_000_000;
        spotify.status = Status::Playing;
        st.players = vec![spotify];
        st.reselect();
        assert!(st.current_view().is_some_and(|v| v.closable));
        assert_eq!(st.quit_target().as_deref(), Some("org.mpris.MediaPlayer2.spotify"));
        st.players[0].can_quit = false;
        assert!(st.current_view().is_some_and(|v| !v.closable), "no X for a player that cannot quit");
        assert_eq!(st.quit_target(), None);
    }

    /// Two tabs: "wake" (the one being played) and "good" (played properly before); `phase` is wake's phase.
    fn waking_setup(phase: &str) -> MediaState {
        let mut st = MediaState::default();
        for (name, owner) in [("org.mpris.MediaPlayer2.mpris_prime.p1_t1", ":1.1"), ("org.mpris.MediaPlayer2.mpris_prime.p1_t2", ":1.2")] {
            let mut p = Player::new(name.into(), owner.into(), "Youtube".into());
            p.title = name.rsplit('_').next().unwrap().to_string();
            p.length_us = 1_000_000;
            p.status = Status::Paused;
            p.phase = "ready".into();
            st.players.push(p);
        }
        st.players[1].status = Status::Playing; // "good" plays, so it is remembered ...
        st.reselect();
        st.players[1].status = Status::Paused; // ... then pauses
        st.players[0].phase = phase.to_string();
        st.select_named("org.mpris.MediaPlayer2.mpris_prime.p1_t1"); // the user shows the tab to wake
        st
    }

    const WAKE: &str = "org.mpris.MediaPlayer2.mpris_prime.p1_t1";
    const GOOD: &str = "org.mpris.MediaPlayer2.mpris_prime.p1_t2";

    #[test]
    fn a_tab_that_is_waking_is_waited_for_and_stays_selected() {
        for phase in ["reviving", "loading", "stuck"] {
            let mut st = waking_setup(phase);
            assert_eq!(st.judge_press(WAKE, Duration::from_secs(1)), PressVerdict::Wait, "{phase} at 1 s");
            assert_eq!(st.judge_press(WAKE, Duration::from_secs(25)), PressVerdict::Wait, "{phase} at 25 s");
            assert_eq!(st.selected.as_deref(), Some(WAKE), "{phase}: the woken tab stays selected, no fallback to the last played");
            assert!(!st.is_dead(WAKE), "{phase}: not marked dead while waking");
        }
    }

    #[test]
    fn a_tab_that_stays_asleep_or_waking_too_long_is_given_up_on() {
        let mut st = waking_setup("asleep");
        assert_eq!(st.judge_press(WAKE, Duration::from_secs(4)), PressVerdict::Wait, "asleep for 4 s: its wake-up may still start");
        assert_eq!(st.judge_press(WAKE, Duration::from_secs(6)), PressVerdict::Dead, "asleep for 6 s: nothing woke it");
        assert_eq!(st.selected.as_deref(), Some(GOOD), "then the selection falls back to the last playable one");
        let mut st = waking_setup("reviving");
        assert_eq!(st.judge_press(WAKE, Duration::from_secs(31)), PressVerdict::Dead, "a wake that takes over 30 s is dead");
        assert!(st.is_dead(WAKE));
    }

    #[test]
    fn a_slow_ready_tab_keeps_the_selection_until_it_has_failed_twice() {
        let mut st = waking_setup("ready");
        assert_eq!(st.judge_press(WAKE, Duration::from_secs(1)), PressVerdict::Pending, "1 s: a healthy page may still be starting");
        assert_eq!(st.judge_press(WAKE, Duration::from_secs(3)), PressVerdict::Pending, "3 s: still within the patience");
        assert_eq!(st.selected.as_deref(), Some(WAKE));
        // first time it did not start in 4 s: a doubt, the widget shows, nothing changes
        assert_eq!(st.judge_press(WAKE, Duration::from_secs(4)), PressVerdict::Doubt);
        assert_eq!(st.selected.as_deref(), Some(WAKE), "one slow start must not move the selection off a good page");
        assert!(!st.is_dead(WAKE), "and it is not marked dead");
        // pressed again and again it did not start: now it is dead and the selection falls back
        assert_eq!(st.judge_press(WAKE, Duration::from_secs(4)), PressVerdict::Dead);
        assert_eq!(st.selected.as_deref(), Some(GOOD));
        assert!(st.is_dead(WAKE));
    }

    #[test]
    fn a_tab_that_starts_late_clears_its_strike() {
        let mut st = waking_setup("ready");
        assert_eq!(st.judge_press(WAKE, Duration::from_secs(5)), PressVerdict::Doubt);
        st.players[0].status = Status::Playing; // it did start, a little late
        assert_eq!(st.judge_press(WAKE, Duration::from_secs(6)), PressVerdict::Started);
        st.players[0].status = Status::Paused;
        assert_eq!(st.judge_press(WAKE, Duration::from_secs(5)), PressVerdict::Doubt, "the next slow start is a first strike again");
        assert_eq!(st.selected.as_deref(), Some(WAKE));
    }

    #[test]
    fn a_playing_tab_that_was_waking_is_fine() {
        let mut st = waking_setup("reviving");
        st.players[0].status = Status::Playing; // the woken tab started
        assert_eq!(st.judge_press(WAKE, Duration::from_secs(8)), PressVerdict::Started);
        assert!(!st.is_dead(WAKE));
    }

    #[test]
    fn the_phase_of_an_entry_is_what_its_tab_reports() {
        let st = waking_setup("loading");
        assert_eq!(st.phase_of(WAKE), "loading");
        assert_eq!(st.phase_of(GOOD), "ready");
        assert_eq!(st.phase_of("nobody"), "");
        assert!(phase_is_waking("asleep") && phase_is_waking("loading") && phase_is_waking("reviving") && phase_is_waking("stuck"));
        assert!(!phase_is_waking("ready") && !phase_is_waking(""));
    }

    /// Three browser tabs a < b < c (bus-name order), all with a title and a length.
    fn three_tabs() -> MediaState {
        let mut st = MediaState::default();
        for (name, owner) in [("a", ":1.1"), ("b", ":1.2"), ("c", ":1.3")] {
            let mut p = Player::new(name.into(), owner.into(), name.to_uppercase());
            p.title = name.to_uppercase();
            p.length_us = 1_000_000;
            p.status = Status::Paused;
            st.players.push(p);
        }
        st
    }

    #[test]
    fn the_fallback_is_the_most_recently_played_and_skips_entries_that_just_failed() {
        let mut st = three_tabs();
        // a played first, then b: b is the most recent
        st.players[0].status = Status::Playing;
        st.reselect();
        st.players[0].status = Status::Paused;
        st.players[1].status = Status::Playing;
        st.reselect();
        st.players[1].status = Status::Paused;
        st.reselect();
        assert_eq!(st.fallback_target("c").as_deref(), Some("b"), "the most recent, not the first by name");
        st.mark_dead("b");
        assert_eq!(st.fallback_target("c").as_deref(), Some("a"), "b just failed: the next most recent");
        st.mark_dead("a");
        assert_eq!(st.fallback_target("c"), None, "everything known failed: nothing to fall back to");
        // b really plays again: it is trusted again
        st.players[1].status = Status::Playing;
        st.reselect();
        assert_eq!(st.fallback_target("c").as_deref(), Some("b"));
    }

    #[test]
    fn a_dead_tab_that_plays_for_a_moment_does_not_hide_the_real_fallback() {
        // p played properly; d (the dead one) plays for a moment while it is revived, then is paused again.
        let mut st = three_tabs();
        st.players[2].status = Status::Playing; // c is the good one
        st.reselect();
        st.players[2].status = Status::Paused;
        st.players[0].status = Status::Playing; // a, the dead tab, flickers on
        st.reselect();
        st.players[0].status = Status::Paused;
        st.reselect();
        // pressing Play on a (selected, dead) starts nothing: it must NOT come back to a, it goes to c
        st.mark_dead("a");
        assert_eq!(st.fallback_target("a").as_deref(), Some("c"));
    }

    #[test]
    fn the_automatic_pick_prefers_what_played_over_the_oldest_tab() {
        let mut st = three_tabs();
        st.players[2].status = Status::Playing;
        st.reselect();
        st.players[2].status = Status::Paused;
        st.reselect();
        assert_eq!(st.selected.as_deref(), Some("c"));
        // the selected entry vanishes for a moment (a tab reloading): the pick must not fall to the oldest tab "a"
        let c = st.players.remove(2);
        st.reselect();
        st.players.push(c);
        st.selected = None;
        st.manual = false;
        st.reselect();
        assert_eq!(st.selected.as_deref(), Some("c"), "c played most recently; a is merely the first by name");
    }

    #[test]
    fn auto_selection_prefers_paused_over_stopped() {
        let mut st = MediaState::default();
        let mut stopped = Player::new("a".into(), ":1.1".into(), "A".into());
        stopped.length_us = 1_000_000; // a stopped player that still has a track is not blank
        let mut paused = Player::new("b".into(), ":1.2".into(), "B".into());
        paused.title = "B".into();
        paused.status = Status::Paused;
        st.players = vec![stopped, paused];
        st.reselect();
        assert_eq!(st.selection(), Some((2, 2)));
    }

    /// A w x h RGB image (3 channels, no row padding) that is black except for the
    /// rectangle `lit` = (x, y, w, h), which is mid-grey.
    fn image(w: usize, h: usize, lit: (usize, usize, usize, usize)) -> Vec<u8> {
        let mut px = vec![0u8; w * h * 3];
        for y in lit.1..lit.1 + lit.3 {
            for x in lit.0..lit.0 + lit.2 {
                let i = (y * w + x) * 3;
                px[i..i + 3].copy_from_slice(&[120, 130, 140]);
            }
        }
        px
    }

    #[test]
    fn crops_bars_top_and_bottom() {
        let px = image(40, 30, (0, 5, 40, 20));
        assert_eq!(content_rect(&px, 40, 30, 120, 3), (0, 5, 40, 20));
    }

    #[test]
    fn crops_bars_left_and_right() {
        let px = image(40, 30, (8, 0, 24, 30));
        assert_eq!(content_rect(&px, 40, 30, 120, 3), (8, 0, 24, 30));
    }

    #[test]
    fn crops_bars_on_all_four_sides() {
        let px = image(40, 30, (6, 4, 28, 22));
        assert_eq!(content_rect(&px, 40, 30, 120, 3), (6, 4, 28, 22));
    }

    #[test]
    fn leaves_images_without_bars_and_all_black_images_alone() {
        let full = image(40, 30, (0, 0, 40, 30));
        assert_eq!(content_rect(&full, 40, 30, 120, 3), (0, 0, 40, 30));
        let black = vec![0u8; 40 * 30 * 3];
        assert_eq!(content_rect(&black, 40, 30, 120, 3), (0, 0, 40, 30));
    }

    #[test]
    fn does_not_crop_when_almost_nothing_would_be_left() {
        // Dark artwork with a small bright spot: cropping to it would keep ~1% of the image.
        let px = image(40, 30, (18, 13, 4, 3));
        assert_eq!(content_rect(&px, 40, 30, 120, 3), (0, 0, 40, 30));
    }

    /// End to end through the real loader: a 480x360 (4:3) file with 45px black bars top and
    /// bottom must come out square, filled edge to edge with the picture (no black left).
    #[test]
    fn load_art_removes_bars_and_returns_a_square() {
        let (w, h, bar) = (480, 360, 45);
        let img = Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, false, 8, w, h).expect("pixbuf");
        img.fill(0x000000ff);
        img.new_subpixbuf(0, bar, w, h - 2 * bar).fill(0x788cb4ff);

        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scratch");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("art-test-bars.png");
        img.savev(&path, "png", &[]).unwrap();

        let art = load_art(&gio::File::for_path(&path).uri()).expect("art loads");
        assert_eq!((art.width(), art.height()), (ART_PX, ART_PX));
        let bytes = art.read_pixel_bytes();
        let (stride, ch) = (art.rowstride() as usize, art.n_channels() as usize);
        for (x, y) in [(0, 0), (ART_PX - 1, 0), (0, ART_PX - 1), (ART_PX - 1, ART_PX - 1)] {
            let i = y as usize * stride + x as usize * ch;
            assert!(bytes[i] > 60, "corner ({x},{y}) is still black: {}", bytes[i]);
        }
    }

    #[test]
    fn respects_row_padding() {
        // rowstride larger than w * channels, as real pixbufs have.
        let (w, h, stride) = (10usize, 8usize, 32usize);
        let mut px = vec![0u8; stride * h];
        for y in 2..6 {
            for x in 0..w {
                let i = y * stride + x * 3;
                px[i..i + 3].copy_from_slice(&[200, 200, 200]);
            }
        }
        assert_eq!(content_rect(&px, w, h, stride, 3), (0, 2, 10, 4));
    }

    #[test]
    fn parses_can_go_next_and_previous() {
        let mut p = player();
        assert!(p.can_next && p.can_previous, "assumed true until the player says otherwise");
        p.apply(&props(vec![
            ("CanGoNext", false.to_variant()),
            ("CanGoPrevious", true.to_variant()),
        ]));
        assert!(!p.can_next && p.can_previous);
    }

    /// Seen live: inside a playlist a browser says true/true while playing and false/false while
    /// paused. The buttons stay lit through the pause, but only once it was seen skipping while
    /// playing (a lone video that never could skip stays dim), and go dim again if it stops
    /// being able to skip while playing.
    #[test]
    fn prev_next_stay_lit_through_a_pause_once_seen_playing() {
        let status = |s: &str| ("PlaybackStatus", s.to_variant());
        let flags = |n: bool, p: bool| [("CanGoNext", n.to_variant()), ("CanGoPrevious", p.to_variant())];

        let mut p = player();
        p.apply(&props(vec![status("Paused"), flags(false, false)[0].clone(), flags(false, false)[1].clone()]));
        assert!(!p.skip_next() && !p.skip_previous(), "paused and never seen skipping: dim");

        p.apply(&props(vec![status("Playing"), flags(true, true)[0].clone(), flags(true, true)[1].clone()]));
        assert!(p.skip_next() && p.skip_previous());

        p.apply(&props(vec![status("Paused"), flags(false, false)[0].clone(), flags(false, false)[1].clone()]));
        assert!(!p.can_next && !p.can_previous, "the raw flags still say what the player said");
        assert!(p.skip_next() && p.skip_previous(), "paused: lit from memory");

        p.apply(&props(vec![status("Stopped")]));
        assert!(!p.skip_next() && !p.skip_previous(), "stopped is not a pause: dim");

        p.apply(&props(vec![status("Playing"), flags(false, true)[0].clone(), flags(false, true)[1].clone()]));
        p.apply(&props(vec![status("Paused"), flags(false, false)[0].clone(), flags(false, false)[1].clone()]));
        assert!(!p.skip_next() && p.skip_previous(), "memory follows the last playing report, per button");
    }

    fn entry(bus: &str, owner: &str, length: i64, status: Status) -> Player {
        let mut p = Player::new(bus.into(), owner.into(), "Brave".into());
        p.length_us = length;
        p.status = status;
        p
    }

    /// The three entries one Brave tab produces, as seen live: native (skips, no art), the
    /// KDE extension (clean text, no skip, points at the browser's PID) and a bridge tab.
    fn brave_tab() -> Vec<Player> {
        let mut native = entry("org.mpris.MediaPlayer2.brave.instance1", ":1.1", 175_000_000, Status::Playing);
        native.conn_pid = Some(100);
        native.title = "Feather - YouTube".into();
        let mut pbi = entry("org.mpris.MediaPlayer2.plasma-browser-integration", ":1.2", 175_000_000, Status::Playing);
        pbi.kde_pid = Some(100);
        pbi.can_next = false;
        pbi.can_previous = false;
        pbi.title = "Feather".into();
        pbi.artist = "Nujabes - Topic".into();
        let mut bridge = entry("org.mpris.MediaPlayer2.mprisence_web.youtube.p1", ":1.3", 175_000_000, Status::Playing);
        bridge.browser_tag = "chromium".into();
        bridge.can_next = false;
        bridge.can_previous = false;
        bridge.title = "Feather (bridge)".into();
        vec![native, pbi, bridge]
    }

    #[test]
    fn entries_of_one_tab_merge_into_one_playback() {
        let mut st = MediaState::default();
        st.players = brave_tab();
        st.reselect();
        assert_eq!(st.groups().len(), 1);
        assert_eq!(st.selection(), Some((1, 1)));
        let v = st.current_view().unwrap();
        assert_eq!(v.title, "Feather", "extension title beats the raw native one");
        assert_eq!(v.artist, "Nujabes - Topic");
        assert!(v.can_next && v.can_previous, "native entry can skip");
    }

    /// Seen live: the extension entry said 116 s for the video Brave and the bridge both gave as
    /// 4524 s, and showed up as a second playback of the same title.
    #[test]
    fn an_extension_entry_with_a_wrong_length_still_joins_its_browsers_playback_if_the_title_agrees() {
        let mut st = MediaState::default();
        st.players = brave_tab();
        for p in st.players.iter_mut() {
            p.length_us = 4_524_477_823;
        }
        st.players[0].title = "Super Eurobeat Mix Vol. 2 (Reupload) - YouTube".into();
        st.players[1].length_us = 116_099_772;
        st.players[1].title = "SUPER EUROBEAT MIX Vol. 2 (Reupload)".into();
        st.players[2].title = "Super Eurobeat Mix Vol. 2 (Reupload)".into();
        st.reselect();
        assert_eq!(st.groups().len(), 1, "one video, not two playbacks");

        // ...but a different title with a different length is still another playback
        st.players[1].title = "Nujabes - Voice of Autumn".into();
        assert_eq!(st.groups().len(), 2);
    }

    /// The length follows the same majority rule as the text: the odd one out is not used for
    /// the bar even when it is the preferred (native) entry; with no majority the order stands.
    #[test]
    fn the_length_is_taken_from_the_majority_not_just_the_preferred_entry() {
        let mut st = MediaState::default();
        st.players = brave_tab();
        for p in st.players.iter_mut() {
            p.can_seek = true;
            p.length_us = 4_524_477_823;
        }
        st.players[0].length_us = 116_099_772; // native, normally preferred, is the odd one out
        st.reselect();
        assert_eq!(st.groups().len(), 1);
        let v = st.current_view().unwrap();
        assert_eq!(v.length_us, 4_524_477_823);
        assert_eq!(st.target_for("Seek").as_deref(), Some("org.mpris.MediaPlayer2.plasma-browser-integration"));

        // only two lengths vote: no majority, so the preference order (native first) stands
        st.players[2].length_us = 0;
        let v = st.current_view().unwrap();
        assert_eq!(v.length_us, 116_099_772);
    }

    /// Seen live: the extension entry had the new title but still the old cover, and came first
    /// in the order, so the cover belonged to the previous track.
    #[test]
    fn the_cover_comes_from_the_entry_whose_art_changed_most_recently() {
        let cover = |side: i32| Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, false, 8, side, side).expect("pixbuf");
        let width = |art: Option<Pixbuf>| art.map(|a| a.width());
        let t0 = Instant::now();
        let mut pbi = entry("org.mpris.MediaPlayer2.plasma-browser-integration", ":1.2", 100, Status::Playing);
        pbi.kde_pid = Some(1);
        pbi.art_url = "file:///old.jpg".into();
        pbi.art = Some(cover(10));
        pbi.art_changed = t0; // the previous track's cover
        let mut bridge = entry("org.mpris.MediaPlayer2.mprisence_web.youtube.p1", ":1.3", 100, Status::Playing);
        bridge.art_url = "https://i.ytimg.com/new.jpg".into();
        bridge.art_changed = t0 + Duration::from_secs(30); // the new one, still downloading

        assert_eq!(width(pick_art(&[&pbi, &bridge])), None, "no cover yet beats the old track's cover");

        bridge.art = Some(cover(20));
        assert_eq!(width(pick_art(&[&pbi, &bridge])), Some(20));

        // both changed together: the order of the list decides, as before
        pbi.art_changed = t0 + Duration::from_secs(30);
        assert_eq!(width(pick_art(&[&pbi, &bridge])), Some(10));
        assert_eq!(width(pick_art(&[&bridge, &pbi])), Some(20));

        // the freshest entry's download failed: the next freshest cover is used
        pbi.art_changed = t0;
        bridge.art = None;
        bridge.art_failed = true;
        assert_eq!(width(pick_art(&[&pbi, &bridge])), Some(10));
    }

    #[test]
    fn titles_agree_across_the_usual_differences() {
        assert!(titles_agree("Feather", "Feather - YouTube"));
        assert!(titles_agree("Feather", "Nujabes - Feather"), "one contained in the other");
        assert!(titles_agree("SUPER EUROBEAT MIX", "Super Eurobeat Mix - YouTube"));
        assert!(!titles_agree("Nujabes - Voice of Autumn [Official Audio]", "Super Eurobeat Mix"));
        assert!(!titles_agree("", "Super Eurobeat Mix"), "an empty title agrees with nothing");
        assert!(!titles_agree("ab", "ab"), "too short to count");
    }

    /// Seen live: plasma-browser-integration kept describing an earlier track (Nujabes) while Brave's
    /// own entry and the bridge both said "Super Eurobeat Mix"; only the seek bar was right.
    #[test]
    fn an_extension_entry_that_contradicts_the_other_two_is_ignored_for_text_and_cover() {
        let mut st = MediaState::default();
        let mut native = entry("org.mpris.MediaPlayer2.brave.instance1", ":1.1", 3_995_620_136, Status::Playing);
        native.conn_pid = Some(100);
        native.title = "Super Eurobeat Mix - YouTube".into();
        let mut pbi = entry("org.mpris.MediaPlayer2.plasma-browser-integration", ":1.2", 3_995_620_136, Status::Playing);
        pbi.kde_pid = Some(100);
        pbi.title = "Nujabes - Voice of Autumn [Official Audio]".into();
        pbi.artist = "Nujabes".into();
        let mut bridge = entry("org.mpris.MediaPlayer2.mprisence_web.youtube.p1", ":1.3", 3_995_620_000, Status::Playing);
        bridge.browser_tag = "chromium".into();
        bridge.title = "Super Eurobeat Mix".into();
        bridge.artist = "KingMNE94".into();
        st.players = vec![native, pbi, bridge];
        st.reselect();
        assert_eq!(st.groups().len(), 1, "same length: one playback");
        let v = st.current_view().unwrap();
        assert_eq!(v.title, "Super Eurobeat Mix", "not the stale extension title");
        assert_eq!(v.artist, "KingMNE94", "and not its artist either");
        assert_eq!(st.raise_plan().unwrap().window.title, "Super Eurobeat Mix");
    }

    #[test]
    fn the_extension_text_stays_when_it_agrees_or_there_is_no_majority_against_it() {
        // all three agree (the normal case): the extension's clean title still wins
        let mut st = MediaState::default();
        st.players = brave_tab();
        st.reselect();
        assert_eq!(st.current_view().unwrap().title, "Feather");
        // only two entries and they disagree: nobody can be outvoted, the preference order stands
        let mut native = entry("org.mpris.MediaPlayer2.brave.instance1", ":1.1", 175_000_000, Status::Playing);
        native.conn_pid = Some(100);
        native.title = "Something Else - YouTube".into();
        let mut pbi = entry("org.mpris.MediaPlayer2.plasma-browser-integration", ":1.2", 175_000_000, Status::Playing);
        pbi.kde_pid = Some(100);
        pbi.title = "Feather".into();
        let mut st = MediaState::default();
        st.players = vec![native, pbi];
        st.reselect();
        assert_eq!(st.current_view().unwrap().title, "Feather");
    }

    #[test]
    fn raising_a_browser_tab_asks_the_tab_entries_first_and_finds_the_window_by_the_browser() {
        let mut st = MediaState::default();
        let mut tab = brave_tab();
        tab[0].desktop_entry = "brave-browser".into();
        st.players = tab;
        st.reselect();
        let plan = st.raise_plan().unwrap();
        assert_eq!(
            plan.mpris_targets,
            [
                "org.mpris.MediaPlayer2.mprisence_web.youtube.p1",
                "org.mpris.MediaPlayer2.plasma-browser-integration",
                "org.mpris.MediaPlayer2.brave.instance1",
            ],
            "bridge (addresses the tab), then the extension, then the browser itself"
        );
        assert_eq!(plan.window.pid, Some(100), "the browser's own connection, not a helper's");
        assert_eq!(plan.window.app_id, "brave-browser");
        assert_eq!(plan.window.identity, "Brave");
        assert_eq!(plan.window.title, "Feather", "the clean extension title, not the raw page title");
    }

    #[test]
    fn a_second_tab_alone_borrows_the_window_details_of_the_browsers_own_entry() {
        let mut st = MediaState::default();
        let mut native = entry("org.mpris.MediaPlayer2.brave.instance1", ":1.1", 0, Status::Stopped);
        native.conn_pid = Some(100);
        native.desktop_entry = "brave-browser".into();
        let mut tab = entry("org.mpris.MediaPlayer2.mprisence_web.youtube.pb", ":1.5", 240_000_000, Status::Playing);
        tab.browser_tag = "chromium".into();
        tab.conn_pid = Some(555); // the bridge's helper process: must not be used for the window
        tab.title = "Other Song".into();
        st.players = vec![native, tab];
        st.reselect();
        let plan = st.raise_plan().unwrap();
        assert_eq!(plan.mpris_targets, ["org.mpris.MediaPlayer2.mprisence_web.youtube.pb"]);
        assert_eq!(plan.window.pid, Some(100));
        assert_eq!(plan.window.app_id, "brave-browser");
        assert_eq!(plan.window.title, "Other Song");
    }

    #[test]
    fn nothing_is_raised_without_a_selected_playback() {
        assert!(MediaState::default().raise_plan().is_none());
    }

    #[test]
    fn relative_seeks_stay_inside_the_track() {
        assert_eq!(relative_seek_target(60_000_000, 10_000_000, 200_000_000), 70_000_000);
        assert_eq!(relative_seek_target(60_000_000, -10_000_000, 200_000_000), 50_000_000);
        assert_eq!(relative_seek_target(4_000_000, -10_000_000, 200_000_000), 0, "not before the start");
        assert_eq!(relative_seek_target(195_000_000, 10_000_000, 200_000_000), 199_500_000, "not past the end");
    }

    #[test]
    fn formats_clock_times() {
        assert_eq!(format_clock(0), "0:00");
        assert_eq!(format_clock(83_400_000), "1:23");
        assert_eq!(format_clock(600_000_000), "10:00");
        assert_eq!(format_clock(3_725_000_000), "1:02:05");
        assert_eq!(format_clock(-5), "0:00");
    }

    #[test]
    fn loop_modes_cycle_playlist_then_video_then_off() {
        assert_eq!(Loop::None.next(), Loop::Playlist);
        assert_eq!(Loop::Playlist.next(), Loop::Track);
        assert_eq!(Loop::Track.next(), Loop::None);
        assert_eq!(Loop::parse("Playlist"), Some(Loop::Playlist));
        assert_eq!(Loop::parse("bogus"), None);
    }

    #[test]
    fn without_a_playlist_the_loop_goes_straight_to_the_video() {
        assert_eq!(Loop::None.next_in(false), Loop::Track);
        assert_eq!(Loop::Track.next_in(false), Loop::None);
        assert_eq!(Loop::Playlist.next_in(false), Loop::None, "a leftover playlist state is switched off");
        assert_eq!(Loop::None.next_in(true), Loop::Playlist, "with a playlist the whole cycle stays");
        assert_eq!(Loop::Playlist.next_in(true), Loop::Track);
    }

    #[test]
    fn a_browser_playback_has_a_playlist_only_with_list_in_its_url_or_a_skip_button() {
        let mut st = MediaState::default();
        st.players = brave_tab();
        st.players[0].can_next = false; // brave_tab's native entry assumes it can skip until told otherwise
        st.players[0].can_previous = false;
        st.reselect();
        assert!(!st.loop_playlist_available(), "a lone video");

        st.players[1].url = "https://www.youtube.com/watch?v=abc&list=PLxyz&index=2".into();
        assert!(st.loop_playlist_available(), "`list=` in the page url");

        st.players[1].url.clear();
        st.players[0].can_next = true;
        assert!(st.loop_playlist_available(), "or an entry that can skip");

        let mut other = MediaState::default();
        other.players = vec![entry("org.mpris.MediaPlayer2.spotify", ":1.9", 200_000_000, Status::Playing)];
        other.reselect();
        assert!(other.loop_playlist_available(), "players that are not browsers keep the full cycle");
    }

    /// Seen live: a second YouTube tab that only the mprisence bridge sees. The bridge reports
    /// LoopStatus but ignores writes, Brave's own entry and the extension describe the other tab,
    /// so nothing could loop it and the button was dimmed.
    #[test]
    fn a_tab_only_the_bridge_sees_gets_a_loop_the_hud_runs_itself() {
        let bus = "org.mpris.MediaPlayer2.mprisence_web.youtube.p1";
        let length = 3_615_068_000;
        let mut bridge = entry(bus, ":1.3", length, Status::Playing);
        bridge.browser_tag = "chromium".into();
        bridge.can_seek = true;
        bridge.can_next = false;
        bridge.can_previous = false;
        bridge.loop_status = Some(Loop::None);
        bridge.trackid = "/mprisence/track/yt_x".into();
        bridge.title = "A video".into();
        let mut st = MediaState::default();
        st.players = vec![bridge];
        st.reselect();

        let v = st.current_view().unwrap();
        assert_eq!(v.loop_mode, Some(Loop::None), "lit (off), not dimmed");
        assert_eq!(st.target_for("Loop"), None, "no entry can really loop it");
        assert!(!st.loop_playlist_available());
        assert!(st.soft_loop_due().is_empty());

        assert!(!st.soft_loop_on(), "no HUD-run loop: the soft-loop clock does not run");
        st.players[0].soft_loop = true;
        assert!(st.soft_loop_on(), "one switched on: the clock runs");
        assert_eq!(st.current_view().unwrap().loop_mode, Some(Loop::Track), "on");
        assert!(st.soft_loop_due().is_empty(), "far from the end");

        st.players[0].set_position(length - 500_000);
        let due = st.soft_loop_due();
        assert_eq!(due.len(), 1);
        assert_eq!((due[0].0.as_str(), due[0].1.as_str()), (bus, "/mprisence/track/yt_x"));

        st.players[0].soft_jump = Some(Instant::now());
        assert!(st.soft_loop_due().is_empty(), "one jump per end of the video");
        st.players[0].soft_jump = None;
        st.players[0].status = Status::Paused;
        assert!(st.soft_loop_due().is_empty(), "a paused video is left alone");
    }

    #[test]
    fn a_different_video_ends_the_huds_loop() {
        let mut p = Player::new("org.mpris.MediaPlayer2.mprisence_web.youtube.p1".into(), ":1.3".into(), "Youtube".into());
        let md = |id: &str| {
            let track = format!("/mprisence/track/yt_{id}");
            props(vec![
                ("xesam:url", format!("https://www.youtube.com/watch?v={id}").to_variant()),
                ("mpris:trackid", glib::variant::ObjectPath::try_from(track.as_str()).unwrap().to_variant()),
                ("mpris:length", 100_000_000i64.to_variant()),
                ("xesam:title", "T".to_variant()),
            ])
            .to_variant()
        };
        p.apply(&props(vec![("Metadata", md("a"))]));
        p.soft_loop = true;
        p.apply(&props(vec![("Metadata", md("a"))]));
        assert!(p.soft_loop, "the same video again keeps it");
        p.apply(&props(vec![("Metadata", md("b"))]));
        assert!(!p.soft_loop, "another video (YouTube autoplay) ends it");
    }

    #[test]
    fn loop_and_shuffle_come_from_entries_that_act_on_them_not_the_bridge() {
        let mut st = MediaState::default();
        let mut tab = brave_tab();
        // As seen live: the bridge reports both but ignores writes, the extension has loop only,
        // the native entry has neither.
        tab[2].loop_status = Some(Loop::None);
        tab[2].shuffle = Some(false);
        tab[1].loop_status = Some(Loop::Playlist);
        st.players = tab;
        st.reselect();
        let v = st.current_view().unwrap();
        assert_eq!(v.loop_mode, Some(Loop::Playlist));
        assert_eq!(v.shuffle, None, "only the bridge has shuffle, and it doesn't count");
        assert_eq!(st.target_for("Loop").as_deref(), Some("org.mpris.MediaPlayer2.plasma-browser-integration"));
        assert_eq!(st.target_for("Shuffle"), None);
    }

    #[test]
    fn volume_is_read_from_the_properties() {
        let mut p = Player::new("org.mpris.MediaPlayer2.ytm_rs".into(), ":1.9".into(), "ytm".into());
        assert_eq!(p.volume, None, "unknown until reported");
        p.apply(&props(vec![("Volume", 0.35f64.to_variant())]));
        assert_eq!(p.volume, Some(0.35));
        p.apply(&props(vec![("Volume", f64::NAN.to_variant())]));
        assert_eq!(p.volume, None, "a number that is not one is no volume");
        p.apply(&props(vec![("Volume", 0.5f64.to_variant())]));
        p.apply(&props(vec![("Volume", "loud".to_variant())]));
        assert_eq!(p.volume, None, "a value of the wrong type is no volume");
    }

    #[test]
    fn no_volume_property_means_no_slider() {
        let mut st = MediaState::default();
        let mut tab = brave_tab();
        // the bridge reports a Volume, but it is not the player's own and does not count
        tab[2].volume = Some(1.0);
        st.players = tab;
        st.reselect();
        assert_eq!(st.current_view().unwrap().volume, None);
        assert_eq!(st.target_for("Volume"), None);
        assert_eq!(st.plan_volume(0.5), None, "nothing to write to");

        st.players[0].volume = Some(0.4); // the native entry exposes it
        assert_eq!(st.current_view().unwrap().volume, Some(0.4));
        assert_eq!(st.target_for("Volume").as_deref(), Some("org.mpris.MediaPlayer2.brave.instance1"));
    }

    #[test]
    fn set_volume_is_clamped_and_skips_a_no_change() {
        let mut st = MediaState::default();
        let mut tab = brave_tab();
        tab[0].volume = Some(0.4);
        st.players = tab;
        st.reselect();
        let bus = "org.mpris.MediaPlayer2.brave.instance1".to_string();
        assert_eq!(st.plan_volume(0.7), Some((bus.clone(), 0.7)));
        assert_eq!(st.plan_volume(1.8), Some((bus.clone(), 1.0)), "above full is full");
        assert_eq!(st.plan_volume(-0.3), Some((bus.clone(), 0.0)), "below silent is silent");
        assert_eq!(st.plan_volume(f64::NAN), None);
        assert_eq!(st.plan_volume(0.402), None, "within half a percent of what it already is");
        // an over-range value reported by a player is shown clamped
        st.players[0].volume = Some(1.7);
        assert_eq!(st.current_view().unwrap().volume, Some(1.0));
    }

    #[test]
    fn volume_at_maps_x_onto_the_slider() {
        assert_eq!(volume_at(12.0, 12.0, 276.0), 0.0);
        assert_eq!(volume_at(150.0, 12.0, 276.0), 0.5);
        assert_eq!(volume_at(288.0, 12.0, 276.0), 1.0);
        assert_eq!(volume_at(-40.0, 12.0, 276.0), 0.0, "left of the slider is silent");
        assert_eq!(volume_at(500.0, 12.0, 276.0), 1.0, "right of it is full");
        assert_eq!(volume_at(100.0, 12.0, 0.0), 0.0, "no width, no panic");
        assert_eq!(volume_at(f64::NAN, 12.0, 276.0), 0.0);
    }

    #[test]
    fn seeking_targets_an_entry_that_can_seek_and_has_a_length() {
        let mut st = MediaState::default();
        let mut tab = brave_tab();
        tab[0].can_seek = true; // native
        st.players = tab;
        st.reselect();
        assert_eq!(st.target_for("Seek").as_deref(), Some("org.mpris.MediaPlayer2.brave.instance1"));
        st.players[0].can_seek = false;
        assert_eq!(st.target_for("Seek"), None);
    }

    #[test]
    fn view_carries_position_and_length_of_the_clock_entry() {
        let mut st = MediaState::default();
        let mut tab = brave_tab();
        tab[0].set_position(60_000_000);
        tab[0].status = Status::Paused; // frozen, so the number is exact
        tab[1].status = Status::Paused;
        tab[2].status = Status::Paused;
        st.players = tab;
        st.reselect();
        let v = st.current_view().unwrap();
        assert_eq!((v.position_us, v.length_us), (60_000_000, 175_000_000));
    }

    #[test]
    fn blank_stopped_entries_are_not_playbacks() {
        // Brave keeps its own entry on the bus after the last media tab closes: stopped, empty.
        let mut st = MediaState::default();
        st.players = vec![entry("org.mpris.MediaPlayer2.brave.instance1", ":1.1", 0, Status::Stopped)];
        st.reselect();
        assert!(st.groups().is_empty());
        assert!(st.current_view().is_none());
        assert_eq!(st.selection(), None);

        // The same entry once it has a title shows up, and goes away again when it blanks.
        st.players[0].title = "Song".into();
        st.players[0].status = Status::Playing;
        st.reselect();
        assert_eq!(st.selection(), Some((1, 1)));
        st.players[0].title.clear();
        st.players[0].status = Status::Stopped;
        st.reselect();
        assert_eq!(st.selection(), None, "selection must drop once its playback is blank");
    }

    #[test]
    fn commands_are_routed_to_the_entry_that_can_do_them() {
        let mut st = MediaState::default();
        st.players = brave_tab();
        st.reselect();
        assert_eq!(st.target_for("Next").as_deref(), Some("org.mpris.MediaPlayer2.brave.instance1"));
        assert_eq!(st.target_for("Previous").as_deref(), Some("org.mpris.MediaPlayer2.brave.instance1"));
        assert_eq!(
            st.target_for("PlayPause").as_deref(),
            Some("org.mpris.MediaPlayer2.mprisence_web.youtube.p1"),
            "play/pause goes to the bridge entry, which addresses that exact tab"
        );
    }

    #[test]
    fn bridge_length_rounded_to_milliseconds_still_merges() {
        let mut st = MediaState::default();
        let mut tab = brave_tab();
        tab[0].length_us = 308_105_578; // native, exact
        tab[1].length_us = 308_105_578; // extension, exact
        tab[2].length_us = 308_105_000; // bridge, truncated
        st.players = tab;
        st.reselect();
        assert_eq!(st.groups().len(), 1);
        st.players[2].length_us = 308_110_000; // 5 ms off, as the generic bridge was seen
        assert_eq!(st.groups().len(), 1);
        // plasma-browser-integration right after a track change: rounded to whole seconds
        st.players[1].length_us = 308_000_000;
        assert_eq!(st.groups().len(), 1, "extension length rounded to seconds must still merge");
    }

    #[test]
    fn bridge_pages_without_a_length_are_not_playbacks() {
        // Seen live: a Floorp tab the bridge calls "Playing" with no length, no artist and the
        // page title. It must not appear, and must not drag the selection onto itself.
        let mut st = MediaState::default();
        let mut page = entry("org.mpris.MediaPlayer2.mprisence_web.generic.p9", ":1.9", 0, Status::Playing);
        page.browser_tag = "firefox".into();
        page.title = "Some page - ASMR Online".into();
        st.players = vec![page];
        st.reselect();
        assert!(st.groups().is_empty());
        assert_eq!(st.selection(), None);
        assert!(st.current_view().is_none());
    }

    #[test]
    fn bridge_only_playback_is_labelled_with_the_real_browsers_name() {
        let mut st = MediaState::default();
        let mut native = entry("org.mpris.MediaPlayer2.brave.instance1", ":1.1", 100_000_000, Status::Paused);
        native.identity = "Brave".into();
        native.title = "tab A".into();
        // A second tab only the bridge knows about, with a different length.
        let mut tab_b = entry("org.mpris.MediaPlayer2.mprisence_web.youtube.pb", ":1.5", 240_000_000, Status::Playing);
        tab_b.identity = "Youtube".into();
        tab_b.browser_tag = "chromium".into();
        tab_b.title = "tab B".into();
        st.players = vec![native, tab_b];
        st.reselect();
        assert_eq!(st.groups().len(), 2);
        assert_eq!(st.current_view().unwrap().identity, "Brave", "not the bridge's generic \"Youtube\"");
    }

    #[test]
    fn lengths_two_seconds_apart_are_different_playbacks() {
        let mut st = MediaState::default();
        let mut tab = brave_tab();
        tab[0].length_us = 175_000_000;
        tab[1].length_us = 175_000_000;
        tab[2].length_us = 177_500_000; // a different video in another tab
        st.players = tab;
        st.reselect();
        assert_eq!(st.groups().len(), 2);
    }

    #[test]
    fn different_lengths_or_browsers_do_not_merge() {
        let mut st = MediaState::default();
        let mut tab = brave_tab();
        // A second bridge tab with a different video, and an unrelated Floorp entry that
        // shares no PID link and no bridge.
        tab.push(entry("org.mpris.MediaPlayer2.mprisence_web.youtube.p2", ":1.4", 308_000_000, Status::Playing));
        tab.push(entry("org.mpris.MediaPlayer2.firefox.instance_1_9", ":1.9", 175_000_000, Status::Paused));
        st.players = tab;
        st.reselect();
        assert_eq!(st.groups().len(), 3, "brave tab, second tab, floorp");
    }

    #[test]
    fn selection_survives_losing_the_selected_entry_when_peers_remain() {
        let mut st = MediaState::default();
        st.players = brave_tab();
        st.reselect();
        let selected = st.selected.clone().unwrap();
        // Same bookkeeping Media::remove_player does.
        let peer = st
            .current_group()
            .and_then(|g| g.into_iter().find(|&i| st.players[i].bus_name != selected))
            .map(|i| st.players[i].bus_name.clone());
        st.selected = peer;
        st.players.retain(|p| p.bus_name != selected);
        st.reselect();
        assert_eq!(st.selection(), Some((1, 1)));
        assert!(st.current_view().is_some());
    }

    #[test]
    fn undoubles_titles_the_bridge_sends_twice() {
        assert_eq!(
            undouble_title("Feather (feat. Cise Starr & Akin from Cyne)Feather (feat. Cise Starr & Akin from CYNE)"),
            "Feather (feat. Cise Starr & Akin from Cyne)"
        );
        assert_eq!(undouble_title("Normal Title"), "Normal Title");
        assert_eq!(undouble_title("abab"), "abab", "halves of 2 characters are too short to count as a doubling");
    }

    /// Seen live on a second YouTube tab: the bridge sent the title twice, the second copy in lower
    /// case, with CJK brackets in it. The tab was displaying this one correctly (title and cover), so
    /// the first copy stays; this pins it against being "improved" again.
    #[test]
    fn undoubles_the_live_title_with_cjk_brackets() {
        let doubled = "You're Alive. That's Why It Hurts. 【 No AI Piano 】you're alive. that's why it hurts. 【 no AI piano 】";
        assert_eq!(undouble_title(doubled), "You're Alive. That's Why It Hurts. 【 No AI Piano 】");
    }

    /// Seen live: a tab that moved to the next playlist item had the bridge send the previous item's
    /// title glued in front of the new one, and the widget (which cuts long titles) showed the old one.
    #[test]
    fn a_previous_title_glued_in_front_by_the_bridge_is_cut_off() {
        let mut p = Player::new("org.mpris.MediaPlayer2.mprisence_web.youtube.p1".into(), ":1.3".into(), "Youtube".into());
        let send = |p: &mut Player, title: &str| {
            let md = props(vec![("xesam:title", title.to_variant()), ("mpris:length", 100_000_000i64.to_variant())]);
            p.apply(&props(vec![("Metadata", md.to_variant())]));
        };
        let old = "Violet Evergarden Ost - Never Coming Back (1 Hour Extended)";
        let new = "[東方] Touhou Alternative Hiphop Chillout Mix";
        send(&mut p, old);
        assert_eq!(p.title, old);
        let glued = format!("{old}{new}");
        send(&mut p, &glued);
        assert_eq!(p.title, new);
        send(&mut p, &glued);
        assert_eq!(p.title, new, "the same glued text sent again keeps the cleaned title");

        // real titles that merely start like the previous one are kept whole
        send(&mut p, "Song");
        send(&mut p, "Song (Remix)");
        assert_eq!(p.title, "Song (Remix)", "a space at the join: a new title, not a glue");
        send(&mut p, "Song (Remix)2");
        assert_eq!(p.title, "Song (Remix)2", "a rest of 1 character is not a title");
    }

    #[test]
    fn a_bridge_only_tab_shows_the_title_the_hud_knew_for_that_video() {
        let id = "WusQvDr8UQQ";
        let new = "[東方] Touhou Alternative Hiphop Chillout Mix";
        let mut st = MediaState::default();
        // the extension entry once described this video: clean title, the video id in its url ...
        let mut pbi = entry("org.mpris.MediaPlayer2.plasma-browser-integration", ":1.2", 1_839_925_986, Status::Playing);
        pbi.kde_pid = Some(100);
        pbi.url = format!("https://www.youtube.com/watch?v={id}&list=PLx&index=3");
        pbi.title = new.into();
        st.players = vec![pbi];
        st.reselect();
        // ... later only the bridge sees the tab, with a stale title glued in front of the real one
        let mut bridge = entry("org.mpris.MediaPlayer2.mprisence_web.youtube.p1", ":1.3", 1_839_925_000, Status::Paused);
        bridge.browser_tag = "chromium".into();
        bridge.url = format!("https://www.youtube.com/watch?v={id}");
        bridge.title = format!("Violet Evergarden Ost - Never Coming Back (1 Hour Extended){new}");
        st.players = vec![bridge];
        st.reselect();
        assert_eq!(st.current_view().unwrap().title, new);
    }

    #[test]
    fn finds_the_video_id_of_a_youtube_url() {
        assert_eq!(youtube_id("https://www.youtube.com/watch?v=WusQvDr8UQQ&list=PL1&index=3").as_deref(), Some("WusQvDr8UQQ"));
        assert_eq!(youtube_id("https://youtu.be/abcdef12345?t=5").as_deref(), Some("abcdef12345"));
        assert_eq!(youtube_id("https://example.com/video"), None);
        assert_eq!(youtube_id(""), None);
    }

    #[test]
    fn cycle_wraps_in_both_directions() {
        let mut st = MediaState::default();
        let named = |bus: &str, owner: &str| {
            let mut p = Player::new(bus.into(), owner.into(), bus.to_uppercase());
            p.title = bus.into();
            p
        };
        st.players = vec![named("a", ":1.1"), named("b", ":1.2"), named("c", ":1.3")];
        st.reselect();
        assert_eq!(st.selection(), Some((1, 3)));
        st.cycle(-1);
        assert_eq!(st.selection(), Some((3, 3)));
        st.cycle(1);
        assert_eq!(st.selection(), Some((1, 3)));
    }

    /// Regression test for "the widget never updates": starts the real `Media`, makes the
    /// Floorp/Firefox-family native entry skip to the next track over D-Bus, and checks that the
    /// state follows from the PropertiesChanged signal ALONE (nothing re-reads it), then skips
    /// back. Changes your real playback and needs such a player with a playlist:
    /// `cargo test live_signals -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_signals() {
        let ctx = glib::MainContext::default();
        let _owner = ctx.acquire().expect("main context");
        let changes = Rc::new(std::cell::Cell::new(0u32));
        let counter = Rc::clone(&changes);
        let media = Media::start(move || counter.set(counter.get() + 1)).expect("session bus");
        let pump = |ms: u64| {
            let end = Instant::now() + std::time::Duration::from_millis(ms);
            while Instant::now() < end {
                ctx.iteration(false);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        pump(1500);
        let title_of = |media: &Media, needle: &str| {
            media.state().players.iter().find(|p| p.bus_name.contains(needle)).map(|p| p.title.clone())
        };
        let Some(before) = title_of(&media, "firefox") else {
            panic!("no firefox-family MPRIS entry on the bus");
        };
        let target = media.state().players.iter().find(|p| p.bus_name.contains("firefox")).map(|p| p.bus_name.clone()).unwrap();
        let call = |method: &'static str| {
            let (conn, name) = (media.connection.clone(), target.clone());
            glib::spawn_future_local(async move {
                let _ = conn
                    .call_future(Some(&name), MPRIS_PATH, PLAYER_IFACE, method, None, None, gio::DBusCallFlags::NONE, CALL_TIMEOUT_MS)
                    .await;
            });
        };
        let seen_before = changes.get();
        call("Next");
        pump(3000);
        let after = title_of(&media, "firefox").unwrap();
        println!("title before: {before:?}\ntitle after Next: {after:?}\non_change calls: {}", changes.get() - seen_before);
        call("Previous");
        pump(3000);
        let restored = title_of(&media, "firefox").unwrap();
        println!("title after Previous: {restored:?}");
        assert_ne!(before, after, "state did not follow the PropertiesChanged signal");
        assert_eq!(before, restored, "Previous should restore the track");
    }

    /// Drives the real seek and loop commands against the playback the widget would show, reads
    /// the player's OWN value back over D-Bus to prove it took effect, then restores everything.
    /// Moves real playback briefly: `cargo test live_controls -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_controls() {
        let ctx = glib::MainContext::default();
        let _owner = ctx.acquire().expect("main context");
        let media = Media::start(|| {}).expect("session bus");
        let pump = |ms: u64| {
            let end = Instant::now() + std::time::Duration::from_millis(ms);
            while Instant::now() < end {
                ctx.iteration(false);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        pump(2000);
        let view = media.state().current_view().expect("a playback is selected");
        println!("playback: {:?} len={} pos={}", view.title, view.length_us, view.position_us);

        // --- seek
        let seek_target = media.state().target_for("Seek");
        if let Some(target) = seek_target {
            let original = view.position_us as f64 / view.length_us as f64;
            let raw = |ctx: &glib::MainContext, media: &Media, target: &str| {
                ctx.block_on(get_prop(&media.connection, target, PLAYER_IFACE, "Position")).and_then(|v| v.get::<i64>())
            };
            media.seek_fraction(0.5);
            pump(1500);
            let got = raw(&ctx, &media, &target).expect("Position");
            println!("seek 0.5 -> player reports {} of {}", got, view.length_us);
            // relative: -10 s then +10 s from the 50% mark
            media.seek_by(-10_000_000);
            pump(1200);
            let back = raw(&ctx, &media, &target).expect("Position");
            media.seek_by(10_000_000);
            pump(1200);
            let fwd = raw(&ctx, &media, &target).expect("Position");
            println!("seek_by -10s -> {back}, then +10s -> {fwd} (from about {got})");
            assert!((got - back - 10_000_000).abs() < 3_000_000, "-10 s did not move back by about 10 s");
            assert!((fwd - back - 10_000_000).abs() < 3_000_000, "+10 s did not move forward by about 10 s");
            media.seek_fraction(original);
            pump(1000);
            let ok = (got as f64 - 0.5 * view.length_us as f64).abs() < 3_000_000.0;
            println!("seek target {target}: {}", if ok { "OK" } else { "DID NOT MOVE" });
            assert!(ok, "the player did not seek to 50%");
        } else {
            println!("seek: no entry can seek");
        }

        // --- loop: cycle through the whole circle and back to where it started
        let loop_target = media.state().target_for("Loop");
        if let Some(target) = loop_target {
            let raw_loop = |ctx: &glib::MainContext, media: &Media, target: &str| {
                ctx.block_on(get_prop(&media.connection, target, PLAYER_IFACE, "LoopStatus")).and_then(|v| v.get::<String>())
            };
            let start = raw_loop(&ctx, &media, &target).expect("LoopStatus");
            let mut seen = vec![start.clone()];
            for _ in 0..3 {
                media.cycle_loop();
                pump(800);
                seen.push(raw_loop(&ctx, &media, &target).expect("LoopStatus"));
            }
            println!("loop target {target}: {seen:?}");
            assert_eq!(seen.last(), seen.first(), "three presses must return to the start");
            assert!(seen[1] != seen[0] && seen[2] != seen[1], "each press must change the mode");
        } else {
            println!("loop: no entry supports it");
        }
    }

    /// Prints how the widget groups the entries on the real bus into playbacks, with the
    /// facts the merge rule looks at: `cargo test live_groups -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_groups() {
        let ctx = glib::MainContext::default();
        let _owner = ctx.acquire().expect("main context");
        let media = Media::start(|| {}).expect("session bus");
        let end = Instant::now() + std::time::Duration::from_millis(2500);
        while Instant::now() < end {
            ctx.iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let st = media.state();
        for (i, p) in st.players.iter().enumerate() {
            println!(
                "[{i}] {} kind={:?} len={} conn_pid={:?} kde_pid={:?} browser_tag={:?} status={:?} blank={}",
                p.bus_name, p.kind(), p.length_us, p.conn_pid, p.kde_pid, p.browser_tag, p.status, p.is_blank()
            );
        }
        for (g, members) in st.groups().iter().enumerate() {
            println!("playback {g}: entries {members:?}");
        }
    }

    /// Skips a track on Brave's own entry and logs the grouping whenever it changes, to see
    /// whether the entries of one track ever show up as separate playbacks while they update at
    /// different moments. Moves real playback (and skips back at the end):
    /// `cargo test live_transition -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_transition() {
        let ctx = glib::MainContext::default();
        let _owner = ctx.acquire().expect("main context");
        let media = Media::start(|| {}).expect("session bus");
        let pump = |ms: u64| {
            let end = Instant::now() + std::time::Duration::from_millis(ms);
            while Instant::now() < end {
                ctx.iteration(false);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        pump(2000);
        let describe = |media: &Media| {
            let st = media.state();
            st.groups()
                .iter()
                .map(|g| {
                    let names: Vec<String> = g
                        .iter()
                        .map(|&i| {
                            let p = &st.players[i];
                            format!("{:?}:{}ms", p.kind(), p.length_us / 1000)
                        })
                        .collect();
                    format!("[{}]", names.join(" "))
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        let native = media.state().players.iter().find(|p| p.bus_name.contains("brave")).map(|p| p.bus_name.clone()).expect("brave entry");
        let call = |method: &'static str| {
            let (conn, name) = (media.connection.clone(), native.clone());
            glib::spawn_future_local(async move {
                let _ = conn.call_future(Some(&name), MPRIS_PATH, PLAYER_IFACE, method, None, None, gio::DBusCallFlags::NONE, CALL_TIMEOUT_MS).await;
            });
        };
        let mut last = describe(&media);
        println!("t=0.00s  {last}");
        for method in ["Next", "Previous"] {
            call(method);
            let t0 = Instant::now();
            while t0.elapsed() < std::time::Duration::from_secs(8) {
                pump(100);
                let now = describe(&media);
                if now != last {
                    println!("t={:.2}s  after {method}: {now}", t0.elapsed().as_secs_f64());
                    last = now;
                }
            }
        }
    }

    /// Talks to the REAL session bus: prints every MPRIS player found and what it parsed to.
    /// Needs a desktop session with at least one player, so it is skipped by default:
    /// `cargo test live_players -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_players() {
        let ctx = glib::MainContext::default();
        ctx.block_on(async {
            let conn = gio::bus_get_future(gio::BusType::Session).await.expect("session bus");
            let reply = conn
                .call_future(
                    Some(BUS_NAME),
                    BUS_PATH,
                    BUS_NAME,
                    "ListNames",
                    None,
                    None,
                    gio::DBusCallFlags::NONE,
                    CALL_TIMEOUT_MS,
                )
                .await
                .expect("ListNames");
            let (names,) = reply.get::<(Vec<String>,)>().expect("(as)");
            for name in names.into_iter().filter(|n| is_player_name(n)) {
                let owner = name_owner(&conn, &name).await;
                let identity = get_prop(&conn, &name, ROOT_IFACE, "Identity").await.and_then(|v| v.get::<String>());
                let all = get_all(&conn, &name).await.expect("GetAll");
                let mut p = player();
                p.apply(&all);
                if let Some(us) = get_prop(&conn, &name, PLAYER_IFACE, "Position").await.and_then(|v| v.get::<i64>()) {
                    p.set_position(us);
                }
                println!(
                    "{name}\n  owner={owner:?} identity={identity:?}\n  status={:?} title={:?} artist={:?} album={:?}\n  length_us={} progress={:?} art_loaded={}",
                    p.status,
                    p.title,
                    p.artist,
                    p.album,
                    p.length_us,
                    p.progress(),
                    p.art.is_some(),
                );
            }
        });
    }
}
