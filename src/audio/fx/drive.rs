use std::f32::consts::TAU;

use super::DriveMode;

/// Direct Form II Transposed biquad filter (zero allocations, denormal-safe).
#[derive(Clone, Copy)]
pub(super) struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    pub(super) fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    pub(super) fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    #[inline]
    pub(super) fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        let z1_next = self.b1 * x - self.a1 * y + self.z2;
        let z2_next = self.b2 * x - self.a2 * y;
        self.z1 = if z1_next.abs() < 1e-20 { 0.0 } else { z1_next };
        self.z2 = if z2_next.abs() < 1e-20 { 0.0 } else { z2_next };
        y
    }

    fn set_normalized(&mut self, b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) {
        let inv = 1.0 / a0.max(1e-12);
        self.b0 = b0 * inv;
        self.b1 = b1 * inv;
        self.b2 = b2 * inv;
        self.a1 = a1 * inv;
        self.a2 = a2 * inv;
    }

    pub(super) fn set_high_pass(&mut self, sr: f32, freq: f32, q: f32) {
        let f = freq.clamp(20.0, sr * 0.45);
        let w0 = TAU * f / sr;
        let (sin_w, cos_w) = w0.sin_cos();
        let alpha = sin_w / (2.0 * q.max(0.1));
        let b0 = (1.0 + cos_w) * 0.5;
        let b1 = -(1.0 + cos_w);
        let b2 = (1.0 + cos_w) * 0.5;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * cos_w;
        let a2 = 1.0 - alpha;
        self.set_normalized(b0, b1, b2, a0, a1, a2);
    }

    pub(super) fn set_low_pass(&mut self, sr: f32, freq: f32, q: f32) {
        let f = freq.clamp(20.0, sr * 0.45);
        let w0 = TAU * f / sr;
        let (sin_w, cos_w) = w0.sin_cos();
        let alpha = sin_w / (2.0 * q.max(0.1));
        let b0 = (1.0 - cos_w) * 0.5;
        let b1 = 1.0 - cos_w;
        let b2 = (1.0 - cos_w) * 0.5;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * cos_w;
        let a2 = 1.0 - alpha;
        self.set_normalized(b0, b1, b2, a0, a1, a2);
    }

    pub(super) fn set_peaking_eq(&mut self, sr: f32, freq: f32, q: f32, gain_db: f32) {
        let f = freq.clamp(20.0, sr * 0.45);
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = TAU * f / sr;
        let (sin_w, cos_w) = w0.sin_cos();
        let alpha = sin_w / (2.0 * q.max(0.1));
        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w;
        let a2 = 1.0 - alpha / a;
        self.set_normalized(b0, b1, b2, a0, a1, a2);
    }

    pub(super) fn set_low_shelf(&mut self, sr: f32, freq: f32, gain_db: f32) {
        let f = freq.clamp(20.0, sr * 0.45);
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = TAU * f / sr;
        let (sin_w, cos_w) = w0.sin_cos();
        let sqrt_a = a.sqrt();
        let alpha = sin_w * 0.5 * std::f32::consts::SQRT_2;
        let two_sqrt_a_alpha = 2.0 * sqrt_a * alpha;
        let b0 = a * ((a + 1.0) - (a - 1.0) * cos_w + two_sqrt_a_alpha);
        let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w);
        let b2 = a * ((a + 1.0) - (a - 1.0) * cos_w - two_sqrt_a_alpha);
        let a0 = (a + 1.0) + (a - 1.0) * cos_w + two_sqrt_a_alpha;
        let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos_w);
        let a2 = (a + 1.0) + (a - 1.0) * cos_w - two_sqrt_a_alpha;
        self.set_normalized(b0, b1, b2, a0, a1, a2);
    }

    pub(super) fn set_high_shelf(&mut self, sr: f32, freq: f32, gain_db: f32) {
        let f = freq.clamp(20.0, sr * 0.45);
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = TAU * f / sr;
        let (sin_w, cos_w) = w0.sin_cos();
        let sqrt_a = a.sqrt();
        let alpha = sin_w * 0.5 * std::f32::consts::SQRT_2;
        let two_sqrt_a_alpha = 2.0 * sqrt_a * alpha;
        let b0 = a * ((a + 1.0) + (a - 1.0) * cos_w + two_sqrt_a_alpha);
        let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w);
        let b2 = a * ((a + 1.0) + (a - 1.0) * cos_w - two_sqrt_a_alpha);
        let a0 = (a + 1.0) - (a - 1.0) * cos_w + two_sqrt_a_alpha;
        let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos_w);
        let a2 = (a + 1.0) - (a - 1.0) * cos_w - two_sqrt_a_alpha;
        self.set_normalized(b0, b1, b2, a0, a1, a2);
    }
}

/// Fast hysteresis noise gate tailored for tight high-gain metal palm mutes.
pub(super) struct NoiseGate {
    env: f32,
    gain: f32,
    is_open: bool,
    hold_samples: usize,
    hold_max: usize,
    env_att: f32,
    env_rel: f32,
    gain_att: f32,
    gain_rel: f32,
}

impl NoiseGate {
    pub(super) fn new(sr: f32) -> Self {
        let sr = sr.max(8_000.0);
        Self {
            env: 0.0,
            gain: 0.0,
            is_open: false,
            hold_samples: 0,
            hold_max: (0.018 * sr) as usize,
            env_att: 1.0 - (-1.0 / (0.0015 * sr)).exp(),
            env_rel: 1.0 - (-1.0 / (0.045 * sr)).exp(),
            gain_att: 1.0 - (-1.0 / (0.0015 * sr)).exp(),
            gain_rel: 1.0 - (-1.0 / (0.060 * sr)).exp(),
        }
    }

    pub(super) fn reset(&mut self) {
        self.env = 0.0;
        self.gain = 0.0;
        self.is_open = false;
        self.hold_samples = 0;
    }

    #[inline]
    pub(super) fn process_stereo(&mut self, l: f32, r: f32, threshold_norm: f32) -> (f32, f32) {
        // Map 0.0..1.0 logarithmically from -66 dB (~0.0005) to -16 dB (~0.158)
        let db = -66.0 + threshold_norm.clamp(0.0, 1.0) * 50.0;
        let open_thresh = 10.0_f32.powf(db / 20.0);
        let close_thresh = open_thresh * 0.65;

        let level = l.abs().max(r.abs());
        let env_coeff = if level > self.env {
            self.env_att
        } else {
            self.env_rel
        };
        self.env += (level - self.env) * env_coeff;

        if self.env >= open_thresh {
            self.is_open = true;
            self.hold_samples = self.hold_max;
        } else if self.is_open {
            if self.env >= close_thresh {
                self.hold_samples = self.hold_max;
            } else if self.hold_samples > 0 {
                self.hold_samples -= 1;
            } else {
                self.is_open = false;
            }
        }

        let target = if self.is_open { 1.0 } else { 0.0 };
        let g_coeff = if target > self.gain {
            self.gain_att
        } else {
            self.gain_rel
        };
        self.gain += (target - self.gain) * g_coeff;
        if self.gain < 1e-6 && target == 0.0 {
            self.gain = 0.0;
        }
        (l * self.gain, r * self.gain)
    }
}

/// 4x oversampled multi-mode guitar preamp / overdrive with optional Tube-Screamer Tight boost.
pub(super) struct DriveStage {
    tight_hp: Biquad,
    tight_mid: Biquad,
    aa_lpf: Biquad,
    post_dc: Biquad,
    prev_in: f32,
}

impl DriveStage {
    pub(super) fn new(sr: f32) -> Self {
        let sr = sr.max(8_000.0);
        let mut tight_hp = Biquad::identity();
        tight_hp.set_high_pass(sr, 210.0, 0.707);

        let mut tight_mid = Biquad::identity();
        tight_mid.set_peaking_eq(sr, 740.0, 0.9, 4.5);

        // Anti-aliasing low-pass running at 4x oversampled rate
        let mut aa_lpf = Biquad::identity();
        aa_lpf.set_low_pass(sr * 4.0, sr * 0.42, 0.707);

        let mut post_dc = Biquad::identity();
        post_dc.set_high_pass(sr, 28.0, 0.707);

        Self {
            tight_hp,
            tight_mid,
            aa_lpf,
            post_dc,
            prev_in: 0.0,
        }
    }

    pub(super) fn reset(&mut self) {
        self.tight_hp.reset();
        self.tight_mid.reset();
        self.aa_lpf.reset();
        self.post_dc.reset();
        self.prev_in = 0.0;
    }

    #[inline]
    fn shape_sample(x: f32, mode: DriveMode, gain: f32) -> f32 {
        match mode {
            DriveMode::Clean => {
                let d = 1.0 + gain * 2.8;
                let s = x * d;
                // Subtle asymmetric warm tube sheen
                (s + 0.08 * s * s).tanh() * 0.92
            }
            DriveMode::Crunch => {
                let d = 2.2 + gain * 16.0;
                let s = x * d + 0.12;
                (s.tanh() - 0.12_f32.tanh()) * 0.86
            }
            DriveMode::Metal => {
                // Dual cascaded high-gain asymmetric rectifier/tube stages for thick, tight chug
                let d1 = 4.5 + gain * 28.0;
                let s1 = (x * d1 + 0.16).tanh() - 0.16_f32.tanh();
                let d2 = 2.2 + gain * 6.5;
                let s2 = (s1 * d2 - 0.08).tanh() + 0.08_f32.tanh();
                s2 * 0.74
            }
            DriveMode::Fuzz => {
                // Thick wooly fuzz with slight octave-flavored asymmetry
                let d = 6.0 + gain * 36.0;
                let s = x * d;
                let clipped = if s >= 0.0 {
                    (s * 1.15).tanh()
                } else {
                    (s * 0.85).clamp(-0.92, 0.0)
                };
                clipped * 0.78
            }
        }
    }

    #[inline]
    pub(super) fn process_mono(
        &mut self,
        x: f32,
        mode: DriveMode,
        gain: f32,
        tight: bool,
        level: f32,
    ) -> f32 {
        let g = gain.clamp(0.0, 1.0);
        let pre = if tight {
            self.tight_mid.process(self.tight_hp.process(x))
        } else {
            x
        };

        // 4x linear upsample -> waveshape -> anti-alias LPF -> decimate
        let mut out = 0.0;
        for step in 1..=4 {
            let frac = step as f32 * 0.25;
            let interp = self.prev_in + (pre - self.prev_in) * frac;
            let shaped = Self::shape_sample(interp, mode, g);
            out = self.aa_lpf.process(shaped);
        }
        self.prev_in = pre;

        let clean = self.post_dc.process(out);
        clean * (level.clamp(0.0, 1.0) * 1.35)
    }
}

/// 4x12 V30 Metal Guitar Cabinet Simulator (5-biquad speaker/mic curve).
/// Eliminates harsh digital fizz and delivers punchy, amp-in-the-room warmth on PC speakers.
pub(super) struct CabSimStage {
    hp: Biquad,
    thump: Biquad,
    box_dip: Biquad,
    presence: Biquad,
    lp1: Biquad,
    lp2: Biquad,
}

impl CabSimStage {
    pub(super) fn new(sr: f32) -> Self {
        let sr = sr.max(8_000.0);
        let mut hp = Biquad::identity();
        hp.set_high_pass(sr, 82.0, 0.75);

        let mut thump = Biquad::identity();
        thump.set_peaking_eq(sr, 128.0, 1.1, 2.8);

        let mut box_dip = Biquad::identity();
        box_dip.set_peaking_eq(sr, 420.0, 1.0, -2.5);

        let mut presence = Biquad::identity();
        presence.set_peaking_eq(sr, 2650.0, 1.3, 3.2);

        // Cascaded 24 dB/oct speaker cone rolloff above 4.6 kHz
        let mut lp1 = Biquad::identity();
        lp1.set_low_pass(sr, 4600.0, 0.85);
        let mut lp2 = Biquad::identity();
        lp2.set_low_pass(sr, 4900.0, 0.65);

        Self {
            hp,
            thump,
            box_dip,
            presence,
            lp1,
            lp2,
        }
    }

    pub(super) fn reset(&mut self) {
        self.hp.reset();
        self.thump.reset();
        self.box_dip.reset();
        self.presence.reset();
        self.lp1.reset();
        self.lp2.reset();
    }

    #[inline]
    pub(super) fn process(&mut self, x: f32) -> f32 {
        let s = self.hp.process(x);
        let s = self.thump.process(s);
        let s = self.box_dip.process(s);
        let s = self.presence.process(s);
        let s = self.lp1.process(s);
        self.lp2.process(s)
    }
}

/// 3-Band Musical Guitar Tone EQ (Bass 115 Hz, Mid 720 Hz, Treble 3.4 kHz).
pub(super) struct EqStage {
    sr: f32,
    bass_l: Biquad,
    mid_l: Biquad,
    treble_l: Biquad,
    bass_r: Biquad,
    mid_r: Biquad,
    treble_r: Biquad,
    last_bass: f32,
    last_mid: f32,
    last_treble: f32,
}

impl EqStage {
    pub(super) fn new(sr: f32) -> Self {
        Self {
            sr: sr.max(8_000.0),
            bass_l: Biquad::identity(),
            mid_l: Biquad::identity(),
            treble_l: Biquad::identity(),
            bass_r: Biquad::identity(),
            mid_r: Biquad::identity(),
            treble_r: Biquad::identity(),
            last_bass: f32::NAN,
            last_mid: f32::NAN,
            last_treble: f32::NAN,
        }
    }

    pub(super) fn reset(&mut self) {
        self.bass_l.reset();
        self.mid_l.reset();
        self.treble_l.reset();
        self.bass_r.reset();
        self.mid_r.reset();
        self.treble_r.reset();
    }

    pub(super) fn update_bands(&mut self, bass: f32, mid: f32, treble: f32) {
        let b = bass.clamp(-1.0, 1.0);
        let m = mid.clamp(-1.0, 1.0);
        let t = treble.clamp(-1.0, 1.0);
        if (b - self.last_bass).abs() > 1e-4 {
            self.bass_l.set_low_shelf(self.sr, 115.0, b * 9.0);
            self.bass_r.set_low_shelf(self.sr, 115.0, b * 9.0);
            self.last_bass = b;
        }
        if (m - self.last_mid).abs() > 1e-4 {
            self.mid_l.set_peaking_eq(self.sr, 720.0, 0.9, m * 10.0);
            self.mid_r.set_peaking_eq(self.sr, 720.0, 0.9, m * 10.0);
            self.last_mid = m;
        }
        if (t - self.last_treble).abs() > 1e-4 {
            self.treble_l.set_high_shelf(self.sr, 3400.0, t * 9.0);
            self.treble_r.set_high_shelf(self.sr, 3400.0, t * 9.0);
            self.last_treble = t;
        }
    }

    #[inline]
    pub(super) fn process_stereo(&mut self, l: f32, r: f32) -> (f32, f32) {
        let ol = self.treble_l.process(self.mid_l.process(self.bass_l.process(l)));
        let or = self.treble_r.process(self.mid_r.process(self.bass_r.process(r)));
        (ol, or)
    }
}
