//! An internal, authoritative database of musical notes.
//!
//! This is the single source of truth the app uses to name notes, to convert
//! between pitch names / MIDI numbers / frequencies, and to reason about the
//! guitar fretboard.  Keeping it here (rather than scattering ad-hoc helpers)
//! guarantees that the PDF scanner, the notation renderer, the reference tone
//! and the pitch checker all agree on every note.

/// Lowest / highest MIDI note we reason about (full 128-note MIDI range).
pub const MIDI_MIN: i16 = 0;
pub const MIDI_MAX: i16 = 127;

/// Reference pitch: A4 = 440 Hz (MIDI 69).
pub const A4: i16 = 69;

const SHARP_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
const FLAT_NAMES: [&str; 12] = [
    "C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B",
];

/// Standard classical-guitar tuning: string index 1 = high e ... 6 = low E.
/// Each entry is the open-string MIDI pitch.
pub const GUITAR_OPEN_MIDI: [i16; 6] = [64, 59, 55, 50, 45, 40];
/// Human-readable names for the six strings (1 = high e).
pub const GUITAR_STRING_NAMES: [&str; 6] = ["high e", "B", "G", "D", "A", "low E"];
/// Frets we consider playable on a standard guitar.
pub const MAX_FRET: u8 = 24;

/// A guitar tuning: the open-string MIDI pitch for string 1..6.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuitarTuning {
    pub open_midi: [i16; 6],
    /// optional display name, e.g. "drop D".
    pub name: &'static str,
}

impl GuitarTuning {
    /// Standard tuning: E A D G B E, string 6 = low E2.
    pub const STANDARD: GuitarTuning = GuitarTuning {
        open_midi: GUITAR_OPEN_MIDI,
        name: "standard",
    };
    /// Drop-D scordatura ("⑥ = D"): the low 6th string is dropped a whole step
    /// from E2 to D2, so open string 6 = D2 (MIDI 38).
    pub const DROP_D: GuitarTuning = GuitarTuning {
        open_midi: [64, 59, 55, 50, 45, 38],
        name: "drop D",
    };

    pub fn open_of(&self, string_1based: u8) -> i16 {
        *self
            .open_midi
            .get((string_1based as usize).saturating_sub(1))
            .unwrap_or(&40)
    }

    /// Open a marker like "6 = D", "⑥ = D", "= D", or "drop D" into a tuning.
    /// Some engravings encode the circled-6 glyph as an empty/invisible run, so
    /// the marker textualises simply as "= D"; that also indicates the 6th
    /// string is tuned to D.  Returns `Some(DROP_D)` when detected.
    pub fn from_scordatura_marker(text: &str) -> Option<GuitarTuning> {
        let t = text.to_ascii_uppercase().replace('⑥', "6").replace('⑯', "6");
        let trimmed = t.trim();
        let says_6 = trimmed.contains('6');
        let says_d = trimmed.contains('D');
        // "= D" on its own (circled-6 decodes to nothing) OR explicit "6 = D" /
        // "6=D" / "drop d".
        let eq_d = trimmed.replace(' ', "").ends_with("=D") && trimmed.contains('=');
        let is_drop = trimmed.contains("DROP") || trimmed.contains("DROP D");
        if says_6 && says_d && trimmed.contains('=') && eq_d {
            return Some(GuitarTuning::DROP_D);
        }
        if eq_d {
            return Some(GuitarTuning::DROP_D);
        }
        if is_drop && says_d {
            return Some(GuitarTuning::DROP_D);
        }
        None
    }
}

/// Everything we know about a single note.
#[derive(Clone, Debug, PartialEq)]
pub struct NoteInfo {
    /// MIDI number (middle C = 60).
    pub midi: i16,
    /// Name using sharps, e.g. "A3", "C#4".
    pub name: String,
    /// Name using flats, e.g. "Bb3".
    pub flat_name: String,
    /// Frequency in Hz (equal temperament, A4 = 440).
    pub hz: f64,
}

/// Look up the full info for a MIDI note.
pub fn note(midi: i16) -> NoteInfo {
    let midi = midi.clamp(MIDI_MIN, MIDI_MAX);
    let pc = midi.rem_euclid(12) as usize;
    let octave = midi / 12 - 1;
    NoteInfo {
        midi,
        name: format!("{}{}", SHARP_NAMES[pc], octave),
        flat_name: format!("{}{}", FLAT_NAMES[pc], octave),
        hz: midi_to_hz(midi),
    }
}

/// Returns the *sharp* pitch name for a MIDI note, e.g. "A3", "F#4".
pub fn midi_to_name(midi: i16) -> String {
    note(midi).name
}

/// Returns the *flat* pitch name for a MIDI note.
pub fn midi_to_flat_name(midi: i16) -> String {
    note(midi).flat_name
}

/// Equal-temperament frequency of a MIDI note (A4 = 440 Hz).
pub fn midi_to_hz(midi: i16) -> f64 {
    440.0 * 2.0_f64.powf((midi as f64 - A4 as f64) / 12.0)
}

/// Nearest MIDI note to a frequency in Hz.
pub fn hz_to_midi(hz: f64) -> i16 {
    if hz <= 0.0 {
        return 0;
    }
    let n = 69.0 + 12.0 * (hz / 440.0).log2();
    n.round() as i16
}

/// Nearest pitch name to a frequency in Hz.
pub fn hz_to_name(hz: f64) -> String {
    midi_to_name(hz_to_midi(hz))
}

/// Parse a pitch name (e.g. "A3", "C#4", "Bb2") to a MIDI number.
pub fn name_to_midi(name: &str) -> Option<i16> {
    let name = name.trim();
    let mut chars = name.chars().peekable();
    let letter = chars.next()?.to_ascii_uppercase();
    let base = match letter {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let mut pc = base;
    let mut next = chars.peek().copied();
    while matches!(next, Some('#')) || matches!(next, Some('b')) {
        match next {
            Some('#') => pc += 1,
            Some('b') => pc -= 1,
            _ => break,
        }
        chars.next();
        next = chars.peek().copied();
    }
    let octave: i32 = chars.collect::<String>().parse().ok()?;
    let midi = (octave + 1) * 12 + pc;
    Some(midi as i16)
}

/// A position on the guitar fretboard that produces a pitch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuitarPosition {
    /// String, 1 = high e ... 6 = low E.
    pub string: u8,
    /// Fret, 0 = open string.
    pub fret: u8,
    /// The resulting MIDI pitch.
    pub midi: i16,
}

impl GuitarPosition {
    /// The pitch name this (string, fret) produces.
    pub fn name(&self) -> String {
        midi_to_name(self.midi)
    }
}

/// Every playable (string, fret) position under a given tuning.
pub fn all_guitar_positions_tuned(tuning: GuitarTuning) -> impl Iterator<Item = GuitarPosition> {
    (0..6).flat_map(move |si| {
        let open = tuning.open_midi[si];
        (0..=MAX_FRET).map(move |fret| GuitarPosition {
            string: si as u8 + 1,
            fret,
            midi: open + fret as i16,
        })
    })
}

/// Every playable position under standard tuning.
pub fn all_guitar_positions() -> impl Iterator<Item = GuitarPosition> {
    all_guitar_positions_tuned(GuitarTuning::STANDARD)
}

/// All (string, fret) positions that produce a given MIDI pitch.
pub fn positions_for_midi(midi: i16) -> Vec<GuitarPosition> {
    all_guitar_positions().filter(|p| p.midi == midi).collect()
}

/// The natural (open-string or first-position) way to play a pitch under a tuning,
/// favouring lower strings / frets — useful for a suggested fingering.
pub fn best_position_for_midi_tuned(midi: i16, tuning: GuitarTuning) -> Option<GuitarPosition> {
    all_guitar_positions_tuned(tuning)
        .filter(|p| p.midi == midi)
        .min_by_key(|p| (p.string, p.fret))
}

/// The natural way to play a pitch under standard tuning.
pub fn best_position_for_midi(midi: i16) -> Option<GuitarPosition> {
    best_position_for_midi_tuned(midi, GuitarTuning::STANDARD)
}

/// Freq → MIDI and back, rounded to the nearest cent value (for tolerance math).
pub fn hz_of_midi(midi: i16) -> f64 {
    midi_to_hz(midi)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a4_is_440() {
        assert!((midi_to_hz(69) - 440.0).abs() < 1e-9);
    }

    #[test]
    fn names_roundtrip() {
        for midi in [60, 61, 69, 81, 40, 52] {
            let n = midi_to_name(midi);
            assert_eq!(name_to_midi(&n), Some(midi), "name {n} should map back");
        }
    }

    #[test]
    fn guitar_open_strings() {
        assert_eq!(GUITAR_OPEN_MIDI, [64, 59, 55, 50, 45, 40]);
        // open A (string 5) -> A2
        let g = GuitarPosition { string: 5, fret: 0, midi: 45 };
        assert_eq!(g.name(), "A2");
    }

    #[test]
    fn positions_lookup() {
        // A2 can be played open on string 5.
        let pos = positions_for_midi(45);
        assert!(pos.iter().any(|p| p.string == 5 && p.fret == 0));
        // high e open -> E4
        let e = positions_for_midi(64);
        assert!(e.iter().any(|p| p.string == 1 && p.fret == 0));
    }

    #[test]
    fn notes_are_plain_octave() {
        assert_eq!(midi_to_name(60), "C4");
        assert_eq!(midi_to_name(61), "C#4");
    }

    #[test]
    fn drop_d_tuning_reads_correctly() {
        let tun = GuitarTuning::DROP_D;
        // open string 6 = D2
        assert_eq!(tun.open_of(6), 38);
        assert_eq!(GuitarPosition { string: 6, fret: 0, midi: tun.open_of(6) }.name(), "D2");
        assert_eq!(GuitarPosition { string: 6, fret: 3, midi: 41 }.name(), "F2");
        // other strings unchanged
        assert_eq!(tun.open_of(5), 45);
        assert_eq!(tun.open_of(1), 64);
        assert_eq!(GuitarTuning::STANDARD.open_of(6), 40);
    }

    #[test]
    fn detects_drop_d_markers() {
        assert_eq!(GuitarTuning::from_scordatura_marker("⑥ = D"), Some(GuitarTuning::DROP_D));
        assert_eq!(GuitarTuning::from_scordatura_marker("6=D"), Some(GuitarTuning::DROP_D));
        assert_eq!(GuitarTuning::from_scordatura_marker("= D"), Some(GuitarTuning::DROP_D));
        assert_eq!(GuitarTuning::from_scordatura_marker("drop D"), Some(GuitarTuning::DROP_D));
        assert_eq!(GuitarTuning::from_scordatura_marker("Moderato"), None);
    }
}
