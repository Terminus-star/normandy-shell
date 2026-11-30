//! Cached thumbnails (freedesktop thumbnail spec). Read-only: we never generate thumbnails, we only validate and watch
//! those written by KDE, GNOME, or another thumbnailer.
//!
//! Reads PNG text metadata (`tEXt`, `zTXt`, `iTXt`) sequentially up to `IDAT`/`IEND` with an inflate cap, validates
//! mandatory `Thumb::URI` + `Thumb::MTime` and optional `Thumb::Size`, respects `fail/` markers and self-thumbnails,
//! memoises results across folder rescans, and watches existing cache size directories via `gio::FileMonitor` (inotify)
//! without polling missing directories.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::gio::{self, prelude::*};
use gtk::glib;

/// Default target icon size in device pixels (48 px icon at scale 2).
pub const DEFAULT_TARGET_PX: u32 = 96;

/// Default per-chunk text / inflate cap (64 KiB) so corrupt or hostile PNG chunks cannot exhaust memory.
pub const DEFAULT_MAX_CHUNK_BYTES: usize = 64 * 1024;

/// Standard freedesktop thumbnail size directories in ascending resolution order.
pub const THUMB_SIZES: [&str; 4] = ["normal", "large", "x-large", "xx-large"];

/// Configuration for thumbnail lookup and cache watching.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThumbConfig {
    pub root: PathBuf,
    pub target_px: u32,
    pub watched_sizes: Vec<String>,
    pub max_chunk_bytes: usize,
}

impl Default for ThumbConfig {
    fn default() -> Self {
        Self {
            root: thumbnail_root(),
            target_px: DEFAULT_TARGET_PX,
            watched_sizes: vec!["normal".into(), "large".into(), "x-large".into()],
            max_chunk_bytes: DEFAULT_MAX_CHUNK_BYTES,
        }
    }
}

/// File metadata checked against a thumbnail's `Thumb::MTime` and optional `Thumb::Size` tags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileMeta {
    pub mtime: u64,
    pub size: u64,
}

/// Events emitted by the thumbnail cache directory monitors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchEvent {
    /// A `.png` entry changed, appeared, was renamed, or was deleted in a watched size directory.
    File(String),
    /// The cache root or a watched size directory appeared or disappeared; refresh watches and recheck tracked items.
    DirsChanged,
}

/// Replaceable interface used by `source::gio` so tests can inject custom cache roots or mocks.
pub trait ThumbCache {
    fn lookup(&mut self, path: &Path, meta: FileMeta) -> Option<String>;
    fn sync_tracked(&mut self, items: &[(PathBuf, FileMeta)]);
    fn start_watch(&mut self, _on_event: Rc<dyn Fn(WatchEvent)>) {}
    fn handle_watch_event(&mut self, _event: WatchEvent) -> bool {
        false
    }
}

/// `$XDG_CACHE_HOME/thumbnails` (normally `~/.cache/thumbnails`).
pub fn thumbnail_root() -> PathBuf {
    glib::user_cache_dir().join("thumbnails")
}

/// The freedesktop thumbnail file name: hex MD5 of the file's URI, followed by `.png`.
pub fn thumbnail_name(uri: &str) -> String {
    let md5 = glib::compute_checksum_for_string(glib::ChecksumType::Md5, uri)
        .map(|s| s.to_string())
        .unwrap_or_default();
    format!("{md5}.png")
}

/// Preferred thumbnail size directory order for `px`: smallest size `>= px` first, then larger sizes ascending, then
/// smaller sizes descending.
pub fn size_for(px: u32) -> [&'static str; 4] {
    if px <= 128 {
        ["normal", "large", "x-large", "xx-large"]
    } else if px <= 256 {
        ["large", "x-large", "xx-large", "normal"]
    } else if px <= 512 {
        ["x-large", "xx-large", "large", "normal"]
    } else {
        ["xx-large", "x-large", "large", "normal"]
    }
}

/// Deduplicated `file://` URI candidates for `path`: GIO's spec-escaped URI first, then bracket-encoding variants
/// (`[`/`]` vs `%5B`/`%5D`), and the same for the canonicalised path when `path` traverses a symlink.
pub fn uri_candidates(path: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut push_forms = |p: &Path| {
        let uri = gio::File::for_path(p).uri().to_string();
        let mut push = |u: String| {
            if !out.contains(&u) {
                out.push(u);
            }
        };
        push(uri.clone());
        // Thumbnailers differ on whether '[' and ']' are percent-encoded; a literal '%' in a filename is '%25', so
        // toggling '%5B'/'%5D' only affects actual bracket characters.
        let encoded = uri.replace('[', "%5B").replace(']', "%5D");
        push(encoded);
        let literal = uri
            .replace("%5B", "[")
            .replace("%5b", "[")
            .replace("%5D", "]")
            .replace("%5d", "]");
        push(literal);
    };
    push_forms(path);
    if let Ok(canon) = std::fs::canonicalize(path) {
        if canon != path {
            push_forms(&canon);
        }
    }
    out
}

/// Self-thumbnail rule: a file already inside the thumbnail cache root is its own thumbnail.
pub fn is_in_cache(root: &Path, path: &Path) -> bool {
    if path != root && path.starts_with(root) {
        return true;
    }
    if let (Ok(c_root), Ok(c_path)) = (std::fs::canonicalize(root), std::fs::canonicalize(path)) {
        return c_path != c_root && c_path.starts_with(&c_root);
    }
    false
}

/// Checks freedesktop thumbnail metadata: `Thumb::URI` must match `uri` exactly, `Thumb::MTime` must match `meta.mtime`,
/// and `Thumb::Size` (when present) must match `meta.size`.
pub fn valid(texts: &[(String, String)], uri: &str, meta: FileMeta) -> bool {
    let get = |key: &str| texts.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    let uri_ok = get("Thumb::URI").is_some_and(|u| u == uri);
    let mtime_ok = get("Thumb::MTime").is_some_and(|m| m.trim().parse::<u64>().ok() == Some(meta.mtime));
    let size_ok = match get("Thumb::Size") {
        None => true,
        Some(s) => s.trim().parse::<u64>().ok() == Some(meta.size),
    };
    uri_ok && mtime_ok && size_ok
}

/// True if `<root>/fail/<any-app>/<md5>.png` exists and passes the same `URI` + `MTime` (+ `Size`) validation.
pub fn failed(root: &Path, uri: &str, meta: FileMeta) -> bool {
    failed_with_limit(root, uri, meta, DEFAULT_MAX_CHUNK_BYTES)
}

fn failed_with_limit(root: &Path, uri: &str, meta: FileMeta, max_bytes: usize) -> bool {
    let fail_dir = root.join("fail");
    let Ok(entries) = std::fs::read_dir(&fail_dir) else {
        return false;
    };
    let name = thumbnail_name(uri);
    for entry in entries.flatten() {
        let subdir = entry.path();
        if !subdir.is_dir() {
            continue;
        }
        let candidate = subdir.join(&name);
        if candidate.is_file() {
            let texts = read_png_texts(&candidate, max_bytes);
            if valid(&texts, uri, meta) {
                return true;
            }
        }
    }
    false
}

/// Pure PNG text chunk reader (`tEXt`, `zTXt`, `iTXt`) that stops at `IDAT` or `IEND` and caps each text/inflate at
/// `max_bytes`. Truncated or corrupt inputs abort cleanly without panicking.
pub fn png_texts(bytes: &[u8], max_bytes: usize) -> Vec<(String, String)> {
    read_png_texts_from(bytes, max_bytes)
}

/// Streaming PNG text chunk reader: reads sequentially from `path` and stops at `IDAT`/`IEND` so large thumbnails do
/// not read pixel data into memory.
pub fn read_png_texts(path: &Path, max_bytes: usize) -> Vec<(String, String)> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    read_png_texts_from(BufReader::with_capacity(4096, file), max_bytes)
}

const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

fn read_png_texts_from<R: Read>(mut reader: R, max_bytes: usize) -> Vec<(String, String)> {
    // Cap unknown pre-IDAT chunk skips so a corrupt file cannot force reading gigabytes.
    const MAX_SKIP_CHUNK: u64 = 16 * 1024 * 1024;
    let mut out = Vec::new();
    let mut sig = [0u8; 8];
    if reader.read_exact(&mut sig).is_err() || &sig != PNG_SIGNATURE {
        return out;
    }
    let mut header = [0u8; 8];
    // Each chunk: length (4 BE), type (4), data (length), crc (4).
    while reader.read_exact(&mut header).is_ok() {
        let len = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let kind = &header[4..8];
        if kind == b"IDAT" || kind == b"IEND" {
            break;
        }
        let is_text = kind == b"tEXt" || kind == b"zTXt" || kind == b"iTXt";
        // Allow modest overhead for keyword + iTXt headers / zlib framing; individual parsers enforce `max_bytes`.
        let raw_cap = max_bytes.saturating_add(1024);
        if is_text && len <= raw_cap {
            let mut data = vec![0u8; len];
            if reader.read_exact(&mut data).is_err() {
                break;
            }
            let mut crc = [0u8; 4];
            if reader.read_exact(&mut crc).is_err() {
                break;
            }
            let parsed = match kind {
                b"tEXt" => parse_text(&data, max_bytes),
                b"zTXt" => parse_ztxt(&data, max_bytes),
                b"iTXt" => parse_itxt(&data, max_bytes),
                _ => None,
            };
            if let Some(pair) = parsed {
                out.push(pair);
            }
        } else {
            let skip = (len as u64).saturating_add(4);
            if skip > MAX_SKIP_CHUNK {
                break;
            }
            let Ok(copied) = std::io::copy(&mut reader.by_ref().take(skip), &mut std::io::sink()) else {
                break;
            };
            if copied < skip {
                break;
            }
        }
    }
    out
}

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

fn parse_text(data: &[u8], max_bytes: usize) -> Option<(String, String)> {
    let nul = data.iter().position(|&b| b == 0)?;
    if nul == 0 {
        return None;
    }
    let value = &data[nul + 1..];
    if value.len() > max_bytes {
        return None;
    }
    Some((latin1(&data[..nul]), latin1(value)))
}

fn parse_ztxt(data: &[u8], max_bytes: usize) -> Option<(String, String)> {
    let nul = data.iter().position(|&b| b == 0)?;
    if nul == 0 || nul + 2 > data.len() {
        return None;
    }
    // PNG zTXt defines only compression method 0 (zlib/deflate).
    if data[nul + 1] != 0 {
        return None;
    }
    let inflated = zlib_inflate(&data[nul + 2..], max_bytes)?;
    Some((latin1(&data[..nul]), latin1(&inflated)))
}

fn parse_itxt(data: &[u8], max_bytes: usize) -> Option<(String, String)> {
    let nul1 = data.iter().position(|&b| b == 0)?;
    if nul1 == 0 || nul1 + 3 > data.len() {
        return None;
    }
    let keyword = latin1(&data[..nul1]);
    let comp_flag = data[nul1 + 1];
    let comp_method = data[nul1 + 2];
    let rest = &data[nul1 + 3..];
    let nul2 = rest.iter().position(|&b| b == 0)?;
    let rest = &rest[nul2 + 1..];
    let nul3 = rest.iter().position(|&b| b == 0)?;
    let text_bytes = &rest[nul3 + 1..];
    let text = match comp_flag {
        0 => {
            if text_bytes.len() > max_bytes {
                return None;
            }
            String::from_utf8(text_bytes.to_vec()).ok()?
        }
        1 => {
            if comp_method != 0 {
                return None;
            }
            let inflated = zlib_inflate(text_bytes, max_bytes)?;
            String::from_utf8(inflated).ok()?
        }
        _ => return None,
    };
    Some((keyword, text))
}

fn zlib_inflate(data: &[u8], max_bytes: usize) -> Option<Vec<u8>> {
    let mem = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(data.to_vec())); // UNSURE: gio 0.22 MemoryInputStream::from_bytes
    let decompressor = gio::ZlibDecompressor::new(gio::ZlibCompressorFormat::Zlib); // UNSURE: gio 0.22 ZlibDecompressor::new
    let stream = gio::ConverterInputStream::new(&mem, &decompressor); // UNSURE: gio 0.22 ConverterInputStream::new
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let remaining = max_bytes.saturating_sub(out.len());
        // Read up to remaining + 1 bytes so exceeding `max_bytes` aborts without unbounded allocation.
        let to_read = remaining.saturating_add(1).min(buf.len());
        let n = stream.read(&mut buf[..to_read], gio::Cancellable::NONE).ok()?; // UNSURE: gio 0.22 InputStreamExtManual::read
        if n == 0 {
            return Some(out);
        }
        if out.len() + n > max_bytes {
            return None;
        }
        out.extend_from_slice(&buf[..n]);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct MemoKey {
    path: PathBuf,
    mtime: u64,
    size: u64,
    target_px: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ResolveState {
    SelfThumb(String),
    Hit(String),
    Missing,
    Failed,
}

impl ResolveState {
    fn thumb(&self) -> Option<String> {
        match self {
            Self::SelfThumb(p) | Self::Hit(p) => Some(p.clone()),
            Self::Missing | Self::Failed => None,
        }
    }

    fn should_watch(&self) -> bool {
        matches!(self, Self::Hit(_) | Self::Missing)
    }
}

#[derive(Clone, Debug)]
struct MemoEntry {
    state: ResolveState,
    md5_names: Vec<String>,
}

/// Memoised thumbnail index and zero-idle-cost cache watcher.
///
/// Rescans never re-read unchanged thumbnail PNGs (memoised by `(path, mtime, size, target_px)`). Cache writes are
/// matched in O(1) via `by_md5` so unrelated thumbnail churn causes no disk I/O. Missing size directories are never
/// monitored directly (which would trigger GLib's ~4 s stat poll); instead the cache root (or deepest existing
/// ancestor) is watched and subdir monitors are attached only once created.
pub struct ThumbIndex {
    config: ThumbConfig,
    memo: HashMap<MemoKey, MemoEntry>,
    tracked: HashMap<PathBuf, FileMeta>,
    by_md5: HashMap<String, Vec<PathBuf>>,
    on_event: Option<Rc<dyn Fn(WatchEvent)>>,
    dir_monitor: Option<(PathBuf, gio::FileMonitor)>,
    size_monitors: HashMap<String, gio::FileMonitor>,
}

impl ThumbIndex {
    pub fn new(config: ThumbConfig) -> Self {
        Self {
            config,
            memo: HashMap::new(),
            tracked: HashMap::new(),
            by_md5: HashMap::new(),
            on_event: None,
            dir_monitor: None,
            size_monitors: HashMap::new(),
        }
    }

    pub fn config(&self) -> &ThumbConfig {
        &self.config
    }

    fn resolve_uncached(&self, path: &Path, meta: FileMeta) -> MemoEntry {
        if is_in_cache(&self.config.root, path) {
            return MemoEntry {
                state: ResolveState::SelfThumb(path.to_string_lossy().into_owned()),
                md5_names: Vec::new(),
            };
        }
        let uris = uri_candidates(path);
        let md5_names: Vec<String> = uris.iter().map(|u| thumbnail_name(u)).collect();
        for size_dir in size_for(self.config.target_px) {
            for (uri, name) in uris.iter().zip(md5_names.iter()) {
                let candidate = self.config.root.join(size_dir).join(name);
                if candidate.is_file() {
                    let texts = read_png_texts(&candidate, self.config.max_chunk_bytes);
                    if valid(&texts, uri, meta) {
                        return MemoEntry {
                            state: ResolveState::Hit(candidate.to_string_lossy().into_owned()),
                            md5_names,
                        };
                    }
                }
            }
        }
        for uri in &uris {
            if failed_with_limit(&self.config.root, uri, meta, self.config.max_chunk_bytes) {
                return MemoEntry {
                    state: ResolveState::Failed,
                    md5_names,
                };
            }
        }
        MemoEntry {
            state: ResolveState::Missing,
            md5_names,
        }
    }

    fn rebuild_reverse_map(&mut self) {
        self.by_md5.clear();
        for (path, meta) in &self.tracked {
            let key = MemoKey {
                path: path.clone(),
                mtime: meta.mtime,
                size: meta.size,
                target_px: self.config.target_px,
            };
            if let Some(entry) = self.memo.get(&key) {
                if entry.state.should_watch() {
                    for md5 in &entry.md5_names {
                        let list = self.by_md5.entry(md5.clone()).or_default();
                        if !list.contains(path) {
                            list.push(path.clone());
                        }
                    }
                }
            } else if !is_in_cache(&self.config.root, path) {
                for uri in uri_candidates(path) {
                    let md5 = thumbnail_name(&uri);
                    let list = self.by_md5.entry(md5).or_default();
                    if !list.contains(path) {
                        list.push(path.clone());
                    }
                }
            }
        }
    }

    fn recheck_tracked(&mut self) -> bool {
        let tracked: Vec<(PathBuf, FileMeta)> = self.tracked.iter().map(|(p, m)| (p.clone(), *m)).collect();
        let mut changed = false;
        let mut needs_rebuild = false;
        for (path, meta) in tracked {
            let key = MemoKey {
                path: path.clone(),
                mtime: meta.mtime,
                size: meta.size,
                target_px: self.config.target_px,
            };
            if let Some(existing) = self.memo.get(&key) {
                if !existing.state.should_watch() {
                    continue;
                }
            }
            let old_thumb = self.memo.remove(&key).and_then(|e| e.state.thumb());
            let entry = self.resolve_uncached(&path, meta);
            let new_thumb = entry.state.thumb();
            if !entry.state.should_watch() {
                needs_rebuild = true;
            }
            self.memo.insert(key, entry);
            if old_thumb != new_thumb {
                changed = true;
            }
        }
        if needs_rebuild {
            self.rebuild_reverse_map();
        }
        changed
    }

    fn refresh_watches(&mut self) {
        let Some(on_event) = self.on_event.clone() else {
            return;
        };
        // Bounded loop closes the race where `mkdir -p` creates a directory while installing an ancestor monitor.
        for _ in 0..8 {
            if self.config.root.is_dir() {
                let on_root = self.dir_monitor.as_ref().is_some_and(|(p, _)| p == &self.config.root);
                if !on_root {
                    let next = self.watch_root_dir(&on_event).map(|m| (self.config.root.clone(), m));
                    let old = std::mem::replace(&mut self.dir_monitor, next);
                    drop(old);
                }
                let root = self.config.root.clone();
                self.size_monitors.retain(|size, _| root.join(size).is_dir());
                let sizes = self.config.watched_sizes.clone();
                for size in sizes {
                    if self.size_monitors.contains_key(&size) {
                        continue;
                    }
                    let size_dir = self.config.root.join(&size);
                    if size_dir.is_dir() {
                        if let Some(m) = self.watch_size_dir(&size_dir, &on_event) {
                            self.size_monitors.insert(size, m);
                        }
                    }
                }
                return;
            }

            self.size_monitors.clear();
            let Some((ancestor, next_missing)) = missing_watch_target(&self.config.root) else {
                self.dir_monitor = None;
                return;
            };
            let same_ancestor = self.dir_monitor.as_ref().is_some_and(|(p, _)| p == &ancestor);
            if !same_ancestor {
                let next = self
                    .watch_ancestor_dir(&ancestor, &next_missing, &on_event)
                    .map(|m| (ancestor, m));
                let old = std::mem::replace(&mut self.dir_monitor, next);
                drop(old);
            }
            if !next_missing.is_dir() {
                return;
            }
        }
    }

    fn watch_size_dir(&self, dir: &Path, on_event: &Rc<dyn Fn(WatchEvent)>) -> Option<gio::FileMonitor> {
        let monitor = match gio::File::for_path(dir)
            .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        {
            Ok(m) => m,
            Err(e) => {
                eprintln!("normandy-desktop: cannot watch thumbnail dir {}: {e}", dir.display());
                return None;
            }
        };
        let cb = on_event.clone();
        monitor.connect_changed(move |_, file, other, event| {
            let interesting = matches!(
                event,
                gio::FileMonitorEvent::Created
                    | gio::FileMonitorEvent::ChangesDoneHint
                    | gio::FileMonitorEvent::MovedIn
                    | gio::FileMonitorEvent::MovedOut
                    | gio::FileMonitorEvent::Renamed
                    | gio::FileMonitorEvent::Deleted
            );
            if !interesting {
                return;
            }
            let emit_if_png = |f: &gio::File| {
                if let Some(name) = f.basename().and_then(|b| b.to_str().map(str::to_owned)) {
                    if name.ends_with(".png") {
                        cb(WatchEvent::File(name));
                    }
                }
            };
            emit_if_png(file);
            if event == gio::FileMonitorEvent::Renamed {
                if let Some(other) = other {
                    emit_if_png(other);
                }
            }
        });
        Some(monitor)
    }

    fn watch_root_dir(&self, on_event: &Rc<dyn Fn(WatchEvent)>) -> Option<gio::FileMonitor> {
        let root = self.config.root.clone();
        let monitor = match gio::File::for_path(&root)
            .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        {
            Ok(m) => m,
            Err(e) => {
                eprintln!("normandy-desktop: cannot watch thumbnail root {}: {e}", root.display());
                return None;
            }
        };
        let watched_sizes = self.config.watched_sizes.clone();
        let cb = on_event.clone();
        monitor.connect_changed(move |_, file, other, event| {
            let interesting = matches!(
                event,
                gio::FileMonitorEvent::Created
                    | gio::FileMonitorEvent::MovedIn
                    | gio::FileMonitorEvent::MovedOut
                    | gio::FileMonitorEvent::Renamed
                    | gio::FileMonitorEvent::Deleted
            );
            if !interesting {
                return;
            }
            let is_watched_size = |f: &gio::File| {
                f.basename()
                    .and_then(|b| b.to_str().map(str::to_owned))
                    .is_some_and(|name| watched_sizes.iter().any(|s| s == &name))
            };
            if is_watched_size(file)
                || other.is_some_and(is_watched_size)
                || file.path().as_deref() == Some(root.as_path())
            {
                cb(WatchEvent::DirsChanged);
            }
        });
        Some(monitor)
    }

    fn watch_ancestor_dir(
        &self,
        ancestor: &Path,
        next_missing: &Path,
        on_event: &Rc<dyn Fn(WatchEvent)>,
    ) -> Option<gio::FileMonitor> {
        let monitor = match gio::File::for_path(ancestor)
            .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        {
            Ok(m) => m,
            Err(e) => {
                eprintln!("normandy-desktop: cannot watch thumbnail ancestor {}: {e}", ancestor.display());
                return None;
            }
        };
        let next_missing = next_missing.to_path_buf();
        let cb = on_event.clone();
        monitor.connect_changed(move |_, _, _, _| {
            if next_missing.is_dir() {
                cb(WatchEvent::DirsChanged);
            }
        });
        Some(monitor)
    }
}

impl ThumbCache for ThumbIndex {
    fn lookup(&mut self, path: &Path, meta: FileMeta) -> Option<String> {
        let key = MemoKey {
            path: path.to_path_buf(),
            mtime: meta.mtime,
            size: meta.size,
            target_px: self.config.target_px,
        };
        if let Some(entry) = self.memo.get(&key) {
            return entry.state.thumb();
        }
        let entry = self.resolve_uncached(path, meta);
        let thumb = entry.state.thumb();
        self.memo.insert(key, entry);
        thumb
    }

    fn sync_tracked(&mut self, items: &[(PathBuf, FileMeta)]) {
        self.tracked.clear();
        let mut live_keys = HashSet::with_capacity(items.len());
        for (path, meta) in items {
            self.tracked.insert(path.clone(), *meta);
            live_keys.insert(MemoKey {
                path: path.clone(),
                mtime: meta.mtime,
                size: meta.size,
                target_px: self.config.target_px,
            });
        }
        self.memo.retain(|k, _| live_keys.contains(k));
        self.rebuild_reverse_map();
    }

    fn start_watch(&mut self, on_event: Rc<dyn Fn(WatchEvent)>) {
        self.on_event = Some(on_event);
        self.refresh_watches();
    }

    fn handle_watch_event(&mut self, event: WatchEvent) -> bool {
        match event {
            WatchEvent::File(png_name) => {
                let Some(paths) = self.by_md5.get(&png_name).cloned() else {
                    return false;
                };
                let mut changed = false;
                let mut needs_rebuild = false;
                for path in paths {
                    let Some(&meta) = self.tracked.get(&path) else {
                        continue;
                    };
                    let key = MemoKey {
                        path: path.clone(),
                        mtime: meta.mtime,
                        size: meta.size,
                        target_px: self.config.target_px,
                    };
                    let old_thumb = self.memo.remove(&key).and_then(|e| e.state.thumb());
                    let entry = self.resolve_uncached(&path, meta);
                    let new_thumb = entry.state.thumb();
                    if !entry.state.should_watch() {
                        needs_rebuild = true;
                    }
                    self.memo.insert(key, entry);
                    if old_thumb != new_thumb {
                        changed = true;
                    }
                }
                if needs_rebuild {
                    self.rebuild_reverse_map();
                }
                changed
            }
            WatchEvent::DirsChanged => {
                self.refresh_watches();
                self.recheck_tracked()
            }
        }
    }
}

/// Deepest existing directory ancestor of `root`, plus the immediate child path whose creation advances the watch.
fn missing_watch_target(root: &Path) -> Option<(PathBuf, PathBuf)> {
    let mut child = root.to_path_buf();
    while let Some(parent) = child.parent() {
        if parent.is_dir() {
            return Some((parent.to_path_buf(), child));
        }
        child = parent.to_path_buf();
    }
    None
}

#[cfg(test)]
pub(crate) fn test_ztxt_png(texts: &[(&str, &str)]) -> Vec<u8> {
    let mut v = PNG_SIGNATURE.to_vec();
    for (k, t) in texts {
        let compressed = tests::zlib_compress(t.as_bytes());
        let mut data = Vec::with_capacity(k.len() + 2 + compressed.len());
        data.extend_from_slice(k.as_bytes());
        data.push(0);
        data.push(0); // compression method 0 (zlib)
        data.extend_from_slice(&compressed);
        tests::push_chunk(&mut v, b"zTXt", &data);
    }
    tests::push_chunk(&mut v, b"IDAT", b"pixels");
    tests::push_chunk(&mut v, b"IEND", &[]);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&[0u8; 4]); // CRC is not validated
    }

    pub(super) fn zlib_compress(data: &[u8]) -> Vec<u8> {
        let mem = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(data.to_vec())); // UNSURE: gio 0.22 MemoryInputStream::from_bytes
        let compressor = gio::ZlibCompressor::new(gio::ZlibCompressorFormat::Zlib, -1); // UNSURE: gio 0.22 ZlibCompressor::new
        let stream = gio::ConverterInputStream::new(&mem, &compressor); // UNSURE: gio 0.22 ConverterInputStream::new
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = stream.read(&mut buf[..], gio::Cancellable::NONE).unwrap(); // UNSURE: gio 0.22 InputStreamExtManual::read
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
        }
        out
    }

    fn png_with_texts(texts: &[(&str, &str)]) -> Vec<u8> {
        let mut v = PNG_SIGNATURE.to_vec();
        for (k, t) in texts {
            let data = [k.as_bytes(), b"\0", t.as_bytes()].concat();
            push_chunk(&mut v, b"tEXt", &data);
        }
        push_chunk(&mut v, b"IEND", &[]);
        v
    }

    fn itxt_chunk(keyword: &str, text: &str, compressed: bool) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(keyword.as_bytes());
        data.push(0);
        data.push(u8::from(compressed));
        data.push(0); // compression method 0
        data.push(0); // empty language tag
        data.push(0); // empty translated keyword
        if compressed {
            data.extend_from_slice(&zlib_compress(text.as_bytes()));
        } else {
            data.extend_from_slice(text.as_bytes());
        }
        data
    }

    #[test]
    fn thumbnail_name_is_md5_of_uri() {
        // checked with: printf %s 'file:///home/user/a%20b.png' | md5sum
        assert_eq!(thumbnail_name("file:///home/user/a%20b.png"), "8636bc335304df3227efbc80fd88d481.png");
        // gio percent-encodes the space, which is what the spec hashes
        assert_eq!(gio::File::for_path("/home/user/a b.png").uri(), "file:///home/user/a%20b.png");
    }

    #[test]
    fn png_texts_reads_text_ztxt_itxt_and_stops_at_idat() {
        let mut png = PNG_SIGNATURE.to_vec();
        push_chunk(&mut png, b"IHDR", &[0u8; 13]);
        push_chunk(&mut png, b"tEXt", b"Thumb::MTime\x0042");
        let mut zdata = b"Thumb::URI\0\0".to_vec();
        zdata.extend_from_slice(&zlib_compress(b"file:///home/user/photo.jpg"));
        push_chunk(&mut png, b"zTXt", &zdata);
        push_chunk(&mut png, b"iTXt", &itxt_chunk("Comment", "caf\u{00e9}", false));
        push_chunk(&mut png, b"iTXt", &itxt_chunk("Description", "na\u{00ef}ve", true));
        push_chunk(&mut png, b"IDAT", b"image-data");
        // Must not be read: parser stops at IDAT.
        push_chunk(&mut png, b"tEXt", b"AfterIDAT\0ignored");
        push_chunk(&mut png, b"IEND", &[]);

        let texts = png_texts(&png, DEFAULT_MAX_CHUNK_BYTES);
        assert_eq!(
            texts,
            [
                ("Thumb::MTime".to_string(), "42".to_string()),
                ("Thumb::URI".to_string(), "file:///home/user/photo.jpg".to_string()),
                ("Comment".to_string(), "caf\u{00e9}".to_string()),
                ("Description".to_string(), "na\u{00ef}ve".to_string()),
            ]
        );

        // Streaming reader matches the pure reader on disk.
        let dir = crate::test_dir("thumbs-stream");
        let file = dir.join("sample.png");
        std::fs::write(&file, &png).unwrap();
        assert_eq!(read_png_texts(&file, DEFAULT_MAX_CHUNK_BYTES), texts);
    }

    #[test]
    fn png_texts_handles_truncated_hostile_and_oversized_inputs() {
        assert!(png_texts(b"not a png", DEFAULT_MAX_CHUNK_BYTES).is_empty());

        let normal = png_with_texts(&[("Thumb::URI", "file:///x"), ("Thumb::MTime", "42")]);
        assert_eq!(png_texts(&normal[..20], DEFAULT_MAX_CHUNK_BYTES), []);

        // Hostile chunk length (u32::MAX): must abort cleanly with no panic or OOM.
        let mut hostile = PNG_SIGNATURE.to_vec();
        hostile.extend_from_slice(&u32::MAX.to_be_bytes());
        hostile.extend_from_slice(b"zTXt");
        hostile.extend_from_slice(b"short");
        assert!(png_texts(&hostile, DEFAULT_MAX_CHUNK_BYTES).is_empty());

        // Oversized inflate (> 64 KiB cap): chunk is skipped cleanly while valid neighbours still parse.
        let big = vec![b'A'; DEFAULT_MAX_CHUNK_BYTES + 1];
        let mut oversized = PNG_SIGNATURE.to_vec();
        let mut zdata = b"Bomb\0\0".to_vec();
        zdata.extend_from_slice(&zlib_compress(&big));
        push_chunk(&mut oversized, b"zTXt", &zdata);
        push_chunk(&mut oversized, b"tEXt", b"Thumb::MTime\099");
        push_chunk(&mut oversized, b"IEND", &[]);
        assert_eq!(
            png_texts(&oversized, DEFAULT_MAX_CHUNK_BYTES),
            [("Thumb::MTime".to_string(), "99".to_string())]
        );

        // Exactly at the cap succeeds.
        let exact = vec![b'B'; 64];
        let mut at_cap = PNG_SIGNATURE.to_vec();
        let mut zexact = b"Exact\0\0".to_vec();
        zexact.extend_from_slice(&zlib_compress(&exact));
        push_chunk(&mut at_cap, b"zTXt", &zexact);
        push_chunk(&mut at_cap, b"IEND", &[]);
        assert_eq!(png_texts(&at_cap, 64).len(), 1);
        assert!(png_texts(&at_cap, 63).is_empty());
    }

    #[test]
    fn size_for_orders_sizes_by_target_px() {
        assert_eq!(size_for(32), ["normal", "large", "x-large", "xx-large"]);
        assert_eq!(size_for(96), ["normal", "large", "x-large", "xx-large"]);
        assert_eq!(size_for(128), ["normal", "large", "x-large", "xx-large"]);
        assert_eq!(size_for(129), ["large", "x-large", "xx-large", "normal"]);
        assert_eq!(size_for(256), ["large", "x-large", "xx-large", "normal"]);
        assert_eq!(size_for(512), ["x-large", "xx-large", "large", "normal"]);
        assert_eq!(size_for(1024), ["xx-large", "x-large", "large", "normal"]);
        assert_eq!(size_for(2048), ["xx-large", "x-large", "large", "normal"]);
    }

    #[test]
    fn uri_candidates_handles_ascii_spaces_unicode_brackets_and_symlinks() {
        assert_eq!(
            uri_candidates(Path::new("/home/user/photo.jpg")),
            ["file:///home/user/photo.jpg"]
        );
        assert_eq!(
            uri_candidates(Path::new("/home/user/a b.png")),
            ["file:///home/user/a%20b.png"]
        );
        assert_eq!(
            uri_candidates(Path::new("/home/user/caf\u{00e9}.png")),
            ["file:///home/user/caf%C3%A9.png"]
        );
        let brackets = uri_candidates(Path::new("/home/user/a[1].png"));
        assert!(brackets.contains(&"file:///home/user/a%5B1%5D.png".to_string()), "{brackets:?}");
        assert!(brackets.contains(&"file:///home/user/a[1].png".to_string()), "{brackets:?}");

        let dir = crate::test_dir("thumbs-symlink");
        let target = dir.join("target.png");
        let link = dir.join("link.png");
        std::fs::write(&target, "x").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let cands = uri_candidates(&link);
        assert!(cands.contains(&gio::File::for_path(&link).uri().to_string()), "{cands:?}");
        assert!(cands.contains(&gio::File::for_path(std::fs::canonicalize(&target).unwrap()).uri().to_string()), "{cands:?}");
    }

    #[test]
    fn valid_checks_required_uri_mtime_and_optional_size() {
        let uri = "file:///home/user/photo.jpg";
        let meta = FileMeta { mtime: 200, size: 1024 };
        let t = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect()
        };

        assert!(valid(&t(&[("Thumb::URI", uri), ("Thumb::MTime", "200"), ("Thumb::Size", "1024")]), uri, meta));
        assert!(valid(&t(&[("Thumb::URI", uri), ("Thumb::MTime", "200")]), uri, meta));
        // Strict: missing or wrong Thumb::URI is rejected.
        assert!(!valid(&t(&[("Thumb::MTime", "200")]), uri, meta));
        assert!(!valid(&t(&[("Thumb::URI", "file:///other"), ("Thumb::MTime", "200")]), uri, meta));
        // Stale or missing Thumb::MTime is rejected.
        assert!(!valid(&t(&[("Thumb::URI", uri), ("Thumb::MTime", "199")]), uri, meta));
        assert!(!valid(&t(&[("Thumb::URI", uri)]), uri, meta));
        // Mismatched or corrupt Thumb::Size is rejected.
        assert!(!valid(&t(&[("Thumb::URI", uri), ("Thumb::MTime", "200"), ("Thumb::Size", "999")]), uri, meta));
        assert!(!valid(&t(&[("Thumb::URI", uri), ("Thumb::MTime", "200"), ("Thumb::Size", "nope")]), uri, meta));
    }

    #[test]
    fn failed_detects_matching_fail_entry_and_ignores_stale() {
        let root = crate::test_dir("thumbs-fail");
        let uri = "file:///home/user/corrupt.raw";
        let meta = FileMeta { mtime: 500, size: 4096 };
        assert!(!failed(&root, uri, meta));

        let app_dir = root.join("fail").join("normandy-test");
        std::fs::create_dir_all(&app_dir).unwrap();
        let fail_png = app_dir.join(thumbnail_name(uri));
        std::fs::write(&fail_png, test_ztxt_png(&[("Thumb::URI", uri), ("Thumb::MTime", "500")])).unwrap();

        assert!(failed(&root, uri, meta));
        assert!(!failed(&root, uri, FileMeta { mtime: 501, size: 4096 }));
        assert!(!failed(&root, "file:///other", meta));
    }

    #[test]
    fn is_in_cache_checks_root_containment() {
        let root = Path::new("/home/user/.cache/thumbnails");
        assert!(is_in_cache(root, Path::new("/home/user/.cache/thumbnails/normal/abc.png")));
        assert!(!is_in_cache(root, root));
        assert!(!is_in_cache(root, Path::new("/home/user/.cache/thumbnails-other/abc.png")));
        assert!(!is_in_cache(root, Path::new("/home/user/Pictures/photo.jpg")));
    }

    #[test]
    fn only_valid_thumbnails_are_used() {
        let root = crate::test_dir("thumbs-valid");
        let photo = PathBuf::from("/home/user/photo.jpg");
        let uri = gio::File::for_path(&photo).uri().to_string();
        let name = thumbnail_name(&uri);
        for size in ["normal", "large"] {
            std::fs::create_dir_all(root.join(size)).unwrap();
        }
        // normal/ is stale (mtime 100), large/ is valid (mtime 200): large/ wins.
        std::fs::write(
            root.join("normal").join(&name),
            png_with_texts(&[("Thumb::URI", &uri), ("Thumb::MTime", "100")]),
        )
        .unwrap();
        std::fs::write(
            root.join("large").join(&name),
            test_ztxt_png(&[("Thumb::URI", &uri), ("Thumb::MTime", "200")]),
        )
        .unwrap();

        let mut idx = ThumbIndex::new(ThumbConfig { root: root.clone(), ..Default::default() });
        assert_eq!(
            idx.lookup(&photo, FileMeta { mtime: 200, size: 10 }),
            Some(root.join("large").join(&name).to_string_lossy().into_owned())
        );
        assert_eq!(
            idx.lookup(&photo, FileMeta { mtime: 100, size: 10 }),
            Some(root.join("normal").join(&name).to_string_lossy().into_owned())
        );
        assert_eq!(idx.lookup(&photo, FileMeta { mtime: 300, size: 10 }), None);

        // Missing Thumb::URI is strictly rejected.
        let no_uri_photo = PathBuf::from("/home/user/no-uri.jpg");
        let no_uri_name = thumbnail_name(&gio::File::for_path(&no_uri_photo).uri());
        std::fs::write(root.join("normal").join(&no_uri_name), png_with_texts(&[("Thumb::MTime", "200")])).unwrap();
        assert_eq!(idx.lookup(&no_uri_photo, FileMeta { mtime: 200, size: 10 }), None);
    }

    #[test]
    fn thumb_index_memoises_and_invalidates_on_mtime_change() {
        let root = crate::test_dir("thumbs-memo");
        std::fs::create_dir_all(root.join("normal")).unwrap();
        let photo = PathBuf::from("/home/user/memo.png");
        let uri = gio::File::for_path(&photo).uri().to_string();
        let thumb_path = root.join("normal").join(thumbnail_name(&uri));
        std::fs::write(&thumb_path, test_ztxt_png(&[("Thumb::URI", &uri), ("Thumb::MTime", "100")])).unwrap();

        let mut idx = ThumbIndex::new(ThumbConfig { root, ..Default::default() });
        let meta = FileMeta { mtime: 100, size: 50 };
        let expected = Some(thumb_path.to_string_lossy().into_owned());
        assert_eq!(idx.lookup(&photo, meta), expected);

        // Remove the file on disk: unchanged (path, mtime, size) must serve from memo without re-reading disk.
        std::fs::remove_file(&thumb_path).unwrap();
        assert_eq!(idx.lookup(&photo, meta), expected);

        // Changed mtime misses the memo and sees that the thumbnail is gone.
        assert_eq!(idx.lookup(&photo, FileMeta { mtime: 101, size: 50 }), None);
    }

    #[test]
    #[ignore = "read-only audit of the user's real ~/.cache/thumbnails; prints counts only"]
    fn real_cache_uri_forms() {
        let root = thumbnail_root();
        let mut total_pngs = 0usize;
        let mut with_uri = 0usize;
        let mut with_mtime = 0usize;
        let mut with_size = 0usize;
        let mut scheme_file = 0usize;
        let mut scheme_desktop = 0usize;
        let mut scheme_other = 0usize;
        let mut md5_matches_uri = 0usize;
        let mut has_space = 0usize;
        let mut has_non_ascii = 0usize;
        let mut has_brackets_encoded = 0usize;
        let mut has_brackets_literal = 0usize;
        let mut cand_exact_gio = 0usize;
        let mut cand_secondary = 0usize;
        let mut cand_none = 0usize;

        for size in THUMB_SIZES {
            let Ok(entries) = std::fs::read_dir(root.join(size)) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("png") {
                    continue;
                }
                total_pngs += 1;
                let texts = read_png_texts(&path, DEFAULT_MAX_CHUNK_BYTES);
                let get = |k: &str| texts.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
                if get("Thumb::MTime").is_some() {
                    with_mtime += 1;
                }
                if get("Thumb::Size").is_some() {
                    with_size += 1;
                }
                let Some(uri) = get("Thumb::URI") else {
                    continue;
                };
                with_uri += 1;
                if path.file_name().and_then(|n| n.to_str()) == Some(thumbnail_name(uri).as_str()) {
                    md5_matches_uri += 1;
                }
                if uri.starts_with("file://") {
                    scheme_file += 1;
                } else if uri.starts_with("desktop:/") {
                    scheme_desktop += 1;
                } else {
                    scheme_other += 1;
                }
                if uri.contains("%20") || uri.contains(' ') {
                    has_space += 1;
                }
                if uri.contains('[') || uri.contains(']') {
                    has_brackets_literal += 1;
                }
                if uri.contains("%5B") || uri.contains("%5b") || uri.contains("%5D") || uri.contains("%5d") {
                    has_brackets_encoded += 1;
                }
                if uri.starts_with("file://") {
                    if let Some(local) = gio::File::for_uri(uri).path() {
                        if !local.to_string_lossy().is_ascii() {
                            has_non_ascii += 1;
                        }
                        let cands = uri_candidates(&local);
                        match cands.iter().position(|c| c == uri) {
                            Some(0) => cand_exact_gio += 1,
                            Some(_) => cand_secondary += 1,
                            None => cand_none += 1,
                        }
                    }
                }
            }
        }

        let mut desktop_files = 0usize;
        let mut desktop_symlinks = 0usize;
        let mut desktop_hit_cand0 = 0usize;
        let mut desktop_hit_other = 0usize;
        if let Some(desktop) = glib::user_special_dir(glib::UserDirectory::Desktop) {
            if let Ok(entries) = std::fs::read_dir(desktop) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    desktop_files += 1;
                    if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
                        desktop_symlinks += 1;
                    }
                    let cands = uri_candidates(&path);
                    let mut matched = None;
                    'outer: for (idx, uri) in cands.iter().enumerate() {
                        let name = thumbnail_name(uri);
                        for size in THUMB_SIZES {
                            if root.join(size).join(&name).is_file() {
                                matched = Some(idx);
                                break 'outer;
                            }
                        }
                    }
                    match matched {
                        Some(0) => desktop_hit_cand0 += 1,
                        Some(_) => desktop_hit_other += 1,
                        None => {}
                    }
                }
            }
        }

        // Counts only (never log filenames, paths, or URIs).
        println!("real_cache_uri_forms counts:");
        println!("  total_pngs={total_pngs} with_uri={with_uri} with_mtime={with_mtime} with_size={with_size}");
        println!("  scheme_file={scheme_file} scheme_desktop={scheme_desktop} scheme_other={scheme_other}");
        println!("  md5_matches_uri={md5_matches_uri} has_space={has_space} has_non_ascii={has_non_ascii}");
        println!("  brackets_encoded={has_brackets_encoded} brackets_literal={has_brackets_literal}");
        println!("  cand_exact_gio={cand_exact_gio} cand_secondary={cand_secondary} cand_none={cand_none}");
        println!(
            "  desktop_files={desktop_files} desktop_symlinks={desktop_symlinks} \
             desktop_hit_cand0={desktop_hit_cand0} desktop_hit_other={desktop_hit_other}"
        );
    }
}
