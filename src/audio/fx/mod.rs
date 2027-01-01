mod drive;
mod time;

use serde::{Deserialize, Serialize};

pub(crate) use drive::Biquad;
use drive::{CabSimStage, DriveStage, EqStage, NoiseGate};
use time::{StereoChorus, StereoDelay, StereoReverb};

/// Selectable amp / overdrive voicing modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DriveMode {
    Clean,
    #[default]
    Crunch,
    Metal,
    Fuzz,
}

impl DriveMode {
    pub const ALL: [DriveMode; 4] = [Self::Clean, Self::Crunch, Self::Metal, Self::Fuzz];

    pub fn label(self) -> &'static str {
        match self {
            Self::Clean => "Clean",
            Self::Crunch => "Crunch",
            Self::Metal => "Metal",
            Self::Fuzz => "Fuzz",
        }
    }
}

/// BPM-synced delay note subdivisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DelaySubdiv {
    Slap,
    Eighth,
    DottedEighth,
    #[default]
    Quarter,
}

impl DelaySubdiv {
    pub const ALL: [DelaySubdiv; 4] = [
        Self::Slap,
        Self::Eighth,
        Self::DottedEighth,
        Self::Quarter,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Slap => "Slap",
            Self::Eighth => "1/8",
            Self::DottedEighth => "Dot 1/8",
            Self::Quarter => "1/4",
        }
    }
}

/// Stereo reverb room sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ReverbMode {
    #[default]
    Room,
    Hall,
    Arena,
}

impl ReverbMode {
    pub const ALL: [ReverbMode; 3] = [Self::Room, Self::Hall, Self::Arena];

    pub fn label(self) -> &'static str {
        match self {
            Self::Room => "Room",
            Self::Hall => "Hall",
            Self::Arena => "Arena",
        }
    }
}

/// One-click Metal & Rock guitar tone presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxPreset {
    Bypass,
    CleanIntro,
    ClassicCrunch,
    PopPunk,
    ThrashMetal,
    ModernMetal,
    DoomFuzz,
    ShredLead,
}

impl FxPreset {
    pub const ALL: [FxPreset; 8] = [
        Self::Bypass,
        Self::CleanIntro,
        Self::ClassicCrunch,
        Self::PopPunk,
        Self::ThrashMetal,
        Self::ModernMetal,
        Self::DoomFuzz,
        Self::ShredLead,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Bypass => "Bypass (Dry)",
            Self::CleanIntro => "Clean Intro",
            Self::ClassicCrunch => "Classic Crunch",
            Self::PopPunk => "Pop Punk",
            Self::ThrashMetal => "Thrash Metal",
            Self::ModernMetal => "Modern Metal",
            Self::DoomFuzz => "Doom Fuzz",
            Self::ShredLead => "Shred Lead",
        }
    }

    pub fn to_config(self) -> TrackFxConfig {
        let mut c = TrackFxConfig::default();
        match self {
            Self::Bypass => {
                c.enabled = false;
            }
            Self::CleanIntro => {
                c.enabled = true;
                c.drive_on = true;
                c.drive_mode = DriveMode::Clean;
                c.drive_gain = 0.25;
                c.drive_tight = false;
                c.cab_sim = false;
                c.drive_level = 0.78;
                c.eq_on = true;
                c.eq_bass = 0.15;
                c.eq_mid = 0.05;
                c.eq_treble = 0.35;
                c.chorus_on = true;
                c.chorus_mix = 0.45;
                c.chorus_rate = 0.32;
                c.reverb_on = true;
                c.reverb_mode = ReverbMode::Hall;
                c.reverb_mix = 0.34;
                c.reverb_size = 0.62;
            }
            Self::ClassicCrunch => {
                c.enabled = true;
                c.gate_on = true;
                c.gate_threshold = 0.22;
                c.drive_on = true;
                c.drive_mode = DriveMode::Crunch;
                c.drive_gain = 0.55;
                c.drive_tight = true;
                c.cab_sim = true;
                c.drive_level = 0.76;
                c.eq_on = true;
                c.eq_bass = 0.20;
                c.eq_mid = 0.25;
                c.eq_treble = 0.20;
                c.reverb_on = true;
                c.reverb_mode = ReverbMode::Room;
                c.reverb_mix = 0.18;
                c.reverb_size = 0.40;
            }
            Self::PopPunk => {
                c.enabled = true;
                c.gate_on = true;
                c.gate_threshold = 0.30;
                c.drive_on = true;
                c.drive_mode = DriveMode::Crunch;
                c.drive_gain = 0.78;
                c.drive_tight = true;
                c.cab_sim = true;
                c.drive_level = 0.78;
                c.eq_on = true;
                c.eq_bass = 0.10;
                c.eq_mid = 0.40;
                c.eq_treble = 0.35;
            }
            Self::ThrashMetal => {
                c.enabled = true;
                c.gate_on = true;
                c.gate_threshold = 0.42;
                c.drive_on = true;
                c.drive_mode = DriveMode::Metal;
                c.drive_gain = 0.76;
                c.drive_tight = true;
                c.cab_sim = true;
                c.drive_level = 0.78;
                c.eq_on = true;
                c.eq_bass = 0.45;
                c.eq_mid = -0.55; // Classic 80s Metallica mid-scoop
                c.eq_treble = 0.48;
            }
            Self::ModernMetal => {
                c.enabled = true;
                c.gate_on = true;
                c.gate_threshold = 0.52;
                c.drive_on = true;
                c.drive_mode = DriveMode::Metal;
                c.drive_gain = 0.88;
                c.drive_tight = true;
                c.cab_sim = true;
                c.drive_level = 0.80;
                c.eq_on = true;
                c.eq_bass = 0.32;
                c.eq_mid = -0.22;
                c.eq_treble = 0.55;
            }
            Self::DoomFuzz => {
                c.enabled = true;
                c.gate_on = true;
                c.gate_threshold = 0.32;
                c.drive_on = true;
                c.drive_mode = DriveMode::Fuzz;
                c.drive_gain = 0.82;
                c.drive_tight = false;
                c.cab_sim = true;
                c.drive_level = 0.74;
                c.eq_on = true;
                c.eq_bass = 0.55;
                c.eq_mid = 0.15;
                c.eq_treble = -0.10;
                c.reverb_on = true;
                c.reverb_mode = ReverbMode::Hall;
                c.reverb_mix = 0.24;
                c.reverb_size = 0.65;
            }
            Self::ShredLead => {
                c.enabled = true;
                c.gate_on = true;
                c.gate_threshold = 0.38;
                c.drive_on = true;
                c.drive_mode = DriveMode::Metal;
                c.drive_gain = 0.82;
                c.drive_tight = true;
                c.cab_sim = true;
                c.drive_level = 0.80;
                c.eq_on = true;
                c.eq_bass = 0.10;
                c.eq_mid = 0.45; // Cut through the mix on solos!
                c.eq_treble = 0.30;
                c.delay_on = true;
                c.delay_subdiv = DelaySubdiv::Quarter;
                c.delay_mix = 0.30;
                c.delay_feedback = 0.36;
                c.reverb_on = true;
                c.reverb_mode = ReverbMode::Hall;
                c.reverb_mix = 0.28;
                c.reverb_size = 0.58;
            }
        }
        c
    }
}

fn default_drive_level() -> f32 {
    0.75
}

fn default_cab_sim() -> bool {
    true
}

fn default_mid_val() -> f32 {
    0.4
}

/// Complete, `Copy`, `.sb`-serializable per-track guitar pedalboard configuration.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TrackFxConfig {
    #[serde(default)]
    pub enabled: bool,

    // 1. Noise Gate
    #[serde(default)]
    pub gate_on: bool,
    #[serde(default = "default_mid_val")]
    pub gate_threshold: f32,

    // 2. Amp & Drive (+ Tight boost & 4x12 Cab Sim)
    #[serde(default)]
    pub drive_on: bool,
    #[serde(default)]
    pub drive_mode: DriveMode,
    #[serde(default = "default_mid_val")]
    pub drive_gain: f32,
    #[serde(default = "default_cab_sim")]
    pub drive_tight: bool,
    #[serde(default = "default_cab_sim")]
    pub cab_sim: bool,
    #[serde(default = "default_drive_level")]
    pub drive_level: f32,

    // 3. 3-Band EQ (-1.0..=1.0)
    #[serde(default)]
    pub eq_on: bool,
    #[serde(default)]
    pub eq_bass: f32,
    #[serde(default)]
    pub eq_mid: f32,
    #[serde(default)]
    pub eq_treble: f32,

    // 4. Stereo Chorus
    #[serde(default)]
    pub chorus_on: bool,
    #[serde(default = "default_mid_val")]
    pub chorus_mix: f32,
    #[serde(default = "default_mid_val")]
    pub chorus_rate: f32,

    // 5. BPM-Synced Delay
    #[serde(default)]
    pub delay_on: bool,
    #[serde(default)]
    pub delay_subdiv: DelaySubdiv,
    #[serde(default = "default_mid_val")]
    pub delay_mix: f32,
    #[serde(default = "default_mid_val")]
    pub delay_feedback: f32,

    // 6. Stereo Reverb
    #[serde(default)]
    pub reverb_on: bool,
    #[serde(default)]
    pub reverb_mode: ReverbMode,
    #[serde(default = "default_mid_val")]
    pub reverb_mix: f32,
    #[serde(default = "default_mid_val")]
    pub reverb_size: f32,
}

impl Default for TrackFxConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            gate_on: false,
            gate_threshold: 0.35,
            drive_on: false,
            drive_mode: DriveMode::Crunch,
            drive_gain: 0.60,
            drive_tight: true,
            cab_sim: true,
            drive_level: 0.75,
            eq_on: false,
            eq_bass: 0.0,
            eq_mid: 0.0,
            eq_treble: 0.0,
            chorus_on: false,
            chorus_mix: 0.40,
            chorus_rate: 0.35,
            delay_on: false,
            delay_subdiv: DelaySubdiv::Quarter,
            delay_mix: 0.30,
            delay_feedback: 0.35,
            reverb_on: false,
            reverb_mode: ReverbMode::Hall,
            reverb_mix: 0.28,
            reverb_size: 0.55,
        }
    }
}

impl TrackFxConfig {
    /// True if master FX is ON and at least one individual stompbox pedal is switched ON.
    #[inline]
    pub fn is_active(&self) -> bool {
        self.enabled
            && (self.gate_on
                || self.drive_on
                || self.eq_on
                || self.chorus_on
                || self.delay_on
                || self.reverb_on)
    }

    /// True if time-based tails (Delay or Reverb) may ring out past clip boundaries.
    #[inline]
    pub fn has_tail(&self) -> bool {
        self.enabled && (self.delay_on || self.reverb_on)
    }
}

/// Zero-allocation real-time per-track pedalboard processor.
/// Pre-allocate on the UI thread; run sample-by-sample inside WASAPI callbacks or offline export.
pub struct TrackFxProcessor {
    config: TrackFxConfig,
    gate: NoiseGate,
    drive: DriveStage,
    cab: CabSimStage,
    eq: EqStage,
    chorus: StereoChorus,
    delay: StereoDelay,
    reverb: StereoReverb,
}

impl TrackFxProcessor {
    pub fn new(sample_rate: u32, config: TrackFxConfig) -> Self {
        let sr = sample_rate.max(8_000) as f32;
        let mut eq = EqStage::new(sr);
        eq.update_bands(config.eq_bass, config.eq_mid, config.eq_treble);
        Self {
            config,
            gate: NoiseGate::new(sr),
            drive: DriveStage::new(sr),
            cab: CabSimStage::new(sr),
            eq,
            chorus: StereoChorus::new(sr),
            delay: StereoDelay::new(sr),
            reverb: StereoReverb::new(sr),
        }
    }

    pub fn set_config(&mut self, config: TrackFxConfig) {
        self.config = config;
        self.eq
            .update_bands(config.eq_bass, config.eq_mid, config.eq_treble);
    }

    pub fn config(&self) -> TrackFxConfig {
        self.config
    }

    pub fn reset(&mut self) {
        self.gate.reset();
        self.drive.reset();
        self.cab.reset();
        self.eq.reset();
        self.chorus.reset();
        self.delay.reset();
        self.reverb.reset();
    }

    /// Process one stereo sample through the active 6-pedal chain. Zero allocations, zero locks.
    #[inline]
    pub fn process_stereo(&mut self, mut l: f32, mut r: f32, bpm: u16) -> (f32, f32) {
        if !self.config.is_active() {
            return (l, r);
        }

        // 1. Noise Gate (first in chain so hum doesn't get amplified by Metal distortion!)
        if self.config.gate_on {
            (l, r) = self.gate.process_stereo(l, r, self.config.gate_threshold);
        }

        // 2. Amp & Drive (+ optional 4x12 Cabinet Simulator)
        if self.config.drive_on {
            let mono = 0.5 * (l + r);
            let mut driven = self.drive.process_mono(
                mono,
                self.config.drive_mode,
                self.config.drive_gain,
                self.config.drive_tight,
                self.config.drive_level,
            );
            if self.config.cab_sim {
                driven = self.cab.process(driven);
            }
            l = driven;
            r = driven;
        }

        // 3. 3-Band Guitar Tone EQ
        if self.config.eq_on {
            (l, r) = self.eq.process_stereo(l, r);
        }

        // 4. Stereo Chorus
        if self.config.chorus_on {
            (l, r) = self
                .chorus
                .process_stereo(l, r, self.config.chorus_mix, self.config.chorus_rate);
        }

        // 5. BPM-Synced Stereo Delay
        if self.config.delay_on {
            (l, r) = self.delay.process_stereo(
                l,
                r,
                self.config.delay_subdiv,
                self.config.delay_mix,
                self.config.delay_feedback,
                bpm,
            );
        }

        // 6. Stereo Reverb
        if self.config.reverb_on {
            (l, r) = self.reverb.process_stereo(
                l,
                r,
                self.config.reverb_mode,
                self.config.reverb_mix,
                self.config.reverb_size,
            );
        }

        (l, r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    #[test]
    fn bypass_is_bit_exact_passthrough() {
        let mut fx = TrackFxProcessor::new(48_000, TrackFxConfig::default());
        assert_eq!(fx.process_stereo(0.42, -0.17, 120), (0.42, -0.17));
    }

    #[test]
    fn noise_gate_silences_hum_and_passes_guitar_strum() {
        let mut cfg = TrackFxConfig::default();
        cfg.enabled = true;
        cfg.gate_on = true;
        cfg.gate_threshold = 0.5;
        let mut fx = TrackFxProcessor::new(48_000, cfg);

        // Quiet noise floor should remain muted
        let mut quiet_out = 0.0f32;
        for _ in 0..4_800 {
            let (l, _) = fx.process_stereo(0.001, 0.001, 120);
            quiet_out = quiet_out.max(l.abs());
        }
        assert!(quiet_out < 1e-4, "quiet hum should be gated: {quiet_out}");

        // Loud strum opens the gate cleanly
        let mut loud_out = 0.0f32;
        for i in 0..4_800 {
            let s = (TAU * 110.0 * i as f32 / 48_000.0).sin() * 0.6;
            let (l, _) = fx.process_stereo(s, s, 120);
            loud_out = loud_out.max(l.abs());
        }
        assert!(loud_out > 0.5, "loud guitar should pass gate: {loud_out}");
    }

    #[test]
    fn all_metal_and_rock_presets_stay_finite_and_bounded() {
        for preset in FxPreset::ALL {
            let mut fx = TrackFxProcessor::new(48_000, preset.to_config());
            let mut peak = 0.0f32;
            for i in 0..9_600 {
                let s = (TAU * 82.41 * i as f32 / 48_000.0).sin() * 0.4;
                let (l, r) = fx.process_stereo(s, s, 140);
                assert!(l.is_finite() && r.is_finite(), "{preset:?} produced NaN/Inf");
                peak = peak.max(l.abs()).max(r.abs());
            }
            assert!(
                peak > 0.1 && peak < 4.0,
                "{preset:?} peak out of musical range: {peak}"
            );
        }
    }

    #[test]
    fn bpm_delay_and_reverb_ring_out_after_impulse() {
        let mut fx = TrackFxProcessor::new(48_000, FxPreset::ShredLead.to_config());
        // Feed short 20 ms guitar burst then silence for 1 second
        for i in 0..960 {
            let s = (TAU * 440.0 * i as f32 / 48_000.0).sin() * 0.5;
            let _ = fx.process_stereo(s, s, 120);
        }
        let mut tail_peak = 0.0f32;
        for i in 0..48_000 {
            let (l, r) = fx.process_stereo(0.0, 0.0, 120);
            if i > 12_000 {
                tail_peak = tail_peak.max(l.abs()).max(r.abs());
            }
        }
        assert!(
            tail_peak > 0.01,
            "Shred Lead delay/reverb tail should ring out: {tail_peak}"
        );
    }
}
