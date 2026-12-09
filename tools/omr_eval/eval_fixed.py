#!/usr/bin/env python3
"""Measure the headroom of *fixed* rule-based decoding.

The point is not to ship a new parser but to separate two questions:

  * how much of the current failure is a bug (fixable by rules), and
  * how much is inherent to "no text, no vectors" inputs (only a raster
    decoder can help there).

Two patched decoders are scored on exactly the same fixtures as
`eval_baseline.py`:

  rust_fixed     the Rust port plus three corrections
                   1. string direction: tab rows are numbered top-down
                      (string 1 = highest y), the port counted bottom-up
                   2. tab-staff selection: pick the 6-line run whose rows best
                      align with the fret digits, instead of taking the first
                      six lines of a merged cluster
                   3. staff/tab separation: split line clusters at >20pt
  pdf2song_fix   pdf2song's staff detection, patched the same way (its
                 cluster gap of 8pt cannot separate 7pt staff lines from
                 7.5pt tab lines, and it takes only the first 5 lines)

Usage:  python3 tools/omr_eval/eval_fixed.py
"""

from __future__ import annotations

import json
import os
import sys
from collections import Counter

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import eval_baseline as B  # noqa: E402

WORK = B.WORK


# ------------------------------------------------------------- fixed rules ---
def tab_staff_candidates(hlines):
    """All 6-line evenly-spaced runs, splitting clusters at >20pt jumps."""
    ys = sorted({round(h[2], 3) for h in hlines})
    # split into clusters, but never merge across a >20pt jump (staff vs tab)
    clusters, cur = [], []
    for y in ys:
        if cur and y - cur[-1] <= 20.0:
            cur.append(y)
        else:
            if cur:
                clusters.append(cur)
            cur = [y]
    if cur:
        clusters.append(cur)
    # candidate runs of 6 evenly spaced lines, spacing 4..16pt
    cands = []
    for c in clusters:
        for i in range(len(c) - 5):
            run = c[i:i + 6]
            gaps = [b - a for a, b in zip(run, run[1:])]
            if all(4.0 < g < 16.0 for g in gaps) and max(gaps) - min(gaps) < 1.5:
                cands.append(run)
    return cands


def fixed_measures(data: bytes):
    measures = []
    for pno in range(B.n_pages(data)):
        texts, hlines, vlines = B.walk_content(B.page_contents(data, pno))
        digits = [(y, tok) for (_, y, _, s) in texts
                  for tok in s.split() if tok.lstrip('-').isdigit()]
        for tab in tab_staff_candidates(hlines):
            # only keep a staff the fret digits actually sit on
            on_staff = sum(1 for (y, _) in digits
                           if min(abs(y - ly) for ly in tab) <= 4.0)
            if on_staff < 1:
                continue
            # string 1 = topmost line (largest y in PDF user space)
            rows = sorted(tab, reverse=True)
            bars = B.find_barlines(vlines, tab)
            if len(bars) < 2:
                continue
            events = B.group_events(texts, rows)
            for bs, be in zip(bars, bars[1:]):
                seg = [(cx, ns) for cx, ns in events if bs - 6 <= cx <= be + 6]
                if not seg:
                    continue
                seg.sort(key=lambda a: a[0])
                gaps = [max(1.0, (seg[j + 1][0] if j + 1 < len(seg) else be) - seg[j][0])
                        for j in range(len(seg))]
                tot = sum(gaps) or 1.0
                t, evs = 0.0, []
                for j, (_, notes) in enumerate(seg):
                    dur = gaps[j] / tot * 3.0
                    evs.append({"start": round(t, 3), "dur": round(dur, 3),
                                "notes": [{"string": s + 1, "fret": v} for s, v in notes]})
                    t += dur
                measures.append(evs)
        continue
    return measures


def main() -> int:
    gt = json.load(open(os.path.join(WORK, "gt_schubert.json")))
    fixtures = json.load(open(os.path.join(WORK, "fixtures.json")))
    rows = []
    for mode, path in fixtures.items():
        data = open(path, "rb").read()
        try:
            parsed = fixed_measures(data)
            r = B.score(parsed, gt)
            r["stage"] = "parsed" if r["measures"] else "no tab staff"
        except Exception as e:  # noqa: BLE001
            r = {"stage": f"error: {type(e).__name__}"}
        r["fixture"] = os.path.basename(path)
        r["mode"] = mode
        rows.append(r)

    print(f"{'fixture':24s} {'stage':13s} {'meas':>4s} {'notes':>6s} "
          f"{'recall':>7s} {'in-meas':>8s} {'onsets_ok':>9s}")
    for r in rows:
        print(f"{r['fixture']:24s} {str(r.get('stage'))[:13]:13s} "
              f"{r.get('measures', 0):4d} {r.get('notes', 0):6d} "
              f"{(r.get('note_recall', 0) * 100):6.1f}% "
              f"{(r.get('note_recall_in_measure', 0) * 100):7.1f}% "
              f"{r.get('measures_same_onset_count', 0):9d}")
    with open(os.path.join(WORK, "fixed_results.json"), "w") as f:
        json.dump(rows, f, indent=1)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
