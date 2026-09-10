#!/usr/bin/env python3
"""
Convert a classical-guitar tablature PDF into a song note-model JSON.

Usage:
    python3 tools/pdf2song.py <song.pdf> [out.json]

If <out.json> is omitted, the JSON is written to stdout.

It detects the 6-line tab staffs, reads the fret numbers and barlines, segments
the piece into measures, infers a relative rhythm from horizontal spacing, maps
every tab position to a pitch name / MIDI number, and adds a suggested left-hand
finger plus a plain-English "how to play" instruction.  The output JSON is the
same format the Serenade Tutor app opens via "Open JSON".
"""
import sys, re, json, math, os
import pymupdf

PDF = None  # set from command line

# ---------------------------------------------------------------- geometry ---
def cluster_ys(ys, gap=8.0):
    clusters = []
    for y in sorted(ys):
        if clusters and y - clusters[-1][-1] < gap:
            clusters[-1].append(y)
        else:
            clusters.append([y])
    return clusters

# Tuning open-string MIDI pitches.  Classical guitar defaults to standard
# (string 6 = low E = 40).  Some arrangements use drop-D scordatura, where the
# sheet prints "6 = D" and the low 6th string is dropped to D2 (38).
OPEN_MIDI = {1: 64, 2: 59, 3: 55, 4: 50, 5: 45, 6: 40}

def tune_open_midi(texts):
    """Return open-string MIDI map, applying drop-D if the sheet says '6 = D'."""
    m = dict(OPEN_MIDI)
    joined = " ".join(texts).upper().replace("\u2465", "6").replace("\u2466", "6")
    joined = joined.replace(" ", "")
    # '6=D', bare '=D' (circled-6 decodes to empty), 'DROP D' or '=D' anywhere.
    import re as _re
    if "6=D" in joined or _re.search(r"[^A-Za-z]?=D", joined) or "DROP D" in joined:
        m[6] = 38  # drop the low E a whole step to D2
    return m

def fret_to_midi(string_1based, fret, open_map=None):
    om = open_map or OPEN_MIDI
    return om[string_1based] + fret

def midi_to_name(midi):
    names = ['C', 'C#', 'D', 'D#', 'E', 'F', 'F#', 'G', 'G#', 'A', 'A#', 'B']
    return f"{names[midi % 12]}{midi // 12 - 1}"

STRING_NAMES = {1: 'high e', 2: 'B', 3: 'G', 4: 'D', 5: 'A', 6: 'low E'}

ROMAN_VALUES = {'I': 1, 'II': 2, 'III': 3, 'IV': 4, 'V': 5, 'VI': 6,
                'VII': 7, 'VIII': 8, 'IX': 9, 'X': 10, 'XI': 11, 'XII': 12}

def roman_to_int(s):
    s = re.sub(r'[^IVXL]', '', s.upper())
    if not s:
        return None
    total, prev = 0, 0
    for ch in reversed(s):
        v = ROMAN_VALUES.get(ch, 0)
        if v < prev:
            total -= v
        else:
            total += v
        prev = v
    return total

# ------------------------------------------------------------ tab extraction ---
def parse_pdf(pdf):
    doc = pymupdf.open(pdf)
    # First pass: collect per-page geometry + text (tuning is decided globally
    # below, since a scordatura marker usually appears only on page 1 but
    # applies to the whole piece).
    pages = []
    for pno in range(doc.page_count):
        pg = doc[pno]
        # 1) horizontal staff lines
        hlines = []
        for dr in pg.get_drawings():
            for it in dr['items']:
                if it[0] == 'l':
                    p1, p2 = it[1], it[2]
                    if abs(p1.y - p2.y) < 0.8 and abs(p2.x - p1.x) > 250:
                        hlines.append((p1.y, p1.x, p2.x))
        ys = sorted(set(y for y, _, _ in hlines))
        # 2) tab staves = clusters of 6 evenly spaced lines
        tabstaffs = []
        for c in cluster_ys(ys):
            c6 = c[:6]
            if len(c6) == 6:
                diffs = [round(b - a, 1) for a, b in zip(c6, c6[1:])]
                if all(4 < d < 12 for d in diffs):
                    tabstaffs.append(c6)
        if not tabstaffs:
            continue
        # 3) vertical lines (barlines / note stems)
        vlines = []
        for dr in pg.get_drawings():
            for it in dr['items']:
                if it[0] == 'l':
                    p1, p2 = it[1], it[2]
                    if abs(p1.x - p2.x) < 2.0:
                        vlines.append((p1.x, min(p1.y, p2.y), max(p1.y, p2.y)))
        # 4) digit glyphs at CHARACTER level (rawdict).  Sibelius sometimes emits
        # several fret numbers in one span ('10 12 10') sharing a single box;
        # whole-span parsing would silently drop them, so group digit chars
        # into numbers: a number splits on spaces, line changes, or x-gaps.
        # (Measured on this file: intra-number char gap <= 0.0, i.e. touching
        # or kerned overlap; inter-number gap >= 1.57.  Threshold 0.5 sits in
        # a clean gap.)  Identical boxes are deduped: some PDFs emit the same
        # glyph twice, which would otherwise create impossible double-stops.
        glyphs = []  # (text, cx, cy, x0)
        rd = pg.get_text('rawdict')
        chars = []  # (x0, y0, x1, y1, char)
        for block in rd['blocks']:
            if block['type'] != 0:
                continue
            for line in block['lines']:
                for span in line['spans']:
                    for ch in span['chars']:
                        c = ch['c']
                        if c.isdigit() or c in ('-', ' '):
                            b = ch['bbox']
                            chars.append((b[0], b[1], b[2], b[3], c))
        seen_chars = set()
        uchars = []
        for x0, y0, x1, y1, c in chars:
            key = (c, round(x0, 2), round(y0, 2), round(x1, 2), round(y1, 2))
            if key in seen_chars:
                continue
            seen_chars.add(key)
            uchars.append((x0, y0, x1, y1, c))
        uchars.sort(key=lambda t: (round((t[1] + t[3]) / 2, 1), t[0]))
        cur = None  # [text, x0, cy, x1]
        for x0, y0, x1, y1, c in uchars:
            cy = (y0 + y1) / 2
            if c == ' ' or cur is None or abs(cy - cur[2]) > 3.0 or x0 - cur[3] > 0.5:
                if cur is not None:
                    glyphs.append((cur[0], (cur[1] + cur[3]) / 2, cur[2], cur[1]))
                if c == ' ':
                    cur = None
                else:
                    cur = [c, x0, cy, x1]
            else:
                cur[0] += c
                cur[3] = x1
        if cur is not None:
            glyphs.append((cur[0], (cur[1] + cur[3]) / 2, cur[2], cur[1]))
        # full span texts (for tuning-marker detection)
        texts = []
        d = pg.get_text('dict')
        for block in d['blocks']:
            if block['type'] != 0:
                continue
            for line in block['lines']:
                for span in line['spans']:
                    if span['text'].strip() != '':
                        texts.append(span['text'].strip())
        pages.append((pno, tabstaffs, vlines, glyphs, texts))
    # 5) document-global tuning: one scordatura marker anywhere applies to the
    # whole piece (markers are typically printed only on the first page).
    all_texts = [t for _, _, _, _, texts in pages for t in texts]
    open_map = tune_open_midi(all_texts)
    # 6) build each system
    systems = []  # (page, tablines, barlines, events, x_min, x_max)
    for pno, tabstaffs, vlines, glyphs, _ in pages:
        for tablines in tabstaffs:
            top, bot = tablines[0] - (tablines[1] - tablines[0]), tablines[-1]
            # barlines in this system: vertical lines spanning most of tab height
            sys_h = tablines[-1] - tablines[0]
            # a measure boundary crosses the whole tab staff: either a barline
            # within the system or the full-height system-start line.
            barlines = sorted(set(round(x) for x, y0, y1 in vlines
                                  if (y1 - y0) >= sys_h * 0.7
                                  and y0 <= tablines[0] + 3
                                  and y1 >= tablines[-1] - 3))
            if not barlines:
                continue
            x0 = min(barlines)
            x1 = max(barlines)
            # events: fret glyphs on tab lines
            events = []
            for txt, cx, cy, xo in glyphs:
                m = re.fullmatch(r'-?\d{1,2}', txt)
                if not m:
                    continue
                val = int(txt)
                best_s, best_d = None, 1e9
                for si, ly in enumerate(tablines):
                    dd = abs(cy - ly)
                    if dd < best_d:
                        best_d, best_s = dd, si
                if best_d > 6.5:
                    continue
                events.append((best_s, val, cx))
            events.sort(key=lambda e: e[2])
            # Group glyphs into x-columns (simultaneous notes).  A column is
            # split when the x-gap exceeds tolerance OR the string already
            # appears in it (a string can't play twice at once — that split
            # preserves fast repeated notes instead of corrupting the chord).
            cols = []
            for s, v, cx in events:
                if (cols and abs(cx - cols[-1][0]) < 6.0
                        and all(ps != s for ps, _ in cols[-1][1])):
                    cols[-1][1].append((s, v))
                else:
                    cols.append((cx, [(s, v)]))
            col_events = [(cx, sorted(notes, key=lambda n: n[0])) for cx, notes in cols]
            systems.append({'page': pno, 'tablines': tablines, 'barlines': barlines,
                            'x0': x0, 'x1': x1, 'events': col_events, 'open_map': open_map})
    return systems

# ---------------------------------------------------- measure / rhythm model ---
# printed start-measure numbers per page/system (detected from left margin)
def detect_measure_starts(pdf, systems):
    doc = pymupdf.open(pdf)
    starts = []
    for sysd in systems:
        pg = doc[sysd['page']]
        d = pg.get_text('dict')
        cands = []
        for block in d['blocks']:
            if block['type'] != 0:
                continue
            for line in block['lines']:
                for span in line['spans']:
                    txt = span['text'].strip()
                    if re.fullmatch(r'\d{1,2}', txt):
                        b = span['bbox']
                        cx = (b[0] + b[2]) / 2
                        if 30 < cx < 90:  # left margin
                            cands.append((int(txt), (b[1] + b[3]) / 2))
        cands.sort(key=lambda t: t[1])
        top = sysd['tablines'][0]
        # label just above the staff (the measure number starting this system)
        best = None
        for val, cy in cands:
            if cy < top - 5:
                best = val
        starts.append(best)
    return starts

def build_model(systems):
    # assign a global measure index & printed number to every event
    measure_num_est = 1
    measures = []          # list of dicts {num, beats_total, events:[{start,dur,notes,chord}]}
    for si, sysd in enumerate(systems):
        bar = sysd['barlines']
        if len(bar) < 2:
            continue
        # printed starting measure number (fall back to running count)
        for i in range(len(bar) - 1):
            seg = [ev for ev in sysd['events'] if bar[i] - 4 <= ev[0] <= bar[i + 1] + 4]
            if not seg:
                continue
            mnum = None
            # system-level start measure: system has 4 measures
            # We approximate using running count, printed labels are better but
            # per-in-measure numbering is handled by cumulative offset.
            notes_total = 0
            # --- assign beats via x spacing (3/4 = 3 quarter notes = 3.0 beats) ---
            seg.sort(key=lambda e: e[0])
            xs = [e[0] for e in seg]
            # duration proportional to distance to next event (or to next bar)
            subs = []
            for j, e in enumerate(seg):
                nxt_x = xs[j + 1] if j + 1 < len(xs) else bar[i + 1]
                gap = max(1.0, nxt_x - e[0])
                subs.append(gap)
            tot = sum(subs)
            t = 0.0
            evs = []
            for j, e in enumerate(seg):
                dur = subs[j] / tot * 3.0  # measure = 3 beats (3/4)
                # gather notes
                notes = []
                open_map = sysd.get('open_map')
                for s, v in e[1]:
                    midi = fret_to_midi(s + 1, v, open_map)
                    notes.append({'string': s + 1, 'fret': v, 'midi': midi,
                                  'name': midi_to_name(midi)})
                evs.append({'start': round(t, 3), 'dur': round(dur, 3), 'notes': notes})
                t += dur
            measures.append({'num': None, 'bar_start': round(bar[i], 1),
                             'bar_end': round(bar[i + 1], 1), 'events': evs})
    return measures

def post_process(measures):
    """Assign printed measure numbers sequentially (4 per system)."""
    num = 1
    for m in measures:
        m['num'] = num
        num += 1
    return measures


def add_instructions(measures):
    for m in measures:
        for ev in m['events']:
            frets = [n['fret'] for n in ev['notes'] if n['fret'] > 0]
            pos = min(frets) if frets else None
            ev['pos'] = pos
            for n in ev['notes']:
                n['finger'] = guess_finger(n['fret'], pos)
            if ev['notes']:
                ev['detect_midi'] = max(n['midi'] for n in ev['notes'])
            ev['howto'] = build_howto(ev)

def guess_finger(fret, pos):
    if fret == 0:
        return 'open'
    if not pos:
        pos = fret
    f = fret - pos + 1
    return str(max(1, min(4, f)))

def build_howto(ev):
    parts = []
    for n in ev['notes']:
        if n['fret'] == 0:
            fing = 'open string'
        else:
            fing = f"finger {n['finger']}"
        parts.append(f"{n['name']} on {STRING_NAMES[n['string']]} string, fret {n['fret']} ({fing})")
    if len(parts) > 1:
        return "play together: " + "; ".join(parts)
    return parts[0]

def build_song(measures, title, arrangement='classical guitar'):
    return {
        'title': title,
        'composer': '',
        'arrangement': arrangement,
        'key': 'D major',
        'time_signature': '3/4',
        'measures': measures,
    }

def main():
    if len(sys.argv) < 2:
        print(__doc__)
        sys.exit(2)
    pdf = sys.argv[1]
    out = sys.argv[2] if len(sys.argv) > 2 else None
    title = os.path.splitext(os.path.basename(pdf))[0].replace('_', ' ').title()
    systems = parse_pdf(pdf)
    measures = post_process(build_model(systems))
    add_instructions(measures)
    tun = 'classical guitar'
    for sysd in systems:
        om = sysd.get('open_map') or OPEN_MIDI
        if om.get(6) == 38:
            tun = 'classical guitar (drop D)'
            break
    song = build_song(measures, title, tun)
    js = json.dumps(song, indent=1)
    if out:
        with open(out, 'w') as f:
            f.write(js)
        print('wrote', out, 'measures:', len(measures),
              'events:', sum(len(m['events']) for m in measures))
    else:
        print(js)


if __name__ == '__main__':
    main()
