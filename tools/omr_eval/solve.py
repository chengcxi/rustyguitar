#!/usr/bin/env python3
"""Meter-constrained rhythm decoding.

The glyphs give exact *onsets* (tab columns) and almost exact *values*: fill
state, beam count and dots determine a note's duration except when the
engraving hides the evidence - an unbeamed filled note may be a crotchet, or a
quaver whose flag is drawn as a shape we cannot see, and a note may be tied to
the next one.  Both of those only ever make a printed note *longer* than it
looks, never shorter.

So instead of guessing, we solve: given the onsets of a bar, the printed meter,
and for every note a small ordered list of admissible durations (cheapest =
what the glyphs directly show), find the assignment that minimises the total
"invisible detail" cost while letting some voices fill the bar exactly.  A bar
that solves at cost 0 was read purely from the ink.

This never invents or drops an onset; it only picks among readings the ink
permits.  `python3 solve.py <pdf>` prints how many bars are cost-0 (pure
reading) and the residual after solving.
"""
from __future__ import annotations

import sys
import itertools

import pymupdf

import decode_real as D
import rhythm as R

GRID = 12          # 1/12 beat resolution: covers triplets and dots exactly
MAX_VOICES = 2


def candidates(ch) -> list[tuple[float, int]]:
    """(duration, cost) pairs the ink allows, cheapest first."""
    h = ch.heads[0]
    base = ch.dur
    if h.kind == "whole":
        return [(4.0, 0), (3.0, 4)]
    if h.kind == "hollow":
        return [(2.0, 0), (3.0, 1), (4.0, 2)]
    if h.beams >= 1 or h.tuplet:
        # beamed notes carry their own value unambiguously
        return [(base, 0)]
    # an unbeamed filled note: crotchet, or a quaver whose flag we cannot see
    if h.dot:
        return [(1.5, 0), (0.75, 1), (3.0, 2)]
    return [(1.0, 0), (0.5, 1), (1.5, 2), (2.0, 3)]


def solve_bar(chords, beats: float, nvoices: int = MAX_VOICES):
    """Cheapest assignment of values that fills every voice exactly."""
    target = round(beats * GRID)
    if target <= 0 or not chords:
        return None
    cand = [candidates(c) for c in chords]
    # state: (v1, v2) -> (cost, choice list)
    start = (0, 0)
    frontier = {start: (0, [])}
    for opts in cand:
        nxt: dict[tuple[int, int], tuple[int, list]] = {}
        for (v1, v2), (cost, path) in frontier.items():
            for dur, c in opts:
                d = round(dur * GRID)
                for slot in range(nvoices):
                    a, b = (v1 + d, v2) if slot == 0 else (v1, v2 + d)
                    if a > target or b > target:
                        continue
                    key = (a, b)
                    nc = cost + c
                    have = nxt.get(key)
                    if have is None or nc < have[0]:
                        nxt[key] = (nc, path + [dur])
        frontier = nxt
        if not frontier:
            return None
    full = frontier.get((target, target))
    if full:
        return full
    # one voice only (monophonic bars)
    for (v1, v2), (cost, path) in frontier.items():
        if v1 == target and v2 == 0:
            return (cost, path)
        if v2 == target and v1 == 0:
            return (cost, path)
    return None


def main() -> int:
    GRID_OK = 0
    for path in sys.argv[1:]:
        doc = pymupdf.open(path)
        carried = (0, 0)
        pure = solved = unsolved = 0
        cost_hist: dict[int, int] = {}
        fails = []
        for pno, pg in enumerate(doc):
            for si, s in enumerate(D.classify(D.staff_rows(pg)) or []):
                if not s.staff:
                    continue
                m = R.meter_of(pg, s.staff)
                if m[0] and m[1]:
                    carried = m
                meter = carried if carried[0] else (4, 4)
                beats = meter[0] * 4.0 / meter[1]
                for bi, bar in enumerate(R.bars_of(pg, s, meter)):
                    chords = bar.chords
                    if not chords:
                        continue
                    # cost of the unconstrained reading
                    zero = 0
                    for c in chords:
                        opts = candidates(c)
                        if not any(abs(c.dur - d) < 0.01 and k == 0
                                   for d, k in opts):
                            zero = None
                            break
                    if zero == 0 and (R.partition_ok([c.dur for c in chords],
                                                     beats, 1)
                                      or R.partition_ok([c.dur for c in chords],
                                                        beats, 2)):
                        pure += 1
                    res = solve_bar(chords, beats)
                    if res is None:
                        unsolved += 1
                        fails.append((pno, si, bi, [round(c.dur, 2) for c in chords]))
                    else:
                        solved += 1
                        cost_hist[res[0]] = cost_hist.get(res[0], 0) + 1
        total = pure + 0
        print(f"{path}")
        print(f"  bars read purely from the ink   : {pure}/{solved + unsolved}")
        print(f"  bars solved under the meter     : {solved}/{solved + unsolved}")
        print(f"  cost histogram (0 = no hidden detail): "
              f"{dict(sorted(cost_hist.items()))}")
        for f in fails[:10]:
            print("   unsolved p%d sys%d bar%d durs=%s" % f)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
