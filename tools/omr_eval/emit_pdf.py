#!/usr/bin/env python3
"""A tiny PDF writer used to build *precise* tablature test fixtures.

The point of this file is control: the parsers under test only see the PDF
content stream, so a fixture must pin down exactly which operators and which
font encoding are used.

Supported output features (deliberately covering what engravers emit and what
the parsers do *not* handle):

  * staff / tab lines as **stroked** paths  (`m` `l` `S`)          -> vector_ok
  * staff / tab lines as **filled thin rectangles** (`re` `f`)      -> rect_lines
  * tablature digits with an absolute `Tm` + one `Tj` per glyph     -> typed
  * digits placed with **relative `Td`** and **`TJ` kerning arrays** -> tj_td
  * digits in a **Type3 font with an /Encoding that names glyphs
    a..j** -- i.e. real shapes on the page, no digit characters in the
    text layer                                               -> type3_nomap

Base-14 Type1 fonts (Helvetica) are used for the extractable cases, so the
file stays tiny and every PDF viewer agrees on the layout.
"""

from __future__ import annotations

import zlib

HELV = "/F1"
T3 = "/T3"

# Advance width of Helvetica digits, in em (matches the AFM: 556/1000).
DIGIT_EM = 0.556


def win_ansi(s: str) -> bytes:
    return s.encode("latin-1", "replace")


class Pdf:
    """Accumulates page content and serialises a single-font-per-page PDF."""

    def __init__(self, width: float = 595.0, height: float = 842.0):
        self.width, self.height = width, height
        self.pages: list[bytes] = []
        self._ops: list[str] = []

    # ------------------------------------------------------------ geometry --
    def line(self, x0: float, y0: float, x1: float, y1: float, w: float = 0.5) -> None:
        """A stroked segment.  `w` is the (untransformed) line width."""
        self._ops.append(f"{w:.2f} w {x0:.2f} {y0:.2f} m {x1:.2f} {y1:.2f} l S")

    def thick_line_as_rect(self, x0: float, y0: float, x1: float, y1: float,
                           w: float = 0.6) -> None:
        """A staff line drawn as a *filled rectangle* instead of a stroke.

        Many engraving programs (and every PDF printed from a vector graphics
        tool) draw hairlines this way.  A parser that only looks at `l`/`S`
        operators sees no lines at all.
        """
        y = y0
        x = min(x0, x1)
        length = abs(x1 - x0)
        self._ops.append(
            f"0 0 0 rg {x:.2f} {y - w / 2:.3f} {length:.2f} {w:.3f} re f 0 g")

    # ---------------------------------------------------------------- text --
    def text_abs(self, x: float, y: float, size: float, s: str,
                 font: str = HELV) -> None:
        """Absolute positioning via `Tm`, one `Tj` -- the happy path."""
        self._ops.append(f"BT {font} {size:.2f} Tf 1 0 0 1 {x:.2f} {y:.2f} Tm "
                         f"({_esc(s)}) Tj ET")

    def text_centered(self, x: float, y: float, size: float, s: str,
                      font: str = HELV) -> None:
        """Centre a digit string on x, so the token box matches the engraving."""
        w = len(s) * DIGIT_EM * size
        self.text_abs(x - w / 2.0, y, size, s, font)

    def text_tj_kerned(self, x: float, y: float, size: float, items: list[str],
                       gap_pts: float, font: str = HELV) -> None:
        """One text run holding several tokens, positioned by `TJ` kerning.

        Sibelius/Finale emit runs like this.  The offsets live in the numeric
        elements of the array; a parser that concatenates the strings and
        estimates advances from nominal glyph widths loses the true x.
        """
        parts = []
        for i, tok in enumerate(items):
            if i:
                # negative number = move right, expressed in 1/1000 text space
                parts.append(f"{-gap_pts / size * 1000.0:.1f}")
            parts.append(f"({_esc(tok)})")
        self._ops.append(f"BT {font} {size:.2f} Tf 1 0 0 1 {x:.2f} {y:.2f} Tm "
                         f"[{''.join(parts)}] TJ ET")

    def text_run_at(self, placements: list[tuple[float, float, str]],
                    size: float, font: str = HELV) -> None:
        """Emit a list of absolute-positioned glyphs as ONE `TJ` array inside one
        `BT`/`ET`, using pair kerning to jump between them.

        Real engravers do this: a system's fret numbers often arrive as a
        handful of text runs, not one run per digit.  `placements` are
        (x, y, text) with y shared by the run (the caller groups by y).
        """
        if not placements:
            return
        x0, y0, _ = placements[0]
        parts: list[str] = []
        cur_x = x0
        for (x, _y, tok) in placements:
            gap = (x - cur_x) / size * 1000.0
            if abs(gap) > 1e-6:
                parts.append(f"{-gap:.2f}")
            parts.append(f"({_esc(tok)})")
            cur_x = x + len(tok) * DIGIT_EM * size
        self._ops.append(f"BT {font} {size:.2f} Tf 1 0 0 1 {x0:.2f} {y0:.2f} Tm "
                         f"[{''.join(parts)}] TJ ET")

    def text_td_relative(self, x: float, y: float, size: float,
                         placements: list[tuple[float, float, str]],
                         font: str = HELV) -> None:
        """Advance with `Td` instead of a fresh `Tm` for every glyph."""
        ops = [f"BT {font} {size:.2f} Tf 1 0 0 1 {x:.2f} {y:.2f} Tm"]
        cur = (x, y)
        for (tx, ty, tok) in placements:
            dx, dy = tx - cur[0], ty - cur[1]
            ops.append(f"{dx:.2f} {dy:.2f} Td ({_esc(tok)}) Tj")
            cur = (tx, ty)
        ops.append("ET")
        self._ops.append(" ".join(ops))

    # ---------------------------------------------------------------- pages --
    def new_page(self) -> None:
        if self._ops:
            self.pages.append(("\n".join(self._ops)).encode("latin-1"))
        self._ops = []

    # ------------------------------------------------------------ serialise --
    def save(self, path: str) -> None:
        self.new_page()
        objs: list[bytes] = []

        def add(b: bytes) -> int:
            objs.append(b)
            return len(objs)  # 1-based object number

        # 1: Catalog, 2: Pages -- filled after the page objects are known.
        objs = [b"", b""]
        font_helv = add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica "
                        b"/Encoding /WinAnsiEncoding >>")
        # Type3 glyph programs must be indirect objects (MuPDF rejects the
        # inline form as "invalid key in dict").
        cp_ids = [add(_charproc(d)) for d in "0123456789"]
        font_t3 = add(_type3_font_dict(cp_ids))

        page_ids = []
        for content in self.pages:
            comp = zlib.compress(content)
            cid = add(b"<< /Length %d /Filter /FlateDecode >>\nstream\n" % len(comp)
                      + comp + b"\nendstream")
            pid = add(
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 %.2f %.2f] "
                b"/Resources << /Font << /F1 %d 0 R /T3 %d 0 R >> >> "
                b"/Contents %d 0 R >>"
                % (self.width, self.height, font_helv, font_t3, cid))
            page_ids.append(pid)

        objs[0] = (b"<< /Type /Catalog /Pages 2 0 R >>")
        kids = b" ".join(b"%d 0 R" % p for p in page_ids)
        objs[1] = (b"<< /Type /Pages /Count %d /Kids [%s] >>"
                   % (len(page_ids), kids))

        out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
        offsets = []
        for i, body in enumerate(objs, start=1):
            offsets.append(len(out))
            out += b"%d 0 obj\n" % i + body + b"\nendobj\n"
        xref = len(out)
        n = len(objs) + 1
        out += b"xref\n0 %d\n" % n
        out += b"0000000000 65535 f \n"
        for off in offsets:
            out += b"%010d 00000 n \n" % off
        out += (b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n"
                % (n, xref))
        with open(path, "wb") as f:
            f.write(bytes(out))


# ------------------------------------------------------- Type3 digit font ---
# Codes 1..10 draw the shapes of '0'..'9' from two-segment strokes.  The
# /Encoding names them /a../j, so a text extractor recovers "abc" instead of
# "012": this is exactly the class of failure the README describes for
# Sibelius output (shapes present, no digit characters in the text layer),
# and it is the strongest argument *for* a raster fallback.
_GLYPH_STROKES = {
    # (list of segments, in a 0..1000 em box scaled to 0.556 em wide)
    "0": [[(1, 0), (1, 7), (5, 7), (5, 0), (1, 0)]],
    "1": [[(3, 7), (3, 0)]],
    "2": [[(1, 7), (5, 7), (5, 4), (1, 4), (1, 0), (5, 0)]],
    "3": [[(1, 7), (5, 7), (5, 0), (1, 0)], [(5, 4), (1, 4)]],
    "4": [[(1, 7), (1, 4), (5, 4)], [(4, 7), (4, 0)]],
    "5": [[(5, 7), (1, 7), (1, 4), (5, 4), (5, 0), (1, 0)]],
    "6": [[(5, 7), (1, 7), (1, 0), (5, 0), (5, 4), (1, 4)]],
    "7": [[(1, 7), (5, 7), (3, 0)]],
    "8": [[(1, 0), (1, 7), (5, 7), (5, 0), (1, 0)], [(1, 4), (5, 4)]],
    "9": [[(5, 4), (1, 4), (1, 7), (5, 7), (5, 0), (1, 0)]],
}
_NAMES = list("abcdefghij")


def _charproc(digit: str) -> bytes:
    body = []
    for poly in _GLYPH_STROKES[digit]:
        (x0, y0), *rest = poly
        body.append(f"{x0 * 100} {y0 * 90} m")
        for (x, y) in rest:
            body.append(f"{x * 100} {y * 90} l")
        body.append("S")
    ops = "0 0 0 RG 60 w " + " ".join(body)
    return (b"<< /Length %d >>\nstream\n" % len(ops) + ops.encode() + b"\nendstream")


def _type3_font_dict(cp_ids: list[int]) -> bytes:
    cp = b" ".join(b"/%s %d 0 R" % (n.encode(), i)
                   for n, i in zip(_NAMES, cp_ids))
    enc = b" ".join(b"/%s" % n.encode() for n in _NAMES)
    widths = b" ".join(b"556" for _ in _NAMES)
    return (b"<< /Type /Font /Subtype /Type3 /FontBBox [0 0 556 700] "
            b"/FontMatrix [0.001 0 0 0.001 0 0] /Encoding << /Type /Encoding "
            b"/Differences [1 %s] >> /FirstChar 1 /LastChar 10 "
            b"/Widths [%s] /CharProcs << %s >> "
            b"/Resources << >> >>" % (enc, widths, cp))


def _esc(s: str) -> str:
    return s.replace("\\", r"\\").replace("(", r"\(").replace(")", r"\)")
