#!/usr/bin/env python3
"""What is structurally missing from a bar?

For every bar that cannot fill the meter, compare the onsets the tab prints
with the onsets the notation shows, and report:
  * onsets present in tab but not in the notation (ties / hidden notes)
  * the *rest gap*: the reachable x-space with no onset at all, which is where
    an invisible rest must sit, and how many beats the meter says it holds
This is the evidence needed to decide what a decoder can and cannot recover.
"""
import sys

import pymupdf

import decode_real as D
import rhythm as R


def main():
    for path in sys.argv[1:]:
        doc = pymupdf.open(path)
        carried = (0, 0)
        tally = {"missing_onset": 0, "gap": 0, "other": 0}
        examples = []
        for pno, pg in enumerate(doc):
            for si, s in enumerate(D.classify(D.staff_rows(pg)) or []):
                if not s.staff:
                    continue
                m = R.meter_of(pg, s.staff)
                if m[0] and m[1]:
                    carried = m
                meter = carried if carried[0] else (4, 4)
                beats = meter[0] * 4.0 / meter[1]
                cols = D.columns(D.tab_digits(D.glyphs(pg), s.tab))
                for bi, bar in enumerate(R.bars_of(pg, s, meter)):
                    if not bar.chords:
                        continue
                    durs = [c.dur for c in bar.chords]
                    if R.partition_ok(durs, beats, 1) or R.partition_ok(durs, beats, 2):
                        continue
                    tab_n = len([c for c in cols if bar.x0 - 0.6 <= c.x < bar.x1 - 0.6])
                    notn = len({round(c.pos, 1) for c in bar.chords})
                    total = sum(durs)
                    kind = "missing_onset" if tab_n > notn else (
                        "gap" if total < beats else "other")
                    tally[kind] += 1
                    if len(examples) < 12:
                        examples.append((pno, si, bi, kind, meter,
                                         round(total, 2), tab_n, notn,
                                         [round(c.pos, 1) for c in bar.chords]))
        print(f"{path}")
        print(f"  failing bars by cause: {tally}")
        for e in examples:
            print("   p%d sys%d bar%d %-13s meter=%s sum=%.2f tab_onsets=%d"
                  " notated=%d" % e[:8])
        print()


if __name__ == "__main__":
    main()
