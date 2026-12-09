#!/usr/bin/env python3
"""Score the *current* decoding approach against ground truth.

Two reference implementations are scored:

  rust    a faithful Python port of `serenade_core/src/extract.rs`
          (`walk_content` + `find_tab_staves` + `find_barlines` +
           `group_events` + measure/rhythm assignment).  The port exists so the
          same fixtures can be scored without a Rust toolchain; every constant
          and the operator handling are copied from the Rust source.

  python  `tools/pdf2song.py`, run as a subprocess (the shipped converter).

Metrics, computed on the (string, fret) note model both paths produce:

  stage                  no measures / parsed / error, plus why
  recall                 multiset recall over the whole piece -- alignment
                         free, so it measures "did we read the ink"
  in-meas                per-measure, index-paired recall; only meaningful
                         when the bar segmentation matched
  onsets_ok              measures whose onset count equals truth (bar
                         segmentation + chord-column grouping are right)

Usage:
  python3 tools/omr_eval/gt_from_data.py            # ground truth from data.rs
  python3 tools/omr_eval/gen_fixtures.py            # build the fixtures (pymupdf)
  python3 tools/omr_eval/eval_baseline.py [fixture ...]
  python3 tools/omr_eval/eval_fixed.py              # headroom of repaired rules

The fixtures are written to work/omr_eval (git-ignored); the harness is
committed.  Results and analysis: docs/omr-decoding-analysis.md.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
WORK = os.path.join(ROOT, "work", "omr_eval")

# ---------------------------------------------------------------------------
# Faithful port of serenade_core/src/extract.rs
# ---------------------------------------------------------------------------
TOL_LINE = 6.5          # group_events: max distance glyph -> tab line
TOL_COL = 6.0           # group_events: max x gap inside one chord column
BAR_FRAC = 0.7          # find_barlines: fraction of tab height


def _parse_content_ops(data: bytes):
    """Tiny tokeniser for an (already decoded) content stream."""
    import re

    tok = re.compile(rb"(\[|\]|<<|>>|/[^\s/\[\]<>()]+|\((?:\\.|[^\\()])*\)|"
                     rb"<[0-9A-Fa-f\s]*>|[-+]?[\d.]+|[A-Za-z'\"*]+)")
    out = []
    stack = []
    arr = None
    for m in tok.finditer(data):
        t = m.group(0)
        if t == b"[":
            arr = []
        elif t == b"]":
            stack.append(("array", arr or []))
            arr = None
        elif arr is not None:
            arr.append(t)
        elif re.fullmatch(rb"[-+]?[\d.]+", t) or t.startswith(b"(") or \
                t.startswith(b"/") or t.startswith(b"<"):
            stack.append(("lit", t))
        else:  # operator
            out.append((t.decode("latin-1"), stack))
            stack = []
    return out


def _num(t):
    try:
        return float(t)
    except ValueError:
        return None


def _str(t: bytes) -> str:
    if t.startswith(b"("):
        b = t[1:-1]
        return b.decode("latin-1")
    if t.startswith(b"<"):
        h = bytes.fromhex(t[1:-1].decode().replace(" ", "").replace("\n", ""))
        # PDF hex strings hold glyph codes; treat as WinAnsi/latin-1
        return h.decode("latin-1")
    return ""


def _parse_matrix(vals):
    if len(vals) != 6:
        return (1.0, 0.0, 0.0, 1.0, 0.0, 0.0)
    return tuple(float(_num(v) or 0.0) for v in vals)


def _mult(m, o):
    a, b, c, d, e, f = m
    A, B, C, D, E, F = o
    return (a * A + c * B, b * A + d * B, a * C + c * D, b * C + d * D,
            a * E + c * F + e, b * E + d * F + f)


def _apply(m, x, y):
    a, b, c, d, e, f = m
    return (a * x + c * y + e, b * x + d * y + f)


def walk_content(data: bytes):
    """Port of extract.rs::walk_content.  Returns texts/hlines/vlines."""
    # lopdf inflates FlateDecode streams for us; `page_contents` does the same,
    # so `data` is a plain content stream here.
    ops = _parse_content_ops(data)
    texts, hlines, vlines = [], [], []
    ctm = (1.0, 0.0, 0.0, 1.0, 0.0, 0.0)
    stack = []
    tm = ctm
    tf_size = 1.0
    cur = (0.0, 0.0)
    for op, operands in ops:
        vals = [t for kind, t in operands if kind == "lit"]
        arrs = [t for kind, t in operands if kind == "array"]
        if op == "q":
            stack.append(ctm)
        elif op == "Q":
            if stack:
                ctm = stack.pop()
        elif op == "cm":
            nums = [_num(v) for v in vals]
            if len(nums) == 6 and all(n is not None for n in nums):
                ctm = _mult(ctm, tuple(nums))
        elif op == "Tm":
            nums = [_num(v) for v in vals]
            if len(nums) == 6:
                tm = tuple(nums)
        elif op == "Tf":
            if len(vals) >= 2:
                tf_size = _num(vals[1]) or 1.0
        elif op == "Tj":
            if vals:
                t = _str(vals[0])
                if t.strip():
                    px, py = _apply(ctm, tm[4], tm[5])
                    size = tf_size * ((tm[0] ** 2 + tm[1] ** 2) ** 0.5)
                    texts.append((px, py, size, t))
        elif op == "TJ":
            if arrs:
                parts = []
                for item in arrs[0]:
                    if item.startswith(b"(") or item.startswith(b"<"):
                        parts.append(_str(item))
                t = "".join(parts)
                if t.strip():
                    px, py = _apply(ctm, tm[4], tm[5])
                    size = tf_size * ((tm[0] ** 2 + tm[1] ** 2) ** 0.5)
                    texts.append((px, py, size, t))
        elif op == "m":
            nums = [_num(v) for v in vals]
            if len(nums) >= 2 and nums[0] is not None and nums[1] is not None:
                cur = _apply(ctm, nums[0], nums[1])
        elif op == "l":
            nums = [_num(v) for v in vals]
            if len(nums) >= 2 and nums[0] is not None and nums[1] is not None:
                p = _apply(ctm, nums[0], nums[1])
                if abs(p[0] - cur[0]) < 2.0:
                    vlines.append((p[0], min(cur[1], p[1]), max(cur[1], p[1])))
                elif abs(p[1] - cur[1]) < 2.0:
                    hlines.append((min(cur[0], p[0]), max(cur[0], p[0]), p[1]))
                cur = p
    return texts, hlines, vlines


def find_tab_staves(hlines):
    ys = sorted(h[2] for h in hlines)
    ys2 = []
    for y in ys:
        if not ys2 or abs(y - ys2[-1]) >= 0.3:
            ys2.append(y)
    clusters, cur = [], []
    for y in ys2:
        if cur and y - cur[-1] < 9.0:
            cur.append(y)
        else:
            if cur:
                clusters.append(cur)
            cur = [y]
    if cur:
        clusters.append(cur)
    out = []
    for c in clusters:
        if len(c) >= 6:
            six = c[:6]
            if all(4.0 < b - a < 12.0 for a, b in zip(six, six[1:])):
                out.append(six)
    return out


def find_barlines(vlines, tablines):
    t0, t1 = tablines[0], tablines[-1]
    sys_h = t1 - t0
    xs = [x for (x, y0, y1) in vlines
          if (y1 - y0) >= sys_h * BAR_FRAC and y0 <= t0 + 3 and y1 >= t1 - 3]
    xs.sort()
    out = []
    for x in xs:
        if not out or abs(x - out[-1]) >= 2.0:
            out.append(x)
    return out


def advance_em(c):
    if c.isdigit():
        return 0.556
    if c == "-":
        return 0.333
    return 0.5


def group_events(texts, tablines):
    items = []
    for (px, py, size, t) in texts:
        dx = 0.0
        for tok in t.split():
            tx = px + dx
            dx += sum(advance_em(ch) for ch in tok) * size + 0.278 * size
            try:
                val = int(tok)
            except ValueError:
                continue
            if abs(val) <= 24:
                best, best_d = 0, float("inf")
                for i, ly in enumerate(tablines):
                    d = abs(py - ly)
                    if d < best_d:
                        best_d, best = d, i
                if best_d <= TOL_LINE:
                    items.append((best, val, tx))
    items.sort(key=lambda a: a[2])
    clean = []
    for it in items:
        if not any(it[0] == c[0] and it[1] == c[1] and abs(it[2] - c[2]) < 1.0
                   for c in clean):
            clean.append(it)
    cols = []
    for s, v, cx in clean:
        if cols and abs(cols[-1][0] - cx) < TOL_COL and \
                not any(ps == s for ps, _ in cols[-1][1]):
            cols[-1][1].append((s, v))
        else:
            cols.append((cx, [(s, v)]))
    return [(cx, sorted(ns)) for cx, ns in cols]


def page_contents(data: bytes, page: int = 0):
    """Return the decoded content stream of one page (0-based).

    Streams are located by scanning for `N 0 obj` headers, so this needs no
    PDF library: it mirrors what lopdf hands `extract.rs` (already inflated).
    """
    import re

    objs = {}
    for m in re.finditer(rb"(\d+) 0 obj\s*", data):
        num = int(m.group(1))
        head = data[m.end():m.end() + 200]
        if b"stream" not in head:
            objs[num] = (head, b"")
            continue
        dict_end = data.find(b"stream", m.end())
        dict_src = data[m.end():dict_end]
        start = dict_end + len(b"stream")
        while data[start:start + 1] in (b"\r", b"\n"):
            start += 1
        end = data.find(b"endstream", start)
        objs[num] = (dict_src, data[start:end].rstrip(b"\r\n"))
    page_objs = sorted(n for n, (d, _) in objs.items()
                       if b"/Type /Page" in d and b"/Type /Pages" not in d)
    d, _ = objs[page_objs[page]]
    cref = int(re.search(rb"/Contents (\d+) 0 R", d).group(1))
    dict_src, raw = objs[cref]
    return zlib.decompress(raw) if b"FlateDecode" in dict_src else raw


def n_pages(data: bytes) -> int:
    import re
    return len([1 for m in re.finditer(rb"/Type /Page[^s]", data)])


def extract_rust_port(data: bytes, measure_beats: float = 3.0):
    measures = []
    tabstaves_total = 0
    for pno in range(n_pages(data)):
        texts, hlines, vlines = walk_content(page_contents(data, pno))
        tabstaves = find_tab_staves(hlines)
        tabstaves_total += len(tabstaves)
        measures.extend(_measures_from_page(texts, hlines, vlines, tabstaves,
                                            measure_beats))
    return measures, {"tab_staves": tabstaves_total}


def _measures_from_page(texts, hlines, vlines, tabstaves, measure_beats):
    measures = []
    for tablines in tabstaves:
        barlines = find_barlines(vlines, tablines)
        if len(barlines) < 2:
            continue
        events = group_events(texts, tablines)
        for bs, be in zip(barlines, barlines[1:]):
            seg = [(cx, ns) for cx, ns in events if bs - 6 <= cx <= be + 6]
            if not seg:
                continue
            seg.sort(key=lambda a: a[0])
            gaps = []
            for j in range(len(seg)):
                nx = seg[j + 1][0] if j + 1 < len(seg) else be
                gaps.append(max(1.0, nx - seg[j][0]))
            tot = sum(gaps) or 1.0
            t = 0.0
            evs = []
            for j, (_, notes) in enumerate(seg):
                dur = gaps[j] / tot * measure_beats
                evs.append({"start": round(t, 3), "dur": round(dur, 3),
                            "notes": [{"string": s + 1, "fret": v} for s, v in notes]})
                t += dur
            measures.append(evs)
    return measures


def _python_with_pymupdf() -> str:
    """The shipped converter needs pymupdf; prefer an interpreter that has it."""
    for cand in (sys.executable, "/tmp/venv/bin/python", "python3"):
        try:
            r = subprocess.run([cand, "-c", "import pymupdf"], capture_output=True)
            if r.returncode == 0:
                return cand
        except FileNotFoundError:
            continue
    return sys.executable


def extract_python(pdf: str):
    out = os.path.join(tempfile.gettempdir(), "pdf2song_out.json")
    if os.path.exists(out):
        os.remove(out)
    r = subprocess.run([_python_with_pymupdf(),
                        os.path.join(ROOT, "tools", "pdf2song.py"), pdf, out],
                       capture_output=True, text=True)
    if r.returncode != 0 or not os.path.exists(out):
        return None, {"error": (r.stderr or r.stdout).strip().splitlines()[-1:]}
    song = json.load(open(out))
    return song, {"events": sum(len(m["events"]) for m in song["measures"])}


# ---------------------------------------------------------------------------
# Scoring
# ---------------------------------------------------------------------------
def truth_measures(gt):
    """Truth as a list of measures, each a list of onsets, each a note set."""
    out = []
    for m in gt["measures"]:
        ms = []
        for ev in m["events"]:
            ms.append(sorted((n["string"], n["fret"]) for n in ev["notes"]))
        out.append(ms)
    return out


def score(parsed, gt):
    """Score a parsed model against truth.

    The parsers differ wildly in whether they emit one measure per barline or
    merge/split measures, so two alignments are reported:

    `note_recall_aligned`   multiset (string, fret) recall over the whole piece
                            (alignment-free -- the fairest "did we read the ink")
    `note_recall_in_measure` per-measure multiset recall, measures paired by
                            index (only meaningful when the bar segmentation
                            matched; reported alongside the count)
    """
    tru = truth_measures(gt)
    t_flat = [n for meas in tru for ons in meas for n in ons]
    p_flat = [(n["string"], n["fret"]) for meas in parsed for ev in meas
              for n in ev["notes"]]
    from collections import Counter
    ct, cp = Counter(t_flat), Counter(p_flat)
    hit_all = sum(min(c, cp[k]) for k, c in ct.items())
    # per-measure, index-paired
    hit_m = 0
    for mi, meas in enumerate(tru):
        if mi >= len(parsed):
            break
        ct_i = Counter(n for ons in meas for n in ons)
        cp_i = Counter((n["string"], n["fret"]) for ev in parsed[mi]
                       for n in ev["notes"])
        hit_m += sum(min(c, cp_i[k]) for k, c in ct_i.items())
    t_notes = len(t_flat)
    ons_eq = sum(1 for mi, meas in enumerate(tru)
                 if mi < len(parsed) and len(meas) == len(parsed[mi]))
    return {
        "measures": len(parsed),
        "measures_truth": len(tru),
        "events": sum(len(m) for m in parsed),
        "events_truth": sum(len(m) for m in tru),
        "notes": len(p_flat),
        "notes_truth": t_notes,
        "measures_same_onset_count": ons_eq,
        "note_recall": (hit_all / t_notes) if t_notes else 0.0,
        "note_recall_in_measure": (hit_m / t_notes) if t_notes else 0.0,
    }


def main() -> int:
    fixtures = sys.argv[1:] or sorted(
        os.path.join(WORK, f) for f in os.listdir(WORK)
        if f.startswith("fx_") and f.endswith(".pdf"))
    gt = json.load(open(os.path.join(WORK, "gt_schubert.json")))
    rows = []
    for fx in fixtures:
        data = open(fx, "rb").read()
        name = os.path.basename(fx)
        # --- rust port
        try:
            parsed, info = extract_rust_port(data)
            r = score(parsed, gt)
            r["stage"] = "parsed" if r["measures"] else "no measures (tuning/stack)"
        except Exception as e:  # noqa: BLE001
            r = {"stage": f"error: {type(e).__name__}: {e}"}
            info = {}
        r.update({"fixture": name, "path": "rust port", **info})
        rows.append(r)
        # --- python converter
        try:
            song, pinfo = extract_python(fx)
            if song is None:
                r2 = {"stage": "error", **pinfo}
            else:
                parsed = [[{"notes": ev["notes"]} for ev in m["events"]]
                          for m in song["measures"]]
                r2 = score(parsed, gt)
                r2["stage"] = "parsed" if r2["measures"] else "no measures"
        except Exception as e:  # noqa: BLE001
            r2 = {"stage": f"error: {type(e).__name__}: {e}"}
        r2.update({"fixture": name, "path": "pdf2song.py"})
        rows.append(r2)
    print(f"truth: {len(gt['measures'])} measures, "
          f"{sum(len(e['notes']) for m in gt['measures'] for e in m['events'])} notes")
    print(f"{'path':12s} {'fixture':24s} {'stage':13s} meas  notes  "
          f"recall  in-meas  onsets_ok")
    for r in rows:
        print(f"{r['path']:12s} {r['fixture']:24s} {str(r.get('stage'))[:13]:13s} "
              f"{r.get('measures', 0):4d} {r.get('notes', 0):6d}  "
              f"{r.get('note_recall', 0) * 100:5.1f}%  "
              f"{r.get('note_recall_in_measure', 0) * 100:6.1f}%  "
              f"{r.get('measures_same_onset_count', 0):5d}")
    with open(os.path.join(WORK, "baseline_results.json"), "w") as f:
        json.dump(rows, f, indent=1)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
