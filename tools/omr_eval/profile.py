#!/usr/bin/env python3
"""Profile the remaining rhythm failures, bar by bar."""
import sys
import pymupdf
import decode_real as D
import rhythm as R


def main():
    for path in sys.argv[1:]:
        doc = pymupdf.open(path)
        carried = (0, 0)
        nfail = 0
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
                    durs = [c.dur for c in bar.chords] + [r.dur for r in bar.rests]
                    v = bar.voices()
                    ok = (any(abs(t - beats) < 0.01 for t in v.values())
                          or R.partition_ok(durs, beats, 1)
                          or R.partition_ok(durs, beats, 2))
                    if ok:
                        continue
                    nfail += 1
                    total = sum(durs)
                    print(f"p{pno} sys{si} bar{bi}: meter {meter} beats {beats}"
                          f"  total {total:.2f}  diff {total - beats:+.2f}")
                    print("    durs :", [round(x, 2) for x in
                                         sorted(durs, reverse=True)])
                    print("    chords:", [(round(c.pos, 1), round(c.dur, 2),
                                           len(c.heads), c.heads[0].beams,
                                           c.heads[0].tuplet)
                                          for c in bar.chords])
                    print("    rests :", [(round(r.x, 1), r.ch, round(r.dur, 2))
                                          for r in bar.rests])
        print(f"{path}: {nfail} failing bars")


if __name__ == "__main__":
    main()
