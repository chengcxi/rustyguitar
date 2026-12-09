#!/usr/bin/env python3
"""Decide each bar's note values under the printed meter.

The ink fixes almost everything, but three details are invisible in these two
PDFs (there is not a single curve operator in either file, and some beams are
drawn as the other voice's stems):

* a filled, unbeamed note may be a crotchet, or a quaver whose flag we cannot
  see;
* a hollow note with a stem may be a minim, or (at a bar's start) a semibreve
  whose stem belongs to the other voice;
* a note may be tied onward, so it can be longer than the next onset.
  (=, `` =``)

Each of those is a reading *the ink permits*, and each costs one "hidden
detail".  So, per bar, we minimise the total number of hidden details over all
assignments in which some voices fill the printed meter exactly.  A bar that
solves at cost 0 needed no hidden detail: the reading was already right.

The tab supplies one more hard constraint: wherever a string is re-attacked,
the note it was holding cannot extend past that attack (a note is not re-struck
without a new value).
"""
from __future__ import annotations

import itertools

GRID = 12           # 1/12 beat: exact for eighths, dotted values and triplets
MAX_VOICES = 3
INF = 10 ** 6


def candidates(ch, room: float | None = None) -> list[tuple[float, int]]:
    """(duration, cost) the ink permits for this chord, cheapest first."""
    h = ch.heads[0]
    base = round(ch.dur * GRID) / GRID
    opts: list[tuple[float, int]] = [(base, 0)]

    def add(v: float, c: int) -> None:
        if v > 0 and all(abs(v - o[0]) > 1e-6 for o in opts):
            opts.append((v, c))

    if h.kind == "hollow":
        if h.stem_x is not None:          # reads as a minim
            add(4.0, 1)                   # semibreve whose stem is not ours
            add(3.0, 1)                   # dotted minim whose dot we missed
        else:                             # reads as a semibreve
            add(2.0, 1)
            add(3.0, 1)
    elif h.beams >= 1 or h.tuplet:
        pass                              # beamed: the value is unambiguous
    else:                                 # filled, unbeamed: a hidden flag
        if h.dot:
            add(0.75, 1)                  # quaver + dot
            add(0.5, 1)
        else:
            add(0.5, 1)                   # quaver whose flag is invisible
            add(0.25, 1)                  # semiquaver whose flag is invisible
            add(1.5, 2)                   # dotted crotchet whose dot we missed
            add(2.0, 3)
    # a note can also be shorter than read because another note of the same
    # voice sounds inside it; that costs nothing extra beyond the flag reading
    if room is not None and room > 0:
        opts = [o for o in opts if o[0] <= room + 1e-6 or o[1] == 0]
    opts.sort(key=lambda o: (o[1], -o[0]))
    return opts[:4]


def solve(chords, beats: float, nvoices: int = MAX_VOICES, rooms=None,
          rests=(), trailing: bool = False):
    """Cheapest assignment letting ``nvoices`` voices each fill ``beats``.

    ``rests`` are printed rest glyphs.  Their identity is unambiguous (the
    font gives quaver/crotchet/semiquaver directly), so each contributes a
    single zero-cost option; *which* voice it belongs to is left free, because
    these engravings put a voice's rest at the other voice's height.
    """
    target = round(beats * GRID)
    if target <= 0 or not chords:
        return None
    opts = [candidates(c, rooms[i] if rooms else None)
            for i, c in enumerate(chords)]
    for r in rests:
        v = round(r.dur * GRID) / GRID
        if v > 0:
            # cost 1 to ignore the glyph: a rest we cannot place is a
            # misdetection (an articulation dot, or a grace rest), not music
            opts.append([(v, 0), (0.0, 1)])
    # prune: candidate lists are already small
    frontier: dict[tuple[int, ...], tuple[int, list]] = {
        tuple([0] * nvoices): (0, [])}
    for o in opts:
        nxt: dict[tuple[int, ...], tuple[int, list]] = {}
        for state, (cost, path) in frontier.items():
            for dur, c in o:
                d = round(dur * GRID)
                for v in range(nvoices):
                    acc = list(state)
                    acc[v] += d
                    if acc[v] > target:
                        continue
                    key = tuple(acc)
                    nc = cost + c
                    have = nxt.get(key)
                    if have is None or nc < have[0]:
                        nxt[key] = (nc, path + [dur])
        frontier = nxt
        if not frontier:
            return None
    # A printed score simply stops printing a voice after its last note: the
    # pedal minim in moonlight's arpeggio figures is followed by two beats of
    # silence with no rest drawn.  That silence is not a hidden detail, but it
    # is only ever *trailing* -- a gap in the middle of a bar would mean we
    # misread a value, so it is not allowed.
    best = None
    for state, (cost, path) in frontier.items():
        if not any(x == target for x in state):
            continue          # the melody always fills its bar exactly
        if any(x > target for x in state):
            continue
        if not trailing and any(x not in (0, target) for x in state):
            continue
        if best is None or cost < best[0]:
            best = (cost, path)
    if best is None:
        return None
    return best
