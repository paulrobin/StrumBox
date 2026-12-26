use std::f32::consts::TAU;

use super::resampler::INTERNAL_SAMPLE_RATE;

/// Sample-accurate synthesized woodblock metronome running at 48 kHz.
/// Precomputes short click waveforms once so real-time audio callbacks do zero math/allocations.
pub struct Metronome {
    accent_click: Vec<f32>,
    normal_click: Vec<f32>,
    volume: f32,
}

impl Metronome {
    pub fn new() -> Self {
        Self {
            accent_click: synth_woodblock(1320.0, 2640.0, 0.024, 1.0),
            normal_click: synth_woodblock(880.0, 1760.0, 0.018, 0.72),
            volume: 0.45,
        }
    }

    #[inline]
    pub fn frames_per_beat(bpm: u16) -> f64 {
        let clamped = bpm.clamp(40, 240) as f64;
        (60.0 / clamped) * INTERNAL_SAMPLE_RATE as f64
    }

    /// Return the 1-indexed beat number (`1..=4`) within a 4/4 bar at `pos_48k`.
    #[inline]
    pub fn beat_in_bar(pos_48k: f64, bpm: u16) -> u8 {
        let fpb = Self::frames_per_beat(bpm);
        let beat_idx = (pos_48k.max(0.0) / fpb).floor() as u64;
        ((beat_idx % 4) + 1) as u8
    }

    /// Look up the metronome sample at exact 48 kHz timeline position `pos_48k`.
    #[inline]
    pub fn sample_at_frame(&self, pos_48k: f64, bpm: u16) -> f32 {
        if pos_48k < 0.0 {
            return 0.0;
        }
        let fpb = Self::frames_per_beat(bpm);
        let beat_idx = (pos_48k / fpb).floor() as u64;
        let offset = (pos_48k - beat_idx as f64 * fpb) as usize;
        let is_accent = beat_idx % 4 == 0;

        let click = if is_accent {
            &self.accent_click
        } else {
            &self.normal_click
        };

        if offset < click.len() {
            click[offset] * self.volume
        } else {
            0.0
        }
    }
}

/// Synthesize a crisp, pleasant woodblock-style tick with a sharp attack and fast decay.
fn synth_woodblock(freq_hz: f32, harmonic_hz: f32, duration_secs: f32, gain: f32) -> Vec<f32> {
    let len = ((duration_secs * INTERNAL_SAMPLE_RATE as f32).round() as usize).max(1);
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let t = i as f32 / INTERNAL_SAMPLE_RATE as f32;
        // Fast attack ramp (0.5 ms) avoids harsh DC clicks while keeping crisp transient.
        let attack = (t / 0.0005).min(1.0);
        let body_env = (-t * 210.0).exp();
        let transient_env = (-t * 900.0).exp();

        let body = (TAU * freq_hz * t).sin() * body_env;
        let transient = (TAU * harmonic_hz * t).sin() * transient_env * 0.45;
        out.push((body + transient) * attack * gain);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metronome_accents_beat_one_and_is_silent_between_beats() {
        let m = Metronome::new();
        let bpm = 120; // 0.5 s per beat = 24,000 frames per beat
        assert!((Metronome::frames_per_beat(bpm) - 24_000.0).abs() < 1e-6);

        // Peak amplitude during Beat 1 vs Beat 2
        let beat1_peak: f32 = (0..1000)
            .map(|i| m.sample_at_frame(i as f64, bpm).abs())
            .fold(0.0, f32::max);
        let beat2_peak: f32 = (0..1000)
            .map(|i| m.sample_at_frame(24_000.0 + i as f64, bpm).abs())
            .fold(0.0, f32::max);

        assert!(beat1_peak > 0.25, "beat 1 should be clearly audible");
        assert!(beat2_peak > 0.15, "beat 2 should be audible");
        assert!(beat1_peak > beat2_peak, "beat 1 should be accented louder than beat 2");

        // Halfway between beats should be dead silent
        assert_eq!(m.sample_at_frame(12_000.0, bpm), 0.0);

        // Beat numbers wrap 1..=4
        assert_eq!(Metronome::beat_in_bar(0.0, bpm), 1);
        assert_eq!(Metronome::beat_in_bar(24_000.0, bpm), 2);
        assert_eq!(Metronome::beat_in_bar(48_000.0, bpm), 3);
        assert_eq!(Metronome::beat_in_bar(72_000.0, bpm), 4);
        assert_eq!(Metronome::beat_in_bar(96_000.0, bpm), 1);
    }
}
