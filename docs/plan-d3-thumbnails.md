# Plan D3: thumbnail validation, cache watch, URI-form check (draft)

> **Review header (main session, 2026-11-29).** Drafted by Gemini 4 Neon (agy, read-only, files pasted into the prompt:
> `scratch/agy-tasks/d3-prompt.md`), reviewed by the main session; **not approved yet**. Checked against the code:
> D1's `thumbs.rs` does accept a missing `Thumb::URI` and reads only `tEXt` (its own header says so), and `thumbs::lookup`
> has exactly one caller (`desktop/src/source/gio.rs:97`), so open question 2 is answered: replace `lookup`, no wrapper.
> Not re-checked: the gio converter API names in gtk4-rs 0.11 (the draft flags this itself), and `compare.py`'s fixture.
> No new dependency. The draft follows.

# Implementation Plan: Step D3 — Thumbnail Validation & Cache Watch

Scope: reimplement freedesktop thumbnail validation, memoised lookup, and zero-idle-cost cache watching in `desktop/`, plus the read-only URI-form audit of the real cache. Apache-2.0, written from the freedesktop thumbnail spec (no COSMIC/Plasma code). **No new dependencies** (uses existing `glib`/`gio` bindings: `ZlibDecompressor`, `ConverterInputStream`, `FileMonitor`, MD5).

---

## 1. Validation (Freedesktop Spec) & Reused vs Reimplemented

### What validation checks
- **PNG text chunks:** walk chunks after the 8-byte PNG signature and **stop at `IDAT` or `IEND`**. Parse:
  - `tEXt` (Latin-1 `keyword\0value`);
  - `zTXt` (method `0` = zlib, inflated via `gio::ZlibDecompressor` + `gio::ConverterInputStream`, capped at `max_chunk_bytes` = 64 KiB);
  - `iTXt` (UTF-8, honours compression flag with the same 64 KiB cap).
  - Truncated files, bad lengths, or oversized inflates abort cleanly without panic.
- **Required & optional tags (`valid`):**
  - `Thumb::URI` — **required**, exact match to the candidate URI (fixes D1 accepting missing `Thumb::URI`).
  - `Thumb::MTime` — **required**, parsed `u64` seconds equal to the file's `time::modified`.
  - `Thumb::Size` — **optional**, when present must equal `standard::size` (`u64`).
- **Size folders (`size_for(px)`):** `normal` (128), `large` (256), `x-large` (512), `xx-large` (1024). Try the smallest size `>= target_px` first, then larger sizes ascending, then smaller sizes descending.
- **`fail/` entries (`failed`):** check `<root>/fail/<any-subdir>/<md5>.png`. A fail PNG that passes the same `URI` + `MTime` (+ `Size`) check marks the file as failed for that mtime (stop waiting on cache updates until mtime changes).
- **Self-thumbnail rule:** if a file already lives inside `<root>`, it is its own thumbnail.
- **URI form (`uri_candidates(path)`):** `file://` with percent-encoding, hashed via MD5 to `<hex>.png`. Build deduplicated candidates:
  1. `gio::File::for_path(path).uri()` (spec escaping);
  2. same with `[` and `]` percent-encoded;
  3. canonicalised-path variant (when symlink differs).
  Order is finalised from `real_cache_uri_forms` below.

### Reused from D1 vs Reimplemented
- **Reused (`desktop/src/thumbs.rs`):** `thumbnail_root()`, `thumbnail_name(uri)` (GLib MD5), PNG signature/header walk structure, existing unit tests (updated because missing `Thumb::URI` is now rejected).
- **Reimplemented:** `zTXt`/`iTXt` decoding with streaming/capped reads, strict `valid()`, `size_for(px)`, `uri_candidates()`, `failed()`, self-cache check, and `ThumbIndex` (memoisation + cache watch).

---

## 2. Cache Watch & Idle Cost

- **What is watched:** `gio::FileMonitor` (inotify) on the existing directories in `ThumbConfig.watched_sizes` (default: `normal`, `large`, `x-large`).
  - **Missing subdirs:** do **not** attach `monitor_directory` directly to a missing subdir (GLib falls back to a ~4 s stat-poll, F2.4). Instead watch `<root>` (or its parent if `<root>` is missing, same pattern as `source/gio.rs`) and attach a subdir monitor only once created.
  - `fail/` subdirs are not watched (a fail entry never produces an image to draw).
- **What triggers a reload:**
  - `ThumbIndex` maintains two maps: memoised results keyed by `(PathBuf, mtime, size, target_px)` (fixes F2.9 — rescans never re-read unchanged PNGs), and a reverse map `md5_filename -> Vec<PathBuf>` for current items without a failed marker.
  - On `Created` / `ChangesDoneHint` / `MovedIn` / `Renamed` / `Deleted` for a `.png` file, check the reverse map in O(1). Unrelated thumbnails (e.g. Dolphin browsing elsewhere) are ignored without disk I/O.
  - On a match, invalidate only that item's memo entry, revalidate only that item, and poke `source/gio.rs`'s existing `Coalescer` (120 ms quiet / 1000 ms max wait) only if its resolved `Option<String>` changed.
- **Idle cost (nothing changing):**
  - **Zero timers, zero polling, zero wakeups, 0% CPU.**
  - All watches sit on kernel `inotify` fds inside GLib's `MainContext`.
  - No periodic refresh timer; the coalescer's one-shot timer is armed only on a matching event.
  - Dropping `Watcher` drops `ThumbIndex` and all `FileMonitor` handles.

---

## 3. Missing Thumbnails & Pending State

- **Requesting thumbnails (per `docs/plan-desktop-layer.md` §1.3, §2.4, D3, D8):**
  - **Not requested in D3.** No `org.freedesktop.thumbnails.Thumbnailer1` D-Bus client is added. `thumbs.rs` and `source/gio.rs` remain strictly read-only cache consumers.
  - Thumbnail generation lands in **D8** via `normandy-files` (`KIO::PreviewJob`), whose preview path supersedes `thumbs.rs` in `kio` mode. `thumbs.rs` stays for instant first paint, `gio` fallback, and `--headless`.
- **While pending / missing:**
  - `Item.thumb` is `None`; the UI draws `Item.icons` (MIME/theme chain ending in `unknown`).
  - The item's candidate MD5s stay registered in `ThumbIndex` (unless a valid `fail/` entry matches). When KDE or another app later writes a valid thumbnail, the cache watch upgrades `Item.thumb` automatically within the coalescer window.

---

## 4. Files, Interface, Pure Functions & Tests

### Replaceable interface & config
- `ThumbConfig { root: PathBuf, target_px: u32, watched_sizes: Vec<String>, max_chunk_bytes: usize }` (config over hardcoded values; defaults: `thumbnail_root()`, `96`, `["normal", "large", "x-large"]`, `64 * 1024`).
- `ThumbCache` trait (`lookup(&mut self, path, meta) -> Option<String>`, `sync_tracked(&mut self, items)`) implemented by `ThumbIndex`, so `source::gio` depends on an interface and tests inject a temp root without mutating `XDG_CACHE_HOME`.

### Files to change (in order)
1. `desktop/src/thumbs.rs` — Implement `ThumbConfig`, `FileMeta`, streaming `read_png_texts` + pure `png_texts`, `uri_candidates`, `size_for`, `valid`, `failed`, `is_in_cache`, and `ThumbIndex` (memoisation + inotify watch).
2. `desktop/src/source/gio.rs` — Add `standard::size` to `ATTRS`; give `GioSource` optional `ThumbConfig`; hold `ThumbIndex` in `State`, reuse memoised thumbs across rescans, and wire cache hits into `coalescer.poke` + `arm`.
3. `scratch/desktop-proto-test/compare.py` — Expect non-empty `thumb` for the zTXt fixture (file not checked).
4. `desktop/src/surface.rs` / `desktop/src/main.rs` — No change expected if `Source::open` keeps its signature (files not checked).

### Pure functions & unit tests (headless, temp dirs in `crate::test_dir`)
- `png_texts(bytes, max_bytes)`: `tEXt`, `zTXt` (built with `gio::ZlibCompressor`), `iTXt` (compressed + uncompressed UTF-8), stops at `IDAT`/`IEND`, truncated input, hostile length, >64 KiB inflate cap.
- `size_for(px)`: ordering at 32, 96, 128, 129, 256, 512, 1024, 2048.
- `uri_candidates(path)`: ASCII, spaces, non-ASCII, `[`/`]`, symlink target.
- `valid(texts, uri, meta)`: exact match; reject missing `Thumb::URI`, wrong `Thumb::URI`, stale `Thumb::MTime`, mismatched `Thumb::Size`; accept absent `Thumb::Size`.
- `failed(root, uri, meta)`: valid `fail/<app>/<md5>.png` returns true; stale mtime returns false.
- `is_in_cache(root, path)`: returns true inside `root`, false outside.
- `ThumbIndex` memoisation: second lookup with unchanged `(path, mtime, size)` returns cached hit without re-reading disk; mtime change invalidates.
- Main-loop watch test (under `main_loop_guard()`): start with no thumbnail → write valid `zTXt` PNG into temp `root/normal/<md5>.png` → `on_change` emits `thumb: Some(...)` within 1 s; writing an unrelated `<md5>.png` emits nothing.
- Ignored read-only audit test `real_cache_uri_forms`: scans `~/.cache/thumbnails/*/` and prints **counts only** (never file names or URIs) per candidate URI form for spaces, non-ASCII, brackets, and `~/Desktop` symlinks / `desktop:/`.

### What only a live check shows
- Real KDE URI-hashing behaviour on this machine (`real_cache_uri_forms`).
- Live update of an icon on `normandy-desktop` when Dolphin thumbnails a file in the scratch folder, while confirming 0% idle CPU / no wakeups.
- That `gio::FileMonitor` on real `~/.cache/thumbnails` uses inotify with no hidden poll timer when some size dirs are absent.

---

## 5. Risks, Open Questions & Not Checked

### Risks
- **Hidden GLib 4 s poll on missing cache subdirs:** mitigated by watching `<root>` instead of non-existent subdirs.
- **Full-PNG reads stalling the main thread:** reading an entire `x-large`/`xx-large` PNG wastes I/O/RAM; mitigate by reading chunks sequentially from a `File` and stopping at `IDAT`.
- **Atomic rename / half-written cache files:** thumbnailers write temp files and rename to `<md5>.png`; handle `MovedIn`/`Renamed`/`ChangesDoneHint` and treat partial PNGs as a transient miss.
- **Sensitive data leak (R9):** `real_cache_uri_forms` must only log numeric totals.
- **URI mismatch (R6):** mandatory `Thumb::URI` check ensures a wrong guess is a harmless miss, never a wrong image.

### Open questions (recommended answers)
1. **Read PNG headers via `Read` up to `IDAT` vs `std::fs::read`?** *Recommended:* stream up to `IDAT` in `read_png_texts(path)`, keep pure `png_texts(&[u8])` for tests.
2. **Keep `pub fn lookup(uri, mtime)`?** *Recommended:* keep as a thin wrapper (or remove if nothing outside `source/gio.rs` calls it — check `surface.rs`/`main.rs` first).
3. **Pass `ThumbConfig` through `Source::open` now or wait for D5?** *Recommended:* keep `Source::open` unchanged for D3; add `GioSource::with_config(ThumbConfig)` for tests, and wire user config in D5.
4. **Watch `xx-large/` by default?** *Recommended:* default to `["normal", "large", "x-large"]` per plan D3, configurable via `ThumbConfig.watched_sizes`.

### Not checked
- `desktop/Cargo.toml` (exact `gtk4`/`gio`/`glib` versions and features).
- `desktop/src/surface.rs`, `desktop/src/main.rs`, `desktop/src/grid.rs`, `desktop/src/store.rs` (other callers of `thumbs::lookup`, current icon/scale wiring).
- `scratch/desktop-proto-test/compare.py` (exact zTXt test fixture).
- `scratch/desktop-proto-cosmic/ADAPTATIONS.md` and `docs/research-desktop-icon*.md`.
- Exact Rust method signatures for `gio::ZlibDecompressor` / `gio::ConverterInputStream` / `gio::MemoryInputStream` in the installed `gtk4` 0.11 crate (assumption: standard `gio` APIs are present).
- Real `~/.cache/thumbnails/` contents and KF6 `previewjob.cpp` (checked by `real_cache_uri_forms` in D3 and source read in D8).

---

**Owner, 2026-11-29: approved as drafted, with the recommended answers** (stream text chunks up to IDAT; replace `lookup`, no wrapper;
`Source::open` unchanged; watch normal / large / x-large). Code drafted by Gemini Neon, applied and tested by the main session.

---

**Status D3: built 2026-11-30** (code by Gemini Neon from this plan, applied, linted and tested by the main session). `desktop/src/thumbs.rs`
and `desktop/src/source/gio.rs` replaced (pre-D3 copies in `scratch/d3-before/`). 41 + 4 desktop tests pass, no clippy warnings in the crate.
Idle: inotify watches only; the one runtime timer is the existing one-shot coalescer, armed only by a change. **Real cache (read-only,
counts only):** 4628 thumbnails, all with Thumb::URI and Thumb::MTime; all 4604 `file://` ones match gio's own URI exactly
(`cand_exact_gio=4604`, `cand_none=0`) incl. 1449 with spaces and 111 non-ASCII; brackets are always percent-encoded. So the first
candidate suffices on this machine; the others stay as a harmless fallback. Not seen on screen yet (the desktop is not running).
