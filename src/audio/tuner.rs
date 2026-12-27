use super::resampler::INTERNAL_SAMPLE_RATE;

/// Analysis window size for guitar pitch detection (~42.7 ms at 48 kHz — captures >3.5 cycles of low E2).
pub const TUNER_WINDOW_SAMPLES: usize = 2048;

/// Standard 6-string guitar tuning (E2 A2 D3 G3 B3 E4).
#[derive(Debug, Clone, Copy)]
pub struct GuitarString {
    pub number: u8, // 6 (thickest) down to 1 (thinnest)
    pub name: &'static str,
    pub freq_hz: f32,
}

pub const STANDARD_GUITAR_STRINGS: [GuitarString; 6] = [
    GuitarString { number: 6, name: "E2", freq_hz: 82.4069 },
    GuitarString { number: 5, name: "A2", freq_hz: 110.0000 },
    GuitarString { number: 4, name: "D3", freq_hz: 146.8324 },
    GuitarString { number: 3, name: "G3", freq_hz: 195.9977 },
    GuitarString { number: 2, name: "B3", freq_hz: 246.9417 },
    GuitarString { number: 1, name: "E4", freq_hz: 329.6276 },
];

const NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// Pitch measurement result for the UI guitar tuner.
#[derive(Debug, Clone)]
pub struct TunerReading {
    pub freq_hz: f32,
    pub note_name: String,
    /// Deviation from the nearest chromatic note in cents (`-50.0 ..= +50.0`).
    pub cents: f32,
    /// Index into `STANDARD_GUITAR_STRINGS` (`0..6`) closest to this pitch.
    pub nearest_string_idx: usize,
    /// Confidence (`0.0 ..= 1.0`, higher is cleaner pitch lock).
    pub confidence: f32,
}

/// Pure-Rust YIN pitch detector tuned specifically for electric & acoustic guitar (`65 Hz .. 1100 Hz`).
pub fn detect_guitar_pitch(samples: &[f32]) -> Option<TunerReading> {
    if samples.len() < TUNER_WINDOW_SAMPLES {
        return None;
    }
    let slice = &samples[samples.len() - TUNER_WINDOW_SAMPLES..];

    // 1. Noise gate — ignore silence / light background hum.
    let rms = (slice.iter().map(|&s| s * s).sum::<f32>() / slice.len() as f32).sqrt();
    if rms < 0.006 {
        return None;
    }

    // Remove DC offset for clean difference function.
    let mean = slice.iter().sum::<f32>() / slice.len() as f32;
    let mut x = [0.0f32; TUNER_WINDOW_SAMPLES];
    for (dst, &src) in x.iter_mut().zip(slice.iter()) {
        *dst = src - mean;
    }

    let sr = INTERNAL_SAMPLE_RATE as f32;
    let min_tau = ((sr / 1100.0).floor() as usize).max(20); // ~43 samples
    let max_tau = ((sr / 65.0).ceil() as usize).min(TUNER_WINDOW_SAMPLES / 2); // ~739 samples
    let half = TUNER_WINDOW_SAMPLES / 2;

    // 2. YIN squared-difference function d(tau) + cumulative mean normalized difference d'(tau).
    let mut cmnd = vec![1.0f32; max_tau + 1];
    let mut running_sum = 0.0f32;

    for tau in 1..=max_tau {
        let mut diff_sum = 0.0f32;
        for i in 0..half {
            let d = x[i] - x[i + tau];
            diff_sum += d * d;
        }
        running_sum += diff_sum;
        cmnd[tau] = if running_sum > 1e-9 {
            diff_sum * (tau as f32) / running_sum
        } else {
            1.0
        };
    }

    // 3. Absolute threshold search (classic YIN threshold ~0.16 avoids octave errors on guitar!).
    const YIN_THRESHOLD: f32 = 0.16;
    let mut best_tau: Option<usize> = None;
    let mut tau = min_tau;
    while tau < max_tau {
        if cmnd[tau] < YIN_THRESHOLD {
            // Walk down to the local valley minimum.
            while tau + 1 <= max_tau && cmnd[tau + 1] < cmnd[tau] {
                tau += 1;
            }
            best_tau = Some(tau);
            break;
        }
        tau += 1;
    }

    // Fallback to global minimum if clean enough (< 0.28).
    let tau_idx = match best_tau {
        Some(t) => t,
        None => {
            let (min_i, min_v) = cmnd[min_tau..=max_tau]
                .iter()
                .enumerate()
                .fold((0usize, f32::MAX), |(bi, bv), (i, &v)| {
                    if v < bv { (i, v) } else { (bi, bv) }
                });
            if min_v < 0.28 {
                min_tau + min_i
            } else {
                return None;
            }
        }
    };

    let confidence = (1.0 - cmnd[tau_idx]).clamp(0.0, 1.0);

    // 4. Parabolic interpolation around `tau_idx` for sub-cent frequency precision!
    let refined_tau = if tau_idx > 1 && tau_idx < max_tau {
        let y0 = cmnd[tau_idx - 1];
        let y1 = cmnd[tau_idx];
        let y2 = cmnd[tau_idx + 1];
        let denom = y0 - 2.0 * y1 + y2;
        if denom.abs() > 1e-7 {
            let shift = (0.5 * (y0 - y2) / denom).clamp(-0.5, 0.5);
            tau_idx as f32 + shift
        } else {
            tau_idx as f32
        }
    } else {
        tau_idx as f32
    };

    let freq_hz = sr / refined_tau;
    if !(65.0..=1100.0).contains(&freq_hz) {
        return None;
    }

    Some(reading_from_freq(freq_hz, confidence))
}

/// Convert a detected frequency in Hz into note name, cents offset, and closest guitar string.
pub fn reading_from_freq(freq_hz: f32, confidence: f32) -> TunerReading {
    // MIDI note: A4 (440 Hz) = 69
    let midi_float = 69.0 + 12.0 * (freq_hz / 440.0).log2();
    let midi_nearest = midi_float.round() as i32;
    let cents = ((midi_float - midi_nearest as f32) * 100.0).clamp(-50.0, 50.0);

    let note_idx = midi_nearest.rem_euclid(12) as usize;
    let octave = (midi_nearest / 12) - 1;
    let note_name = format!("{}{}", NOTE_NAMES[note_idx], octave);

    // Nearest standard guitar string in log-frequency (semitone) space.
    let mut nearest_string_idx = 0usize;
    let mut best_dist = f32::MAX;
    for (i, s) in STANDARD_GUITAR_STRINGS.iter().enumerate() {
        let dist = (freq_hz / s.freq_hz).log2().abs();
        if dist < best_dist {
            best_dist = dist;
            nearest_string_idx = i;
        }
    }

    TunerReading {
        freq_hz,
        note_name,
        cents,
        nearest_string_idx,
        confidence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn synth_guitar_like_tone(freq_hz: f32, len: usize) -> Vec<f32> {
        // Fundamental + realistic guitar harmonics (2nd & 3rd)
        (0..len)
            .map(|i| {
                let t = i as f32 / INTERNAL_SAMPLE_RATE as f32;
                0.55 * (TAU * freq_hz * t).sin()
                    + 0.25 * (TAU * freq_hz * 2.0 * t).sin()
                    + 0.12 * (TAU * freq_hz * 3.0 * t).sin()
            })
            .collect()
    }

    #[test]
    fn detects_all_six_standard_guitar_strings_accurately() {
        for (idx, string) in STANDARD_GUITAR_STRINGS.iter().enumerate() {
            let buf = synth_guitar_like_tone(string.freq_hz, TUNER_WINDOW_SAMPLES);
            let reading = detect_guitar_pitch(&buf)
                .unwrap_or_else(|| panic!("should detect string {}", string.name));
            assert_eq!(reading.note_name, string.name);
            assert_eq!(reading.nearest_string_idx, idx);
            assert!(
                reading.cents.abs() < 2.0,
                "string {} cents offset too large: {}",
                string.name,
                reading.cents
            );
        }
    }

    #[test]
    fn detects_flat_and_sharp_cents_and_rejects_silence() {
        // Silence -> None
        let silence = vec![0.0001f32; TUNER_WINDOW_SAMPLES];
        assert!(detect_guitar_pitch(&silence).is_none());

        // A2 20 cents sharp (~111.28 Hz)
        let sharp_a2 = 110.0 * 2.0f32.powf(20.0 / 1200.0);
        let reading = detect_guitar_pitch(&synth_guitar_like_tone(sharp_a2, TUNER_WINDOW_SAMPLES))
            .expect("should detect sharp A2");
        assert_eq!(reading.note_name, "A2");
        assert!((reading.cents - 20.0).abs() < 2.5, "got {} cents", reading.cents);
    }
}
