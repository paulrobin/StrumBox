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

/// Zero-allocation stateful linear resampler for real-time mono audio streams.
///
/// Converts incoming samples at `src_rate` into outgoing samples at `dst_rate`.
/// When `src_rate == dst_rate`, acts as a direct pass-through.
#[derive(Debug, Clone)]
pub struct LinearResampler {
    src_rate: u32,
    dst_rate: u32,
    step: f64,
    phase: f64,
    prev_sample: f32,
    has_prev: bool,
}

impl LinearResampler {
    pub fn new(src_rate: u32, dst_rate: u32) -> Self {
        let src = src_rate.max(1);
        let dst = dst_rate.max(1);
        Self {
            src_rate: src,
            dst_rate: dst,
            step: src as f64 / dst as f64,
            phase: 0.0,
            prev_sample: 0.0,
            has_prev: false,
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

        if !self.has_prev {
            self.prev_sample = sample;
            self.has_prev = true;
            emit(sample);
            self.phase = self.step;
            return;
        }

        // We now have prev_sample at index 0.0 and `sample` at index 1.0.
        while self.phase <= 1.0 {
            let t = self.phase as f32;
            let interp = self.prev_sample + (sample - self.prev_sample) * t;
            emit(interp);
            self.phase += self.step;
        }

        self.phase -= 1.0;
        self.prev_sample = sample;
    }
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
    fn resampler_identity_passthrough() {
        let mut r = LinearResampler::new(48_000, 48_000);
        let input = [0.0, 0.25, -0.5, 0.75, 1.0];
        let mut out = Vec::new();
        for &s in &input {
            r.push_sample(s, |y| out.push(y));
        }
        assert_eq!(out, input);
    }

    #[test]
    fn resampler_44100_to_48000_length_and_continuity() {
        let mut r = LinearResampler::new(44_100, 48_000);
        let mut out = Vec::with_capacity(48_000);
        for i in 0..44_100 {
            let t = i as f32 / 44_100.0;
            let s = (2.0 * std::f32::consts::PI * 440.0 * t).sin();
            r.push_sample(s, |y| out.push(y));
        }
        // Expect within a couple samples of 48,000 for 1 second of audio.
        assert!((out.len() as i32 - 48_000).abs() <= 2, "got {} samples", out.len());
        // Verify signal stays bounded and smooth.
        assert!(out.iter().all(|v| v.is_finite() && v.abs() <= 1.001));
    }

    #[test]
    fn resampler_48000_to_44100_length() {
        let mut r = LinearResampler::new(48_000, 44_100);
        let mut out = Vec::with_capacity(44_100);
        for i in 0..48_000 {
            let s = (i as f32 * 0.01).sin();
            r.push_sample(s, |y| out.push(y));
        }
        assert!((out.len() as i32 - 44_100).abs() <= 2, "got {} samples", out.len());
    }
}
