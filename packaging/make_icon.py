#!/usr/bin/env python3
"""Renders the Kinora app icon (assets/icon-1024.png) with the standard library only.

Usage: python3 packaging/make_icon.py
"""
import math
import struct
import sys
import zlib
from pathlib import Path

S = 1024


def sd_round_rect(px, py, cx, cy, hw, hh, r):
    qx = abs(px - cx) - (hw - r)
    qy = abs(py - cy) - (hh - r)
    return math.hypot(max(qx, 0.0), max(qy, 0.0)) + min(max(qx, qy), 0.0) - r


def lerp(a, b, t):
    return a + (b - a) * t


def mix(c1, c2, t):
    return tuple(lerp(a, b, t) for a, b in zip(c1, c2))


def over(dst, src, a):
    return tuple(d * (1 - a) + s * a for d, s in zip(dst, src))


def cov(d):  # signed distance -> 1px anti-aliased coverage
    return max(0.0, min(1.0, 0.5 - d))


# macOS-style icon: rounded square with ~10% margin
M = 100
HALF = (S - 2 * M) / 2
CENTER = S / 2
RADIUS = 0.225 * (S - 2 * M)

BG_TOP = (36, 30, 84)
BG_BOT = (14, 14, 32)
GLOW = (124, 92, 255)

CY = CENTER

# film frame: rounded outline with a play triangle inside
FRAME_HW, FRAME_HH, FRAME_R, FRAME_T = 292, 212, 62, 34
TRI = [(CENTER - 72, CY - 112), (CENTER - 72, CY + 112), (CENTER + 122, CY)]


def sd_triangle(px, py, pts, r):
    """Distance to a triangle with corners rounded by r (convex, counter-clockwise on screen)."""
    inside = True
    dmin = 1e9
    for i in range(3):
        (ax, ay), (bx, by) = pts[i], pts[(i + 1) % 3]
        ex, ey = bx - ax, by - ay
        wx, wy = px - ax, py - ay
        t = max(0.0, min(1.0, (wx * ex + wy * ey) / (ex * ex + ey * ey)))
        dmin = min(dmin, math.hypot(wx - ex * t, wy - ey * t))
        if ex * wy - ey * wx > 0:
            inside = False
    return (-dmin if inside else dmin) - r


rows = []
for y in range(S):
    row = bytearray()
    for x in range(S):
        px, py = x + 0.5, y + 0.5
        d = sd_round_rect(px, py, CENTER, CENTER, HALF, HALF, RADIUS)
        a = cov(d)
        if a <= 0.0:
            row += b"\x00\x00\x00\x00"
            continue
        t = (py - M) / (S - 2 * M)
        col = mix(BG_TOP, BG_BOT, t)
        # soft violet glow behind the frame
        g = max(0.0, 1.0 - math.hypot(px - CENTER, py - CY) / 420.0)
        col = over(col, GLOW, 0.30 * g * g)
        # frame and triangle with a lavender -> white gradient
        u = max(0.0, min(1.0, (py - (CY - FRAME_HH)) / (2 * FRAME_HH)))
        ink = mix((255, 255, 255), (168, 150, 255), u)
        fd = abs(sd_round_rect(px, py, CENTER, CY, FRAME_HW, FRAME_HH, FRAME_R)) - FRAME_T / 2
        fa = max(cov(fd), cov(sd_triangle(px, py, TRI, 20)))
        if fa > 0.0:
            col = over(col, ink, fa)
        # thin inner highlight on the top edge of the tile
        edge = cov(abs(d + 2.0) - 1.0)
        col = over(col, (255, 255, 255), 0.10 * edge * (1.0 - t))
        row += bytes((int(col[0]), int(col[1]), int(col[2]), int(a * 255)))
    rows.append(bytes(row))


def png(rows, w, h):
    raw = b"".join(b"\x00" + r for r in rows)

    def chunk(tag, data):
        c = struct.pack(">I", len(data)) + tag + data
        return c + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


out = Path(__file__).resolve().parent.parent / "assets" / "icon-1024.png"
out.parent.mkdir(exist_ok=True)
out.write_bytes(png(rows, S, S))
print("wrote", out, file=sys.stderr)
