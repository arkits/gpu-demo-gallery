#!/usr/bin/env python3
"""Bakes assets/font.bin: Liberation Sans Bold (SIL OFL 1.1, metric-compatible
with Arial) as the slider labels' D3DX10 font draws it: bold Arial with a cell
height of 10-16 px and a width of height*6/14 (0x487800).

    python3 tools/font_atlas.py LiberationSans-Bold.ttf assets/font.bin

Format: b"FNT1", count; per size: height, ascent, then for ASCII 32-126
advance, x offset (signed), width, then height*width coverage bytes."""
import struct, sys
from PIL import Image, ImageDraw, ImageFont

src, out = sys.argv[1], sys.argv[2]
UPM, WIN_ASC, WIN_DESC = 2048, 1854, 434
ARIAL_BOLD_AVG = 983  # Arial Bold's xAvgCharWidth, which GDI scales to `width`
SS = 4  # supersampling
data = bytearray(b"FNT1")
sizes = range(10, 17)
data += bytes([len(sizes)])
for h in sizes:
    width = max(5, h * 6 // 14)
    em = h * UPM / (WIN_ASC + WIN_DESC)
    sx = width / (em * ARIAL_BOLD_AVG / UPM)
    font = ImageFont.truetype(src, round(em * SS))
    asc = round(em * WIN_ASC / UPM)
    data += bytes([h, asc])
    for c in range(32, 127):
        ch = chr(c)
        adv = font.getlength(ch) / SS * sx
        l, t, r, b = font.getbbox(ch)
        pad = SS * 2
        big = Image.new("L", (max(1, r - l) + 2 * pad, h * SS), 0)
        ImageDraw.Draw(big).text((pad - l, 0), ch, fill=255, font=font)
        w_big = big.size[0]
        w = max(1, round(w_big / SS * sx))
        small = big.resize((w, h), Image.LANCZOS)
        xoff = round((l - pad) / SS * sx)
        data += struct.pack("<Bbb", min(255, round(adv)), xoff, 0)[:2] + bytes([w])
        data += small.tobytes()
open(out, "wb").write(data)
print(len(data), "bytes")
