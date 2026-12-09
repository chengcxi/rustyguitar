#!/usr/bin/env python3
"""Render ground truth -> tablature PDF fixtures with controlled features.

Every fixture carries the *same* music (the embedded Schubert example, whose
exact note model is recovered by `gt_from_data.py`), so a parser can be scored
against truth rather than against another parser.  Only the way the PDF is
written changes between fixtures:

  typed_vector   staff above tab, every line a stroked `m`/`l`/`S` path, and
                 each fret digit an absolute `Tm` + `Tj`       (best case)
  typed_tj_td    the same, but digits are placed with `Td` relative advances
                 and multi-digit frets arrive as `TJ` kerning runs
  wide_spacing   the same, but with 11pt tab line spacing (> 10pt, outside the
                 hard-coded clustering band in both parsers)
  rectlines      staff geometry drawn as **filled rectangles** (`re`/`f`)
                 instead of strokes -- what many vector exporters emit
  type3_nomap    digits drawn by a Type3 font whose /Encoding is a..j, so the
                 text layer holds no digit characters at all  (ink, no text)
  scan_raster    the typed page rasterised to a JPEG placed on the page: a
                 real scan (an image, no text layer, no vector lines)
  notation_only  a 5-line staff with no tab staff (the "skip this page" path)

Usage:  python3 tools/omr_eval/gen_fixtures.py [outdir]
"""

from __future__ import annotations

import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from emit_pdf import Pdf, DIGIT_EM  # noqa: E402

W, H = 595.0, 842.0          # A4 portrait, PDF points, y-up
LEFT, RIGHT = 55.0, 540.0
SYSTEM_TOP = 790.0           # top line of the first system's staff
STAFF_GAP = 7.0              # standard-staff line spacing
TAB_GAP = 7.5                # tab line spacing (typical engraving)
STAFF_TO_TAB = 48.0          # clear space between staff and tab staffs
FRET_SIZE = 7.0
MEASURES_PER_SYSTEM = 4
SYSTEMS_PER_PAGE = 2
MEASURE_BEATS = 3.0          # the example is in 3/4

TAB_GAP_OVERRIDE = None      # used by the wide_spacing fixture


# --------------------------------------------------------------- geometry ---
def tab_gap() -> float:
    return TAB_GAP_OVERRIDE or TAB_GAP


def staff_lines(system_top: float) -> list[float]:
    """Five staff lines, bottom line first, below `system_top`."""
    return [system_top - i * STAFF_GAP for i in (4, 3, 2, 1, 0)][::-1]


def tab_lines(system_top: float) -> list[float]:
    """Six tab lines, string 1 (high e) first, below the staff group."""
    top = system_top - STAFF_GAP * 4 - STAFF_TO_TAB
    return [top - i * tab_gap() for i in range(6)]


def system_height() -> float:
    return STAFF_GAP * 4 + STAFF_TO_TAB + tab_gap() * 5


def draw_lines(p: Pdf, ys: list[float], *, rect: bool, width: float = 0.5) -> None:
    for y in ys:
        if rect:
            p.thick_line_as_rect(LEFT, y, RIGHT, y, w=width)
        else:
            p.line(LEFT, y, RIGHT, y, w=width)


def draw_geometry(p: Pdf, system_top: float, *, rect: bool,
                  tab_only: bool = False) -> tuple[list[float], list[float]]:
    """Draw one system.  Returns (tab lines, barline xs)."""
    tab = tab_lines(system_top)
    if not tab_only:
        draw_lines(p, staff_lines(system_top), rect=rect)
    draw_lines(p, tab, rect=rect)
    mw = (RIGHT - LEFT) / MEASURES_PER_SYSTEM
    xs = [LEFT + k * mw for k in range(MEASURES_PER_SYSTEM + 1)]
    for x in xs:
        if rect:
            p.thick_line_as_rect(x, tab[-1], x, tab[0], w=0.8)
        else:
            p.line(x, tab[-1], x, tab[0], w=0.8)
    return tab, xs


MIN_ONSET_GAP = 11.0   # points; both parsers group notes nearer than 6pt


def onset_xs(events: list[dict], mx0: float) -> list[float]:
    """Place each onset inside its measure box, left to right.

    Spacing follows the printed rhythm (onset / measure length), but is never
    tighter than MIN_ONSET_GAP: engravers leave far more than 6pt between
    different attacks, and anything closer would be ambiguous ink.
    """
    mw = (RIGHT - LEFT) / MEASURES_PER_SYSTEM
    lo, hi = 0.10, 0.92
    out: list[float] = []
    for ev in events:
        frac = min(ev.get("start", 0.0) / MEASURE_BEATS, 0.999)
        x = mx0 + mw * (lo + (hi - lo) * frac)
        if out and x - out[-1] < MIN_ONSET_GAP:
            x = out[-1] + MIN_ONSET_GAP
        out.append(min(x, mx0 + mw - 6.0))
    return out


# ----------------------------------------------------------------- render ---
def collect_runs(events: list[dict], xs: list[float], tab: list[float],
                 size: float) -> dict[int, list[tuple[float, float, str]]]:
    """Group one measure's digits into ONE run per string line.

    This mirrors how engravers actually emit tablature: a system is a few text
    runs (one per string), each holding every fret number on that line with
    kerning offsets between them.  It is the case where a text-layer decoder
    has to synthesise x positions instead of reading them.
    """
    runs: dict[int, list] = {}
    for ev, x in zip(events, xs):
        for n in ev["notes"]:
            row = n["string"] - 1
            txt = str(n["fret"])
            w = len(txt) * DIGIT_EM * size
            runs.setdefault(row, []).append(
                (x - w / 2.0, tab[row] - size * 0.35, txt))
    return runs


def render(song: dict, out: str, *, mode: str) -> dict:
    p = Pdf(W, H)
    rect = (mode == "rectlines")
    measures = song["measures"]
    layout = []
    sys_i = 0
    idx = 0
    while idx < len(measures):
        if sys_i and sys_i % SYSTEMS_PER_PAGE == 0:
            p.new_page()
        row = sys_i % SYSTEMS_PER_PAGE
        system_top = SYSTEM_TOP - row * system_height() * 1.5
        tab, bars = draw_geometry(p, system_top, rect=rect)
        mw = (RIGHT - LEFT) / MEASURES_PER_SYSTEM
        chunk = measures[idx: idx + MEASURES_PER_SYSTEM]
        syslayout = {"tab": tab, "bars": bars, "measures": []}
        for j, m in enumerate(chunk):
            mx0 = LEFT + j * mw
            xs = onset_xs(m["events"], mx0)
            if mode == "runs_per_string":
                for row, run in collect_runs(m["events"], xs, tab,
                                             FRET_SIZE).items():
                    p.text_run_at(sorted(run), FRET_SIZE)
                continue
            m_layout = {"num": m["num"], "events": []}
            for ev, x in zip(m["events"], xs):
                placed = []
                for n in ev["notes"]:
                    y = tab[n["string"] - 1] - FRET_SIZE * 0.35
                    text = str(n["fret"])
                    if mode == "type3_nomap":
                        codes = bytes([1 + int(c) for c in text]).decode("latin-1")
                        p.text_centered(x, y, FRET_SIZE, codes, font="/T3")
                    elif mode == "typed_tj_td":
                        w = len(text) * DIGIT_EM * FRET_SIZE
                        if len(text) > 1:
                            p.text_tj_kerned(x - w / 2, y, FRET_SIZE,
                                             list(text), gap_pts=0.0)
                        else:
                            p.text_abs(x - w / 2, y, FRET_SIZE, text)
                    else:
                        p.text_centered(x, y, FRET_SIZE, text)
                    placed.append({"string": n["string"], "fret": n["fret"],
                                   "x": x, "y": tab[n["string"] - 1]})
                m_layout["events"].append({"placed": placed})
            syslayout["measures"].append(m_layout)
        layout.append(syslayout)
        idx += MEASURES_PER_SYSTEM
        sys_i += 1
    p.save(out)
    return {"pdf": out, "mode": mode, "layout": layout}


def render_notation_only(out: str) -> None:
    p = Pdf(W, H)
    ys = staff_lines(SYSTEM_TOP)
    draw_lines(p, ys, rect=False)
    for k in range(5):
        x = LEFT + k * (RIGHT - LEFT) / 4
        p.line(x, ys[0], x, ys[-1], w=0.8)
    # digits that look like fret numbers but are not on a tab staff
    for i, ch in enumerate("0123456789"):
        p.text_abs(LEFT + 40 + i * 22, ys[2] + 3, 9, ch)
    p.save(out)


def rasterise(src_pdf: str, out_pdf: str, dpi: int = 150) -> None:
    import pymupdf

    src = pymupdf.open(src_pdf)
    dst = pymupdf.open()
    for pg in src:
        pm = pg.get_pixmap(dpi=dpi)
        new = dst.new_page(width=pg.rect.width, height=pg.rect.height)
        new.insert_image(new.rect, stream=pm.tobytes("jpeg", jpg_quality=78))
    dst.save(out_pdf)
    src.close()
    dst.close()


def main() -> int:
    outdir = sys.argv[1] if len(sys.argv) > 1 else "work/omr_eval"
    os.makedirs(outdir, exist_ok=True)
    song = json.load(open(os.path.join(outdir, "gt_schubert.json")))
    written = {}

    for mode, name in [("typed_vector", "fx_typed_vector.pdf"),
                       ("typed_tj_td", "fx_typed_tj_td.pdf"),
                       ("runs_per_string", "fx_runs_per_string.pdf"),
                       ("rectlines", "fx_rectlines.pdf"),
                       ("type3_nomap", "fx_type3_nomap.pdf")]:
        path = os.path.join(outdir, name)
        render(song, path, mode=mode)
        written[mode] = path

    # wide tab-line spacing: same music, geometry outside the 10pt band
    global TAB_GAP_OVERRIDE
    TAB_GAP_OVERRIDE = 11.0
    path = os.path.join(outdir, "fx_wide_spacing.pdf")
    render(song, path, mode="typed_vector")
    written["wide_spacing"] = path
    TAB_GAP_OVERRIDE = None

    path = os.path.join(outdir, "fx_scan_raster.pdf")
    rasterise(written["typed_vector"], path)
    written["scan_raster"] = path

    path = os.path.join(outdir, "fx_notation_only.pdf")
    render_notation_only(path)
    written["notation_only"] = path

    for k, v in written.items():
        print(f"wrote {k:14s} {v} ({os.path.getsize(v) / 1024:.0f} KiB)")
    with open(os.path.join(outdir, "fixtures.json"), "w") as f:
        json.dump(written, f, indent=1)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
