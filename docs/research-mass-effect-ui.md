# Research: Mass Effect UI design, Legendary Edition changes, and how to inspect it

Researched 2026-11-08 by web only (nothing installed or downloaded). Read-only; no game files inspected.
Honest headline: primary sources on the visual design (palette, fonts, motion, sound) are thin. Most of what I could open is tooling documentation and secondary press. Items below marked "not confirmed" were not backed by a page I opened.

## Summary (10 lines)

1. All three games draw their UI with Scaleform GFx (Flash-style SWF) inside Unreal Engine 3 packages. BioWare signed a multi-year Scaleform deal starting with the first Mass Effect (2006 trade news).
2. ME3Tweaks docs confirm the SWFs sit inside PCC packages (class GfxMovieInfo in ME3, BioSWF in ME1) and can be dumped and edited with JPEXS FFDec plus Legendary Explorer.
3. Textures referenced by SWF shapes live in the PCC, not the SWF, and appear blank in JPEXS. Fonts are not editable normally (font not found; use Raw Edit).
4. UI was authored for 720p/4:3-ish stages (HUD example 1280x720); community reports scaling problems at 4K and ultrawide in LE (forum anecdotes, not official).
5. Legendary Edition: the one UI change that two secondary sources agree on is a new ME1 HUD in the style of the sequels (main-menu redesign and Mako UI are from a fan wiki snippet, not confirmed on the page).
6. No official BioWare/EA UI changelog was found; every official page I tried was 404, 403 or age-gated.
7. ME1 original UI criticism is documented (Kotaku 2012, Majewski series); ME2 had eight full HUD revisions per a BioWare interview snippet (not opened).
8. Exact hex colours: no primary source found. Do not treat any hex here as official. Palette descriptions below are low confidence.
9. Typefaces: not confirmed. Handel Gothic for the logo is claimed by a wiki-style source; "Myriad Pro" in LE1 UI is from a Nexus mod description seen only as a search snippet (page returned 403).
10. Verdict: installing the game and inspecting it locally WOULD materially beat web research for exact colours, layouts, fonts, textures and sounds. Keep extracted assets private, reference only.

## 1. Design language of each game

What I can support:

- ME1 (2007): The original UI was widely criticised: generic reused sliders in character creation, italic diagonal health bars hard to compare, poor equipment screen (Kotaku summary of Krystian Majewski's series, 2012-02-25). The PC release replaced the 360 radial wheel with on-screen controls and hotkeys, with project director Diarmid Clarke saying the HUD "can't look like a piece bolted onto" the game (GameBanshee, 2008-04-09, quoting a GameSpot interview; I read the GameBanshee summary, not GameSpot).
- ME2 (2010): BioWare said the interface removed the need to open a menu to change ammo (Dorian Kieken interview snippet, AlteredGamer) and that the HUD went through eight full revisions (snippet from an interview, source page not opened). Art direction credited to Derek Watts (Casey Hudson interview, CGMagazine; snippet only).
- ME3 (2012): BioWare's Brenon Holmes said in 2011 the team was investigating an "environmental HUD" like Dead Space 2 (headlines at GamesRadar and Gematsu; both article bodies failed to load, so speaker and wording are from a search snippet only). Whether this shipped as such: not confirmed. The Omni-tool as an in-world holographic UI: not confirmed by any page I opened.
- Typography: a TV Tropes-style source claims the Mass Effect logo word "Effect" used Handel Gothic up to Andromeda and the LE, and that Korataki was used widely in UI (search snippet; wiki-level, not confirmed). Eurostile-like typefaces are a common guess for sci-fi UI; no Mass Effect-specific proof found.
- Colour palette, glow/bloom/scanlines, holographic motifs, motion and sound cues: no primary source found. From general familiarity (NOT confirmed, verify in game): ME1 UI is cool blue/teal on dark with beveled panels; ME2 introduces amber/orange as the accent against blue-grey; ME3 Omni-tool is amber/orange. Note this repo's own README already uses amber for "on" and blue for "off" in the media widget.
- Title/save-select/loading screens, Codex, Galaxy Map, power wheel specifics: not confirmed (no primary page read).

## 2. What the Legendary Edition changed in the UI

- Wikipedia's LE article (accessed via fetch, citing Game Informer, Kimberly Wallace, 2021-05-14) lists a new ME1 HUD as the main UI change. Also: photo mode in each game (PC Gamer, 2021-04-16), a launcher for all three games, higher resolution and frame rate (BioWare blog, Casey Hudson, 2020-11-07 per Wikipedia's citation; the blog URL I guessed 404'd), AI-upscaled textures (GamesBeat, 2021-02-02), a dedicated melee button and stickier aim assist for ME1 (GameSpot, 2021-02-03), shortened elevators.
- A search result summary (fan wiki/Steam, secondary, not opened) says ME1's health moved to bottom centre with squadmate health and medi-gel beneath, shields became solid bars, the Mako got a clearer UI, and the main menu was redesigned. Treat as probable, not confirmed.
- Resolution/scaling: EA forum threads report 4K not selectable until editing GamerSettings.ini (ResX/ResY), ME2 HUD too large on 21:9, ME1 LE HUD fine. A modder statement says the original ME3 UI was built around 4:3/16:9 at 720p. These are user reports, not BioWare statements.
- Controller/mouse support changes: not confirmed.
- Developer statements: BioWare called LE a remaster rather than a remake to preserve the originals (Game Informer, 2021-02-05, via Wikipedia). No UI-specific developer quote found.

## 3. How the UI is built and extracted

- Middleware: Scaleform GFx integrated into UE3, authoring in Flash (Game Developer / GDC08 write-ups, snippets).
- Storage: SWFs are GfxMovieInfo exports in ME3 PCCs, BioSWF in ME1; names often carry "SF" or a GUI_SF_ prefix; Startup.pcc holds many common GUIs. ME3 SWFs are uncompressed, ME1's compressed (Legendary Explorer wiki, "Scaleform Editing: The Basics").
- Manual extraction: Package Editor, Debug > Get Complete Dump, open the .bin in a hex editor and strip the first 0x20 bytes so it starts with "GFX" (same wiki page). ME3 GUI Transplanter CLI has --gui-extract and --injectswf.
- Inspecting: JPEXS Free Flash Decompiler (open source, GPL-3.0, Java; extracts resources, edits ActionScript, replaces images/sounds/fonts per its README). The wiki says JPEXS cannot preview GFX content and shapes with textures stored in the PCC render blank. Scripts under scripts/__Packages (e.g. SFXPositionHelper for edge snapping); dimensions in twips, 20 per pixel (ME3Tweaks GUI Editing Guide Part II, tested on JPEXS 9.0.0; guide undated, copyright 2012-2022).
- Legendary Explorer: GPLv3 toolset by ME3Tweaks for the OT and LE on PC only (repo README). Its wiki lists Textures in the Mass Effect Trilogy, Extracting Meshes/Textures and an Asset Database page (titles only; I did not read them).
- UModel / UE Viewer: MIT-licensed viewer/exporter for Unreal Engine 1-4 assets; its page does not name Mass Effect LE, so support is not confirmed. Fonts, sounds: not confirmed for any tool.

## 4. Legal and practical notes (no legal advice)

- ME3Tweaks FAQ says the site is unofficial, not affiliated with EA/BioWare, and Mass Effect is a BioWare/EA trademark; it does not address redistribution of game assets (me3tweaks.com/modmaker/faq).
- EA's content policy page (via search result summary; my direct fetch timed out, so unread): EA generally does not allow modifications, has published guidelines for only some games, bars commercial use of fan content and implying EA endorsement or using EA logos. I found no Mass Effect-specific modding policy. The EA User Agreement text was not read. Check these yourself before publishing anything.
- Practical reading: the tools only read the files you own locally. The repo implication is that a public project should avoid shipping extracted textures, fonts, SVG traces of game art or sounds, and should say it is unaffiliated. (Interpretation, not a legal finding.)

## Design tokens to reuse

| Token | Value / description | Source | Confidence |
|---|---|---|---|
| Accent: amber/orange for active state | Describe only; no hex confirmed | General familiarity; this repo's README already uses it | Low |
| Accent: cool blue for inactive/track | Describe only; no hex confirmed | Same | Low |
| Dark translucent panels | Near-black, translucent | Same | Low |
| Logo typeface | Handel Gothic ("Effect" in logo, to Andromeda/LE) | TV Tropes-style snippet | Low |
| UI body typeface | Myriad Pro in some LE1 UI (subtitles, dialogue wheel, popups) | Nexus mod description snippet (page 403) | Low |
| Layout grid | Design stage 1280x720, edge-anchored groups | ME3Tweaks GUI Editing Guide Part II | Medium |
| Shield/health bars | Solid bars in LE1, health bottom-centre | Fan wiki snippet; Wikipedia says new ME1 HUD | Low-Medium |
| Motion, glow, scanlines, sound | Not confirmed | None | None |

## Game files vs web research: verdict

Yes, inspecting the installed game would be materially better, because the web gave no primary source for colours, fonts or motion. Locally you could get: exact colours (from SWF shape fills and colour transforms in JPEXS, and sampled pixels from textures), real SWF layouts and animation timelines (frame counts, easing, glow filters in the ActionScript/filters), the actual font names and glyph shapes embedded or referenced, UI textures and icons, and the sound cues. Some of this needs the extra step of reading textures from the PCC via Legendary Explorer since JPEXS shows them blank.

Risks and limits: disk size of the trilogy on Steam (not confirmed here; check the store page before installing, likely tens of GB); do not run modding tools against your only copy (work on copies, keep backups); GFX preview is limited in JPEXS; texture-in-PCC and font-not-found limitations above; copyright means reference only, do not commit or redistribute extracted assets, fonts or sounds, and keep any extraction under a git-ignored scratch/ folder. Recreating the look in your own SVG/code from observed values is the safer route.

## Sources

Read (opened):
- https://github.com/ME3Tweaks/LegendaryExplorer (README; GPLv3, PC only)
- https://github.com/ME3Tweaks/LegendaryExplorer/wiki and https://github.com/ME3Tweaks/LegendaryExplorer/wiki/Scaleform-Editing:-The-Basics
- https://me3tweaks.com/guides/gui_editing_2 (undated, JPEXS 9.0.0)
- https://me3tweaks.com/modmaker/faq
- https://github.com/jindrapetrik/jpexs-decompiler
- https://github.com/gildor2/UEViewer
- https://kotaku.com/the-first-mass-effects-user-interface-sure-was-terrible-5888170 (2012-02-25)
- https://www.gamebanshee.com/kp46u (2008-04-09)
- https://en.wikipedia.org/wiki/Mass_Effect:_Legendary_Edition (secondary; cites Game Informer, PC Gamer, GamesBeat, GameSpot, BioWare blog)

Search snippets only (page bodies not read or failed):
- https://help.ea.com/en/articles/security-and-rules/ea-content-policy/ (fetch timed out)
- https://gamebanshee.com/k8ff and https://gamedeveloper.com/game-platforms/bioware-selects-scaleform-gfx-for-upcoming-titles (Scaleform deal)
- https://mcvuk.com/development-news/scaleform-joins-epics-ipp (GDC08)
- https://www.gamesradar.com/bioware-considering-environmental-hud-new-enemy-designs-for-mass-effect-3 and https://www.gematsu.com/2011/03/bioware-investigating-environmental-hud-in-mass-effect-3 (bodies unavailable/403)
- https://www.alteredgamer.com/mass-effect-2/60119-development-director-dorian-kieken-interviewed
- https://www.cgmagonline.com/interviews/interview-mass-effect-2-casey-hudson
- https://masseffect.fandom.com/wiki/Mass_Effect_Legendary_Edition/Changes_from_the_Original_Mass_Effect_Trilogy (HTTP 402, unread)
- https://www.nexusmods.com/masseffectlegendaryedition/mods/2123/ and /2122 (403, unread)
- https://TVTropes.org/pmwiki/pmwiki.php/Main/TypesetInTheFuture (fonts claim)
- https://answers.ea.com/t5/Mass-Effect-Legendary-Edition/Unable-to-select-4K-resolution/td-p/10339284 and https://forums.ea.com/discussions/mass-effect-franchise-discussion-en/bug-hud-is-way-too-big-in-me2-legendary-edition-/9195131 (user reports)

Unread / failed: primaClub Prima Games art-direction Q&A (403), EA Legendary Edition news page (age gate), blog.bioware.com guess (404), GDC Vault talks (none found for Mass Effect UI).
