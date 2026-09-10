#!/usr/bin/env python3
"""Render PDF-vs-JSON tab comparison strips (top=PDF, bottom=JSON in red).

Usage: python3 tools/cmp_render.py [sys_index ...]   (default: all systems)
Writes /tmp/cmp_<k>.png, 3 systems per image.
"""
import sys, json
sys.path.insert(0, 'tools')
import pdf2song as P
import pymupdf

pdf = 'uploads/schubert_serenade.pdf'
song = json.load(open('examples/schubert_serenade.json'))
systems = P.parse_pdf(pdf)
doc = pymupdf.open(pdf)

# map system -> measure numbers via bar segments
sys_measures = []
seq = 1
for s in systems:
    bar = s['barlines']
    n = sum(1 for i in range(len(bar) - 1)
            if any(bar[i] - 4 <= ev[0] <= bar[i + 1] + 4 for ev in s['events']))
    sys_measures.append(list(range(seq, seq + n)))
    seq += n

want = [int(a) for a in sys.argv[1:]] or list(range(len(systems)))
groups = [want[i:i + 3] for i in range(0, len(want), 3)]
Z = 2  # zoom
for k, grp in enumerate(groups):
    H = 0
    parts = []
    for si in grp:
        s = systems[si]
        pg = doc[s['page']]
        tab = s['tablines']
        clip = pymupdf.Rect(s['x0'] - 30, tab[0] - 28, s['x1'] + 10, tab[-1] + 14)
        pix = pg.get_pixmap(matrix=pymupdf.Matrix(Z, Z), clip=clip)
        W = pix.width
        # JSON render: proportional x within each measure's bar range
        import io
        from PIL import Image, ImageDraw
        jh = int((tab[-1] - tab[0] + 42) * Z)
        img = Image.new('RGB', (W, jh), 'white')
        dr = ImageDraw.Draw(img)
        yoff = 28 * Z
        for ly in tab:
            yy = yoff + (ly - tab[0]) * Z
            dr.line([(0, yy), (W, yy)], fill='black', width=1)
        bar = s['barlines']
        for b in bar:
            xx = (b - (s['x0'] - 30)) * Z
            dr.line([(xx, yoff - 14 * Z), (xx, yoff + (tab[-1] - tab[0]) * Z + 6 * Z)],
                    fill='black', width=2)
        meas = sys_measures[si]
        mi = 0
        for i in range(len(bar) - 1):
            seg = [ev for ev in s['events'] if bar[i] - 4 <= ev[0] <= bar[i + 1] + 4]
            if not seg:
                continue
            mevents = song['measures'][meas[mi] - 1]['events']
            mi += 1
            # align by order (counts must match)
            for evx, mev in zip(sorted(seg, key=lambda e: e[0]), mevents):
                xx = (evx[0] - (s['x0'] - 30)) * Z
                for n in mev['notes']:
                    yy = yoff + (tab[n['string'] - 1] - tab[0]) * Z
                    dr.text((xx - 4 * Z, yy - 6 * Z), str(n['fret']), fill='red')
        # header
        hdr = Image.new('RGB', (W, 18), 'black')
        hd = ImageDraw.Draw(hdr)
        hd.text((4, 2), f"sys{si} p{s['page']} M{meas[0]}-{meas[-1]} TOP=PDF BOTTOM=JSON(red)",
                fill='yellow')
        parts.append((hdr, pix, img))
    W = max(p[1].width for p in parts)
    H = sum(18 + p[1].height + p[2].height + 6 for p in parts)
    from PIL import Image as I
    canvas = I.new('RGB', (W, H), 'white')
    y = 0
    for hdr, pix, img in parts:
        canvas.paste(hdr, (0, y)); y += 18
        mode = 'RGB' if pix.n < 4 else 'RGBA'
        canvas.paste(I.frombytes(mode, (pix.width, pix.height), pix.samples).convert('RGB'), (0, y))
        y += pix.height
        canvas.paste(img, (0, y)); y += img.height + 6
    out = f'/tmp/cmp_{k}.png'
    canvas.save(out)
    print('wrote', out, [f'sys{i}' for i in grp])
