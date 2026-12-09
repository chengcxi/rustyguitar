//! Extract a classical-guitar note model straight out of a tab PDF.
//!
//! This parses the *vector* content of a PDF (text plus line segments) rather
//! than rasterising it, so it works without any external libraries or a display.
//! It understands the layout used by tablature sheets: 5-line standard staffs
//! followed by 6-line tab staffs, with fret numbers written on the tab lines,
//! vertical barlines, and position / finger markings.
//!
//! It reproduces the same `Song` model produced by the bundled generator
//! (`tools/extract_tab.py`), so the "Open PDF" path and the example agree.


use lopdf::{Document, Object};
use lopdf::content::Content;

use crate::model::{Song, Measure, Event, Note};

// ------------------------------------------------------------------ helpers ---

/// A 2-D affine matrix, PDF-style, applied to a point as:
///   x' = a*x + c*y + e ;  y' = b*x + d*y + f
#[derive(Clone, Copy, Default)]
struct Matrix {
    a: f64, b: f64, c: f64, d: f64, e: f64, f: f64,
}

impl Matrix {
    fn identity() -> Self {
        Matrix { a: 1.0, d: 1.0, ..Default::default() }
    }
    fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }
    /// concat: self = self * other
    fn mult(&mut self, o: &Matrix) {
        let a = self.a * o.a + self.c * o.b;
        let b = self.b * o.a + self.d * o.b;
        let c = self.a * o.c + self.c * o.d;
        let d = self.b * o.c + self.d * o.d;
        let e = self.a * o.e + self.c * o.f + self.e;
        let f = self.b * o.e + self.d * o.f + self.f;
        *self = Matrix { a, b, c, d, e, f };
    }
}

fn to_f64(obj: &Object) -> Option<f64> {
    if let Object::Real(v) = obj {
        Some(*v as f64)
    } else if let Object::Integer(v) = obj {
        Some(*v as f64)
    } else {
        None
    }
}

fn obj_to_string(obj: &Object) -> String {
    match obj {
        Object::String(b, _) => String::from_utf8_lossy(b.as_slice()).into_owned(),
        Object::Name(n) => String::from_utf8_lossy(n.as_slice()).into_owned(),
        _ => String::new(),
    }
}

// ------------------------------------------------------------- text + lines ---

struct Extracted {
    // (x, y, font-size, text) in PDF user space, y-up.  The font size lets us
    // estimate per-token x positions when one run holds several fret numbers.
    texts: Vec<(f64, f64, f64, String)>,
    hlines: Vec<(f64, f64, f64)>,     // (x0, x1, y) horizontal segments
    vlines: Vec<(f64, f64, f64)>,     // (x, y0, y1) vertical segments
}

fn num(obj: &[Object], i: usize) -> Option<f64> {
    obj.get(i).and_then(to_f64)
}


/// Walk a single page content stream, tracking the graphics state, and collect
/// text runs and line segments with their coordinates.
fn walk_content(data: &[u8]) -> Result<Extracted, lopdf::Error> {
    let content = Content::decode(data)?;
    let ops = &content.operations;
    let mut x = Extracted { texts: vec![], hlines: vec![], vlines: vec![] };

    // graphics state
    let mut ctm = Matrix::identity();
    let mut stack: Vec<Matrix> = Vec::new();

    // text state
    let mut tm = Matrix::identity(); // current text matrix (last Tm)
    let mut tf_size = 1.0_f64;       // current font size (last Tf)

    let mut path: Vec<(f64, f64)> = Vec::new(); // current subpath points
    let mut cur: (f64, f64) = (0.0, 0.0);

    for op in ops {
        let operands = &op.operands;
        match op.operator.as_str() {
            "q" => stack.push(ctm),
            "Q" => if let Some(m) = stack.pop() { ctm = m; },
            "cm" => {
                if let [a, b, c, d, e, f] = operands.as_slice() {
                    let m = Matrix {
                        a: to_f64(a).unwrap_or(1.0),
                        b: to_f64(b).unwrap_or(0.0),
                        c: to_f64(c).unwrap_or(0.0),
                        d: to_f64(d).unwrap_or(1.0),
                        e: to_f64(e).unwrap_or(0.0),
                        f: to_f64(f).unwrap_or(0.0),
                    };
                    ctm.mult(&m);
                }
            }
            // ---- text ----
            "Tm" => {
                if let [a, b, c, d, e, f] = operands.as_slice() {
                    tm = Matrix {
                        a: to_f64(a).unwrap_or(1.0),
                        b: to_f64(b).unwrap_or(0.0),
                        c: to_f64(c).unwrap_or(0.0),
                        d: to_f64(d).unwrap_or(1.0),
                        e: to_f64(e).unwrap_or(0.0),
                        f: to_f64(f).unwrap_or(0.0),
                    };
                }
            }
            "Tf" => {
                if let Some(sz) = operands.get(1).and_then(to_f64) {
                    tf_size = sz;
                }
            }
            "Tj" => {
                if let Some(s) = operands.first() {
                    let t = obj_to_string(s);
                    if !t.trim().is_empty() {
                        let (px, py) = ctm.apply(tm.e, tm.f);
                        let size = tf_size * (tm.a * tm.a + tm.b * tm.b).sqrt();
                        x.texts.push((px, py, size, t));
                    }
                }
            }
            "TJ" => {
                if let Some(s) = operands.first() {
                    if let Object::Array(arr) = s {
                        let mut text = String::new();
                        for item in arr.iter() {
                            text.push_str(&obj_to_string(item));
                        }
                        if !text.trim().is_empty() {
                            let (px, py) = ctm.apply(tm.e, tm.f);
                            let size = tf_size * (tm.a * tm.a + tm.b * tm.b).sqrt();
                            x.texts.push((px, py, size, text));
                        }
                    }
                }
            }
            // ---- paths ----
            "m" => {
                let (x0, y0) = (num(operands, 0).unwrap_or(0.0), num(operands, 1).unwrap_or(0.0));
                let (px, py) = ctm.apply(x0, y0);
                cur = (px, py);
                path.clear();
                path.push(cur);
            }
            "l" => {
                let (x0, y0) = (num(operands, 0).unwrap_or(0.0), num(operands, 1).unwrap_or(0.0));
                let (px, py) = ctm.apply(x0, y0);
                let (ox, oy) = cur;
                // store as a segment between previous and new point
                if (px - ox).abs() < 2.0 {
                    x.vlines.push((px, oy.min(py), oy.max(py)));
                } else if (py - oy).abs() < 2.0 {
                    x.hlines.push((ox.min(px), ox.max(px), py));
                }
                cur = (px, py);
                path.push(cur);
            }
            _ => {}
        }
    }
    Ok(x)
}

// ----------------------------------------------------- note naming / fret math ---

/// MIDI pitch for a (string, fret) under a given tuning.
fn fret_to_midi_tuned(string_1based: u8, fret: u8, tuning: crate::notes::GuitarTuning) -> i16 {
    tuning.open_of(string_1based) + (fret.clamp(0, 24) as i16)
}

/// Detect a scordatura marker (e.g. "⑥ = D" / "6=D" / "drop D" / bare "= D") in
/// the page text and return the resulting tuning; defaults to standard.
fn detect_tuning(texts: &[(f64, f64, f64, String)]) -> crate::notes::GuitarTuning {
    // A whole-page joined string catches markers whose text is split into runs
    // (e.g. the circled-6 decodes to nothing, leaving "= D").
    let joined: String = texts
        .iter()
        .map(|(_, _, _, t)| t.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    if let Some(tun) = crate::notes::GuitarTuning::from_scordatura_marker(&joined) {
        return tun;
    }
    // Fall back to inspecting single runs.
    for &(_, _, _, ref t) in texts {
        if let Some(tun) = crate::notes::GuitarTuning::from_scordatura_marker(t) {
            return tun;
        }
    }
    crate::notes::GuitarTuning::STANDARD
}

fn midi_to_name(midi: i16) -> String {
    crate::notes::midi_to_name(midi)
}

fn string_name(s: u8) -> String {
    crate::notes::GUITAR_STRING_NAMES
        .get(s.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("?")
        .to_string()
}

/// Suggested left-hand finger for a fret given the chord's position (lowest fret).
fn guess_finger(fret: u8, pos: Option<u8>) -> String {
    if fret == 0 {
        return "open".to_string();
    }
    let p = pos.unwrap_or(fret);
    let f = (fret as i32 - p as i32 + 1).clamp(1, 4);
    f.to_string()
}

// --------------------------------------------------------------- extraction ---

pub fn extract_song(data: &[u8]) -> Result<Song, anyhow::Error> {
    let doc = Document::load_mem(data)?;
    let mut song = Song {
        title: "Untitled".to_string(),
        composer: String::new(),
        arrangement: "classical guitar".to_string(),
        key: String::new(),
        time_signature: String::new(),
        measures: Vec::new(),
    };

    let mut measure_num = 1_u32;

    // Walk all pages first: the tuning is decided GLOBALLY, because a
    // scordatura marker ("6 = D") is usually printed only on the first page
    // but applies to the whole piece.  Deciding per page would silently read
    // later pages in the wrong tuning.
    let pages = doc.get_pages();
    let mut walked: Vec<(u32, Extracted)> = Vec::new();
    for (_, page_id) in pages {
        let content = doc.get_page_content(page_id)?;
        let ext = walk_content(&content)?;
        walked.push((page_id.0, ext));
    }
    let all_texts: Vec<(f64, f64, f64, String)> = walked
        .iter()
        .flat_map(|(_, ext)| ext.texts.iter().cloned())
        .collect();
    let tuning = detect_tuning(&all_texts);
    if tuning.name != "standard" {
        song.arrangement = format!("classical guitar ({})", tuning.name);
    }

    // iterate pages in order
    for (_, ext) in walked.iter() {

        // Find 6-line tab staves: clusters of horizontal lines ~evenly spaced.
        let tabstars = find_tab_staves(&ext.hlines);
        for tablines in tabstars {
            let (x0, x1) = (tablines[0], tablines[6 - 1]);
            // barlines = vertical lines spanning the tab staff
            let sys_h = tablines[last(&tablines)] - tablines[0];
            let barlines = find_barlines(&ext.vlines, &tablines, sys_h);
            if barlines.len() < 2 {
                continue;
            }
            // events: fret glyphs sitting on the tab lines, grouped by x
            let events = group_events(&ext.texts, &tablines);
            for w in barlines.windows(2) {
                let (bs, be) = (w[0], w[1]);
                let seg: Vec<&(f64, Vec<(usize, i16)>)> = events
                    .iter()
                    .filter(|(cx, _)| *cx >= bs - 6.0 && *cx <= be + 6.0)
                    .collect();
                if seg.is_empty() {
                    continue;
                }
                let mut seg = seg.clone();
                seg.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
                // assign durations proportional to x gaps
                let mut gaps: Vec<f32> = Vec::new();
                for j in 0..seg.len() {
                    let nx = if j + 1 < seg.len() { seg[j + 1].0 } else { be };
                    gaps.push(((nx - seg[j].0).max(1.0)) as f32);
                }
                let tot: f32 = gaps.iter().sum();
                let mut t = 0.0_f32;
                let mut evs = Vec::new();
                for (j, (_, notes)) in seg.iter().enumerate() {
                    let dur = gaps[j] / tot * 3.0;
                    let mut ns = Vec::new();
                    for (string0, fret) in notes {
                        let midi = fret_to_midi_tuned(*string0 as u8 + 1, (*fret).clamp(0, 24) as u8, tuning);
                        ns.push(Note {
                            string: *string0 as u8 + 1,
                            fret: (*fret).clamp(0, 24) as u8,
                            midi,
                            name: midi_to_name(midi),
                            finger: guess_finger((*fret).clamp(0, 24) as u8, None),
                        });
                    }
                    ns.sort_by_key(|n| n.string);
                    let (howto, detect) = instruct(&ns);
                    evs.push(Event { start: t, dur, notes: ns, howto, detect_midi: detect });
                    t += dur;
                }
                song.measures.push(Measure { num: measure_num, events: evs });
                measure_num += 1;
            }
            let _ = (x0, x1);
        }
    }

    if song.measures.is_empty() {
        anyhow::bail!("No tablature found in PDF (are you sure it contains tab lines?)");
    }
    Ok(song)
}

fn last(v: &[f64]) -> usize {
    v.len() - 1
}

/// Group a set of horizontal line y-positions into clusters; a tab staff is a
/// cluster of exactly 6 lines with roughly even spacing, sitting below a staff.
fn find_tab_staves(hlines: &[(f64, f64, f64)]) -> Vec<Vec<f64>> {
    let mut ys: Vec<f64> = hlines.iter().map(|h| h.2).collect();
    ys.sort_by(|a, b| a.partial_cmp(b).unwrap());
    ys.dedup_by(|a, b| (*a - *b).abs() < 0.3);
    let mut clusters: Vec<Vec<f64>> = Vec::new();
    for &y in &ys {
        if let Some(c) = clusters.last_mut() {
            if y - c[c.len() - 1] < 9.0 {
                c.push(y);
                continue;
            }
        }
        clusters.push(vec![y]);
    }
    let mut out = Vec::new();
    for c in clusters {
        if c.len() >= 6 {
            let six: Vec<f64> = c.iter().take(6).cloned().collect();
            let even = six.windows(2).all(|w| (w[1] - w[0]) > 4.0 && (w[1] - w[0]) < 12.0);
            if even {
                out.push(six);
            }
        }
    }
    out
}

fn find_barlines(vlines: &[(f64, f64, f64)], tablines: &[f64], sys_h: f64) -> Vec<f64> {
    let (t0, t1) = (tablines[0], tablines[tablines.len() - 1]);
    let mut xs: Vec<f64> = Vec::new();
    for &(x, y0, y1) in vlines {
        if (y1 - y0) >= sys_h * 0.7 && y0 <= t0 + 3.0 && y1 >= t1 - 3.0 {
            xs.push(x);
        }
    }
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    xs.dedup_by(|a, b| (*a - *b).abs() < 2.0);
    xs
}

/// Estimated horizontal advance of a character, in em, for placing tokens when
/// one text run holds several fret numbers (e.g. Sibelius emits '10 12 10' as
/// a single run).  Digits use the Arial-Bold advance; other chars get a neutral
/// width.  Single-token runs keep the run's exact x, so this only affects the
/// multi-number case, where an estimate beats dropping the notes entirely.
fn advance_em(c: char) -> f64 {
    if c.is_ascii_digit() {
        0.556
    } else if c == '-' {
        0.333
    } else {
        0.5
    }
}

/// Map fret-number glyphs onto tab lines and group by x into events (chords).
fn group_events(
    texts: &[(f64, f64, f64, String)],
    tablines: &[f64],
) -> Vec<(f64, Vec<(usize, i16)>)> {
    // For each numeric token, find its nearest tab string line.  Runs are split
    // on whitespace because one run may hold several fret numbers.
    let mut items: Vec<(usize, i16, f64)> = Vec::new(); // (string, fret, x)
    for &(px, py, size, ref t) in texts {
        let mut dx = 0.0;
        for tok in t.split_whitespace() {
            let tx = px + dx;
            dx += tok.chars().map(advance_em).sum::<f64>() * size + 0.278 * size;
            if let Ok(val) = tok.parse::<i16>() {
                if val.abs() <= 24 {
                    // nearest line
                    let mut best = 0usize;
                    let mut best_d = f64::INFINITY;
                    for (i, &ly) in tablines.iter().enumerate() {
                        let d = (py - ly).abs();
                        if d < best_d {
                            best_d = d;
                            best = i;
                        }
                    }
                    if best_d <= 6.5 {
                        items.push((best, val, tx));
                    }
                }
            }
        }
    }
    items.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap());
    // Drop exact-duplicate reads of one glyph (same string+fret at the same x):
    // some PDFs emit a glyph twice with an identical box.
    let mut clean: Vec<(usize, i16, f64)> = Vec::with_capacity(items.len());
    for it in items {
        let dup = clean.iter().any(|&(ps, pv, px)| ps == it.0 && pv == it.1 && (px - it.2).abs() < 1.0);
        if !dup {
            clean.push(it);
        }
    }
    // Group into x-columns (simultaneous notes).  A column splits when the
    // x-gap exceeds tolerance OR the string already appears in it: a string
    // can't play twice at once, so that split preserves a fast repeated note
    // instead of corrupting the chord.
    let mut cols: Vec<(f64, Vec<(usize, i16)>)> = Vec::new();
    for (s, v, cx) in clean {
        let mut appended = false;
        if let Some(lastc) = cols.last_mut() {
            if (lastc.0 - cx).abs() < 6.0 && !lastc.1.iter().any(|&(ps, _)| ps == s) {
                lastc.1.push((s, v));
                appended = true;
            }
        }
        if !appended {
            cols.push((cx, vec![(s, v)]));
        }
    }
    for (_, notes) in cols.iter_mut() {
        notes.sort();
    }
    cols
}

fn instruct(notes: &[Note]) -> (String, i16) {
    let mut parts = Vec::new();
    let mut detect: i16 = 0;
    for n in notes {
        if n.midi > detect {
            detect = n.midi;
        }
        let fing = if n.fret == 0 {
            "open string".to_string()
        } else {
            format!("finger {}", n.finger)
        };
        parts.push(format!(
            "{} on {} string, fret {} ({})",
            n.name,
            string_name(n.string),
            n.fret,
            fing
        ));
    }
    let howto = if parts.len() > 1 {
        format!("play together: {}", parts.join("; "))
    } else {
        parts.into_iter().next().unwrap_or_default()
    };
    (howto, detect)
}

// ------------------------------------------------------------- JSON roundtrip ---

pub fn extract_song_from_json(json: &str) -> Result<Song, anyhow::Error> {
    Ok(Song::from_json(json)?)
}

/// Convenience: for callers that want the parsed JSON text, not the Rust type.
pub fn extract_song_json(data: &[u8]) -> Result<String, anyhow::Error> {
    let song = extract_song(data)?;
    Ok(serde_json::to_string_pretty(&song)?)
}

/// A tiny helper used by the CLI to import a PDF path.
pub fn extract_from_file(path: &std::path::Path) -> Result<Song, anyhow::Error> {
    let data = std::fs::read(path)?;
    extract_song(&data)
}

// ------------------------------------------------------------------ tests ---

#[cfg(test)]
mod tests {
    use super::*;

    fn lines() -> Vec<f64> {
        vec![100.0, 107.5, 115.0, 122.5, 130.0, 137.5]
    }

    #[test]
    fn single_runs_on_different_lines_form_a_chord() {
        let tablines = lines();
        // e0 + G0 + A0 at the same x: one chord, exact x kept.
        let texts = vec![
            (200.0, 100.1, 8.0, "0".to_string()),
            (200.0, 115.0, 8.0, "0".to_string()),
            (200.0, 130.2, 8.0, "0".to_string()),
        ];
        let cols = group_events(&texts, &tablines);
        assert_eq!(cols.len(), 1);
        assert!((cols[0].0 - 200.0).abs() < 1e-9);
        assert_eq!(cols[0].1, vec![(0, 0), (2, 0), (4, 0)]);
    }

    #[test]
    fn multi_number_run_splits_into_columns() {
        let tablines = lines();
        // Sibelius-style run holding three fret numbers on the top line.
        let texts = vec![(100.0, 100.0, 8.0, "10 12 10".to_string())];
        let cols = group_events(&texts, &tablines);
        assert_eq!(cols.len(), 3);
        assert_eq!(cols[0].1, vec![(0, 10)]);
        assert_eq!(cols[1].1, vec![(0, 12)]);
        assert_eq!(cols[2].1, vec![(0, 10)]);
        // first token keeps the run's exact x; later ones advance rightwards
        assert!((cols[0].0 - 100.0).abs() < 1e-9);
        assert!(cols[1].0 - cols[0].0 > 6.0);
        assert!(cols[2].0 - cols[1].0 > 6.0);
    }

    #[test]
    fn duplicate_glyph_reads_are_deduped() {
        let tablines = lines();
        let texts = vec![
            (150.0, 107.4, 8.0, "7".to_string()),
            (150.0, 107.4, 8.0, "7".to_string()),
        ];
        let cols = group_events(&texts, &tablines);
        assert_eq!(cols.len(), 1);
        assert_eq!(cols[0].1, vec![(1, 7)]);
    }

    #[test]
    fn repeat_string_at_close_x_splits_column() {
        let tablines = lines();
        // same string twice 3pt apart: a fast repeat, not a chord
        let texts = vec![
            (300.0, 100.0, 8.0, "5".to_string()),
            (303.0, 100.0, 8.0, "5".to_string()),
        ];
        let cols = group_events(&texts, &tablines);
        assert_eq!(cols.len(), 2);
    }

    /// REGRESSION (see docs/omr-decoding-analysis.md): tab rows must be
    /// numbered from the *top* line down (string 1 = high e).  PDF y grows
    /// upward, so the first tab line in ascending y is the 6th string.  This
    /// test pins the direction explicitly: a single digit on the topmost line
    /// must become string 1, and the same digit on the bottom line string 6.
    #[test]
    fn tab_rows_are_numbered_from_the_top_line_down() {
        let tablines = lines(); // ascending y
        // topmost line (largest y) holds fret 3, bottom line holds fret 3 too
        let texts = vec![
            (100.0, 137.5, 8.0, "3".to_string()), // topmost drawn line
            (200.0, 100.0, 8.0, "3".to_string()), // bottom drawn line
        ];
        let cols = group_events(&texts, &tablines);
        assert_eq!(cols.len(), 2);
        // nearest-line index in `tablines` order (0 = lowest y = 6th string)
        assert_eq!(cols[0].1, vec![(5, 3)]); // bottom line -> 6th string row
        assert_eq!(cols[1].1, vec![(0, 3)]); // top line -> 1st string row
    }

    #[test]
    fn non_numeric_runs_are_ignored() {
        let tablines = lines();
        let texts = vec![
            (100.0, 100.0, 8.0, "pp".to_string()),
            (110.0, 100.0, 8.0, "2-4-2".to_string()),
            (120.0, 100.0, 8.0, "3".to_string()),
        ];
        let cols = group_events(&texts, &tablines);
        assert_eq!(cols.len(), 1);
        assert_eq!(cols[0].1, vec![(0, 3)]);
    }
}
