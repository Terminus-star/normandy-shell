# Shell assets

Images for the parts of the Mass Effect Rainmeter suite that the HUD does not draw yet
(launcher, media player, notepad/RSS, weather). Copied unchanged, with their original file
names, from `Documents/Rainmeter/Skins/Mass Effect/<module>/` on the Windows drive, so every
file can be traced back to the skin `.ini` that uses it. Paint.NET `.pdn` sources were left out.

The four modules already ported (Clock, RAM+CPU, Hdd, net) live one level up in `assets/`.
`Bottom Bar/background.png` is byte-identical to the clock background, and `Startup` has no
images, so neither is copied.

## Licence

The skin suite is by Uruloki Burning and Stephen R Gibson, edited by RickF7666, under
**Creative Commons Attribution-NonCommercial-ShareAlike 3.0** (stated in each skin's
`[Metadata]`). That is not the Apache-2.0 licence the code is under: keep these images
non-commercial, keep the attribution, and do not relicense them.

## Sprite strips: read this before drawing anything

Most button images are **horizontal strips of 3 equal frames**, not single images. Draw one
frame, or the whole strip shows up three times side by side (the same bug the drive buttons had).
Frame width is the file width divided by 3. Verified by comparing the pixels of every frame.

| Frame | Meaning | Look |
|---|---|---|
| 0 | idle | blue, about rgb(43,135,175) |
| 1 | hover | orange (launcher, tabs) or gold (media buttons) |
| 2 | pressed | orange, byte-identical to frame 1 in 23 of 24 launcher strips |

Files that are **single images**, not strips: `Image*` in `launcher/`, the `*Active.png` tabs,
the `rotor*.png` arcs, backgrounds, and the weather icons.

## launcher/ (52 files)

The skin describes itself as "Launcher simulating the menu from Mass Effect 2": the Mission
Computer wheel. Ten entries, five on each side of a 320 px ring, drawn from:

- `ButtonL1-5*.png` and `ButtonR1-5*.png`: 3-frame strips. Each entry is a stepped shape made
  of up to three pieces: the main bar (`ButtonL1`), and small pieces `a` and `b` (`ButtonL1a`,
  `ButtonL1b`). Tiers 1 and 5 have both `a` and `b`; tiers 2, 3 and 4 have only `a`.
- `ImageL1-5*.png` and `ImageR1-5*.png`: the single-frame orange hover version of each piece.
  In the skin all pieces of one entry switch to their `Image*` together on hover. Byte-identical
  to frame 1 of the matching strip in 18 of 24 cases and near-identical in the rest.
- `rotor.png` (66x66), `rotor2.png` (43x43), `rotor3.png` and `rotor4.png` (153x153): quarter-arc
  pieces the skin spins with Rotator meters inside the ring.

The ring itself is not an image: it is Roundline meters. Its colours, from the skin variables:
active `255,156,91` (the same orange as `COLOR_DOWNLOAD` in `src/main.rs`) and passive `49,153,198`.
The ten application slots are user-defined; this install's `Applications.txt` is an empty template.

## media-player/ (7 files)

- `backgraund.png` (300x130, sic): panel background.
- `play.png`, `next.png`, `prev.png`: 3-frame strips, idle blue / hover gold / pressed dark orange.
- `Vup.png`, `Vdown.png` (57x12): 3-frame strips of 19x12 chevrons.
- `barBG.png` (189x18): background of the volume bar; the skin draws it whole.

The skin reads the player through Windows' `NowPlaying.dll`. On Linux the equivalent is MPRIS.

## notepad-rss/ (10 files)

- `Grid.png` (341x290) panel background, `toplineL.png` and `toplineR.png` (341x35) header lines,
  `Line.png` (313x33), `ButtonBox.png` (162x94).
- `BUTTON.png` (417x17): 3 distinct frames, two blues then brown.
- `notepadPassive.png` and `RSSpassive.png` (411x19): 3-frame tab strips.
- `notepadActive.png` and `RSSactive.png` (169x23): single images with the label
  ("RSS Reader") **baked into the picture**, so a different label means drawing new art.

## weather/ (77 files)

- `Frame.png` (341x286), `Grid.png` (341x290), `ToplineL.png` and `ToplineR.png` (341x35).
- `WeatherPassive.png`, `RadarPassive.png`, `BlankPassive.png` (411x19): 3-frame tab strips.
- `WeatherActive.png` and `RadarActive.png` (169x23): single images with the label baked in.
- `na.png` (93x93): fallback icon.
- `icons-day/` and `icons-night/`: 29 icons each, 93x93, named by three-digit code
  (`000.png` to `440.png`). Which code means which condition follows the provider the skin was
  written for and has not been mapped.
- `icons-wind/`: 9 arrows, 29x28, `000.png` to `360.png` in 45 degree steps.

The skin gets its data from Foreca and weather.com URLs (see its `Applications.txt`), which are
tied to that setup. A port needs a new weather source; the images are the easy part.
