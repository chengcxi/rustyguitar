//! Data model for a piece of guitar music: a `Song` of `Measure`s, each holding
//! an ordered list of `Event`s (a beat as played — a note or a chord) with their
//! `Note`s and the teaching/instruction text.

use serde::{Deserialize, Serialize};

/// A single note on the fretboard.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    /// Guitar string, 1 = high e ... 6 = low E.  (Same numbering as tab staffs.)
    pub string: u8,
    /// Fret number, 0 = open string.
    pub fret: u8,
    /// MIDI pitch number (middle C = 60).
    pub midi: i16,
    /// Pitch name, e.g. "A3".
    pub name: String,
    /// Suggested left-hand finger: "1".."4" or "open".
    #[serde(default)]
    pub finger: String,
}

/// One playable beat: a note or a simultaneous chord together with its timing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Onset in beats from the start of its measure.
    pub start: f32,
    /// Duration in beats.
    pub dur: f32,
    /// The notes that sound on this beat (1 = single note, >1 = chord).
    pub notes: Vec<Note>,
    /// Plain-English instruction for how to play this beat.
    #[serde(default)]
    pub howto: String,
    /// The MIDI pitch of the melody/highest note — used as the pitch-check target.
    #[serde(default)]
    pub detect_midi: i16,
}

impl Event {
    /// The single pitch the app listens for when the player plays this beat.
    pub fn target_pitch(&self) -> i16 {
        if self.detect_midi != 0 {
            self.detect_midi
        } else {
            self.notes.iter().map(|n| n.midi).max().unwrap_or(69)
        }
    }
}

/// A measure of the piece.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Measure {
    /// 1-based measure number as printed on the sheet.
    pub num: u32,
    /// The events inside this measure, already ordered by onset.
    pub events: Vec<Event>,
}

impl Measure {
    /// Total length of the measure in beats.
    pub fn length(&self) -> f32 {
        self.events.iter().map(|e| e.dur).sum()
    }
}

/// A whole piece of music.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Song {
    pub title: String,
    pub composer: String,
    pub arrangement: String,
    pub key: String,
    pub time_signature: String,
    pub measures: Vec<Measure>,
}

impl Song {
    /// Total duration in beats.
    pub fn total_beats(&self) -> f32 {
        self.measures.iter().map(|m| m.length()).sum()
    }

    /// Flattened, time-ordered list of (absolute_beat, &Event) so the playback
    /// engine can advance through the whole piece in order.
    pub fn timeline(&self) -> Vec<(f32, &Event)> {
        let mut out = Vec::new();
        let mut beat = 0.0_f32;
        for m in &self.measures {
            for ev in &m.events {
                out.push((beat + ev.start, ev));
            }
            beat += m.length();
        }
        out
    }

    /// Convert a song model from JSON (the format the `extract` CLI and the
    /// bundled generator produce).
    pub fn from_json(json: &str) -> Result<Song, serde_json::Error> {
        serde_json::from_str(json)
    }

    /// Pitch (Hz) for a MIDI note, from the central note database.
    pub fn midi_to_hz(midi: i16) -> f64 {
        crate::notes::midi_to_hz(midi)
    }

    /// Fetch the note database record for a MIDI pitch.
    pub fn note_info(midi: i16) -> crate::notes::NoteInfo {
        crate::notes::note(midi)
    }
}
