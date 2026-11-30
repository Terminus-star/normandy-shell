# Plan: the desktop-icon layer (`normandy-desktop` + the `normandy-files` KF6 helper)

Written 2026-11-21 by a planning agent that only read the code (nothing was modified). It builds on prototype B (`scratch/desktop-proto-own/`), `docs/research-desktop-icons.md` (the "base doc") and `docs/research-desktop-icon-implementations.md` (the "survey"). Nothing gets built until the owner has answered the decisions in section 4 and approved the step. The owner stops after every step.

Hard rules kept throughout:
- Never call plasmashell's `evaluateScript`.
- Never write `plasma-org.kde.plasma.desktop-appletsrc`. We only read it.
- New things are off by default.
- No code is copied from COSMIC or Plasma. COSMIC's thumbnail rules are reimplemented.
- The desktop code is Apache-2.0, like the rest of the repo (owner, 2026-11-21; see D11).
- Position lists and `[ScreenMapping]` values from the owner's appletsrc are never logged or quoted. They contain sensitive file names (base doc 1.3, 1.4, R8).

## 0. Facts the plan rests on

- **F1 Prototype B is a good base.**
  - It needs no new crates. It passed 10/10 in `scratch/desktop-proto-test/compare.py`, reported changes in about 120-140 ms and used a third of A's CPU (survey, "A/B prototypes").
  - Solid parts:
    - `watch.rs`: the pure `Coalescer` (`watch.rs:23-56`), rescan-and-diff, and rename pairs from `WATCH_MOVES` (`:97-117`).
    - `items.rs`: the desktop:/ rules `launcher_rules` (`items.rs:115-127`), `.directory` Name/Icon, `kde_fallback_names` (`:149`).
    - `grid.rs`: the pure `layout` / `drop_at` / `nearest_free` (`grid.rs:124-162`) and the atomic save.
    - The tests.
- **F2 Prototype B's weak spots, each fixed by a step below:**
  1. The thumbnail check reads only `tEXt` (`items.rs:205`) and accepts a missing `Thumb::URI` (`:184`). KDE writes `Thumb::URI` as zTXt: 399 of the 400 newest cache files (`scratch/desktop-proto-cosmic/ADAPTATIONS.md`).
  2. The thumbnail cache is not watched.
  3. Only the first gio icon name is used (`items.rs:139-144`), not the generic fallback.
  4. A folder that is missing at start is noticed only after GLib's ~4 s poll (`watch.rs:85-86`).
  5. Names containing tab or newline cannot be stored (`grid.rs:98-99`).
  6. Empty cells fill column-major (`grid.rs:141`). The comment at `:3` calls this "Plasma's default order", but Plasma's default is `arrangement=0` = Rows (base doc 1.2).
  7. The GUI is `gtk::Fixed` plus CSS tiles on the first monitor only (`gui.rs:3`, `:226-252`). It was never run.
  8. The full-screen surface takes every click.
  9. The thumbnail PNGs are re-read on every rescan.
- **F3 Click-through on a layer surface is already proven in this repo.** The launcher sets `gdk::Surface::set_input_region` to the sheet only (`launcher/src/lib.rs:497-508`, "the transparent rest of the full-screen surface is click-through"). gdk4 0.11.2 has it, and GTK 4.24 is installed. So "the surface swallows Plasma's clicks" is a decision (D6), not an unknown.
- **F4 Stacking by protocol.** Plasma's desktop is a LayerShellQt surface on `LayerBackground`, scope `desktop` (survey §1.3), so a `Layer::Bottom` surface sits above it. Two things are recalled from KWin's `layershellv1window.cpp` but were not read or run:
  - the layer-shell namespace (scope) maps to a KWin window type (`desktop` → Desktop, `dock` → Dock, ...);
  - that type decides how Show Desktop and Overview treat the surface.
  
  This is checked live (D12).
- **F5 Plasma's four folder containments** (358, 445, 447, 519) are keyed by (screen index, activity). Only 358 has a `[General]` group (32 px icons, `sortMode=-1` manual). 445, 447 and 519 run the `main.xml` defaults: 64 px, sorted by Name (base doc 1.1, 1.2, 7). So v1 needs both manual placement and sorted flow.
- **F6 Plasma's positions are already grid cells.** They are a JSON string per resolution: `[numStripes, perStripe, name, stripe, pos, ...]`, and with arrangement Rows `stripe` = row and `pos` = column (base doc 1.3; that decoding is the base doc's own and is checked live). This matches the owner's grid-with-snap decision: an import can be exact.
- **F7 Cell metrics** (`fv-FolderView.qml:721-739`, base doc 1.2):
  - width = `max(iconSize + 2·gridUnit + 2·smallSpacing, 16·(labelWidth·2+4))`, with leftover screen width spread over the columns;
  - height = `iconSize + gridUnit·textLines + 3·smallSpacing`;
  - the `iconSize` index maps to px as 0=22, 1=32, 2=48, 3=64, 4=96, 5=128, 6=256;
  - check: 358 (32 px, labelWidth 1) → 96 px cells → 13 columns at 1280 px, which matches Plasma's stored `perStripe`.
- **F8 The shared code we need is private to the launcher.** `launcher/src/view.rs` holds it inside a private `mod view` (`launcher/src/lib.rs:17`):
  - `Icons` (`:1290-1352`), `with_kde_fallbacks` (`:1355-1366`), `wrap_lines` (`:1370-1408`), `blit` (`:1908-1918`);
  - the ME1 card art `CardArt` / `CARD_NORMAL|SELECTED|HOVER` (`:618-690`), `paint_card` (`:712-722`), `look_of` (`:692`), `tile_text` (`:741`);
  - the tile layout `draw_tile` (`:1804-1828`: idle = nothing behind the icon, hover = orange card, pressed/selected = blue card).
  
  `common/src/draw.rs:25-65` already has the weak-ref `scaled_surface` cache (the icon-swap fix).
- **F9 Existing service patterns to copy:**
  - `normandy-menu` (`menu/src/main.cpp`): `Overlay` (`:34-58`), `MenuService` with Overlay layer and exclusive focus (`:65-90`), `Popup` (`:94-143`), the wait for focus before popping up (`:177-199`), and the JSON → `QMenu` builder (`:251-283`).
  - The task service's view protocol: `OpenView` → coalesced, data-less `TasksChanged` → `GetTasks` returning `aa{sv}` (`menu/README.md`, client `common/src/tasks/kde.rs:4-7`).
  - The Rust menu client `common/src/menu_client.rs` (`Router` `:187-237`, `LayerSurface::to_output` `:246-295`, `popup` `:378-393`).
  - The launcher's module pattern: guard name via `bus_own_name` (`launcher/src/lib.rs:1169-1205`), D-Bus Control (`:1231-1293`), `KeyboardMode::OnDemand` (`:173-175`).
  - The panel's per-monitor `sync_monitors` (`panel/src/lib.rs:216-`).
- **F10 KDE settings reader.** `common/src/kde_settings.rs`:
  - `parse_kconfig` (`:55-72`) is reusable for appletsrc. It does not undo KConfig escapes (`\s`, `\\`, `\n`).
  - `KdeSettings` (`:17-34`) has no `SingleClick` yet.
  - `watch` (`:148-169`) is the file-watch pattern to follow.
- **F11 Output order is not in the tree yet.** `kde_output_order_v1` does not exist anywhere. Panels plan A3 means to add it on top of the raw Wayland reader `common/src/tasks/registry.rs`. The desktop needs the same Plasma screen index (D2, D7), so this plan shares A3.
- **F12 Licence mismatch.** Every crate (`Cargo.toml:5`, `common/Cargo.toml`, `launcher/Cargo.toml`, ...), `LICENSE` and `docs/roadmap.md:5` say Apache-2.0. Resolved: the owner keeps Apache-2.0 (the earlier GPL answer was withdrawn). See D11.
- **F13 Everything needed is installed:**
  - KF6 CMake packages: KIO (KIOCore, KIOGui, KIOWidgets, KIOFileWidgets), Config, ConfigWidgets, CoreAddons, JobWidgets, Notifications, I18n, IconThemes, WindowSystem.
  - Plasma pieces: LayerShellQt, PlasmaActivities.
  - Versions: KIO 6.32.0; all LGPL-2.0-only OR LGPL-3.0-only (`pacman -Qi`).
  - KCMs: `kcm_wallpaper.so` and `kcm_kscreen.so` are installed, so we can offer "Desktop and Wallpaper" and "Display Configuration" without plasmashell.
- **F14 Where a new component plugs in:**
  - workspace `members` (`Cargo.toml:29`);
  - `normandy` control `Component` / `ALL` (`control/src/logic.rs:7-14`);
  - `systemd/` units (not installed);
  - a guard name in the `io.github.terminus_star.Normandy*Service` style.

## 1. Goal and "done"

**Goal:** replace Plasma's Folder View icons with our own Mass Effect-styled layer. It keeps Plasma's folder, settings, icons, menus and Dolphin/KIO behaviour, while plasmashell still draws the (video) wallpaper underneath.

**Done means** (observable, side by side with Plasma's desktop, checked with the live checklist in section 7):

1. **Same folder and live updates.**
   - It shows `desktop:/` (= `~/Desktop`) with the desktop:/ rules: `Name=` as label, TryExec / Hidden / NoDisplay hiding, `.directory` names and icons.
   - A file made in Dolphin, a terminal or by a download shows in under 0.5 s.
   - A rename keeps its cell.
2. **Same settings.** Icon size, label width, text lines, sort mode / descending / folders first, arrangement, alignment, locked, previews and hidden files come from the containment of (screen, current activity). Defaults match containment 358: 32 px, manual, Rows, left. The cell grid matches Plasma's cell for cell, so an icon imported from Plasma sits in the same cell.
3. **Same icons.**
   - Each icon name is `KFileItem::iconName()`, looked up with KDE's dash fallback in the `YAMIS-Citadel` chain, then the generic icon, then `unknown`.
   - KDE overlays show in the corners: link, locked, untrusted launcher, hidden.
   - Thumbnails are KDE's own: created by `KIO::PreviewJob` at icon size × 2 with KDE's plugins, and validated against the freedesktop cache including zTXt.
4. **Same right-click menu where possible.** Base doc §4.1/§4.2/§8 rows marked V and R appear in Plasma's order:
   - Open With and service menus (incl. Ark, KDE Connect, the owner's 7 service files), Cut, Copy, Paste, Rename, Move to Trash and Delete (`ShowDeleteCommand=true`), Properties;
   - Create New, Undo, our Icons submenu, Display Configuration.
   
   The D rows are replaced by our "Desktop settings…" entry.
5. **Dolphin interop.**
   - A trash, rename or paste done on our desktop can be undone from Dolphin's Edit menu, and the other way round (shared `org.kde.kio.FileUndoManager`).
   - Drag from our desktop into Dolphin, and from Dolphin onto our desktop or onto a folder icon, with KIO's Copy / Move / Link choice.
   - Ctrl+X on the desktop followed by Paste in Dolphin moves the file (`application/x-kde-cutselection`).
   - Trash and Delete follow `kiorc` confirmations.
6. **Mass Effect look.** Hover = the orange ME1 card, selection = the blue card with its `#93c4e3` hairline (the launcher tiles' art), rubber band in the same palette, labels legible on the video wallpaper. Animations follow `AnimationDurationFactor` (`common/src/anim.rs`).
7. **Safe.**
   - Off by default (`enabled = off`).
   - Turning it off closes every surface within a second.
   - Plasma's files are never written.
   - If the helper crashes, the icons stay (read-only gio list) until the helper is back.

## 2. Architecture

### 2.1 Processes

| Process | Language | Owns | Bus name |
|---|---|---|---|
| `normandy-desktop` (new `desktop/` crate: lib `normandy_desktop` + bin) | Rust GTK4 + gtk4-layer-shell | One `Layer::Bottom` surface per output, layout (grid, snap, sorted flow), drawing, hit testing, selection, rubber band, keyboard, inline rename, GTK drag source/target, Wayland clipboard, our settings and state files, read-only import from appletsrc, fallback gio listing | guard `io.github.terminus_star.NormandyDesktopService`; control `/io/github/terminus_star/NormandyDesktop/Control` |
| `normandy-files` (new second executable in the `menu/` CMake project, D3/D18) | C++/Qt6 + KF6 | `KCoreDirLister` on `desktop:/` + `KFileItem` rows (names, icon names, overlays, mime), `KIO::PreviewJob` thumbnails, `KFileItemActions`/`KNewFileMenu` menus on its own Overlay surface, KIO jobs (open, paste, drop, trash, delete, rename, link) recorded in `FileUndoManager`, `KPropertiesDialog`, `KIO::drop` | `io.github.terminus_star.NormandyFiles`, `/io/github/terminus_star/NormandyFiles`, D-Bus activatable |
| `normandy-menu` (exists) | C++/Qt6 | Unchanged. Only its Overlay / focus / JSON code is moved into shared sources both executables compile (`menu/src/overlay.{h,cpp}`, `menu/src/menujson.{h,cpp}`) | unchanged |

Why a separate `normandy-files` (D3): KIO dialogs (Properties, Open With, conflict and confirm dialogs, KNewFileMenu's name dialog) and drop menus can block or crash. Doing them inside `normandy-menu` would take every shell menu and the panel's task service down with them. The KFileItems, the menu built from them and the jobs those menu actions start must live in one process, so the whole files side goes to the new binary. Crash isolation is then complete for menus and tasks. The desktop itself survives helper crashes thanks to the gio fallback.

The helper is also the shell's general "files service". Its `PopupMenu` is the `PopupFiles` that `docs/research-context-menus.md` §15.2 planned for notifications (`flavour notification`) and later the launcher's Files mode.

### 2.2 Rust side (`desktop/src/`)

| Module | Role | From |
|---|---|---|
| `lib.rs` | `DesktopModule::start/stop` (guard name, like `LauncherModule` `launcher/src/lib.rs:1156-1229`), `export_control` (Reload, Refresh, test-only `OpenMenuFor(name) -> s`), settings watch | new |
| `main.rs` | GApplication `io.github.terminus_star.NormandyDesktop`; flags `--folder URL\|PATH`, `--state PATH`, `--backend auto\|kio\|gio`, `--headless` (keeps B's JSON-lines contract for `compare.py`) | B `main.rs` |
| `model.rs` | `Item` (name, url, local path, display, icon, generic icon, overlays, mime, flags, mtime, size, thumb) and the `Source` trait (`open(folder, opts, on_change(&[Item], &[(old,new)]))`) | B `items.rs` `Item` |
| `source/gio.rs` | Read-only fallback: B's `scan` + `watch` (Coalescer), desktop:/ rules, generic icon fallback, parent-folder watch for a missing folder | B `items.rs` + `watch.rs` |
| `source/kio.rs` | Client of `io.github.terminus_star.NormandyFiles` (`gio::DBusConnection`, the `tasks/kde.rs` pattern: in-flight + dirty flag), NameOwnerChanged → reopen or fall back | new |
| `thumbs.rs` | Reimplemented freedesktop validator (tEXt/zTXt/iTXt, URI/MTime/Size, fail markers), size choice, cache index memoised by (path, mtime), cache-dir watch | new (B's `png_texts` extended) |
| `settings.rs` | `DesktopSettings` (Plasma key names and encodings), load `desktop.conf`, merge with the containment, watch | new |
| `plasma.rs` | Pure read-only appletsrc parsing: folder containments by (screen, activity), `[General]` with `main.xml` defaults, positions JSON → cells, KConfig unescape. The only I/O is `read_to_string` | new |
| `store.rs` | `Positions` per profile (activity, screen index), percent-encoded keys, atomic save; computed placements never written | B `grid.rs` `Positions` |
| `grid.rs` | `Grid`, `CellMetrics` (F7 formula), `layout_manual`, `layout_sorted`, `drop_at`, fill order from arrangement/alignment | B `grid.rs` |
| `view.rs` | Cairo drawing of cells, labels, overlays, rubber band, drop highlight (`common::me_art`, `common::icons`) | new |
| `input.rs` | Pure input state machine (press, release, double/single click, drag threshold, rubber band, keys → `Command`) | new |
| `surface.rs` | Per-output window + `DrawingArea` + `gtk::Overlay` for the rename `gtk::Entry`, input region, keyboard mode | B `gui.rs` (rewritten) |
| `ops.rs` | Commands → helper calls; clipboard (gdk `ContentProvider` union); DnD source/target | new |
| `menu.rs` | Extras JSON (Icons submenu, settings entries) and the `MenuActivated` dispatch | new |

The shared parts move to `common/`:
- `common/src/me_art.rs`: card art and paint, Paint/Stop/Warp, colours;
- `common/src/icons.rs`: `Icons`, `with_kde_fallbacks`, a new name chain;
- `common/src/text.rs` or `draw.rs`: `wrap_lines` plus KDE-style break points;
- `common/src/files/mod.rs`: the `NormandyFiles` row parse and client, so other parts can reuse it;
- `common/src/output_order.rs`: shared with panels A3.

### 2.3 `io.github.terminus_star.NormandyFiles` D-Bus interface (session bus)

Listing follows the task service's pattern: views, `aa{sv}` rows, and changed signals that carry no data and are coalesced to 50 ms.

| Member | Signature | Meaning |
|---|---|---|
| method `OpenFolder` | `(s view_id, s url, a{sv} options)` | `KCoreDirLister` (autoUpdate) on `url` (`desktop:/` by default). Options: `show_hidden` b, `previews` b, `preview_plugins` as (empty = `PreviewJob::defaultPlugins()`), `thumb_px` i (icon px × 2 × output scale), `sort_mode` i (-1 manual or a KDirModel column), `sort_desc` b, `dirs_first` b, `filter_mode` i, `filter_pattern` s, `filter_mimes` as. Re-opening replaces the view. |
| method `SetOptions` | `(s view_id, a{sv} options)` | Change options without re-listing where possible (previews, thumb size, sort). |
| method `CloseFolder` | `(s view_id)` | |
| method `GetItems` | `(s view_id) -> aa{sv}` | Rows in sort order (when `sort_mode >= 0`; natural sort with `QCollator`, as `KDirSortFilterProxyModel`). |
| signal `ItemsChanged` | `(s view_id)` | Coalesced; call `GetItems`. |
| signal `Renamed` | `(s view_id, a(ss) old_new_names)` | From `KCoreDirLister::refreshItems` pairs. Sent before the `ItemsChanged` that shows the result, so the store moves the cell along. |
| signal `FolderError` | `(s view_id, s message)` | The URL cannot be listed. |
| method `Open` | `(s view_id, as urls, s activation_token)` | `KIO::OpenUrlJob(item.targetUrl())`, `setRunExecutables(true)`, executables-ask rule exactly as `fv-foldermodel.cpp:848-854`, `setStartupId(token)`. |
| method `PopupMenu` | `(s request_id, s view_id, as urls, i x, i y, s output, s extras_json, a{sv} context)` | Empty `urls` = the folder menu (base doc §4.1 rows 1-5); otherwise the icon menu (§4.2). Shown on the helper's own Overlay surface (normandy-menu's mechanism). `extras_json` = `{"view":[items], "end":[items]}` in normandy-menu's `items_json` schema (`menu/README.md`). `context`: `clipboard_urls` as, `clipboard_cut` b (the Rust side read them while it had focus), `trash_link` b. |
| signal `MenuActivated` | `(s request_id, s item_id)` | Entries only the caller can do: `rename`, `cut`, `copy`, `select-all`, and every extras id. |
| signal `MenuClosed` | `(s request_id)` | Always sent, after `MenuActivated` (same contract as normandy-menu's `Closed`). |
| method `Paste` | `(s view_id, as urls, b cut, s dest_url) -> s job_id` | `QMimeData` from the URLs + `x-kde-cutselection`, then `KIO::paste` (`PasteJob`, recorded for undo). |
| method `Drop` | `(s view_id, as urls, s dest_url, i x, i y, s output, u modifiers, u actions) -> s job_id` | Synthetic `QDropEvent` + `KIO::drop` on the Overlay surface, so KIO shows its own Copy/Move/Link menu and runs DnD plugins (D14). |
| methods `Trash`, `Delete` | `(s view_id, as urls) -> s job_id` | `KIO::DeleteOrTrashJob(..., DefaultConfirmation)` (`kiorc` confirmations apply). |
| method `EmptyTrash` | `() -> s job_id` | |
| method `Rename` | `(s view_id, s url, s new_name) -> s job_id` | `KIO::moveAs` on the `desktop:/` URL (the desktop worker rewrites `Name=` for launchers), `FileUndoManager::recordJob(Rename)`. |
| method `Properties` | `(as urls)` | `KPropertiesDialog::showDialog`. |
| method `Undo` / `GetUndo` | `()` / `() -> (b available, s text)` | `FileUndoManager::self()->undo()`. |
| signal `UndoChanged` | `(b available, s text)` | From `undoAvailable` / `undoTextChanged`. |
| method `Refresh` | `(s view_id)` | `KCoreDirLister::updateDirectory`. |
| signal `ItemsCreated` | `(s job_id, s view_id, as urls)` | From CopyJob / PasteJob / DropJob item-created signals, so Rust places new items at the drop cell (Plasma's `m_dropTargetPositions`). |
| signal `JobFinished` | `(s job_id, i error, s message)` | Errors are also shown through the UI delegate chosen in D16. |
| method `Version` | `() -> s` | Protocol version, checked by the client. |

Row keys of `GetItems`:
- strings: `name` (the file name in the folder: the position key), `url` (`desktop:/…`), `local_url` (`mostLocalUrl`, `file://…`, used for DnD and clipboard), `display` (`KFileItem::text()`), `icon` (`KFileItem::iconName()`; may be an absolute path), `generic_icon` (the MIME generic icon), `mime`, `link_target`, `thumb`;
- string list: `overlays` (`KFileItem::overlays()`);
- flags: `is_dir`, `is_link`, `is_hidden`, `is_desktop_file`, `can_rename`, `can_trash`, `can_delete` (from `KFileItemListProperties`);
- numbers: `mtime` x, `size` t, `order` i.

`thumb` is a PNG path, or `""` until the preview exists. The helper writes each preview it receives once to `$XDG_RUNTIME_DIR/normandy-files/thumbs/<sha1(url, mtime, px)>.png`, the way the task service writes `icon_path` files (`menu/README.md`), and deletes them on `CloseFolder`. No cache-path guessing is shared across processes. D17 has the alternative.

### 2.4 How prototype B's gio backend relates: both, gio as read-only fallback

- `source/gio.rs` (B's code, improved) is the first backend to land, so steps D1-D7 run with no C++ at all. It stays as:
  - (a) the fallback when `normandy-files` is not on the bus or crashed;
  - (b) the backend for `--headless` / `compare.py`;
  - (c) the instant first paint at start-up, before the helper answers.
- `backend = auto` (default) uses kio as soon as `Version` answers, and gio otherwise.
- **The gio backend is read-only.** Rust never creates, renames, moves or deletes anything in the desktop folder. Every write goes through KIO on `desktop:/` URLs (base doc R5). In gio mode the menu offers Open (`gio::AppInfo::launch_default_for_uri`) and "Desktop settings…" only; file actions are greyed out with "file service not running" (D19).
- The reimplemented thumbnail validator (`thumbs.rs`) is used by the gio backend and for the first paint. In kio mode the helper's `thumb` wins.

### 2.5 Config and state files (ours; Plasma's are read only)

`~/.config/normandy-shell/desktop.conf`, KConfig-style (`kde_settings::parse_kconfig`), live-reloaded, written only by the owner or by our menu:

| Group / key | Default | Meaning |
|---|---|---|
| `[General] enabled` | `off` | `off` = no surfaces. `test` = surfaces on, but folder forced to `test_folder`, state in `scratch/desktop-live/` (never `~/Desktop`). `on` = real desktop. |
| `[General] test_folder` | empty | used with `enabled = test` |
| `[General] folder` | `desktop:/` | Plasma's `url` |
| `[General] backend` | `auto` | `auto` \| `kio` \| `gio` |
| `[General] empty_space` | `plasma` | D6: `plasma` = input region only over icons (clicks on empty space reach plasmashell); `ours` = the whole surface (our rubber band, empty-space menu, drops anywhere) |
| `[General] screens` | `primary` | D2: `primary` (Plasma screen 0) \| `all` |
| `[General] namespace` | `normandy-desktop` | D12, set from the live test (`normandy-desktop` or `desktop`) |
| `[General] snap` | `on` | the owner's optional snap (`off` = fractional cells) |
| `[General] follow_plasma` | `on` | keys missing below are taken from the matching containment (D1) |
| `[Look] labels` | `me1` | D13: `me1` \| `plasma` (white + shadow) |
| `[Icons] iconSize, labelWidth, textLines, sortMode, sortDesc, sortDirsFirst, arrangement, alignment, locked, previews, previewPlugins, showHiddenFiles, renameInline, toolTips` | absent = from the containment, else `main.xml` defaults | Plasma's key names and encodings (base doc 1.2), so import = copy. Our Icons submenu writes here. |

`~/.config/normandy-shell/desktop-state.conf`, written only by the program (atomic temp + rename):
- `[Positions][<activity uuid>][<screen index>]` with `<percent-encoded file name>=<col>,<row>`. Percent-encoding covers `%`, `=`, `[`, `]`, `#`, control characters and edge spaces, which fixes tab and newline names (F2.5) and keeps `parse_kconfig` usable.
- `[Import] done=<containment ids>`: the one-time Plasma import ran (D1).

appletsrc is read (read-only) at start and when it changes, and only for containment keys we do not have ourselves. Positions are read once, at import. This reconciles with panels plan rule "appletsrc is never read at run time": the desktop reads more, but only for the D1 fallback, and the owner can switch that off with `follow_plasma = off`.

## 3. Steps (stop after each; sizes S < 1 day, M = a few days, L = a week or more)

Order: D1 → **D2 (live)** → D3 → D4 → D5 → D6 → D7 → D8 → D9 → D10 → D11 → D12 → D13. A3 of the panels plan (output order) is needed by D12 at the latest. If it is not done by then, D12 does it in `common/` exactly as A3 describes, and A3 reuses it.

| Step | Size | What |
|---|---|---|
| D1 | M | Promote B into the `desktop/` crate (gio backend, store, grid; fixes F2.3-F2.6); headless contract and `compare.py` kept |
| D2 | M | Surfaces per output + **live stacking / click / focus check** against a test folder |
| D3 | M | Reimplemented thumbnail validation + cache watch + URI-form check of the real cache |
| D4 | M | Extract the shared art and icons from the launcher into `common/` (pixel-identical launcher) |
| D5 | M/L | Settings: `desktop.conf`, read-only appletsrc import, Plasma cell metrics, sorted flow, fill order |
| D6 | M | ME1 drawing of cells, labels, overlays, rubber band; render tests |
| D7 | L | Input: selection, single/double click, keyboard, drag-move with snap, rubber band, inline rename UI |
| D8 | M | `normandy-files` skeleton: shared overlay sources, listing + thumbnails; `source/kio.rs` |
| D9 | L | Menus: icon menu + empty-space menu through `PopupMenu` (KFileItemActions, KNewFileMenu) |
| D10 | L | File operations + Dolphin interop: open, trash, delete, rename, undo, clipboard, paste, properties |
| D11 | M | Drag and drop with Dolphin (out: uri-list; in: `KIO::drop`) |
| D12 | M | Screens and activities: Plasma screen index, per-(activity, screen) profiles, current activity, hot-plug |
| D13 | S | Switch-over: control/systemd integration, docs, the full live checklist |
| D14 | M | (owner 2026-11-29) The desktop as a `normandy-host` module too (standalone binary kept), sharing one GTK base and D4's per-process `Icons` with the HUD and panel; memory measured before and after (PSS of both setups) |

### D1 — Promote prototype B into a workspace crate (M)

**Files**
- `desktop/Cargo.toml`: lib `normandy_desktop` + bin `normandy-desktop`, `license = "Apache-2.0"` (as every crate), deps gtk4 0.11 (`v4_8`), glib, gdk-pixbuf, gtk4-layer-shell 0.8, normandy-common. No new crates.
- `Cargo.toml:29`: add `"desktop"` to `members`.
- `desktop/src/{lib.rs, main.rs, model.rs, source/mod.rs, source/gio.rs, store.rs, grid.rs}` (Apache-2.0 like the repo; no per-file headers, as the other crates).

**Changes from B**
- `source/gio.rs` (from `items.rs` + `watch.rs`):
  - keep the whole gio icon-name list: `ThemedIcon::names()` including `text-x-generic`-style generics; `Item.icon` becomes `icons: Vec<String>` ending in `unknown`;
  - when the folder is missing, also monitor its parent folder, and switch to the folder monitor on `Created` (noticed within the 120 ms quiet window instead of ~4 s);
  - thumbnails stay as in B until D3, behind `thumbs::lookup`.
- `store.rs`: `Positions` with percent-encoded keys and profiles (`ProfileKey { activity: String, screen: u32 }`). Single profile `("", 0)` until D12.
- `grid.rs`: B's pure functions; `FillOrder { arrangement: Rows|Columns, rtl: bool }` added to `layout` with default Rows/LTR (fixes F2.6).
- `lib.rs`: `DesktopModule` with the guard name `io.github.terminus_star.NormandyDesktopService`, `on_refused`, `stop` (the launcher's shape). No surfaces yet in this step.
- `main.rs`: `--headless` JSON lines exactly as B (`t_ms`, `items[name, path, icon, thumb]`), so `scratch/desktop-proto-test/compare.py B target/release/normandy-desktop` runs unchanged.

**Tests (headless)**
- All of B's tests move over.
- New:
  - `percent_encoded_names_round_trip` (tab, newline, `=`, `%`, `[`, `]`, `#`, leading space);
  - `missing_folder_is_noticed_fast` (main-loop test like `watch.rs:196-222`: folder made after start → line within 1 s);
  - `generic_icon_is_in_the_chain` (`foo.unknownext` → … `text-x-generic`/`unknown`);
  - `rows_fill_order` (Rows: (0,0),(1,0),(2,0)…; Columns: B's order; RTL mirrored).
- `compare.py` 10/10, plus three new scenarios in `scratch/desktop-proto-test/compare.py`: a late-created folder, a tab/newline file name, and a zTXt thumbnail fixture (the expected `thumb` only from D3 on).

### D2 — Surfaces per output and the live stacking / click check (M, early on purpose)

**Files**
- `desktop/src/surface.rs`: one `gtk::Window` per GDK monitor with a connector (B's `sync_monitors` logic, `gui.rs:122-175`, kept but made to handle monitors whose connector appears later). Settings: `init_layer_shell`, `Layer::Bottom`, all 4 anchors, `exclusive_zone 0`, `KeyboardMode::OnDemand`, namespace from config. The child is a `gtk::Overlay` holding a `DrawingArea`.
- `desktop/src/view.rs` (placeholder look: the icon via `common`-free GTK lookup + a white label with shadow; B's constants 96×104, 48 px).
- `desktop/src/input.rs` (minimal: press/drag/release to move a cell with snap; logs every press, key and focus change to stderr).
- `desktop/src/lib.rs` (load `enabled` from `desktop.conf`; `test` mode only in this step).
- `scratch/desktop-live/run-live.sh` (builds, makes `scratch/desktop-live/testdir` with sample files if missing, runs with `--folder scratch/desktop-live/testdir --state scratch/desktop-live/state.conf`, prints how to stop: Ctrl+C or `pkill -x normandy-deskto`).

**Input region:** `surface.set_input_region` = union of the icon cell rects (the launcher's call, `launcher/src/lib.rs:497-508`), updated after every layout. A second run flag `--empty-space ours` sets the whole surface instead.

**The live check (owner runs; results go into `docs/learning-notes.md` and §7 of this plan):**
1. Icons draw above Plasma's wallpaper and Plasma's own icons, and below normal windows.
2. Panels, the launcher and normandy-menu stay above.
3. A fullscreen video covers the layer.
4. Region mode:
   - a click on our icon reaches us (log);
   - a right-click on empty space opens Plasma's desktop menu;
   - a left-drag on empty space draws Plasma's rubber band (proof that the clicks pass through).
5. Whole-surface mode: empty-space clicks reach us and Plasma's menu does not appear.
6. Focus: clicking an icon gives us the keyboard (arrow keys logged); clicking a window takes it away (focus-out logged). Ctrl+C after clicking an icon reaches us.
7. Show Desktop (Meta+D) and Overview (Meta+W) with namespace `normandy-desktop`, then again with `desktop` (F4). Record whether our layer stays visible and clickable in each case and whether Alt+Tab lists it.
8. Our area follows `exclusive_zone 0`: it stops at the top bar if one reserves space, and we record where the bottom edge is with the dodge panel.
9. Dragging an icon moves it, and it snaps on release.
10. Hot-plug a monitor: a surface appears or goes within a second.

**Tests:** a pure `input_region_rects(cells, mode)` unit test. No automated GUI test: the live check is the test.

**Stop:** the owner reviews the notes. D6 (empty space) and D12 (namespace) are decided from them.

**Live check done 2026-11-22 (owner at the machine, `scratch/desktop-live/run-d2.sh`, scratch folder only):** on eDP-1
(1280x800) the surface drew a 13x7 grid (Plasma's 13 columns) above Plasma's icons and below windows and panels; clicks
on our icons reached the layer (logged per item and cell) while empty-space right-clicks still opened Plasma's own
menu (input region = icon cells works); no keyboard focus was stolen and clicking a window gave the keys back; not in
Alt+Tab; Overview fine; Show Desktop (Meta+D) shows it. So D12's namespace stays `normandy-desktop`. SIGTERM stops it
cleanly and nothing is left running. Not checked: a second screen, drag (no drag code yet). Our icons give no visual
feedback yet: hover/selection come in D6/D7. Design reference for D6: an older look brief (2026-11-09,
`scratch/desktop-design/`: 84x90 items, 48 px icon, Slider 11 px two-line labels, chamfered hover outline) written for
free placement on Hyprland; use its look, not its placement or menus.

### D3 — Thumbnails: reimplemented validation and cache watching (M)

**Files:** `desktop/src/thumbs.rs` (Apache-2.0; comment: "written from the freedesktop thumbnail spec; zTXt finding from prototype A, no COSMIC code"), `source/gio.rs` (use it), `compare.py` (expect `thumb` for the zTXt fixture).

**Key functions**
- `png_texts(bytes) -> Vec<(String, String)>`: tEXt, zTXt (method 0, inflated with `gio::ZlibDecompressor::new(ZlibCompressorFormat::Zlib)` through `gio::ConverterInputStream`), iTXt (compressed flag honoured, UTF-8). It stops at IDAT/IEND and is bounded (no inflate over 64 KiB per chunk).
- `uri_candidates(path) -> Vec<String>`: `gio::File::uri()` (spec escaping), the same with `[`/`]` encoded, and the canonicalised path variant. The real cache check below picks the order.
- `thumb_name(uri)`: md5 hex + `.png`.
- `size_for(px) -> [&str]`: the smallest size of `normal` 128 / `large` 256 / `x-large` 512 / `xx-large` 1024 that covers px, then the bigger ones, then the smaller ones.
- `valid(png, uri, meta)`:
  - `Thumb::URI` present and equal (required, a fix over B);
  - `Thumb::MTime` equal to the mtime in seconds (required);
  - `Thumb::Size` equal when present.
- `failed(uri, meta)`: a valid `fail/<any app>/<md5>.png` means "do not wait for this one".
- A file already inside the cache dir is its own thumbnail.
- `ThumbIndex`: memoised by (path, mtime, size) (fixes F2.9). It watches `normal/`, `large/`, `x-large/` with `FileMonitor` and maps md5 names to the items waiting on them. A new or changed file revalidates only that item and pokes the Coalescer.

**Tests (headless)**
- Fixtures built in the test: tEXt, zTXt via `gio::ZlibCompressor`, iTXt compressed and uncompressed.
- Rejection cases: stale MTime, Size mismatch, wrong URI, missing URI, a PNG cut short or with a hostile chunk length.
- A fail marker, and the size order.
- A main-loop test: a thumbnail written into a temp `XDG_CACHE_HOME` after start → the item gets `thumb` within 1 s.

**Ignored test `real_cache_uri_forms`** (read-only, counts only, never prints a name or URI): over `~/.cache/thumbnails/*/`, it counts how many files' `Thumb::URI` match each candidate form for paths with spaces, non-ASCII or brackets, and whether any `desktop:/` or symlink-target URIs exist for files in `~/Desktop`. This answers which URI form KDE hashes for desktop items. The result fixes the order of `uri_candidates`.

### D4 — Shared art and icons into `common/` (M)

**Files**
- `common/src/me_art.rs`: moves from `launcher/src/view.rs`: `Rgb` consts used by cards, `Stop`, `Ramp`, `Paint`, `set_paint`, `svg_path`/`trace`, `fill_shape`, `stroke_shape`, `Warp`, `Aff`, `warp_aff`, `CardArt` + `CARD_*`, `Look`, `look_of`, `card_u`, `paint_card`, `card_art`, `card_text`, `tile_text` (`view.rs:54-75`, `247-360`, `384-460`, `618-746`).
- `common/src/icons.rs`: `Icons` (`view.rs:1290-1352`), `with_kde_fallbacks` (`:1355-1366`), plus a new `Icons::chain(names: &[String], px)` that tries each name with the KDE dash fallback, then the generic name, then `unknown`. Absolute paths load as files. This is also panels plan A1's `icons.rs`: one module, not two.
- `common/src/draw.rs`: add `wrap_lines` (`view.rs:1370-1408`) and `blit` (`:1908-1918`). New `break_points(text)`, KDE `KStringHandler::preProcessWrap`-like: allow breaks after `.`, `_`, `-`, `/` and camel-case humps, so long file names wrap as Plasma's do. It is our own function written from the described behaviour, not ported code.
- `launcher/src/view.rs`: `use normandy_common::{me_art::*, icons::*}`; no behaviour change.
- `common/src/lib.rs`: new `pub mod`s.
- **Owner, 2026-11-29: one `Icons` per process.** `common::icons` hands out one shared instance per process (a thread-local `Rc`), so
  every module running in the same process (launcher, desktop, panel, HUD) shares one decoded-icon cache instead of each keeping its own.
  Separate processes still share the icon files and theme index through the page cache (nothing to do for that).

**Tests**
- The launcher's existing tests stay green.
- The launcher's ignored render tests are run before and after the move, and the PNGs are compared byte for byte (any difference fails the step).
- New headless tests: `icons_chain_order` (KDE-cut names before the generic one; `unknown` last), `break_points` table.
- Licence: `common/` stays as it is decided in D11; this is our own code.

**Status D4: built 2026-11-30** (desktop agent). Moved verbatim (only made `pub`):
- `common/src/me_art.rs`: `hex`, `TEXT_*`, `Stop`/`stop`/`Ramp`/`Paint`, `set_paint`, `svg_path`/`trace`, `fill_shape`, `stroke_shape`, `Aff`, `Warp`, `warp_aff`, `CardArt` + `CARD_NORMAL|SELECTED|HOVER`, `Look` (+ `Look::of(pressed, hovered, selected)`), `card_u(w, h)`, `paint_card(cr, x, y, w, h, art, u)`, `card_art`, `card_text`, `tile_text`. Not moved (they need the launcher's `Backing`/`Geo`): `ground_shape`, `fill_piece`, the frame, buttons, tabs. The launcher keeps three one-line wrappers that take its `Rect`/`State` (`look_of`, `card_u`, `paint_card`).
- `common/src/icons.rs`: `Icons` (now with `&self` `reload`, so the shared `Rc` can be reloaded; its former private helpers `named`, `pixbuf_of`, `load`, `resolved_path`, `named_for_test`, `parts_for_test` are `pub`), `icon_device_px`, `with_kde_fallbacks`, `kde_fallback_names`, `chain_candidates`, new `Icons::chain(&[String], px)`, new `icons::shared(theme) -> Rc<Icons>` (thread-local, one per process; a different theme name reloads it). The launcher's `Running.icons` is that shared `Rc`; its two `Entry`/`IconWant` methods (`pixbuf`, `decode`) are the launcher's trait `view::IconsExt`. `defer` stays on `Icons` but only `pixbuf_of` honours it, so `chain` and `named` are never deferred (a desktop in the same process is not affected by the launcher's opening).
- `common/src/draw.rs`: `wrap_lines`, `blit(cr, pixbuf, x, y, w, h, scale)`, new `break_points(text)` and `wrap_name(...)` (wrap_lines plus breaks after `. _ - /` and at camel-case humps, written from the described behaviour). `launcher/src/view.rs` re-exports `wrap_lines`, `Icons`, `icon_device_px`.
- `desktop/src/model.rs` re-exports `kde_fallback_names` from `common::icons` (no copy).

**Tests D4:** the launcher's 14 ignored render tests (each in its own process: GTK must init on the main thread, and `--test-threads=1` is not enough with this libtest) written to `scratch/` before and after the move and compared with `diff -r` over 108 PNGs: **identical**; the baseline was run twice first and is deterministic. Script `scratch/desktop-agent/render-snapshot.sh LABEL`. New unit tests: `icons_chain_order`, `kde_fallbacks_cut_dash_parts`, `look_priority`, `idle_tile_text_is_the_plate_colour`, `card_u_is_capped_on_narrow_cards`, `break_points_table`, `wrap_name_breaks_long_names_at_hints`, `wrap_lines_is_unchanged`. All common / launcher / desktop tests pass; no new clippy finding (the old ones in these crates remain). **Later merge note:** `panel/src/icons.rs` is untouched (not ours); when the panel is moved onto `common::icons` it should use `icons::shared`.

### D5 — Settings, read-only Plasma import, cell metrics, sorted flow (M/L)

**Files:** `desktop/src/{settings.rs, plasma.rs, grid.rs}`, `common/src/kde_settings.rs`, `desktop/README.md` (keys table).

**`common/src/kde_settings.rs`**
- add `single_click: bool` (`[KDE] SingleClick`, default false) and `double_click_ms` (`[KDE] DoubleClickInterval`, default 400) to `KdeSettings` (`:17-34`, `load` `:105-145`);
- add `pub fn unescape_value(&str) -> String` (KConfig `\s \t \n \r \\ \;` and `\,`);
- unit-test both.

**`plasma.rs` (pure)**
- `containments(text) -> Vec<FolderContainment { id, screen, activity, general: HashMap }>`: only `plugin=org.kde.plasma.folder`, group `Containments][<id>][General`.
- `General` defaults from `main.xml` (base doc 1.2): iconSize 3, sortMode 0, arrangement 0, alignment 0, labelWidth 1, textLines 2, sortDirsFirst true, previews true, locked false, showHiddenFiles false, renameInline true, toolTips false.
- `parse_positions(json) -> HashMap<resolution, PlasmaGrid { stripes, per_stripe, items: Vec<(name, stripe, pos)> }>`: a hand-written parser for one JSON object of string arrays (no serde, as `menu_client.rs:13`), robust to junk.
- `to_cells(&PlasmaGrid, arrangement) -> Vec<(file name, col, row)>`: `desktop:/` prefix stripped, percent-decoded.
- The only I/O is `std::fs::read_to_string`. No write function exists.

**Import rule (D1, runs once per containment, recorded in `[Import] done`)**
- Choose the entry for the current `WxH` of that screen, else `lastResolution`, else the one with the nearest `per_stripe`.
- Drop names that have no file in the folder now (base doc 1.3 stale data).
- Write the result into our profile.
- Log counts only.

**`grid.rs`**
- `CellMetrics::plasma(icon_px, label_width, text_lines, grid_unit, small_spacing, avail_w)` implementing F7, with leftover width spread over the columns.
- `grid_unit` from Pango metrics of the KDE font (`KdeSettings.font_family`/`font_pt`, ascent + descent rounded like Kirigami), `small_spacing = 4`.
- `layout_sorted(order, grid, fill)` for `sortMode >= 0`: no stored positions; a drag on a sorted, unlocked desktop switches `sortMode = -1` in our `desktop.conf` (Plasma's `setUnsortedModeOnDrop`).
- `locked` disables drag-move.

**Settings merge:** `DesktopSettings::resolve(ours, containment(screen, activity), defaults)`. The containment is chosen by (Plasma screen index, current activity) from D12; until then (0, activity of 358).

**Tests**
- A synthetic appletsrc fixture (invented file names; the owner's file is never used in tests): four containments, defaults for the groupless ones, escaped values, positions for two resolutions with stale names.
- Metrics: 32 px / labelWidth 1 / a 10 pt font → 96 px wide and 13 columns at 1280. 64 px defaults → the width that 447 uses.
- `layout_sorted` with dirs first and descending; `to_cells` for Rows and Columns; import idempotence (`done` honoured).
- A source-level guard test (`plasma_rs_has_no_write_path`) that greps `plasma.rs` for `write`/`OpenOptions`/`rename`.

**Status D5: built 2026-11-30** (desktop agent).
- `common/src/kde_settings.rs`: `single_click`, `double_click_ms` (`[KDE] SingleClick`, `DoubleClickInterval`), `unescape_value`.
- `desktop/src/plasma.rs` (new, pure, read-only): `containments`, `containment_for(screen, activity)`, `parse_positions` (hand-written reader for the object of string arrays; junk keeps what was read), `to_cells` (Rows/Columns, `desktop:/` stripped, percent-decoded), `pick_grid` (current resolution, then `lastResolution`, then nearest `perStripe`), `import` (stale names dropped). `read_appletsrc` is the only I/O and only reads.
- `desktop/src/settings.rs` (new): `desktop.conf` parsing (`General`, `Look`, `Icons`), `resolve` = ours over the containment (only with `follow_plasma`) over `main.xml` defaults, `ICON_SIZES`, `watch` (desktop.conf + appletsrc, a file monitor as `kde_settings::watch`).
- `desktop/src/grid.rs`: `CellMetrics::plasma` (the exact `FolderView.qml` formula, read from the installed QML `/usr/share/plasma/plasmoids/org.kde.desktopcontainment/contents/ui/FolderView.qml:712-750`), `natural_cmp`, `sort_order` (Name/Size/Modified/Type, descending, folders first), `layout_sorted`.
- `desktop/src/store.rs`: `[Import] done=` (`is_imported`, `mark_imported`). `desktop/src/model.rs`: `Item` gained `is_dir`, `is_link`, `is_hidden`, `size`, `mtime`, `overlays` (the gio backend fills them; D8 fills `overlays` from KIO). `desktop/README.md`: the keys table.
- **Finding (differs from the plan text):** Plasma spreads the leftover width over the columns (`calcExtraSpacing`), so 358's cells at 1280 px are 98 px wide, not 96 (the 96 is the minimum); still 13 columns, matching the stored `perStripe`. 64 px icons: 108 minimum, 116 at 1280 (11 columns). The same spreading applies to the height.
- **Not done in D5 (assumptions):** the surface still draws with the D2 placeholder metrics and does not read `desktop.conf` yet: wiring `CellMetrics`, `settings`, the one-time import and `sort_order` into `surface.rs` happens in D6/D7 where the surface is rewritten. `gridUnit` is an argument of `CellMetrics::plasma`; measuring it from Pango is part of that wiring. The gio backend lists no hidden files whatever `showHiddenFiles` says (the KIO backend honours it).
- **Tests:** plasma 7 (fixture with invented names: 4 containments + a panel, positions for two resolutions with a stale name and an escaped one, junk, resolution pick, import idempotence, `plasma_rs_has_no_write_path`), settings 4, grid 4 new (`plasma_cells_match_the_measured_numbers`, natural order, sorted flow, sorted layout), store 1, kde_settings 2. All pass; clippy has nothing in `desktop/`. `source::gio::tests::the_monitor_coalesces_a_real_burst` is timing-sensitive: it failed once while other agents were building and passed on every re-run.

### D6 — ME1 drawing (M)

**Files:** `desktop/src/view.rs`.

**`draw_cell(cr, metrics, item, state, icons, scale)`**
- Idle: nothing behind the icon (the launcher tile rule, `view.rs:1806-1811`). Hover: `CARD_HOVER`. Selected: `CARD_SELECTED`. Pressed: selected. All through `me_art::paint_card` on the cell rect inset.
- Icon: `thumb` (scaled to fit, aspect kept) or `icons.chain(...)` at `icon_px × scale`, through `draw::blit` (weak-ref surface cache).
- Opacity 0.6 when `is_hidden`.
- Overlays: up to 4 in the corners in `KFileItem::overlays()` order. Assumed KIconUtils order and size bands (bottom-right, bottom-left, top-left, top-right; size ≈ icon/2 clamped to 8/16/22/32); D8 checks this against `kiconutils.cpp`, which is not yet read (R11).
- Label:
  - `wrap_lines` + `break_points` over `textLines` lines, centred, italic for links;
  - colour `tile_text(look)` with a 1 px dark shadow (`labels = me1`), or white with a shadow (`plasma`);
  - the font from `KdeSettings`.
- `draw_rubber_band(rect)`: `#93c4e3` hairline + `CARD_SEL_BODY` at low alpha.
- `draw_drop_target(cell)`: the hover card.
- Redraw only dirty cells; one `DrawingArea` per output.

**Tests:** ignored render tests writing PNGs to `scratch/desktop-render/` for:
- 32 px and 64 px, scales 1 and 2;
- all states;
- a 3-line overflow, a thumbnail, overlays, a hidden item, a link, a rubber band;
- both label styles.

Headless: `label_lines_fit_cell` and `overlay_rects`.

**Status D6: built 2026-11-30** (desktop agent). `desktop/src/view.rs`: `FRect`, `CellLook`, `CellState`; pure `icon_rect`, `label_rect`, `overlay_rects` (corners bottom right, bottom left, top left, top right; size bands 8/16/22/32 = the largest at most half the icon; **still the assumed KIconUtils rule, R11: D8 was meant to read `kiconutils.cpp` and is blocked, see below**), `label_lines` (`common::draw::wrap_name`); cairo `draw_cell` (idle = nothing behind, hover = `CARD_HOVER`, selected/pressed = `CARD_SELECTED` through `me_art::paint_card` on the cell inset 2 px; the icon = thumbnail then the item's names through the shared `Icons::chain`, aspect kept; overlays; 0.6 alpha for hidden items; label in `tile_text(look)` for `labels = me1` or white for `plasma`, with a 1 px shadow), `draw_rubber_band` (#93c4e3 hairline + `CARD_SEL_BODY` blue at 0.25), `draw_drop_target` (the hover card). Tests: `the_icon_and_label_fit_inside_the_plasma_cell`, `label_lines_fit_cell`, `overlay_rects`, `rect_helpers`, and the ignored `render_cells` (writes `scratch/desktop-render/cells-{32-x1-me1,64-x2-me1,32-x2-plasma}.png`; checked by eye: cards, overlays, hidden dimming, the wrapped overflow label and the band all draw). **Not done:** italic for links (`draw::draw_text` has no italic) and "redraw only dirty cells" (the whole area is redrawn; ~15 cells, R12 not measured).

### D7 — Input: selection, clicks, keyboard, drag-move, rubber band, inline rename UI (L)

**Files:** `desktop/src/{input.rs, surface.rs, lib.rs}`.

**`input.rs` (pure)**
- `State { selection: BTreeSet<usize>, anchor, hover, press, drag, band }`.
- `fn on_press/on_motion/on_release/on_key(...) -> Vec<Command>`.
- Commands: `Open(urls)`, `Menu{urls, at}`, `Move{name, cell}`, `Rename(name)`, `Trash`, `Delete`, `Copy`, `Cut`, `Paste{cell}`, `Undo`, `Properties`, `SelectAll`, `Refresh`.
- Rules:
  - single or double click from `KdeSettings.single_click` (D8);
  - Ctrl toggles; Shift selects a range in grid order;
  - a drag threshold, then drag-move (positions; `drop_at` with snap) unless `locked`;
  - the rubber band only in `empty_space = ours`;
  - `renameInline`: a click on the label of an already selected item in double-click mode starts rename (base doc 1.2);
  - keys: arrows (move selection in the grid), Home/End, Enter, F2, Delete, Shift+Delete, Ctrl+A/C/X/V/Z, Alt+Return, F5, Esc;
  - focus-out clears hover and keeps the selection (as Plasma).

**`surface.rs`**
- `GestureClick` (all buttons, `n_press`), `GestureDrag`, `EventControllerMotion`, `EventControllerKey`, `EventControllerFocus`.
- The input region is recomputed after layout and during drags.
- The rename editor is a `gtk::Entry` placed in the `gtk::Overlay` over the label rect: Enter commits a `Rename` command (gio mode: shows "file service not running"), Esc cancels. The new name is validated (no `/`, not empty).
- In gio mode, only `Open` and moves are executed.

**Tests:** table tests per rule (single vs double click, threshold, locked, sorted → unsorted on drop, range selection in Rows and Columns order, rename trigger only on a selected label, keys → commands). The live part is in D13's checklist.

**Status D7: built 2026-11-30** (desktop agent; no live run, nothing on the owner's screen).
- `desktop/src/input.rs` (new, pure): `State` (selection, anchor, hover, press, drag, band), `Cfg` (`single_click`, `double_click_ms`, `locked`, `rename_inline`, `empty_ours`, threshold 8 px), `Geo`, `Key`, `Command` (`Redraw`, `Open`, `Menu`, `Move{item, items, delta}`, `Rename`, `Trash`, `Delete`, `Copy`, `Cut`, `Paste`, `Undo`, `Properties`, `Refresh`). Rules: single / double click from `kdeglobals`; Ctrl toggles, Shift selects a range in reading order; drag threshold then drag-move unless locked; the rubber band only with `empty_space = ours`; rename on a plain click on the label of the already-selected sole item (double-click mode, `renameInline`); keys: arrows (reading order for left/right, nearest row for up/down), Home/End, Enter, F2, Delete, Shift+Delete, Ctrl+A/C/X/V/Z, Alt+Return, F5, Esc; focus-out clears hover and keeps the selection; `remap` keeps the selection by file name when the list changes. 14 table tests.
- `desktop/src/surface.rs` (rewritten, GTK part checked only by compiling and by the live checklist): per-surface `Layout` from the pure `compute_layout` (Plasma cell metrics, manual flow with stored positions or sorted flow), the font's gridUnit from Pango metrics (fallback 1.36 x size), `desktop.conf` + containment + kdeglobals watched and re-resolved (`reload_settings`), controllers (`GestureClick` all buttons, `EventControllerMotion`, `EventControllerKey`, focus), the input region = the cells (or the whole surface for `ours` and while dragging), the selection drawn lifted and shifted while dragging, the rubber band, the rename `gtk::Entry` in the `gtk::Overlay` (validated by `validate_name`; Enter says "file service not running", Esc cancels), `apply_move` (same offset for the whole selection, snap to the nearest free cell, `grid::drop_at`), the move saved to our state file, the one-time Plasma import wired behind `Options.import` (never set yet; counts only are logged), Open in gio mode (`gio::AppInfo::launch_default_for_uri`; `.desktop` launchers through `xdg-open`, because gio-rs has no `DesktopAppInfo` without an extra crate; the short-lived child is reaped by a thread).
- `desktop/src/settings.rs`: `set_key` / `save_key` (atomic edit of one key, the rest of the file byte for byte); `desktop/src/main.rs`: no `--folder` now reads `enabled = test` + `test_folder` from `desktop.conf`; `on` is still refused (D13).
- **Assumptions:** (1) a drag on a sorted desktop first gives every icon the place it has now, then sets `sortMode=-1` in `desktop.conf` (the plan says computed placements are never stored; here they must be, or everything would jump on the first drag). (2) Rename starts on release of the label click, with no delay (Plasma waits for the double-click interval). (3) Items live on the first GDK monitor only until D12. (4) The old tests of `cell_rect`/`input_region`/`hit` were replaced by the tests of `compute_layout`/`apply_move`/`input::region_rects`.
- **Fix on the way:** `source::gio::tests::the_monitor_coalesces_a_real_burst` failed about half of the runs after D5 added `mtime`/`size` to `Item`: its atomic-save step now changes the item's modification time (second resolution), which is a real change. The test restores f0's mtime (`File::set_modified`); 3 runs in a row pass. (The D5 status above blamed load; it was this.)
- **Tests:** desktop 78 pass (2 ignored: the render test, the real-cache URI count), clippy clean in `desktop/`.
- **Live checklist (owner, with `enabled = test` and a scratch `test_folder`):** (a) icons draw with Plasma's cell grid, 13 columns for a 32 px desktop at 1280 px; hover shows the orange card, a click the blue one; (b) double click opens (single click if `SingleClick=true`); (c) drag an icon: it follows the pointer even outside the cells, snaps to a free cell on release, survives a restart; (d) a drag on a sorted setup switches `sortMode` to -1 in `desktop.conf`; (e) arrows / Home / End / Shift-range / Ctrl+A work after a click, and clicking a window gives the keyboard back; (f) F2 or a slow second click on a selected label opens the entry, Esc cancels, Enter logs "file service not running"; (g) with `empty_space = ours` a left drag on empty space draws the band and a right click is logged as the empty menu; with the default `plasma`, empty-space clicks still reach plasmashell; (h) editing `desktop.conf` (e.g. `iconSize=3`) re-lays out within a moment.

### D8 — `normandy-files` skeleton: listing and thumbnails (M)

**Files**
- `menu/src/overlay.{h,cpp}`: the `Overlay` class plus the map → wait-for-focus → popup → hide logic from `main.cpp:34-58`, `65-90`, `177-233`, as a reusable `OverlayHost` (screen choice, the 300 ms focus timeout, the Kvantum translucency workaround).
- `menu/src/menujson.{h,cpp}`: `build()` from `main.cpp:251-283`.
- `menu/src/main.cpp`: uses both. Behaviour must be unchanged, checked with `menu/demo-popup.sh` + `NORMANDY_MENU_DUMP` image compare before and after.
- `menu/src/files/main.cpp`: `FilesService`, bus name, single instance as normandy-menu.
- `menu/src/files/folder.{h,cpp}`: a `View` per `view_id` with `KCoreDirLister` (autoUpdate, showHidden), a `KFileItem` list sorted with `QCollator` natural sort (dirs first, desc), `refreshItems` → `Renamed`, a 50 ms coalesced `ItemsChanged`, `KIO::PreviewJob` (plugins, `thumb_px`, `ScaledAndCached`) → runtime PNG → `thumb`.
- `menu/CMakeLists.txt`: `add_executable(normandy-files ...)` linking `Qt6::Widgets Qt6::DBus LayerShellQt::Interface KF6::KIOCore KF6::KIOGui KF6::ConfigCore KF6::CoreAddons`; the `io.github.terminus_star.NormandyFiles.service.in` activation file (generated only, as normandy-menu's).
- `menu/README.md`: a section for the interface.
- `common/src/files/mod.rs`: `FileRow::from_dict`, `list_from_variant`, the `OpenFolder` options variant, `select_backend` (pure); the tasks layout.
- `desktop/src/source/kio.rs`: the client (in-flight + dirty flag as `tasks/kde.rs`); reopen on NameOwnerChanged; gio fallback meanwhile.

Also in this step, read `kiconutils.cpp` (kiconthemes, LGPL) for the overlay corners and sizes, and `previewjob.cpp` for the URI it hashes (R6, R11). Update D6 and D3 if they differ.

**Tests**
- Rust: row parsing with missing or mistyped keys; backend selection table.
- C++: `normandy-files --selftest DIR` (lists a `file://` folder headless, prints rows as JSON lines in the `--headless` shape).
- `compare.py` gets `--semantics raw|desktop`:
  - the kio backend on a `file://` scratch folder runs the raw scenarios (KDirLister on `file://` shows raw names; desktop:/ rules apply only to `desktop:/`);
  - the desktop:/ semantics are checked read-only on the real `~/Desktop` (compare our rows with a listing, no writes);
  - one owner-approved write test in `~/Desktop` (one clearly named throwaway launcher: created, renamed, Name= edited, removed). It also confirms that change notices arrive through kded's desktopnotifier (R3).

**Status D8: built 2026-11-30** (desktop agent; KIO approved by the owner the same day). New target `normandy-files` in `menu/CMakeLists.txt` (appended; KIOCore, KIOGui, KIOWidgets, KIOFileWidgets, JobWidgets, ConfigCore, CoreAddons, LayerShellQt), `menu/src/files/{main,folder,ops,menus}.cpp`, `folder.h`, `menu/io.github.terminus_star.NormandyFiles.service.in` (generated into the build folder only), `menu/README.md` (interface section). `FolderView`: `KCoreDirLister` (autoUpdate, hidden option), rows with the keys of 2.3, natural sort with `QCollator` (dirs first, descending), `refreshItems` -> `Renamed` (flat `as` instead of `a(ss)`), 50 ms coalesced `ItemsChanged`, `KIO::PreviewJob` thumbnails written once to `$XDG_RUNTIME_DIR/normandy-files/thumbs/<view>/` and removed with the view. Rust: `common/src/files/mod.rs` (`FileRow::from_dict`, `list_from_variant`, `OpenOptions`, `select_backend`, `rename_pairs`; 6 tests), `desktop/src/source/kio.rs` (client: in-flight + dirty flag, reopen on `NameOwnerChanged`; `item_of` test), `surface.rs` picks the backend at start (`auto` = kio when `Version` answers, else gio; logged). Built in `scratch/desktop-agent/menu-build` only. **Tests:** `normandy-files --selftest DIR` lists a folder headless: dirs first, natural order (`File2` before `File10`), icon names right. Found and fixed: KIO jobs hold quit locks (`setQuitLockEnabled(false)`), and a `KCoreDirLister` must not be destroyed after the event loop ended. **Deviations / not done:** (1) the `overlay.{h,cpp}` / `menujson` split of `menu/src/main.cpp` was NOT done (the rules allow only additive edits there); `menus.cpp` carries a small copy of the Overlay trick. (2) `kiconutils.cpp` is not installed as source: the overlay corner rule (R11) stays the D6 assumption. (3) `compare.py --semantics` and the owner-approved `~/Desktop` write test were not done; the R3 question (do `desktop:/` change notices arrive) is untested. (4) the helper is not D-Bus activatable until the owner installs the generated service file.

### D9 — Menus through the helper (L)

**Files:** `menu/src/files/menus.{h,cpp}`, `menu/CMakeLists.txt` (+ `KF6::KIOWidgets KF6::KIOFileWidgets KF6::JobWidgets`), `desktop/src/menu.rs`, `common/src/files/mod.rs` (`popup_menu`, routed like `menu_client::Router`).

**Icon menu** (base doc §4.2, Plasma's order):
1. `KFileItemActions::insertOpenWithActionsTo` (not for the trash link).
2. Empty Trash / Restore where relevant.
3. Show Target (symlink, one item).
4. Cut, Copy (→ `MenuActivated` so Rust writes the clipboard, D10).
5. Paste / Paste One File (from `context.clipboard_urls`, `KIO::pasteActionText`).
6. Rename… (→ `MenuActivated rename`).
7. Move to Trash + Delete when `kdeglobals ShowDeleteCommand=true`; otherwise one entry that turns into Delete while Shift is held (our own 20 lines, no copied `RemoveAction`).
8. `KFileItemActions::addActionsTo`.
9. Properties.
10. No Copy To / Move To (base doc 1.5).

**Empty-space menu** (§4.1; only with `empty_space = ours`): `KNewFileMenu` (working dir = the folder), Paste, Undo (FileUndoManager text), Empty Trash (for the trash folder), separator, extras `view` (our Icons submenu: Sort By, Icon Size, Arrange, Alignment, Show Previews, Locked, each checked from `DesktopSettings`), separator, extras `end` ("Display Configuration" → `kcmshell6 kcm_kscreen`, "Desktop and Wallpaper…" → `kcmshell6 kcm_wallpaper`, "Desktop settings…" → opens `desktop.conf` in the default editor until a settings UI exists).

Dialogs (Open With…, Properties, KNewFileMenu name) open as normal toplevels after the overlay hides.

**Tests**
- Rust: extras JSON from settings (checked states), `MenuActivated` dispatch table.
- C++: `NORMANDY_FILES_DUMP=menu.png` per popup (as `NORMANDY_MENU_DUMP`), so the owner compares our menu with Plasma's for the same file.
- `desktop` control test-only `OpenMenuFor(name) -> s` (the launcher's `OpenMenuForFirstPin` pattern).
- A scripted check `scratch/desktop-files-test/menu.sh` that opens and closes the menu for each fixture type (folder, image, `.desktop`, symlink), never choosing an entry.

**Status D9: built 2026-11-30** (compiled; the popup was NOT run, nothing on the owner's screen). `menu/src/files/menus.cpp`: `PopupMenu(request, view, urls, x, y, output, extras_json, context)` on an Overlay layer surface (exclusive keyboard) with a `QMenu`: icon menu = `KFileItemActions::insertOpenWithActionsTo`, Cut, Copy, Paste (folder, from `context.clipboard_urls`), Rename, Move to Trash, Delete (only with `kdeglobals ShowDeleteCommand=true`), `addActionsTo` (service menus), Properties; empty-space menu = `KNewFileMenu` (working dir `context.folder_url`), Paste, Undo (FileUndoManager text), Empty Trash, extras `view` and `end`. Cut, Copy, Rename and the extras are reported through `MenuActivated`, `MenuClosed` always follows. Rust: `desktop/src/menu.rs` (extras JSON with the Icons submenu checked from `desktop.conf`, id dispatch, 3 tests), `surface.rs` (`popup_menu` reads the clipboard's URLs first, `on_menu_activated`; settings entries write `desktop.conf` through `settings::save_key`, the settings modules start `kcmshell6 kcm_kscreen` / `kcm_wallpaper`, "Desktop settings..." opens the file with `xdg-open`). **Not done:** the `NORMANDY_FILES_DUMP` image dump and `scratch/desktop-files-test/menu.sh`; "Show Target", "Paste One File" and the shift-turns-trash-into-delete variant; the empty-space menu is only reachable with `empty_space = ours`; where the popup appears on the overlay and whether Open With / service menus show their dialogs correctly are live checks. The menu's KDE labels are English literals (no KF6::I18n).

### D10 — File operations and Dolphin interop (L)

**Files:** `menu/src/files/ops.{h,cpp}`, `desktop/src/ops.rs`, `common/src/files/mod.rs`.

**Helper**
- `Open` with `setStartupId`.
- `Trash`/`Delete`/`EmptyTrash` (`DeleteOrTrashJob`, DefaultConfirmation).
- `Rename` (`moveAs` + `recordJob`).
- `Paste` (`KIO::paste` + `recordCopyJob`), `Properties`, `Undo`/`GetUndo`/`UndoChanged`, `ItemsCreated`, `JobFinished`.
- The UI delegate per D16.

**Rust**
- Activation token from `gdk::Display::app_launch_context().startup_notify_id(None, &[])` (shared with panels D16).
- Clipboard through `gdk::Clipboard::set_content` with a `ContentProvider::new_union` of `text/uri-list` (most-local `file://`), `text/plain`, `application/x-kde4-urilist` (`desktop:/` URLs), and for cut `application/x-kde-cutselection` = `1`. With D15 also `x-special/gnome-copied-files`.
- Paste reads `text/uri-list` + `x-kde-cutselection` (and `x-special/gnome-copied-files`) and calls `Paste`.
- `ItemsCreated` → place the new names at the paste or drop cell (pending map by job id).
- Menu Cut/Copy (whether Rust can still write the Wayland selection after the helper's overlay had focus) is a spike at the start of this step (R4). Options:
  - (a) Rust writes it on `MenuClosed` once focus is back;
  - (b) the helper writes `QClipboard` itself in the triggered slot before it hides the overlay (`hideOverlay` delayed by one event-loop turn).

**Tests**
- Rust: clipboard encode/decode for all formats (headless, pure functions over bytes), the pending-placement map.
- `scratch/desktop-files-test/ops.sh` on a `file://` scratch folder through `busctl` (create, rename, trash, undo; trash only clearly named test files).
- Manual Dolphin checks: undo across processes, cut in our desktop → paste in Dolphin moves; Dolphin copy → our paste.

**Status D10: built 2026-11-30** (desktop agent). Helper (`ops.cpp`): `Open` (`OpenUrlJob`, `setRunExecutables`, startup id), `Paste` (`KIO::paste` with the cut marker), `Trash` / `Delete` / `EmptyTrash` (`DeleteOrTrashJob`, `DefaultConfirmation`), `Rename` (`KIO::moveAs` + `FileUndoManager::recordJob(Rename)`, a name with `/` refused), `Properties` (`KPropertiesDialog::showDialog`), `Undo`, `UndoAvailable`, `UndoText` and the `UndoChanged` signal (the plan's `GetUndo -> (b,s)` is two methods), `ItemsCreated` (from `PasteJob::itemCreated`), `JobFinished`. The job UI delegate is KIO's own dialog delegate (`createDefaultJobUiDelegate`): D16's notification delegate needs `KF6::Notifications`, a library not approved. Rust: `desktop/src/ops.rs` (clipboard formats uri-list, `x-kde4-urilist`, cut marker, plain text, `x-special/gnome-copied-files` with round-trip and foreign-clipboard decoding, `Pending` placements, `FilesClient`; 4 tests), `surface.rs` wires Open (with the GTK activation token), Trash, Delete, Copy, Cut, Paste (reads the Wayland clipboard), Undo, Properties, inline Rename, and `ItemsCreated` -> the drop cell. **Tests:** `scratch/desktop-agent/ops.sh` (starts the helper, stops it by PID) on a `file://` scratch folder through `busctl`: OpenFolder, Rename (file renamed), Paste/copy (file copied), `UndoAvailable` true with text "Undo: Copy". Trash and Undo were NOT exercised (they touch the owner's trash: the script deliberately avoids them), nor was the R4 clipboard-after-overlay question (menu Cut/Copy go through the Rust side, option (a) of the plan). Manual Dolphin checks are in the live checklist.

### D11 — Drag and drop (M)

**Files:** `desktop/src/{ops.rs, surface.rs}`, `menu/src/files/ops.cpp`.

**Out:** `gtk::DragSource` on a pressed, selected cell once it leaves the surface (inside the surface the gesture stays a move). Content: the same union as the clipboard (no cut marker). Drag icon: the cell drawn off-screen.

**In:** `gtk::DropTarget` for `gdk::FileList` and `text/uri-list` (plus `text/x-orgkdeplasmataskmanager_taskurl` as a URL), anywhere in `ours` mode or over icons in `plasma` mode. The target is a folder or trash-link icon under the pointer, or the desktop folder itself. Then `Drop(urls, dest, x, y, output, modifiers, actions)`, with the drop cell remembered for `ItemsCreated`. A drop on a `.desktop` application opens the files with it, through the helper (`KIO::drop` handles it).

**Pure function** `drop_meaning(source_inside, target_cell, item_kind, modifiers)` → Move-position / KIO drop to folder / KIO drop to desktop / open-with.

**Tests:** the `drop_meaning` table. Manual: Dolphin → desktop (menu appears, Copy/Move/Link, undo), desktop → Dolphin, desktop → folder icon, the task manager URL drop.

**Status D11: built 2026-11-30** (compiled and unit-tested; not run live). Out: when a drag-move leaves the surface a real drag starts with the selection (`gdk::Drag::begin`, `FileList` + uri-list, no cut marker). In: a `gtk::DropTarget` for `gdk::FileList`; `ops::drop_meaning(source_inside, target)` (tested table) picks folder / launcher / desktop; the helper's `Drop(view, urls, dest, x, y, output, modifiers, actions)` builds a synthetic `QDropEvent` and calls `KIO::drop`, so KIO shows its own Copy/Move/Link menu; the drop cell is remembered for `ItemsCreated`. **Not done / unverified:** `text/x-orgkdeplasmataskmanager_taskurl` drops (the MIME constant exists, no target for it); whether the KIO drop menu appears at the right place on a layer-shell parent (R5, `QCursor::pos` on Wayland) and whether `Drag::begin` works for a surface that lost pointer focus are the first things to check live; the helper does not get the output name for positioning.

### D12 — Screens and activities (M)

**Files**
- `common/src/output_order.rs`: `kde_output_order_v1` on the raw reader (`common/src/tasks/registry.rs`), as panels plan A3; GDK order as fallback.
- `common/src/activities.rs`: `org.kde.ActivityManager` `/ActivityManager/Activities` `CurrentActivity` + `CurrentActivityChanged` via `gio::DBusConnection`.
- `desktop/src/{lib.rs, settings.rs, store.rs, surface.rs}`.

**Rules**
- Every surface knows its Plasma screen index.
- Settings come from the containment for (index, current activity) merged per D1.
- The position profile is (activity, index) per D7.
- Items show on screen 0 only (`screens = primary`), or every output gets its own profile (`all`), per D2.
- An activity switch swaps profile and settings without a relist.
- Hot-plug re-indexes and relayouts.
- Computed placements are never written; only user moves and imports are.

**Tests**
- A hand-built `kde_output_order_v1` event buffer → order.
- The profile/containment selection table (laptop alone; docked: index 0 = external, as panels C2).
- An activity switch keeps both profiles.
- Clamping when the grid shrinks does not change the store.

**Status D12: built 2026-11-30** (desktop agent). `common/src/activities.rs` (`current`, `watch` for `CurrentActivityChanged`, `parse_changed`); output order reuses panels A3 (`common::screens::plasma_order`): surface 0 is Plasma screen 0. `surface.rs`: profile `(activity, 0)` and containment `(0, activity)` follow the current activity (switch swaps positions and settings without a relist, both profiles kept), hot-plug re-sorts the surfaces and relayouts. Tests: profiles per activity/screen, containment selection (laptop, docked), clamping never changes the store. **Not done:** `screens = all` (one profile per output; only the primary output carries items), checked live only through the checklist (switching activity, docking).

### D13 — Switch-over: integration, docs, the full live checklist (S)

**Files**
- `control/src/logic.rs` + `main.rs`: `Component::Desktop` (binary `normandy-desktop`, unit `normandy-desktop.service`, guard name), and tests.
- `systemd/normandy-desktop.service`: not installed.
- `desktop/README.md`.
- `docs/roadmap.md`, `docs/learning-notes.md`, `docs/safe-to-delete.md` (`scratch/desktop-proto-*` once D1 is approved).

Then the owner runs section 7 with `enabled = on`.

**Status D13: partly done 2026-11-30** (desktop agent). Done: `desktop/README.md` (modules, `desktop.conf` keys, state files), this plan's statuses, the learning notes and `docs/safe-to-delete.md`. **Not done, outside the desktop agent's area (shared-areas.md):** `Component::Desktop` in `control/src/logic.rs` + `main.rs`, `systemd/normandy-desktop.service` (and a `normandy-files` unit / the D-Bus service install), `docs/roadmap.md`. `normandy-desktop` still REFUSES `enabled = on` and `desktop:/`/`~/Desktop` (only `--folder` or `enabled = test` + `test_folder`); lifting that guard, the one-time import (`Options.import`) and the real-desktop run are the owner's decision after the live checklist. `screens = all`, the task-manager URL drop, italics for links, dirty-cell redraw, the menu image dump and `compare.py --semantics` are open (see the step statuses).

**Status D13 (switch part): built 2026-11-30** (switch agent; owner's permission recorded as D21). `desktop/src/main.rs`: `enabled = on` accepted (folder `[General] folder`, default `desktop:/`, import switched on; tests `enabled_on_shows_the_real_desktop_and_imports_once`, the gui_options tests no longer read the owner's desktop.conf). `control/`: `normandy desktop status|on|off [--dry-run]` (pure plan `plan_desktop_on` with refusals: unit not installed, `enabled = off`, `enabled = on` beside plasmashell) and `normandy shell on|off|status` (docs/plan-shell-switch.md). `systemd/normandy-desktop.service` (exit status 2 = nothing to show, not retried). `normandy-files` is D-Bus activated: its generated service file is installed with `install -Dm644 menu/build/io.github.terminus_star.NormandyFiles.service "$HOME/.local/share/dbus-1/services/"` (docs/plan-shell-switch.md section 4). Not done: `docs/roadmap.md` (not in this agent's area); everything live (nothing was run for real).

**Live checklist added by D8-D12 (owner, `enabled = test` with a scratch folder first):** (1) run `normandy-files` (from `scratch/desktop-agent/menu-build`) and start the desktop: the log says "listing backend: kio"; kill `normandy-files`: the icons stay; (2) right-click an icon: the KDE menu with Open With, Ark / KDE Connect service entries, Cut, Copy, Rename, Move to Trash, Properties, in that order; Properties and Open With dialogs appear as normal windows; (3) Create New (needs `empty_space = ours`), Paste text, Undo text, the Icons submenu checks match `desktop.conf` and a click rewrites it; Display Configuration and Desktop and Wallpaper open the KCMs; (4) Trash an icon, then Undo in Dolphin's Edit menu restores it, and the other way round; Ctrl+X on the desktop then paste in Dolphin moves; (5) drag from Dolphin onto the desktop shows KIO's Copy/Move/Link menu (note where it appears) and the new icon lands at the drop cell; drag an icon out into Dolphin; (6) switch activity and dock/undock a screen: positions and settings follow.

## 4. Decisions for the owner (recommended option first)

**Answered by the owner (2026-11-21):** D1 = our `desktop.conf`, unset keys follow Plasma's matching containment
(read-only, live), positions imported once; D3 = a new `normandy-files` helper; **D4 = leave Plasma's icons doubled
for now** (develop in `enabled = test` on a scratch folder; how to hide Plasma's icons is decided later, before
`enabled = on`); D6 = Plasma handles empty-space clicks until our empty-space menu (D9) lands, then ours if the live
check passes. The other decisions are open (recommended option assumed until answered). **D11 = Apache-2.0**: the
repo already is Apache-2.0 (`LICENSE`, every `Cargo.toml`, `roadmap.md:5`); the earlier "GPL-3.0-or-later" answer
rested on a wrong "no licence" claim and was withdrawn by the owner. So no SPDX GPL headers: `desktop/` and the new
C++ files are Apache-2.0, no GPL code is ever copied in (ideas only), and linking the LGPL KF6 libraries is fine.
Wherever this plan says "GPL-3.0-or-later", read Apache-2.0.

| # | Decision | Options (recommended first) and one-line trade-offs |
|---|---|---|
| D1 (base Q1) | Where settings live | **Our `desktop.conf`; keys we have not set follow the matching containment in appletsrc (read-only, live); positions imported once.** Day-1 parity and no second writer; a Plasma-UI change shows only for keys we never set. / One-time import of everything, then ours only: simplest, but drifts from Plasma's UI at once. / Own file, no import: breaks "same settings". |
| D2 (base Q3) | Which items on which screen | **All items on Plasma screen 0 (as the owner's 358/445 hold them today), other outputs empty; `screens = all` later.** Little code; ignores `[ScreenMapping]`. / Import `[ScreenMapping]` read-only now: closest to Plasma, but it holds stale and sensitive entries and needs more code. / The same items on every output: easy, but not Plasma's model. |
| D3 (base Q4) | One process or two on the KF6 side | **A separate `normandy-files` (model, menus, jobs, dialogs together); normandy-menu only shares its overlay code.** Full crash isolation for menus and tasks. / Everything in normandy-menu: one KF6 start, but a stuck KIO dialog stalls every menu and the task service. / No helper (gio only): no new links, but no desktop:/ rules, overlays, previews or service menus. |
| D4 (base Q5) | Plasma's own icons underneath | **Develop with `enabled = test` on a scratch folder (Plasma's icons stay). For `on`: first let our import run, back up appletsrc, then YOU set Plasma's Folder View Filter to "Hide matching files" with pattern `*` in Plasma's own Desktop and Wallpaper dialog.** Plasma writes its own file, the wallpaper is untouched, reversible. But Plasma's positioner may rewrite the stored positions without the hidden items, so the import must come first. / Switch Plasma's layout to "Desktop" (no icons): cleanest, but may recreate the containment (wallpaper settings unverified). / Leave them doubled: only workable in `test` mode. |
| D5 (base Q6) | v1 extras (folder hover popups, middle-click paste, selection markers, type-ahead, tooltips) | **Skip all in v1; truncated-label tooltip only.** / Add middle-click paste (needs `ours` mode and primary selection). |
| D6 (new) | Empty-desktop clicks | **Stage it: `plasma` (input region = icons; Plasma's own menu, rubber band and middle-click on empty space) until D9's empty-space menu lands, then `ours` if the live check passes.** Nothing is lost early; no rubber band of ours until `ours`. / `ours` from the start: rubber band and drops anywhere, but Plasma's menu (edit mode, activity switcher, wallpaper actions) becomes unreachable. / `plasma` forever: no rubber band, no empty-space drop target. |
| D7 (new) | Position profiles | **Per (activity, Plasma screen index), in cells; computed placements never written.** Matches Plasma's containment model (when docked, screen 0 is the external screen, as Plasma does). / Per output identity (connector/EDID, DING style): icons stay with a physical monitor, unlike Plasma. / Per resolution like Plasma's JSON: more entries, little gain on a grid. |
| D8 (new) | Single vs double click | **Follow kdeglobals `[KDE] SingleClick` (absent = double click, as now), live.** / Always double click. |
| D9 (new) | Icon size and label width defaults | **From the containment (358: 32 px, labelWidth 1, textLines 2; the others: 64 px), Plasma's cell formula.** Exact cells, so the import lands where Plasma had icons. / Our own ME1 sizes (e.g. the launcher's 48 px tiles): our look, but no exact parity. |
| D10 (new) | Sorted desktops (447/445/519 are sorted by Name) | **Support sorted flow in v1 (D5), drag switches to manual.** / Manual only, everything imported as unsorted. |
| D11 (answered) | Licence | **Apache-2.0, like the whole repo** (owner, 2026-11-21). No GPL code copied in, ideas only; the LGPL KF6 libraries may be linked. |
| D12 (new) | Layer-shell namespace | **Decided by the D2 live test: `normandy-desktop` unless `desktop` gives the better Show Desktop / Overview behaviour.** `desktop` may make KWin treat us as Plasma's desktop window (F4, unverified). |
| D13 (new) | Label look | **ME1 text colour (`tile_text`) with a dark shadow.** Matches the launcher. / Plasma's white with shadow: maximum legibility, generic look. |
| D14 (new) | Drop menu | **KIO's own (`KIO::drop` in the helper on its overlay): the same Copy/Move/Link menu as Plasma, DnD plugins included.** Needs the overlay, and the popup position is unverified. / Our static Copy/Move/Link via normandy-menu, then `KIO::copy/move/link` + `recordCopyJob`: predictable, but no plugin entries. |
| D15 (survey Q6) | Clipboard formats | **KIO's set plus `x-special/gnome-copied-files`.** GTK file managers also see cut vs copy. / KIO's set only. |
| D16 (new) | Job errors and progress | **`KNotificationJobUiDelegate` (`KF6::Notifications`): what Plasma uses; shows while plasmashell owns notifications.** / KIO's widget dialogs (`KDialogJobUiDelegate`): works without a notification server, but pops dialogs. / Log only. |
| D17 (new) | How thumbnails reach Rust | **The helper writes each preview once to `$XDG_RUNTIME_DIR/normandy-files/thumbs/` and sends the path.** Simple and exact. / Send the cache path: no extra write, but needs the cache-naming rules on both sides (R6). |
| D18 (new) | Where `normandy-files` lives | **A second target in `menu/` (shares the overlay sources and the build).** / A new top-level `files/` CMake project: cleaner name, duplicated overlay code or a shared library. |
| D19 (new) | File actions in gio fallback mode | **None (read-only; menu shows "file service not running").** No non-KIO writes ever. / gio trash/rename: works without the helper, but breaks desktop:/ rules and shared undo. |
| D21 (answered 2026-11-30) | The real `~/Desktop` | **Owner (2026-11-30): "finish desktop's D13, with permission to use ~/Desktop".** `enabled = on` and the real desktop folder (`desktop:/` = `~/Desktop`) are allowed: `normandy-desktop` reads them from `desktop.conf`, runs the one-time read-only import of Plasma's positions and keeps every safety above (appletsrc only read, never written; positions only in `desktop-state.conf`; no plasmashell scripting). The `--folder` flag still refuses the desktop folder (a debug flag must not reach it). The desktop must not take over while plasmashell draws it: `normandy desktop on` refuses `enabled = on` beside a running plasmashell, and `normandy shell on` (docs/plan-shell-switch.md) stops plasmashell first. With plasmashell stopped, D4's "hide Plasma's icons" step is not needed. |
| D20 (new) | Activation token for Open | **GTK `AppLaunchContext` token passed to the helper** (shared with panels D16). / None: KWin may refuse to raise the opened window. |

## 5. Dependencies to ask about

**Approved by the owner 2026-11-30:** linking KF6 KIO (KIOCore, KIOGui, KIOWidgets, KIOFileWidgets, plus ConfigCore, CoreAddons, JobWidgets) into the new `normandy-files` target of `menu/` (kio 6.32.0-1.1 installed, LGPL-2.0-only OR LGPL-3.0-only). Any other new library still stops the work and is reported.

| Name | For | Replaces | Licence | New link? |
|---|---|---|---|---|
| `KF6::KIOCore` | `KCoreDirLister`, `KFileItem`, jobs, `KUrlMimeData` | B's gio listing (as primary) | LGPL-2.0-only OR LGPL-3.0-only | **new** for our build (already loaded at run time via libtaskmanager, `menu/README.md`) |
| `KF6::KIOGui` | `OpenUrlJob`, `ApplicationLauncherJob`, `PreviewJob` | gio open; Rust cache-only thumbnails | same | **new** |
| `KF6::KIOWidgets` | `KFileItemActions`, `KPropertiesDialog`, `FileUndoManager`, `DeleteOrTrashJob`, `PasteJob`/`DropJob`, `KIO::paste`/`pasteActionText`/`drop` | — | same | **new** |
| `KF6::KIOFileWidgets` | `KNewFileMenu` | — | same | **new** |
| `KF6::ConfigCore` | `KConfig` (`ShowDeleteCommand`, `trashrc`) | hand parsing on the C++ side | same | **new** (direct) |
| `KF6::CoreAddons` | `KJob` | — | same | **new** (direct) |
| `KF6::JobWidgets` | `KJobWidgets::setWindow` (dialog parents) | — | same | **new** |
| `KF6::Notifications` | `KNotificationJobUiDelegate` (only if D16 = recommended) | dialogs | same | **new, optional** |
| `KF6::I18n` | Plasma's own translated menu labels (catalog name unverified) | our English labels | same | optional, ask later |
| Rust crates | — | — | — | **none** (gio D-Bus, gdk clipboard/DnD, `gio::ZlibDecompressor`, Pango metrics are all in gtk4-rs already) |

## 6. Risks and unknowns

- **R1 KWin behaviour on Bottom** (all checked in D2): focus on click with OnDemand; Show Desktop, Overview and Alt+Tab per namespace (F4, recalled from KWin source, not read); exclusive-zone-0 area vs the dodge panel.
- **R2 Doubled icons, and Plasma's positions lost when its icons are hidden** (D4): import before hiding; the appletsrc backup is in the checklist.
- **R3 `desktop:/` change notices come from kded6's desktopnotifier, not inotify in our helper.** Scratch-folder tests with `desktop:/` semantics are therefore not possible without the real `~/Desktop`. Hence `compare.py --semantics` and one owner-approved write test (D8). If kded6 is gone (plasmashell-free future), live updates for `desktop:/` must be verified again.
- **R4 Wayland clipboard needs focus:** menu Cut/Copy (D10 spike) and Paste state (Rust reads it at right-click time, which assumes a right-click gives us focus: D2 item 6).
- **R5 Helper dialogs and the `KIO::drop` menu on an Overlay parent**: position (`QCursor::pos()` is unreliable on Wayland) and stacking are unverified. D14 has a fallback.
- **R6 Thumbnail URI form:** which string KDE hashes for spaces, non-ASCII and brackets, and whether desktop items use `file://` or resolved symlinks. Answered by D3's read-only count; validation by `Thumb::URI` makes a wrong guess harmless (a miss, never a wrong image).
- **R7 Job UI vanishes with plasmashell** (base doc R6): progress and errors depend on plasmashell's kuiserver / notifications.
- **R8 Shared undo only while the helper runs** (FileUndoManager stacks are per process, filled by D-Bus pushes): jobs done while it was down are unknown to it. Mitigation: D-Bus activation; Rust reopens on NameOwnerChanged.
- **R9 Sensitive data:** never log position or screen-mapping lists; tests use invented fixtures; the D3 cache check counts only.
- **R10 Two writers:** we never write appletsrc (a guard test in D5); our state file has one writer.
- **R11 Overlay placement:** the KIconUtils corners and sizes are assumed (D8 reads the source).
- **R12 Performance:** a full-screen `DrawingArea` per output at scale 2; redraw dirty cells only and use the cached surfaces. Measure RSS and CPU with `scripts/launcher-memory-test.sh`-style runs.
- **R13 KF6/Plasma updates** can change `desktop:/` worker or KIO behaviour. KF6 is ABI-stable; normandy-files does not link plasma-workspace (unlike the task service).
- **R14 Service menus run commands** (base doc R9): same trust model as Dolphin.
- **R15 Positions encoding:** Plasma's `desktop:/<name>` keys may be percent-encoded by QUrl. The import decodes them; checked on the owner's data by match counts in D5/D13.

## 7. Live checklist vs Plasma's desktop (Step-3 style), with a safe way back

**Before**
- Copy `~/.config/plasma-org.kde.plasma.desktop-appletsrc` and `~/.config/plasmashellrc` into a dated folder (the owner's action).
- Note 358's current settings.
- Never use plasmashell scripting.
- Start in `enabled = test` (scratch folder).
- Only after the `test` pass: let the import run with `enabled = on`, check it, then hide Plasma's icons per D4.

**Checks** (each side by side with Plasma, or with the backup screenshots made before hiding):
1. **Folder and updates.** Same items as Plasma showed: `steam-bigpicture.desktop` labelled by its `Name=`, no `.directory`. A file made in Dolphin shows in under 0.5 s. A rename keeps its cell. Editing a `Name=` updates the label. A TryExec-missing launcher is hidden.
2. **Cells.** Same column/row count at 1280×800 (13 columns for 358). Imported icons sit in the same cell as in Plasma; check one known icon to confirm the stripe/pos decoding (F6). Snap on and off works. Sorted mode (Study activity) is ordered by name with dirs first.
3. **Icons.** The same icon as Plasma for a `.desktop` launcher, a folder with `.directory` `Icon=`, a JetBrains-style dashed name, an unknown type, a symlink overlay, an untrusted launcher (`emblem-important`). Thumbnails for a JPEG and a PDF appear, and are the same as Dolphin's.
4. **Menus.** For a file, a folder, a `.desktop` file, a symlink and a multi-selection: the same entries in the same order as Plasma's (§4.2), including "Add to Steam", "Send to Claude", Ark, KDE Connect. No Copy To/Move To. Move to Trash and Delete both present. Empty space (once `ours`): Create New with `~/Templates`, Paste text, Undo text, our Icons submenu, Display Configuration, Desktop and Wallpaper (`kcm_wallpaper`).
5. **Dolphin interop.** Trash on the desktop → Dolphin Edit > Undo restores it. Rename in Dolphin → Undo on the desktop. Ctrl+X on the desktop → paste in Dolphin moves. Dolphin drag onto the desktop shows the Copy/Move/Link menu and lands at the drop cell. Drag from the desktop into Dolphin copies. Delete asks (`kiorc`); Move to Trash does not.
6. **Input and focus.** Double click opens (single click if `SingleClick=true` is set in System Settings). Keys after a click work. Clicking a window takes the focus. Empty-space behaviour per D6. Middle click per D5.
7. **Stacking and windows.** Above the wallpaper, below windows, below panels, launcher and menus. Fullscreen video covers it. Show Desktop and Overview behave per D12. No Alt+Tab entry.
8. **Screens and activities.** Docking moves icons with screen 0 as Plasma does. Switching to Study shows Study's settings and profile. Hot-plug within a second.
9. **Look and speed.** ME1 hover and selection cards, legible labels on the video wallpaper. `AnimationDurationFactor=0` makes any fades instant. RSS and CPU at rest similar to the launcher at rest.
10. **Robustness.** `pkill -x normandy-files` → icons stay (read-only) and come back fully after D-Bus activation. `enabled = off` closes every surface within a second.

**Way back**
1. `enabled = off` in `desktop.conf` (live) or `normandy stop desktop` / `pkill -x normandy-deskto`.
2. Undo Plasma's filter in its own Desktop and Wallpaper dialog.
3. If plasmashell misbehaves: `systemctl --user stop plasma-plasmashell`, restore the two backed-up files, `systemctl --user start plasma-plasmashell`.
4. Our state is only in `~/.config/normandy-shell/desktop*.conf`; delete those two to start the import again.

### Critical Files for Implementation
- ~/Projects/normandy-shell/scratch/desktop-proto-own/src/grid.rs (and `items.rs`, `watch.rs`, `gui.rs` alongside it: the base being promoted into `desktop/`)
- ~/Projects/normandy-shell/launcher/src/view.rs (card art, `Icons`, `with_kde_fallbacks`, `wrap_lines`, `blit` to extract into `common/`)
- ~/Projects/normandy-shell/menu/src/main.cpp (Overlay / focus / JSON-menu code to share with the new `normandy-files` target) and ~/Projects/normandy-shell/menu/CMakeLists.txt
- ~/Projects/normandy-shell/common/src/kde_settings.rs (`parse_kconfig`, new `SingleClick` and unescape; the appletsrc reader builds on it)
- ~/Projects/normandy-shell/launcher/src/lib.rs (module, guard name, D-Bus control, `OnDemand` and the proven `set_input_region` pattern at :497-508), with ~/Projects/normandy-shell/common/src/tasks/kde.rs and ~/Projects/normandy-shell/common/src/tasks/registry.rs as the client and output-order patterns