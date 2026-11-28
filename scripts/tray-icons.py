#!/usr/bin/env python3
"""Render the menu bar / system tray icons from the app icon.

    python scripts/tray-icons.py

Reads client/app-icon.png (the icon used everywhere else; `tauri icon` makes
the rest of client/src-tauri/icons from it) and writes
client/src-tauri/icons/tray/:

- tray-<N>.png: full colour, cropped to the icon's edges (tray icons have no
  room for the app icon's margin). N covers the Windows small-icon size at
  100-300% display scaling (16 = 100%, 20 = 125%, 24 = 150%, ... 48 = 300%);
  the largest is also the Linux (StatusNotifierItem) icon, which the panel
  scales to fit.
- tray-template@2x.png: macOS menu bar template, 32x32 pixels drawn at 16x16
  points. Black with the play triangle cut out; macOS tints it to match the
  menu bar.

Run it again whenever app-icon.png changes. Needs only the Python standard
library.
"""

import struct
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "client" / "app-icon.png"
OUT = ROOT / "client" / "src-tauri" / "icons" / "tray"

SIZES = [16, 20, 24, 28, 32, 36, 40, 48, 64]
TEMPLATE_SIZE = 32


def read_png(path):
    """Decode an 8-bit RGBA or RGB, non-interlaced PNG to (w, h, [r,g,b,a]...)."""
    data = path.read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise SystemExit(f"{path}: not a PNG")
    pos, idat, w = 8, b"", 0
    while pos < len(data):
        (length,) = struct.unpack(">I", data[pos : pos + 4])
        kind = data[pos + 4 : pos + 8]
        body = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            w, h, depth, color, _, _, interlace = struct.unpack(">IIBBBBB", body)
            if depth != 8 or color not in (2, 6) or interlace:
                raise SystemExit(f"{path}: expected an 8-bit RGB(A), non-interlaced PNG")
            bpp = 4 if color == 6 else 3
        elif kind == b"IDAT":
            idat += body
        elif kind == b"IEND":
            break
    raw = zlib.decompress(idat)
    stride = w * bpp
    out = bytearray(w * h * 4)
    prev = bytearray(stride)
    for y in range(h):
        f = raw[y * (stride + 1)]
        line = bytearray(raw[y * (stride + 1) + 1 : (y + 1) * (stride + 1)])
        for i in range(stride):
            a = line[i - bpp] if i >= bpp else 0
            b = prev[i]
            c = prev[i - bpp] if i >= bpp else 0
            if f == 1:
                line[i] = (line[i] + a) & 0xFF
            elif f == 2:
                line[i] = (line[i] + b) & 0xFF
            elif f == 3:
                line[i] = (line[i] + (a + b) // 2) & 0xFF
            elif f == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pr = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                line[i] = (line[i] + pr) & 0xFF
        for x in range(w):
            px = line[x * bpp : x * bpp + bpp]
            out[(y * w + x) * 4 : (y * w + x) * 4 + 4] = px if bpp == 4 else px + b"\xff"
        prev = line
    return w, h, out


def write_png(path, w, h, rgba):
    def chunk(kind, body):
        return (
            struct.pack(">I", len(body))
            + kind
            + body
            + struct.pack(">I", zlib.crc32(kind + body) & 0xFFFFFFFF)
        )

    rows = b"".join(b"\x00" + bytes(rgba[y * w * 4 : (y + 1) * w * 4]) for y in range(h))
    path.write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(rows, 9))
        + chunk(b"IEND", b"")
    )


def content_box(w, h, rgba):
    """Bounding box (x0, y0, x1, y1) of the visible pixels."""
    xs = [x for y in range(h) for x in range(w) if rgba[(y * w + x) * 4 + 3] > 8]
    ys = [y for y in range(h) for x in range(w) if rgba[(y * w + x) * 4 + 3] > 8]
    return min(xs), min(ys), max(xs) + 1, max(ys) + 1


def weights(src_lo, src_hi, n):
    """For each of n output pixels, [(source index, weight)] covering
    [src_lo, src_hi) by area: an exact box filter."""
    scale = (src_hi - src_lo) / n
    out = []
    for i in range(n):
        a, b = src_lo + i * scale, src_lo + (i + 1) * scale
        ws = []
        j = int(a)
        while j < b:
            cover = min(b, j + 1) - max(a, j)
            if cover > 0:
                ws.append((j, cover / scale))
            j += 1
        out.append(ws)
    return out


def resample(w, rgba, box, n):
    """Area-average the box of a premultiplied float image to n x n."""
    x0, y0, x1, y1 = box
    wx, wy = weights(x0, x1, n), weights(y0, y1, n)
    # Horizontal pass over the rows we need.
    rows = {}
    for y in range(y0, y1):
        row = []
        for ws in wx:
            acc = [0.0, 0.0, 0.0, 0.0]
            for x, k in ws:
                p = rgba[y * w + x]
                for c in range(4):
                    acc[c] += p[c] * k
            row.append(acc)
        rows[y] = row
    out = bytearray(n * n * 4)
    for oy, ws in enumerate(wy):
        for ox in range(n):
            acc = [0.0, 0.0, 0.0, 0.0]
            for y, k in ws:
                p = rows[y][ox]
                for c in range(4):
                    acc[c] += p[c] * k
            a = acc[3]
            px = [0, 0, 0, 0]
            if a > 0:
                px = [round(min(255, acc[c] / a)) for c in range(3)] + [round(min(255, 255 * a))]
            out[(oy * n + ox) * 4 : (oy * n + ox) * 4 + 4] = bytes(px)
    return out


def premultiplied(w, h, rgba, template):
    """Pixels as [r*a, g*a, b*a, a] floats (a in 0..1). For the template,
    black with coverage = how much of the light background colour the pixel
    is, so the dark play triangle becomes transparent."""
    lum = lambda i: 0.2126 * rgba[i] + 0.7152 * rgba[i + 1] + 0.0722 * rgba[i + 2]
    if template:
        opaque = [i * 4 for i in range(w * h) if rgba[i * 4 + 3] == 255]
        lums = sorted(lum(i) for i in opaque)
        dark, light = lums[len(lums) // 100], lums[-len(lums) // 100]
    px = []
    for i in range(0, w * h * 4, 4):
        a = rgba[i + 3] / 255
        if template:
            t = max(0.0, min(1.0, (lum(i) - dark) / (light - dark)))
            px.append((0.0, 0.0, 0.0, a * t))
        else:
            px.append((rgba[i] * a, rgba[i + 1] * a, rgba[i + 2] * a, a))
    return px


def main():
    w, h, rgba = read_png(SOURCE)
    box = content_box(w, h, rgba)
    OUT.mkdir(parents=True, exist_ok=True)
    colour = premultiplied(w, h, rgba, template=False)
    for n in SIZES:
        write_png(OUT / f"tray-{n}.png", n, n, resample(w, colour, box, n))
    template = premultiplied(w, h, rgba, template=True)
    n = TEMPLATE_SIZE
    write_png(OUT / "tray-template@2x.png", n, n, resample(w, template, box, n))
    print(f"wrote {len(SIZES) + 1} icons to {OUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
