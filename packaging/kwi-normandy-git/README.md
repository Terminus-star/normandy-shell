# kwi-normandy-git: our fork of Kwi (git master plus the features of the Konsole profile)

`kwi-normandy-git` builds KDE's **latest git master** of Kwi (`https://invent.kde.org/utilities/kwi.git`, no pinned
commit) and applies numbered patches in `prepare()`. It `provides` and `conflicts` with `kwi` and `kwi-git`, so it
replaces the AUR `kwi`: pacman offers to remove it when this package is installed. Every patch adds a new key to Kwi's
`~/.config/kwiterminalrc`; each key's default reproduces upstream Kwi, so the fork behaves like stock Kwi until you set
a key.

The patches were rebased onto upstream master of 2026-12-11 (`5beb82b`, version 0.2.80). master needs
libghostty-vt 1.0.2, which Arch does not ship, so the PKGBUILD builds it with `zig` exactly like the AUR `kwi` did and
links it statically. Because the source is a moving target, a future master can make a patch stop applying: then
`prepare()` fails and the `normandy` branch in `scratch/kwi-src` has to be rebased (see Patches).

## Build and install (you run this)

```
cd packaging/kwi-normandy-git
makepkg -si
```

`-s` lets pacman install the `zig` build dependency (sudo). Or install the package that was already built:

```
sudo pacman -U scratch/kwi-makepkg-git/pkg/kwi-normandy-git-<pkgver>-<pkgrel>-x86_64.pkg.tar.zst
```

pacman asks "kwi-normandy-git and kwi are in conflict. Remove kwi?": answer yes. Then the AUR leftovers can go:
`rm -r ~/.cache/yay/kwi` (the yay build folder; irreversible but regenerable).

Undo: `yay -S kwi` (the AUR release package conflicts with this one, so it replaces the fork).

## Updating to a newer master

```
git -C scratch/kwi-src fetch upstream
git -C scratch/kwi-src rebase upstream/master normandy
bash scratch/kwi-build/export-patches-git.sh
sha512sum packaging/kwi-normandy-git/0*.patch      # put the sums into the PKGBUILD
```

then `makepkg -si` again (the version is `0.1.80.r<commit count>.g<hash>`, so pacman sees newer master as an upgrade).

## Patches

| Patch | What it adds |
|---|---|
| `0001-Add-a-configurable-terminal-wallpaper.patch` | `WallpaperPath`, `WallpaperOpacity`, `WallpaperFillMode`, `WallpaperAnchorX/Y` |
| `0002-Add-a-FontStyle-setting-for-a-named-font-face.patch` | `FontStyle` (for example `Medium`) |
| `0003-Add-a-text-badge-in-the-top-right-corner-of-each-ter.patch` | `BadgeText`, `BadgeFontFamily`, `BadgeFontSize`, `BadgeColor`, `BadgeTransparency`, `BadgeTextOnly` |
| `0004-Add-a-TabColor-setting-for-a-colour-bar-on-every-tab.patch` | `TabColor` |
| `0005-Add-a-MiddleClickPastesClipboard-setting.patch` | `MiddleClickPastesClipboard` |
| `0006-Add-a-SemanticInputClick-setting.patch` | `SemanticInputClick` (click in the command line moves the cursor) |
| `0007-Test-the-middle-click-and-semantic-click-settings.patch` | two autotests for 0005 and 0006 |
| `0008-Add-an-AnimatingCursor-setting.patch` | `AnimatingCursor` (Konsole's animated cursor: a 200 ms smear when the cursor moves) and its autotests |
| `0009-Add-a-KonsoleCursorWidth-setting.patch` | `KonsoleCursorWidth` (beam, underline and unfocused block as thick as in Konsole) and its autotests |
| `0010-Fill-the-scrollbar-strip-with-the-wallpaper-and-sche.patch` | no key: with a wallpaper the scheme colour and the image now also fill the scrollbar strip (it was see-through, a gap on the right) |
| `0011-Let-the-terminal-keep-every-key-that-is-not-a-Kwi-sh.patch` | no key: the standalone app's terminal now keeps every key that is not bound to a Kwi action (Alt+Left/Right were taken by Kirigami's Back/Forward shortcuts); `TerminalView.reservedShortcuts` is filled from the action collections and passed to every split pane, and an autotest |
| `0012-Use-Konsole-s-default-shortcuts-where-Kwi-differs.patch` | no key: Kwi's default shortcuts follow Konsole where they differed (Full Screen F11, Reset Zoom Ctrl+Alt+0, Copy also Ctrl+Ins, Alt+0 = tab 10) plus the owner's Konsole customisations (Select All Ctrl+A, no key for Close Tab), in the app and the KPart |
| `0013-Allow-kitty-images-by-file-path-and-by-temporary-fil.patch` | no key: kitty graphics by file path (t=f) and by temporary file under /tmp (t=t) are allowed, as in Ghostty and kitty, so Claude Code's show-your-work pictures and video frames draw; shared memory stays off |
| `0014-Draw-right-to-left-text-in-visual-order-with-Arabic-.patch` | rows with Arabic or Hebrew are drawn in reading order, Arabic shaped and joined (Bidi.cpp, GridShaper) |
| `0015-Draw-each-right-to-left-word-in-one-piece-so-joined-.patch` | each right-to-left word is drawn as the font shapes it, so joined letters touch |
| `0016-Map-pointer-columns-back-through-the-bidi-order.patch` | clicks, selection, links and accessibility on those rows hit the letter drawn under the pointer; `biditest` |
| `0017-Add-a-setting-for-showing-right-to-left-text-in-read.patch` | `BidirectionalText` (Settings > Appearance > Text, "Show right-to-left text in reading order"); the KPart reports it as `BidiRenderingEnabled` |
| `0018-Test-that-mouse-selection-follows-the-bidi-order.patch` | an autotest for 0016 |
| `0019-Test-the-kitty-transfer-media-that-the-file-path-pat.patch` | no key: upstream's image test still expected file and temporary-file transfers to be refused; it now checks that 0013 allows them and that shared memory stays refused |

The old `0011` (`KonsoleIntensity`) was dropped on 2026-12-11: upstream now has `BoldTextStyle` (Settings > Appearance >
Bold text) and reads a scheme's Faint colours. `BoldTextStyle=BoldFontAndBrightColors` is Konsole's behaviour. The
0014-0018 commits are meant for an upstream merge request.

The patches are `git format-patch` output of the `normandy` branch of a clone of upstream Kwi
(`scratch/kwi-src`); `scratch/kwi-build/export-patches-git.sh` re-exports them. After changing a patch, update
`sha512sums` in the PKGBUILD (`sha512sum 0*.patch`). Note: `format-patch` writes the patch count into every subject (`[PATCH 3/11]`) and re-wraps long subjects,
so a plain re-export changes the bytes of the older patches when a new one is added. After a rebase every patch changes
anyway: re-export all of them and update every sum (`bash scratch/kwi-build/check-sums.sh` lists the ones that differ).

## Feature table

Konsole column: what Konsole 's source does (KDE/konsole master, read with `gh api`). Kwi column: `has` = upstream Kwi
(0.1.0 and master of 2026-11-21) already does it, `patched` = this folder adds it, `not feasible` = see the reasons below the table.

| Item (Konsole profile / konsolerc) | Konsole behaviour | Kwi status |
|---|---|---|
| Font `JetBrainsMono Nerd Font Mono`, 9 pt | the terminal font | has: `FontFamily`, `FontPointSize`, `UseSystemFont=false` |
| Font weight 500, style `Medium` | `Font=` carries weight and style name; the Medium face is used | patched (0002): `FontStyle=Medium`. Kwi selects the named face and sets its weight (500); bold cells use the next heavier weight |
| `ColorScheme=DarkPastels` | colours of the scheme | has, but the key value differs: Kwi's `ColorScheme` is an id, not a bare name. A bare `DarkPastels` is not a valid id, so Kwi silently falls back to the desktop palette (Breeze ANSI colours, KDE `ForegroundNormal` as text colour). Use `ColorScheme=konsole:DarkPastels.colorscheme` (stock copy in `/usr/share/kwi/color-schemes/stock/`, same colour values as the Konsole copy; Kwi ignores the `Bold=`, wallpaper and other non-colour keys) |
| scheme `Bold=true`/bold text, `ForegroundIntense`, `Color0..7Intense`, `ForegroundFaint`, `Color0..7Faint` | `Screen::updateEffectiveRendition`: bold text on the default or an ANSI 0-7 colour uses the Intense entry (unless also faint); faint (and not bold) uses the Faint entry; 256-colour and RGB text is never dimmed | has (since 2026-12): `BoldTextStyle=BoldFontAndBrightColors` in `[Appearance]` (Settings > Appearance > Bold text); upstream also uses a scheme's Faint colours. Replaces the old patch 0011 `KonsoleIntensity` |
| right-hand strip next to the grid (scrollbar width, 17 logical px here) | the text grid has the same columns as Kwi; the strip is painted, not see-through | patched (0010): the scheme colour and the wallpaper fill the whole pane, so the strip is no longer transparent. Not a setting: it only acts when a wallpaper is set |
| Scheme `Wallpaper=.../Alliance_bg.jpg`, `FillStyle=Crop`, `WallpaperOpacity=1`, `Anchor=0.5,0.5`, `WallpaperFlipType=NoFlip` | image drawn over the scheme background, behind the text; Crop scales to cover and cuts the overflow around the anchor | patched (0001): `WallpaperPath`, `WallpaperFillMode=crop`, `WallpaperOpacity`, `WallpaperAnchorX/Y`. Flip is not implemented (NoFlip is the owner's value). With a wallpaper the view's own background is left see-through and the scheme colour is drawn under the image |
| `Opacity=1` (window) | opaque window | has: `BackgroundOpacity` (default 1) |
| `TabColor=209,203,179,0` | a coloured bar under the tab title. The tab bar only paints it when the colour is valid **and alpha > 0** (`DetachableTabBar::paintEvent`), so this value paints **nothing** in Konsole | patched (0004): `TabColor`, same rule (alpha 0 or empty draws nothing, so the owner's value is a no-op in both) |
| `TabActivityColor=209,203,179,0` | text colour of a tab with new activity | has (different mechanism): Kwi already tints the title of a tab with unread output (50/50 blend of text and active colour). No key added |
| Badge: `BadgeEnabled=true`, `BadgeText=N7`, `BadgeFontFamily=SLIDER`, `BadgeTextOnly=true` | `drawBadge()`: bold text, 12 pt (`BadgeFontSize`), colour red (`BadgeColor`), alpha 180/255 (`BadgeTransparency`), 16 px from the top-right corner (left of the scrollbar). Text only, or on a rounded rectangle | patched (0003). Same defaults. `BadgeText` empty = disabled (there is no separate enable key). The font `SLIDER` is installed (`/usr/local/share/fonts/s/SLIDER.ttf`, family name `Slider`; Qt matches family names case-insensitively) |
| `CursorShape=1` (beam), `BlinkingCursorEnabled=true` | beam cursor, blinking | has: `CursorStyle=beam`, `CursorBlinking=true` (already in your rc) |
| `AnimatingCursorEnabled=true` | on every cursor position change a 200 ms (OutCubic) animation morphs a four-point polygon from the WHOLE previous cell (Konsole passes the full cell rect as the old rectangle), sheared by `clamp(-dx*0.015, ±0.25)` and tapered by `clamp(dy*0.02, ±0.3)`, to the new cursor shape (beam: a thin strip at the left; underline: a bottom strip; block: the cell); the polygon is filled with the cursor colour | patched (0008): `AnimatingCursor=true` in `[Terminal]`. Same maths and timing; drawn as one extra antialiased geometry node (opaque core plus a one pixel alpha fringe) below the text, in the cursor colour or, when none is set, the cell foreground, only while the view has focus and shows the cursor, and not on the first frame, resize/zoom or a user scroll. The smear starts as a full-size cell and shrinks into the beam or underline, exactly like Konsole |
| cursor thickness: beam and underline `qMax(fontWidth / 12.0, 1.0)` logical px (`TerminalPainter::drawCursor()`), the unfocused block an outline of that width | at the cell's left edge (beam), the bottom (underline) or inside the cell (outline) | patched (0009): `KonsoleCursorWidth=true` in `[Terminal]`. Same width (a twelfth of the cell width, at least 1 logical px), rounded to whole device pixels so it stays crisp; the animated cursor ends in the same width. Without it Kwi draws the font's line width (0.5 logical px, 1 device px, at scale 2 with JetBrainsMono 9 pt, where Konsole draws 1 logical px = 2 device px) |
| `Command=/bin/bash` | profile starts bash | has, by configuration (your login shell is zsh): make a Kwi launch preset, see below |
| `SemanticInputClick=true` | a left click in the line being edited (OSC 133 input area, `replMode == REPL_INPUT`, no Ctrl) moves the cursor by sending cursor keys. Needs shell integration that emits OSC 133 | patched (0006): `SemanticInputClick`. Uses libghostty's per-cell semantic content (input vs prompt vs output), acts on the cursor's own (wrapped) line, sends Left/Right in the terminal's current cursor-key mode. Needs OSC 133 marks from the shell, as in Konsole (bash does not emit them by default, see below) |
| `SemanticUpDown=false` | off: Up/Down are not converted to Left/Right | has (Kwi never converts them) |
| `MiddleClickPasteMode=1` | enum: 0 = paste the X11 selection, 1 = paste the clipboard | patched (0005): `MiddleClickPastesClipboard=true` |
| `AutoCopySelectedText=true` | copy selection to the clipboard when selecting | has: `CopyOnSelect=true` (already in your rc) |
| `UnderlineFilesEnabled=true` | file names are underlined when hovered | has: Kwi always decorates links on hover, and it detects file paths (absolute paths, `~/`, and relative paths that exist in the session's directory) |
| `HistoryMode=2` | unlimited history | has: `ScrollbackLines=-1` is Kwi's default |
| `BellMode=0` | enum: 0 = system beep, 1 = notification, 2 = visual, 3 = none | has, approximately: Kwi pulses a visual frame on the terminal and, when the terminal is not focused, sends a notification with the `bell-window-system` sound. A beep for a focused terminal is not played; no key added (on Wayland `QApplication::beep()` does nothing, which is what Konsole's system beep would be) |
| `LineNumbers=1` | line numbers shown next to rows while URL hints are shown | not feasible, see URL hints |
| `UrlHintsModifiers=134217728` (`Qt::ControlModifier`), `ReverseUrlHints=false` | holding Ctrl numbers every link in the view; pressing the number opens it | not feasible in a small patch: Kwi has Ctrl+click on links (and `links()` for a menu), but no API that returns link positions. Hints need the position of every link (new C++ on top of two link detectors), an overlay with labels, key handling for the digits and the row numbers: well over 150 lines in the renderer-facing code. Ctrl+click already opens links |
| `DimWhenInactive=false` | no dimming | has (Kwi does not dim) |
| `AntiAliasFonts=true` | anti-aliased text | has |
| konsolerc `FocusFollowsMouse=true` | focus moves between **split views** when the mouse moves over them | not applicable: Kwi has no split panes (a window shows one terminal; tabs only) |
| konsolerc `TabBarVisibility=AlwaysShowTabBar` | tab bar always visible | has: `AutoHideTabBar=false` (Kwi's default, in your rc) |
| konsolerc `CloseTabOnMiddleMouseButton=true` | middle click closes a tab | has (Kwi always closes a tab on middle click) |
| konsolerc `NewTabButton=true` | "new tab" button in the tab bar | has (Kwi always shows `newTabButton` in the tab bar) |
| konsolerc `MenuBar=Enabled` | classic menu bar | has, differently: Kwi uses a hamburger menu, and a global/platform menu bar when the desktop provides one. No setting |
| konsolerc `ShowPasteHugeTextWarning=false` | no warning for huge pastes | has: Kwi has no huge-paste warning; `ConfirmMultilinePaste=false` is already in your rc |

## Lines for `~/.config/kwiterminalrc`

Your current file already has the Appearance, Behavior and Terminal keys that Kwi supports. Add (the patched Kwi
reads them; stock Kwi ignores unknown keys):

```
[Appearance]
BoldTextStyle=BoldFontAndBrightColors
BidirectionalText=true
ColorScheme=konsole:DarkPastels.colorscheme
BadgeFontFamily=SLIDER
BadgeText=N7
BadgeTextOnly=true
FontStyle=Medium
TabColor=209,203,179,0
WallpaperPath=~/Pictures/YoRHa/Alliance_bg.jpg

[Behavior]
MiddleClickPastesClipboard=true
SemanticInputClick=true

[Terminal]
AnimatingCursor=true
KonsoleCursorWidth=true
```

(`WallpaperOpacity=1`, `WallpaperFillMode=crop`, `WallpaperAnchorX/Y=0.5` and the badge colour/size/transparency are
already the defaults and match Konsole.)

Other keys:

| Key | Values | Default |
|---|---|---|
| `WallpaperPath` | file path (`~` is expanded) or `file:` URL; empty = none | empty |
| `WallpaperOpacity` | 0 to 1 | 1 |
| `WallpaperFillMode` | `crop`, `fit`, `stretch`, `tile`, `center` | `crop` |
| `WallpaperAnchorX`, `WallpaperAnchorY` | 0 to 1 (0.5 = middle), used by crop, fit and center | 0.5 |
| `FontStyle` | a style name from `fc-list`, for example `Medium`, `SemiBold`; empty = regular | empty |
| `BadgeText` | text; empty = no badge | empty |
| `BadgeFontFamily` | family; empty = the terminal font | empty |
| `BadgeFontSize` | points, 1 to 200 | 12 |
| `BadgeColor` | `r,g,b[,a]` (0 to 255), a colour name or `#rrggbb` | `255,0,0` |
| `BadgeTransparency` | alpha 0 to 255 | 180 |
| `BadgeTextOnly` | true/false | false |
| `TabColor` | `r,g,b,a` (0 to 255); alpha 0 or empty draws nothing | empty |
| `MiddleClickPastesClipboard` | true/false | false |
| `SemanticInputClick` | true/false | false |
| `AnimatingCursor` (group `[Terminal]`) | true/false | false |
| `KonsoleCursorWidth` (group `[Terminal]`) | true/false | false |
| `BidirectionalText` | true/false | false |

Notes:

- The wallpaper only shows through the terminal view because the patch makes the view's own background see-through
  while a wallpaper is loaded. If the file is missing or cannot be read, nothing changes. The scheme colour is drawn
  under the image, so `WallpaperOpacity` below 1 blends the picture with the scheme background, as in Konsole.
- `Command=/bin/bash`: create `~/.local/share/kwi/presets/bash.preset` with
  `[General]` `Format=KwiLaunchPreset` `Version=1` `Name=Bash` and `[Launch]` `Command=/bin/bash`
  `DirectoryMode=Current`, then set `DefaultPreset=Bash` under `[Presets]` in `kwiterminalrc`
  (or make the preset in Settings > Presets and pick it as the default).
- `SemanticInputClick` needs the shell to emit OSC 133 marks. For bash, put the prompt start `\[\e]133;A\a\]` at the
  beginning of `PS1` and the input start `\[\e]133;B\a\]` at its end (see `scratch/kwi-build/test-bashrc` for a working
  example). Without the marks the click does nothing.
- Settings that are only in the config file do not appear in Kwi's Settings dialog.
