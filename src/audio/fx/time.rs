use std::f32::consts::{FRAC_PI_2, TAU};

use super::{DelaySubdiv, ReverbMode};

/// Stereo quadrature-LFO Chorus for shimmering clean intros and wide guitar layers.
pub(super) struct StereoChorus {
    sr: f32,
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    write_pos: usize,
    phase: f32,
}

impl StereoChorus {
    pub(super) fn new(sr: f32) -> Self {
        let sr = sr.max(8_000.0);
        let len = ((sr * 0.05) as usize).max(64);
        Self {
            sr,
            buf_l: vec![0.0; len],
            buf_r: vec![0.0; len],
            write_pos: 0,
            phase: 0.0,
        }
    }

    pub(super) fn reset(&mut self) {
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.write_pos = 0;
        self.phase = 0.0;
    }

    #[inline]
    fn read_frac(buf: &[f32], write_pos: usize, delay_samples: f32) -> f32 {
        let len = buf.len();
        let d = delay_samples.clamp(1.0, (len - 2) as f32);
        let pos = write_pos as f32 + len as f32 - d;
        let idx0 = (pos as usize) % len;
        let idx1 = (idx0 + 1) % len;
        let frac = pos - pos.floor();
        buf[idx0] + (buf[idx1] - buf[idx0]) * frac
    }

    #[inline]
    pub(super) fn process_stereo(&mut self, l: f32, r: f32, mix: f32, rate: f32) -> (f32, f32) {
        let hz = 0.25 + rate.clamp(0.0, 1.0) * 3.25;
        let lfo_l = self.phase.sin();
        let lfo_r = (self.phase + FRAC_PI_2).sin();
        self.phase += TAU * hz / self.sr;
        if self.phase >= TAU {
            self.phase -= TAU;
        }

        let base_ms = 13.0_f32;
        let depth_ms = 5.5_f32;
        let dl = (base_ms + lfo_l * depth_ms) * 0.001 * self.sr;
        let dr = (base_ms + lfo_r * depth_ms) * 0.001 * self.sr;

        let wet_l = Self::read_frac(&self.buf_l, self.write_pos, dl);
        let wet_r = Self::read_frac(&self.buf_r, self.write_pos, dr);

        self.buf_l[self.write_pos] = l;
        self.buf_r[self.write_pos] = r;
        self.write_pos = (self.write_pos + 1) % self.buf_l.len();

        let m = mix.clamp(0.0, 1.0) * 0.65;
        (l * (1.0 - m * 0.35) + wet_l * m, r * (1.0 - m * 0.35) + wet_r * m)
    }
}

/// BPM-synced warm analog stereo Delay with gentle 3.2 kHz feedback damping.
pub(super) struct StereoDelay {
    sr: f32,
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    write_pos: usize,
    cur_delay_samples: f32,
    lp_l: f32,
    lp_r: f32,
    lp_alpha: f32,
}

impl StereoDelay {
    pub(super) fn new(sr: f32) -> Self {
        let sr = sr.max(8_000.0);
        // Up to 1.8 s so 1/4 note fits down to 40 BPM with stereo offset headroom
        let len = ((sr * 1.8) as usize).max(1024);
        let lp_alpha = (1.0 - (-TAU * 3200.0 / sr).exp()).clamp(0.05, 0.95);
        Self {
            sr,
            buf_l: vec![0.0; len],
            buf_r: vec![0.0; len],
            write_pos: 0,
            cur_delay_samples: 0.25 * sr,
            lp_l: 0.0,
            lp_r: 0.0,
            lp_alpha,
        }
    }

    pub(super) fn reset(&mut self) {
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.write_pos = 0;
        self.lp_l = 0.0;
        self.lp_r = 0.0;
    }

    #[inline]
    fn read_frac(buf: &[f32], write_pos: usize, delay_samples: f32) -> f32 {
        let len = buf.len();
        let d = delay_samples.clamp(1.0, (len - 2) as f32);
        let pos = write_pos as f32 + len as f32 - d;
        let idx0 = (pos as usize) % len;
        let idx1 = (idx0 + 1) % len;
        let frac = pos - pos.floor();
        buf[idx0] + (buf[idx1] - buf[idx0]) * frac
    }

    #[inline]
    pub(super) fn process_stereo(
        &mut self,
        l: f32,
        r: f32,
        subdiv: DelaySubdiv,
        mix: f32,
        feedback: f32,
        bpm: u16,
    ) -> (f32, f32) {
        let beat_secs = 60.0 / (bpm.clamp(40, 240) as f32);
        let target_secs = match subdiv {
            DelaySubdiv::Slap => 0.095,
            DelaySubdiv::Eighth => beat_secs * 0.5,
            DelaySubdiv::DottedEighth => beat_secs * 0.75,
            DelaySubdiv::Quarter => beat_secs,
        };
        let max_d = (self.buf_l.len() as f32 * 0.94).max(16.0);
        let target_samples = (target_secs * self.sr).clamp(16.0, max_d);
        // Smooth glide when tempo/subdivision changes so there are no clicks
        self.cur_delay_samples += (target_samples - self.cur_delay_samples) * 0.002;

        let dl = self.cur_delay_samples;
        let dr = (self.cur_delay_samples * 1.028).min(max_d);

        let tap_l = Self::read_frac(&self.buf_l, self.write_pos, dl);
        let tap_r = Self::read_frac(&self.buf_r, self.write_pos, dr);

        // Warm analog low-pass inside feedback loop
        self.lp_l += self.lp_alpha * (tap_l - self.lp_l);
        self.lp_r += self.lp_alpha * (tap_r - self.lp_r);
        if self.lp_l.abs() < 1e-20 {
            self.lp_l = 0.0;
        }
        if self.lp_r.abs() < 1e-20 {
            self.lp_r = 0.0;
        }

        let fb = feedback.clamp(0.0, 0.82);
        // Subtle stereo ping-pong cross-blend (75% straight, 25% cross)
        let fb_l = (self.lp_l * 0.75 + self.lp_r * 0.25) * fb;
        let fb_r = (self.lp_r * 0.75 + self.lp_l * 0.25) * fb;

        self.buf_l[self.write_pos] = (l + fb_l).clamp(-2.0, 2.0);
        self.buf_r[self.write_pos] = (r + fb_r).clamp(-2.0, 2.0);
        self.write_pos = (self.write_pos + 1) % self.buf_l.len();

        let m = mix.clamp(0.0, 1.0) * 0.80;
        (l + tap_l * m, r + tap_r * m)
    }
}

/// Damped comb filter used inside Stereo Freeverb.
struct Comb {
    buf: Vec<f32>,
    idx: usize,
    filter_store: f32,
}

impl Comb {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(16)],
            idx: 0,
            filter_store: 0.0,
        }
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
        self.filter_store = 0.0;
    }

    #[inline]
    fn process(&mut self, input: f32, feedback: f32, damp: f32) -> f32 {
        let output = self.buf[self.idx];
        let fs = output * (1.0 - damp) + self.filter_store * damp;
        self.filter_store = if fs.abs() < 1e-20 { 0.0 } else { fs };
        let next = input + self.filter_store * feedback;
        self.buf[self.idx] = if next.abs() < 1e-20 { 0.0 } else { next };
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        output
    }
}

/// Series allpass diffuser used inside Stereo Freeverb.
struct Allpass {
    buf: Vec<f32>,
    idx: usize,
}

impl Allpass {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(8)],
            idx: 0,
        }
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let buf_out = self.buf[self.idx];
        let out = -input + buf_out;
        let next = input + buf_out * 0.5;
        self.buf[self.idx] = if next.abs() < 1e-20 { 0.0 } else { next };
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        out
    }
}

const COMB_TUNINGS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASS_TUNINGS: [usize; 4] = [556, 441, 341, 225];
const STEREO_SPREAD: usize = 23;

/// Classic 8-comb + 4-allpass Stereo Freeverb (pure Rust, zero audio-thread allocations).
pub(super) struct StereoReverb {
    combs_l: [Comb; 8],
    combs_r: [Comb; 8],
    allpasses_l: [Allpass; 4],
    allpasses_r: [Allpass; 4],
}

impl StereoReverb {
    pub(super) fn new(sr: f32) -> Self {
        let scale = sr.max(8_000.0) / 44_100.0;
        let scaled = |n: usize| ((n as f32 * scale).round() as usize).max(16);

        let combs_l = std::array::from_fn(|i| Comb::new(scaled(COMB_TUNINGS[i])));
        let combs_r =
            std::array::from_fn(|i| Comb::new(scaled(COMB_TUNINGS[i] + STEREO_SPREAD)));
        let allpasses_l = std::array::from_fn(|i| Allpass::new(scaled(ALLPASS_TUNINGS[i])));
        let allpasses_r =
            std::array::from_fn(|i| Allpass::new(scaled(ALLPASS_TUNINGS[i] + STEREO_SPREAD)));

        Self {
            combs_l,
            combs_r,
            allpasses_l,
            allpasses_r,
        }
    }

    pub(super) fn reset(&mut self) {
        for c in &mut self.combs_l {
            c.reset();
        }
        for c in &mut self.combs_r {
            c.reset();
        }
        for a in &mut self.allpasses_l {
            a.reset();
        }
        for a in &mut self.allpasses_r {
            a.reset();
        }
    }

    #[inline]
    pub(super) fn process_stereo(
        &mut self,
        l: f32,
        r: f32,
        mode: ReverbMode,
        mix: f32,
        size: f32,
    ) -> (f32, f32) {
        let s = size.clamp(0.0, 1.0);
        let (fb_base, fb_span, damp) = match mode {
            ReverbMode::Room => (0.64_f32, 0.16_f32, 0.42_f32),
            ReverbMode::Hall => (0.76_f32, 0.14_f32, 0.30_f32),
            ReverbMode::Arena => (0.83_f32, 0.12_f32, 0.20_f32),
        };
        let feedback = (fb_base + s * fb_span).min(0.95);
        let input = (l + r) * 0.015;

        let mut out_l = 0.0f32;
        let mut out_r = 0.0f32;
        for c in &mut self.combs_l {
            out_l += c.process(input, feedback, damp);
        }
        for c in &mut self.combs_r {
            out_r += c.process(input, feedback, damp);
        }
        for a in &mut self.allpasses_l {
            out_l = a.process(out_l);
        }
        for a in &mut self.allpasses_r {
            out_r = a.process(out_r);
        }

        let m = mix.clamp(0.0, 1.0);
        let wet_gain = m * 1.15;
        let dry_gain = 1.0 - m * 0.30;
        (l * dry_gain + out_l * wet_gain, r * dry_gain + out_r * wet_gain)
    }
}
