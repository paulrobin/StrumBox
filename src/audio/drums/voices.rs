use std::f32::consts::TAU;
use std::sync::Arc;

use crate::audio::resampler::INTERNAL_SAMPLE_RATE;

use super::pattern::{DrumKit, XorShift64, NUM_DRUM_VOICES};

/// Pre-synthesized stereo one-shot waveforms for all 6 voices of a `DrumKit` at 48 kHz.
pub struct DrumKitSamples {
    pub kit: DrumKit,
    /// `(left, right)` stereo samples per `DrumVoice`.
    pub voices: [(Vec<f32>, Vec<f32>); NUM_DRUM_VOICES],
}

impl DrumKitSamples {
    pub fn build(kit: DrumKit) -> Arc<Self> {
        Arc::new(Self {
            kit,
            voices: [
                synth_crash(kit),
                synth_open_hat(kit),
                synth_closed_hat(kit),
                synth_tom(kit),
                synth_snare(kit),
                synth_kick(kit),
            ],
        })
    }
}

fn synth_kick(kit: DrumKit) -> (Vec<f32>, Vec<f32>) {
    let (dur, f_start, f_end, pitch_decay, amp_decay, click_gain, drive) = match kit {
        DrumKit::Rock => (
            0.32,
            155.0_f32,
            49.0_f32,
            34.0_f32,
            11.5_f32,
            0.35_f32,
            1.35_f32,
        ),
        DrumKit::Electronic808 => (0.52, 125.0, 38.0, 26.0, 5.2, 0.20, 1.55),
        DrumKit::WarmLofi => (0.28, 120.0, 52.0, 38.0, 13.0, 0.14, 1.15),
    };
    let len = (dur * INTERNAL_SAMPLE_RATE as f32) as usize;
    let mut l = Vec::with_capacity(len);
    let mut r = Vec::with_capacity(len);
    let mut phase = 0.0f32;
    let mut rng = XorShift64::new(101);

    for i in 0..len {
        let t = i as f32 / INTERNAL_SAMPLE_RATE as f32;
        let freq = f_end + (f_start - f_end) * (-t * pitch_decay).exp();
        phase += TAU * freq / INTERNAL_SAMPLE_RATE as f32;

        let attack = (t / 0.0008).min(1.0);
        let env = (-t * amp_decay).exp() * attack;
        let body = phase.sin() * env;

        // Crisp wooden beater click transient
        let click_env = (-t * 420.0).exp();
        let click = (rng.next_f32() * 0.5 + (TAU * 1800.0 * t).sin() * 0.5) * click_env * click_gain;

        let sample = ((body + click) * drive).tanh() * 0.92;
        l.push(sample);
        r.push(sample);
    }
    (l, r)
}

fn synth_snare(kit: DrumKit) -> (Vec<f32>, Vec<f32>) {
    let (dur, body_f0, body_f1, body_gain, noise_gain, noise_decay, lp_alpha) = match kit {
        DrumKit::Rock => (
            0.24,
            215.0_f32,
            155.0_f32,
            0.58_f32,
            0.65_f32,
            19.0_f32,
            0.62_f32,
        ),
        DrumKit::Electronic808 => (0.22, 195.0, 170.0, 0.42, 0.72, 22.0, 0.78),
        DrumKit::WarmLofi => (0.20, 185.0, 135.0, 0.55, 0.46, 23.0, 0.36),
    };
    let len = (dur * INTERNAL_SAMPLE_RATE as f32) as usize;
    let mut l = Vec::with_capacity(len);
    let mut r = Vec::with_capacity(len);
    let mut phase = 0.0f32;
    let mut rng_l = XorShift64::new(202);
    let mut rng_r = XorShift64::new(203);
    let mut prev_in_l = 0.0f32;
    let mut prev_in_r = 0.0f32;
    let mut lp_l = 0.0f32;
    let mut lp_r = 0.0f32;

    for i in 0..len {
        let t = i as f32 / INTERNAL_SAMPLE_RATE as f32;
        let attack = (t / 0.0005).min(1.0);

        let freq = body_f1 + (body_f0 - body_f1) * (-t * 45.0).exp();
        phase += TAU * freq / INTERNAL_SAMPLE_RATE as f32;
        let body = phase.sin() * (-t * 28.0).exp() * body_gain;

        // High-pass then low-pass filtered snare wires noise
        let n_l = rng_l.next_f32();
        let n_r = rng_r.next_f32();
        let hp_l = n_l - prev_in_l * 0.72;
        let hp_r = n_r - prev_in_r * 0.72;
        prev_in_l = n_l;
        prev_in_r = n_r;
        lp_l += lp_alpha * (hp_l - lp_l);
        lp_r += lp_alpha * (hp_r - lp_r);

        // Extra 808 multi-snap clap texture in the first 25 ms
        let snap_mult = if kit == DrumKit::Electronic808 && t < 0.026 {
            let pulse = ((t * 120.0) % 1.0) < 0.55;
            if pulse {
                1.15
            } else {
                0.45
            }
        } else {
            1.0
        };

        let n_env = (-t * noise_decay).exp() * noise_gain * snap_mult;
        let sl = ((body + lp_l * n_env) * attack * 1.25).tanh() * 0.85;
        let sr = ((body + lp_r * n_env) * attack * 1.25).tanh() * 0.85;
        l.push(sl);
        r.push(sr);
    }
    (l, r)
}

fn synth_hihat(kit: DrumKit, open: bool) -> (Vec<f32>, Vec<f32>) {
    let (dur, decay, metallic_gain, bright) = match (kit, open) {
        (DrumKit::Rock, false) => (0.065, 68.0_f32, 0.35_f32, 0.86_f32),
        (DrumKit::Rock, true) => (0.34, 9.5, 0.38, 0.88),
        (DrumKit::Electronic808, false) => (0.055, 78.0, 0.52, 0.92),
        (DrumKit::Electronic808, true) => (0.38, 8.2, 0.55, 0.92),
        (DrumKit::WarmLofi, false) => (0.06, 72.0, 0.22, 0.60),
        (DrumKit::WarmLofi, true) => (0.28, 11.5, 0.25, 0.62),
    };
    let len = (dur * INTERNAL_SAMPLE_RATE as f32) as usize;
    let mut l = Vec::with_capacity(len);
    let mut r = Vec::with_capacity(len);
    let mut rng = XorShift64::new(if open { 304 } else { 303 });
    let mut prev = 0.0f32;
    let mut lp = 0.0f32;

    // Classic TR-808 inharmonic metallic ratios shifted into crisp cymbal sparkle band
    let freqs: [f32; 6] = [3200.0, 4180.0, 5070.0, 6240.0, 7180.0, 8850.0];

    for i in 0..len {
        let t = i as f32 / INTERNAL_SAMPLE_RATE as f32;
        let attack = (t / 0.0004).min(1.0);
        let env = (-t * decay).exp() * attack;

        let n = rng.next_f32();
        let hp = n - prev * 0.90;
        prev = n;

        let mut metal = 0.0f32;
        for &f in &freqs {
            let s = (TAU * f * t).sin();
            metal += if s >= 0.0 { 0.16 } else { -0.16 };
        }

        let raw = hp * (1.0 - metallic_gain) + metal * metallic_gain;
        lp += bright * (raw - lp);
        let out = lp * env * if open { 0.44 } else { 0.42 };

        // Slight natural right placement like an acoustic drum kit
        l.push(out * 0.76);
        r.push(out * 1.0);
    }
    (l, r)
}

fn synth_closed_hat(kit: DrumKit) -> (Vec<f32>, Vec<f32>) {
    synth_hihat(kit, false)
}

fn synth_open_hat(kit: DrumKit) -> (Vec<f32>, Vec<f32>) {
    synth_hihat(kit, true)
}

fn synth_tom(kit: DrumKit) -> (Vec<f32>, Vec<f32>) {
    let (dur, f0, f1, decay) = match kit {
        DrumKit::Rock => (0.30, 195.0_f32, 102.0_f32, 11.5_f32),
        DrumKit::Electronic808 => (0.34, 175.0, 78.0, 9.5),
        DrumKit::WarmLofi => (0.26, 165.0, 96.0, 14.0),
    };
    let len = (dur * INTERNAL_SAMPLE_RATE as f32) as usize;
    let mut l = Vec::with_capacity(len);
    let mut r = Vec::with_capacity(len);
    let mut phase = 0.0f32;
    let mut rng = XorShift64::new(404);

    for i in 0..len {
        let t = i as f32 / INTERNAL_SAMPLE_RATE as f32;
        let attack = (t / 0.0008).min(1.0);
        let freq = f1 + (f0 - f1) * (-t * 22.0).exp();
        phase += TAU * freq / INTERNAL_SAMPLE_RATE as f32;

        let body = (phase.sin() + (phase * 1.52).sin() * 0.16) * (-t * decay).exp();
        let stick = rng.next_f32() * (-t * 260.0).exp() * 0.22;
        let sample = ((body + stick) * attack * 1.15).tanh() * 0.78;

        // Slight left pan to balance hi-hats on the right
        l.push(sample * 1.0);
        r.push(sample * 0.74);
    }
    (l, r)
}

fn synth_crash(kit: DrumKit) -> (Vec<f32>, Vec<f32>) {
    let (dur, decay, bright) = match kit {
        DrumKit::Rock => (1.15, 3.1_f32, 0.80_f32),
        DrumKit::Electronic808 => (1.05, 3.4, 0.88),
        DrumKit::WarmLofi => (0.95, 3.8, 0.52),
    };
    let len = (dur * INTERNAL_SAMPLE_RATE as f32) as usize;
    let mut l = Vec::with_capacity(len);
    let mut r = Vec::with_capacity(len);
    let mut rng_l = XorShift64::new(505);
    let mut rng_r = XorShift64::new(506);
    let mut prev_l = 0.0f32;
    let mut prev_r = 0.0f32;
    let mut lp_l = 0.0f32;
    let mut lp_r = 0.0f32;

    let shimmer_freqs: [f32; 5] = [2340.0, 3490.0, 4810.0, 6120.0, 7740.0];

    for i in 0..len {
        let t = i as f32 / INTERNAL_SAMPLE_RATE as f32;
        let attack = (t / 0.0025).min(1.0);
        let env = (-t * decay).exp() * attack;

        let nl = rng_l.next_f32();
        let nr = rng_r.next_f32();
        let hpl = nl - prev_l * 0.86;
        let hpr = nr - prev_r * 0.86;
        prev_l = nl;
        prev_r = nr;

        let mut shim = 0.0f32;
        for (idx, &f) in shimmer_freqs.iter().enumerate() {
            shim += (TAU * f * t + idx as f32).sin() * 0.14;
        }

        lp_l += bright * ((hpl * 0.75 + shim * 0.25) - lp_l);
        lp_r += bright * ((hpr * 0.75 - shim * 0.25) - lp_r);

        l.push(lp_l * env * 0.44);
        r.push(lp_r * env * 0.44);
    }
    (l, r)
}
