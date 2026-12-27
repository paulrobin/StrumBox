use std::f64::consts::PI;

/// Internal project sample rate (standard for Windows WASAPI & Focusrite Scarlett 2i2).
pub const INTERNAL_SAMPLE_RATE: u32 = 48_000;

/// Which input channel(s) to capture from a stereo audio interface like the Scarlett 2i2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputChannelMode {
    /// Channel 1 (Left) — mono guitar signal, played centered to both speakers.
    Input1 = 0,
    /// Channel 2 (Right) — mono guitar signal, played centered to both speakers.
    Input2 = 1,
    /// Sum of Channel 1 + Channel 2 averaged to mono.
    Both = 2,
}

impl InputChannelMode {
    pub fn to_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Input2,
            2 => Self::Both,
            _ => Self::Input1,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Input1 => "In 1",
            Self::Input2 => "In 2",
            Self::Both => "Both",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Input1 | Self::Input2 => "Mono -> both speakers",
            Self::Both => "Ch 1 + Ch 2 mixed",
        }
    }
}

/// Extract a single mono sample from an interleaved input frame based on channel mode.
#[inline]
pub fn extract_input_sample(frame: &[f32], mode: InputChannelMode) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    match mode {
        InputChannelMode::Input1 => frame[0],
        InputChannelMode::Input2 => {
            if frame.len() > 1 {
                frame[1]
            } else {
                frame[0]
            }
        }
        InputChannelMode::Both => {
            if frame.len() > 1 {
                0.5 * (frame[0] + frame[1])
            } else {
                frame[0]
            }
        }
    }
}

/// Zero-allocation 1st-order high-pass DC-offset blocker (~20 Hz cutoff).
///
/// Strips sub-audible ADC DC bias and desk rumble from recorded guitar input without
/// affecting guitar tone (the lowest standard guitar string E2 is 82.4 Hz).
#[derive(Debug, Clone)]
pub struct DcBlocker {
    r: f32,
    prev_x: f32,
    prev_y: f32,
}

impl DcBlocker {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(8_000) as f64;
        // Cutoff ~20 Hz: r = exp(-2*pi*fc/sr)
        let r = (-2.0 * PI * 20.0 / sr).exp().clamp(0.985, 0.9995) as f32;
        Self {
            r,
            prev_x: 0.0,
            prev_y: 0.0,
        }
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let y = x - self.prev_x + self.r * self.prev_y;
        self.prev_x = x;
        // Guard against denormals on quiet/silent passages
        self.prev_y = if y.abs() < 1e-20 { 0.0 } else { y };
        self.prev_y
    }
}

/// Evaluate 4-point Catmull-Rom cubic Hermite interpolation at `t` in `[0.0, 1.0]`
/// between `y1` (`t = 0`) and `y2` (`t = 1`), using neighbors `y0` and `y3`.
#[inline]
pub fn cubic_hermite(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let c0 = y1;
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + c0
}

/// Zero-allocation stateful 4-point Catmull-Rom cubic Hermite resampler for real-time audio.
///
/// Converts incoming mono samples at `src_rate` into outgoing samples at `dst_rate`
/// with dramatically cleaner high frequencies than linear interpolation.
/// When `src_rate == dst_rate`, acts as a bit-exact zero-overhead pass-through.
#[derive(Debug, Clone)]
pub struct StreamingResampler {
    src_rate: u32,
    dst_rate: u32,
    step: f64,
    phase: f64,
    // Sliding 4-sample window: w[0]=y0, w[1]=y1, w[2]=y2, w[3]=y3 (interpolates between y1 and y2)
    w: [f32; 4],
    primed: usize,
}

impl StreamingResampler {
    pub fn new(src_rate: u32, dst_rate: u32) -> Self {
        let src = src_rate.max(1);
        let dst = dst_rate.max(1);
        Self {
            src_rate: src,
            dst_rate: dst,
            step: src as f64 / dst as f64,
            phase: 0.0,
            w: [0.0; 4],
            primed: 0,
        }
    }

    /// Push one input sample at `src_rate` and invoke `emit` for every produced sample at `dst_rate`.
    #[inline]
    pub fn push_sample<F>(&mut self, sample: f32, mut emit: F)
    where
        F: FnMut(f32),
    {
        if self.src_rate == self.dst_rate {
            emit(sample);
            return;
        }

        if self.primed == 0 {
            self.w = [sample, sample, sample, sample];
            self.primed = 1;
            return;
        }
        if self.primed == 1 {
            self.w[2] = sample;
            self.w[3] = sample;
            self.primed = 2;
            return;
        }

        // Shift sliding 4-point window forward so y1..y2 advances by 1 input sample
        if self.primed == 2 {
            self.w[3] = sample;
            self.primed = 3;
        } else {
            self.w[0] = self.w[1];
            self.w[1] = self.w[2];
            self.w[2] = self.w[3];
            self.w[3] = sample;
        }

        while self.phase < 1.0 {
            let t = self.phase as f32;
            emit(cubic_hermite(self.w[0], self.w[1], self.w[2], self.w[3], t));
            self.phase += self.step;
        }
        self.phase -= 1.0;
    }
}

/// Studio-quality offline 32-tap Blackman-windowed sinc resampler (anti-aliased).
///
/// Used when importing 44.1 kHz / 96 kHz `.mp3` or `.wav` backing tracks into StrumBox's
/// 48 kHz project timeline so cymbals and guitar harmonics stay crystal clear with zero aliasing.
pub fn resample_windowed_sinc(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if input.is_empty() || src_rate == dst_rate || src_rate == 0 || dst_rate == 0 {
        return input.to_vec();
    }

    const HALF_TAPS: i64 = 16; // 32-tap windowed sinc kernel
    let ratio = dst_rate as f64 / src_rate as f64;
    let out_len = ((input.len() as f64 * ratio).round() as usize).max(1);
    let inv_ratio = src_rate as f64 / dst_rate as f64;

    // Bandlimit to target Nyquist when downsampling so high frequencies never alias back
    let cutoff = ratio.min(1.0);
    let half_taps_f = HALF_TAPS as f64;
    let in_len = input.len() as i64;

    let mut out = Vec::with_capacity(out_len);
    for out_idx in 0..out_len {
        let src_pos = out_idx as f64 * inv_ratio;
        let center = src_pos.floor() as i64;
        let start = (center - HALF_TAPS + 1).max(0);
        let end = (center + HALF_TAPS).min(in_len - 1);

        let mut acc = 0.0f64;
        let mut weight_sum = 0.0f64;

        for j in start..=end {
            let x = src_pos - j as f64;
            if x.abs() >= half_taps_f {
                continue;
            }
            // Sinc kernel scaled by Nyquist cutoff
            let xc = x * cutoff;
            let sinc = if xc.abs() < 1e-9 {
                1.0
            } else {
                let px = PI * xc;
                px.sin() / px
            };
            // Exact Blackman window over [-HALF_TAPS, +HALF_TAPS]
            let u = (x + half_taps_f) / (2.0 * half_taps_f);
            let win = 0.42 - 0.5 * (2.0 * PI * u).cos() + 0.08 * (4.0 * PI * u).cos();
            let w = sinc * win;
            acc += input[j as usize] as f64 * w;
            weight_sum += w;
        }

        let sample = if weight_sum.abs() > 1e-9 {
            (acc / weight_sum) as f32
        } else {
            0.0
        };
        out.push(sample);
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_channel_modes() {
        let stereo = [0.25, -0.75];
        assert_eq!(extract_input_sample(&stereo, InputChannelMode::Input1), 0.25);
        assert_eq!(extract_input_sample(&stereo, InputChannelMode::Input2), -0.75);
        assert!((extract_input_sample(&stereo, InputChannelMode::Both) - (-0.25)).abs() < 1e-6);

        let mono = [0.6];
        assert_eq!(extract_input_sample(&mono, InputChannelMode::Input2), 0.6);
        assert_eq!(extract_input_sample(&mono, InputChannelMode::Both), 0.6);
    }

    #[test]
    fn dc_blocker_removes_dc_and_passes_guitar_frequency() {
        let mut dc = DcBlocker::new(48_000);
        // Constant DC offset of +0.5 should decay near zero within 0.25s
        let mut last = 1.0f32;
        for _ in 0..12_000 {
            last = dc.process(0.5);
        }
        assert!(last.abs() < 0.005, "DC offset did not decay: {last}");

        // 110 Hz (open A guitar string) should pass at >97% amplitude
        let mut dc2 = DcBlocker::new(48_000);
        let mut peak = 0.0f32;
        for i in 0..4800 {
            let s = (2.0 * std::f32::consts::PI * 110.0 * i as f32 / 48_000.0).sin();
            let y = dc2.process(s);
            if i > 2400 {
                peak = peak.max(y.abs());
            }
        }
        assert!(peak > 0.97, "110 Hz guitar tone attenuated too much: {peak}");
    }

    #[test]
    fn resampler_identity_passthrough() {
        let mut r = StreamingResampler::new(48_000, 48_000);
        let input = [0.0, 0.25, -0.5, 0.75, 1.0];
        let mut out = Vec::new();
        for &s in &input {
            r.push_sample(s, |y| out.push(y));
        }
        assert_eq!(out, input);
    }

    #[test]
    fn resampler_44100_to_48000_length_and_continuity() {
        let mut r = StreamingResampler::new(44_100, 48_000);
        let mut out = Vec::with_capacity(48_000);
        for i in 0..44_100 {
            let t = i as f32 / 44_100.0;
            let s = (2.0 * std::f32::consts::PI * 440.0 * t).sin();
            r.push_sample(s, |y| out.push(y));
        }
        assert!((out.len() as i32 - 48_000).abs() <= 4);
        let peak = out.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
        assert!(peak > 0.99 && peak <= 1.01);
    }

    #[test]
    fn resampler_48000_to_44100_length() {
        let mut r = StreamingResampler::new(48_000, 44_100);
        let mut out = Vec::with_capacity(44_100);
        for i in 0..48_000 {
            let s = (i as f32 / 48_000.0) * 2.0 - 1.0;
            r.push_sample(s, |y| out.push(y));
        }
        assert!((out.len() as i32 - 44_100).abs() <= 4);
    }

    #[test]
    fn windowed_sinc_preserves_dc_and_high_frequency_sine() {
        // Unity DC preservation
        let dc_in = vec![0.75f32; 4_410];
        let dc_out = resample_windowed_sinc(&dc_in, 44_100, 48_000);
        assert_eq!(dc_out.len(), 4_800);
        for &v in &dc_out[64..dc_out.len() - 64] {
            assert!((v - 0.75).abs() < 1e-5, "DC ripple: {v}");
        }

        // High-frequency 10 kHz sine wave (where linear interpolation rolls off sharply)
        let sine_in: Vec<f32> = (0..4_410)
            .map(|i| (2.0 * std::f32::consts::PI * 10_000.0 * i as f32 / 44_100.0).sin())
            .collect();
        let sine_out = resample_windowed_sinc(&sine_in, 44_100, 48_000);
        let mid_peak = sine_out[200..sine_out.len() - 200]
            .iter()
            .fold(0.0f32, |m, &v| m.max(v.abs()));
        assert!(
            mid_peak > 0.99,
            "Windowed-sinc rolled off 10 kHz tone: {mid_peak}"
        );
    }
}
