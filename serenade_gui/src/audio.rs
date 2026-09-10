//! Microphone capture (for "did you play it?") and a reference-tone oscillator
//! (for hearing the target note).  Both live on cpal streams and are entirely
//! optional — the app works fine if there is no audio device.

use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

const RING: usize = 8192; // ~0.19 s at 44.1k; enough for YIN on a low E

// ---------------------------------------------------------------- microphone ---

pub struct Mic {
    stream: Option<cpal::Stream>,
    ring: Arc<Mutex<Vec<f32>>>,
    pub sample_rate: u32,
}

impl Mic {
    pub fn new() -> Self {
        Mic { stream: None, ring: Arc::new(Mutex::new(Vec::with_capacity(RING))), sample_rate: 0 }
    }

    pub fn running(&self) -> bool {
        self.stream.is_some()
    }

    pub fn start(&mut self) -> Result<(), String> {
        let host = cpal::default_host();
        let device = host.default_input_device().ok_or("no microphone found")?;
        let config = device
            .default_input_config()
            .map_err(|e| format!("no input config: {e}"))?;
        self.sample_rate = config.sample_rate().0;
        let channels = config.channels() as usize;
        let ring = self.ring.clone();
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => build_input::<f32>(&device, config.config(), ring, channels)?,
            cpal::SampleFormat::I16 => build_input::<i16>(&device, config.config(), ring, channels)?,
            cpal::SampleFormat::U16 => build_input::<u16>(&device, config.config(), ring, channels)?,
            _ => return Err("unsupported sample format".into()),
        };
        stream.play().map_err(|e| format!("could not start mic: {e}"))?;
        self.stream = Some(stream);
        Ok(())
    }

    pub fn stop(&mut self) {
        self.stream = None;
    }

    /// Latest mono samples (first input channel) in a single channel buffer.
    pub fn samples(&self) -> Vec<f32> {
        self.ring.lock().unwrap().clone()
    }
}

fn build_input<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    ring: Arc<Mutex<Vec<f32>>>,
    channels: usize,
) -> Result<cpal::Stream, String>
where
    T: cpal::Sample<Float = f32> + cpal::SizedSample,
{
    let step = channels.max(1);
    device
        .build_input_stream(
            &config,
            move |data: &[T], _| {
                let mut w = ring.lock().unwrap();
                // Keep only the first channel of each interleaved frame.
                for frame in data.iter().step_by(step) {
                    w.push(frame.to_float_sample());
                    if w.len() >= RING {
                        w.drain(..RING / 2);
                    }
                }
            },
            |e| eprintln!("mic error: {e}"),
            None,
        )
        .map_err(|e| format!("could not build input stream: {e}"))
}

// ---------------------------------------------------------------- reference ---

/// What the reference tone should play right now: one plucked string per
/// frequency, re-plucked on *every* `play_notes` call (the `gen` counter makes
/// even a repeated identical chord re-articulate, so the user hears each beat).
#[derive(Clone, Debug, Default)]
struct Target {
    freqs: Vec<f32>,
    gen: u64,
    strum_ms: f32,
}

/// Plays a reference **guitar chord**: a set of plucked strings (the notes of
/// the current beat) synthesised with the Karplus–Strong algorithm.  This is a
/// physical model of a plucked string, so the sound is a natural guitar
/// "pluck" (attack + decay) rather than a plain sine buzzer.
pub struct Synth {
    stream: Option<cpal::Stream>,
    target: Arc<Mutex<Target>>,
    tone: Arc<Mutex<Tone>>,
}

impl Synth {
    pub fn new() -> Self {
        Synth {
            stream: None,
            target: Arc::new(Mutex::new(Target::default())),
            tone: Arc::new(Mutex::new(Tone::default())),
        }
    }

    /// Set the 3-band tone control (dB per band, 0 = flat).  Takes effect on
    /// the reference sound immediately.
    pub fn set_tone(&self, bass_db: f32, mid_db: f32, treble_db: f32) {
        let mut t = self.tone.lock().unwrap();
        t.bass_db = bass_db;
        t.mid_db = mid_db;
        t.treble_db = treble_db;
    }

    pub fn streaming(&self) -> bool {
        self.stream.is_some()
    }

    pub fn start(&mut self) -> Result<(), String> {
        let host = cpal::default_host();
        let device = host.default_output_device().ok_or("no output device")?;
        let config = device.default_output_config().map_err(|e| format!("no output config: {e}"))?;
        let sample_rate = config.sample_rate().0 as f32;
        let channels = config.channels() as usize;
        let target = self.target.clone();
        let tone = self.tone.clone();
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => build_output::<f32>(&device, config.config(), target, sample_rate, channels, tone)?,
            cpal::SampleFormat::I16 => build_output::<i16>(&device, config.config(), target, sample_rate, channels, tone)?,
            cpal::SampleFormat::U16 => build_output::<u16>(&device, config.config(), target, sample_rate, channels, tone)?,
            _ => return Err("unsupported output format".into()),
        };
        stream.play().map_err(|e| format!("could not start audio output: {e}"))?;
        self.stream = Some(stream);
        Ok(())
    }

    /// Play a chord (one plucked string per frequency, in Hz), all strings at
    /// once.  Passing an empty slice releases the strings to silence.  Every
    /// call re-articulates, even if the frequencies are unchanged.
    pub fn play_notes(&self, freqs: &[f64]) {
        self.play_strum(freqs, 0.0);
    }

    /// Play a chord with a guitar-like strum: string `i` starts
    /// `i * stagger_ms` after the first.  Frequencies should be ordered
    /// low → high for a down-strum.  `stagger_ms <= 0` = all at once.
    pub fn play_strum(&self, freqs: &[f64], stagger_ms: f32) {
        let mut t = self.target.lock().unwrap();
        t.freqs.clear();
        for &f in freqs {
            if f > 0.0 && f.is_finite() {
                t.freqs.push(f as f32);
            }
        }
        t.strum_ms = stagger_ms.max(0.0);
        t.gen = t.gen.wrapping_add(1);
    }
}

/// One plucked string (Karplus–Strong delay line).
struct Voice {
    buf: Vec<f32>,
    idx: usize,
    damping: f32,
    blend: f32,
}

impl Voice {
    /// Create a plucked string of the given frequency with a noise-burst
    /// excitation.  `seed` differentiates simultaneous strings in a chord.
    fn new(freq: f32, sample_rate: f32, seed: u32, blend: f32) -> Voice {
        let freq = freq.clamp(20.0, sample_rate * 0.25);
        let n = ((sample_rate / freq).round() as usize).clamp(8, 4096);
        let mut buf = Vec::with_capacity(n);
        let mut s = seed.wrapping_mul(0x9E3779B9).wrapping_add(freq.to_bits());
        let mut prev = 0.0_f32;
        for _ in 0..n {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            let noise = (s as f32 / u32::MAX as f32) * 2.0 - 1.0;
            // Slightly low-passed excitation: a warm pluck, not a harsh snap.
            let warm = noise * 0.65 + prev * 0.35;
            prev = warm;
            buf.push(warm * 0.9);
        }
        Voice { buf, idx: 0, damping: damping_for(freq, sample_rate), blend }
    }

    /// Advance the delay line and return the next output sample.
    fn next(&mut self) -> f32 {
        let n = self.buf.len();
        let out = self.buf[self.idx];
        let nxt = self.buf[(self.idx + 1) % n];
        // Two-tap averaging = the low-pass that turns the noise into a pitched,
        // decaying pluck.  `damping` controls ring-out.
        self.buf[self.idx] = (out * self.blend + nxt * (1.0 - self.blend)) * self.damping;
        self.idx = (self.idx + 1) % n;
        out
    }
}

/// Per-string excitation seed.  ALL arithmetic wraps by construction, so the
/// audio thread can never panic here however many strings a chord has.
fn mix_seed(i: usize) -> u32 {
    0x1234_5678u32.wrapping_add((i as u32).wrapping_mul(0x9E37_79B9))
}

/// Per-sample loop gain giving a natural, pitch-correct sustain: bass strings
/// ring longer than treble strings (T60 ≈ 3.7 s at 82 Hz → ≈ 1.7 s at 330 Hz).
/// Always in (0, 1), so the loop is unconditionally stable.
fn damping_for(freq: f32, sample_rate: f32) -> f32 {
    let f = (freq as f64).max(20.0);
    let t60 = (220.0 / f + 1.0).clamp(1.2, 4.0); // seconds to -60 dB
    let per_period = 0.001_f64.powf(1.0 / (f * t60)); // amplitude kept per period
    let n = (sample_rate as f64 / f).round().clamp(8.0, 4096.0);
    per_period.powf(1.0 / n) as f32
}

// ------------------------------------------------------------ tone stack ---

/// Shared 3-band tone control (dB per band, 0 = flat).  Lives behind a mutex
/// so the UI sliders can retune the reference sound live; the audio thread
/// copies it once per callback.
#[derive(Clone, Debug, Default)]
pub struct Tone {
    pub bass_db: f32,
    pub mid_db: f32,
    pub treble_db: f32,
}

/// One RBJ-cookbook biquad (Direct Form I).  Coefficients are recomputed from
/// (kind, frequency, gain) whenever the user moves a slider; the delay state
/// is kept across retunes so there are no clicks.
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    fn passthrough() -> Self {
        Biquad {
            b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0,
            x1: 0.0, x2: 0.0, y1: 0.0, y2: 0.0,
        }
    }

    fn store(&mut self, b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) {
        self.b0 = (b0 / a0) as f32;
        self.b1 = (b1 / a0) as f32;
        self.b2 = (b2 / a0) as f32;
        self.a1 = (a1 / a0) as f32;
        self.a2 = (a2 / a0) as f32;
    }

    /// Low shelf at `freq` Hz with `gain_db` of boost/cut (slope S = 1).
    fn retune_low_shelf(&mut self, freq: f32, gain_db: f32, sample_rate: f32) {
        let a = 10f64.powf(gain_db as f64 / 40.0);
        let w0 = 2.0 * std::f64::consts::PI * freq as f64 / sample_rate as f64;
        let (cosw, sinw) = (w0.cos(), w0.sin());
        let alpha = sinw / 2.0 * 2f64.sqrt();
        let sq = 2.0 * a.sqrt() * alpha;
        self.store(
            a * ((a + 1.0) - (a - 1.0) * cosw + sq),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cosw),
            a * ((a + 1.0) - (a - 1.0) * cosw - sq),
            (a + 1.0) + (a - 1.0) * cosw + sq,
            -2.0 * ((a - 1.0) + (a + 1.0) * cosw),
            (a + 1.0) + (a - 1.0) * cosw - sq,
        );
    }

    /// High shelf at `freq` Hz with `gain_db` of boost/cut (slope S = 1).
    fn retune_high_shelf(&mut self, freq: f32, gain_db: f32, sample_rate: f32) {
        let a = 10f64.powf(gain_db as f64 / 40.0);
        let w0 = 2.0 * std::f64::consts::PI * freq as f64 / sample_rate as f64;
        let (cosw, sinw) = (w0.cos(), w0.sin());
        let alpha = sinw / 2.0 * 2f64.sqrt();
        let sq = 2.0 * a.sqrt() * alpha;
        self.store(
            a * ((a + 1.0) + (a - 1.0) * cosw + sq),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * cosw),
            a * ((a + 1.0) + (a - 1.0) * cosw - sq),
            (a + 1.0) - (a - 1.0) * cosw + sq,
            2.0 * ((a - 1.0) - (a + 1.0) * cosw),
            (a + 1.0) - (a - 1.0) * cosw - sq,
        );
    }

    /// Peaking band at `freq` Hz (`q` width) with `gain_db` of boost/cut.
    fn retune_peaking(&mut self, freq: f32, q: f32, gain_db: f32, sample_rate: f32) {
        let a = 10f64.powf(gain_db as f64 / 40.0);
        let w0 = 2.0 * std::f64::consts::PI * freq as f64 / sample_rate as f64;
        let (cosw, sinw) = (w0.cos(), w0.sin());
        let alpha = sinw / (2.0 * q as f64);
        self.store(
            1.0 + alpha * a,
            -2.0 * cosw,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cosw,
            1.0 - alpha / a,
        );
    }

    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        // Flush denormals so a faded-out tail can't burn CPU.
        if self.y1.abs() < 1e-18 {
            self.y1 = 0.0;
        }
        if self.y2.abs() < 1e-18 {
            self.y2 = 0.0;
        }
        y
    }
}

/// Bass / middle / treble tone stack for the reference sound: a 220 Hz low
/// shelf, a 900 Hz peaking band (Q 0.9) and a 3.2 kHz high shelf in series.
struct ToneStack {
    sample_rate: f32,
    gains: (f32, f32, f32),
    low: Biquad,
    mid: Biquad,
    high: Biquad,
}

impl ToneStack {
    fn new(sample_rate: f32) -> Self {
        ToneStack {
            sample_rate,
            gains: (0.0, 0.0, 0.0),
            low: Biquad::passthrough(),
            mid: Biquad::passthrough(),
            high: Biquad::passthrough(),
        }
    }

    fn set_gains(&mut self, bass_db: f32, mid_db: f32, treble_db: f32) {
        // Clamp beyond the slider range so a rogue value can't blow up the mix.
        let g = (
            bass_db.clamp(-15.0, 15.0),
            mid_db.clamp(-15.0, 15.0),
            treble_db.clamp(-15.0, 15.0),
        );
        if g == self.gains {
            return;
        }
        self.gains = g;
        self.low.retune_low_shelf(220.0, g.0, self.sample_rate);
        self.mid.retune_peaking(900.0, 0.9, g.1, self.sample_rate);
        self.high.retune_high_shelf(3200.0, g.2, self.sample_rate);
    }

    fn process(&mut self, x: f32) -> f32 {
        self.high.process(self.mid.process(self.low.process(x)))
    }
}

fn build_output<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    target: Arc<Mutex<Target>>,
    sample_rate: f32,
    channels: usize,
    tone: Arc<Mutex<Tone>>,
) -> Result<cpal::Stream, String>
where
    T: cpal::Sample + cpal::SizedSample + dasp_sample::FromSample<f32>,
{
    let mut voices: Vec<(Voice, u64)> = Vec::new(); // (string, first-sample index)
    let mut built_gen: u64 = 0;
    let mut release: f32 = 1.0; // release-envelope multiplier (1 = full level)
    let mut clock: u64 = 0; // samples rendered so far (for strum onsets)
    let mut stack = ToneStack::new(sample_rate);
    device
        .build_output_stream(
            &config,
            move |out: &mut [T], _| {
                let tgt = target.lock().unwrap().clone();
                let tone_now = tone.lock().unwrap().clone();
                stack.set_gains(tone_now.bass_db, tone_now.mid_db, tone_now.treble_db);
                // (Re)pluck whenever a new beat arrives — even for a repeated
                // identical chord, so the user hears every note change.
                if tgt.gen != built_gen {
                    built_gen = tgt.gen;
                    if tgt.freqs.is_empty() {
                        // Don't cut instantly (that clicks); ring into a release.
                    } else {
                        let gap =
                            (tgt.strum_ms.max(0.0) * sample_rate / 1000.0).round() as u64;
                        voices = tgt
                            .freqs
                            .iter()
                            .enumerate()
                            .map(|(i, &f)| {
                                // Slightly different pick character per string so
                                // chord voices don't phase-cancel each other.
                                let blend = 0.5 + ((i % 3) as f32 - 1.0) * 0.04;
                                (
                                    Voice::new(f, sample_rate, mix_seed(i), blend),
                                    clock + i as u64 * gap,
                                )
                            })
                            .collect();
                        release = 1.0;
                    }
                }
                let releasing = tgt.freqs.is_empty();
                for frame in out.chunks_mut(channels) {
                    let mut s = 0.0_f32;
                    if !voices.is_empty() {
                        for (v, onset) in voices.iter_mut() {
                            // Strings whose strum onset hasn't arrived yet stay
                            // parked (their delay lines don't advance).
                            if *onset <= clock {
                                s += v.next();
                            }
                        }
                        clock += 1;
                        s *= 0.5; // per-voice level
                        if releasing {
                            release *= 0.9995; // ~0.1 s fade to silence
                            if release < 0.002 {
                                release = 0.0;
                            }
                            s *= release;
                        }
                        // 3-band tone control, then soft clip (catches boosts).
                        s = stack.process(s);
                        s = s.tanh() * 0.85;
                    }
                    for slot in frame.iter_mut() {
                        *slot = T::from_sample(s);
                    }
                }
                if releasing && release <= 0.0 {
                    voices.clear(); // fully silent: let the CPU idle
                }
            },
            |e| eprintln!("output error: {e}"),
            None,
        )
        .map_err(|e| format!("could not build output stream: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    #[test]
    fn seeds_never_overflow_and_differ() {
        // The old code panicked here for chords with 3+ notes (u32 overflow).
        let mut seen = std::collections::HashSet::new();
        for i in 0..16 {
            assert!(seen.insert(mix_seed(i)), "seed collision at {i}");
        }
    }

    #[test]
    fn damping_is_stable_with_natural_sustain() {
        for f in [73.42, 82.41, 110.0, 146.83, 246.94, 329.63, 880.0] {
            let d = damping_for(f, 44100.0);
            assert!(d > 0.999 && d < 1.0, "damping {d} for {f} Hz out of range");
        }
        // Bass rings longer than treble.
        assert!(damping_for(82.41, 44100.0) > damping_for(880.0, 44100.0));
    }

    #[test]
    fn voice_output_is_bounded_and_alive() {
        let mut v = Voice::new(110.0, 44100.0, mix_seed(0), 0.5);
        let mut peak = 0.0f32;
        for _ in 0..13230 {
            peak = peak.max(v.next().abs());
        }
        assert!(peak > 0.05, "voice is silent (peak {peak})");
        assert!(peak <= 1.0, "voice clips (peak {peak})");
    }

    /// Steady-state peak of a 0.5-amplitude sine through the stack.
    fn sine_peak(stack: &mut ToneStack, freq: f32) -> f32 {
        let mut peak = 0.0f32;
        for n in 0..12000 {
            let x = (2.0 * PI * freq * n as f32 / 44100.0).sin() * 0.5;
            let y = stack.process(x);
            if n >= 8000 {
                peak = peak.max(y.abs());
            }
        }
        peak
    }

    #[test]
    fn tone_flat_is_passthrough() {
        let mut st = ToneStack::new(44100.0);
        for f in [80.0, 440.0, 1000.0, 5000.0] {
            let a = sine_peak(&mut st, f);
            assert!((a - 0.5).abs() < 1e-3, "flat stack alters {f} Hz ({a})");
        }
    }

    #[test]
    fn bass_boost_lifts_lows_not_highs() {
        let mut st = ToneStack::new(44100.0);
        st.set_gains(12.0, 0.0, 0.0);
        let low = sine_peak(&mut st, 80.0);
        assert!((low - 1.99).abs() < 0.4, "bass +12 dB gives {low} at 80 Hz");
        let high = sine_peak(&mut st, 5000.0);
        assert!((high - 0.5).abs() < 0.05, "bass boost leaks to 5 kHz ({high})");
    }

    #[test]
    fn treble_cut_tames_highs_not_lows() {
        let mut st = ToneStack::new(44100.0);
        st.set_gains(0.0, 0.0, -12.0);
        let high = sine_peak(&mut st, 6000.0);
        assert!(high < 0.25, "treble -12 dB leaves {high} at 6 kHz");
        let low = sine_peak(&mut st, 100.0);
        assert!((low - 0.5).abs() < 0.05, "treble cut leaks to 100 Hz ({low})");
    }

    #[test]
    fn mid_boost_peaks_at_centre() {
        let mut st = ToneStack::new(44100.0);
        st.set_gains(0.0, 12.0, 0.0);
        let centre = sine_peak(&mut st, 900.0);
        assert!((centre - 1.99).abs() < 0.3, "mid +12 dB gives {centre} at 900 Hz");
        let low = sine_peak(&mut st, 100.0);
        assert!((low - 0.5).abs() < 0.05, "mid boost leaks to 100 Hz ({low})");
    }

    #[test]
    fn tone_stack_is_stable_and_bounded() {
        let mut st = ToneStack::new(44100.0);
        st.set_gains(12.0, -12.0, 12.0);
        let mut tail = 0.0f32;
        for n in 0..44100 {
            let y = st.process(if n == 0 { 1.0 } else { 0.0 });
            assert!(y.is_finite(), "non-finite impulse response at {n}");
            if n > 40000 {
                tail = tail.max(y.abs());
            }
        }
        assert!(tail < 0.01, "impulse tail not decaying ({tail})");
    }

    #[test]
    fn set_tone_updates_shared_state() {
        let s = Synth::new();
        s.set_tone(3.0, -2.0, 5.0);
        let t = s.tone.lock().unwrap();
        assert_eq!((t.bass_db, t.mid_db, t.treble_db), (3.0, -2.0, 5.0));
    }
}
