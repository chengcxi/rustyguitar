# Rusty Guitar 🎸

An interactive **desktop app** that teaches you to play a piece of music on the
**classical guitar**, one note at a time. It ships with the example piece :
Franz Schubert's *Serenade* (classical-guitar arrangement, D major, 3/4) : and
turns any guitar-tab PDF into a guided practice session.

It is written in Rust and uses:

| Layer        | Library                                                    |
|--------------|------------------------------------------------------------|
| GUI          | [`egui`](https://github.com/emilk/egui) / `eframe` (immediate-mode GUI) |
| Microphone   | `cpal` (real-time audio input)                              |
| Pitch detect | A from-scratch **YIN** monophonic pitch detector (`serenade_core/src/pitch.rs`) |
| Reference    | **Karplus–Strong plucked-string** model (`serenade_gui/src/audio.rs`) : a real guitar pluck, not a sine buzzer |
| Note database | Internal, authoritative `serenade_core/src/notes.rs`       |
| PDF parsing  | `lopdf` (vector text + line extraction for tablature)       |

---

## What it does : the five requested features

1. **Input a sheet-music / tab PDF.** Open the bundled example, or load a
   song file. For any tab PDF, run the included converter
   (`tools/pdf2song.py`) to produce a note-model JSON that the app reads with
   **Open JSON…**. The app tries to parse a PDF directly with **Open PDF…**
   (works best for PDFs that store letters as plain text; see the note below).
2. **Instructions for each note.** Every beat shows *which note*, *which
   string*, *which fret*, a suggested *left-hand finger*, and a plain-English
   phrase such as “A3 on G string, fret 2 (finger 1)”.
3. **Scalar pace slider.** 0.25× → 0.5× → 1.0×, so you can learn at a *very
   slow* crawl and speed up as you improve.
4. **“Play” session with sheet music / sheet + tab modes.** Press **Play** and
   the app advances through the song at the chosen pace, highlighting the
   current note on the notation and tab, and moving the highlighted note
   through every measure. A **Hide** button hides the note name / how-to-play
   so you can test yourself.
5. **Optional microphone feedback.** Turn on **Microphone check**; as you play,
   the app detects the pitch of your guitar and shows **green** when you hit
   the target note and **red** when you play a wrong note. The reference-tone
   switch plays the target pitch so you can tune your ear.

---

## Building & running

> Requirements: Rust (stable ≥ 1.75), and on **Linux** the ALSA + XKB dev
> headers (`sudo apt-get install libasound2-dev libxkbcommon-dev pkg-config`).
> On Windows/macOS everything is bundled automatically.

```bash
# build the desktop app (release is faster / smaller)
cargo build --release -p serenade_tutor_gui

# run it
cargo run -p serenade_tutor_gui
```

A quick **headless self-test** (no window needed) validates the song model and
playback bookkeeping:

```bash
cargo run -p serenade_tutor_gui -- --check
# -> OK: 82 measures, 580 events, 246.0 beats, pitch range 40..77 (A2 to A3)
```

> The GUI can’t be shown in a text-only environment; run it on your desktop
> where a display, microphone and speakers are available.

---

## Controls

- **Play / Pause / Stop** : start, hold, or reset the guided playback.
- **Next note / Prev note** : step beat-by-beat.
- **Pacer speed** slider : 0.25× (very slow) to 1.0× (normal).
- **Sheet music** / **Sheet + tab** : choose whether to show just the standard
  notation or notation plus the 6-line tablature.
- **Hide note name / how to play** : self-test mode.
- **Microphone check** : live pitch feedback (green = correct, red = wrong).
  Use the **Enable microphone** button to grant access.
- **Play reference tone** : hear the current target pitch.
- **Chord** drop-down : follow the piece's current notes, or pick a fixed
  reference chord: A–G in major, minor and 7th form (standard open voicings,
  ordered 6th → 1st string). The shape is shown as six slots, e.g. `022100`.
- **Play reference** + **Pick/Strum** : audition the reference sonority on
  demand. Pick (the default) sounds all strings at once, like fingerpicking;
  Strum staggers them (0–40 ms) where the tab calls for it.
- **Tone** (bass / middle / treble) : 3-band EQ (±12 dB) shaping the whole
  reference sound: add bass warmth or tame metallic treble. Flat = 0 dB.
- **String tuners** : one strip per string (6th = low E … 1st = high e):
  fine-tune ±100 cents with a needle readout, mute single strings, or pluck
  (▶) each open string. Tuners shape the reference tone only : microphone
  pitch feedback always uses the true target pitch.
- **Previous/next measure**, **Beginning** : navigation.
- **Example / Open JSON… / Open PDF…** : load songs.

---

## Converting a tab PDF to a song model

The song model is a small JSON file describing measures, notes and how-to-play
strings. Convert any guitar-tab PDF (5-line staff + 6-line tab staff layout) with
the bundled tool:

```bash
# requires: pip install pymupdf
python3 tools/pdf2song.py path/to/song.pdf path/to/song.json
```

Then open `path/to/song.json` in the app with **Open JSON…**. The converter
also ships the example output at `examples/schubert_serenade.json`.

### A note on “Open PDF…”

Direct PDF parsing in Rust reads the PDF’s vector geometry (staff lines, bar
lines) and its text (the fret numbers). Some engraving programs (e.g. Sibelius,
as in the example) embed the numbers as **CID-encoded font glyphs without a
Unicode map**, so those digits can’t reliably be decoded in pure Rust. For that
reason the app bundles the Python converter as the reliable PDF→JSON path, and
**Open PDF…** may report a friendly error suggesting it. The bundled example is
already embedded in the app, so it works out of the box with no conversion.

### Measured status of both decoders (and why a vision model is not the next step)

`docs/omr-decoding-analysis.md` scores `extract.rs` and `tools/pdf2song.py`
against the *exact* note model of the bundled example, using eight generated
fixtures that carry the same music but different PDF encodings. The harness is
committed under `tools/omr_eval/`. Headlines:

- On a plain born-digital tab PDF, `pdf2song.py` reads **100 %** of the 887
  notes; the Rust `extract.rs` path currently reads them but puts **every note
  on the wrong string** (it numbers tab rows bottom-up, while PDF y grows
  upward), scoring 45 % as a multiset and 14 % measure-aligned.
- Both decoders find **no tab staff at all** when tab lines are spaced 11 pt
  instead of 7.5 pt, or when staff lines are drawn as filled rectangles rather
  than strokes — the line-clustering tolerances assume one engraving style.
- Scanned pages and digits drawn as font outlines with no text layer are 0 %
  for any rule-based decoder; that is the only class that genuinely needs pixels.
- With the rules repaired (string direction, staff chosen by digit evidence,
  wider clustering bands) the Rust path reaches **100 %** on all three
  vector/text fixtures with **no model at all**.

So: repair the decoder first, then add a small raster fallback (classical CV plus
a tiny fret-digit detector) for image-only inputs, and only then consider a
pretrained model. Licences and sizes of the candidate pretrained models are in
the analysis document (note that `homr` is AGPL-3.0 and 133 MB of ONNX weights,
and the only public *guitar-tab-specific* model, `kk9293/guitar-tab-omr`, is
trained on clean digital exports, not scans).

---

## The internal note database

Everything the app does with pitches is backed by a single, authoritative
database in `serenade_core/src/notes.rs` (`notes` module). It is the one source
of truth for:

- note names (sharps and flats) and octaves,
- MIDI ↔ frequency conversion (equal temperament, A4 = 440 Hz),
- the guitar fretboard: open-string tuning, string×fret → pitch lookups, and
  recommended fingering positions,
- **scordatura / non-standard tunings.**

Because the PDF scanner, the notation renderer, the reference tone, and the
pitch checker all consult this database, they can never disagree about a note.

### Drop-D scordatura (“⑥ = D”)

The example piece is in **drop-D tuning**: the 6th string is tuned down a whole
step from E2 to **D2** (the sheet prints “⑥ = D”). The PDF scanner detects this
marker (including the case where the circled-6 glyph doesn’t decode and leaves
just “= D”) and applies the correct tuning, so string-6 notes are read as D2 /
F2 / E2 etc. rather than as standard E-tuning pitches. The app announces the
tuning in the header (e.g. “classical guitar (drop D)”).

## The reference sound: a real guitar pluck

The old reference tone was a pure sine wave (which sounded like a buzzer). It is
now a **Karplus–Strong plucked-string** physical model: each note of the current
chord starts a noise-burst delay line that rings and decays like a plucked
guitar string. Details that make it easy to follow:

- **Pitch-correct sustain** : the loop damping is compensated per frequency, so
  bass strings ring ~3.7 s and treble strings ~1.7 s (a fixed damping made low
  notes die within a period and sound like a thud).
- **Every beat re-articulates** : even a repeated identical chord is re-plucked,
  so you hear each note change while following along.
- **Chords stay clean** : per-string excitation/character plus soft clipping
  means 3–4 note chords sound full without harsh digital clipping.
- **Click-free** : switching the tone off releases the strings with a short
  fade instead of cutting to zero.
- **Panic-free audio thread** : all seed arithmetic wraps by construction (this
  previously crashed on chords with 3+ notes); covered by unit tests.

The implementation is verified to produce a periodic tone at the correct pitch
(≤ ~5 cents error, inaudible) with a natural attack → decay envelope : see
`serenade_core/examples/ks.rs`.

## Notation conventions

The staff renderer (`serenade_gui/src/sheet.rs`, layout in
`serenade_core/src/notation.rs`) follows standard classical-guitar engraving:

- Treble clef (sounding an octave below written pitch) + time signature.
- Note values quantized from durations with proper filled/open heads, stems
  (up below the middle line, down on/above it), per-beat beams, flags, and
  rhythmic rests for gaps.
- Short per-note ledger lines; explicit ♯ on every altered note
  (beginner-edition style : no key signature is drawn); left-hand finger numbers
  (1–4, 0 = open) beside each head, as in the printed sheet.
- The tab staff shows fret numbers on the correct string lines
  (e = string 1 at top … E = string 6), matching the fretboard chart.
- The staff itself stays clean like real notation; the current chord's note
  names appear in a floating tag (hidden in quiz mode via *Hide note name*).

Because tab encodes attacks but not how long voices ring, the rhythm shown is
the honest attack rhythm in a single voice (the printed edition's held bass
notes can't be derived from tab alone).

## How the pitch check works

1. `cpal` captures the microphone and keeps the most recent ~0.2 s of mono audio.
2. Each frame, the **YIN** algorithm computes the fundamental frequency
   (the algorithm is self-contained : no ML model, no FFT dependency).
3. The detected frequency (Hz) is compared in *cents* to the target note’s
   frequency (from the note database, `440·2^((midi−69)/12)`). Within tolerance
   → **green**; a clear pitch outside tolerance → **red**.

## Verifying the scanner & notation

The app ships a headless preview renderer that rasterizes the *same*
`serenade_core::notation` layout math and glyph paths as the live GUI, so you
can render a measure to a PNG with no window and see exactly what the app draws:

```bash
cargo run -p serenade_tutor --example render_preview \
    examples/schubert_serenade.json work/preview.png 0 both
# args: <song.json> <out.png> [measure_index] [sheet|both]
```

## Project layout

```
serenade_tutor/
├── Cargo.toml                 # workspace
├── README.md
├── tools/pdf2song.py          # PDF -> song JSON converter
├── examples/schubert_serenade.json  # pre-converted example
├── serenade_core/             # platform-independent logic (no GUI)
│   └── src/
│       ├── model.rs           # Song / Measure / Event / Note (+ JSON round-trip)
│       ├── data.rs            # embedded example piece (generated)
│       ├── notes.rs           # internal note database + guitar tunings
│       ├── notation.rs        # engraving layout: values, stems, beams, glyphs
│       ├── pitch.rs           # YIN pitch detector (+ unit tests)
│       └── extract.rs         # tab-PDF parser (best-effort)
└── serenade_gui/              # the desktop app
    └── src/
        ├── main.rs            # window + --check headless self-test
        ├── app.rs             # state, playback engine, controls, feedback
        ├── sheet.rs           # notation + tablature renderer
        └── audio.rs           # microphone capture + Karplus-Strong reference tone
```

## Tests

```bash
cargo test -p serenade_tutor          # notes, notation, pitch, model (19 tests)
cargo test -p serenade_tutor_gui      # audio-thread regression tests (3 tests)
cargo run -p serenade_tutor_gui -- --check   # song-model smoke test
cargo run -p serenade_tutor --example ks      # verify the plucked-string tone
cargo run -p serenade_tutor --example checkjson -- examples/schubert_serenade.json
```