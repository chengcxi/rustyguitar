#!/usr/bin/env python3
"""Render a system with the decoder's reading printed over every onset.

Used to audit the reading against the printed page: red numbers are the
durations we derived, blue are rests.  Run as
    python3 diag.py <pdf> <page> <system-index> <out.png>
"""
import sys
import pymupdf
from PIL import Image, ImageDraw

import decode_real as D
import rhythm as R

NAMES = {4.0: "w", 3.0: "h.", 2.0: "h", 1.5: "q.", 1.0: "q", 0.75: "e.",
         0.5: "e", 0.375: "s.", 0.25: "s", 0.1875: "x.", 0.125: "x",
         1 / 3: "3h", 0.25 * 2 / 3: "3s", 0.5 * 2 / 3: "3e"}


def name(d):
    for k, v in NAMES.items():
        if abs(d - k) < 0.02:
            return v
    return f"{d:.2f}"


def main():
    path, page, idx, out = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), sys.argv[4]
    doc = pymupdf.open(path)
    pg = doc[page]
    systems = [s for s in D.classify(D.staff_rows(pg)) if s.staff]
    s = systems[idx]
    st = s.staff
    top = st.top - 40
    bot = s.tab.bottom + 25
    clip = pymupdf.Rect(st.x0 - 8, top, max(st.x1, s.tab.x1) + 12, bot)
    Z = 4.2
    pm = pg.get_pixmap(clip=clip, matrix=pymupdf.Matrix(Z, Z))
    img = Image.frombytes("RGB", (pm.width, pm.height), pm.samples)
    d = ImageDraw.Draw(img)
    bars = R.bars_of(pg, s, R.meter_of(pg, st))
    for bar in bars:
        for c in bar.chords:
            x = (c.x - clip.x0) * Z
            y = (top - clip.y0) * Z + 2
            d.text((x - 8, y), name(c.dur), fill="red")
            d.text((x - 8, (st.bottom - clip.y0) * Z + 12), str(len(c.heads)), fill="red")
        for r in bar.rests:
            x = (r.x - clip.x0) * Z
            d.text((x - 8, (st.top - clip.y0) * Z - 12), name(r.dur), fill="blue")
    img.save(out)
    for i, bar in enumerate(bars):
        print(f"bar{i}: voices={ {k: round(v,2) for k,v in bar.voices().items()} }"
              f" sum={sum(c.dur for c in bar.chords)+sum(r.dur for r in bar.rests):.2f}")
    print(out)


if __name__ == "__main__":
    main()
