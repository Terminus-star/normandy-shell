#!/usr/bin/env python3
"""Convert a Windows cursor scheme (.cur/.ani) into an Xcursor theme.

Usage: win2xcursor.py <windows-cursor-dir> <output-theme-dir> <theme-name>

Reads each Windows role's file straight from the ROLE_FILES table below, decodes every
frame at every size it ships (Windows packs 32px and 48px), and writes one Xcursor
file per role plus symlinks for the other X11/CSS names that role should answer to.
Needs only Pillow. Not a general-purpose converter: the role->file table is the
Windows 11 default filenames (busy.ani, link.ani, ...).
"""
import io
import os
import struct
import sys

from PIL import Image

# Windows role -> file in the cursor dir.
ROLE_FILES = {
    "arrow": "mass-effect-3-arrow.cur",
    "help": "help.ani",
    "appstarting": "work.ani",
    "wait": "busy.ani",
    "crosshair": "precision.cur",
    "ibeam": "text.ani",
    "no": "unav.cur",
    "sizens": "vertical.ani",
    "sizewe": "horizontal.ani",
    "sizenwse": "resize1.ani",
    "sizenesw": "resize2.ani",
    "sizeall": "move.ani",
    "uparrow": "alter.cur",
    "hand": "link.ani",
}

# Role -> X11/CSS cursor names (first is the real file, the rest are symlinks).
ROLE_NAMES = {
    "arrow": ["default", "left_ptr", "arrow", "top_left_arrow"],
    "help": ["help", "question_arrow", "whats_this", "left_ptr_help"],
    "appstarting": ["progress", "left_ptr_watch", "half-busy"],
    "wait": ["wait", "watch"],
    "crosshair": ["crosshair", "cross", "tcross", "cross_reverse", "diamond_cross", "cell"],
    "ibeam": ["text", "xterm", "ibeam"],
    "no": ["not-allowed", "crossed_circle", "forbidden", "no-drop", "circle", "dnd-none"],
    "sizens": ["ns-resize", "n-resize", "s-resize", "top_side", "bottom_side",
               "sb_v_double_arrow", "v_double_arrow", "row-resize", "size_ver", "split_v"],
    "sizewe": ["ew-resize", "e-resize", "w-resize", "left_side", "right_side",
               "sb_h_double_arrow", "h_double_arrow", "col-resize", "size_hor", "split_h"],
    "sizenwse": ["nwse-resize", "nw-resize", "se-resize", "top_left_corner",
                 "bottom_right_corner", "size_fdiag", "bd_double_arrow"],
    "sizenesw": ["nesw-resize", "ne-resize", "sw-resize", "top_right_corner",
                 "bottom_left_corner", "size_bdiag", "fd_double_arrow"],
    "sizeall": ["all-scroll", "fleur", "move", "size_all", "grab", "grabbing",
                "dnd-move", "pointer-move"],
    "uparrow": ["up-arrow", "center_ptr"],
    "hand": ["pointer", "hand2", "hand1", "hand", "pointing_hand", "link", "alias",
             "dnd-link"],
}

JIFFY_MS = 1000.0 / 60.0
XCURSOR_IMAGE_TYPE = 0xFFFD0002
# Windows ships 32 and 48. The larger nominal sizes (64, 96 - the ones HiDPI desktops
# ask for, and what other themes here carry) are resampled from the 48px source with
# Lanczos. The art is soft anti-aliased artwork with a translucent edge/shadow, not hard
# pixel art, so nearest-neighbour scaling looks blocky.
RESAMPLED_SIZES = (64, 96)
RESAMPLE_SOURCE = 48


def decode_dib(blob):
    """RGBA image from one cursor image entry (a DIB, or an embedded PNG).

    Decoded by hand rather than through Pillow's ICO plugin: that plugin builds
    transparency from the 1-bit AND mask, which flattens a 32-bit cursor's soft
    anti-aliased edges and drop shadow to fully opaque/fully transparent. The
    real alpha lives in the BGRA pixels' 4th byte.
    """
    if blob[:8] == b"\x89PNG\r\n\x1a\n":
        return Image.open(io.BytesIO(blob)).convert("RGBA")
    header_size, width, height2, _planes, bpp, compression = struct.unpack("<IiiHHI", blob[:20])
    height = height2 // 2  # DIB height counts the pixels plus the AND mask
    if bpp != 32 or compression != 0:
        raise ValueError(f"unsupported cursor DIB: {bpp}bpp, compression {compression}")
    pixels_end = header_size + width * height * 4
    img = Image.frombuffer("RGBA", (width, height), blob[header_size:pixels_end], "raw", "BGRA", 0, -1)
    if img.getchannel("A").getextrema() == (0, 0):
        # Legacy cursors with no alpha at all: fall back to the AND mask (1 = transparent).
        stride = ((width + 31) // 32) * 4
        mask = blob[pixels_end:pixels_end + stride * height]
        px = img.load()
        for y in range(height):
            row = mask[(height - 1 - y) * stride:(height - y) * stride]
            for x in range(width):
                opaque = not (row[x >> 3] >> (7 - (x & 7))) & 1
                r, g, b, _ = px[x, y]
                px[x, y] = (r, g, b, 255 if opaque else 0)
    return img


def parse_cur(data):
    """{width: (RGBA image, hotspot_x, hotspot_y)} for one .cur blob."""
    _, _, count = struct.unpack("<HHH", data[:6])
    out = {}
    for i in range(count):
        w, _h, _c, _r, hx, hy, size, off = struct.unpack("<BBBBHHII", data[6 + 16 * i:22 + 16 * i])
        out[w or 256] = (decode_dib(data[off:off + size]), hx, hy)
    return out


def parse_ani(data):
    """(frames as .cur blobs, per-step (frame_index, delay_ms) list)."""
    assert data[:4] == b"RIFF" and data[8:12] == b"ACON"
    pos, frames, header, rates, seq = 12, [], None, None, None
    while pos < len(data) - 8:
        cid, size = data[pos:pos + 4], struct.unpack("<I", data[pos + 4:pos + 8])[0]
        chunk = data[pos + 8:pos + 8 + size]
        if cid == b"anih":
            header = struct.unpack("<9I", chunk[:36])
        elif cid == b"rate":
            rates = struct.unpack("<%dI" % (size // 4), chunk)
        elif cid == b"seq ":
            seq = struct.unpack("<%dI" % (size // 4), chunk)
        elif cid == b"LIST" and chunk[:4] == b"fram":
            p = 4
            while p < len(chunk) - 8:
                sub, ssize = chunk[p:p + 4], struct.unpack("<I", chunk[p + 4:p + 8])[0]
                if sub == b"icon":
                    frames.append(chunk[p + 8:p + 8 + ssize])
                p += 8 + ssize + (ssize & 1)
        pos += 8 + size + (size & 1)
    n_frames, n_steps, default_jif = header[1], header[2], header[7]
    steps = []
    for s in range(n_steps):
        idx = seq[s] if seq else s
        jif = rates[s] if rates else default_jif
        steps.append((idx, max(1, round(jif * JIFFY_MS))))
    assert len(frames) == n_frames
    return frames, steps


def premultiplied_argb(img):
    px = img.load()
    w, h = img.size
    out = bytearray()
    for y in range(h):
        for x in range(w):
            r, g, b, a = px[x, y]
            out += struct.pack("<I", (a << 24) | ((r * a + 127) // 255) << 16
                               | ((g * a + 127) // 255) << 8 | ((b * a + 127) // 255))
    return bytes(out)


def build_xcursor(frames_by_size):
    """frames_by_size: {nominal: [(img, hx, hy, delay_ms), ...]} -> Xcursor bytes."""
    chunks = []
    for nominal in sorted(frames_by_size):
        for img, hx, hy, delay in frames_by_size[nominal]:
            w, h = img.size
            head = struct.pack("<IIIIIIIII", 36, XCURSOR_IMAGE_TYPE, nominal, 1, w, h, hx, hy, delay)
            chunks.append((nominal, head + premultiplied_argb(img)))
    toc_end = 16 + 12 * len(chunks)
    toc, body, off = b"", b"", toc_end
    for nominal, blob in chunks:
        toc += struct.pack("<III", XCURSOR_IMAGE_TYPE, nominal, off)
        body += blob
        off += len(blob)
    return struct.pack("<4sIII", b"Xcur", 16, 0x10000, len(chunks)) + toc + body


def frames_for(path):
    """{nominal size: [(img, hx, hy, delay_ms), ...]} including the resampled sizes."""
    data = open(path, "rb").read()
    if path.lower().endswith(".cur"):
        per_frame, steps = [parse_cur(data)], [(0, 100)]
    else:
        blobs, steps = parse_ani(data)
        per_frame = [parse_cur(b) for b in blobs]
    result = {}
    for step_idx, delay in steps:
        for width, (img, hx, hy) in per_frame[step_idx].items():
            nominal = 32 if width <= 32 else 48  # link.ani is 31/47px: same nominal slots
            result.setdefault(nominal, []).append((img, hx, hy, delay))
    if RESAMPLE_SOURCE in result:
        for target in RESAMPLED_SIZES:
            factor = target / RESAMPLE_SOURCE
            result[target] = [
                (im.resize((round(im.width * factor), round(im.height * factor)), Image.LANCZOS),
                 round(hx * factor), round(hy * factor), d)
                for im, hx, hy, d in result[RESAMPLE_SOURCE]
            ]
    return result


def main(src_dir, out_dir, theme_name):
    cursors = os.path.join(out_dir, "cursors")
    os.makedirs(cursors, exist_ok=True)
    for role, fname in ROLE_FILES.items():
        names = ROLE_NAMES[role]
        blob = build_xcursor(frames_for(os.path.join(src_dir, fname)))
        real = os.path.join(cursors, names[0])
        with open(real, "wb") as f:
            f.write(blob)
        for alias in names[1:]:
            link = os.path.join(cursors, alias)
            if os.path.lexists(link):
                os.remove(link)
            os.symlink(names[0], link)
        print(f"{role:12s} {fname:26s} -> {names[0]} (+{len(names) - 1} aliases, {len(blob) // 1024} KB)")
    with open(os.path.join(out_dir, "index.theme"), "w") as f:
        f.write(f"[Icon Theme]\nName={theme_name}\n"
                "Comment=Ported from the Windows \"ME3\" cursor scheme\n"
                "Inherits=breeze_cursors\n")


if __name__ == "__main__":
    main(*sys.argv[1:4])
