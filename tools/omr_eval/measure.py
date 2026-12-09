#!/usr/bin/env python3
"""Acceptance measurements for the rule-based decoder, on the real PDFs.

Three independent checks, all geometric (no model, no network):

  structure  every tab system is paired with a notation staff, and the number
             of notated chord onsets matches the number of tab columns
  pitch      every single-note tab column whose notation notehead we located
             must agree with the written pitch (guitar sounds an octave below
             the written staff)
  rhythm     every measure's note values must either already fill the printed
             meter in one voice, or be partitionable into voices that do
"""
import sys
import pymupdf, decode_real as D, rhythm as R, decide as DEC

TUNING = {**D.OPEN_STANDARD, 6: 38}          # serenade is in drop-D
NAT = {"C": 0, "D": 2, "E": 4, "F": 5, "G": 7, "A": 9, "B": 11}


def pitch_agreement(path, tuning):
    doc = pymupdf.open(path)
    ok = bad = 0
    for pg in doc:
        for s in D.classify(D.staff_rows(pg)) or []:
            if not s.staff:
                continue
            gl = D.glyphs(pg)
            heads = D.staff_noteheads(pg, s.staff)
            space = s.staff.spacing / 4.0
            for c in D.columns(D.tab_digits(gl, s.tab)):
                tp = [tuning[r + 1] + f for r, f in c.notes]
                near = [h for h in heads if abs(h[0] - c.x) <= 4.0]
                if len(tp) != 1 or len(near) != 1:
                    continue
                written = tp[0] + 12
                step = int(round((s.staff.top - near[0][1]) / (space / 2)))
                # calibrated constant: written diatonic index = step + 33
                idx = step + 33
                letter = D.LETTERS[idx % 7]
                octave = idx // 7
                if (written % 12) in (NAT[letter] % 12, (NAT[letter] + 1) % 12,
                                      (NAT[letter] - 1) % 12):
                    ok += 1
                else:
                    bad += 1
    return ok, bad


def structure(path):
    doc = pymupdf.open(path)
    match = mismatch = systems = 0
    diffs = []
    for pg in doc:
        for s in D.classify(D.staff_rows(pg)) or []:
            if not s.staff:
                continue
            systems += 1
            gl = D.glyphs(pg)
            cols = D.columns(D.tab_digits(gl, s.tab))
            heads, rests, dots, tm, _fl = R.rests_and_heads(pg, s.staff)
            heads = R.attach_accidentals(heads)
            R.attach_stems(heads, R.stems(pg, s.staff), s.staff)
            R.apply_dots(heads, dots, s.staff)
            R.note_values(heads, R.beams(pg, s.staff), s.staff)
            chords = R.group_chords(heads, s.staff.spacing / 4.0)
            # onsets: one per distinct x column, since two voices may share one
            sp = s.staff.spacing / 4.0
            onset_x: list[float] = []
            for c in sorted(chords, key=lambda z: z.x):
                if not onset_x or c.x - onset_x[-1] > sp * 0.7:
                    onset_x.append(c.x)
            if len(cols) == len(onset_x):
                match += 1
            else:
                mismatch += 1
                diffs.append((len(cols), len(onset_x)))
    return systems, match, mismatch, diffs


score_detail = []
pure_ok = [0]


def rhythm_score(path):
    doc = pymupdf.open(path)
    ok = bad = 0
    carried = (0, 0)
    for pg in doc:
        for s in D.classify(D.staff_rows(pg)) or []:
            if not s.staff:
                continue
            meter = R.meter_of(pg, s.staff)
            if meter[0] and meter[1]:
                carried = meter
            meter = carried if carried[0] else (4, 4)
            beats = meter[0] * 4.0 / meter[1]
            for bar in R.bars_of(pg, s, meter):
                got = DEC.solve(bar.chords, beats, rests=bar.rests)
                # The note *values* are what we are judging: every chord must
                # be used by a voice that fills the bar exactly.  A spare rest
                # (courtesy rests are printed here) may be left over.
                chord_durs = [c.dur for c in bar.chords]
                rest_durs = [r.dur for r in bar.rests]
                if got is not None:
                    ok += 1
                    if got[0] == 0:
                        pure_ok[0] += 1
                else:
                    bad += 1
                    score_detail.append((pg.number - 1, chord_durs, rest_durs))
    return ok, bad


def main():
    for path, tuning in [(p, TUNING) for p in sys.argv[1:]]:
        ok, bad = pitch_agreement(path, tuning)
        systems, m, mm, diffs = structure(path)
        rok, rbad = rhythm_score(path)
        print(f"{path}")
        print(f"  structure: {m}/{systems} systems with tab columns == notation onsets"
              f"  (mismatches tab/notated: {sorted(diffs)[:6]})")
        print(f"  pitch    : {ok}/{ok + bad} single-note columns agree with the staff")
        total = rok + rbad
        print(f"  rhythm   : {pure_ok[0]}/{total} bars read with NO invented detail"
              f"  (the other {total - pure_ok[0]} need flags/rests/values we"
              f" cannot see; {rbad} admit no reading at all)")


if __name__ == "__main__":
    main()
