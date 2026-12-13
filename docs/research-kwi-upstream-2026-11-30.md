# Kwi upstream vs our fork, and what still blocks the Konsole handover (2026-11-30)

Sources: section 1 is verified by the main session (git history of `scratch/kwi-src` after the 0012 rebase, and the GitLab API for
MRs/issues, project 29125, read 2026-11-30). Section 3 is Gemini Neon's code reading of `scratch/kwi-src` (its links point there); its
upstream column is as of 2026-11-21 except where section 1 updates it.

## 1. Upstream since our old base 352a3c1 (2026-11-21) — verified

- master is now `eead9fc` (still version 0.1.80, no new release tag). 29 commits, almost all translation syncs. Real changes:
  `197970d` new instances can open as tabs (new key `OpenNewInstancesInTabs`, Behavior group); `432d7ec` window-size settings moved
  under Behavior; `2b2ec2a` text runs split by cell foreground style (renderer); `dd59a3f` Flatpak allows bitmap fonts; metainfo.
- Our fork is already rebased onto `eead9fc` (done while building 0012; one conflict in `TerminalSettings.cpp`).
- **Open MRs that overlap our patches:**
  - [!19](https://invent.kde.org/utilities/kwi/-/merge_requests/19) "Terminal: Use the bright palette for bold ANSI foregrounds" and
    [!21](https://invent.kde.org/utilities/kwi/-/merge_requests/21) "Terminal: Honor 'faint' colors in color schemes": together they
    are what our **0011 KonsoleIntensity** does. When both merge, 0011 can probably be dropped (check that the default is on, or what key
    switches it).
- Other open MRs (not ours): !23 settings-window teardown fix, !22 mouse motion only on cell change, !20 hide the scrollbar, !17 (draft)
  terminfo, !11 (draft) size-change hint, !9 shell containers, !8 custom cursor colour.
- Open issues: #17 terminfo, #18 split panes, #19 tab tear-off, #20 a way to set the default terminal KPart, #21 advanced typography
  (our 0002 FontStyle would fit), #22 session save/restore, #23 RTL/BiDi, #3 action duplication.
- **Nothing else of ours is done or in review upstream** (0001 wallpaper, 0002 font style, 0003 badge, 0004 tab colour, 0005 middle-click
  clipboard, 0006 semantic click, 0007 tests, 0008 cursor smear, 0009 Konsole cursor width, 0010 scrollbar fill, 0012 key claim).
- 0004 `TabColor`: the owner's value has alpha 0, which draws nothing, so the patch is droppable for this owner (Neon's finding).

## 2. Watching upstream from now on

`git -C scratch/kwi-src fetch origin` then `git -C scratch/kwi-src log --oneline normandy..origin/master` shows what is new; the MR list:
`curl -s "https://invent.kde.org/api/v4/projects/29125/merge_requests?state=opened" | jq -r '.[] | "!\(.iid) \(.title)"'`.

## 3. Konsole handover gaps for this owner (Neon, ranked by daily impact; code links into scratch/kwi-src)

1. **Dolphin's terminal panel and Kate** use `konsolepart` by name. Kwi ships `kwipart`, which reads the same `kwiterminalrc`, so all
   our settings would apply there, but there is no supported way to make Dolphin/Kate load it (upstream issue #20).
2. **Default terminal**: `kdeglobals` `TerminalApplication=kwi` / `TerminalService=org.kde.kwi.desktop` and Dolphin's "Open Terminal Here"
   work (`--workdir`, `-e`, `--new-tab`, `--hold`, `-T`). Gaps: scripts that call `konsole --workdir/--profile/--layout` still start Konsole;
   no Konsole D-Bus session API.
3. **Split panes**: none (issue #18).
4. **Keyboard**: 0012 fixes the standalone app, but Kwi's own defaults still take keys TUIs use (F3 / Shift+F3 find, Alt+1..9, Shift+Left/
   Right, Ctrl+Tab, Shift+F10) unless unbound in Settings > Keyboard; the KPart path negotiates only single-modifier keys and does not use
   0012's list; TERM is `xterm-256color` (issue #17, draft !17).
5. **Session restore** across logins: none (issue #22).
6. **Search**: no regex / case / whole-word toggles.
7. **Scrollback**: in-memory (compressed, capped); no disk-backed history like Konsole's.
8. **Profiles**: launch presets only (command, directory, environment); no per-profile look, no Konsole profile import.
9. **URL hints**: no numbered link overlay (Konsole's UrlHintsModifiers); KIO opening and path detection already match.
10. Activity/silence notifications already match Konsole; lower-impact: tab tear-off (#19), no menu bar, no Sixel.
