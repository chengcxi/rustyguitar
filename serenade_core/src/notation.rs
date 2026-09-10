//! Pure music-notation layout: note values, stems, beams, ledger lines, rests.
//!
//! These helpers turn the song model (beats + MIDI pitches) into engraving
//! decisions.  They are deliberately UI-free so that the live GUI renderer and
//! the headless PNG preview share *identical* layout math, and so the rules can
//! be unit-tested.  Conventions follow standard classical-guitar engraving
//! (see e.g. the Classical Guitar Corner notation guide): treble clef sounding
//! an octave lower than written, stems up below the middle line / down on and
//! above it, eighth-notes beamed per beat, short per-note ledger lines, and
//! explicit accidentals on every altered note (beginner-edition style — no key
//! signature is drawn, so F♯/C♯/G♯ all carry their own ♯).

use crate::notes;

/// Rhythmic value of one event, decided from its beat duration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NoteValue {
    Whole,
    Half,
    Quarter,
    Eighth,
    Sixteenth,
}

impl NoteValue {
    /// Number of beams/flags this value carries (0 for whole/half/quarter).
    pub fn beams(self) -> u8 {
        match self {
            NoteValue::Whole | NoteValue::Half | NoteValue::Quarter => 0,
            NoteValue::Eighth => 1,
            NoteValue::Sixteenth => 2,
        }
    }

    /// Whether the head is drawn open (whole/half) or filled.
    pub fn open_head(self) -> bool {
        matches!(self, NoteValue::Whole | NoteValue::Half)
    }

    /// Whether this value carries a stem (everything but the whole note).
    pub fn has_stem(self) -> bool {
        !matches!(self, NoteValue::Whole)
    }
}

/// Quantize a beat duration to a note value (quarter = 1.0 beat).
pub fn quantize(dur_beats: f32) -> NoteValue {
    if dur_beats >= 2.6 {
        NoteValue::Whole
    } else if dur_beats >= 1.6 {
        NoteValue::Half
    } else if dur_beats >= 0.75 {
        NoteValue::Quarter
    } else if dur_beats >= 0.32 {
        NoteValue::Eighth
    } else {
        NoteValue::Sixteenth
    }
}

/// Diatonic staff step of a *written* MIDI pitch, measured from E4 (the treble
/// bottom line, step 0).  Positive = higher.  Accidentals stay on their natural
/// line/space (e.g. F♯ sits on the F line).
pub fn step_of_written(written: i16) -> i32 {
    let name = notes::midi_to_name(written);
    let letter = match name.chars().next().unwrap_or('C').to_ascii_uppercase() {
        'C' => 0,
        'D' => 1,
        'E' => 2,
        'F' => 3,
        'G' => 4,
        'A' => 5,
        'B' => 6,
        _ => 0,
    };
    let octave: i32 = name[1..].trim_start_matches('#').parse().unwrap_or(4);
    7 * (octave - 4) + (letter - 2)
}

/// Staff step of a *sounding* guitar pitch (guitar sounds an octave below its
/// written treble-clef notation).
pub fn step_of_sounding(midi: i16) -> i32 {
    step_of_written(midi + 12)
}

/// Whether a sounding pitch needs an explicit ♯ accidental in our
/// beginner-edition style (every sharp pitch class carries its own ♯).
pub fn wants_sharp(midi: i16) -> bool {
    notes::midi_to_name(midi).contains('#')
}

/// Steps (even numbers = lines) that need short ledger lines for a head step.
/// The staff spans steps 0..=8 (E4 bottom line .. F5 top line); every even
/// step between the staff and the note (inclusive of the note's own line)
/// gets a ledger.
pub fn ledger_steps(step: i32) -> Vec<i32> {
    let mut out = Vec::new();
    if step > 8 {
        let mut e = if step % 2 == 0 { step } else { step - 1 };
        while e >= 10 {
            out.push(e);
            e -= 2;
        }
    } else if step < 0 {
        let mut e = if step % 2 == 0 { step } else { step + 1 };
        while e <= -2 {
            out.push(e);
            e += 2;
        }
    }
    out
}

/// Step of the treble middle line (B4).
pub const MIDDLE_LINE_STEP: i32 = 4;

/// Stem direction for a chord (list of head steps): the note farthest from the
/// middle line decides; ties go down (standard rule).  Returns true = stem up.
pub fn stem_up(steps: &[i32]) -> bool {
    let mut best = (0, 0); // (distance, signed offset)
    for &s in steps {
        let off = s - MIDDLE_LINE_STEP;
        let dist = off.abs();
        if dist > best.0 {
            best = (dist, off);
        }
    }
    best.1 < 0
}

/// Group event indices into beams: maximal runs of beamed values (eighth or
/// shorter) that fall within the same beat (quarter-note window).  A group of
/// one is returned too — the renderer draws it flagged instead of beamed.
pub fn beam_groups(starts: &[f32], values: &[NoteValue]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut cur: Vec<usize> = Vec::new();
    let mut cur_beat: i32 = 0;
    for (i, (&st, &v)) in starts.iter().zip(values.iter()).enumerate() {
        if v.beams() == 0 {
            if !cur.is_empty() {
                groups.push(std::mem::take(&mut cur));
            }
            continue;
        }
        let beat = (st + 1e-3).floor() as i32;
        if !cur.is_empty() && beat != cur_beat {
            groups.push(std::mem::take(&mut cur));
        }
        cur_beat = beat;
        cur.push(i);
    }
    if !cur.is_empty() {
        groups.push(cur);
    }
    groups
}

/// Parse a time-signature string like "3/4" into (beats, beat_unit).
pub fn parse_time_sig(s: &str) -> (u32, u32) {
    let mut parts = s.split('/');
    let top = parts.next().and_then(|p| p.trim().parse().ok()).unwrap_or(3);
    let bot = parts.next().and_then(|p| p.trim().parse().ok()).unwrap_or(4);
    (top.max(1), bot.max(1))
}

/// Rhythmic rests implied by gaps in a measure: leading silence before the
/// first attack and inner gaps between an event's end and the next attack.
/// Returns (beat_position_of_rest, value).  Trailing silence is not filled.
pub fn rests_for_gaps(starts: &[f32], durs: &[f32]) -> Vec<(f32, NoteValue)> {
    let mut rests = Vec::new();
    let mut push_gap = |from: f32, to: f32| {
        let gap = to - from;
        if gap >= 0.35 {
            let v = quantize_rest(gap);
            rests.push((from + gap * 0.35, v));
        }
    };
    if let Some(&first) = starts.first() {
        push_gap(0.0, first);
    }
    for i in 0..starts.len().saturating_sub(1) {
        let end = starts[i] + durs.get(i).copied().unwrap_or(0.0);
        push_gap(end, starts[i + 1]);
    }
    rests
}

fn quantize_rest(gap: f32) -> NoteValue {
    if gap >= 2.6 {
        NoteValue::Whole
    } else if gap >= 1.6 {
        NoteValue::Half
    } else if gap >= 0.8 {
        NoteValue::Quarter
    } else {
        NoteValue::Eighth
    }
}

// ------------------------------------------------- shared glyph geometry ---
// The shapes below are the *single definition* of the clef, rests and flags:
// both the live GUI and the headless preview rasterize these same paths, so a
// preview PNG shows exactly what the app draws (modulo rasterization).

/// 2D point in staff spaces.  +x = right, +y = DOWN (screen convention).
pub type Pt = (f32, f32);

/// A polyline stroke (a glyph part).
pub type StrokePath = Vec<Pt>;

/// Treble (G) clef, origin (0,0) = centre of the G line (2nd line from bottom).
/// +y is down, units are staff spaces.  The staff lines sit at y = -3..=+1.
#[derive(Clone, Debug)]
pub struct ClefPaths {
    pub main: StrokePath,
    pub spiral: StrokePath,
    pub top_hook: StrokePath,
    pub tail: StrokePath,
}

pub fn treble_clef() -> ClefPaths {
    // Main stroke: from the tail (below the staff) rising to above the staff,
    // leaning slightly left near the top.
    let mut main = Vec::new();
    for i in 0..=60 {
        let t = i as f32 / 60.0;
        let y = 3.6 - 7.0 * t;
        let x = 0.05 - 0.30 * t * t;
        main.push((x, y));
    }
    // Spiral wrapping the G line (2 full turns, growing outward).
    let mut spiral = Vec::new();
    for i in 0..=160 {
        let t = i as f32 / 160.0;
        let ang = -std::f32::consts::FRAC_PI_2 + t * 2.0 * std::f32::consts::TAU;
        let r = 0.08 + t * 0.78;
        spiral.push((-0.05 + ang.cos() * r, 0.0 + ang.sin() * r));
    }
    // Top hook: a cap curling over to the right.
    let mut top_hook = Vec::new();
    for i in 0..=28 {
        let t = i as f32 / 28.0;
        let ang = 170.0_f32.to_radians() + t * 210.0_f32.to_radians();
        top_hook.push((0.0 + ang.cos() * 0.55, -2.9 + ang.sin() * 0.55));
    }
    // Descender tail: a small curl below the staff starting at the main base.
    let mut tail = Vec::new();
    let (sx, sy) = (0.05, 3.6);
    let r = 0.42;
    let start_ang = 60.0_f32.to_radians();
    let (ccx, ccy) = (sx - r * start_ang.cos(), sy - r * start_ang.sin());
    for i in 0..=40 {
        let t = i as f32 / 40.0;
        let ang = start_ang + t * 260.0_f32.to_radians();
        tail.push((ccx + r * ang.cos(), ccy + r * ang.sin()));
    }
    ClefPaths { main, spiral, top_hook, tail }
}

/// Eighth rest: a slash stroke plus a dot.  Origin = staff middle line.
#[derive(Clone, Debug)]
pub struct EighthRest {
    pub slash: StrokePath,
    pub dot: Pt,
    pub dot_r: f32,
}

pub fn eighth_rest() -> EighthRest {
    EighthRest {
        slash: vec![(-0.15, -0.1), (0.05, 0.45), (0.35, 1.25)],
        dot: (0.0, -0.55),
        dot_r: 0.30,
    }
}

/// Quarter rest: a vertical zig-zag.  Origin = staff middle line.
pub fn quarter_rest() -> StrokePath {
    vec![
        (-0.45, -1.65),
        (-0.05, -1.35),
        (0.38, -0.55),
        (-0.34, 0.25),
        (0.30, 1.05),
        (-0.10, 1.55),
        (-0.38, 1.70),
    ]
}

/// Flag hook for a lone beamed note, drawn from the stem tip.  `up` = stem-up.
pub fn flag_hook(up: bool) -> StrokePath {
    if up {
        vec![(0.0, 0.0), (0.42, 0.42), (0.55, 0.95), (0.42, 1.45)]
    } else {
        vec![(0.0, 0.0), (0.42, -0.42), (0.55, -0.95), (0.42, -1.45)]
    }
}

/// Notehead radii in staff spaces (rx, ry).
pub fn head_radii() -> (f32, f32) {
    (0.44, 0.33)
}

/// Standard stem length in staff spaces (an octave).
pub fn stem_len() -> f32 {
    3.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantize_boundaries() {
        assert_eq!(quantize(3.0), NoteValue::Whole);
        assert_eq!(quantize(2.0), NoteValue::Half);
        assert_eq!(quantize(1.0), NoteValue::Quarter);
        assert_eq!(quantize(0.5), NoteValue::Eighth);
        assert_eq!(quantize(0.45), NoteValue::Eighth);
        assert_eq!(quantize(0.25), NoteValue::Sixteenth);
        assert_eq!(quantize(0.1), NoteValue::Sixteenth);
    }

    #[test]
    fn staff_steps_match_treble_clef() {
        // Written pitches: E4 bottom line .. F5 top line.
        assert_eq!(step_of_written(64), 0); // E4
        assert_eq!(step_of_written(65), 1); // F4
        assert_eq!(step_of_written(67), 2); // G4
        assert_eq!(step_of_written(71), 4); // B4 middle line
        assert_eq!(step_of_written(77), 8); // F5 top line
        // Sharps sit on their natural line/space.
        assert_eq!(step_of_written(66), 1); // F#4 on the F line
        // Sounding guitar pitches transpose up an octave onto the staff.
        assert_eq!(step_of_sounding(52), 0); // sounding E3 -> written E4
        assert_eq!(step_of_sounding(40), -7); // sounding E2 -> ledger below
        assert_eq!(step_of_sounding(38), -8); // drop-D D2 -> 4th ledger line
    }

    #[test]
    fn ledger_rules() {
        assert!(ledger_steps(4).is_empty());
        assert!(ledger_steps(0).is_empty());
        assert!(ledger_steps(8).is_empty());
        assert_eq!(ledger_steps(-2), vec![-2]);
        assert_eq!(ledger_steps(-7), vec![-6, -4, -2]); // E3 hangs below 3 ledgers
        assert_eq!(ledger_steps(-8), vec![-8, -6, -4, -2]); // D3 sits on the 4th
        assert_eq!(ledger_steps(10), vec![10]);
        assert_eq!(ledger_steps(12), vec![12, 10]);
    }

    #[test]
    fn stem_direction_follows_middle_line() {
        assert!(stem_up(&[0])); // low note: stem up
        assert!(!stem_up(&[8])); // high note: stem down
        assert!(!stem_up(&[4])); // middle line: down by convention
        assert!(stem_up(&[0, 2])); // chord, both below: up
        assert!(!stem_up(&[2, 8])); // chord, farthest above: down
    }

    #[test]
    fn beams_pair_eighths_per_beat() {
        // Six eighth notes across 3/4: pairs on beats 0, 1, 2.
        let starts = [0.0, 0.5, 1.0, 1.5, 2.0, 2.5];
        let values = [NoteValue::Eighth; 6];
        assert_eq!(beam_groups(&starts, &values), vec![vec![0, 1], vec![2, 3], vec![4, 5]]);
        // A quarter breaks the beam run.
        let starts = [0.0, 0.5, 1.0, 2.0];
        let values = [NoteValue::Eighth, NoteValue::Eighth, NoteValue::Quarter, NoteValue::Eighth];
        assert_eq!(beam_groups(&starts, &values), vec![vec![0, 1], vec![3]]);
    }

    #[test]
    fn rests_fill_real_gaps_only() {
        // Dense arpeggio: no gaps, no rests.
        let starts = [0.0, 0.5, 1.0, 1.5, 2.0, 2.5];
        let durs = [0.5; 6];
        assert!(rests_for_gaps(&starts, &durs).is_empty());
        // A pickup-style leading gap and an inner gap produce rests.
        let starts = [1.0, 2.0];
        let durs = [0.5, 0.5];
        let rests = rests_for_gaps(&starts, &durs);
        assert_eq!(rests.len(), 2);
        assert_eq!(rests[0].1, NoteValue::Quarter);
    }

    #[test]
    fn time_sig_parses() {
        assert_eq!(parse_time_sig("3/4"), (3, 4));
        assert_eq!(parse_time_sig("6/8"), (6, 8));
        assert_eq!(parse_time_sig(""), (3, 4));
    }

    #[test]
    fn clef_wraps_g_line_and_spans_staff() {
        let c = treble_clef();
        // Main stroke runs from below the staff to above it.
        let ys: Vec<f32> = c.main.iter().map(|p| p.1).collect();
        assert!(ys.iter().cloned().fold(f32::INFINITY, f32::min) < -3.0);
        assert!(ys.iter().cloned().fold(f32::NEG_INFINITY, f32::max) > 1.0);
        // Spiral is centred on the G line (y = 0): mean |y| small, and it
        // extends both above and below.
        let n = c.spiral.len() as f32;
        let mean_y: f32 = c.spiral.iter().map(|p| p.1).sum::<f32>() / n;
        assert!(mean_y.abs() < 0.6, "spiral mean y = {mean_y}");
        // The coil wraps the G line well past half a space on both sides.
        assert!(c.spiral.iter().any(|p| p.1 < -0.5));
        assert!(c.spiral.iter().any(|p| p.1 > 0.6));
        // All parts are non-trivial polylines.
        assert!(c.main.len() > 20 && c.spiral.len() > 50);
        assert!(!c.top_hook.is_empty() && !c.tail.is_empty());
    }

    #[test]
    fn rest_glyphs_have_sensible_extent() {
        let e = eighth_rest();
        assert_eq!(e.slash.len(), 3);
        assert!(e.dot_r > 0.15 && e.dot_r < 0.5);
        let q = quarter_rest();
        assert!(q.len() >= 5);
        let min_y = q.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
        let max_y = q.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
        assert!(min_y < -1.0 && max_y > 1.0);
        assert_eq!(flag_hook(true).len(), 4);
    }
}
