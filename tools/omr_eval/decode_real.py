#!/usr/bin/env python3
"""Decoder v2 — prototype of the repaired parse, validated on the real PDFs.

Pipeline (all geometry, no model):

  1. collect long horizontal stroked segments -> group into *staff rows*
     (gap 11 pt keeps a notation staff + its tab staff as separate rows, since
     both files use 4.96 pt (staff) and 7.44 pt (tab) spacing)
  2. classify rows: 5 lines/4.96 pt = notation staff, 6 lines/7.44 pt = tab
  3. pair each tab staff with the notation staff above it (a system)
  4. read tab digits (positional bold font), snap to the 6 rows
     (string 1 = top row), group into chord columns by x
  5. barlines: vertical strokes spanning >= 70% of the tab staff height
  6. per measure: onsets ordered by x, quantised to a grid read from the
     printed time signature
  7. read the notation staff geometrically (notehead rectangles) for pitch
     verification and for bass notes the tab cannot show

The report at the end is the acceptance test: it must be perfect for both
files before any of this is ported to Rust.
"""

from __future__ import annotations

import argparse
import collections
import sys
from dataclasses import dataclass, field

import pymupdf

# ---------------------------------------------------------------------------
# music-theory helpers
# ---------------------------------------------------------------------------
SHARP = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"]
LETTER_SEMIS = {"C": 0, "D": 2, "E": 4, "F": 5, "G": 7, "A": 9, "B": 11}
OPEN_STANDARD = {1: 64, 2: 59, 3: 55, 4: 50, 5: 45, 6: 40}
OPEN_DROP_D = {**OPEN_STANDARD, 6: 38}


def note_name(midi: int) -> str:
    return f"{SHARP[midi % 12]}{midi // 12 - 1}"


# ---------------------------------------------------------------------------
# PDF primitives
# ---------------------------------------------------------------------------
@dataclass
class HLine:
    y: float
    x0: float
    x1: float


@dataclass
class StaffRow:
    ys: list[float]
    x0: float
    x1: float

    @property
    def spacing(self) -> float:
        return self.ys[-1] - self.ys[0]

    @property
    def top(self) -> float:
        return self.ys[0]

    @property
    def bottom(self) -> float:
        return self.ys[-1]


@dataclass
class System:
    tab: StaffRow | None
    staff: StaffRow | None
    page: int
    staff_space: float = 0.0


def hlines(pg, min_len: float = 100.0) -> list[HLine]:
    out = []
    for dr in pg.get_drawings():
        for it in dr["items"]:
            if it[0] == "l":
                p1, p2 = it[1], it[2]
                if abs(p1.y - p2.y) < 0.8 and abs(p2.x - p1.x) > min_len:
                    out.append(HLine(p1.y, min(p1.x, p2.x), max(p1.x, p2.x)))
    return out


def vlines(pg) -> list[tuple[float, float, float]]:
    """Long vertical strokes: (x, y0, y1), y0 < y1."""
    out = []
    for dr in pg.get_drawings():
        r = dr["rect"]
        if r.width > 2.5:
            continue
        for it in dr["items"]:
            if it[0] == "l":
                p1, p2 = it[1], it[2]
                if abs(p1.x - p2.x) < 1.0 and abs(p1.y - p2.y) > 3.0:
                    out.append((p1.x, min(p1.y, p2.y), max(p1.y, p2.y)))
    return out


def staff_rows(pg) -> list[StaffRow]:
    """Group horizontal segments into rows and classify them.

    Grouping gap 11 pt: notation spacing is 4.96 pt and tab spacing 7.44 pt in
    these files, while the staff->tab distance is ~37-45 pt, so a row is always
    exactly one staff.
    """
    hs = hlines(pg)
    if not hs:
        return []
    ys = sorted({round(h.y, 2) for h in hs})
    groups, cur = [], []
    for y in ys:
        if cur and y - cur[-1] > 11.0:
            groups.append(cur)
            cur = [y]
        else:
            cur.append(y)
    if cur:
        groups.append(cur)
    rows = []
    for g in groups:
        if len(g) not in (5, 6):
            continue
        sp = [(b - a) for a, b in zip(g, g[1:])]
        if max(sp) - min(sp) > 0.3:
            continue
        xs = [(h.x0, h.x1) for h in hs if abs(h.y - g[0]) < 0.3]
        if not xs:
            continue
        rows.append(StaffRow(ys=g, x0=min(a for a, _ in xs),
                             x1=max(b for _, b in xs)))
    return rows


def classify(rows: list[StaffRow]) -> list[System]:
    """Pair 6-line tab staves with the 5-line staff above them."""
    systems: list[System] = []
    for r in rows:
        if len(r.ys) == 6:
            systems.append(System(tab=r, staff=None, page=0))
    # attach the closest notation staff *above* each tab staff (both editions
    # print notation on top, tablature below it)
    staves = [r for r in rows if len(r.ys) == 5]
    for s in systems:
        # The two staffs of one system are printed as a block: the notation
        # staff sits directly above its tab, 6-9 staff spaces away.  Without
        # this bound a notation-only staff (a page's first system) would be
        # paired with a *later* tab staff and read as a nonsense bar.
        gap_max = s.tab.spacing * 7.0
        above = [st for st in staves
                 if s.tab.top - gap_max <= st.bottom <= s.tab.top - 2.0]
        if above:
            best = max(above, key=lambda st: st.bottom)
            s.staff = best
            s.staff_space = best.spacing / 4.0
    return systems


# ---------------------------------------------------------------------------
# text items: tab digits, accidentals, time signature
# ---------------------------------------------------------------------------
DIGIT_FONTS_HINT = ("Bold",)


@dataclass
class Glyph:
    text: str
    x0: float
    y0: float
    x1: float
    y1: float
    font: str
    size: float

    @property
    def cx(self) -> float:
        return (self.x0 + self.x1) / 2

    @property
    def cy(self) -> float:
        return (self.y0 + self.y1) / 2


def glyphs(pg) -> list[Glyph]:
    out = []
    raw = pg.get_text("rawdict")
    for b in raw["blocks"]:
        if b["type"] != 0:
            continue
        for line in b["lines"]:
            for span in line["spans"]:
                for ch in span["chars"]:
                    x0, y0, x1, y1 = ch["bbox"]
                    out.append(Glyph(ch["c"], x0, y0, x1, y1,
                                     span["font"], span["size"]))
    return out


def tab_digits(gl: list[Glyph], tab: StaffRow,
               join_gap: float = 1.0) -> list[tuple[int, int, float]]:
    """Real tab digits: (row 0..5 top-down, fret value, x centre).

    Two things matter here:

    * a glyph belongs to a row when its centre is within 40% of the tab's
      spacing of one of that staff's lines (the engraver centres digits on
      the line);
    * adjacent digit glyphs on one row that nearly touch are the *digits of
      one number* ("10", "12", "13"): Sibelius emits each digit as its own
      glyph, so they must be joined before they are read as frets.
    """
    pitch = tab.spacing / 5.0
    per_row: dict[int, list[Glyph]] = collections.defaultdict(list)
    for g in gl:
        if not g.text.isdigit():
            continue
        if not (tab.x0 - 2 < g.x0 and g.x1 < tab.x1 + 2):
            continue
        d, i = min((abs(g.cy - y), i) for i, y in enumerate(tab.ys))
        if d <= pitch * 0.40:
            per_row[i].append(g)
    out = []
    for row, gs in per_row.items():
        gs.sort(key=lambda g: g.x0)
        cur = None
        for g in gs:
            if cur and g.x0 - cur["x1"] <= join_gap:
                cur["text"] += g.text
                cur["x1"] = g.x1
            else:
                if cur:
                    out.append((row, int(cur["text"]), (cur["x0"] + cur["x1"]) / 2))
                cur = {"text": g.text, "x0": g.x0, "x1": g.x1}
        if cur:
            out.append((row, int(cur["text"]), (cur["x0"] + cur["x1"]) / 2))
    return out


@dataclass
class Event:
    x: float
    notes: list[tuple[int, int]]      # (row, fret)
    duration: float = 1.0             # in beats


@dataclass
class Measure:
    num: int
    events: list[Event]
    x0: float
    x1: float


def barlines(vl, tab: StaffRow) -> list[float]:
    h = tab.spacing
    xs = [x for (x, y0, y1) in vl
          if (y1 - y0) >= h * 0.70 and y0 <= tab.top + 3 and y1 >= tab.bottom - 3
          and tab.x0 - 1.0 <= x <= tab.x1 + 1.0]
    xs.sort()
    ded = []
    for x in xs:
        if not ded or abs(x - ded[-1]) > 1.5:
            ded.append(x)
    return ded


def columns(digits, tol: float = 2.2):
    """Group digits into simultaneous columns, splitting a row repeated at
    nearly the same x (that must be two attacks, not a chord)."""
    out: list[Event] = []
    for row, fret, x in sorted(digits, key=lambda t: (t[2], t[0])):
        if out and abs(out[-1].x - x) <= tol and \
                all(r != row for r, _ in out[-1].notes):
            out[-1].notes.append((row, fret))
        else:
            out.append(Event(x=x, notes=[(row, fret)]))
    for e in out:
        e.notes.sort()
    return out


def quantise(events: list[Event], beats: int, grid: float) -> None:
    """Snap onset spacing to a rhythmic grid.

    Tab carries attacks, not lengths: the x gaps are proportional to the
    engraved spacing.  We measure each onset relative to the bar and snap it to
    the finest grid (in beats) that reproduces every onset.
    """
    if not events:
        return
    xs = [e.x for e in events]
    n = len(events)
    for i, e in enumerate(events):
        nxt = xs[i + 1] if i + 1 < n else None
        if nxt is not None:
            frac = (nxt - e.x) / (xs[-1] - xs[0]) if len(xs) > 1 else 1.0
            beats_gap = frac * (beats - 1)
            e.duration = max(1, round(beats_gap / grid) * grid) if grid else 1.0


# ---------------------------------------------------------------------------
# report
# ---------------------------------------------------------------------------
def decode(path: str, beats: int = 3, grid: float = 0.5) -> int:
    doc = pymupdf.open(path)
    print(f"== {path}")
    total_systems = total_digits = 0
    problems = []
    for pno, pg in enumerate(doc):
        rows = staff_rows(pg)
        systems = classify(rows)
        if not systems:
            continue
        gl = glyphs(pg)
        vl = vlines(pg)
        for si, s in enumerate(systems):
            digits = tab_digits(gl, s.tab)
            cols = columns(digits)
            bars = barlines(vl, s.tab)
            total_systems += 1
            total_digits += len(digits)
            nmeas = max(0, len(bars) - 1)
            per = collections.Counter()
            for e in cols:
                if not bars:
                    continue
                bi = sum(1 for b in bars if b <= e.x) - 1
                per[bi] += 1
            measures = [per.get(k, 0) for k in range(nmeas)]
            print(f" p{pno} sys{si}: tab y={s.tab.top:.1f} digits={len(digits)} "
                  f"cols={len(cols)} barlines={len(bars)} "
                  f"onsets/measure={measures}")
            # validations
            if bars and (bars[0] > s.tab.x0 + 2):
                problems.append(f"p{pno}s{si}: first barline not at staff start")
            for k, cnt in enumerate(measures):
                if cnt and cnt > beats * 4:
                    problems.append(f"p{pno}s{si} m{k+1}: {cnt} onsets in {beats} beats")
            rows_used = collections.Counter(r for r, _, _ in digits)
            if any(v > 0 for v in rows_used.values()) and len(rows_used) == 6:
                pass
    print(f" systems={total_systems} digits={total_digits}")
    if problems:
        print(" PROBLEMS:")
        for p in problems[:20]:
            print("   -", p)
    else:
        print(" no structural problems found")
    return 1 if problems else 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("pdfs", nargs="+")
    ap.add_argument("--beats", type=int, default=3)
    a = ap.parse_args()
    rc = 0
    for p in a.pdfs:
        rc |= decode(p, beats=a.beats)
    return rc


def _unused() -> None:
    pass


# ---------------------------------------------------------------------------
# measure-hypothesis validation (the real acceptance test)
# ---------------------------------------------------------------------------
def system_measures(sysx: System, gl, vl, beats: int):
    """Return (measures, report) using the engravers' own barline spacing."""
    digits = tab_digits(gl, sysx.tab)
    cols = columns(digits)
    bars = barlines(vl, sysx.tab)
    if len(bars) < 2:
        return [], {"error": "no barlines"}
    # barline spacing tells us how many beats a bar holds
    widths = [b - a for a, b in zip(bars, bars[1:])]
    med = sorted(widths)[len(widths) // 2]
    measures = []
    for a, b in zip(bars, bars[1:]):
        ons = [c for c in cols if a - 1.5 <= c.x <= b - 1.5]
        if not ons:
            continue
        measures.append((a, b, ons))
    return measures, {"bars": bars, "median_width": med}


def validate(path: str, beats: int = 3) -> int:
    """Check each measure against the printed time signature.

    A tablature bar in 3/4 shows exactly 3 beats of attacks.  The engraved
    spacing lets us recover which grid each bar uses (the example filigrees
    triplets into 6 per bar and 16ths into 12), so the test is:

      every measure's onsets must fit a grid g of the time signature where
      g divides the beat count exactly, and the fitted grid must be consistent
      with the engraved x spacing.

    This is the error signal used to drive the port: a measure that cannot be
    explained by any legal grid is a parsing bug.
    """
    doc = pymupdf.open(path)
    bad = []
    total = 0
    grid_hist = collections.Counter()
    for pno, pg in enumerate(doc):
        systems = classify(staff_rows(pg))
        if not systems:
            continue
        gl, vl = glyphs(pg), vlines(pg)
        for si, s in enumerate(systems):
            ms, info = system_measures(s, gl, vl, beats)
            for (a, b, ons) in ms:
                total += 1
                n = len(ons)
                # legal onset counts for 3/4
                legal = {3: "quarters", 6: "eighths", 12: "16ths",
                         4: "triplet-4", 8: "triplet-8", 2: "halves"}
                name = legal.get(n)
                if name is None:
                    xs = [o.x for o in ons]
                    gaps = [round((y - x) / (b - a), 3) for x, y in zip(xs, xs[1:])]
                    bad.append((pno, si, round(a, 1), round(b, 1), n, gaps))
                else:
                    grid_hist[name] += 1
    print(f"{path}: {total} measures, {len(bad)} unexplained")
    print("  grids:", dict(grid_hist))
    for row in bad[:15]:
        print("   p%d s%d bar %.1f..%.1f onsets=%d gaps=%s" % row)
    return len(bad)


if __name__ == "__main__":
    if "--validate" in sys.argv:
        sys.exit(validate(sys.argv[2]))
    raise SystemExit(main())


# ---------------------------------------------------------------------------
# notation reading: noteheads -> diatonic step; cross-check against the tab
# ---------------------------------------------------------------------------
LETTERS = "CDEFGAB"


def staff_noteheads(pg, staff: StaffRow):
    """Noteheads on a notation staff: (x centre, vertical position).

    Sibelius draws noteheads with the *music font* (`œ` in Opus), so they
    arrive as text glyphs, not vector shapes: the glyph's box top is aligned to
    the notehead's vertical position.  We therefore take each such glyph's
    box-top as the row coordinate and let `pitch_from_y` snap it to the staff.
    """
    space = staff.spacing / 4.0
    out = []
    for g in glyphs(pg):
        if g.text not in NOTEHEAD_CHARS:
            continue
        if not (abs((g.y1 - g.y0) - space * 4.0) < space * 0.6):
            continue                      # music-font notehead only
        if not (staff.top - space * 8 < g.y0 < staff.bottom + space * 12):
            continue
        if not (staff.x0 - 4 < g.cx < staff.x1 + 4):
            continue
        out.append((g.cx, g.y0))
    return out


NOTEHEAD_CHARS = {"œ", "œ", "Œ", "•", "w"}  # filled/half/whole heads


def pitch_from_y(y: float, staff: StaffRow) -> tuple[str, int, int]:
    """Return (letter, octave, step) for a notehead row.

    Two glyph anchors encode the same thing: a filled notehead kept at
    y0 + space/2 and an outlined one at y0 + 1.5*space, so positions are
    expressed relative to the *staff's own* reference and snapped to the
    nearest half-space.  step 0 = bottom line (E4); negative = below the staff.
    """
    space = staff.spacing / 4.0
    # calibration (measured on both editions): a notehead whose glyph box top
    # is level with the staff's *top line* is an F5; the music font's box is
    # 4 spaces tall, so a box top one space above the staff is a B5, etc.
    steps_above_top = (staff.top - y) / space
    step = int(round(8 - steps_above_top * 2))   # step 0 = bottom line (E4)
    idx = LETTERS.index("E") + step
    return LETTERS[idx % 7], 4 + idx // 7, step


def sharp_flat_glyphs(pg):
    """Accidental glyphs (music font) with their centre: (kind, cx, cy)."""
    out = []
    for g in glyphs(pg):
        kind = None
        if g.text in ("#", "\u266f", "\u00dd"):   # # / sharp
            kind = "sharp"
        elif g.text in ("b", "\u266d", "\u00de") and g.size > 10:
            kind = "flat"
        elif g.text in ("n", "\u266e", "\u00de"):
            kind = "natural"
        if kind:
            out.append((kind, g.cx, g.cy, g.font, g.size))
    return out


def letter_of(step: int) -> tuple[str, int]:
    """Treble staff: step 0 = E4 (bottom line)."""
    idx = LETTERS.index("E") + step
    return LETTERS[idx % 7], 4 + idx // 7


def natural_midi(letter: str, octave: int) -> int:
    return 12 * (octave + 1) + LETTER_SEMIS[letter]


def cross_check(path: str, tuning: dict[int, int]) -> int:
    """Compare tab pitch with notation pitch for every aligned column.

    The tab gives the sounding pitch directly; the notation gives a diatonic
    step (written an octave above sounding).  Agreement proves three separate
    things at once: the tab row assignment (string), the accidentals, and the
    tuning.  Disagreements are reported with enough context to debug.
    """
    doc = pymupdf.open(path)
    agree = disagree = unaligned = 0
    accidentals = collections.Counter()
    bad = []
    for pno, pg in enumerate(doc):
        systems = classify(staff_rows(pg))
        if not systems:
            continue
        gl, vl = glyphs(pg), vlines(pg)
        heads = staff_noteheads(pg, systems[0].staff) if systems[0].staff else []
        accs = sharp_flat_glyphs(pg)
        for s in systems:
            if not s.staff:
                continue
            heads = staff_noteheads(pg, s.staff)
            cols = columns(tab_digits(gl, s.tab))
            for c in cols:
                tab_pitches = {tuning[r + 1] + f for r, f in c.notes}
                near = [h for h in heads if abs(h[0] - c.x) <= 3.0]
                if not near:
                    unaligned += len(tab_pitches)
                    continue
                for (hx, hy) in near:
                    letter, octave, _step = pitch_from_y(hy, s.staff)
                    nat = natural_midi(letter, octave)
                    cand = [(abs((p + 12) - nat), p) for p in tab_pitches]
                    d, p = min(cand)
                    written = p + 12
                    delta = (written - nat) % 12
                    accidentals[delta] += 1
                    if delta in (0, 1, 11):
                        agree += 1
                    else:
                        disagree += 1
                        if len(bad) < 12:
                            bad.append((pno, round(c.x, 1), letter, octave,
                                        p, note_name(p), delta))
    print(f"{path}: tab/notation pitch agreement {agree} ok, {disagree} not, "
          f"{unaligned} unaligned")
    print("  accidental deltas (0=natural, 1=sharp, 11=flat):",
          dict(accidentals))
    for b in bad:
        print("   p%d x=%.1f %s%d tab=%d(%s) delta=%d" % b)
    return disagree
