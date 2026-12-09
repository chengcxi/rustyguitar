# Decoding Sibelius guitar TAB PDFs — measured status

Rule-based decoding of the two real scores in `serenade_core/testdata`, with no
model, no OCR and no network. Reproduce everything below with:

```
python3 tools/omr_eval/measure.py serenade_core/testdata/schubert_serenade.pdf \
                                  serenade_core/testdata/moonlight-a4.pdf
python3 tools/omr_eval/solve.py   serenade_core/testdata/schubert_serenade.pdf \
                                  serenade_core/testdata/moonlight-a4.pdf
```

Modules: `decode_real.py` (staves, systems, tab digits, barlines, noteheads,
pitch), `rhythm.py` (stems, beams, rests, dots, tuplets → values), `solve.py`
(meter-constrained solver), `measure.py` (acceptance measurements), `diag.py`
(renders a system with the reading printed over it), `profile.py` (failure
listing).

## 1. The files

Born-digital Sibelius exports: real text with per-character boxes plus vector
paths. Every tab system is a 5-line notation staff (4.96 pt line gap) directly
above a 6-line tab staff (7.44 pt). The music is drawn with *font glyphs*, so
almost nothing needs shape recognition:

| glyph | font | meaning |
|---|---|---|
| `œ` | OpusStd | filled notehead |
| `˙` | OpusStd | hollow notehead (minim with a stem, semibreve without) |
| `‰` `Œ` `j` `n` | OpusStd | quaver / crotchet / 16th / 32nd rest |
| `™` | OpusSpecialStd | augmentation dot |
| `#` / `b` | OpusStd | sharp / flat |
| `3` | OpusTextStd | tuplet digit |

Geometry supplies the rest: **stems** are zero-width stroked segments at a
notehead's box edge, **beams** are filled rectangles (a slanted beam is a
4-point quad — its bbox height is *not* its thickness), **tie/slur curves and
flags are not in the file at all** (page 5 of the serenade contains exactly
306 strokes, 192 rects and 5 quads: no curve operators).

Two traps that cost the most time:

* a notehead's pitch is its glyph **box top**, with the constant calibration
  `diatonic index = round((staff.top − y)/(space/2)) + 33` (valid in both files);
* the rhythmic position of a note is its **stem**, not the notehead — displaced
  seconds otherwise fall out of their beam group and break tuplets.

## 2. What is exact

**Pitch, string and fret — 100 %.** Tab digits are the authority (row = string,
digit = fret, tuning confirmed by the notation: the serenade is in drop-D). The
notation staff independently confirms it:

```
serenade   293/293 single-note columns agree
moonlight  679/681   (the two misses are A♯/B♯ spelling corners of the
                      diatonic arithmetic, not reading errors)
```

**Structure — 100 % on the Moonlight.** Notated onsets equal tab columns in
34/34 systems. The serenade is 13/22 with every mismatch *fewer* notated
onsets than tab columns, i.e. a tie.

**Note values, note by note.** Fill state, beam count at the stem tip, dots,
rest glyphs and printed `3`s bound to their beam group all read correctly, e.g.
serenade page 5: dotted minim + five quavers per 3/4 bar; Moonlight page 5:
semibreve + 12 eighth-triplets per 4/4 bar.

## 3. What is not exact yet

Bars whose note values fill the printed meter:

| | chords alone | chords + rests | after the meter solver |
|---|---|---|---|
| serenade | 5 / 82 | 26 / 82 | 52 / 82 |
| moonlight | 29 / 69 | 38 / 69 | 45 / 69 |

`solve.py` searches, per bar, the readings the ink *permits* (an unbeamed filled
note may be a crotchet, or a quaver whose flag is not in the file; a hollow note
may be a minim, dotted minim or semibreve) for the cheapest assignment in which
every voice fills the bar. It never drops or invents an onset.

### The worked counter-example

Serenade, page 4, bar 1 is fully readable and correct:

```
upper voice:  quaver rest + 5 beamed quavers      = 3 beats
lower voice:  dotted minim                         = 3 beats
```

Bar 2 of the same system is not, and the reason is structural rather than a
threshold. Reading the printed page: the upper voice is

```
1/8 rest, D4 1/8, then (A4 1/8 A4 1/8 A4 1/8 | A4 1/8 A4 1/8 - 1/8)
```

where every A4 keeps its notehead *unbeamed*; the beams continue only as the
vertical stems of the accompaniment below the staff. The A4s are therefore
indistinguishable, in the vector data and in the rendered page alike, from
crotchets — the engraving draws their beams as the accompaniment's stems. Our
decoder reads them as crotchets, which is what they look like, and the bar then
cannot add up.

The remaining causes, in order:

1. **Beams that coincide with the other voice's stems** (above). Fixing this
   needs the *inside* of the bar to be reconciled against the tab's attacks:
   the tab prints a new attack at each A4, and the meter says the run is 1/8s.
2. **Stemless heads changing columns.** A semibreve at a bar's start keeps
   borrowing a neighbour's stem (Moonlight `2.0` semibreves that should be
   whole-bar `4.0`), which puts it in the wrong voice.
3. **Ties** on re-articulated tab notes (serenade onset counts 22→20, 24→23).
4. **Implicit triplets** (a `3` omitted) — right in the accompaniment, can
   misfire elsewhere.

Nothing in this list is a matter of tuning a threshold: each one needs the
tab attack columns and the printed meter used as *constraints inside* the bar,
which is the next piece of work (see §5).

## 4. Why `extract.rs` is untouched

The Rust port was explicitly gated on the Python decoder being 100 % accurate
and deterministic. It is exact on pitch/fingering and on the Moonlight's
structure, but §3 shows it is not exact on rhythm, so porting now would bake a
known-broken rhythm model into the app. Also note that **no Rust toolchain is
available in this environment** (`static.rust-lang.org` unreachable), so a port
could not be compiled or tested here either.

## 5. Where the remaining accuracy has to come from

Two honest options, in order of expected value:

1. **Per-bar reconciliation against the tab.** The tab's attacks are exact; a
   bar's notated values must add up to the meter *and* cover exactly those
   attacks. Using the attacks as extra constraints (rather than as a rhythm
   source) pins the missing rests and the ties without guessing.
2. **A tiny learned tie/flag detector** on the rendered page, if the vector
   data really does not contain them — trained and validated locally, never
   sent anywhere.

Steps that are already proven and can be ported to `extract.rs` as soon as the
gate is met: glyph-text extraction with font names, staff/tab row
classification and pairing, tab digit → (string, fret, midi), notehead box-top
pitch, stems/beams/dots/rests/tuplets → values.
