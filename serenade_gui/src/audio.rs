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
    pick: Arc<Mutex<Pick>>,
}

impl Synth {
    pub fn new() -> Self {
        Synth {
            stream: None,
            target: Arc::new(Mutex::new(Target::default())),
            tone: Arc::new(Mutex::new(Tone::default())),
            pick: Arc::new(Mutex::new(Pick::default())),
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

    /// Set the pluck excitation (softness 0..1, attack level).  Takes effect
    /// on newly plucked strings.
    pub fn set_pick(&self, softness: f32, level: f32) {
        let mut p = self.pick.lock().unwrap();
        p.softness = softness;
        p.level = level;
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
        let pick = self.pick.clone();
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => build_output::<f32>(&device, config.config(), target, sample_rate, channels, tone, pick)?,
            cpal::SampleFormat::I16 => build_output::<i16>(&device, config.config(), target, sample_rate, channels, tone, pick)?,
            cpal::SampleFormat::U16 => build_output::<u16>(&device, config.config(), target, sample_rate, channels, tone, pick)?,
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
    /// Create a plucked string of the given frequency with a **modal pluck**
    /// excitation: the delay line is filled with a harmonic series whose
    /// envelope `|sin(PI*k*p)| / k^alpha` models a string plucked at position
    /// `p = 1/5` (over the soundhole).  `seed` randomises the harmonic phases
    /// (deterministically) so simultaneous chord strings never phase-lock;
    /// `softness` (0..0.95) steepens the falloff from a bright snap
    /// (alpha = 0.8) toward a dark fleshy pick (alpha ~ 2.1), with the
    /// default 0.7 (alpha ~ 1.8) matched to a recorded nylon-string
    /// reference; `level` sets the attack force (burst peak amplitude).
    fn new(freq: f32, sample_rate: f32, seed: u32, blend: f32, softness: f32, level: f32) -> Voice {
        use std::f32::consts::PI;
        let level = level.clamp(0.05, 1.0);
        let freq = freq.clamp(20.0, sample_rate * 0.25);
        let n = ((sample_rate / freq).round() as usize).clamp(8, 4096);
        let alpha = 0.8 + 1.4 * softness.clamp(0.0, 0.95);
        let kmax = 64.min(n / 2 - 1);
        let mut s = seed.wrapping_mul(0x9E3779B9).wrapping_add(freq.to_bits());
        let mut next01 = || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s as f32 / u32::MAX as f32
        };
        // Harmonic series with (seeded) random phases.
        let mut buf = vec![0.0_f32; n];
        for k in 1..=kmax {
            let env = (PI * k as f32 * 0.2).sin().abs() / (k as f32).powf(alpha);
            let phase = next01() * 2.0 * PI;
            let step = 2.0 * PI * k as f32 / n as f32;
            for (i, slot) in buf.iter_mut().enumerate() {
                *slot += env * (step * i as f32 + phase).cos();
            }
        }
        // A breath of low-passed noise keeps the very first period from
        // sounding perfectly periodic (a real nail attack is chaotic).
        let modal_peak = buf.iter().map(|x| x.abs()).fold(1e-9_f32, f32::max);
        let fc = (8.0 * freq).min(sample_rate * 0.3);
        let a = (-2.0 * PI * fc / sample_rate).exp();
        let mut tex = vec![0.0_f32; n];
        for slot in tex.iter_mut() {
            *slot = next01() * 2.0 - 1.0;
        }
        for _ in 0..2 {
            let mut prev = 0.0_f32;
            for slot in tex.iter_mut() {
                prev = *slot * (1.0 - a) + prev * a;
                *slot = prev;
            }
        }
        let tex_peak = tex.iter().map(|x| x.abs()).fold(1e-9_f32, f32::max);
        let g = 0.1 * modal_peak / tex_peak;
        for (b, t) in buf.iter_mut().zip(tex.iter()) {
            *b += g * t;
        }
        // Peak-normalise so `level` means attack force, whatever alpha does.
        let peak = buf.iter().map(|x| x.abs()).fold(1e-9_f32, f32::max);
        let g = level / peak;
        for b in buf.iter_mut() {
            *b *= g;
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

/// Mix normalisation for a chord of `n` voices: `0.6 / sqrt(n)` keeps the
/// summed level (and hence loudness) roughly constant however many strings
/// sound, so chords stay in the clipper's clean region instead of saturating
/// into metallic intermodulation hash.
fn mix_norm(n_voices: usize) -> f32 {
    0.6 / (n_voices.max(1) as f32).sqrt()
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

/// Shared pluck-excitation controls: `softness` 0..1 darkens the attack from
/// a bright snap toward a fleshy pick, `level` sets the attack force.
/// Applied to each newly plucked string (a real pick can't change mid-ring).
#[derive(Clone, Debug)]
pub struct Pick {
    pub softness: f32,
    pub level: f32,
}

impl Default for Pick {
    fn default() -> Self {
        // Guitar-like voicing: modal pluck (alpha ~ 1.8) matched to a recorded
        // nylon-string reference, at near-full attack force.
        Pick { softness: 0.7, level: 0.9 }
    }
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
    pick: Arc<Mutex<Pick>>,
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
                let pick_now = pick.lock().unwrap().clone();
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
                                    Voice::new(f, sample_rate, mix_seed(i), blend, pick_now.softness, pick_now.level),
                                    clock + i as u64 * gap,
                                )
                            })
                            .collect();
                        release = 1.0;
                    }
                }
                let releasing = tgt.freqs.is_empty();
                let norm = mix_norm(voices.len());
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
                        s *= norm; // chord-size-compensated level (no clipper slam)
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
        let mut v = Voice::new(110.0, 44100.0, mix_seed(0), 0.5, 0.7, 0.9);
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

    #[test]
    fn pick_softness_darkens_excitation() {
        let raw = Voice::new(110.0, 44100.0, mix_seed(0), 0.5, 0.0, 0.9);
        let soft = Voice::new(110.0, 44100.0, mix_seed(0), 0.5, 0.9, 0.9);
        // Mean adjacent-sample jump = high-frequency content of the burst.
        let roughness = |v: &Voice| {
            v.buf.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>() / v.buf.len() as f32
        };
        let r_raw = roughness(&raw);
        let r_soft = roughness(&soft);
        assert!(r_raw > 0.0, "bright excitation is silent ({r_raw})");
        assert!(r_soft < 0.5 * r_raw, "softness 0.9 barely smooths ({r_soft} vs {r_raw})");
    }

    #[test]
    fn pick_level_scales_attack() {
        let loud = Voice::new(110.0, 44100.0, mix_seed(0), 0.5, 0.0, 1.0);
        let quiet = Voice::new(110.0, 44100.0, mix_seed(0), 0.5, 0.0, 0.5);
        let peak = |v: &Voice| v.buf.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        let (pl, pq) = (peak(&loud), peak(&quiet));
        assert!((pl - 1.0).abs() < 0.1, "full-level peak {pl}");
        assert!((pq - 0.5).abs() < 0.05, "half-level peak {pq}");
    }

    #[test]
    fn set_pick_updates_shared_state() {
        let s = Synth::new();
        s.set_pick(0.7, 0.5);
        let p = s.pick.lock().unwrap();
        assert_eq!((p.softness, p.level), (0.7, 0.5));
    }

    /// Offline renderer for timbre analysis: writes one 2 s pluck per open
    /// string through the exact live chain (mix norm -> tone stack -> tanh).
    /// Only runs when SERENADE_RENDER is set, so plain `cargo test` stays fast.
    #[test]
    fn render_string_samples_for_analysis() {
        if std::env::var("SERENADE_RENDER").is_err() {
            return;
        }
        fn write_wav(path: &str, samples: &[f32]) {
            let data_len = samples.len() * 2;
            let mut v = Vec::with_capacity(44 + data_len);
            v.extend_from_slice(b"RIFF");
            v.extend_from_slice(&(36 + data_len as u32).to_le_bytes());
            v.extend_from_slice(b"WAVEfmt ");
            v.extend_from_slice(&16u32.to_le_bytes());
            v.extend_from_slice(&1u16.to_le_bytes());
            v.extend_from_slice(&1u16.to_le_bytes());
            v.extend_from_slice(&44100u32.to_le_bytes());
            v.extend_from_slice(&88200u32.to_le_bytes());
            v.extend_from_slice(&2u16.to_le_bytes());
            v.extend_from_slice(&16u16.to_le_bytes());
            v.extend_from_slice(b"data");
            v.extend_from_slice(&(data_len as u32).to_le_bytes());
            for &s in samples {
                v.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
            }
            std::fs::write(path, v).unwrap();
        }
        std::fs::create_dir_all("/home/user/renders").unwrap();
        let pick = Pick::default();
        for (name, freq) in
            [("E2", 82.41), ("A2", 110.0), ("D3", 146.83), ("G3", 196.0), ("B3", 246.94), ("E4", 329.63)]
        {
            let mut voice = Voice::new(freq, 44100.0, mix_seed(0), 0.5, pick.softness, pick.level);
            let mut stack = ToneStack::new(44100.0); // flat: raw synth voicing
            let norm = mix_norm(1);
            let samples: Vec<f32> = (0..88200)
                .map(|_| stack.process(voice.next() * norm).tanh() * 0.85)
                .collect();
            write_wav(&format!("/home/user/renders/synth_{name}.wav"), &samples);
        }
    }

    /// Hann-windowed Goertzel magnitude at `freq` over `samples`.
    fn goertzel(samples: &[f32], freq: f32, sample_rate: f32) -> f32 {
        let w = 2.0 * PI * freq / sample_rate;
        let coeff = 2.0 * w.cos();
        let (mut s1, mut s2) = (0.0_f32, 0.0_f32);
        let n = samples.len() as f32;
        for (i, &x) in samples.iter().enumerate() {
            let hann = 0.5 - 0.5 * (2.0 * PI * i as f32 / n).cos();
            let s0 = x * hann + coeff * s1 - s2;
            s2 = s1;
            s1 = s0;
        }
        (s1 * s1 + s2 * s2 - coeff * s1 * s2).sqrt()
    }

    #[test]
    fn pluck_envelope_matches_nylon_reference() {
        // Attack-window harmonic balance of an A2 pluck must sit in the
        // mellow nylon-string envelope fitted to the reference recording
        // (H2 ~ -6, H3 ~ -12, H4 ~ -20 dB, H5 pick-notch below -22 dB).
        // Checked across seeds: no draw may produce harsh spikes.
        for seed_idx in 0..3 {
            let mut v = Voice::new(110.0, 44100.0, mix_seed(seed_idx), 0.5, 0.7, 0.9);
            let out: Vec<f32> = (0..4410).map(|_| v.next()).collect();
            let win = &out[882..4410];
            let h = |k: f32| goertzel(win, 110.0 * k, 44100.0);
            let h1 = h(1.0);
            let db = |k: f32| 20.0 * (h(k) / h1).log10();
            assert!((-10.0..=-3.0).contains(&db(2.0)), "seed {seed_idx}: H2 = {:.1} dB", db(2.0));
            assert!((-17.0..=-8.0).contains(&db(3.0)), "seed {seed_idx}: H3 = {:.1} dB", db(3.0));
            assert!((-26.0..=-14.0).contains(&db(4.0)), "seed {seed_idx}: H4 = {:.1} dB", db(4.0));
            assert!(db(5.0) < -22.0, "seed {seed_idx}: pick notch H5 = {:.1} dB", db(5.0));
            assert!(db(6.0) < -18.0, "seed {seed_idx}: H6 = {:.1} dB", db(6.0));
        }
    }

    #[test]
    fn mix_norm_compensates_chord_size() {
        assert_eq!(mix_norm(0), 0.6); // never divides by zero
        assert_eq!(mix_norm(1), 0.6);
        assert!((mix_norm(4) - 0.3).abs() < 1e-6);
        assert!(mix_norm(6) < mix_norm(2));
    }

    #[test]
    fn chord_mix_does_not_slam_clipper() {
        // Six open strings at once: the normalised mix must stay comfortably
        // below saturation (tanh is ~linear there), otherwise chords gain
        // metallic intermodulation hash.
        let freqs = [82.41, 110.0, 146.83, 196.0, 246.94, 329.63];
        let mut voices: Vec<Voice> = freqs
            .iter()
            .enumerate()
            .map(|(i, &f)| Voice::new(f, 44100.0, mix_seed(i), 0.5, 0.7, 0.9))
            .collect();
        let norm = mix_norm(voices.len());
        let mut peak = 0.0f32;
        for _ in 0..44100 {
            let mut s = 0.0;
            for v in voices.iter_mut() {
                s += v.next();
            }
            peak = peak.max((s * norm).abs());
        }
        assert!(peak < 0.95, "6-string chord peaks at {peak}");
    }
}
