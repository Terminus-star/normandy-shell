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
use std::cell::{Ref, RefCell};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::compositor::{self, WindowHint};

const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";
// playerctld is a proxy that re-exports whichever real player was active last; listing it
// next to the real players would show the same track twice.
const PLAYERCTLD: &str = "org.mpris.MediaPlayer2.playerctld";
const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";
const ROOT_IFACE: &str = "org.mpris.MediaPlayer2";
const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";
const BUS_NAME: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
const CALL_TIMEOUT_MS: i32 = 2000;
/// How long after the MPRIS `Raise` calls the compositor is asked to focus the window: a
/// browser needs a moment to switch tabs first, and the window title the compositor matches on
/// changes with the tab.
const RAISE_SETTLE_MS: u64 = 150;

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
    /// MPRIS CanSeek, and `mpris:trackid` (the object path SetPosition needs).
    can_seek: bool,
    trackid: String,
    /// LoopStatus / Shuffle as reported; None when the player doesn't have the property.
    loop_status: Option<Loop>,
    shuffle: Option<bool>,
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
            status: Status::Stopped,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            art_url: String::new(),
            art: None,
            art_fetching: false,
            art_failed: false,
            length_us: 0,
            kde_pid: None,
            browser_tag: String::new(),
            conn_pid: None,
            can_next: true,
            can_previous: true,
            can_seek: false,
            trackid: String::new(),
            loop_status: None,
            shuffle: None,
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
    fn supports_loop(&self) -> bool {
        self.loop_status.is_some() && self.kind() != Kind::Bridge
    }

    fn supports_shuffle(&self) -> bool {
        self.shuffle.is_some() && self.kind() != Kind::Bridge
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
                "CanGoNext" => self.can_next = value.get::<bool>().unwrap_or(true),
                "CanGoPrevious" => self.can_previous = value.get::<bool>().unwrap_or(true),
                "Metadata" => {
                    self.apply_metadata(value);
                    refetch = true;
                }
                _ => {}
            }
        }
        refetch
    }

    fn apply_metadata(&mut self, value: &glib::Variant) {
        let Some(md) = value.get::<Props>() else {
            return;
        };
        let text = |key: &str| md.get(key).and_then(|v| v.get::<String>()).unwrap_or_default();
        self.title = text("xesam:title");
        if self.kind() == Kind::Bridge {
            self.title = undouble_title(&self.title);
        }
        self.album = text("xesam:album");
        self.browser_tag = text("mprisence:browser");
        // mpris:trackid is an object path ('o'), not a string, so read it with str().
        self.trackid = md.get("mpris:trackid").and_then(|v| v.str().map(String::from)).unwrap_or_default();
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
        }
    }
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
    let dir = glib::user_runtime_dir().join("mass-effect-hud-art");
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
    if a.length_us <= 0 || (a.length_us - b.length_us).abs() > LENGTH_TOLERANCE_US {
        return false;
    }
    if a.kind() == Kind::Bridge || b.kind() == Kind::Bridge {
        return browsers_compatible(a, b);
    }
    let linked = |pbi: &Player, other: &Player| pbi.kde_pid.is_some() && pbi.kde_pid == other.conn_pid;
    linked(a, b) || linked(b, a)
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
}

/// See `MediaState::raise_plan`.
pub struct RaisePlan {
    /// Bus names that get the MPRIS `Raise` call.
    pub mpris_targets: Vec<String>,
    pub window: WindowHint,
}

#[derive(Default)]
pub struct MediaState {
    /// Every running entry, sorted by bus name. One playback can appear as several entries
    /// (see `groups`); the selector walks playbacks, not entries.
    pub players: Vec<Player>,
    /// Bus name of one entry of the selected playback (any member will do: the playback is
    /// found by looking up which group contains it).
    selected: Option<String>,
    /// True once the user has picked a playback by hand: auto-follow of "whichever is playing"
    /// then stops until that playback goes away.
    manual: bool,
}

impl MediaState {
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
            if self.players[i].is_blank() {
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
        let text = self.members_by(&[Kind::Pbi, Kind::Bridge, Kind::Native]);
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
        let timed = clock.iter().find(|p| p.progress().is_some());
        Some(View {
            identity,
            title: first(|p| p.title.as_str()),
            artist: first(|p| p.artist.as_str()),
            album: first(|p| p.album.as_str()),
            art: text.iter().find_map(|p| p.art.clone()),
            status: group_status(&self.players, &group),
            progress: timed.and_then(|p| p.progress()),
            position_us: timed.map_or(0, |p| p.position_now()),
            length_us: timed.map_or(0, |p| p.length_us),
            can_seek: clock.iter().any(|p| p.can_seek && p.length_us > 0),
            loop_mode: clock.iter().find(|p| p.supports_loop()).and_then(|p| p.loop_status),
            shuffle: clock.iter().find(|p| p.supports_shuffle()).and_then(|p| p.shuffle),
            can_next: group.iter().any(|&i| self.players[i].can_next),
            can_previous: group.iter().any(|&i| self.players[i].can_previous),
        })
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

    /// Which bus name a command should go to: Next/Previous to an entry that says it can skip
    /// (the native one), loop/shuffle/seek to the first entry that supports them, play/pause to the bridge entry when there is one (it addresses that
    /// exact tab) and otherwise to the first entry.
    pub fn target_for(&self, method: &str) -> Option<String> {
        let members = self.members_by(&[Kind::Native, Kind::Pbi, Kind::Bridge]);
        let pick = match method {
            "Next" => members.iter().find(|p| p.can_next),
            "Previous" => members.iter().find(|p| p.can_previous),
            "Loop" => members.iter().find(|p| p.supports_loop()),
            "Shuffle" => members.iter().find(|p| p.supports_shuffle()),
            "Seek" => members.iter().find(|p| p.can_seek && p.length_us > 0),
            _ => members.iter().find(|p| p.kind() == Kind::Bridge).or(members.first()),
        };
        pick.map(|p| p.bus_name.clone())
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

    /// Repairs the selection after any change: forgets a playback that went away, and - unless
    /// the user chose one by hand - follows whichever playback is currently playing.
    fn reselect(&mut self) {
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
            groups
                .iter()
                .find(|g| status(g) == Status::Paused)
                .or_else(|| if self.selected.is_none() { groups.first() } else { None })
        });
        if let Some(g) = pick {
            self.selected = Some(self.players[g[0]].bus_name.clone());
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
        self.manual = true;
    }
}

pub struct Media {
    connection: gio::DBusConnection,
    state: RefCell<MediaState>,
    on_change: Box<dyn Fn()>,
    /// The live D-Bus signal subscriptions (dropping one cancels it).
    subscriptions: RefCell<Vec<gio::SignalSubscription>>,
}

impl Media {
    /// Connects to the session bus and starts tracking players. `on_change` runs on the main
    /// loop after every state change, so the owner can queue redraws. None when there is no
    /// session bus (the widget then just shows "No player").
    pub fn start(on_change: impl Fn() + 'static) -> Option<Rc<Self>> {
        let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
        let media = Rc::new(Self {
            connection,
            state: RefCell::new(MediaState::default()),
            on_change: Box::new(on_change),
            subscriptions: RefCell::new(Vec::new()),
        });
        media.subscribe();
        media.discover();
        Some(media)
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

    /// Steps the loop mode (playlist -> video -> off). Does nothing when no entry supports it.
    pub fn cycle_loop(&self) {
        let (name, next) = {
            let st = self.state.borrow();
            let Some(name) = st.target_for("Loop") else { return };
            let current = st.players.iter().find(|p| p.bus_name == name).and_then(|p| p.loop_status).unwrap_or(Loop::None);
            (name, current.next())
        };
        self.set_property(&name, "LoopStatus", next.as_str().to_variant());
        // Show the new mode at once; the player's own PropertiesChanged confirms or corrects it.
        if let Some(p) = self.state.borrow_mut().players.iter_mut().find(|p| p.bus_name == name) {
            p.loop_status = Some(next);
        }
        self.changed();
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
        self.connection.call(
            Some(&name),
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
            let conn_pid = connection_pid(&this.connection, &owner).await;
            let mut player = Player::new(name.clone(), owner, identity);
            player.desktop_entry = desktop_entry;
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
