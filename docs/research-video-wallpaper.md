# Video wallpaper: which backend uses the least memory? (2026-11-20)

Question (owner): which video-wallpaper backend uses the least memory, or is it only a matter of encoding? The owner
would rather use wallpiper but suspects it costs more RAM. Measured by a subagent on this machine (AMD Strix Halo APU,
Radeon 8060S, KDE Plasma 6.8 Wayland, panel 2560x1600 at scale 2, mpv 0.41, FFmpeg 9.0.2); scripts and raw results in
scratch/video-wp/. All memory in MiB; "total" = process PSS + GPU GTT + GPU VRAM (all system RAM on an APU, VRAM
possibly a fixed carve-out). Each figure is one 15-20 s window.

## Short answer

Encoding is not the main factor. In order of effect: which backend (Wallpaper Engine under Proton is estimated several
times heavier) > video/output resolution > hardware vs software decode (mostly CPU, not RAM) > number of reference
frames > codec (small, can even reverse). The current wallpaper (~/Videos/citadel-loop.mp4: H.264 High, 1080p25,
8-bit 4:2:0, 3.3 Mbit/s) is already the cheap case.

## Backends

| Backend | RAM incl. GPU | CPU (one core) | Status |
|---|---|---|---|
| mpvpaper, VAAPI, current video | 105 + 29 + 92 = 226 | 2.5 % | measured |
| mpvpaper, software decode, current video | 210 + 16 + 32 = 258 | 11.4 % | measured |
| mpvpaper, VAAPI, H.264 1080p `-refs 1 -bf 0` | 95 + 22 + 69 = 186 | 2.3 % | measured |
| mpvpaper, VAAPI, AV1 1080p / 2560x1600 | 237 / 295 | 1.7 % | measured |
| Plasma smart-video plugin (inside plasmashell) | ~150-300 (not separable from plasmashell) | ~2-5 % | estimated |
| wallpiper (Wallpaper Engine under Proton + dma-buf capture) | ~800-2000 | ~10-25 % | estimated, not run |
| Own libmpv / GStreamer (VAAPI) wallpaper in normandy-shell | ~150-300 | ~2-4 % | estimated |

- mpvpaper on Plasma starts paused (its layer surface sits behind Plasma's desktop window, so it gets no frame
  callbacks; it plays only after `set pause no` over mpv's IPC). mpvpaper forces libmpv's render output, so
  `--vo=dmabuf-wayland` has no effect.
- wallpiper: the real Wallpaper Engine (wallpaper64.exe) under Proton (wineserver, services, runtime, plus the Chromium
  UI when its panel is open); a Vulkan layer exports frames as dma-bufs (3 slots, ~49 MB at 2560x1600) that the
  dev.wallpiper.kde plugin imports into plasmashell. Video is decoded by Wine's mfplat/winegstreamer, probably on the
  CPU, so the file's encoding barely helps. Right tool for real Wallpaper Engine scene/shader wallpapers, wrong one
  for a looping MP4. No measured numbers exist (needs Steam/Proton; not started).
- Smart-video plugin: its libraries are tiny (Qt Multimedia + FFmpeg code ~2.5 MiB PSS); plasmashell's 694 MiB PSS
  and 556 MiB VRAM cover the whole shell. Isolating the plugin would need a static-wallpaper baseline (a settings
  change, not done).

## Encoding (headless decode of 45 s cuts of the current video)

| Variant (25 fps) | Software decode PSS / CPU | VAAPI total / CPU |
|---|---|---|
| H.264 1080p (source / crf23) | 170-174 / 10-12 % | 214-220 / 1.8 % |
| HEVC 1080p | 190 / 11.4 % | 225 / 2.0 % |
| AV1 1080p | 139 / 10.6 % | 147 / 1.3 % |
| VP9 1080p | 121 / 7.6 % | 157 / 2.2 % |
| H.264 / HEVC / AV1 / VP9 at 2560x1600 | 283 / 326 / 217 / 182 | 345 / 373 / 202 / 229 |

- Hardware decode cuts CPU from ~10-18 % to 1-2.5 % but total RAM stays similar (fewer CPU buffers, more GPU surfaces).
- Resolution matters more than codec: 1080p -> 2560x1600 adds ~60-85 MiB of VRAM for no visible gain on a background;
  keep 1080p and let the player scale/crop (`panscan=1`).
- Codec moves memory by roughly +/-10-30 % depending on the pipeline (AV1 was smallest decode-only, but larger than
  H.264 through mpvpaper because of its surface pool). HEVC was never better than H.264.
- Fewer reference frames (`-refs 1 -bf 0`) saved 18 % through mpvpaper, more than any codec switch (single run).
- 30 vs 25 fps: no memory difference, ~15 % more CPU in software decode.
- Caveat: `mpv --vo=null --hwdec=vaapi` silently decodes in software (no hwdec context), so the VAAPI rows used
  `ffmpeg -hwaccel vaapi -hwaccel_output_format vaapi ... -f null -`.

## Recommendation

- On Plasma: keep the smart-video plugin (shares plasmashell's process and GL context); not mpvpaper (paused behind
  the desktop, needs an unpause hack).
- wallpiper only for real Wallpaper Engine scene wallpapers.
- normandy-shell's own wallpaper (roadmap: wallpaper): libmpv render API or GStreamer with VAAPI, 1080p source, no audio,
  pause when covered or idle.
- Encode (hardware-decodable, 8-bit 4:2:0, 1080p, source frame rate, few reference frames):

```
ffmpeg -i in.mp4 -an -vf "scale=1920:1080:flags=lanczos,fps=25" -pix_fmt yuv420p \
  -c:v libx264 -preset slow -crf 23 -profile:v high -refs 1 -bf 0 -g 250 \
  -movflags +faststart out-1080p25-h264.mp4
```

AV1 / VP9 save disk space, not meaningful RAM.
