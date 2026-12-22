# ytm-rs-normandy: our fork of ytm-rs (Aeri), upstream plus a local music library

`ytm-rs-normandy` builds the pinned upstream release of ytm-rs (`https://github.com/grapedjuice/ytm-rs`; the app
calls itself **Aeri** since 0.5.0, while its package, binary, desktop file and data folder are still `ytm-rs`) and
applies the numbered `0*.patch` files in `prepare()`. It `provides` and `conflicts` with `ytm-rs`, so pacman offers
to remove the stock package when this one is installed.

Rule since 0.5.0: upstream's behaviour wins. The patches carry only what upstream doesn't have: the **local music
library**. The songs under one watched folder (the system Music folder, or the one named in Settings › General ›
Local music) appear in **Library › Local music** as albums and as one list, open the app's normal album page, and
play and queue like any song, from their files (see "Local music" below). Dropped at 0.5.0: the Normandy update
notice and the app-icon toggle (set Settings › App icon to Classic instead: then upstream leaves the menu entry's
icon alone). The MPRIS loop and shuffle patch went earlier, at 0.4.2: upstream has them.

Upstream's release build (`linux/arch.sh`, and the `.github/workflows/release.yml` Arch job) installs the app in
`/usr/lib/ytm-rs` with a `pacman.txt` marker beside it; the app then only announces new versions, it never replaces
itself. This PKGBUILD follows that recipe: the same layout, dependencies, licences and marker text.

## Build and install (you run this)

```
cd packaging/ytm-rs-normandy
makepkg -si
```

`-s` lets pacman install a missing build dependency (sudo). Or install the package that was already built:

```
sudo pacman -U scratch/ytm-rs-makepkg/pkg/ytm-rs-normandy-<epoch>:<pkgver>-<pkgrel>-x86_64.pkg.tar.zst
```

pacman asks "ytm-rs-normandy and ytm-rs are in conflict. Remove ytm-rs?": answer yes. Quit ytm-rs before replacing
it. The package file name carries the epoch (`ytm-rs-normandy-1:0.5.0-1-x86_64.pkg.tar.zst`); use the name makepkg
printed rather than the placeholders. `makepkg` builds into `scratch/ytm-rs-makepkg/pkg/` when you use the command
below.

Built without installing it (what the updater does):

```
BUILDDIR=$PWD/scratch/ytm-rs-makepkg/build \
PKGDEST=$PWD/scratch/ytm-rs-makepkg/pkg \
SRCDEST=$PWD/scratch/ytm-rs-makepkg/src \
LOGDEST=$PWD/scratch/ytm-rs-makepkg/log \
makepkg -D packaging/ytm-rs-normandy --force --nodeps
```

Undo: install the stock package again, `sudo pacman -U <the stock ytm-rs package>`, or `yay -S ytm-rs`. Either
conflicts with this one and replaces it.

## Updating

```
bash scripts/ytm-rs-update.sh check         # newest stable upstream tag; exit 10 when it is newer
bash scripts/ytm-rs-update.sh update        # rebase, re-export the patches, set pkgver, rebuild
```

`update` works in the clone `scratch/ytm-rs` (override with `YTM_SRC`) on branch `normandy`: it runs
`git rebase --onto v<new> v<old> normandy`, re-exports the patches with
`git format-patch -N --zero-commit --no-signature`, sets `pkgver` (and `pkgrel=1`, keeping `epoch`) in the
PKGBUILD, downloads the new tarball into `scratch/ytm-rs-makepkg/src`, refreshes `sha512sums`, then builds the
package. It never installs and never pushes; it prints the `sudo pacman -U` command to run after quitting ytm-rs.
`--dry-run` prints the steps, `--no-build` stops before makepkg.

If a patch no longer applies, the rebase stops on the commit and the script names the patch (its number and
subject), the conflicting files and the exact next steps: resolve them, `git -C scratch/ytm-rs add` them,
`git -C scratch/ytm-rs rebase --continue`, then `bash scripts/ytm-rs-update.sh export` and
`bash scripts/ytm-rs-update.sh build`. Nothing is forced. `export` recomputes `pkgver` from the tag the branch now
sits on, so it is safe after a manual conflict resolution.

Upstream's numbering is unusual: 0.3.4 was followed by a joke 2.0.x series and then by 0.4.0. The script ignores
every `v2.0.*` tag and every nightly, and only considers `vX.Y.Z`. The Arch package uses `epoch=1` from 0.4.0 on
(upstream's own `linux/arch.sh` does the same), which makes it sort after 2.0.x.

## Patches

| Patch | What it adds |
|---|---|
| `0001-Local-library-songs-under-one-music-folder-with-thei.patch` | `src/local.rs`: reads the audio files under one folder for their tags, length and cover (only the start of each file), caches them by size and modification time in `local-library.json`, groups them into albums; Ogg and Vorbis decoders switched on in `Cargo.toml` (the lockfile gains `symphonia-codec-vorbis`). Because Cargo features apply to the whole build, `look` in `stream.rs` refuses a codec without a name here, so an audio source's Vorbis file is still turned away as upstream does |
| `0002-Local-library-a-local-song-plays-from-its-file-and-Y.patch` | a `local:` song plays from its memory-mapped file (`Shared::from_file`, one decoder branch in `stream.rs`, an early return in `find_stream` before downloads, audio sources, the kept copy and YouTube); one guard in the backend keeps likes, ratings, saving to the library, YouTube playlists, downloads, radio, comments, the album lookup and play reports away from it, and `heatmap::fetch` never sends a `local:` id |
| `0003-Library-a-Local-tab-with-the-music-in-your-music-fol.patch` | Library › Local music (albums grid and a songs list, scan progress, Scan again, Open folder), Settings › General › Local music, local albums answered as album pages by the backend, `file://` covers in the image loader, and `YTM_PAGE=local` (upstream's switch for test runs) opening the tab |
| `0004-Local-library-a-saved-library-loads-at-launch-withou.patch` | fix: the second start after a scan froze before the window showed (loading the saved library took the library's lock twice on one thread); the albums are now built without reading the lock, and the regression test loads a saved library with covers under a timeout |

The patches are `git format-patch` output of the `normandy` branch of `scratch/ytm-rs`; `--zero-commit` and
`--no-signature` keep their bytes (and so their sums) stable across re-exports. If a patch changes, update
`sha512sums` (`sha512sum 0*.patch`), which `scripts/ytm-rs-update.sh export` does for you.

Cargo in the clone: run it through `bash scripts/cargo-in-clone.sh scratch/ytm-rs <subcommand> ...`. It adds a
`[workspace]` line to the clone's `Cargo.toml` for that run only (it stops cargo from treating `scratch/ytm-rs` as a
member of normandy-shell's workspace) and takes it out again, so it never lands in a patch. `prepare()` appends the
same line to the extracted tarball for the same reason; the lockfile is unchanged.

## What the in-app update message says

Upstream's `src/update.rs` finds `pacman.txt` beside the binary (`/usr/lib/ytm-rs/pacman.txt`) and then announces a
new version instead of replacing itself, with upstream's own text: download the new package and install it with
`sudo pacman -U`. **Don't follow it for this build:** upstream's package replaces this one and the Local tab goes with
it. This build updates through `sudo pacman -Syu` from the local `[normandy]` repo, which `scripts/fork-update.sh`
fills. (The Normandy wording of that notice was dropped at 0.5.0, to keep upstream's text.)

## Build notes

- `options=('!debug' '!lto')`. The `!lto` is required: makepkg otherwise compiles the C libraries (QuickJS,
  liblzma) with `-flto=auto`, and this app's fat Rust LTO then links those bitcode objects through its own archives
  without extracting their symbols (`undefined symbol: JS_Eval`, `lzma_code`, ...). Upstream's release workflow
  marks its Arch build `continue-on-error` for the same reason.
- No `check()`: the tests need a desktop session (a vault keyring round trip and a display). Run
  `cargo test --release --locked` in `scratch/ytm-rs` instead.
- The build is the upstream release build: `cargo build --release --locked`, stable Rust, no `YTM_NIGHTLY` (that
  is only set for nightlies).

## Licence

ytm-rs is **GPL-3.0-only**, and so are these patches and this package: they are modifications of ytm-rs and stay
under its licence. The rest of normandy-shell is Apache-2.0; that does not reach into the patched ytm-rs code.
The package installs upstream's `LICENSE` as `/usr/share/licenses/ytm-rs-normandy/LICENSE`.

## Local music

What it does: **Library › Local music** lists what the scan found as **Albums** (cards that open the normal album
page) or as **Songs** (one list, with Play, Shuffle, search and sort). It needs no sign-in. The scan runs on a
thread at launch (what was found last time is listed at once; only new or changed files are read again) and
**Scan again** repeats it. The watched folder is the system Music folder unless **Settings › General › Local
music** names another. The Download folder is left out: those songs are in Library › Downloads.

Albums are grouped by their album and album-artist tags (a two-disc album in two folders is one album); a file
with an album tag and no album artist goes with the files of that album in the same folder; a file with no album
tag goes with the files of its folder, named after it. Your files are never changed.

Formats: MP3, AAC/M4A/M4B, FLAC, Ogg Vorbis, WAV and ALAC. Ogg Opus isn't played yet.

What it doesn't do (yet): a local song's row still shows the YouTube-only items (heart, Add to playlist, Download,
Start radio); they answer with a toast instead of doing anything. **Planned next:** editing an album's or song's
name, artist, cover and order (kept in a data file, your audio files untouched), and playlists stored on this
computer that can mix local and web songs.
