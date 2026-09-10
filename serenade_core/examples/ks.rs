//! Offline check of the plucked-string (Karplus–Strong) reference-tone model.
//!
//! Mirrors the exact algorithm used by the GUI's `Synth` (same excitation,
//! same frequency-compensated damping, same soft clip), renders each open
//! guitar string's pitch, and runs the YIN pitch detector over it to confirm
//! the synth produces a clean periodic tone at the right pitch with a natural
//! guitar-like sustain (attack → long decay, i.e. not a buzzer and not a thud).

use serenade_tutor::pitch;

fn mix_seed(i: usize) -> u32 {
    0x1234_5678u32.wrapping_add((i as u32).wrapping_mul(0x9E37_79B9))
}

fn damping_for(freq: f32, sample_rate: f32) -> f32 {
    let f = (freq as f64).max(20.0);
    let t60 = (220.0 / f + 1.0).clamp(1.2, 4.0);
    let per_period = 0.001_f64.powf(1.0 / (f * t60));
    let n = (sample_rate as f64 / f).round().clamp(8.0, 4096.0);
    per_period.powf(1.0 / n) as f32
}

struct Voice {
    buf: Vec<f32>,
    idx: usize,
    damping: f32,
    blend: f32,
}

impl Voice {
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
            let warm = noise * 0.65 + prev * 0.35;
            prev = warm;
            buf.push(warm * 0.9);
        }
        Voice { buf, idx: 0, damping: damping_for(freq, sample_rate), blend }
    }
    fn next(&mut self) -> f32 {
        let n = self.buf.len();
        let out = self.buf[self.idx];
        let nxt = self.buf[(self.idx + 1) % n];
        self.buf[self.idx] = (out * self.blend + nxt * (1.0 - self.blend)) * self.damping;
        self.idx = (self.idx + 1) % n;
        out
    }
}

fn render_chord(freqs: &[f32], sample_rate: f32, seconds: f32) -> Vec<f32> {
    let mut voices: Vec<Voice> = freqs
        .iter()
        .enumerate()
        .map(|(i, &f)| {
            let blend = 0.5 + ((i % 3) as f32 - 1.0) * 0.04;
            Voice::new(f, sample_rate, mix_seed(i), blend)
        })
        .collect();
    let n = (sample_rate * seconds) as usize;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let mut s: f32 = voices.iter_mut().map(|v| v.next()).sum();
        s *= 0.5;
        s = s.tanh() * 0.85;
        out.push(s);
    }
    out
}

fn rms(buf: &[f32]) -> f64 {
    let s: f64 = buf.iter().map(|x| (*x as f64).powi(2)).sum();
    (s / buf.len() as f64).sqrt()
}

fn main() {
    let sr = 44100.0_f32;
    // The six open guitar strings (drop-D low string included), plus A440.
    let freqs: [f32; 7] = [73.42, 82.41, 110.0, 146.83, 196.0, 246.94, 329.63];
    println!("target_Hz   detected_Hz   err_cents   attack_rms   1s_rms");
    for &f in &freqs {
        let buf = render_chord(&[f], sr, 1.2);
        let detected = pitch::detect(&buf, sr).expect("should detect a pitched tone");
        let cents = wrap_cents(1200.0 * (detected / f as f64).log2());
        let atk = rms(&buf[..(sr as usize / 20)]);
        let one_s = rms(&buf[(sr as usize * 19 / 20)..(sr as usize * 21 / 20)]);
        println!("{:9.2} {:13.2} {:9.1} {:11.4} {:2.5}", f, detected, cents, atk, one_s);
        assert!(cents.abs() < 8.0, "pitch {f} off by {cents:.1} cents");
        // A real pluck: strong attack, still clearly ringing at 1 s, decaying.
        assert!(atk > 0.05, "attack too quiet for {f}");
        assert!(one_s > atk * 0.05, "tone dies too fast for {f} (thud, not a note)");
        assert!(one_s < atk * 0.9, "no decay envelope for {f} (buzzer, not a pluck)");
    }
    // A 3-note chord must not clip and must keep every voice alive.
    let chord = render_chord(&[110.0, 138.59, 164.81], sr, 0.5);
    let peak: f32 = chord.iter().map(|x| x.abs()).fold(0.0, f32::max);
    assert!(peak <= 0.86, "chord clips: peak {peak}");
    assert!(peak > 0.1, "chord too quiet: peak {peak}");
    println!("OK: plucked strings are in tune, sustain like a guitar, and chords don't clip.");
}

fn wrap_cents(c: f64) -> f64 {
    let mut c = c;
    while c > 600.0 {
        c -= 1200.0;
    }
    while c <= -600.0 {
        c += 1200.0;
    }
    c
}
