use std::path::Path;
use std::time::Instant;

use egui::{Color32, RichText};
use serenade_tutor::chords;
use serenade_tutor::data::schubert_serenade;
use serenade_tutor::extract;
use serenade_tutor::model::{Song, Event};
use serenade_tutor::notes;
use serenade_tutor::pitch;

use crate::audio::{Mic, Synth};
use crate::sheet::{DrawOpts, ViewMode};

struct TimelineEntry {
    start: f32,
    end: f32,
    measure: usize,
    event: usize,
}

/// How the reference tone articulates multi-note sonorities.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Articulation {
    /// All notes at once, like a classical guitarist's fingerpick.  Correct
    /// for this fingerstyle piece, and the default.
    Pick,
    /// Strings staggered top-to-bottom, for passages the tab marks strummed.
    Strum,
}

/// Effective per-string stagger in milliseconds for an articulation mode.
fn articulation_stagger(mode: Articulation, strum_ms: f32) -> f32 {
    match mode {
        Articulation::Pick => 0.0,
        Articulation::Strum => strum_ms.max(0.0),
    }
}

/// Per-string reference-tone tuner: mute the string and/or fine-tune it in
/// cents.  Applies to the reference tone only (never to pitch feedback).
#[derive(Clone, Copy)]
struct StringTuner {
    mute: bool,
    cents: f32,
}

impl Default for StringTuner {
    fn default() -> Self {
        StringTuner { mute: false, cents: 0.0 }
    }
}

pub struct App {
    song: Song,
    timeline: Vec<TimelineEntry>,
    cur: usize,

    playing: bool,
    pace: f32,
    position_beats: f32,
    last_frame: Instant,

    mode: ViewMode,
    hide: bool,

    mic: Mic,
    synth: Synth,
    mic_on: bool,
    ref_tone: bool,
    /// Fixed reference chord (`None` = follow the piece's current notes).
    ref_chord: Option<usize>,
    /// Strum stagger between strings, in milliseconds.
    strum_ms: f32,
    /// Pick (simultaneous, the default) or strum (staggered) articulation.
    articulation: Articulation,
    /// Per-string tuners, indexed by string-1 (0 = high e … 5 = low E).
    tuners: [StringTuner; 6],
    /// 3-band tone control for the reference sound, in dB (flat = 0).
    tone_bass: f32,
    tone_mid: f32,
    tone_treble: f32,
    /// Pluck excitation: softness 0..1 (0 = bright snap) and attack level.
    pick_softness: f32,
    pick_level: f32,

    feedback: Option<bool>,
    last_pitch: Option<f64>,
    last_pitch_time: Instant,
    pitch_tolerance_cents: f32,

    path_input: String,
    status: Option<String>,
    /// A native file-picker dialog running in a background thread, if any.
    browse_rx: Option<std::sync::mpsc::Receiver<String>>,
}

impl App {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let song = schubert_serenade();
        let timeline = build_timeline(&song);
        let mic = Mic::new();
        let synth = Synth::new();
        App {
            song,
            cur: 0,
            timeline,
            playing: false,
            pace: 1.0,
            position_beats: 0.0,
            last_frame: Instant::now(),
            mode: ViewMode::SheetAndTab,
            hide: false,
            mic,
            synth,
            mic_on: false,
            ref_tone: false,
            ref_chord: None,
            strum_ms: 12.0,
            articulation: Articulation::Pick,
            tuners: [StringTuner::default(); 6],
            tone_bass: 0.0,
            tone_mid: 0.0,
            tone_treble: 0.0,
            pick_softness: 0.7,
            pick_level: 0.9,
            feedback: None,
            last_pitch: None,
            last_pitch_time: Instant::now() - std::time::Duration::from_secs(5),
            pitch_tolerance_cents: 70.0,
            path_input: String::new(),
            status: Some("Loaded the bundled example: Schubert's Serenade.".to_string()),
            browse_rx: None,
        }
    }

    /// Index of the timeline entry currently under `position_beats`.
    fn index_at(&self, beat: f32) -> usize {
        if self.timeline.is_empty() {
            return 0;
        }
        if beat < self.timeline[0].start {
            return 0;
        }
        if let Some(last) = self.timeline.last() {
            if beat >= last.end {
                return self.timeline.len() - 1;
            }
        }
        let mut idx = 0;
        for (i, e) in self.timeline.iter().enumerate() {
            if beat >= e.start {
                idx = i;
            } else {
                break;
            }
        }
        idx
    }

    fn current_entry(&self) -> Option<&TimelineEntry> {
        self.timeline.get(self.cur)
    }

    fn current_event(&self) -> Option<&Event> {
        let e = self.current_entry()?;
        self.song.measures.get(e.measure)?.events.get(e.event)
    }

    fn on_note_change(&mut self) {
        // Arm the reference tone for the new chord.
        self.update_ref_chord();
    }

    /// The reference sonority as (string, MIDI) pairs: either the selected
    /// fixed chord or the piece's current beat.
    fn reference_notes(&self) -> Vec<(u8, i16)> {
        if let Some(idx) = self.ref_chord {
            return chords::ALL
                .get(idx)
                .map(|c| c.midis().into_iter().map(|(s, _, m)| (s, m)).collect())
                .unwrap_or_default();
        }
        match self.current_event() {
            Some(ev) => ev.notes.iter().map(|n| (n.string, n.midi)).collect(),
            None => Vec::new(),
        }
    }

    /// Reference frequencies with the per-string tuners applied (muted strings
    /// dropped, detune in cents applied), ordered low → high for a down-strum.
    fn reference_freqs(&self) -> Vec<f64> {
        let mut v: Vec<f64> = self
            .reference_notes()
            .into_iter()
            .filter_map(|(string, midi)| {
                if !(1..=6).contains(&string) {
                    return None;
                }
                let tuner = &self.tuners[(string - 1) as usize];
                if tuner.mute {
                    return None;
                }
                let hz = Song::midi_to_hz(midi) * 2f64.powf(tuner.cents as f64 / 1200.0);
                Some(hz)
            })
            .collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        v
    }

    /// Send the reference frequencies to the reference-tone engine so it plays
    /// a guitar chord (one plucked string per note).
    fn update_ref_chord(&mut self) {
        if !self.ref_tone {
            return;
        }
        let freqs = self.reference_freqs();
        let ms = articulation_stagger(self.articulation, self.strum_ms);
        self.synth.play_strum(&freqs, ms);
    }

    /// Make sure the output stream is running; report problems in the status.
    fn ensure_stream(&mut self) -> bool {
        if self.synth.streaming() {
            return true;
        }
        match self.synth.start() {
            Ok(()) => true,
            Err(e) => {
                self.status = Some(format!("Audio error: {e}"));
                false
            }
        }
    }

    /// Play the current reference sonority right now (audition button).
    fn play_reference(&mut self) {
        if !self.ensure_stream() {
            return;
        }
        let freqs = self.reference_freqs();
        let ms = articulation_stagger(self.articulation, self.strum_ms);
        self.synth.play_strum(&freqs, ms);
    }

    /// Pluck one open string (with its tuner detune, ignoring mute) so the
    /// user can audition each tuner by ear.
    fn pluck_string(&mut self, string_1based: u8) {
        if !self.ensure_stream() {
            return;
        }
        if !(1..=6).contains(&string_1based) {
            return;
        }
        let open = notes::GuitarTuning::STANDARD.open_of(string_1based);
        let cents = self.tuners[(string_1based - 1) as usize].cents;
        let hz = Song::midi_to_hz(open) * 2f64.powf(cents as f64 / 1200.0);
        self.synth.play_notes(&[hz]);
    }

    fn load_song(&mut self, song: Song, msg: String) {
        self.song = song;
        self.timeline = build_timeline(&self.song);
        self.position_beats = 0.0;
        self.cur = 0;
        self.feedback = None;
        self.last_pitch = None;
        self.status = Some(msg);
        self.update_ref_chord();
    }

    fn update_playback(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;

        if self.playing {
            let beat_secs = 0.6 / self.pace; // pace 1.0 -> 0.6s per beat
            self.position_beats += dt / beat_secs;

            if let Some(last) = self.timeline.last() {
                if self.position_beats >= last.end {
                    self.position_beats = last.end;
                    self.playing = false;
                    self.set_freq_if_needed();
                }
            }
            let new_cur = self.index_at(self.position_beats);
            if new_cur != self.cur {
                self.cur = new_cur;
                self.on_note_change();
            }
            ctx.request_repaint();
        }
    }

    fn set_freq_if_needed(&mut self) {
        if self.ref_tone {
            self.update_ref_chord();
        } else {
            self.synth.play_notes(&[]);
        }
    }

    fn update_mic(&mut self, ctx: &egui::Context) {
        if !self.mic_on {
            self.feedback = None;
            return;
        }
        let sr = self.mic.sample_rate as f32;
        if sr <= 0.0 {
            return;
        }
        let samples = self.mic.samples();
        let now = Instant::now();
        if samples.len() >= 512 {
            if let Some(freq) = pitch::detect(&samples, sr) {
                self.last_pitch = Some(freq);
                self.last_pitch_time = now;
                if let Some(ev) = self.current_event() {
                    let target_hz = Song::midi_to_hz(ev.target_pitch());
                    let cents = 1200.0 * (freq / target_hz).log2();
                    let ok = cents.abs() <= self.pitch_tolerance_cents as f64;
                    self.feedback = Some(ok);
                }
            }
        }
        // If no pitch has been heard for a moment, stop showing a colour.
        if now.duration_since(self.last_pitch_time).as_secs_f32() > 0.45 {
            self.feedback = None;
        }
        if self.mic_on || self.playing {
            ctx.request_repaint();
        }
    }

    fn open_pdf(&mut self, path: &str) {
        if path.trim().is_empty() {
            self.status = Some("Enter a path to a song PDF first.".into());
            return;
        }
        match extract::extract_from_file(Path::new(path.trim())) {
                Ok(song) => {
                    let n: usize = song.measures.iter().map(|m| m.events.len()).sum();
                    let nmea = song.measures.len();
                    self.load_song(song, format!("Loaded {} measures / {} notes from {path}", nmea, n));
                }
                Err(e) => {
                    self.status = Some(format!(
                        "Could not read that PDF: {e}\n\nTip: the scanner reads vector tab staffs \
                         (a 6-line tab with fret numbers; CID-encoded text is decoded). Scanned \
                         images don't work — and notation-only pages are skipped automatically, \
                         so make sure the PDF has notation+tab pages."
                    ));
                }
        }
    }

    fn open_json(&mut self, path: &str) {
        if path.trim().is_empty() {
            self.status = Some("Enter a path to a song JSON file first.".into());
            return;
        }
        match std::fs::read_to_string(path.trim()) {
            Ok(json) => match Song::from_json(&json) {
                Ok(song) => {
                    let n: usize = song.measures.iter().map(|m| m.events.len()).sum();
                    let nmea = song.measures.len();
                    self.load_song(song, format!("Loaded {} measures / {} notes from {path}", nmea, n));
                }
                Err(e) => self.status = Some(format!("Invalid song JSON: {e}")),
            },
            Err(e) => self.status = Some(format!("Could not read {path}: {e}")),
        }
    }

    /// Open a file by path, choosing PDF or JSON handling from the extension.
    fn load_path(&mut self, path: &str) {
        match classify_path(path) {
            PathKind::Json => self.open_json(path),
            PathKind::Pdf => self.open_pdf(path),
            PathKind::Unsupported => {
                self.status = Some(format!(
                    "Unsupported file type: {path}\nPlease use a .pdf or .json song file."
                ));
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.set_visuals(egui::Visuals::light());

        self.update_playback(ctx);
        self.update_mic(ctx);

        // A file picked in the background native dialog, if it just closed.
        enum Receive { Waiting, Got(String), Done }
        let received = match self.browse_rx.as_ref() {
            None => Receive::Done,
            Some(rx) => match rx.try_recv() {
                Ok(p) => Receive::Got(p),
                Err(std::sync::mpsc::TryRecvError::Empty) => Receive::Waiting,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Receive::Done,
            },
        };
        match received {
            Receive::Got(path) => {
                self.browse_rx = None;
                if path.is_empty() {
                    self.status = Some("No file selected.".into());
                } else {
                    self.path_input = path.clone();
                    self.load_path(&path);
                }
            }
            Receive::Done => self.browse_rx = None,
            Receive::Waiting => {}
        }

        // Files dragged & dropped onto the window.
        let dropped = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
        if !dropped.is_empty() {
            if let Some(path) = dropped.iter().find_map(|f| f.path.clone()) {
                let p = path.display().to_string();
                self.path_input = p.clone();
                self.load_path(&p);
            } else {
                self.status = Some(
                    "That drop had no file path — drag the file in from your file manager.".into(),
                );
            }
        }

        // ---------------- top panel ----------------
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading(RichText::new(&self.song.title).size(24.0));
                ui.label(RichText::new(&self.song.composer).italics().color(Color32::from_gray(90)));
                ui.separator();
                ui.label(format!("{} · {}", self.song.key, self.song.time_signature));
            });
            ui.horizontal(|ui| {
                if ui.button("Example").clicked() {
                    let song = schubert_serenade();
                    self.load_song(song, "Loaded the bundled example: Schubert's Serenade.".into());
                }
                if ui.button("Open JSON…").clicked() {
                    let p = self.path_input.clone();
                    self.open_json(&p);
                }
                if ui.button("Open PDF…").clicked() {
                    let p = self.path_input.clone();
                    self.open_pdf(&p);
                }
                if ui.button("Browse…").clicked() && self.browse_rx.is_none() {
                    let (tx, rx) = std::sync::mpsc::channel::<String>();
                    self.browse_rx = Some(rx);
                    self.status = Some("Opening file picker…".into());
                    std::thread::spawn(move || {
                        let answer = match pick_file_dialog() {
                            PickOutcome::Path(p) => p,
                            PickOutcome::Cancelled | PickOutcome::Unavailable => String::new(),
                        };
                        let _ = tx.send(answer);
                    });
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.path_input)
                        .hint_text("path to a .pdf or .json — or drop a file onto the window")
                        .desired_width(280.0),
                );
            });
            ui.add_space(4.0);
            if let Some(status) = self.status.clone() {
                ui.label(RichText::new(status).small().color(Color32::from_rgb(70, 70, 70)));
            }
            ui.add_space(4.0);
        });

        // ---------------- left controls ----------------
        egui::SidePanel::left("controls").resizable(false).default_width(320.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(6.0);
            ui.heading("Controls");
            ui.add_space(4.0);

            // transport
            ui.horizontal(|ui| {
                let play_label = if self.playing { "Pause" } else { "Play" };
                if ui.button(RichText::new(play_label).size(17.0)).clicked() {
                    self.playing = !self.playing;
                    if self.playing {
                        self.last_frame = Instant::now();
                        if self.cur == 0 && self.position_beats >= self.timeline.last().map(|e| e.end).unwrap_or(0.0) {
                            self.position_beats = 0.0;
                        }
                    }
                }
                if ui.button("Stop").clicked() {
                    self.playing = false;
                    self.position_beats = 0.0;
                    self.cur = 0;
                    self.feedback = None;
                }
                // step forward/back one event
                if ui.button("Next note").clicked() {
                    self.playing = false;
                    if let Some(e) = self.current_entry() {
                        self.position_beats = e.end + 0.001;
                        let idx = self.index_at(self.position_beats);
                        self.cur = idx;
                    }
                }
                if ui.button("Prev note").clicked() {
                    self.playing = false;
                    if self.cur > 0 {
                        self.cur -= 1;
                        self.position_beats = self.timeline[self.cur].start;
                    }
                }
            });

            ui.add_space(6.0);
            // pace slider
            ui.label(RichText::new("Pacer speed").strong());
            let slider = egui::Slider::new(&mut self.pace, 0.25..=1.0)
                .text("")
                .fixed_decimals(2);
            ui.add(slider);
            let pace_desc = if self.pace <= 0.3 { "very slow (0.25×)" }
                else if self.pace < 0.7 { "slow (0.5×)" } else { "normal (1.0×)" };
            ui.label(RichText::new(format!("{}  —  {}", pace_desc, self.pace)).small().color(Color32::from_gray(90)));
            ui.add_space(4.0);

            let prev = self.playing;
            ui.selectable_value(&mut self.mode, ViewMode::Sheet, "Sheet music");
            ui.selectable_value(&mut self.mode, ViewMode::SheetAndTab, "Sheet + tab");
            if prev != self.playing { /* mode change keeps state */ }

            ui.add_space(4.0);
            ui.checkbox(&mut self.hide, "Hide note name / how to play");
            ui.checkbox(&mut self.mic_on, "Microphone check (did I play it?)");
            ui.checkbox(&mut self.ref_tone, "Play reference tone");

            if self.mic_on && !self.mic.running() {
                if ui.button("Enable microphone").clicked() {
                    match self.mic.start() {
                        Ok(()) => self.status = Some("Microphone on.".into()),
                        Err(e) => self.status = Some(format!("Mic error: {e}")),
                    }
                }
            }
            if self.mic_on && self.mic.running() && ui.button("Turn microphone off").clicked() {
                self.mic.stop();
            }
            if self.ref_tone && !self.synth.streaming() {
                if ui.button("Enable reference tone").clicked() {
                    match self.synth.start() {
                        Ok(()) => self.set_freq_if_needed(),
                        Err(e) => self.status = Some(format!("Audio error: {e}")),
                    }
                }
            }
            if self.ref_tone && self.synth.streaming() && ui.button("Turn reference tone off").clicked() {
                self.synth.play_notes(&[]);
                self.ref_tone = false;
            }

            ui.add_space(6.0);
            ui.separator();
            ui.heading("Reference tone");
            ui.add_space(2.0);

            // chord picker: follow the piece, or a fixed reference chord
            let chord_name = self
                .ref_chord
                .and_then(|i| chords::ALL.get(i))
                .map(|c| c.name)
                .unwrap_or("Follow piece (current notes)");
            let before = self.ref_chord;
            egui::ComboBox::from_label("Chord").selected_text(chord_name).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.ref_chord, None, "Follow piece (current notes)");
                for (i, c) in chords::ALL.iter().enumerate() {
                    ui.selectable_value(&mut self.ref_chord, Some(i), c.name);
                }
            });
            if let Some(c) = self.ref_chord.and_then(|i| chords::ALL.get(i)) {
                ui.label(
                    RichText::new(format!("Shape (6th→1st strings): {}", c.shape()))
                        .small()
                        .color(Color32::from_gray(90)),
                );
            }
            // Audition a newly picked chord immediately when audio is running.
            if self.ref_chord != before && self.synth.streaming() {
                let freqs = self.reference_freqs();
                let ms = articulation_stagger(self.articulation, self.strum_ms);
                self.synth.play_strum(&freqs, ms);
            }

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("Play reference").clicked() {
                    self.play_reference();
                }
                ui.selectable_value(&mut self.articulation, Articulation::Pick, "Pick");
                ui.selectable_value(&mut self.articulation, Articulation::Strum, "Strum");
            });
            ui.horizontal(|ui| {
                ui.add_enabled(
                    self.articulation == Articulation::Strum,
                    egui::Slider::new(&mut self.strum_ms, 0.0..=40.0)
                        .text("strum ms")
                        .fixed_decimals(0),
                );
            });
            ui.label(
                RichText::new(
                    "Pick = all strings at once (fingerpicking, the default); \
                     switch to Strum where the tab calls for it.",
                )
                .small()
                .color(Color32::from_gray(100)),
            );

            ui.add_space(4.0);
            ui.label(RichText::new("Tone").strong());
            ui.label(
                RichText::new("3-band EQ for the whole reference sound (flat = 0 dB).")
                    .small()
                    .color(Color32::from_gray(100)),
            );
            tone_row(ui, "Bass  ", &mut self.tone_bass);
            tone_row(ui, "Middle", &mut self.tone_mid);
            tone_row(ui, "Treble", &mut self.tone_treble);
            if ui.button("Reset tone").clicked() {
                self.tone_bass = 0.0;
                self.tone_mid = 0.0;
                self.tone_treble = 0.0;
            }
            self.synth.set_tone(self.tone_bass, self.tone_mid, self.tone_treble);

            ui.add_space(4.0);
            ui.label(RichText::new("Pick").strong());
            ui.label(
                RichText::new("Shapes the pluck attack itself (applies to newly plucked notes).")
                    .small()
                    .color(Color32::from_gray(100)),
            );
            percent_row(ui, "Softness    ", &mut self.pick_softness, 0.0..=0.95);
            percent_row(ui, "Attack level", &mut self.pick_level, 0.1..=1.0);
            if ui.button("Reset pick").clicked() {
                self.pick_softness = 0.7;
                self.pick_level = 0.9;
            }
            self.synth.set_pick(self.pick_softness, self.pick_level);

            ui.add_space(4.0);
            ui.label(RichText::new("String tuners").strong());
            ui.label(
                RichText::new(
                    "Mute or fine-tune each string (6th = thickest). Applies to the reference \
                     tone on the next strum or note change; ▶ plucks that string.",
                )
                .small()
                .color(Color32::from_gray(100)),
            );
            let mut pluck: Option<u8> = None;
            for s in (1u8..=6).rev() {
                let idx = (s - 1) as usize;
                let open = notes::GuitarTuning::STANDARD.open_of(s);
                let base_hz = Song::midi_to_hz(open);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{s}")).strong());
                    ui.label(RichText::new(notes::midi_to_name(open)).monospace());
                    ui.add(
                        egui::Slider::new(&mut self.tuners[idx].cents, -100.0..=100.0)
                            .show_value(false)
                            .fixed_decimals(0),
                    );
                    let cents = self.tuners[idx].cents;
                    let hz = base_hz * 2f64.powf(cents as f64 / 1200.0);
                    ui.label(RichText::new(format!("{hz:.1} Hz")).small());
                    ui.checkbox(&mut self.tuners[idx].mute, "mute");
                    if ui.button("▶").clicked() {
                        pluck = Some(s);
                    }
                });
                tuner_needle(ui, self.tuners[idx].cents);
            }
            if let Some(s) = pluck {
                self.pluck_string(s);
            }
            if ui.button("Reset tuners").clicked() {
                self.tuners = [StringTuner::default(); 6];
            }

            ui.add_space(6.0);
            ui.separator();
            // current note card
            ui.heading("Now playing");
            ui.add_space(4.0);
            if let Some(ev) = self.current_event().cloned() {
                let name = if self.hide {
                    "?"
                } else {
                    ev.notes.first().map(|n| n.name.as_str()).unwrap_or("—")
                };
                ui.label(RichText::new(name).size(40.0).color(note_color(self.feedback)));
                let targets = if self.hide {
                    "hidden".to_string()
                } else {
                    ev.notes.iter().map(|n| format!("{}", n.name)).collect::<Vec<_>>().join(" + ")
                };
                ui.label(RichText::new(targets).size(18.0));
                if !self.hide {
                    ui.label(RichText::new(&ev.howto));
                } else {
                    ui.label(RichText::new("(how to play hidden)").italics().color(Color32::from_gray(120)));
                }
                if let Some(f) = self.last_pitch {
                    let nd = notes::note(notes::hz_to_midi(f));
                    let label = format!("Detected:  {}   ({:.1} Hz)", nd.name, f);
                    ui.label(RichText::new(label).small().color(Color32::from_gray(80)));
                }
            } else {
                ui.label("No note loaded.");
            }
            ui.add_space(4.0);
            ui.label(RichText::new("Feedback: green = you played it ✓ · red = wrong note ✗").small().color(Color32::from_gray(100)));
            });
        });

        // ---------------- central sheet ----------------
        egui::CentralPanel::default().show(ctx, |ui| {
            // navigation between measures
            ui.horizontal(|ui| {
                let (mni, _evi) = self.cur_measure_event();
                if ui.button("⏪ Previous measure").clicked() && mni > 0 {
                    self.jump_to_measure(mni - 1);
                }
                ui.label(format!("Measure {} / {}", self.song.measures.get(mni).map(|m| m.num).unwrap_or(0), self.song.measures.len()));
                if ui.button("Next measure ⏩").clicked() && mni + 1 < self.song.measures.len() {
                    self.jump_to_measure(mni + 1);
                }
                ui.separator();
                if ui.button("⏮ Beginning").clicked() {
                    self.playing = false;
                    self.position_beats = 0.0;
                    self.cur = 0;
                }
            });
            ui.add_space(6.0);
            let (mi, ei) = self.cur_measure_event();
            crate::sheet::draw(ui, &self.song, &DrawOpts {
                measure_idx: mi,
                current_event: ei,
                mode: self.mode,
                feedback: self.feedback,
                hide: self.hide,
            });
        });
    }
}

impl App {
    fn cur_measure_event(&self) -> (usize, usize) {
        self.current_entry().map(|e| (e.measure, e.event)).unwrap_or((0, 0))
    }

    fn jump_to_measure(&mut self, measure: usize) {
        let mut beat = 0.0_f32;
        for m in self.song.measures.iter().take(measure) {
            beat += m.length();
        }
        self.position_beats = beat;
        self.cur = self.index_at(self.position_beats);
        self.feedback = None;
    }
}

fn note_color(feedback: Option<bool>) -> Color32 {
    match feedback {
        Some(true) => Color32::from_rgb(30, 150, 60),
        Some(false) => Color32::from_rgb(200, 40, 40),
        None => Color32::from_rgb(40, 40, 40),
    }
}

/// One percent slider row: monospace label plus a live `%` readout.
fn percent_row(ui: &mut egui::Ui, label: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).monospace());
        ui.add(egui::Slider::new(v, range).show_value(false).fixed_decimals(2).step_by(0.01));
        ui.label(RichText::new(format!("{:.0}%", *v * 100.0)).small());
    });
}

/// One EQ slider row: monospace label (all 6 chars wide, so the sliders
/// line up) plus a live dB readout.
fn tone_row(ui: &mut egui::Ui, label: &str, db: &mut f32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).monospace());
        ui.add(
            egui::Slider::new(db, -12.0..=12.0)
                .show_value(false)
                .fixed_decimals(1)
                .step_by(0.5),
        );
        ui.label(RichText::new(format!("{db:+.1} dB")).small());
    });
}

/// A tiny tuner strip: a centre-zero bar with a needle showing the string's
/// detune.  Green near 0 cents, amber further out, red at the extremes.
fn tuner_needle(ui: &mut egui::Ui, cents: f32) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 7.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 2.0, Color32::from_gray(228));
    let cx = rect.left() + rect.width() * 0.5;
    painter.line_segment(
        [egui::pos2(cx, rect.top()), egui::pos2(cx, rect.bottom())],
        egui::Stroke::new(1.0_f32, Color32::from_gray(150)),
    );
    let x = cx + (cents / 100.0).clamp(-1.0, 1.0) * (rect.width() * 0.5 - 2.0);
    let color = if cents.abs() < 6.0 {
        Color32::from_rgb(30, 150, 60)
    } else if cents.abs() < 30.0 {
        Color32::from_rgb(220, 150, 30)
    } else {
        Color32::from_rgb(200, 40, 40)
    };
    painter.rect_filled(
        egui::Rect::from_center_size(egui::pos2(x, rect.center().y), egui::vec2(4.0, 7.0)),
        1.0,
        color,
    );
}

fn build_timeline(song: &Song) -> Vec<TimelineEntry> {
    let mut out = Vec::new();
    let mut beat = 0.0_f32;
    for (mi, m) in song.measures.iter().enumerate() {
        for (ei, ev) in m.events.iter().enumerate() {
            let start = beat + ev.start;
            out.push(TimelineEntry { start, end: start + ev.dur, measure: mi, event: ei });
        }
        beat += m.length();
    }
    out
}

/// A headless smoke test of the app's model + playback bookkeeping (no window).
/// Used by `serenade_tutor_gui --check`.
pub fn headless_check() -> anyhow::Result<String> {
    let song = schubert_serenade();
    let timeline = build_timeline(&song);
    if timeline.is_empty() {
        anyhow::bail!("timeline is empty");
    }
    // validates sorted starts, positive durations, plausible pitches, non-empty howto
    for (i, e) in timeline.iter().enumerate() {
        if i > 0 && e.start < timeline[i - 1].start {
            anyhow::bail!("timeline not sorted at {i}");
        }
        if e.end <= e.start {
            anyhow::bail!("non-positive duration at {i}");
        }
        let ev = song.measures.get(e.measure).and_then(|m| m.events.get(e.event))
            .ok_or_else(|| anyhow::anyhow!("event {i} out of range"))?;
        if ev.notes.is_empty() {
            anyhow::bail!("event {i} has no notes");
        }
        let midi = ev.target_pitch();
        if !(20..=110).contains(&midi) {
            anyhow::bail!("implausible target pitch {midi} at {i}");
        }
        if ev.howto.is_empty() {
            anyhow::bail!("event {i} has no instruction");
        }
    }
    let events = timeline.len();
    let beats = song.total_beats();
    let mut max_midi = 0;
    let mut min_midi = 200;
    for m in &song.measures {
        for ev in &m.events {
            for n in &ev.notes {
                max_midi = max_midi.max(n.midi);
                min_midi = min_midi.min(n.midi);
            }
        }
    }
    Ok(format!(
        "OK: {} measures, {} events, {:.1} beats, pitch range {:?}..{:?} ({} to {})",
        song.measures.len(),
        events,
        beats,
        min_midi,
        max_midi,
        song.measures.iter().flat_map(|m| m.events.iter())
            .flat_map(|e| e.notes.iter().map(|n| n.name.clone()))
            .take(1).collect::<Vec<_>>().join(""),
        song.measures.last().and_then(|m| m.events.last()).and_then(|e| e.notes.first())
            .map(|n| n.name.clone()).unwrap_or_default()
    ))
}


// ------------------------------------------------------------ file opening ---

/// What kind of song file a path points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PathKind {
    Pdf,
    Json,
    Unsupported,
}

fn classify_path(p: &str) -> PathKind {
    let lower = p.trim().to_ascii_lowercase();
    if lower.ends_with(".json") {
        PathKind::Json
    } else if lower.ends_with(".pdf") {
        PathKind::Pdf
    } else {
        PathKind::Unsupported
    }
}

/// Outcome of a native file-picker attempt.
enum PickOutcome {
    /// The user picked this path.
    Path(String),
    /// The user closed the dialog without choosing.
    Cancelled,
    /// No dialog tool is available on this machine.
    Unavailable,
}

/// Open a native "open file" dialog without extra dependencies by shelling out
/// to the desktop's dialog tool: `zenity` (GNOME and most Linux distros),
/// `kdialog` (KDE), `osascript` (macOS) or PowerShell (Windows).  Only a
/// *failure to spawn* falls through to the next tool; once a dialog runs, its
/// answer (picked or cancelled) is final.
fn pick_file_dialog() -> PickOutcome {
    #[cfg(target_os = "windows")]
    {
        let script = "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object \
System.Windows.Forms.OpenFileDialog; $d.Filter = 'Song files (*.pdf;*.json)|*.pdf;*.json'; \
if ($d.ShowDialog() -eq 'OK') { Write-Output $d.FileName }";
        if let Ok(out) = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", script])
            .output()
        {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return PickOutcome::Path(s);
            }
            return PickOutcome::Cancelled;
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        // A headless box (CI, SSH) has no dialog to show — don't pretend.
        let has_display = std::env::var_os("DISPLAY").is_some()
            || std::env::var_os("WAYLAND_DISPLAY").is_some();
        #[cfg(not(target_os = "macos"))]
        let has_display = has_display;
        #[cfg(target_os = "macos")]
        let has_display = true;
        if has_display {
            if let Ok(out) = std::process::Command::new("zenity")
                .args([
                    "--file-selection",
                    "--title=Open song",
                    "--file-filter=Songs | *.pdf *.json",
                ])
                .output()
            {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return PickOutcome::Path(s);
                }
                return PickOutcome::Cancelled; // closed / cancelled
            }
            if let Ok(out) = std::process::Command::new("kdialog")
                .args(["--getopenfilename", ".", "*.pdf *.json | Song files"])
                .output()
            {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return PickOutcome::Path(s);
                }
                return PickOutcome::Cancelled;
            }
        }
        #[cfg(target_os = "macos")]
        {
            let script = "POSIX path of (choose file of type {\"pdf\", \"json\"})";
            if let Ok(out) = std::process::Command::new("osascript")
                .args(["-e", script])
                .output()
            {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return PickOutcome::Path(s);
                }
                return PickOutcome::Cancelled;
            }
        }
    }
    PickOutcome::Unavailable
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_articulation_is_simultaneous() {
        assert_eq!(articulation_stagger(Articulation::Pick, 12.0), 0.0);
    }

    #[test]
    fn strum_articulation_uses_slider() {
        assert_eq!(articulation_stagger(Articulation::Strum, 12.0), 12.0);
        assert_eq!(articulation_stagger(Articulation::Strum, -5.0), 0.0);
    }

    #[test]
    fn paths_are_classified_by_extension() {
        assert_eq!(classify_path("song.pdf"), PathKind::Pdf);
        assert_eq!(classify_path("/home/you/Moonlight-A4.PDF"), PathKind::Pdf);
        assert_eq!(classify_path("  song.json "), PathKind::Json);
        assert_eq!(classify_path("song.mid"), PathKind::Unsupported);
        assert_eq!(classify_path("no-extension"), PathKind::Unsupported);
    }

    #[test]
    fn headless_pick_reports_unavailable() {
        // In the test environment there is no display, so the dialog chain
        // must degrade to `Unavailable` instead of hanging or panicking.
        if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
            assert!(matches!(pick_file_dialog(), PickOutcome::Unavailable));
        }
    }
}
