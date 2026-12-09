#!/usr/bin/env python3
"""Render one bar large, with the decoder's reading printed beside the notes.

    python3 gtdump.py <pdf> <page-index> <system-index> <bar-index> <out.png>
"""
import sys
import pymupdf
from PIL import Image, ImageDraw
import decode_real as D
import rhythm as R

NAMES = {4.0: "w", 3.0: "h.", 2.0: "h", 1.5: "q.", 1.0: "q", 0.75: "e.",
         0.5: "e", 0.375: "s.", 0.25: "s", 1 / 3: "8t", 1 / 6: "16t"}


def nm(d):
    for k, v in NAMES.items():
        if abs(d - k) < 0.02:
            return v
    return "%.2f" % d


def main():
    path, pno, si, bi, out = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4]), sys.argv[5]
    doc = pymupdf.open(path)
    pg = doc[pno]
    systems = [s for s in D.classify(D.staff_rows(pg)) if s.staff]
    s = systems[si]
    st = s.staff
    bars = R.bars_of(pg, s, R.meter_of(pg, st))
    bar = bars[bi]
    clip = pymupdf.Rect(bar.x0 - 3, st.top - 28, bar.x1 + 3, s.tab.bottom + 6)
    Z = 900.0 / max(1.0, clip.width)
    pm = pg.get_pixmap(clip=clip, matrix=pymupdf.Matrix(Z, Z))
    img = Image.frombytes("RGB", (pm.width, pm.height), pm.samples)
    d = ImageDraw.Draw(img)
    for c in bar.chords:
        x = (c.pos - clip.x0) * Z
        d.text((x - 6, 2), nm(c.dur), fill="red")
    for r in bar.rests:
        x = (r.x - clip.x0) * Z
        d.text((x - 6, 12), nm(r.dur), fill="blue")
    img.save(out)
    print(f"page {pno} system {si} bar {bi}  x {bar.x0:.1f}..{bar.x1:.1f}")
    print("  reading:", [(round(c.pos, 1), nm(c.dur), len(c.heads)) for c in bar.chords],
          "rests", [(round(r.x, 1), nm(r.dur)) for r in bar.rests])
    print(out)


if __name__ == "__main__":
    main()
