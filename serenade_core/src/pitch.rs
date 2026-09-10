//! Monophonic pitch detection using the YIN algorithm.
//!
//! YIN (de Cheveigné & Kawahara, 2002) is a robust, self-contained method for
//! fundamental-frequency estimation that works well for a single sustained
//! guitar note.  We use the cumulative-mean-normalised difference function and a
//! threshold to pick the first periodicity dip, then refine it parabolically.

/// Pitch range (Hz) we care about for classical guitar.
pub const F_MIN: f64 = 45.0; //   low A# / dropped tunings
pub const F_MAX: f64 = 1100.0; //  upper frets on the high e string

/// Return the estimated fundamental frequency (Hz) of `frames`, if one is
/// clearly present.  `sample_rate` is the sample rate of `frames`.
pub fn detect(frames: &[f32], sample_rate: f32) -> Option<f64> {
    detect_range(frames, sample_rate, F_MIN, F_MAX)
}

/// Same as [`detect`] but with an explicit frequency range.
pub fn detect_range(frames: &[f32], sample_rate: f32, f_min: f64, f_max: f64) -> Option<f64> {
    let sr = sample_rate as f64;
    if frames.len() < 512 || sr <= 0.0 {
        return None;
    }

    let tau_min = ((sr / f_max) as usize).max(2);
    let tau_max = ((sr / f_min) as usize).min(frames.len() / 2);
    if tau_min >= tau_max {
        return None;
    }

    // Difference function d(tau) over the candidate lags.
    let n = frames.len();
    let mut d = vec![0.0_f64; tau_max + 1];

    for tau in tau_min..=tau_max {
        let mut sum = 0.0;
        for j in 0..(n - tau) {
            let diff = frames[j] as f64 - frames[j + tau] as f64;
            sum += diff * diff;
        }
        d[tau] = sum;
    }

    // Cumulative-mean-normalised difference function dn(tau).
    let mut running = 0.0;
    for tau in 1..=tau_max {
        running += d[tau];
        dn(&mut d, tau, running);
    }
    // d[0] is unused / 0; set it large so we never pick lag 0.
    d[0] = f64::INFINITY;

    // Find the first dip below the threshold.
    let threshold = 0.15;
    let mut chosen = None;
    for tau in tau_min..=tau_max {
        if d[tau] < threshold {
            // Require a local minimum (guard against a steep edge before dip).
            let prev = if tau > tau_min { d[tau - 1] } else { f64::INFINITY };
            let next = if tau < tau_max { d[tau + 1] } else { f64::INFINITY };
            if d[tau] <= prev && d[tau] <= next {
                chosen = Some(tau);
                break;
            }
        }
    }

    let tau = match chosen {
        Some(t) => t,
        None => {
            // No dip below threshold — fall back to the global minimum.
            let mut best_tau = tau_min;
            let mut best_val = f64::INFINITY;
            for tau in tau_min..=tau_max {
                if d[tau] < best_val {
                    best_val = d[tau];
                    best_tau = tau;
                }
            }
            if best_val > 0.5 {
                return None; // too noisy / not a clear periodic note
            }
            best_tau
        }
    };

    // Parabolic interpolation around the chosen lag for sub-sample accuracy.
    let refined = if tau > 1 && tau < tau_max {
        let s0 = d[tau - 1];
        let s1 = d[tau];
        let s2 = d[tau + 1];
        let denom = s0 - 2.0 * s1 + s2;
        if denom.abs() > 1e-9 {
            let delta = 0.5 * (s0 - s2) / denom;
            if delta.abs() < 0.5 {
                tau as f64 + delta
            } else {
                tau as f64
            }
        } else {
            tau as f64
        }
    } else {
        tau as f64
    };

    let freq = sr / refined;
    if freq < f_min || freq > f_max {
        return None;
    }
    Some(freq)
}

/// In-place cumulative-mean normalisation: d[tau] *= tau / running.
fn dn(d: &mut [f64], tau: usize, running: f64) {
    if running > 1e-12 && tau > 0 {
        let v = d[tau] * tau as f64 / running;
        // d[0] is the (unused) normalisation anchor; store into current tau.
        d[tau] = v;
    } else {
        d[tau] = f64::INFINITY;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f64, sr: f64, n: usize) -> Vec<f32> {
        (0..n).map(|i| ((2.0 * std::f64::consts::PI * freq * i as f64 / sr) as f32).sin()).collect()
    }

    #[test]
    fn detects_a_440() {
        let sr = 8000.0;
        let buf = sine(440.0, sr, 4000);
        let f = detect_range(&buf, sr as f32, 300.0, 600.0).expect("should detect");
        assert!((f - 440.0).abs() < 3.0, "got {f}");
    }

    #[test]
    fn detects_low_e() {
        let sr = 8000.0;
        let buf = sine(82.4, sr, 8000);
        let f = detect_range(&buf, sr as f32, 60.0, 120.0).expect("should detect");
        assert!((f - 82.4).abs() < 2.0, "got {f}");
    }

    #[test]
    fn silence_returns_none() {
        let buf = vec![0.0_f32; 4000];
        assert!(detect(&buf, 8000.0).is_none());
    }
}
