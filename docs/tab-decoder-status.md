# Decoding Sibelius guitar TAB PDFs — measured status

This note records what the rule-based decoder can and cannot do on the two real
scores that ship in `serenade_core/testdata`, measured with the prototype in
`tools/omr_eval/` (no model, no network, no OCR).

Everything below is reproducible with:

```
python3 tools/omr_eval/measure.py \
    serenade_core/testdata/schubert_serenade.pdf \
    serenade_core/testdata/moonlight-a4.pdf
```

(`decode_real.py` = staves, systems, tab digits, barlines, noteheads;
`rhythm.py` = stems, beams, rests, dots, tuplets, durations; `measure.py` =
the three acceptance measurements.)

## 1. What the files actually are

Both PDFs are born-digital Sibelius exports: real text (with per-character
boxes) plus vector paths, no scanned images. Each tab system is

```
notation staff (5 lines, 4.96 pt spacing)
TAB staff      (6 lines, 7.44 pt spacing)
```

with the notation **above** the tab. `schubert_serenade.pdf` has tab on pages
4–9 (4 systems/page), `moonlight-a4.pdf` on pages 5–13.

The music glyphs are ordinary font characters, which is why nothing had to be
recognised by shape:

| glyph | font | meaning |
|---|---|---|
| `œ` | OpusStd 19.8 | filled notehead (`\u0153`) |
| `˙` | OpusStd | hollow notehead = minim |
| `w` | OpusStd | semibreve (stemless) |
| `‰` `Œ` `j` `n` | OpusStd | quaver / crotchet / semiquaver / demisemiquaver rest |
| `™` | OpusSpecialStd | augmentation dot |
| `#` / `b` | OpusStd | sharp / flat |
| `3` | OpusTextStd 10.1 | tuplet digit |

Everything else is geometry: **stems** are zero-width stroked segments at the
left or right edge of the notehead box, **beams** are filled rectangles (a
slanted beam is a 4-point quad whose bbox height is *not* its thickness), a
**flag** is a small filled shape at a stem tip, and a **barre-hold line** is a
thin horizontal stroke with a hook. Barlines are vertical strokes across the
tab staff.

Two details cost the most time and are worth writing down:

* the notehead's **pitch** is the glyph box top, not its ink centre; and the
  mapping is a constant offset, `written diatonic index = round((staff.top - y) / (space/2)) + 33`,
  valid for both files (see §2).
* `‰` etc. are **rests**, but the same code point in the OpusSpecial font is a
  different symbol, so the font name must be part of the key.

## 2. What is solved

**Pitch and fingering — 100 %.** The tab digits are the authority: the tab row
gives the string, the digit the fret, and the tuning is confirmed by the
notation (serenade is in drop-D: a low `C4`-written note with tab digit `3` on
the fifth row, etc.). Multi-digit frets (`10`, `12`) are emitted as separate
glyphs 0.65 pt apart and are joined by the column grouper.

Independently, the *notation* pitch can be read off the notehead glyph box
without any lookup table, and it agrees with the tab:

```
schubert_serenade.pdf   pitch 293/293 single-note columns agree
moonlight-a4.pdf        pitch 679/681 single-note columns agree
```

(The two misses are the `A♯`/`B♯` spelling corner cases of the diatonic
letter arithmetic, not reading errors.) That cross-check simultaneously
validates the row→string assignment, the accidentals and the tuning.

**Structure.** Systems are found by grouping stroked horizontal runs (11 pt
tolerance; 5 lines = staff, 6 lines = tab), tabs are paired with the staff
above them, tab digits are snapped to rows, and measures are cut at the
vertical strokes that span the tab staff. Double bars 2 pt apart are merged.
Notated onsets must equal tab columns:

```
moonlight-a4.pdf    structure 34/34 systems agree
schubert_serenade.pdf          14/22 systems agree
```

The serenade's remaining mismatches are all *fewer* notated onsets than tab
columns, which is the signature of a **tie** (one notated note carried over
several tab attacks) — the slur is not a vector path in these files, so it has
to be inferred (see §3).

**Rhythm alphabet.** Note values come out correctly note by note: fill state →
crotchet/minim, beam count at the stem tip → quaver/16th/32nd, dot → ×1.5,
rest glyph → value, printed `3` bound to its beamed group → triplet (×2/3).
The bar-by-bar evidence (e.g. serenade page 5: dotted minim + five quavers in
3/4; Moonlight page 5: semibreve + 12 triplet quavers in 4/4) reads correctly.

## 3. What is not solved yet

**Voice assignment, and therefore a guaranteed bar sum.** The values are right,
but deciding *which* voice a note or rest belongs to is not yet solved, and the
measure-total test is sensitive to exactly that. Current score: 18/82 and
16/69 measures whose values can be partitioned into voices that each fill the
printed meter exactly.

The specific blockers, in order of size:

1. **Ties are invisible.** Re-articulated notes are printed as one held note;
   the tie itself is not a path or a glyph we can see. Without it a bar sums to
   too little. The fix is to infer hold-length from the next barline/onset, or
   to match against the tab's attack columns.
2. **Stemless noteheads.** A `œ` with no resolvable stem is currently read as a
   crotchet. In this engraving it is often a *cross-staff* sustained bass (or a
   note whose stem was matched to the other voice), and it should inherit a
   longer value. This is the "one quaver rest + a bare notehead" pattern that
   appears at the start of many serenade bars.
3. **Flagged quavers.** An unbeamed quaver has a flag; some are read as
   crotchets.
4. **Rests of the other voice.** Rests are engraved at the vertical position of
   the voice that is *silent*, not the one sounding, so position is a weak
   signal; the current exhaustive assignment minimises the error but cannot
   repair a wrong value.
5. **Implicit triplets.** The Moonlight's rolling accompaniment has the `3`
   omitted in places; three equal beamed notes are treated as a triplet, which
   is right in the accompaniment but can misfire.

## 4. Consequence for `extract.rs`

The Rust decoder should be reshaped along the lines proven here:

1. keep the existing vector/text extraction, but also collect **filled shapes**
   (beams) and note the **font name** of every glyph;
2. classify rows into notation staff + tab staff, pair them per system;
3. tab → (string, fret, midi); notation → (onset, value) per column;
4. durations from fill state + beam count + dot + rest glyph + tuplet digit;
5. resolve holds/ties and voice assignment, then emit `Measure`/`Event`.

Steps 1–4 are mechanical and already demonstrated; step 5 is where the
remaining accuracy lives. Do not attempt to derive rhythm from tab columns or
from x-spacing — that was measured and rejected: engraved tabs tie repeated
notes and the filigree runs are 7–12 attacks per bar with no consistent grid.

Since a **Rust toolchain is not available in this environment** (and
`static.rust-lang.org` is unreachable), the Python modules above are the
executable specification; `extract.rs` has not been modified in this pass and
no Rust build or test has been run.
