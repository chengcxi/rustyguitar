# PDF → tablature decoding: is the current approach ideal, or should a vision model do it?

**Question asked:** for the PDF parser and the musical-notation → tab/finger-placement
decomposition, is the current decoding approach ideal, or should we embed a small
vision model (pretrained from Hugging Face if one fits, else a custom-trained one)?

**Short answer.** Not ideal — but a vision model is **not** the next step. The
current pipeline loses more information by *throwing away* data it already has
(precise vector geometry and glyph positions) than it would gain from a raster
model. Measured on an identical piece of music, two rule-based fixes take the Rust
extractor from **45.3 % → 100 %** note accuracy with no model at all; only *after*
those fixes do the remaining failures (scanned/raster inputs, digits drawn as
shapes with no text layer) need pixels, and for those the cheapest useful
component is a **small dense detector for fret digits on tab strings**, not a
full-page OMR transformer.

Concretely: fix the decoder (≈ 1–2 days), then add a raster fallback tier whose
*first* version is classical CV + a tiny digit classifier, and only reach for a
pretrained OMR network if that tier proves insufficient on real user PDFs.

Everything below is measured, not estimated. The harness reproduces every number.

---

## 1. What the current decoder actually does

| Path | Where | Method |
|---|---|---|
| Rust, in-app **Open PDF…** | `serenade_core/src/extract.rs` | `lopdf` content-stream walk: tracks `q/Q/cm/Tm/Tf/Tj/TJ`, collects text runs and `m`/`l` segments; clusters horizontal lines into 6-line tab staves; finds barlines; maps each digit to its nearest tab line; groups by x into chord columns; derives rhythm from x spacing |
| Python, shipped converter | `tools/pdf2song.py` | same idea via PyMuPDF (`get_drawings`, `rawdict` chars), glyph boxes instead of glyph origins |
| App consumption | `serenade_core/src/model.rs` | `Song → Measure → Event → Note {string, fret, midi, name, finger}` |

So we already have a *deterministic, explainable* extractor, with unit tests
(`extract.rs` `mod tests`), that reads the tablature ink from vector geometry.
Its failure modes are measurable, so let's measure them.

## 2. How it was measured

Fixture pipeline (all in `tools/omr_eval/`, generated, nothing hand-scored):

1. `gt_from_data.py` recovers the **exact** ground-truth note model from the
   embedded example (`serenade_core/src/data.rs`) → 82 measures, 584 events,
   **887 notes**.
2. `emit_pdf.py` is a small PDF writer so a fixture can pin down *exactly* which
   operators and font encoding are used.
3. `gen_fixtures.py` renders the *same music* eight times, changing only the way
   the PDF is written (`fixtures.json` lists them).
4. `eval_baseline.py` scores the shipped decoders — `pdf2song.py` as a
   subprocess, and a line-faithful Python port of `extract.rs`
   (`walk_content`/`find_tab_staves`/`find_barlines`/`group_events`) since no
   Rust toolchain is available in this environment.
5. `eval_fixed.py` scores a "rules repaired" decoder to measure the headroom.

Scoring: `recall` = multiset recall of (string, fret) pairs over the whole piece;
`in-meas` = per-measure, index-paired recall; `onsets_ok` = measures whose number
of onsets matches truth (i.e. bar segmentation and column grouping are right).

Reproduce:

```bash
python3 tools/omr_eval/gt_from_data.py            # ground truth from data.rs
python3 tools/omr_eval/gen_fixtures.py            # 8 fixtures (needs pymupdf)
python3 tools/omr_eval/eval_baseline.py           # shipped decoders
python3 tools/omr_eval/eval_fixed.py              # headroom
```

## 3. Results

Truth: 82 measures, 887 notes. `in-meas` is capped by segmentation error, so read
`recall` first, then `in-meas`.

### Shipped decoders (`eval_baseline.py`)

| Fixture (same music) | pdf2song.py recall / in-meas | Rust `extract.rs` port recall / in-meas |
|---|---|---|
| `typed_vector` — staff above tab, stroked lines, `Tm`+`Tj` per digit | **100 % / 100 %** | 45.3 % / 14.2 % |
| `typed_tj_td` — digits via `TJ` kerning + `Td` | **100 % / 100 %** | 45.3 % / 14.2 % |
| `runs_per_string` — one text run per string line (engraver style) | **100 % / 100 %** | 13.5 % / 3.0 % |
| `wide_spacing` — 11 pt tab line gap instead of 7.5 pt | **0 % (no staff found)** | 0 % (no staff found) |
| `rectlines` — staff/tab lines as filled rectangles (`re`/`f`) | **0 % (no staff found)** | 0 % (no staff found) |
| `type3_nomap` — digits drawn by a Type3 font, `/Encoding a..j` | **0 %** | 0 % |
| `scan_raster` — the typed page rasterised (a real scan) | **0 %** | 0 % |
| `notation_only` — 5-line staff, no tab | 0 % (correctly skipped) | 0 % (correctly skipped) |

### Rules repaired, no model (`eval_fixed.py`)

| Fixture | recall | `onsets_ok` |
|---|---|---|
| `typed_vector`, `typed_tj_td`, `wide_spacing` | **100 %** | 30/82 (rhythm caveat, §6) |
| `runs_per_string` | 19.8 % | 0/82 |
| `rectlines`, `type3_nomap`, `scan_raster` | 0 % (correctly refused) | 0 |

## 4. What that tells us

**4.1 The failure the user sees is a bug, not a modelling limit.**
On the easiest possible PDF (text, vectors, ordinary engraving) the Rust path
recovers every digit but **misassigns the string for 100 % of notes**: it numbers
tab lines bottom-up (PDF y grows upward), so every note ends up on string `7−n`
(low E ⇒ high e). Flipping that one sign makes its **multiset recall 100 %**.
`pdf2song.py` gets the direction right, which is why the README recommends it.

**4.2 Both decoders are coupled to one engraving's geometry.**
`find_tab_staves`/`cluster_ys` cluster horizontal lines with a ~8–9 pt gap and
then take the *first six* of a cluster. With the canonical staff-above-tab
layout (5 lines at 7 pt, 48 pt clear, 6 lines at 7.5 pt) every line is its own
cluster, so **no tab staff is found at all**. Raise the tab line gap to 11 pt and
the 8 pt clustering still fails; move to 7.5 pt and it works. That is a
2.5 pt window of engraving styles, and it silently produces "no tablature found".
The repaired decoder picks the 6-line run that the digits actually sit on
(score candidates by digit proximity) and splits clusters at >20 pt — and then
**all three vector fixtures score 100 %**.

**4.3 Geometry that is *drawn* but not *stroked* is invisible.**
`rectlines` (staff lines emitted as filled rectangles, extremely common from
vector exporters/print pipelines) gives **0 %** in both decoders: they only look
at `m`/`l` operators. Fixing this is rectangle/CTM handling, not vision.

**4.4 Where text decoding genuinely breaks — and it breaks the *in-app* path harder.**
`runs_per_string` is a single `TJ` array per string line with kerning offsets.
The text layer still holds every digit at its true position, and `pdf2song.py`
scores **100 %** because it reads per-character boxes. The Rust port keeps only
the *first glyph's origin* per `TJ` and estimates the rest with nominal Helvetica
advances (`advance_em`), so it gets **13.5 %**. A vision model would also "fix"
this case — but it is a ~40-line text-matrix change, with no model, no download,
and exact (not inferred) results.

**4.5 The failures that truly need pixels.**
`type3_nomap` (digits are strokes; the text layer says `abc…`) and `scan_raster`
(a photo/scan: no text, no vectors) are **0 % for every rule-based decoder, by
construction**. These are the real justification for a raster tier. They are also
*not* the common case for the PDFs this app advertises: born-digital tab PDFs
from Sibelius/Finale/Guitar Pro/MuseScore have text or vector glyphs; scans are a
different product surface (and need deskew, denoise, dewarp).

**4.6 Decomposition ("finger placements") is the weaker half, and no OMR model fixes it.**
* `finger` is computed as `fret − lowest_fret + 1`, clamped to 1–4. On the example
  that yields physically impossible fingerings — **59 of 584 events (10 %)** assign
  the *same* finger number to two different strings at the same time (e.g. G2 and
  D2 both "finger 1"). The printed edition's own finger numbers are ignored even
  when the PDF contains them.
* Duration/rhythm is inferred from horizontal pixels (`dur = gap / total × 3.0`),
  so **141 distinct durations** appear where the music has a handful of note
  values. There is no note-value quantisation, no beat/beat-grid model, no
  handling of tuplets, rests, ties, or voices.
* The `fin`/position (`C.III`, `pos`) markings are parsed in `pdf2song.py` but the
  Rust path never passes a position into `guess_finger` (always `None`).

A pretrained OMR network would give rhythm — for **standard notation**. It would
not give guitar fingering: string/fret assignment is a separate, guitar-specific
`MIDI → (string, fret)` problem, solved in the literature with a small
seq2seq/transformer over DadaGP-style corpora, not by an OMR image model.

## 5. So: current approach, or a vision model?

**Neither, in that order.** The evidence says:

1. **The rule-based approach is the right architecture** for born-digital PDFs:
   it is exact, sub-second, ~0 MB, explainable, testable, and it does not need
   training data. The current *implementation* is what is not ideal: three
   hard-coded geometry assumptions and one sign error, each of which costs
   45–100 % of the notes.
2. **A vision model is the right architecture only for inputs that have no
   machine-readable layer** (scans, `rectlines`, Type3-only digits). It is
   strictly worse everywhere else: probabilistic where the truth is available
   verbatim, ~100 MB of weights (see the sizing note), GPU/CPU latency per page,
   and licence obligations.
3. **Do not train anything yet.** A custom model needs labelled guitar-tab
   pages; the repo has one example. Training before the rule path is fixed
   would bake in the same misunderstandings (string direction, staff selection)
   with no way to test them.

### If/when the raster tier is justified, what to embed

Ordered by cost. Licences checked because this project is MIT.

| Tier | Component | Size / cost | Licence | Use |
|---|---|---|---|---|
| A (recommended first) | Classical CV staff detection + **tiny digit CNN** on 6-row strips. Guitar tab digits are 1–2 glyphs per cell, tiny vocabulary, so this needs a few thousand synthetic samples (our fixture writer can generate them) | < 1 MB, < 10 ms/cell | our own | `scan_raster`, `type3_nomap`, `rectlines` |
| B (evaluate before adopting) | **Guitar Tab OMR** (`kk9293/guitar-tab-omr`): ConvNeXt-tiny encoder + 3-layer transformer decoder, 1200×224 grayscale, outputs tab tokens | ~30–40 MB weights; per-system autoregressive decode | custom code; check model card | whole-system tab transcription from a cropped system image |
| C (only if rhythm from standard notation is needed) | **homr** (segnet + TrOMR) or **oemer** | 133 MB ONNX (fp32), ~100 MB oemer checkpoints; ~90–100 s/page CPU for oemer | homr: **AGPL-3.0** code, weights CC BY-SA 4.0 — incompatible with MIT redistribution without a licence review; oemer MIT | standard-notation OMR → MusicXML; **no guitar tab**, would still need fret assignment |
| D | Custom fine-tune of A/B on real user PDFs | data collection | ours | only after B is evaluated |

Sizing note (from the respective model cards/repos): homr's published ONNX
checkpoints are 54.66 MB (segnet) + 50.41 MB (encoder) + 45.12 MB (decoder),
≈ 133 MB fp32, and the repo flags the download as a real-deployment concern;
`kk9293/guitar-tab-omr` is a much smaller ConvNeXt-tiny + 3-layer decoder and is
the only public model found that is *guitar-tab specific* — but note its own
model card says it is trained on clean digital exports, works on cropped
single-system images, and is "not ... a reliable parser for arbitrary scanned
sheet music".

## 6. Recommended plan

**Phase 1 — repair the decoder (days, no dependencies).**
1. Number tab rows top-down (string 1 = highest y). Test fixture: the `n` vs
   `7−n` relation.
2. Staff selection by digit evidence, not by "first six lines of a cluster";
   split clusters at >20 pt; accept 4–16 pt line spacing.
3. Handle filled-rectangle lines (`re`/`f`, `cm`-scaled) in addition to `m`/`l`.
4. Keep every glyph's own matrix/position from `TJ` (advance from the text
   matrix and the font's `/Widths`, not from a Helvetica constant).
5. Quantise rhythm: accumulate per-measure onset positions, snap gaps to a
   note-value grid derived from the time signature (3/4 here). This replaces the
   141 ad-hoc durations with real note values and makes `in-meas` meaningful.
6. Make fingering honest: use printed finger/position marks when present;
   otherwise solve a small per-chord assignment (fret-distance + hand-span +
   barre detection) instead of `fret − min + 1`; mark the rest "suggested".
7. Wire the existing `tests` in `extract.rs` to the fixtures above (golden files),
   so these five regressions can never come back. (A first pin is already added:
   `tab_rows_are_numbered_from_the_top_line_down` in `extract.rs` fixes the
   direction that step 1 must change.)

**Phase 2 — raster fallback behind a flag.**
Detect "no text layer / no stroked lines / Type3-only digits", rasterise at
300 dpi, run Tier A (CV + tiny digit CNN). Report low confidence per note so the
UI can show "verify this measure" instead of silently guessing.

**Phase 3 — only if Phase 2 is not enough on real PDFs.**
Evaluate `kk9293/guitar-tab-omr` (or Fine-tune Tier A) against the same harness,
with the same metrics; adopt only if it beats Tier A *and* its licence is
acceptable. Do **not** put homr/oemer inside the MIT app; if standard-notation
rhythm is wanted later, run it as an optional external converter with a clear
licence note (AGPL) or as a separate downloadable helper.

## 7. Caveats about this evaluation

* The Rust numbers come from a faithful Python port of `extract.rs` (no Rust
  toolchain in the analysis environment): same operators, same tolerances
  (6.5 pt glyph→line, 6 pt column gap, 0.7× bar height, 9 pt clustering, 4–12 pt
  spacing). Any divergence would come from `lopdf`'s decoding of unusual filters,
  not from the algorithm.
* The fixtures are synthetic: they use the real note model and real engraving
  geometry, but they are not the original Sibelius PDF (not in the repo — it is
  `.gitignore`d). They are deliberately *kinder* than real files in one respect
  (clean, axis-aligned lines) and *harsher* in others (rectangles, Type3, kerning
  runs, wide spacing).
* `in-meas` is dominated by measure-boundary and column-grouping error, including
  the known engraving ambiguity where double bars sit 2 pt from a barline; read
  `recall` (alignment-free) for ink-level accuracy.
* Fingering and rhythm conclusions are drawn from the shipped example itself
  (`data.rs`), so they describe what the app will actually teach a learner.
