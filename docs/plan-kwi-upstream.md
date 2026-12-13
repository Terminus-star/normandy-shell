# Plan: upstream our Kwi work, starting with bidi (right-to-left text)

## Context
We carry 19 patches on Kwi (`packaging/kwi-normandy-git/`, branch `normandy` in `~/Projects/normandy-shell/scratch/kwi-src`,
base `5beb82b`). Carrying them means rebasing every time upstream moves, and upstream just added split panes. Sending the
good ones upstream ends that work for those patches, and gives Kwi users RTL support (upstream issue #23, still open;
nothing like it in any open MR).

Owner's choices (2026-12-13): **bidi goes first**, and **I draft the commit and MR texts, then you rewrite them**.

Rules that apply (from the 2026-12-11 research, `docs/learning-notes.md:7402`):
- KDE Commit Policy: no AI tool as author or `Co-authored-by`.
- KDE's GitLab guide advises against AI-written commit messages, which is why you rewrite my drafts.
- One fix or feature per commit; imperative title plus why; SPDX lines in every new file.
- Kwi merges via MRs on invent.kde.org from a fork, kept linear.

The bidi commits are already clean: authored by you, with your SPDX lines on `Bidi.cpp/.h` and `biditest.cpp`, and no AI
trailer. The trailer (`cfa7826`), the `normandy-shell` authors and the wrong SPDX lines only affect the later batches.

## Steps (bidi MR)
Steps 1–4 are mine and local only. Nothing is pushed or posted without your explicit OK.

1. **Fresh base, separate branch.**
   - Fetch upstream in `scratch/kwi-src`.
   - Create branch `upstream/bidi` from the new `origin/master`; `normandy` and the installed package stay untouched.
2. **Cherry-pick the bidi series as 4 commits:**
   - `0531790` (0014): visual order and Arabic shaping.
   - `60500b5` (0015): each RTL word drawn in one piece.
   - `38ed807` + `63cdb79` (0016 + 0018): pointer columns mapped through the bidi order, with its test folded in.
   - `dc4b40f` (0017): the reading-order setting.

   Risks:
   - They were written on top of 0001–0013. Any place they lean on those patches (`TerminalSettings`, the renderer
     changes) has to be cut loose, so each commit builds on plain upstream.
   - Conflicts with the new panes code are likely.
3. **Build and test each commit on its own** (so it bisects cleanly):
   - build into `scratch/kwi-build/upstream-bidi/`;
   - run `ctest`, including `biditest` and the selection test;
   - run the built Kwi with an Arabic and Hebrew sample, to see shaping, word joins, selection, and the setting on and off.
4. **Drafts for you to rewrite** in `scratch/kwi-upstream/bidi/`:
   - a factual change list and a draft message per commit;
   - a draft MR description (what, why, how it was tested, screenshots, a link to #23, and a one-line note that AI
     helped, as MR !27 did; that note goes in the MR text only, never in commits);
   - a short draft Matrix message for `#kwi:kde.org` that asks Eike whether he wants bidi and what the default should be.
5. **You:**
   - send the Matrix message;
   - make an invent.kde.org account with 2FA and fork `utilities/kwi`;
   - rewrite the commit messages, which I then amend in (`git commit --amend`, one per commit).
6. **Push and open the MR**, after your explicit OK:
   - push `upstream/bidi` to your fork;
   - open the MR with your rewritten text, by `glab` or the web page.
7. **Review loop:** I make the changes reviewers ask for on `upstream/bidi` and you approve each push. Once merged, I
   drop 0014–0018 from `packaging/kwi-normandy-git/` at the next rebase.

## Later batches (one MR each, after bidi; each needs its own go-ahead)
| Order | MR | Patches | Clean-up first |
|---|---|---|---|
| 2 | Terminal keeps every non-Kwi key | 0011 | set your name as author; fix the SPDX lines in `ReservedShortcuts.cpp/.h` (they name Eike) |
| 3 | Middle-click pastes clipboard | 0005 + its half of 0007 | author |
| 4 | Click in the command line moves the cursor | 0006 + its half of 0007 | author |
| 5 | Font style setting | 0002 | author; check against issue #21 |
| 6 | Konsole default shortcuts | only the Konsole-matching part of 0012 | author |
| 7 | Animated cursor, cursor width | 0008, 0009 | ask first; fix the SPDX lines in `CursorTrail.h` and `cursortrailnodetest.cpp` |

Kept local:
- **0001 + 0010 wallpaper:** comment on the open MR !26 instead.
- **0003 badge, 0004 tab colour:** personal.
- **0013 + 0019 kitty file paths:** upstream refuses these on purpose; remove the AI trailer in `cfa7826` anyway.

## Files
- `~/Projects/normandy-shell/scratch/kwi-src`: new branch `upstream/bidi` only.
- `~/Projects/normandy-shell/scratch/kwi-build/upstream-bidi/`: new build folder.
- `~/Projects/normandy-shell/scratch/kwi-upstream/bidi/`: new folder for the drafts.
- `~/Projects/normandy-shell/docs/plan-kwi-upstream.md`: this plan, kept in the repo.
- `~/Projects/normandy-shell/docs/learning-notes.md`: an entry after each step.

## Verification
- Each of the 4 commits builds, and `ctest` passes after each one.
- `git log --format='%an %ae%n%(trailers)' origin/master..upstream/bidi` shows only your name and no trailers.
- `git diff --stat origin/master upstream/bidi` touches only bidi files.
- A manual run of the built Kwi shows correct RTL text with the setting on and the old behaviour with it off.
- `pacman -Qi kwi-normandy-git` is unchanged, and nothing I start is left running.
