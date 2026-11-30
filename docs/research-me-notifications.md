# Research: how the Mass Effect games show notifications (ME1, ME2, ME3)

Written 2026-11-22 for `docs/plan-notifications.md`; ME2 and ME3 measured the same day. Research only: the plan
is unchanged; section 6 lists the conflicts as open questions.

**Privacy.** Every game value below was read from the owner's private extraction in `scratch/me-ui-extract/` or from
the owner's Legendary Edition install, read-only. No game art, sound or SWF was copied into `docs/`. All extracted
data and helpers live in `scratch/me-notify-research/` (the ME1 icon sheet `hud_event_icons.png`; the ME2 work in
`me2/`, including the contact sheet `me2/me2_notification_sheet.png`; the ME3 work in `me3/`, scripts in
`me3/tools/` and extracted data in `me3/data/`, including the contact sheet `me3/data/me3_notification_sheet.png`).
None of it may be `git add`ed. Section 3 quotes a few short game strings verbatim (notification titles and
three one-line terminal messages from the ME3 string table, each with its TLK id) as evidence; no longer text,
art or sound was copied.

**Evidence labels used below**
- **[LE1 movie]**: the Legendary Edition ME1 PC HUD movie `GUI_SF_HUD.PC_ME_HUD` (GFx, 1280 x 720 stage, 30 fps,
  `PC_ME_HUD.xml:5`), as decompiled by ffdec under `scratch/me-ui-extract/survey/PC_ME_HUD/`.
- **[LE2 movie]**: the LE2 HUD movie `GUI_SF_ME2_HUD.ME2_HUD` (export 1764 of LE2 `Startup_INT.pcc`, GFx v8,
  **1280 x 1024 stage, 30 fps**), decompiled by ffdec under `scratch/me-notify-research/me2/ME2_HUD/`
  (`ME2_HUD.xml`, `scripts/`, `png2x/`).
- **[LE2 code]**: names, fields and class defaults in LE2 `SFXGame.pcc` (decompressed to
  `scratch/me-notify-research/me2/`), and UTF-16 strings in `Game/ME2/Binaries/Win64/MassEffect2.exe`, read in
  place. Most queue functions are **native** (C++), so their logic is inferred from names, not decompiled.
- **[LE1 cfg] / [LE2 cfg]**: the games' `Coalesced_INT.bin` config, read as UTF-16 text from
  `<install>/Game/ME1|ME2/BioGame/CookedPCConsole/`.
- **[LE3 movie]**: the HUD movie LE3 loads, still named `GUI_SF_ME2_HUD.ME2_HUD` (export 19 of LE3 `Startup.pcc`,
  **1280 x 720 stage, 30 fps, `Stage.scaleMode = "showAll"`**), decompiled by ffdec under
  `scratch/me-notify-research/me3/data/ME3_HUD/`.
- **[LE3 cfg]**: LE3's compiled `Coalesced.bin`, decoded by our own reader `me3/tools/coalesced3.py` into
  `me3/data/coalesced.txt` (line numbers below refer to that dump).
- **[LE3 code]**: class defaults in LE3 `SFXGame.pcc` (`me3/data/default_props.txt`) and UTF-16/ASCII names in
  `Game/ME3/Binaries/Win64/MassEffect3.exe`, read in place with `me3/tools/exe_strings.py`.
- **[LE3 tlk]**: the English string table `BIOGame_INT.tlk`, decoded by `me3/tools/tlk3.py` into
  `me3/data/tlk_int.txt` (`id<TAB>text`).
- **[web]**: a web source. Several pages returned 403, so these are search-result snippets only (see section 7).
- **unverified**: no primary evidence was found. Nothing here was timed by playing the game.

---

## 0. Answer in brief

| | ME1 (LE1, measured) | ME2 (LE2, measured) | ME3 (LE3, measured) |
|---|---|---|---|
| Events | codex entry; assignment added, updated, completed; level up; Paragon; Renegade; medi-gel; salvage (omni-gel); map; ability; talent; plus XP, credits and items by their icons | 24 typed kinds: journal, codex, credits, medi-gel, Paragon, Renegade, 4 minerals, ammo, achievement, level up, tech, weapon, research, probes, XP, salvage, "full" errors; plus custom ones from level scripts | 38 typed kinds in two families: **13 "mini" kinds** (credits, medi-gel, Paragon, Renegade, reputation, 4 minerals, ammo, heavy ammo, XP, salvage) and **25 card kinds** (journal, codex, level up, achievements, weapon/mod/tech/research/armor found, store purchase, supply drop, **6 war-asset kinds**, bonus power, errors, MP kinds); plus custom ones |
| Where | **bottom right**, a stack just above the radar, anchored to the bottom-right corner | **middle right**: on a 16:9 screen the card spans **44-78 % down** (46-75 % if the 9-slice assumption in 2.3 is wrong), centre about 61 %, 81 stage px (6 %) from the right edge | **card: bottom right**, 65-93 % down, 7 stage px (10 px at 1080p) from the right edge, 52 stage px (78 px) above the bottom; **mini rows: top right**, 4 slots 8-32 % down, flush right. Both snapped to their corner by script |
| Shape | one thin row, 32 stage px tall (48 px at 1080p): a dark-navy band fading toward the screen edge, a cyan icon, one line of cyan text, two glinting hairlines | a **chamfered amber card** about 347 x 241 stage px (520 x 362 px at 1080p): title (2 lines), subtitle, a 240 x 91 image in a bracketed frame, body (up to 100 characters) | **card**: a navy panel with bowed sides and a sky-blue outline, 306 x 197 stage px (**459 x 295 px at 1080p**): gold title, light-blue subtitle on a grey band, a 2:1 gold-art image, no body field. **Mini row**: a 286 x 40 stage px (429 x 60 px) navy pill, white icon + one white/green line |
| In | **slides in from the right edge**, about 230 stage px, eased, over 1.13 s, fading in from blue | **pops in place** over 0.40 s: fades in and grows about 10-14 % past its size, then settles; no slide | **card: the ME2 pop**, 0.40 s, uniform 0.90 -> 1.10 -> 1.00; **mini row: slides up 30 px** while fading in, 0.30 s, ease-out |
| Stays | unverified; see 1.4 | **1.5 to 5.0 s by type**; a bright outline thins and fades over the first 2.9 s | **1.5 s for mini kinds (ammo 2 s); 2.5-6 s for card kinds** (journal and codex 5 s, war assets 4 s); no decaying outline |
| Out | **fades out in place**, no slide, about 3 s, through blue | **fades out while sinking 10 px**, 0.33 s | **card: the ME2 exit** (fade + sink 10 px, 0.33 s); mini row: not in the movie (native code; `m_fMiniNotificationAnimTime = 1.0`, unverified) |
| Several | **stack upward**: the newest row appears in the bottom slot and pushes the older rows up 38.4 px each; no cap; a repeat of the same kind merges into its row | **one card at a time** from a priority queue; up to 8 thin "tab" strips above the card (probably one per waiting card, inference); during conversations, menus and cinematics they are held back and repeats merge | **one card at a time** (priority queue, an 8-card pile drawn behind it, use unverified) **plus up to 4 mini rows at once**; held back in conversations, menus, cinematics, movies and the power/weapon wheels (all 26 game modes read); mergeable kinds merge **also in normal play** (flag) |
| Click | none: a HUD element with no prompt | none (no input code in the movie) | none (no input code in the movie) |
| Sound | an "add" cue, a different cue for level up, a "fade out" cue | a pick-up sound per kind (`PUGeneric`, `PUMediGel`, `LevelUp`...) | per kind, like ME2, plus `MPMatchResultsEventGAWGlobal` for a new war asset; credits are silent |

**Position verdict.** The owner's memory, "from the middle right or near the bottom right", covers all three games:
**ME1 is bottom right** (a strip about 73 % down, just above the radar), **ME2 is middle right** (a large card
whose centre is about 61 % down, with its bottom edge 22 % above the screen bottom), and **ME3's card is bottom
right again** (centre 79 % down, nearly touching the right edge), while ME3 moves the small pick-up rows to the
**top right**.

---

## 1. Mass Effect 1 (Legendary Edition): measured from the game's own HUD movie

### 1.1 Which events

- [LE1 cfg] Section `SFXGame.BioEventNotifier` has one string reference per event:
  - `srCodexEntry`, `srQuestAdded`, `srQuestUpdated`, `srQuestCompleted` (quests are the journal's assignments);
  - `srLevelUp`, `srParagonReceived`, `srRenegadeReceived`;
  - `srMedigel`, `srSalvage`, `srMap`, `srAbility`;
  - `srTalentOk`, `srTalentSkipRemainder`.

  It also sets `fPassivePopupDisplayTime = 3f`. The exact on-screen wording is in the game's TLK string tables,
  which were not decoded (unverified).
- [LE1 movie] The row's icon sprite (`EventIcon`, sprite 50, `PC_ME_HUD.xml:12586-12658`) has **22 frames**, one
  icon each, picked by the engine's `iconIndex` (`DoAction.as:1966`). Frame 4 holds an extra `xp` clip, so it is
  probably the experience row. The private sheet `scratch/me-notify-research/hud_event_icons.png` shows the icons.
  Identified **by eye only (unverified)**, they are:
  - frames 1 and 20: Alliance emblem;
  - frame 2: an up arrow (level up?);
  - frame 3: an arrow into a slot (item picked up?);
  - frame 4: a ring (XP);
  - frame 5: a winged emblem;
  - frame 6: a star over chevrons (rank?);
  - frame 7: a fingerprint disc;
  - frame 8: a circuit glyph;
  - frames 9, 14 and 22: "!" (assignment or journal?);
  - frame 10: a terminal or datapad (codex?);
  - frame 11: coins (credits);
  - frame 12: a medical kit (medi-gel);
  - frame 13: a trefoil (omni-gel or salvage?);
  - frame 17: a shield with "+";
  - frame 18: a crate with "+";
  - frame 19: a half-filled disc;
  - frame 21: a gauge.

  Nothing found maps an index to an event.
- **Not seen in ME1's list:** messages or e-mail (ME1 has none as notifications; private terminal e-mail is ME2/ME3),
  war assets (ME3 only) and research (ME2/ME3).
- The original 2007/2008 ME1 is unverified. The press says LE1's HUD was "modernized, more in line with ME2 & 3"
  [web: rpgsite, screenrant, PC Gamer], so the original may differ.

### 1.2 Where and how big

All in stage px (1280 x 720). Multiply by 1.5 for 1080p.

- **Anchor.** `EventHolder` is placed at (1175, 527) (`PC_ME_HUD.xml:79729`, translate 23500 / 10540 twips).
  `DoAction.as:1321` puts it in `BottomRightGroup` with the radar, and `ScreenResized` (`DoAction.as:179-180`) snaps
  that group to the bottom and to the right of the visible screen. So on any aspect ratio the stack keeps its
  distance from the bottom-right corner: **105 px from the right edge, 193 px from the bottom**.
- The variables `eventInitX/Y = 1130/535` (`DoAction.as:3412-3413`) are declared but never used.
- **The row at rest** (frame 35, `PC_ME_HUD.symbols.txt:198-209`; each row is attached at the holder's origin,
  `DoAction.as:1960`):
  - **band**: x 1074.5 .. 1494, y 512 .. 544. So **32 px tall** (4.4 % of the height) and 419.5 px long, but only
    **205.5 px lie on screen** (16 % of the width). The rest, the faded tail, runs past the right edge. At 1080p the
    visible part is about 308 x 48 px.
  - **icon**: 21.7 x 25.5, at x 1079.6, vertically centred.
  - **text**: one line at x 1125.6, box 192.9 wide, so it ends 38.5 px past the screen edge. Text longer than about
    154 px is probably cut by the screen edge (inference).
  - **vertical place**: the row's centre is about 73 % down the screen, and it sits about 15 px above the radar
    (radar top y 558.7, `PC_ME_HUD/elements.md:38`).

### 1.3 Look

Source: `PC_ME_HUD/elements.md:26` plus the XML.

- **Band**: a horizontal gradient #040f43 at alpha 0.80 (left) to alpha 0.30 (right, over 294.6 px), drawn with
  **multiply** blend (PlaceObject3 blendMode 3, `PC_ME_HUD.xml:12589`), so it darkens the scene to navy.
  - Square corners: no bracket, no frame, no chamfer.
- **Icon**: solid #8cdbdc (HUD cyan). **Text**: `$AeroLight` (Tigensu, about the owner's Slider font), 12 px,
  #8cdbdc, left-aligned.
  - Formats (`DoAction.as:1981-2002`):
    - type 1: a title only;
    - type 2: "+N" only;
    - type 3: the title followed by "+N";
    - otherwise: a number that counts up ("rack-up", `rackUpValue`, `DoAction.as:2135-2156`, one eleventh of the
      gap per frame).
- **Hairlines**: one 1 px line along the top edge and one along the bottom (morphs 19 and 20, sprite 22).
  - Gradient #8cdbdc at alpha 0 / 1 / #c1ecef at alpha 1 / 1 / 0.
  - Sprite alpha 0.5.
- **Colour family**: the row is **cyan on navy, not orange**. ME1's orange is for hover and selection in menus, not
  for notifications.

### 1.4 Motion (frame counts at 30 fps; `PC_ME_HUD.xml:12660-…`, timeline of sprite 51)

- **In: a slide from the right edge plus a fade.**
  - The `EventIcon` clip starts **229.55 px to the right** of its rest place (frame 1), so the whole band begins
    off screen.
  - It reaches rest at **frame 35, 1.13 s** later.
  - The ease-out is roughly exponential: the remaining offset shrinks about 13-19 % per frame. Remaining offset by
    frame: 230, 187, 147, 119, 99, 84 ... 47 (frame 10) ... 11.5 (frame 20) ... 1 (frame 30) ... 0. So about 57 %
    of the way is done after 0.13 s, and the rest creeps in.
  - At the same time the alpha goes 0 to 1 (0.19 at frame 2, 0.57 at frame 5, 0.79 at frame 10, 0.95 at frame 20),
    and a colour transform tints it from **pure blue** (r 0, g 0.30, b 1) to neutral.
  - **The text** fades separately (sprite 18, 24 frames = 0.8 s): an ease-in alpha 0 to 1, tinted from blue to
    cyan.
  - **The hairlines "glint"** once (sprite 22, 28 frames = 0.93 s): their gradient slides about 890 px **right to
    left** along the 420 px lines while it fades to transparent blue; then they are removed. The top line moves
    linearly, the bottom one eased.
  - There is **no scale, no unfold and no scan-line**; the glint is the only "scan" effect.
- **Hold: unverified.** Frame 35 (`rackFrame`) stops and arms `setInterval(fadeEventMC, localTimeout)`
  (`DefineSprite_51_EventIconMC/frame_35/DoAction.as`). `localTimeout` is the engine's `timeout` argument, and its
  value and unit are not shown in the script.
  - `fPassivePopupDisplayTime = 3` [LE1 cfg] is the likely source (inference).
  - A second timer (`setupEventNotificationTimer`, `DoAction.as:2073-2121`) counts **40 frames = 1.33 s** from the
    row's creation (`rackUpDelay = 40`, `DoAction.as:3334`) and then starts the fade-out or the rack-up.
  - As decompiled, it reads `performRack` from the timer clip rather than the row, so it may start the fade about
    0.2 s after the slide ends. Which path wins in play needs a timed capture.
- **Out: fade in place.**
  - Label `fadeOut` runs from frame 36 to 126: **91 frames, about 3.0 s**.
  - Alpha only, **no movement**, with a slow start: 0.95 at +0.5 s, 0.72 at +1.1 s, 0.38 at +1.8 s, 0.09 at +2.5 s,
    0 at +2.9 s.
  - The tint drifts back to blue.
  - At frame 126 the clip removes itself.
- **Several at once** (`DoAction.as:1913-1960`):
  - **A new kind**: every existing row gets an upward velocity of 12 px per frame with friction 0.7. It moves up
    12 + 8.4 + 5.9 + ... = **38.4 px over 9 frames (0.3 s)**, which is the 32 px band plus a 6 px gap. A burst adds
    up the velocities. The new row then slides in at the bottom slot.
  - So **the newest is at the bottom and older rows rise**.
  - **No cap** in the script.
  - When a row fades out, the others **do not move back down** (no code does it).
  - **The same kind again** (same `contextType`): the existing row is **reused in place**. Its "+N" adds up
    (`dQuantity += deltaQuantity`) and its timers restart (`DoAction.as:2010-2071`). This is a merge, not a new row.
- **Sound (described only)**:
  - `HUDRPGEventAddNewToDisplayList` when a row is added;
  - `HUDRPGEventAddLevelUpToDisplayList` instead for context 3 (level up);
  - `HUDRPGEventFadeOutOneEvent` when a row starts to fade (`DoAction.as:1954-1958, 2096, 2114, 2127`).

  The sound files were not listened to.
- **Interaction**: none. No click, no "press X" in this movie; it is a passive HUD element.

---

## 2. Mass Effect 2 (Legendary Edition): measured from the game's own HUD movie

### 2.1 Where the movie is, and who drives it

- **The movie**: `HandlerLibrary (Tag=HUD, ZOrder=30, HandlerClass="SFXGame.SFXSFHandler_PCHUD",
  PanelResource="GUI_SF_ME2_HUD.ME2_HUD")` [LE2 cfg]. It is export 1764, class `GFxMovieInfo`, of LE2
  `Startup_INT.pcc` (Oodle-compressed like LE1; decompressed with the existing `decompress_pcc.py` +
  `oodle/unoodle.exe` route).
- **The card is one instance**: `mcNotification` (sprite 103, 25 frames, labels `normal` 1, `active` 2,
  `deactive` 15), placed once on the root at (1114.20, 582.45) stage px (`ME2_HUD.xml:7061-7062`).
- **The movie does very little itself.** Its script only hides the card (`scripts/frame_1/DoAction.as:59-63`) and
  reports two events back to the engine: `NotificationOpenAnimComplete` (`:257-260`, called from sprite 103 frame
  14) and `NotificationComplete` (`:253-256`, called at frame 25).
- **The engine does the rest** [LE2 code]. The native `SFXSFHandler_HUD.ShowNotification(nDisplayTime,
  nNumRemainingNotifications, nPriority, sTitle, sSubtitle, sBody, oImage, nmAdditonalSound, nFlourishID)` writes
  the three text fields (exe strings `%s.text.title.htmlText`, `...subtitle.htmlText`, `...info.htmlText`), swaps
  the bitmap `NotificationImage`, plays `active`, later `deactive`, and toggles `%s.Tabs.tab0%d._visible`.
  - It keeps `m_fNotificationElapsedTime` and `m_fNotificationDisplayTime`, so the hold is timed in native code.
  - The queue is `BioHintSystemBase.m_aNotifications` with `m_nCurrentlyDisplayedNotification`.
    `AddNotification*`, `ShowNotification` and `Tick` are native; their order and merge rules are not readable
    here (section 2.5 gives what the names and defaults show).

### 2.2 Every notification kind with its display time

- **The table** (`m_NotificationData` in [LE2 cfg]):

  | Kind (`nmType`) | Priority | Merges | Display time (s) | Image (256 px) | Sound cue |
  |---|---|---|---|---|---|
  | JournalChange | 100 | no | **5.0** | JournalUpdate | - |
  | CodexChange | 80 | no | **5.0** | CodexEntry | - |
  | LevelUp | 120 | no | 2.5 | LevelUp | LevelUp |
  | AchievementChange / AchievementUnlocked | 110 / 120 | no | 2.5 | AchievementProgress | - |
  | XpReceived | 105 | yes | 1.5 | experience | - |
  | ParagonChange / RenegadeChange | 50 / 51 | yes | 1.5 | Paragon / Renegade | - |
  | CreditRecovery / SalvageRecovery | 10 / 11 | yes | 1.5 | Credits | PUGeneric / - |
  | MedigelRecovery | 25 | yes | 1.5 | Medi-Gel | PUMediGel |
  | Iridium / Palladium / Platinum / ElementZero recovery | 30-35 | yes | 1.5 | the mineral | PUGeneric |
  | ProbesRecovery | 26 | yes | 1.5 | Probes | PUGeneric |
  | AmmoRecovery / HeavyWeaponAmmoRecovery | 27 | yes | 2.0 / 1.5 | HeavyWeaponAmmo | - / PUAmmoHeavy |
  | MedigelFull / HeavyAmmoFull | 25 / 27 | no | 1.5 | Medi-Gel / ammo | PUFullError |
  | TechRecovered / WeaponRecovered | 23 | no | **4.0** | per item (weapon / upgrade art) | PUTech / PUWeapon |
  | ResearchRecovered / TechUnlocked | 24 | no | 3.0 | per item | PUResearch / PUUpgrade |

- **Flourish**: `nFlourishID=1` is set for LevelUp, TechRecovered, WeaponRecovered, ResearchRecovered and
  TechUnlocked [LE2 cfg]. See 2.4 for what is known about it.
- **The card's fields**: each kind has `srTitle`, `srSubTitle`, `srBody` (some have alternates) and an image.
  - `nNotificationBodyLength = 100` [LE2 cfg]; the script function `BioHintSystemBase.TruncateNotificationBody`
    reads it, so longer bodies are cut (the exact cut, e.g. with an ellipsis, is unverified).
  - Kismet can raise a custom one with `SFXSeqAct_CreateNotification` (`sTitle`, `sSubtitle`, `sBody`), which ends
    in `AddNotification_Custom(nDisplayTime, sTitle, sSubtitle, sBody, Image, nRemoteEvent, nmType, nmSound,
    Priority, FlourishID)` [LE2 code].
  - The images are 512 x 256 textures `GUI_GlobalIcons.Notifications.*_256` in `Startup_INT.pcc` (exports
    2389-2409): cyan line icons glowing on black (seen in the private sheet). Weapons and upgrades use
    `GUI_Icons.Notifications.*_256` [LE2 cfg].
- **Messages / e-mail**: there is **no typed mail kind**. But a `GUI_GlobalIcons.Notifications.NewEmail_256`
  image exists (export 2402) and no typed kind uses it. So a "new message" notice would be the **same card** with
  that image, raised through the custom route (inference; the level scripts that would raise it were not read). The
  only other `NewEmail` in SFXGame is the codex/terminal image list (`Default__BioSFHandler_DataCodex`,
  `GUI_Codex_Images.NewEmail_512`), not the HUD.
- **Web cross-check** [web, snippet only]: Nexus mod 981 "Smaller Notifications" "reduces the size of ME2 and
  ME3's notifications and moves them closer to the bottom right corner". That fits the measured large card in the
  middle right.
- **Also in the same config**: `BioEventNotifier` carries the ME1-style keys plus `fPassivePopupDisplayTime = 3f`;
  nothing in the ME2 movie uses that ME1 row system.

### 2.3 Where and how big (stage px; frame 14 = at rest)

- **Stage and scaling.** The stage is **1280 x 1024** (`ME2_HUD.xml:6`, twips 25600 x 20480), and the script sets
  `Stage.scaleMode = "noBorder"` (`DoAction.as:323`). noBorder scales the stage to fill the screen and crops what
  sticks out. On a 16:9 screen the scale is 1.5 at 1080p, and only the band **y 152..872** (1280 x 720) is
  visible.
  - Check: the lowest HUD elements (squad bars, ammo) end at about y 843 and the target name starts at y 186. So
    the margins are about 29 px at the bottom and 34 px at the top of that band, which is what a designed 16:9
    safe band looks like.
- **The card at rest** (frame 14). Sprite 96, the background, has a **9-slice grid** (`DefineScalingGridTag`,
  `ME2_HUD.xml:6629-6631`): its corners keep their size and only the middle stretches. The walker in
  `gfx_tree.py` does not apply it, so these numbers were mapped by hand (`me2/contact_sheet.py`):
  - **amber outline (the visible panel edge)**: x 852.8..1199.4, y 468.8..710.1, so **346.6 x 241.3 stage px**
    with about 19 px 45-degree chamfers on all four corners;
  - the background bitmap with its soft dark glow: x 842.8..1210.4, y 458.4..721.7;
  - the tab strips, when shown, stack above it up to y 416.5.
  - **Assumption**: this applies the grid to the bitmap fill and to the nested outline sprite. Plain Flash does
    not slice nested clips, and whether Scaleform does was not checked. The evidence for the grid: the title box
    starts at y 471, inside a 9-sliced panel (top 469) but above a uniformly stretched one (top 487). **Fallback**
    with uniform scaling: an outline of 344.3 x 201.7 stage px, 46.5-74.5 % down a 16:9 screen. The verdict
    (middle right) is the same either way; a screenshot would settle the exact size.
- **On a 16:9 screen** (subtract 152 from y; multiply by 1.5 for 1080p):

  | | stage px (of 1280 x 720) | % of screen | 1080p px |
  |---|---|---|---|
  | panel size | 346.6 x 241.3 | 27 % wide, 34 % tall | 520 x 362 |
  | right edge to screen right | 80.6 | 6.3 % | 121 |
  | top edge from screen top | 316.8 | 44.0 % | 475 |
  | bottom edge from screen bottom | 161.9 | 22.5 % | 243 |
  | centre | x 1026, y 437 | 80 % across, **61 % down** | 1539, 656 |

  So it is **middle right**, slightly below the middle; ME1's strip is lower, at 73 %.
- **Anchoring.** The card is placed in stage coordinates; nothing in the script anchors it to a screen corner
  (unlike ME1's `BottomRightGroup`). On other aspect ratios noBorder moves everything together:
  - 16:10 shows y 112..912, so the panel is about 45-72 % down;
  - wider than 16:9: `onResize` (`DoAction.as:356-364`) shrinks the card toward 80 % (`lerp(100,80,(aspect -
    16/9) * 1.8)`), about 79 % at 21:9. But noBorder would then crop the bottom HUD, so the engine must move things
    (unverified).
  - `moveTopBottomElements(nTop, nBottom)` (`DoAction.as:261-274`) can push the card down by `nBottomOffset`. The
    exe names it next to `BioSubtitles.MoveTopBottomElements(fPixelOffset)` and the cinematic track
    `RTUI_MoveTopBottomElementsSubtitle`, so it is most likely a cinematic letterbox adjustment, 0 in play
    (inference).

### 2.4 Layout and look (stage px at rest; `me2/notif_frames.txt`, `ME2_HUD.tree.txt:180-236`)

From top to bottom inside the panel (the text sprite 102 is not 9-sliced, so the walker's numbers hold):

- **Title**: `title`, x 884.1, y 471.2, 288.4 wide, room for **2 lines**, 16 px `AeroLight Shared`.
- **Subtitle**: `subtitle`, y 512.6, one line, 16 px.
- **Image**: the 512 x 256 kind texture shown at half size (256 x 128, shape 97, from x 898.4, y 516.2), clipped
  by a chamfered mask of **239.9 x 91.4** (shape 8, about 17 px chamfers) at (905.7, 533.8).
- **Image frame**: shape 98, 309.1 x 92.7 at (871.5, 533.3): a 1 px #feb770 outline with **bracket wings** left
  and right of the image ("[ image ]"), filled #ffcc99 at alpha 0.26.
- **Body**: `info`, y 627.7, 285.9 wide, `autoSize`, 16 px; it ends near the panel bottom (710).
- **Colours**:
  - background texture `ME2_HUD_I5A` (807 x 231): a horizontal gradient from **#c83600 at alpha 0.51** (left,
    orange) to **#180000 at alpha 0.85** (from about 40 % across, near-black red);
  - panel outline **#feb770** (amber), 3 px when it appears;
  - the text colours in the file are placeholders the game overwrites through `htmlText`: title #94ff7d (green),
    subtitle and body #ffb37a (light amber). The real in-game colours come from the strings' HTML (unverified).
  - So ME2 is **amber/orange on dark red-brown**, with **cyan** artwork in the image band, not ME1's cyan on navy.
- **Tabs** (sprite 89): eight copies of a thin amber edge strip (`ME2_HUD_I56`), `tab01` (widest, just above the
  panel) to `tab08` (narrowest, top), each a little narrower and lower: a **pile of cards seen edge-on behind the
  card**. Nothing in the movie shows them. The engine sets `%s.Tabs.tab0%d._visible`, and `ShowNotification` gets
  `nNumRemainingNotifications`, so **one strip per waiting notification, up to 8** is the likely meaning
  (inference).
- **Flourish** (`NotificationFlourish`, sprite 5, exported but never placed): a 16 px red placeholder text
  "Important Flurish" that fades in over 15 frames, out over 15, and loops. Neither the movie nor the exe strings
  name it, so how `nFlourishID=1` shows in game is **unverified**.

### 2.5 Motion (30 fps; sprite 103 timeline in `ME2_HUD.xml:6755-…`, via `conv_timeline.py`)

- **In (`active`, frames 2-14, 12 frame steps = 0.40 s): a pop in place.**
  - Alpha of the panel and tabs eases in quadratically: 4, 16, 36, 64, 100, 144, 196 / 256 on frames 3-9, full at
    frame 10 (0.27 s). The text fades a little later: 0.75 at frame 10, 1.0 at frame 14.
  - **Scale overshoot**: the background grows from x 1.366 / y 3.284 to x 1.503 / y 3.884 at frame 10 (relative
    to rest, +10 % wide and +14 % tall), then settles to 1.366 / 3.420 at frame 14. The text goes 0.90 to 1.11 to 1.00, the tabs 0.91 to
    1.10 to 1.00. It is an ease-out-back "pop" with no slide, no tint and no scan line.
  - During the pop the outline is bright: 3 px #feb770 at full alpha (sprite 95 is held on frame 1).
- **Open complete (frame 14)**: `stop()`, `_root.NotificationOpenAnimComplete()`, `mcBGOutline.play()`
  (`DefineSprite_103/frame_14/DoAction.as`).
  - The outline then morphs (shape 93, `ME2_HUD.xml:6335-6350`) **linearly over 88 frames (2.93 s) from 3 px at
    alpha 0.99 to 1 px at alpha 0**, and stays invisible (shape 94).
  - So the card arrives with a glowing edge that dies away. For the 1.5 s pick-ups it is still about half-faded
    when the card leaves.
- **Hold**: `DisplayTime` per kind (table above) becomes `fDisplayTime`, then the `nDisplayTime` argument of
  `ShowNotification`, and is counted natively with `m_fNotificationElapsedTime`. Whether the count starts at
  `active` or at `OnNotificationOpenAnimComplete` (0.40 s later) is not readable here (inference: after the open,
  which is why that callback exists). So one notification is on screen for about **0.40 s + DisplayTime + 0.33 s**.
- **Out (`deactive`, frames 15-25, 10 frame steps = 0.33 s): fade while sinking.**
  - Alpha 207, 164, 125, 92, 64, 41, 23, 10, 3, 0 / 256 on frames 16-25, roughly (1 - t)^2, a fast start and a
    soft end.
  - Everything **moves down 10 px** (text y 2 to 12, tabs -130.15 to -120.15; the background 7.5 px), easing out;
    no scale change.
  - Frame 25: `mcBGOutline.gotoAndStop(1)`, `_root.NotificationComplete()`. Then
    `BioHintSystemBase.OnNotificationCompleted` fires the item's Kismet remote event (`CauseEvent(nRemoteEvent)`),
    clears `m_bNotificationIsVisible` and the current slot (from the names its bytecode references,
    `me2/bytecode_refs.py`; not decompiled). The next queued card then plays its own `active`.
- **Private contact sheet**: `scratch/me-notify-research/me2/me2_notification_sheet.png` (2325 x 1813). It shows:
  - 15 poses: entry frames 2-14 (with the frame-10 peak), the hold with the outline at 1, 2 and 2.9 s, and exit
    frames 16-24;
  - the card at rest inside a 16:9 frame with 25/50/75 % guides;
  - the card with 1, 3 and 8 tab strips.

  The text and its colours are the movie's placeholders, drawn in DejaVu Sans, and the image is
  `NewEmail_256`.

### 2.6 Several at once: queue, priority, merging

- **One card at a time.** The movie has a single instance; `ShowNotification` refills it.
- **Priority**: every kind has an integer `Priority` (level up 120, achievement unlocked 120, achievement progress
  110, XP 105, journal 100, codex 80 ... credits 10). An enum `SFXNotificationPriotity` (sic) also exists with
  `UNDEFINED, NORMAL, HIGH, MAX`. The queue picks by priority, and `SFXNotification.CreationTime` hints at age as
  the tie-break (inference: the picking code is native).
- **Held back in some modes** [LE2 code, class defaults]: `SFXGameModeBase.bQueueAndSuppressNotifications` and
  `bMergeNotifications` are **true in the Conversation, Cinematic, GUI (menus) and Movie modes** and false in
  gameplay. During a conversation or a menu, cards queue up instead of showing, and kinds with
  `bCanBeMerged=true` (credits, minerals, medi-gel, probes, XP, Paragon/Renegade...) fold together, so you get
  one "+N" card afterwards. In normal play every pick-up gets its own card (inference from the flag names and
  their values).
- **No stacking on screen**: waiting cards are shown only as the tab strips above the current card (2.4).

### 2.7 Sounds (names only; none are in the SWF)

- Per kind, `nmSound` [LE2 cfg]: `PUGeneric` (credits, minerals, probes), `PUMediGel`, `LevelUp`, `PUFullError`
  (medi-gel / heavy ammo full), `PUTech`, `PUWeapon`, `PUResearch`, `PUUpgrade`, `PUAmmoHeavy`. Journal, codex
  and achievement kinds have none.
- `SFXNotification` also has `nmStopSound`, and `ShowNotification` takes `nmAdditonalSound`; when these play is
  native (unverified). There is no separate exit sound in the data.

## 3. Mass Effect 3 (Legendary Edition): measured from the game's own config, HUD movie and strings

In brief: ME3 splits notifications into **two widgets**. Simple pick-ups (credits, XP, minerals, ammo, medi-gel,
Paragon/Renegade, reputation, salvage) are **"mini" rows, up to 4 at once, in the top-right corner**. Everything
else (journal, codex, level up, war assets, weapons, mods, achievements...) is **one blue card at a time in the
bottom-right corner**, with ME2's pop-in/sink-out motion. 3.1 is the decoding route; 3.2-3.9 are the findings.

### 3.1 Tools to decode ME3 (option A was built and used)

- **The two jobs:**
  - **`Coalesced.bin`** (timings, priorities, the HUD movie's name): LE3's file starts `6d 72 6d 66 01 00 00 00`,
    i.e. magic `0x666D726D` little-endian, version 1. That is exactly the "Game 3" format both tools below read
    (`CoalescedMagicNumber = 1718448749` in Legendary Explorer).
  - **The HUD movie and `SFXGUIData_Notifications.pcc`**: these are packages again, and the existing Oodle-under-Wine
    + ffdec route worked. **Tried:** LE3 packages (file version 685) have **one extra int32 after the package flags**
    when the package is cooked (flag 0x8), so `me3/tools/decompress3.py` and `me3/tools/tables3.py` carry an LE3
    header parser; the rest of the summary and the export table are as in LE1. LE3 textures also differ (no
    SourceArt header, UI art in `PF_BC7`), handled by `me3/tools/tex2png3.py`.
- **The format** (from `LegendaryExplorerCore/Coalesced/CoalescedFileXml.cs` `Deserialize` and
  `Huffman/Decoder.cs`, and Gibbed's `FileFormats/CoalescedFile.cs` `Deserialize`, which has the same layout; read
  via `gh api`; it is small):
  1. Header: magic, version, max key length, max value length, then the sizes of the string table, the Huffman
     tree, the index and the data (8 x u32).
  2. String table: total size, count, then (CRC32, offset) pairs, then UTF-8 strings with a u16 length.
     **Checked:** each offset counts from the first pair, i.e. from table start + 8.
  3. Huffman tree: u16 count, then (left, right) int32 pairs; a negative node `n` is the character `-1 - n`.
     **Checked:** the root is the last node; bits are read least significant first.
  4. Index: files, then sections, then keys, each as (u16 string index, u32 relative offset); each key has a u16
     item count and u32 items, where the top 3 bits are the type and the low 29 are a bit offset into the data.
     **Checked:** every offset is relative to the start of its own table (file, then section, then key).
  5. Data: an int32 bit count, then the bit stream; each value is Huffman-decoded until a NUL.
     **Checked:** the header's data size **excludes** that 4-byte count (the file is header + the four sizes + 4).
  - **Item types**: Gibbed's reader accepts only types 1 (null) and 2 (string); Legendary Explorer decodes 0, 2, 3
    and 4 as strings. Our reader accepts all of 0-4, but in **LE3's `Coalesced.bin` every one of the 25,099
    values is type 2**, so the earlier guess "LE files evidently use more types" does not hold for this file, and
    what types 0, 1, 3 and 4 mean stays unknown (unverified).
- **Result**: `me3/tools/coalesced3.py`, 118 lines, Apache-2.0, standard library only, run as
  `python3 -I -B scratch/me-notify-research/me3/tools/coalesced3.py <Coalesced.bin> <out.txt>`. It decodes 10,705
  strings, a 123-node tree and 25,099 values from 25 merged `.ini`/`.int` files into a 1.9 MB text dump. As a
  completeness check it compares the longest decoded key and value with the header's maxima: **98 and 2,673, both
  exact matches**.
- **Strings**: the notification titles are string references into the TLK table, so a second small reader
  `me3/tools/tlk3.py` (55 lines, same licence) dumps `BIOGame_INT.tlk` (magic `Tlk\0`, version 3; root node 0;
  56,844 strings) to `me3/data/tlk_int.txt`. This went beyond the brief (the earlier note said TLK strings would
  need option C or D with the owner's OK): it installs nothing, but its layout was written from memory of the ME3
  modding tools' TalkFile format, **not from source read this session**, and was validated only against the file
  (the header fields add up, and about 30 notification title ids decode to sensible English). Kismet (who raises a
  custom notice) would still need option C or D.

| Option | What | Licence | Platform / install | Verdict |
|---|---|---|---|---|
| **A. Our own Python reader** (recommended) | stdlib Python (`struct` only) following the 5 steps above, about 80-100 lines (estimate: the C# `Deserialize` + `Decode` are about 150 lines including braces); outputs `file / [section] / key = value` text | ours, written from the format as documented above (both references were read; nothing copied) | nothing to install; runs with `python3 -I` like the other helpers, read-only on the game file | smallest, read-only, no new dependency |
| B. Gibbed.MassEffect3 Coalesce tool | the original ME3 Coalesced (de)compiler ([gibbed/Gibbed.MassEffect3](https://github.com/gibbed/Gibbed.MassEffect3), `Gibbed.MassEffect3.Coalesce/`) | zlib | console app for **.NET Framework 4.0, x86** (csproj `TargetFrameworkVersion v4.0`). **No GitHub releases** (0), so it would have to be built from source with a Windows toolchain, then run under Wine with a .NET Framework / wine-mono prefix | likely **fails on LE3** (types 0/3/4, see above); not recommended |
| C. Legendary Explorer app (ME3Tweaks) | full LE toolset; Coalesced compiler/decompiler in `LegendaryExplorerCore/Coalesced/` ([ME3Tweaks/LegendaryExplorer](https://github.com/ME3Tweaks/LegendaryExplorer)) | GPL-3.0 | Windows WPF app; latest release 6.6.0.6689 (2026-11-10) is `LegendaryExplorer_6.6.0.6689.7z`, **58.7 MB**; under Wine it needs the .NET desktop runtime in a prefix. The existing `legendaryexplorer` Wine prefix (used only for Oodle) does not contain it | the most capable (also packages, TLK strings, Kismet), but the heaviest and GUI-first |
| D. LegendaryExplorerCore on Linux | the same library without the GUI: its csproj targets plain **`net10.0`** (x64, not `-windows`), and the Coalesced code is pure managed C#; a ~20-line console program would call `CoalescedConverter.DecompileGame3ToMemory` | GPL-3.0 (fine for private local use) | native Linux, but needs the **.NET 10 SDK** (not installed; the Arch `dotnet-sdk` package, a few hundred MB, size not checked) plus a NuGet restore of the library's dependencies | works natively, but a big new toolchain for one file |

- **Chosen: A** (built; see "Result" above). Nothing was installed. If we later need ME3's Kismet (to see who
  raises a message notice), D (natively) or C (under Wine) would be the tools, with the owner's OK.

### 3.2 Where the movie is, and who drives it

- **The movie** [LE3 cfg]: `MovieLibrary (Tag=HUD, ZOrder=35, MovieClass="SFXGame.SFXSFHandler_PCHUD",
  GFxResource="GUI_SF_ME2_HUD.ME2_HUD")` (`coalesced.txt:1726`); the package `GUI_SF_ME2_HUD` is a startup package
  (`:8935`), so the movie is **export 19 of LE3 `Startup.pcc`** (a GFx movie of 103 KB). ME3 kept ME2's file name,
  but the content is new: a **1280 x 720 stage** with `Stage.scaleMode = "showAll"` (`scripts/frame_1/DoAction.as:382`),
  where ME2 had 1280 x 1024 with noBorder. On a 16:9 screen the stage is the whole screen, x 1.5 at 1080p.
- **`SFXGUIData_Notifications.pcc` holds no movie**: only 9 card images (`GUI_Icons.Notifications.NT_Armor`,
  `NT_Credits`, `NT_GMSalvage`, `NT_Intel`, `NT_Jourdex`, `NT_LevelUp`, `NT_PlotObject`, `NT_Store`, `NT_Supply`;
  NT_LevelUp decoded as a 2048 x 1024 DXT5 texture, and the other eight have the same export size, so probably the
  same format; not decoded). War-asset images (`GM_WarAssets`, `GM_Artifact`, `GM_Intel`, `GM_Salvage`,
  `GM_BonusPower`) are in `SFXNotificationImages_GAW_1/_2.pcc`, weapon images in `SFXNotificationImages_*.pcc`
  (`coalesced.txt:9733-9741, 10024-10058`).
- **Two widgets in the movie**:
  - `mcNotification` (sprite 117, 25 frames, labels `normal` 1, `active` 2, `on` 14, `deactive` 15): the card;
  - `miniNotification1..4` (sprite 148, 11 frames, label `in` 2): four copies of one row.
- **The engine drives both** [LE3 code]: the native `SFXSFHandler_HUD.ShowNotification`, `ClearNotification`,
  `ShowMiniNotification` and `ClearMiniNotification`; `m_aCurrentlyDisplayedMiniNotificationIDs`,
  `m_nNumMiniNotifications = 4` (class default), `OnMiniNotificationComplete`, `m_bNotificationIsPaused`. The movie
  only reports `NotificationOpenAnimComplete` and `NotificationComplete` back (`DoAction.as:284-291`) and swaps the
  card image (`SetNotificationImage`, `:296-299`). The queue logic is native, so its order is inferred from names
  and defaults only.

### 3.3 Every notification kind (`m_NotificationData`, `coalesced.txt:13937-13974`; wording from [LE3 tlk])

| Kind | Widget | Priority | Merges | Time (s) | Title (TLK) | Image / icon | Sound |
|---|---|---|---|---|---|---|---|
| JournalChange / CodexChange | card | 100 / 80 | no | **5.0** | "Journal Updated" / "Codex Updated" | NT_Jourdex | - |
| LevelUp | card | 120 | no | 2.5 | "Level Up!", subtitle "Level n" | NT_LevelUp | LevelUp |
| AccomplishmentChange / Unlocked | card | 110 / 120 | no | 2.5 / 4.0 | "Achievement Update" | icon medal | - |
| TechRecovered, WeaponRecovered, WeaponModRecovered | card | 23 | no | 4.0 | per item | weapon art | PUTech / PUWeapon / PUGeneric |
| ResearchRecovered / TechUnlocked | card | 24 | no | 3.0 | "Research Data Recovered" / per item | per item | PUResearch / PUUpgrade |
| ArmorTreasure / StoreItemPurchased | card | 23 | no | 4.0 | "Armor Unlocked" / "Item Purchased" | NT_Armor / NT_Store | PUGeneric / none |
| SupplyDrop | card | 110 | no | 2.5 | "Supplies retrieved!" | icon salvage | PUGeneric |
| **GAWAsset** | card | 25 | no | 4.0 | **"War Asset Acquired"** | GM_WarAssets | **MPMatchResultsEventGAWGlobal** |
| GAWModifier | card | 25 | no | 4.0 | "War Asset Updated" | GM_WarAssets | none |
| GAWArtifact / GAWIntel / GAWSalvage / GAWArtifactCredits | card | 25 | no | 4.0 | "Artifacts" / "Intel" / "Salvage" (+ "Credits Recovered") | GM_Artifact / GM_Intel / GM_Salvage | none |
| BonusPower | card | 25 | no | 4.0 | "Unlocked", "Available in Med Bay" | GM_BonusPower | PUGeneric |
| MedigelFull / HeavyAmmoFull | card (no image) | 25 / 27 | no | 1.5 | full-error strings | icon | PUFullError |
| TreasureError | card | **500** | no | 6.0 | - | icon weapon | PUFullError |
| AllianceCredits, MPMedalUnlocked | card (MP) | 23 / 110 | no | 4.0 / 2.5 | "Alliance Funding" / - | NT_Credits / medal | MPBonusCreditsEarned / - |
| CreditRecovery | **mini** | 10 | yes | 1.5 | "Credits Recovered", "+n Credits" in green | icon credits | none |
| SalvageRecovery | mini | 11 | yes | 1.5 | "Salvage Recovered" | icon salvage | - |
| MedigelRecovery | mini | 25 | yes | 1.5 | "Medi-Gel Recovered" | icon medigel | PUMediGel |
| AmmoRecovery / HeavyWeaponAmmoRecovery | mini | 27 | yes | 2.0 / 1.5 | | icon ammo / heavyAmmo | PUGeneric / PUAmmoHeavy |
| Iridium / Palladium / Platinum / ElementZero | mini | 30-35 | yes | 1.5 | | icon mineral2-4 / mineral1 | - |
| ParagonChange / RenegadeChange / ReputationChange | mini | 50 / 51 / 51 | yes | 1.5 | "Paragon Action" / ... / "+n Reputation" | icons | - |
| XpReceived | mini | 105 | yes | 1.5 | "Experience Gained", "+n Experience" in green | icon xp | - |

- **The rule visible in the data**: every kind with `bIsMini=TRUE` is also `bCanBeMerged=true`, and every card
  kind is `bCanBeMerged=false`. Mini = small, frequent, mergeable counters; card = a one-off event with art.
- `nmIcon` (new in ME3) picks a frame of the mini row's icon sprite (`Icon`, sprite 146, 20 labelled frames:
  mineral1-4, credits, weapon, medigel, levelup, info, medal, objectiveupdate, none, paragon, renegade, ammo,
  heavyAmmo, xp, probes, salvage, reputation).
- The "+n" lines carry their colour in the string itself: `<font color='#00FF00'>+<CUSTOM0> Credits</font>`
  (TLK 325628, also 335588 for XP). **Which string the mini row shows** (title or subtitle) is native (unverified).
- Also in the config: `SFXSFHandler_HUD` `m_fMiniNotificationAnimTime = 1.0f`, `m_fMiniNotificationPadding = 0.0f`,
  `m_nNotificationBodyLength = 100` (`coalesced.txt:1631-1643`); `BioHintSystemBase` `m_fDisplayDelay = 2.0`
  (`:13975`; what it delays is unverified, perhaps the tutorial hints in the same class); `BioEventNotifier`
  still has the ME1 keys and `fPassivePopupDisplayTime = 3f` (`:18-29`), unused by this movie.
- **Fonts**: every notification text field uses `AeroLight Shared`, which LE3 maps to **Myriad Pro**
  (`Myriad Pro+DFGGothicP-W5`, `coalesced.txt:1777`); the sheet substitutes DejaVu Sans.

### 3.4 Where and how big (stage px = screen px at 1280 x 720; x 1.5 for 1080p)

- **Anchoring** (`DoAction.as:89-118`): `ScreenResized` snaps the mini rows to the **right and top** and the card to
  the **right and bottom** of `Stage.safeRect`, keeping their authored distances (`SFXPositionHelper.SnapRight /
  SnapBottom`). In multiplayer the card is raised 140 px (60 px in the lobby). **Assumption**: on PC
  `Stage.safeRect` is the full stage (the console shrink, `CONSOLE_SAFE_SCALAR`, applies only off PC); a smaller
  safe rectangle set by the engine would move both inward (unverified).
- **The card at rest** (frame 14 `on`, scale 1.0, so the 9-slice grid on sprite 106 does not change it;
  `me3/data/notif_frames.txt`). The outline was located in the texture with `me3/tools/outline_scan.py` and mapped
  onto shape 105 (961.2..1281.2 x 465.0..676.0, the bitmap with its glow):

  | | stage px | % of a 16:9 screen | 1080p px |
  |---|---|---|---|
  | panel (outline) | x 967.2..1273.4, y 471.0..667.7: **306 x 197** | 24 % wide, 27 % tall | **459 x 295** |
  | with the soft glow | 320 x 211 | | 480 x 317 |
  | right edge to screen right | 6.6 | 0.5 % | 10 |
  | top edge from screen top | 471.0 | **65.4 %** | 707 |
  | bottom edge from screen bottom | 52.3 | 7.3 % | 78 |
  | centre | x 1120, y 569 | 87.5 % across, **79 % down** | 1680, 854 |

  **Verdict: bottom right**, hugging the right edge; it is lower and closer to the edge than ME2's card and about
  as low as ME1's strip (73 %), but ten times the area.
- **The pile behind it** (`Tabs`, sprite 101): eight copies `tab01..tab08` of a smaller card edge (`ME2_HUD_I62`),
  each 5 px further up and left, 2 % smaller and 0.1 more transparent (alpha 0.80 down to 0.10). With all 8 the
  pile reaches x 919.9, y 422.3, i.e. 47 px left of and 49 px above the card. Nothing in the movie toggles them,
  but MassEffect3.exe holds a cluster of UTF-16 clip names at 0x014f72b0-0x014f7340: `Tabs`, `text`, `title`,
  `subtitle`, `Icon`, `active`, `deactive`, `Notification` (and no `info`, `Bar` or `mcBarFill`). So the native
  handler addresses the pile by name, as in ME2, and **probably shows one tab per waiting card** (inference; ME2's
  full `%s.Tabs.tab0%d._visible` format string is not in the ME3 exe, so the exact use is unverified).
- **The mini rows at rest** (shape 119, 299 x 53 incl. glow; outline at 2-98 % across, 10-85 % down the texture):

  | | stage px | % of 16:9 | 1080p px |
  |---|---|---|---|
  | one row (outline) | **286 x 40** | 22 % wide, 5.5 % tall | **429 x 60** |
  | row pitch | 43 (3.5 px gap between outlines) | | 64.5 |
  | the 4-row column | x 986.8..1272.9, y 59.4..228.3 | **8.3-31.7 % down** | |
  | right edge to screen right | 7.1 | 0.6 % | 11 |

  Slot order on screen: `miniNotification4` at the top, `miniNotification1` at the bottom. Which slot a new row
  takes, and whether rows shift when one ends (`m_fMiniNotificationPadding`, `m_fMiniNotificationAnimTime`), is
  native (unverified).

### 3.5 Layout and colours

- **Card**, top to bottom (rest, stage px):
  - **title** `title`: x 986.3, y 475.3, 268 wide, one line, 22 px, centred, `textAutoSize = "shrink"`, authored
    colour **#ffca65** (gold);
  - **subtitle** `subtitle`: y 505.1, one line, 22 px, centred, shrink, authored colour **#a3e4ff** (light blue),
    drawn on a **grey band** (`Bar`, texture `ME2_HUD_I6B`, about #4f4f4f at alpha 0.24, 268 x 27);
  - the band has a fill clip `mcBarFill` that grows from 0 to 90 % over 100 frames (blue, about #04598d to #047095,
    alpha 0.4-0.85, texture `ME2_HUD_I6E`), i.e. a **progress bar** behind the subtitle. Nothing in the movie
    drives it and neither `Bar` nor `mcBarFill` appears among the exe's clip names; its use (if any) is
    **unverified**;
  - **image** `Image`: 257 x 129 (2:1) at x 992.3, y 537.3, filling the lower 60 % of the card. The ME3 card
    images are **gold/amber art on a transparent background** (NT_LevelUp: #ffe773 to #ffc841, a lens flare);
  - **no body text**: the script configures `text.info` (`DoAction.as:39-40`) but sprite 116 has no such field,
    and the exe's clip-name cluster lists `title` and `subtitle` but not `info`, so `srBody` is probably never shown
    (inference).
- **Card frame**: a **solid black panel with bowed (convex) left and right sides** (shape 102), under a texture
  (`ME2_HUD_I68`) that tints it navy (**#052037** at alpha 0.56, so about #031220 on screen), draws a 1-2 px
  **sky-blue outline #55c9ff**, a soft dark outer glow, and a **blue horizontal scan-line glow** (#538ffc at the
  centre) behind the image. No chamfers, no brackets, no amber.
- **Mini row**: a pill with bowed ends (texture `ME2_HUD_I76`): navy **#002b4d at alpha 0.30** in the middle,
  darker toward the right (#00111e at alpha 0.49), **outline #55c3ff**, and the same blue scan-line glow (#568ffa)
  under the icon on the left. Icon: white (#ffffff, 1.5 px strokes), 45 x 32 at the left. Text: one field, 24 px,
  white, left-aligned, wraps, shrinks to fit (`DoAction.as:49-52`).
- **Palette**: ME3 is **blue on navy/black with gold art**: neither ME1's cyan-on-navy strip (#8cdbdc) nor ME2's
  amber card. Its outline blue #55c9ff is brighter and more saturated than ME1's #8cdbdc.

### 3.6 Motion (30 fps)

- **Card in** (`active`, frames 2-14 = **0.40 s**; sprite 117 via `conv_timeline.py`):
  - uniform scale about the card centre: **0.90** (f2) -> 0.94, 0.99, 1.02, 1.06 -> **1.10 at f10 (0.27 s)** ->
    1.056, 1.025, 1.006 -> **1.00 at f14**: an ease-out-back pop, as ME2 but uniform (ME2 was 1.10 wide x 1.14 tall);
  - alpha of frame and pile 3, 13, 28, 51, 79, 114, 155, 202, 256 / 256 on f2-f10: quadratic ease-in, full at
    0.27 s; the text follows: 0.75 at f10, 1.0 at f14;
  - no slide, no tint, no scan line moving. The frame-14 script still calls `mcBackGround.mcBGOutline.play()`, but
    ME3's background has no `mcBGOutline`, so **ME2's decaying outline is gone** (a leftover call).
- **Hold**: `DisplayTime` per kind (3.3), timed natively, as ME2. A card is on screen about 0.40 + DisplayTime +
  0.33 s (whether the hold starts at f2 or after the open is native, unverified).
- **Card out** (`deactive`, frames 15-25 = **0.33 s**): alpha 207, 164, 125, 92, 64, 41, 23, 10, 3, 0 / 256
  (about (1-t)^2), while everything **sinks 10 px** with an ease-out. Frame 25 reports `NotificationComplete`.
- **Mini row in** (`in`, frames 2-11 = **0.30 s**): the row starts **30 px below** its slot at alpha 0 and rises:
  offset 30, 23.8, 18.2, 13.4, 9.3, 6.0, 3.4, 1.6, 0.4, 0; alpha 0, 0.21, 0.39, 0.55, 0.69, 0.80, 0.89, 0.95, 0.99,
  1. Both are quadratic ease-outs. No scale, no glint.
- **Mini row out**: **not in the movie** (frame 11 loops to the resting frame 1 and stops). The engine hides or fades
  it; `m_fMiniNotificationAnimTime = 1.0` s is the likely duration of that (or of the shift), unverified.
- Private contact sheet: `scratch/me-notify-research/me3/data/me3_notification_sheet.png` (1950 x 1919): the card
  at f2-f24 (entry, rest, exit), the card with 1, 3 and 8 pile cards, the mini row's entry, and a 16:9 frame with
  the card and four rows at rest plus 25/50/75 % guides. Texts are real TLK strings in a substitute font.

### 3.7 Several at once, holding back, merging

- **Card**: one at a time; priority per kind (3.3: TreasureError 500, level up and achievements 120 ... war
  assets 25, credits 10), `SFXNotificationPriotity` and `NOTIFICATIONPRIORITY_{UNDEFINED,NORMAL,HIGH,MAX}` as in
  ME2. The pick order is native (inference: highest priority first, then age).
- **Mini rows**: up to 4 visible together (`m_nNumMiniNotifications = 4`), each with its own 1.5-2 s timer
  (inference from per-ID tracking `m_aCurrentlyDisplayedMiniNotificationIDs`). Card and rows can be on screen at
  the same time (they are separate widgets; a capture would confirm).
- **Holding back** [LE3 code, class defaults of all 26 `SFXGameMode*` classes, `me3/data/default_props.txt`]:
  `bQueueAndSuppressNotifications = True` in exactly six: **Conversation, Cinematic, GUI (menus), Movie,
  PowerWheel and WeaponWheel**; false in normal play. The two wheels are new: LE2's PowerWheel and WeaponWheel
  defaults set neither flag (checked in `me2/sfxgame/exports` with the same `default_props.py`).
- **Merging**: `bMergeNotifications = True` in 20 of the 26 modes, including those six **and Default (normal
  play)**, Galaxy, Vehicle, Atlas (the mech), Command and others; false only in Base, Dying,
  IllusiveManConflict, MultiLand, Orbital and Photo. LE2's Default set no merge flag. So in ME3, unlike ME2,
  repeated mergeable pick-ups fold into one "+n" row even during play (inference from the flag names; the merge
  itself is native).

### 3.8 Sounds (names only)

`LevelUp`, `PUTech`, `PUWeapon`, `PUGeneric` (weapon mods, armor, ammo, supply drop, bonus power), `PUResearch`,
`PUUpgrade`, `PUFullError`, `PUMediGel`, `PUAmmoHeavy`, `MPBonusCreditsEarned`, and **`MPMatchResultsEventGAWGlobal`
for "War Asset Acquired"**. Credits, journal, codex, XP, Paragon/Renegade and the other war-asset kinds are silent.
None were listened to.

### 3.9 War assets and the private-terminal message

- **War assets: yes, typed.** Six kinds (3.3) with 4 s cards. Each asset in the Galaxy-at-War table carries
  `bShowNotificationOnAward=true` and an optional `NotificationImagePath` (`coalesced.txt:2057-2277`).
- **"New message at your private terminal": no HUD kind.** There is no mail kind, no mail image among the
  notification textures (unlike ME2's unused `NewEmail_256`), and `GUI_GlobalIcons.Notifications` is absent from
  `Startup.pcc`. What exists:
  - spoken-style lines in the TLK: 589427 "Commander, you've got a new message at your private terminal.",
    589428 "Unread messages at your private terminal, Commander.", 597222 "Commander, there's a new message at your
    private terminal." (and 710618-710621 "...private messages terminal..."); these read like **voice lines**
    (inference; speaker and trigger unverified);
  - an entry "Shepard's Private Terminal / Unread Messages / Read your new messages." repeated 11 times
    (315162-315167, 388488-391117), which looks like a **journal-style task** (inference; if so it would surface as
    the "Journal Updated" card);
  - the Kismet action `SFXSeqAct_EmailChoiceGUI` with plot flags `m_id_HaveNewEmail = 18514` and
    `m_id_NeedNotification = 18521` (`coalesced.txt:14552-14554`): the game tracks "needs a notification", but how
    that is shown is in Kismet, not read here (unverified).

## 4. Original releases vs Legendary Edition

- Only LE files were examined.
- The LE1 HUD was redone toward ME2/ME3 [web], so the original ME1 notification may differ (unverified).
- ME2 and ME3 LE are remasters [web: PC Gamer], so the notification logic is probably close to the originals
  (unverified).

## 5. What extraction needed / still needs

| Game | Files | Status |
|---|---|---|
| LE2 | `Game/ME2/BioGame/CookedPCConsole/Startup_INT.pcc` (37.7 MB) holds the movie (export 1764) and the notification images; `SFXGame.pcc` (20.9 MB) holds the handler and queue classes | **done** (section 2). Steps: `decompress_pcc.py` (Oodle under Wine) on both, `pcc_tables.py`, `me2/ffdec_me2.sh`, `conv_timeline.py`, `me2/notif_frames.py`, `tex2png.py`, `me2/bytecode_refs.py`, `me2/default_props.py`, `me2/contact_sheet.py`. Open: the native queue order, the hold start, the flourish |
| LE3 | `Game/ME3/BioGame/CookedPCConsole/Coalesced.bin` (1.4 MB), `BIOGame_INT.tlk` (2.6 MB), `SFXGUIData_Notifications.pcc` (1.5 MB, images only), `Startup.pcc` (13.6 MB, holds the movie, export 19), `SFXGame.pcc` (18.7 MB, class defaults); `Binaries/Win64/MassEffect3.exe` names | **done** (section 3). Steps, all in `me3/tools/`: `coalesced3.py`, `tlk3.py`, `decompress3.py` (Oodle under Wine, keeps header + chunks only, no joined copy), `tables3.py`, `ffdec_me3.sh`, `notif_frames3.py`, `conv_timeline.py` (survey), `tex2png3.py`, `outline_scan.py`, `sample_px.py`, `me2/default_props.py`, `exe_strings.py`, `contact_sheet3.py`. Open: the native queue and mini-row logic (slot order, exit, shift), whether the pile and the progress bar are used, the safe rectangle on PC, the message notice's trigger |
| LE1 | done | an in-game screen capture to settle the hold time (section 1.4) and the event-to-icon mapping |

Unread here: the ME1 TLK strings (the exact wording, e.g. "Codex Entry: …") and the UnrealScript that calls
`CreateIconDumpListItem` (it would give the timeout and the icon per event).

---

## 6. What this means for our notification cards (recommendations; the plan is unchanged)

Mapped to `docs/plan-notifications.md` sections 3, 5 and 6. ME1, ME2 and ME3 now all have measured values.

**Side by side** (ME sizes converted to 1080p; "our design" = the decisions recorded in
`docs/plan-notifications.md` (M1-M18) and the S1b drawing code `notify/src/card.rs:741-747`,
`notify/src/motion.rs:29-31`: the ME1 strip for simple notifications, the media card for rich ones (M18), a
bottom-right stack of up to 3 (M2, M3), newest nearest the panel (M16), ME1 motion (M1), cyan (M17)):

| | ME1 strip | ME2 card | ME3 mini row + card | our design |
|---|---|---|---|---|
| Size | about 308 x 48 visible | **520 x 362** | row **429 x 60**; card **459 x 295** | strip: ME1's 205.5 x 32 stage px scaled by screen height / 720, so 308 x 48 at 1080p; card 300 x 130 |
| Place | bottom right, 73 % down, touching the right edge | **middle right**, 44-78 % down, 121 px from the edge | rows **top right** (8-32 % down); card **bottom right** (65-93 % down), 10 px from the edge | both bottom right, above the panel (M2) |
| Split | one widget for everything | one widget for everything | **counters -> rows, events with art -> card** (`bIsMini`) | simple -> strip, rich -> card |
| Content | icon + one line | title (2 lines) + subtitle + 240 x 91 image + body (100 chars) | row: icon + one line; card: title, subtitle on a progress band, 2:1 image, no body | strip: icon + line; card: art, title, text, controls, actions |
| Frame | none; navy band fading to the edge, 2 hairlines | chamfered octagon, amber outline, orange-to-dark gradient, bracketed image frame | bowed-side black/navy panel, sky-blue outline, blue scan-line glow | strip: ME1's band and hairlines; card: our me1 style |
| Palette | cyan #8cdbdc on navy #040f43 | amber #feb770 / #ffcc99 on #c83600 to #180000, cyan art | blue #55c9ff on navy #052037 over black; title/subtitle fields authored #ffca65 / #a3e4ff (in-game colour unverified), white rows, green "+n" from the strings | cyan #8cdbdc on navy, amber only for hover / focus (M17) |
| In | slide from the right, 1.13 s, blue tint | **pop in place**, 0.40 s, overshoot +10-14 %, bright outline | row: rise 30 px + fade, 0.30 s; card: ME2 pop, 0.40 s, 0.90 -> 1.10 -> 1.00 | ME1's: 1.13 s eased slide from the right, fade-in from blue, one glint (M1) |
| Out | fade in place, 3 s | fade + sink 10 px, 0.33 s | row: native (unverified); card: fade + sink 10 px, 0.33 s | ME1's fade in place, about 3 s (M1, M4) |
| Several | stack upward, newest at the bottom | one at a time + tab strips for the waiting ones | up to 4 rows at once + one card at a time | up to 3, growing upward, newest nearest the panel (M3, M16); "+N" for the waiting ones (M11) |

1. **Position.** ME1 matches the owner's chosen slot (M2): bottom right, anchored to the corner, just above the
   bottom HUD (the radar there, our panel here). ME2 sits higher, in the middle right, and is not anchored to a
   corner. **ME3 brings the card back to the bottom right** (snapped to that corner, centre 79 % down) and moves
   the small rows to the **top right**. So two of three games support M2 for the card; the strip's corner is the
   open point (Q12).
2. **Entry motion.** ME1 slides in **from the right edge** with a long ease-out (1.13 s) and fades in **from blue**.
   ME2 **pops in place** (0.40 s, quadratic fade-in, overshoot then settle), with a 3 px amber outline that thins
   and fades over 2.9 s.
   - M1 now uses ME1's own motion (it replaced the earlier KWin-spring choice, about 0.27 s).
   - For an "ME1" look, add the blue-to-neutral tint during the fade, and optionally the one-shot hairline glint
     sweeping right to left. For an "ME2" look, a scale pop (about 1.10 at 0.27 s, back to 1.0 at 0.40 s) plus the
     fading outline.
   - ME3 uses **two motions**: the small rows **rise 30 px into place** while fading in (0.30 s, quadratic
     ease-out), and the card keeps ME2's pop (uniform 0.90 -> 1.10 -> 1.00 over 0.40 s, no outline decay). ME3
     never gives its card a side slide, so whether the rich card should share the strip's ME1 slide is Q13.
3. **Exit motion.** ME1 **fades in place over about 3 s**; ME2 and ME3's card fade in 0.33 s while sinking 10 px.
   None slides out sideways. Ours now fades in place as ME1 (M1/M4), which all three games support.
4. **Duration.** ME1 is unverified (perhaps about 1.3-3 s plus a 3 s fade). ME2 is 1.5 s for pick-ups, 2.5 s for
   level up and achievements, 4 s for weapons and tech, and **5 s for journal and codex**, plus about 0.73 s of animation.
   ME3 keeps those values and adds war assets at 4 s and an error at 6 s; its rows last 1.5 s (ammo 2 s).
   KDE's default 5 s matches the ME2/ME3 journal and codex value; ME3 suggests a shorter time (about 1.5-2 s) for
   strips than for cards.
5. **Stacking.** ME1 puts the **newest at the bottom** slot and pushes older rows up, with no cap and no gap
   closing. ME2 shows **one card at a time** and hints at the waiting ones with edge strips (a pile of cards
   behind). ME3 shows **up to 4 rows at once** in fixed slots (a cap, like our 3) **and** one card; the slot order
   for new rows is native (unverified).
   - Ours (M3, M16: up to 3, newest nearest the panel) follows ME1's order and is close to ME3's cap of 4.
6. **Layout.**
   - ME1 is a one-line 32 px strip: a navy multiply band fading toward the edge, a cyan icon on the left, one line of
     12 px cyan text, top and bottom hairlines, no frame, no corners.
   - ME2 is a large card with title, subtitle, a framed image band and body; in content it is the nearest to our
     media card, but 1.7 x as wide and 2.8 x as tall.
   - For our me1 style the strip's palette fits the card: band #040f43 (a0.80 to a0.30), text, icon and lines
     #8cdbdc, highlight #c1ecef. An "me2" style would use #feb770 lines, an orange-to-dark gradient and chamfered
     corners.
   - ME3 is the **precedent for our two-widget design**: its rows are exactly "simple" (icon + one line, no art,
     no actions) and its card exactly "rich" (title, subtitle, art). Its card is smaller than ME2's (459 x 295)
     but still 1.5 x as wide and 2.3 x as tall as our 300 x 130 media card. An "me3" style would be a navy panel
     with bowed sides, a #55c9ff outline and a blue scan-line glow behind the art; it stays in the cyan/blue family.
7. **Merging.** ME1 merges a repeat of the same kind into its row ("+N"). ME2 merges mergeable kinds only while
   notifications are held back (conversation, menu, cinematic). ME3 sets the merge flag **in normal play too**,
   and only its strip kinds are mergeable.
   - Ours: "every notification gets its own card" (KDE `GroupDisabled`, plan section 6); still the plan, see Q5/Q14.
   - ME2/ME3's "hold back while in a menu or conversation" resembles KDE's do-not-disturb / fullscreen inhibition.
8. **Sound.** All three games have an arrival cue, and ME1 also has a separate level-up cue and a fade cue. ME3
   leaves frequent counters (credits, XP, Paragon) silent.
   - N12 (play `sound-name`) is compatible.
   - A default "add" cue from our own sound theme (`scripts/install-sound-theme.sh`) would match the games.
9. **Timeout line.** No ME game shows a timeout indicator. The ME1 hairlines are a one-shot glint, and ME2's
   outline fades over a fixed 2.9 s whatever the display time, so neither is a countdown. ME3's card has a
   100-frame progress bar behind its subtitle, but nothing in the movie drives it (unverified whether it is ever a
   countdown). The thin top line (the
   owner's brief) is our own addition; ME2's fading outline is the closest precedent for "an edge that decays".
10. **Interaction.** ME notifications are passive. Our clickable card, X, hover pause and actions are
    desktop-necessary additions with no game precedent.

### Open questions (conflicts with the owner's decisions; for the owner, not changed here)

Status: Q1 is answered by M18 (strip for simple, card for rich), Q2 and Q3 by M1/M4 (ME1 slide in, fade out),
Q4 by M16 (newest nearest the panel), Q8 by M17 (cyan #8cdbdc, amber for hover / focus), Q9 by M2 (bottom right).
They are kept below for the record. Q5-Q7, Q10, Q11 and the new Q12-Q16 are open.

- **Q1 Shape**: ME1's real notification is a **one-line 32 px strip**; ME2's is a **large framed card** (520 x 362
  at 1080p). Keep the 300 x 130 media card (decided), offer an "ME1 strip" variant for simple notifications (title
  only, no actions), or borrow ME2's chamfered frame and image band for the card?
- **Q2 Entry**: keep KWin's 0.27 s spring (M1), or an ME1 option: a 1.13 s eased slide with a blue-tinted fade-in
  and a hairline glint?
- **Q3 Exit**: keep the slide-out (M4), or ME1's 3 s fade in place?
- **Q4 Stack order**: ME1 puts the newest at the bottom (nearest the panel) and pushes older ones up. Our plan puts
  the oldest nearest the panel (KDE). Which?
- **Q5 Merging**: ME1 and ME2 fold repeats into one row ("+N"). Our plan never merges (KDE). Keep it?
- **Q6 Priority**: ME2 orders by per-kind priority (level up 120 > achievement > journal 100 > codex 80 >
  pick-ups). KDE orders by urgency, then age. Is the KDE order fine?
- **Q7 Timeout line**: no ME precedent. Keep it as the owner's addition (decided), or make it hideable in the me1
  style?
- **Q8 Colours**: ME1 notifications are **cyan on navy**, ME2's are **amber on dark red-brown with cyan art**,
  and our media card's me1 controls use amber. Should the notification text and line be #8cdbdc in the me1 style,
  or does the owner's amber memory come from ME2?
- **Q9 Position**: the owner remembered "middle right or near bottom right". Measured: ME1 = bottom right (73 %),
  ME2 = middle right (44-78 %, centre 61 %). Keep M2 (bottom right, ME1-like), or offer an ME2-like middle-right
  slot?
- **Q10 Several at once**: ME2 shows one card and a pile of edge strips for the waiting ones. Is that worth
  offering instead of a visible stack (it saves space, but hides content)?
- **Q11 Hold back**: ME2 holds notifications during conversations and menus and merges repeats afterwards. Should
  our cards do the same while a fullscreen app has focus (KDE has a similar inhibition)?

New from ME3 (section 3):

- **Q12 Strip corner**: ME3 puts its simple rows in the **top right** and its card in the bottom right, so the two
  never compete for space. Our direction stacks both bottom right. Keep one bottom-right stack, or move strips to
  the top right as ME3 does?
- **Q13 Strip entry**: for the strip, ME1 slides 230 px in from the right over 1.13 s; ME3's row rises 30 px while
  fading in over 0.30 s. Which motion should "ME1 motion" mean for the strip, and should the rich card instead
  use ME3's pop (0.90 -> 1.10 -> 1.00, 0.40 s)?
- **Q14 Merging and time per widget**: ME3 merges only strip kinds (also during normal play) and gives strips
  1.5 s versus 2.5-5 s for cards. Should our strips merge repeats from the same app into "+n" and time out
  sooner than cards?
- **Q15 Card art**: ME3's card is mostly image (2:1 art, 60 % of its height) with a title and a subtitle and no
  body, on a blue frame. Should the media card's art area follow that proportion, or stay as planned?
- **Q16 Cyan vs blue**: ME1's cyan is #8cdbdc; ME3's outline blue is #55c9ff (more saturated, on near-black navy).
  Which cyan should the me1 style use for notifications?

## 7. Sources

- Private, primary (LE1):
  - `scratch/me-ui-extract/survey/PC_ME_HUD/scripts/frame_1/DoAction.as` (lines cited above);
  - `.../scripts/DefineSprite_51_EventIconMC/frame_{1,35,126}/DoAction.as`;
  - `.../PC_ME_HUD.xml` (sprites 50, 51, 18, 22; morph 19; EventHolder placement);
  - `.../PC_ME_HUD.symbols.txt:178-209`;
  - `.../PC_ME_HUD/elements.md:26`;
  - `.../survey/survey.md`.
- Private, primary (LE2), all under `scratch/me-notify-research/me2/`:
  - `ME2_HUD/ME2_HUD.xml` (header line 6; sprites 89, 95, 96, 102, 103; morph 93 at 6335; scaling grid at
    6629-6631; mcNotification at 7061-7062);
  - `ME2_HUD/scripts/frame_1/DoAction.as:59-63, 114, 253-274, 323, 356-364`;
  - `ME2_HUD/scripts/DefineSprite_103/frame_{1,14,25}/DoAction.as`, `DefineSprite_95/frame_90`,
    `DefineSprite_5_NotificationFlourish/frame_{1,31}`;
  - `ME2_HUD/ME2_HUD.tree.txt:180-236`, `ME2_HUD/ME2_HUD.symbols.txt`, `notif_frames.txt` (geometry at frames 10,
    14, 25);
  - `startup/exports.txt` (export 1764 the movie; 2389-2409 the notification images; 2498-2516 the HUD textures);
  - `sfxgame/exports.txt` (`BioHintSystemBase`, `SFXSFHandler_HUD`, `SFXGameModeBase` members), the class defaults
    via `default_props.py`, and the bytecode name scan via `bytecode_refs.py`;
  - `MassEffect2.exe` UTF-16 strings (`%s.Tabs.%s%d._visible`, `%s.text.*.htmlText`, `NotificationImage`, `active`,
    `deactive`, `ShouldQueueAndSuppressNotifications`, `ShouldMergeNotifications`), read in place.
- Private, primary (config): `Coalesced_INT.bin` of LE1 (`SFXGame.BioEventNotifier`) and LE2 (`m_NotificationData`,
  `BioEventNotifier`, `HandlerLibrary`, `BioHintSystemBase`), read in place.
- Private, primary (LE3), all under `scratch/me-notify-research/me3/data/` (scripts in `../tools/`):
  - `coalesced.txt` (lines 18-29, 1618-1643, 1726, 1777, 2057-2277, 8935, 9733-9741, 10024-10058, 13891-13975,
    14552-14554), from `Coalesced.bin` via `coalesced3.py`;
  - `tlk_int.txt` (ids 282809-724394 for titles; 315162-391117, 589427-597222, 710618-710621 for the terminal
    lines), from `BIOGame_INT.tlk` via `tlk3.py`;
  - `ME3_HUD/ME3_HUD.xml` (stage in the header; sprites 101, 106 with its scaling grid, 113, 116, 117, 146, 147,
    148), `ME3_HUD/scripts/frame_1/DoAction.as:10-52, 89-120, 284-299, 382`,
    `scripts/DefineSprite_117/frame_{1,14,25}`, `scripts/__Packages/com/SFXPositionHelper.as`, `SFXScreen.as`,
    `ME3_HUD.tree.txt:102-214`, `notif_frames.txt` (frames 2, 6, 10, 14, 20, 25);
  - `startup/exports.txt` (export 19 the movie; 603-607 the card, tab, bar and row textures),
    `notifications_pkg/exports.txt`, `sfxgame/exports.txt`, `default_props.txt` (game-mode and HUD class defaults);
  - `tex/*.png` (decoded textures), read with `sample_px.py` and `outline_scan.py`;
  - `MassEffect3.exe` names (`ShowMiniNotification`, `ClearMiniNotification`, `m_nNumMiniNotifications`,
    `m_aCurrentlyDisplayedMiniNotificationIDs`, `OnMiniNotificationComplete`, `SFXHUDMiniNotification`,
    `m_bNotificationIsPaused`, `ShouldQueueAndSuppressNotifications`), read in place with `exe_strings.py`.
- ME3 tools, source read via `gh api` (nothing downloaded or run):
  - [ME3Tweaks/LegendaryExplorer](https://github.com/ME3Tweaks/LegendaryExplorer), GPL-3.0:
    `LegendaryExplorerCore/Coalesced/CoalescedFileXml.cs` (`Deserialize`), `Huffman/Decoder.cs`,
    `CoalescedConverter.cs`; latest release 6.6.0.6689;
  - [gibbed/Gibbed.MassEffect3](https://github.com/gibbed/Gibbed.MassEffect3), zlib:
    `Gibbed.MassEffect3.Coalesce/Gibbed.MassEffect3.Coalesce.csproj`, `Gibbed.MassEffect3.FileFormats/CoalescedFile.cs` (read); no releases.
  - The TLK layout used by `me3/tools/tlk3.py` was not read from any source this session (from memory of the
    TalkFile format; validated against the file only, see 3.1).
- Web (search snippets; the pages returned HTTP 403):
  - [Nexus mod 981, Smaller Notifications](https://www.nexusmods.com/masseffectlegendaryedition/mods/981);
  - the "1.5s to 5s" quote came from a Nexus LE mod listing in the same search; which mod page it belongs to was
    not confirmed (candidates: [mod 1895](https://www.nexusmods.com/masseffectlegendaryedition/mods/1895),
    [mod 2777](https://www.nexusmods.com/masseffectlegendaryedition/mods/2777)).
- Web, LE changes:
  - [RPG Site](https://www.rpgsite.net/feature/10719-mass-effect-legendary-edition-whats-changed-in-mass-effect-1);
  - [Screen Rant](https://screenrant.com/mass-effect-legendary-edition-remaster-differences-changes-original/);
  - [PC Gamer](https://pcgamer.com/in-mass-effect-legendary-edition-the-first-game-is-a-partial-remake-the-sequels-are-remasters).
- Not found: a Fandom wiki page or designer write-up describing notification placement or motion for any of the
  three games. GitHub code search for the ME2 config names gave nothing relevant.
