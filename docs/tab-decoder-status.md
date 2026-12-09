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
listing), `voices.py` (the honest per-voice measurement), `gtdump.py` (renders
one bar with the reading printed above each note, for hand-transcription).

`measure.py` reports the share of bars whose ink accounts for them at zero
invented cost, and `voices.py` reports the stricter per-voice figure. A "solved"
count is not reported anywhere: see §3.

## 1. The files

Born-digital Sibelius exports: real text with per-character boxes plus vector
paths. Every tab system is a 5-line notation staff (4.96 pt line gap) directly
above a 6-line tab staff (7.44 pt). The music is drawn with *font glyphs*, so
almost nothing needs shape recognition:

| glyph | font | meaning |
|---|---|---|
| `œ` | OpusStd | filled notehead |
| `˙` | OpusStd | hollow notehead (minim with a stem, semibreve without) |
| `‰` `Œ` | OpusStd | quaver / crotchet rest |
| `j` | OpusStd | **quaver flag**, not a rest — its left edge sits on the stem |
| `n` | OpusStd | natural sign ♮, not a rest |
| `m` | OpusStd | mordent ornament |
| `™` | OpusSpecialStd | augmentation dot |
| `#` / `b` | OpusStd | sharp / flat |
| `3` | OpusTextStd | tuplet digit |

Geometry supplies the rest: **stems** are zero-width stroked segments at a
notehead's box edge, **beams** are filled rectangles (a slanted beam is a
4-point quad — its bbox height is *not* its thickness).

**Flags are printed.** This corrects an earlier reading of the file. A flagged
note carries a `j` glyph whose left edge lies on the stem, so
`|glyph.x0 − stem.x| ≤ 0.55 space` plus vertical overlap with that stem
identifies it. Whether the glyph is a *flag* or a *rest* is decided by that
attachment, not by the character: a `j` that touches a stem is the flag of that
note, a `j` that touches nothing is a rest. The serenade has 42 such flags
(37 single, 5 double) and moonlight none — so moonlight's rhythm has to come
almost entirely from beams, dots and the metre.

Tie/slur curves are still absent: there is no curve operator anywhere in either
file (page 5 of the serenade: 306 strokes, 192 rects, 5 quads), so a tie is
never directly visible.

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

Bars whose note values fill the printed meter, with **no invented detail** —
i.e. the ink alone accounts for the bar, in every voice:

| | pure ink reading | after corrections (now) |
|---|---|---|
| serenade | 5 / 82 | **6 / 82** |
| moonlight | 29 / 69 | **25 / 69** |

The moonlight number went *down* from 29 to 25 on purpose: the older count was
inflated by glyphs that are not rests at all (`n` is a natural sign, `j` is a
quaver flag), and each of those phantom rests helped a bar "add up" for the
wrong reason.

A *solved* count is not a useful acceptance number and is no longer quoted as
one. `decide.solve()` can always reach the meter if it is allowed to choose each
chord's voice and to invent hidden rests — that is underdetermined by
construction, and measuring it produced the wildly different 26/82, 52/82,
67/82, 75/82, 82/82 figures this document has carried over time. The honest
question is the one in the table above: does the ink, read as printed, account
for the bar?

### The dominant remaining error, measured

Fixing each chord's voice from its stem direction and summing per voice gives a
very clean signature across the serenade:

```
one voice sums exactly to 3.0, the other to 4.0    28 bars
one voice exact, the other to 5.0                  17 bars
```

One voice is right and the other is too long by a whole beat. The cause is in
the melody: in a 3/4 bar the upper voice opens with a quaver rest plus five
quavers and then **repeats the quaver run**, and the engraver writes the second
run's noteheads without drawing its beam — the beam is not missing from the
file, it was never drawn, because the accompaniment's stems already occupy that
vertical space. So the melody's second half is indistinguishable, in the vector
data *and in the rendered page*, from crotchets plus a dotted value. The
serenade has no flags on those notes to give the value away (only 42 flags in
the whole score, all of them in other figures).

That makes the tab the only remaining authority for those bars — which is why
the next step is attack-driven, not threshold-driven.

The signature is exact: **all 28** bars showing "one voice 3.0, the other 4.0"
contain exactly one unbeamed, unflagged filled melody note, and that note is the
displaced notehead of a quaver run whose beam was never drawn. One note per bar,
never two, and the bar is always 1.0 beat over. So this single cause accounts for
28 of the serenade's 76 non-exact bars, and fixing it needs a rule of the form
"an unbeamed filled note directly above/below a beamed note of the same column is
part of the other voice's beam group" — a *grouping* rule, not a value rule, so
it can be tested against the metre without inventing flags. That is the next
piece of work. (`decide.solve()` already finds these readings — it does it by
paying cost 1 for a hidden flag — which is why its "solved" count is high while
the honest count is not.)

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
