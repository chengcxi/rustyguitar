#!/usr/bin/env python3
"""Honest per-voice rhythm measurement.

    python3 voices.py <pdf> [<pdf>...]

For every bar, fix each chord's voice from its stem direction (as engraved) and
sum the values per voice, against the printed metre in force.  This is the
measurement that matters: it asks whether the ink, read as printed, accounts for
the bar -- with no invented flags, dots, rests or ties, and no freedom to
re-partition the chords.

The older "bars the solver could satisfy" number is deliberately not reported:
a solver that may choose each chord's voice and invent hidden rests can always
reach the metre, so that number measures the solver, not the reading.
"""
import sys
from collections import Counter

import pymupdf

import decode_real as D
import rhythm as R


def main(paths) -> int:
    for path in paths:
        doc = pymupdf.open(path)
        carried = (0, 0)
        exact = total = 0
        shape = Counter()
        for pno, pg in enumerate(doc):
            for si, s in enumerate(D.classify(D.staff_rows(pg))):
                if not s.staff:
                    continue
                meter = R.meter_of(pg, s.staff)
                if meter[0] and meter[1]:
                    carried = meter
                meter = carried if carried[0] else (4, 4)
                beats = meter[0] * 4.0 / meter[1]
                for bar in R.bars_of(pg, s, meter):
                    total += 1
                    sums: dict[int, float] = {}
                    for ch in bar.chords:
                        sums[ch.voice] = sums.get(ch.voice, 0.0) + ch.dur
                    for r in bar.rests:
                        sums[r.voice] = sums.get(r.voice, 0.0) + r.dur
                    if sums and all(abs(v - beats) < 1e-6 for v in sums.values()):
                        exact += 1
                    else:
                        shape[tuple(sorted(round(v, 2) for v in sums.values()))] += 1
        print(f"{path.split('/')[-1]}: every engraved voice sums to the metre:"
              f" {exact}/{total}")
        for k, v in shape.most_common(6):
            print(f"    voice sums {k}  x{v}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
