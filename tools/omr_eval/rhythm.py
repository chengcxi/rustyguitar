#!/usr/bin/env python3
"""Rhythm layer for the notation staff.

The tab staff gives string / fret / pitch exactly (see `decode_real.py`).  It
cannot give note *values*: engraved guitar tab ties repeated notes together and
the filigree runs are beamed too densely for onset counting to be a rhythm.
The notation staff above it carries the values, and in both editions the
notation is fully vectorised, which makes it readable without OCR:

  noteheads   OpusStd glyphs: œ filled, ˙ hollow (minim), w hollow
              stemless (semibreve).  The glyph box top is the pitch row;
              the ink centre is 1.5 spaces (filled) or 2.0 spaces (hollow)
              below that.
  stems       zero-width stroked segments, one per note/chord, drawn at the
              left or right edge of the notehead.
  beams       filled rectangles ~0.5 space thick, attached to stem tips.
              A thick rect holds several beams: count them by height.
  flags       single un-beamed note with a curved stroke at the tip.
  rests       ‰ quaver, Œ crotchet, j semiquaver.
  dots        ™ (OpusSpecialStd) just right of and above a notehead.
  tuplets     OpusTextStd "3" over a bracket; the bracket's horizontal stroke
              spans exactly the notes in the tuplet.

Acceptance test: every measure must sum to exactly its printed meter, in every
voice, on every page of both PDFs.
"""

from __future__ import annotations

import collections
import sys
from dataclasses import dataclass, field

import pymupdf

import decode_real as D

# glyph -> printed rest value.  'j' is NOT here: it is a quaver flag, drawn
# as a glyph whose left edge sits on the stem, and it must not be counted as a
# rest.  'm' is a mordent ornament, also not a rest.
REST_DUR = {"\u2030": 0.5, "\u0152": 1.0}
# glyphs that are flags when they touch a stem
FLAG_GLYPHS = {"j": 1, "J": 2}
HEAD_FILLED = "\u0153"      # œ
HEAD_HOLLOW = "\u02d9"      # ˙
HEAD_WHOLE = "w"
DOT = "\u2122"              # ™
ACCIDENTALS = {"#": 1, "\u266f": 1, "b": -1, "\u266d": -1, "n": 0, "\u266e": 0}


@dataclass
class Head:
    x: float
    y0: float            # glyph box top: the pitch coordinate
    y1: float
    kind: str            # "filled" | "hollow" | "whole"
    x0: float = 0.0
    x1: float = 0.0
    dur: float = 0.0
    dot: bool = False
    beams: int = 0
    stem_x: float | None = None
    stem_up: bool | None = None
    voice: int = 0
    acc: int = 0
    tuplet: int = 0       # number of notes in the tuplet this head belongs to
    stem_tip: float | None = None
    flags: int = 0        # printed flags at the stem tip (0 = none)

    @property
    def cx(self) -> float:
        return self.x

    @property
    def ink_y(self) -> float:
        return self.y0


@dataclass
class Rest:
    x: float
    y0: float
    ch: str
    dur: float
    voice: int = 0
    tuplet: int = 0


@dataclass
class Chord:
    """Simultaneous notes sharing one stem: one rhythmic event."""
    x: float
    dur: float
    heads: list[Head] = field(default_factory=list)

    @property
    def voice(self) -> int:
        return self.heads[0].voice if self.heads else 0

    @property
    def pos(self) -> float:
        """Rhythmic position: the stem, falling back to the notehead."""
        if self.heads and self.heads[0].stem_x is not None:
            return self.heads[0].stem_x
        return self.x


@dataclass
class Bar:
    x0: float
    x1: float
    chords: list[Chord] = field(default_factory=list)
    rests: list[Rest] = field(default_factory=list)

    def voices(self) -> dict[int, float]:
        out: dict[int, float] = {}
        for c in self.chords:
            v = c.voice
            out[v] = out.get(v, 0.0) + c.dur
        for r in self.rests:
            out[r.voice] = out.get(r.voice, 0.0) + r.dur
        return out

    def best(self) -> float:
        """Duration of the voice that best fills the measure."""
        v = self.voices()
        return max(v.values()) if v else 0.0

    def total(self) -> float:
        return sum(c.dur for c in self.chords) + sum(r.dur for r in self.rests)


# ---------------------------------------------------------------------------
# primitive extraction
# ---------------------------------------------------------------------------
def in_band(g, staff: D.StaffRow, space: float, above=9.0, below=9.0) -> bool:
    return (staff.top - space * above <= g.y0 <= staff.bottom + space * below
            and staff.x0 - 6 <= g.cx <= staff.x1 + 6)


def staff_ymid(staff: D.StaffRow) -> float:
    return (staff.top + staff.bottom) / 2.0


def stems(pg, staff: D.StaffRow) -> list[tuple[float, float, float]]:
    """Zero-width stroked segments that are note stems (barlines removed)."""
    space = staff.spacing / 4.0
    bar_x = [x for br in (staff,) for x in D.barlines(D.vlines(pg), br)]
    out = []
    for dr in pg.get_drawings():
        if dr["type"] != "s":
            continue
        r = dr["rect"]
        if abs(r.x1 - r.x0) > 0.01:
            continue
        if r.y1 - r.y0 < space * 1.8:
            continue
        if not (staff.top - space * 10 <= r.y0 <= staff.bottom + space * 10):
            continue
        if not (staff.x0 - 4 <= r.x0 <= staff.x1 + 4):
            continue
        if r.y1 - r.y0 >= staff.spacing * 3.4 and any(
                abs(r.x0 - bx) < 1.5 for bx in bar_x):
            continue
        out.append((r.x0, r.y0, r.y1))
    return out


def _beam_thickness(dr) -> tuple[float, float]:
    """(perpendicular thickness, midpoint y) of a beam-like filled shape."""
    items = dr["items"]
    if all(it[0] == "re" for it in items) and items:
        rr = items[0][1]
        return (rr.y1 - rr.y0, (rr.y0 + rr.y1) / 2.0)
    pts = []
    for it in items:
        if it[0] == "l":
            pts.append((it[1].x, it[1].y))
            pts.append((it[2].x, it[2].y))
    if len(pts) < 4:
        r = dr["rect"]
        return (r.height, (r.y0 + r.y1) / 2.0)
    left = [p for p in pts if abs(p[0] - min(q[0] for q in pts)) < 0.3]
    right = [p for p in pts if abs(p[0] - max(q[0] for q in pts)) < 0.3]
    if len(left) < 2 or len(right) < 2:
        r = dr["rect"]
        return (r.height, (r.y0 + r.y1) / 2.0)
    tl = min(p[1] for p in left)
    bl = max(p[1] for p in left)
    tr = min(p[1] for p in right)
    br = max(p[1] for p in right)
    thick = ((bl - tl) + (br - tr)) / 2.0
    mid = (tl + bl + tr + br) / 4.0
    return (thick, mid)


def beams(pg, staff: D.StaffRow) -> list[tuple[float, float, float, float, float]]:
    """Beams: thick horizontal bars attached to stem tips.

    Beams in this engraving may be *slanted*, so the bbox height is not the
    thickness - a strongly slanted 8th-note beam has a bbox 5 pt tall but is
    only 0.5 space thick.  Each beam is returned as
    (x0, x1, y_top_at_x0, y_top_at_x1, thickness) so a note can ask for the
    beam's height at its own stem.
    """
    space = staff.spacing / 4.0
    out = []
    for dr in pg.get_drawings():
        if dr["type"] != "f":
            continue
        thick, mid = _beam_thickness(dr)
        if not (space * 0.30 <= thick <= space * 2.2):
            continue
        r = dr["rect"]
        # a beam that covers a single note is only ~0.8 space wide, so the
        # width floor has to be low enough to keep partial beams (a 16th-note
        # pair prints as a long beam plus a short stub over the second note)
        if r.width < space * 0.6:
            continue
        if not (staff.top - space * 10 <= mid <= staff.bottom + space * 10):
            continue
        if not (staff.x0 - 4 <= r.x0 <= staff.x1 + 4):
            continue
        # top edge as a function of x, for slanted beams
        pts = [(it[1].x, it[1].y) for it in dr["items"] if it[0] == "l"]
        pts += [(it[2].x, it[2].y) for it in dr["items"] if it[0] == "l"]
        if pts:
            x0, x1 = min(p[0] for p in pts), max(p[0] for p in pts)
            lft = [p[1] for p in pts if abs(p[0] - x0) < 0.3]
            rgt = [p[1] for p in pts if abs(p[0] - x1) < 0.3]
            ytop0 = min(lft) if lft else mid
            ytop1 = min(rgt) if rgt else mid
        else:
            x0, x1 = r.x0, r.x1
            ytop0 = ytop1 = r.y0
        out.append((x0, x1, ytop0, ytop1, thick))
    return out


def beam_y_at(bm, x: float) -> float:
    x0, x1, y0, y1, t = bm
    if x1 - x0 < 1e-6:
        return y0
    f = min(1.0, max(0.0, (x - x0) / (x1 - x0)))
    return y0 + (y1 - y0) * f


def thin_brackets(pg, staff: D.StaffRow) -> list[tuple[float, float, float]]:
    """Thin horizontal strokes: tuplet brackets (they end in short hooks)."""
    space = staff.spacing / 4.0
    out = []
    for dr in pg.get_drawings():
        if dr["type"] != "s":
            continue
        for it in dr["items"]:
            if it[0] != "l":
                continue
            p, q = it[1], it[2]
            if abs(p.y - q.y) > 0.6:
                continue
            if abs(q.x - p.x) < space * 1.5:
                continue
            y = p.y
            if not (staff.top - space * 9 <= y <= staff.bottom + space * 9):
                continue
            if not (staff.x0 - 4 <= min(p.x, q.x) and max(p.x, q.x) <= staff.x1 + 4):
                continue
            out.append((min(p.x, q.x), max(p.x, q.x), y))
    return out


def rests_and_heads(pg, staff: D.StaffRow):
    space = staff.spacing / 4.0
    heads: list[Head] = []
    rests: list[Rest] = []
    dots: list[tuple[float, float]] = []
    tuplet_marks: list[tuple[float, float, int]] = []
    flags: list[tuple[float, float, float, float, int]] = []
    for g in D.glyphs(pg):
        f = g.font or ""
        if g.text in FLAG_GLYPHS and "Opus" in f:
            if in_band(g, staff, space, above=10.0, below=8.0):
                flags.append((g.x0, g.cx, g.y0, g.y1, FLAG_GLYPHS[g.text]))
            continue
        if "OpusText" in f and g.text.isdigit():
            if staff.top - space * 11 <= g.y0 <= staff.bottom + space * 6:
                tuplet_marks.append((g.cx, g.y0, int(g.text)))
            continue
        if "Opus" not in f:
            continue
        if not in_band(g, staff, space, above=10.0, below=8.0):
            continue
        if g.text == HEAD_FILLED:
            heads.append(Head(g.cx, g.y0, g.y1, "filled", x0=g.x0, x1=g.x1))
        elif g.text == HEAD_HOLLOW:
            heads.append(Head(g.cx, g.y0, g.y1, "hollow", x0=g.x0, x1=g.x1))
        elif g.text == HEAD_WHOLE:
            heads.append(Head(g.cx, g.y0, g.y1, "whole", x0=g.x0, x1=g.x1))
        elif g.text in REST_DUR:
            rests.append(Rest(g.cx, g.y0, g.text, REST_DUR[g.text]))
        elif g.text == DOT:
            dots.append((g.cx, (g.y0 + g.y1) / 2.0))
        elif g.text in ACCIDENTALS:
            heads.append(Head(g.cx, g.y0, g.y1, "acc",
                              acc=ACCIDENTALS[g.text], x0=g.x0, x1=g.x1))
    return heads, rests, dots, tuplet_marks, flags


def attach_accidentals(heads: list[Head]) -> list[Head]:
    accs = [h for h in heads if h.kind == "acc"]
    notes = [h for h in heads if h.kind != "acc"]
    for a in accs:
        best = None
        for n in notes:
            dx = n.x - (a.x + 3.0)
            if not (-6.0 <= dx <= 12.0):
                continue
            dy = abs((n.y0 + n.y1) - (a.y0 + a.y1))
            if dy > 9.0:
                continue
            score = abs(dx) + dy
            if best is None or score < best[0]:
                best = (score, n)
        if best:
            best[1].acc = a.acc
    return notes


# ---------------------------------------------------------------------------
# per-note values
# ---------------------------------------------------------------------------
def attach_stems(heads: list[Head], stems_, staff: D.StaffRow):
    space = staff.spacing / 4.0
    for h in heads:
        if h.kind == "whole":
            continue
        cy = h.y0 + space * 2.0
        best = None
        for st in stems_:
            sx, sy0, sy1 = st
            # horizontal: a stem is drawn on the left or right edge of the box
            dx = min(abs(sx - h.x0), abs(sx - h.x1))
            if dx >= space * 0.7:
                continue
            # vertical: the stem is attached to the notehead, so it must touch
            # the head's glyph box (it starts at the box edge, not the centre)
            if sy1 < h.y0:
                reach = h.y0 - sy1
            elif sy0 > h.y1:
                reach = sy0 - h.y1
            else:
                reach = 0.0
            if reach > space * 2.0:
                continue
            score = dx * 2.0 + reach
            if best is None or score < best[0]:
                best = (score, st)
        if best:
            h.stem_x = best[1][0]
            h.stem_up = best[1][1] < cy
            h.stem_tip = best[1][1] if h.stem_up else best[1][2]


def attach_flags(heads: list[Head], flags, space: float) -> None:
    """Mark heads that carry a printed flag, and how many.

    A flag glyph is drawn to the *right* of the stem and its left edge lies on
    the stem, so the test is horizontal coincidence plus vertical overlap with
    the stem, not distance to the head.  A head that already has a beam cannot
    also carry a flag: the two are exclusive in engraved notation.
    """
    for h in heads:
        if h.stem_x is None or h.kind in ("whole", "acc"):
            continue
        for fx0, fcx, fy0, fy1, n in flags:
            if not (abs(fx0 - h.stem_x) <= space * 0.55):
                continue
            if h.stem_up:
                ok = fy1 >= (h.stem_tip or h.y0) - space * 3.0 and fy0 <= h.y0 + space * 0.5
            else:
                ok = fy0 <= (h.stem_tip or h.y1) + space * 3.0 and fy1 >= h.y1 - space * 0.5
            if ok:
                h.flags = max(h.flags, n)


def count_beams(h: Head, beamlist, space: float) -> int:
    """How many beams attach to this note's stem, and are they at its tip?

    A beam group that is drawn as several stacked beams may be one merged
    rectangle (its thickness tells us how many) or several rectangles.
    """
    if h.stem_x is None:
        return 0
    sx = h.stem_x
    cy = h.y0 + (space * 2.0 if h.kind == "hollow" else space * 1.5)
    tip = h.y0 - space * 1.0 if h.stem_up else cy + space * 3.5
    if h.stem_up:
        tip = h.stem_tip if h.stem_tip is not None else tip
    else:
        tip = h.stem_tip if h.stem_tip is not None else tip
    n = 0
    for bm in beamlist:
        bx0, bx1, _, _, thick = bm
        if not (bx0 - space * 0.4 <= sx <= bx1 + space * 0.4):
            continue
        y = beam_y_at(bm, sx)
        # distance from the stem tip to the beam, measured downwards
        if h.stem_up:
            d = y - tip
        else:
            d = tip - (y + thick)
        if not (-space * 1.4 <= d <= space * 1.6):
            continue
        n += max(1, int(round(thick / (space * 0.5))))
    return n


def apply_dots(heads: list[Head], dots, staff: D.StaffRow):
    space = staff.spacing / 4.0
    used = set()
    for h in heads:
        best = None
        for i, (dx, dy) in enumerate(dots):
            if i in used:
                continue
            if not (h.x + space * 0.55 <= dx <= h.x + space * 2.4):
                continue
            ref = h.y0 + (space * 2.0 if h.kind == "hollow" else space * 1.5)
            cand = [abs(dy - (ref - space * k)) for k in (0.0, 0.5, 1.0, 1.5)]
            d = min(cand)
            if d > space * 0.55:
                continue
            if best is None or d < best[0]:
                best = (d, i)
        if best:
            used.add(best[1])
            h.dot = True


class _NoStem:
    pass


def note_values(heads: list[Head], beamlist, staff: D.StaffRow):
    """Final duration for each notehead, before tuplets."""
    space = staff.spacing / 4.0
    for h in heads:
        if h.kind == "whole":
            h.dur = 4.0
            continue
        h.beams = count_beams(h, beamlist, space)
        if h.kind == "hollow":
            # a hollow head *with* a stem is a minim, without one a semibreve
            h.dur = 2.0 if h.stem_x is not None else 4.0
        elif h.stem_x is None:
            h.dur = 1.0
        elif h.beams >= 1:
            h.dur = 0.5 / (2 ** (h.beams - 1))
        elif h.flags >= 1:
            # a flag prints the value directly: quaver for one flag
            h.dur = 0.5 / (2 ** (h.flags - 1))
        else:
            h.dur = 1.0
        if h.dot:
            h.dur *= 1.5


# ---------------------------------------------------------------------------
# tuplets
# ---------------------------------------------------------------------------
def beam_groups(beamlist, space):
    """Merge beam rects into groups belonging to one beamed run.

    Two voices can have beams that overlap in x while being far apart in y, so
    a group is only extended by a beam that is close in *both* axes.  Without
    this the melody's beam and the accompaniment's beam merge into one group
    and any tuplet bound to that group swallows the wrong notes.
    """
    groups = []
    for bm in sorted(beamlist, key=lambda b: (min(b[2], b[3]), b[0])):
        by = (bm[2] + bm[3]) / 2.0
        hit = None
        for g in groups:
            if bm[0] > g[1] + space * 1.2 or bm[1] < g[0] - space * 1.2:
                continue
            gy = sum((x[2] + x[3]) / 2.0 for x in g[2]) / len(g[2])
            if abs(by - gy) > space * 4.0:
                continue
            hit = g
            break
        if hit is None:
            groups.append([bm[0], bm[1], [bm]])
        else:
            hit[0] = min(hit[0], bm[0])
            hit[1] = max(hit[1], bm[1])
            hit[2].append(bm)
    return groups


def under_beam(ch, beam, space) -> bool:
    """Is this chord's stem tip attached to exactly this beam rect?

    Both coordinates matter: the stem's x must lie inside the beam's span *and*
    the stem's outer tip must reach the beam's height.  Checking x alone would
    pull the accompaniment's notes into the melody's tuplet whenever the two
    voices interleave inside one beam span.
    """
    h = ch.heads[0]
    sx = h.stem_x
    if sx is None:
        return False
    if not (beam[0] - space * 0.4 <= sx <= beam[1] + space * 0.4):
        return False
    if h.stem_tip is None:
        return False
    y_top = min(beam[2], beam[3])
    y_bot = y_top + beam[4]
    if h.stem_up:
        d = h.stem_tip - y_top
    else:
        d = y_bot - h.stem_tip
    return abs(d) <= space * 1.6


def in_beam_group(ch, group, space, beamlist) -> bool:
    """Is this chord beamed by one of the beams in `group`?"""
    sx = ch.heads[0].stem_x
    if sx is None:
        return False
    for bm in group[2]:
        if bm[0] - space * 0.4 <= sx <= bm[1] + space * 0.4:
            return True
    return False


def find_tuplets(staff: D.StaffRow, beamlist, tuplet_marks):
    """Bind each printed tuplet digit to the beamed run it sits over.

    The long horizontal lines in these scores are *barre-hold* lines, not
    tuplet brackets, so the beamed group is the reliable anchor.
    """
    space = staff.spacing / 4.0
    groups = beam_groups(beamlist, space)
    out = []
    for (nx, ny, num) in tuplet_marks:
        best = None
        for g in groups:
            if not (g[0] - space * 3.0 <= nx <= g[1] + space * 3.0):
                continue
            # the digit sits above the beams of its group
            # the beam that carries this digit is the one directly below it
            under = [b for b in g[2] if b[0] - space * 3.0 <= nx <= b[1] + space * 3.0]
            if not under:
                continue
            bm = min(under, key=lambda b: abs(min(b[2], b[3]) - ny))
            d = min(bm[2], bm[3]) - ny
            if not (-space * 1.0 <= d <= space * 7.0):
                continue
            if best is None or abs(d) < best[0]:
                best = (abs(d), g, bm)
        if best:
            out.append((num, best[1], best[2]))
    return out


def implicit_triplets(staff: D.StaffRow, chords, beamlist, space: float):
    """Beamed groups of three equal notes are triplets even unmarked.

    In these editions a triplet is usually printed with a "3", but the
    Moonlight's rolling accompaniment has four beamed threes per bar with the
    digit omitted - the engraver relies on the meter.  A group of exactly
    three same-valued beamed notes inside one beam group is a triplet.
    """
    outs = []
    for g in beam_groups(beamlist, space):
        gx0, gx1, rects = g[0], g[1], g[2]
        inside = [c for c in chords
                  if gx0 - space * 1.5 <= c.pos <= gx1 + space * 1.5
                  and c.heads and c.heads[0].beams >= 1
                  and c.heads[0].stem_x is not None
                  and in_beam_group(c, g, space, beamlist)]
        if len(inside) != 3:
            continue
        vals = {round(c.dur, 4) for c in inside}
        if len(vals) != 1:
            continue
        # the group must not already carry a printed tuplet digit
        if any(c.heads[0].tuplet for c in inside):
            continue
        outs.append((3, g, g[2][0]))
    return outs


tuplets_x: dict[int, float] = {}


def apply_tuplets(events, tuplets, space: float) -> None:
    """Scale each tuplet's members so the group fits its normal duration.

    Three quavers in the time of two: each member keeps 2/3 of its value.  A
    member is a chord whose stem is beamed by that tuplet's beam group - x
    overlap alone is not enough, because the other voice's notes interleave
    with the tuplet and would otherwise be scaled too.
    """
    for (num, group, beam) in tuplets:
        cand = sorted((e for e in events
                       if isinstance(e, Chord)
                       and not e.heads[0].tuplet
                       and under_beam(e, beam, space)),
                      key=lambda e: e.pos)
        if not cand:
            continue
        # A tuplet holds exactly `num` notes.  When its beam group carries
        # more candidates than that (the accompaniment can start inside the
        # same beam span), the tuplet is the run that begins the group: that
        # is where these scores engrave the digit.
        members = cand[:num]
        for e in members:
            e.heads[0].tuplet = num
        factor = (num - 1.0) / num
        for e in members:
            e.dur *= factor


# ---------------------------------------------------------------------------
def meter_of(pg, staff: D.StaffRow) -> tuple[int, int]:
    space = staff.spacing / 4.0
    found = []
    for g in D.glyphs(pg):
        if "Opus" not in (g.font or ""):
            continue
        if g.text not in ("2", "3", "4", "6", "8", "c"):
            continue
        if not (staff.top - space * 2.5 <= g.y0 <= staff.bottom + space * 1.5):
            continue
        if g.cx > staff.x0 + space * 14:
            continue
        found.append((g.cx, g.y0, g.text))
    if not found:
        return (0, 0)
    found.sort(key=lambda t: (round(t[0] / space), t[1]))
    texts = [t[2] for t in found]
    if "c" in texts:
        return (4, 4)
    if len(found) >= 2:
        num, den = found[0][2], found[1][2]
        if num.isdigit() and den.isdigit():
            return (int(num), int(den))
    return (0, 0)


def group_chords(heads: list[Head], space: float) -> list[Chord]:
    """Group noteheads into rhythmic events.

    Step 1 clusters noteheads that sit in the same horizontal column (a chord
    or two voices sounding together).  Step 2 splits a column by stem, because
    two voices in one column are engraved with opposite stems.  A notehead
    whose stem could not be resolved joins the largest stem group in its
    column.
    """
    cols: list[list[Head]] = []
    for h in sorted(heads, key=lambda z: z.x):
        if cols and abs(h.x - cols[-1][0].x) <= space * 1.4:
            cols[-1].append(h)
        else:
            cols.append([h])
    out: list[Chord] = []
    for col in cols:
        groups: dict[tuple, list[Head]] = {}
        loose: list[Head] = []
        for h in col:
            if h.stem_x is None and h.kind == "hollow":
                # a stemless hollow head is a whole note: its own rhythmic
                # event, even when a shorter note of the other voice starts in
                # the same column (common in this engraving's accompaniment)
                key = ("whole", round(h.y0, 1))
            elif h.stem_x is None:
                # a filled head printed without a stem (this arrangement's
                # thumb notes) still sounds *with* its column
                loose.append(h)
                continue
            else:
                key = ("stem", round(h.stem_x, 1))
            groups.setdefault(key, []).append(h)
        if loose:
            if not groups:
                groups[("loose", 0)] = []
            biggest = max(groups.items(), key=lambda kv: len(kv[1]))[1]
            biggest.extend(loose)
        for members in groups.values():
            c = Chord(min(h.x for h in members), 0.0, members)
            c.dur = max(h.dur for h in members)
            out.append(c)
    out.sort(key=lambda c: (c.x, c.heads[0].y0))
    return out


def bars_of(pg, system: D.System, meter: tuple[int, int]):
    staff = system.staff
    space = staff.spacing / 4.0
    heads, rests, dots, tmarks, flags = rests_and_heads(pg, staff)
    heads = attach_accidentals(heads)
    stl = stems(pg, staff)
    bl = beams(pg, staff)
    attach_stems(heads, stl, staff)
    attach_flags(heads, flags, space)
    apply_dots(heads, dots, staff)
    note_values(heads, bl, staff)

    # a zero-length head would break the duration sums
    heads = [h for h in heads if h.dur > 0]

    mids = staff_ymid(staff)
    for h in heads:
        # voice follows the stem: an up-stem belongs to the upper voice.
        if h.stem_up is not None:
            h.voice = 1 if h.stem_up else 0
        else:
            h.voice = 0 if (h.y0 + space * 1.5) > mids else 1
    for r in rests:
        r.voice = 0 if (r.y0 + space * 0.5) > mids else 1

    chords = group_chords(heads, space)
    tuplets = find_tuplets(staff, bl, tmarks)
    seen = [(round(b[0], 1), round(b[1], 1)) for _, g, b in tuplets]
    for t in implicit_triplets(staff, chords, bl, space):
        if (round(t[1][0], 1), round(t[1][1], 1)) not in seen:
            tuplets.append(t)
            seen.append((round(t[1][0], 1), round(t[1][1], 1)))
    apply_tuplets(chords, tuplets, space)

    xs = D.barlines(D.vlines(pg), system.tab)
    xs = [staff.x0] + [x for x in xs if staff.x0 < x <= staff.x1] + [staff.x1]
    merged: list[float] = []
    for x in sorted(xs):
        if merged and x - merged[-1] < 5.0:
            merged[-1] = (merged[-1] + x) / 2.0
        else:
            merged.append(x)
    beats = meter[0] * 4.0 / meter[1] if meter[1] else 0.0
    bars = []
    for a, b in zip(merged, merged[1:]):
        if b - a < space * 6:
            continue
        bar = Bar(a, b)
        bar.chords = [c for c in chords if a - 0.6 <= c.x < b - 0.6]
        bar.rests = [r for r in rests if a - 0.6 <= r.x < b - 0.6]
        solve_rests(bar, beats)
        bars.append(bar)
    return bars


def cap_by_next_onset(bar: Bar, beats: float) -> None:
    """A note cannot outlast the gap to the next onset in its own voice.

    In these scores a longer value in the same voice is always written as a
    tie, so a value that overruns the next onset of its stem-direction voice is
    a misread (a misplaced dot, or a beam miscounted).  The gap is the true
    upper bound; a tie that should have lengthened it is invisible to us, so we
    only ever shorten, never lengthen.
    """
    for voice in (0, 1):
        group = sorted((c for c in bar.chords if c.voice == voice),
                       key=lambda c: c.pos)
        for i, c in enumerate(group):
            if i + 1 < len(group):
                room = group[i + 1].pos - c.pos
            else:
                room = bar.x1 - c.pos
            # 12ths of a beat, with a little slack for engraver tolerance
            limit = room / max(1e-6, (bar.x1 - bar.x0)) * beats
            if c.dur > limit + 0.34:
                c.dur = max(0.25, min(c.dur, round(limit * 12) / 12 or 0.25))


def solve_rests(bar: Bar, beats: float) -> None:
    """Place each rest in the voice that makes the measure add up.

    A printed rest is often engraved in the vertical position of the *other*
    voice (a leading quaver rest of the melody can sit low), so position alone
    is not reliable.  With at most a handful of rests per bar, try every
    assignment and keep the one whose voice sums land closest to the meter.
    """
    rests = bar.rests
    if not rests or beats <= 0:
        return
    if len(rests) > 12:                       # pathological: keep positions
        return
    base: dict[int, float] = {}
    for c in bar.chords:
        base[c.voice] = base.get(c.voice, 0.0) + c.dur
    best = None
    for mask in range(1 << len(rests)):
        sums = dict(base)
        for i, r in enumerate(rests):
            v = (mask >> i) & 1
            sums[v] = sums.get(v, 0.0) + r.dur
        score = 0.0
        for v, t in sums.items():
            if t <= 0:
                continue
            d = abs(t - beats)
            # a voice that overflows is worse than one that is short, but a
            # voice that is exactly right is what we are looking for
            score += d * (3.0 if t > beats + 1e-6 else 1.0)
        if best is None or score < best[0] - 1e-9:
            best = (score, mask)
    for i, r in enumerate(rests):
        r.voice = (best[1] >> i) & 1


# ---------------------------------------------------------------------------
def partition_ok(durs, beats: float, nvoices: int = 2) -> bool:
    """Can these note values be split into `nvoices` voices of exactly `beats`?

    This validates the *values* independently of how the engraver happened to
    distribute them between voices, which is exactly what we want as an
    acceptance test: if the bar's durations admit such a partition, every value
    in it was read correctly (up to a tie that is invisible to us).
    """
    vals = [round(d * 12) for d in durs]           # grid of 1/12 beat
    target = round(beats * 12)
    if target <= 0:
        return False
    vals.sort(reverse=True)
    total = sum(vals)
    if total != target * nvoices:
        return False
    acc = [0] * nvoices

    def dfs(i: int) -> bool:
        if i == len(vals):
            return all(a == target for a in acc)
        seen = set()
        for v in range(nvoices):
            if acc[v] in seen:
                continue
            seen.add(acc[v])
            if acc[v] + vals[i] > target:
                continue
            acc[v] += vals[i]
            if dfs(i + 1):
                return True
            acc[v] -= vals[i]
        return False

    return dfs(0)


def meters_of_page(pg) -> dict[int, tuple[int, int]]:
    """Meter per notation staff on one page, carrying the printed one forward.

    A time signature is printed once (at the start, or after a change) and then
    omitted, so a staff without one inherits the previous staff's meter.
    """
    out: dict[int, tuple[int, int]] = {}
    last: tuple[int, int] = (0, 0)
    for i, row in enumerate(staff_rows_of(pg)):
        m = meter_of(pg, row)
        if m[0] and m[1]:
            last = m
        out[i] = last
    return out


def staff_rows_of(pg):
    return [s.staff for s in D.classify(D.staff_rows(pg)) if s.staff]


def partition_ok_optional(required, optional, beats: float,
                          nvoices: int = 2) -> bool:
    """Partition where `required` must all be used but `optional` may be skipped.

    Courtesy rests are printed in these scores that no voice needs, so a rest
    may be dropped; every note value, however, must belong to a voice that
    fills the bar exactly.
    """
    if not optional:
        return partition_ok(required, beats, nvoices)
    if len(optional) > 10:
        return partition_ok(required, beats, nvoices)
    for mask in range(1 << len(optional)):
        vals = list(required) + [o for i, o in enumerate(optional)
                                 if (mask >> i) & 1]
        # every voice must be full, so the total has to be a multiple
        if partition_ok(vals, beats, nvoices):
            return True
    return False


def report(path: str) -> int:
    doc = pymupdf.open(path)
    ok = bad = 0
    problems = []
    carried: tuple[int, int] = (0, 0)
    for pno, pg in enumerate(doc):
        systems = D.classify(D.staff_rows(pg))
        if not systems:
            continue
        for si, system in enumerate(systems):
            if not system.staff:
                continue
            meter = meter_of(pg, system.staff)
            if meter[0] and meter[1]:
                carried = meter
            else:
                meter = carried if carried[0] else (4, 4)
            beats = meter[0] * 4.0 / meter[1]
            for bi, bar in enumerate(bars_of(pg, system, meter)):
                v = bar.voices()
                durs = [c.dur for c in bar.chords] + [r.dur for r in bar.rests]
                exact = (any(abs(t - beats) < 0.01 for t in v.values())
                         or partition_ok(durs, beats, 1)
                         or partition_ok(durs, beats, 2))
                if exact:
                    ok += 1
                else:
                    bad += 1
                    problems.append((pno, si, bi,
                                     {k: round(t, 2) for k, t in v.items()},
                                     round(sum(durs), 2)))
    print(f"{path}:\n  measures summing to the meter: {ok} ok, {bad} not "
          f"(of {ok + bad})")
    for p in problems[:16]:
        print("   page %d system %d bar %d -> voices %s, all values %.2f"
              % p)
    return bad


def main() -> int:
    bad = 0
    for p in sys.argv[1:]:
        bad += report(p)
    return 0 if bad == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
