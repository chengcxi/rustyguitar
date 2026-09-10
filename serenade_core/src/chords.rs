//! Reference chord dictionary for the app's reference-tone picker.
//!
//! The common open-voicing guitar chords: every root A–G in major, minor and
//! dominant-7 form.  Each voicing lists the fretted strings (muted strings are
//! simply omitted) in low-to-high order (6th → 1st attack order).
//! Pitches are standard-tuning MIDI numbers via [`GuitarTuning::STANDARD`](crate::notes::GuitarTuning).

use crate::notes::GuitarTuning;

/// One reference chord: a display name plus its fretted notes.
#[derive(Clone, Copy, Debug)]
pub struct RefChord {
    pub name: &'static str,
    /// (string 1..=6, fret), low string first.  `string` uses tab numbering:
    /// 1 = high e … 6 = low E.
    pub notes: &'static [(u8, u8)],
}

impl RefChord {
    /// The chord tones as (string, fret, MIDI) under standard tuning.
    pub fn midis(&self) -> Vec<(u8, u8, i16)> {
        self.notes
            .iter()
            .map(|&(s, f)| (s, f, GuitarTuning::STANDARD.open_of(s) + f as i16))
            .collect()
    }

    /// Compact shape text, strings 6th → 1st, e.g. `"022100"` (`'x'` = muted).
    pub fn shape(&self) -> String {
        let mut out = String::with_capacity(6);
        for s in (1u8..=6).rev() {
            match self.notes.iter().find(|&&(ns, _)| ns == s) {
                Some(&(_, f)) => out.push(char::from_digit(f as u32, 10).unwrap_or('?')),
                None => out.push('x'),
            }
        }
        out
    }
}

/// All 21 reference chords: A, Am, A7, B, Bm, B7 … G, Gm, G7.
pub const ALL: [RefChord; 21] = [
    RefChord { name: "A major", notes: &[(5, 0), (4, 2), (3, 2), (2, 2), (1, 0)] },
    RefChord { name: "A minor", notes: &[(5, 0), (4, 2), (3, 2), (2, 1), (1, 0)] },
    RefChord { name: "A7", notes: &[(5, 0), (4, 2), (3, 0), (2, 2), (1, 0)] },
    RefChord { name: "B major", notes: &[(5, 2), (4, 4), (3, 4), (2, 4), (1, 2)] },
    RefChord { name: "B minor", notes: &[(5, 2), (4, 4), (3, 4), (2, 3), (1, 2)] },
    RefChord { name: "B7", notes: &[(5, 2), (4, 1), (3, 2), (2, 0), (1, 2)] },
    RefChord { name: "C major", notes: &[(5, 3), (4, 2), (3, 0), (2, 1), (1, 0)] },
    RefChord { name: "C minor", notes: &[(5, 3), (4, 5), (3, 5), (2, 4), (1, 3)] },
    RefChord { name: "C7", notes: &[(5, 3), (4, 2), (3, 3), (2, 1), (1, 0)] },
    RefChord { name: "D major", notes: &[(4, 0), (3, 2), (2, 3), (1, 2)] },
    RefChord { name: "D minor", notes: &[(4, 0), (3, 2), (2, 3), (1, 1)] },
    RefChord { name: "D7", notes: &[(4, 0), (3, 2), (2, 1), (1, 2)] },
    RefChord { name: "E major", notes: &[(6, 0), (5, 2), (4, 2), (3, 1), (2, 0), (1, 0)] },
    RefChord { name: "E minor", notes: &[(6, 0), (5, 2), (4, 2), (3, 0), (2, 0), (1, 0)] },
    RefChord { name: "E7", notes: &[(6, 0), (5, 2), (4, 0), (3, 1), (2, 0), (1, 0)] },
    RefChord { name: "F major", notes: &[(6, 1), (5, 3), (4, 3), (3, 2), (2, 1), (1, 1)] },
    RefChord { name: "F minor", notes: &[(6, 1), (5, 3), (4, 3), (3, 1), (2, 1), (1, 1)] },
    RefChord { name: "F7", notes: &[(6, 1), (5, 3), (4, 1), (3, 2), (2, 1), (1, 1)] },
    RefChord { name: "G major", notes: &[(6, 3), (5, 2), (4, 0), (3, 0), (2, 0), (1, 3)] },
    RefChord { name: "G minor", notes: &[(6, 3), (5, 5), (4, 5), (3, 3), (2, 3), (1, 3)] },
    RefChord { name: "G7", notes: &[(6, 3), (5, 2), (4, 0), (3, 0), (2, 0), (1, 1)] },
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn root_pc(name: &str) -> i16 {
        match name.chars().next().unwrap() {
            'A' => 9,
            'B' => 11,
            'C' => 0,
            'D' => 2,
            'E' => 4,
            'F' => 5,
            'G' => 7,
            r => panic!("unexpected root {r}"),
        }
    }

    #[test]
    fn has_all_roots_and_forms_in_order() {
        let names: Vec<&str> = ALL.iter().map(|c| c.name).collect();
        let mut expect = Vec::new();
        for r in ["A", "B", "C", "D", "E", "F", "G"] {
            expect.push(format!("{r} major"));
            expect.push(format!("{r} minor"));
            expect.push(format!("{r}7"));
        }
        assert_eq!(names, expect.iter().map(|s| s.as_str()).collect::<Vec<_>>());
    }

    #[test]
    fn voicings_are_valid_guitar_shapes() {
        for c in ALL {
            let midis = c.midis();
            assert!(midis.len() >= 3, "{} has fewer than 3 notes", c.name);
            let mut strings = HashSet::new();
            for &(s, f, m) in &midis {
                assert!((1..=6).contains(&s), "{}: string {s} out of range", c.name);
                assert!(strings.insert(s), "{}: string {s} used twice", c.name);
                assert!(f <= 5, "{}: fret {f} is no open voicing", c.name);
                assert!((40..=72).contains(&m), "{}: midi {m} outside guitar range", c.name);
            }
            // low string first (strum order 6th → 1st)
            let order: Vec<u8> = midis.iter().map(|&(s, _, _)| s).collect();
            let mut sorted = order.clone();
            sorted.sort_by(|a, b| b.cmp(a));
            assert_eq!(order, sorted, "{}: notes not in 6→1 attack order", c.name);
        }
    }

    #[test]
    fn chord_qualities_are_correct() {
        for c in ALL {
            let pcs: HashSet<i16> = c.midis().iter().map(|&(_, _, m)| m.rem_euclid(12)).collect();
            let root = root_pc(c.name);
            assert!(pcs.contains(&root), "{}: root missing", c.name);
            if c.name.ends_with(" major") {
                assert!(pcs.contains(&(root + 4).rem_euclid(12)), "{}: major third missing", c.name);
            } else if c.name.ends_with(" minor") {
                assert!(pcs.contains(&(root + 3).rem_euclid(12)), "{}: minor third missing", c.name);
            } else if c.name.ends_with('7') {
                assert!(pcs.contains(&(root + 4).rem_euclid(12)), "{}: major third missing", c.name);
                assert!(pcs.contains(&(root + 10).rem_euclid(12)), "{}: minor seventh missing", c.name);
            } else {
                panic!("unexpected chord name {}", c.name);
            }
        }
    }

    #[test]
    fn spot_check_famous_shapes() {
        let shape = |name| ALL.iter().find(|c| c.name == name).unwrap().shape();
        assert_eq!(shape("E major"), "022100");
        assert_eq!(shape("A minor"), "x02210");
        assert_eq!(shape("G major"), "320003");
        assert_eq!(shape("D7"), "xx0212");
        assert_eq!(shape("E7"), "020100");
    }
}
