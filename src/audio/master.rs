use serde::{Deserialize, Serialize};

use super::fx::Biquad;

/// One-click Master Bus Polish / Glue modes for finishing a multi-track mix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum MasterPolishMode {
    #[default]
    Off,
    Rock,
    Metal,
}

impl MasterPolishMode {
    pub const ALL: [MasterPolishMode; 3] = [Self::Off, Self::Rock, Self::Metal];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Rock => "Rock",
            Self::Metal => "Metal",
        }
    }
}

fn default_master_volume() -> f32 {
    1.0
}

/// Complete, `Copy`, `.sb`-serializable Master Bus configuration.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MasterBusConfig {
    #[serde(default = "default_master_volume")]
    pub volume: f32,
    #[serde(default)]
    pub polish: MasterPolishMode,
    #[serde(default)]
    pub mono: bool,
}

impl Default for MasterBusConfig {
    fn default() -> Self {
        Self {
            volume: 1.0,
            polish: MasterPolishMode::Off,
            mono: false,
        }
    }
}

/// Zero-allocation real-time Stereo Master Bus processor:
/// - Optional **Rock / Metal Bus Glue** (linked stereo VCA compressor + subtle mastering EQ)
/// - Click-free smoothed Master Volume fader (`0%..125%`)
/// - Optional **Mono Check** button for checking mix translation on phone speakers
pub struct MasterBusProcessor {
    sr: f32,
    config: MasterBusConfig,
    cur_volume: f32,
    vol_coeff: f32,

    // Bus glue compressor state
    comp_env: f32,
    att_rock: f32,
    rel_rock: f32,
    att_metal: f32,
    rel_metal: f32,

    // Mastering tone polish filters (L/R)
    hp_l: Biquad,
    hp_r: Biquad,
    low_l: Biquad,
    low_r: Biquad,
    high_l: Biquad,
    high_r: Biquad,
    last_polish: MasterPolishMode,
}

impl MasterBusProcessor {
    pub fn new(sample_rate: u32, config: MasterBusConfig) -> Self {
        let sr = sample_rate.max(8_000) as f32;
        let vol_coeff = (1.0 - (-1.0 / (0.006 * sr)).exp()).clamp(0.001, 1.0);
        let mut proc = Self {
            sr,
            config,
            cur_volume: config.volume.clamp(0.0, 1.25),
            vol_coeff,
            comp_env: 0.0,
            att_rock: 1.0 - (-1.0 / (0.015 * sr)).exp(),
            rel_rock: 1.0 - (-1.0 / (0.120 * sr)).exp(),
            att_metal: 1.0 - (-1.0 / (0.008 * sr)).exp(),
            rel_metal: 1.0 - (-1.0 / (0.085 * sr)).exp(),
            hp_l: Biquad::identity(),
            hp_r: Biquad::identity(),
            low_l: Biquad::identity(),
            low_r: Biquad::identity(),
            high_l: Biquad::identity(),
            high_r: Biquad::identity(),
            last_polish: MasterPolishMode::Off,
        };
        proc.configure_filters(config.polish);
        proc
    }

    pub fn set_config(&mut self, config: MasterBusConfig) {
        self.config = config;
        if config.polish != self.last_polish {
            self.configure_filters(config.polish);
        }
    }

    pub fn reset(&mut self) {
        self.comp_env = 0.0;
        self.hp_l.reset();
        self.hp_r.reset();
        self.low_l.reset();
        self.low_r.reset();
        self.high_l.reset();
        self.high_r.reset();
    }

    fn configure_filters(&mut self, mode: MasterPolishMode) {
        self.last_polish = mode;
        match mode {
            MasterPolishMode::Off => {
                self.hp_l = Biquad::identity();
                self.hp_r = Biquad::identity();
                self.low_l = Biquad::identity();
                self.low_r = Biquad::identity();
                self.high_l = Biquad::identity();
                self.high_r = Biquad::identity();
            }
            MasterPolishMode::Rock => {
                // Warm studio console bus polish: gentle 30 Hz cleanup + subtle low/air sheen
                self.hp_l.set_high_pass(self.sr, 30.0, 0.707);
                self.hp_r.set_high_pass(self.sr, 30.0, 0.707);
                self.low_l.set_low_shelf(self.sr, 95.0, 1.5);
                self.low_r.set_low_shelf(self.sr, 95.0, 1.5);
                self.high_l.set_high_shelf(self.sr, 9000.0, 1.4);
                self.high_r.set_high_shelf(self.sr, 9000.0, 1.4);
            }
            MasterPolishMode::Metal => {
                // Tight modern metal bus glue: sub cleanup + 105 Hz punch + 4.5 kHz clarity
                self.hp_l.set_high_pass(self.sr, 36.0, 0.75);
                self.hp_r.set_high_pass(self.sr, 36.0, 0.75);
                self.low_l.set_low_shelf(self.sr, 105.0, 1.8);
                self.low_r.set_low_shelf(self.sr, 105.0, 1.8);
                self.high_l.set_peaking_eq(self.sr, 4500.0, 0.85, 1.6);
                self.high_r.set_peaking_eq(self.sr, 4500.0, 0.85, 1.6);
            }
        }
    }

    #[inline]
    pub fn process_stereo(&mut self, mut l: f32, mut r: f32) -> (f32, f32) {
        // 1. Optional Rock / Metal Bus Glue Compression + Tone Polish
        match self.config.polish {
            MasterPolishMode::Off => {}
            MasterPolishMode::Rock | MasterPolishMode::Metal => {
                l = self.high_l.process(self.low_l.process(self.hp_l.process(l)));
                r = self.high_r.process(self.low_r.process(self.hp_r.process(r)));

                let (thresh_db, ratio, makeup, att, rel) = match self.config.polish {
                    MasterPolishMode::Rock => (-14.0_f32, 2.5_f32, 1.26_f32, self.att_rock, self.rel_rock),
                    MasterPolishMode::Metal => (-16.0_f32, 4.0_f32, 1.42_f32, self.att_metal, self.rel_metal),
                    MasterPolishMode::Off => unreachable!(),
                };

                let det = l.abs().max(r.abs());
                let coeff = if det > self.comp_env { att } else { rel };
                self.comp_env += (det - self.comp_env) * coeff;
                if self.comp_env < 1e-12 {
                    self.comp_env = 0.0;
                }

                let gr = if self.comp_env > 1e-5 {
                    let level_db = 20.0 * self.comp_env.log10();
                    if level_db > thresh_db {
                        let over = level_db - thresh_db;
                        let target_over = over / ratio;
                        let reduction_db = target_over - over; // negative dB
                        10.0_f32.powf(reduction_db / 20.0)
                    } else {
                        1.0
                    }
                } else {
                    1.0
                };

                let g = gr * makeup;
                l *= g;
                r *= g;
            }
        }

        // 2. Smooth Master Volume Fader
        let tgt_vol = self.config.volume.clamp(0.0, 1.25);
        self.cur_volume += (tgt_vol - self.cur_volume) * self.vol_coeff;
        if self.cur_volume < 1e-6 && tgt_vol == 0.0 {
            self.cur_volume = 0.0;
        }
        l *= self.cur_volume;
        r *= self.cur_volume;

        // 3. Optional Mono Check (check mix translation on phone/mono speakers)
        if self.config.mono {
            let m = 0.5 * (l + r);
            l = m;
            r = m;
        }

        (l, r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    #[test]
    fn master_off_at_unity_is_transparent() {
        let mut bus = MasterBusProcessor::new(48_000, MasterBusConfig::default());
        let (l, r) = bus.process_stereo(0.4, -0.25);
        assert!((l - 0.4).abs() < 1e-5);
        assert!((r - (-0.25)).abs() < 1e-5);
    }

    #[test]
    fn master_polish_modes_glue_and_stay_bounded() {
        for mode in [MasterPolishMode::Rock, MasterPolishMode::Metal] {
            let cfg = MasterBusConfig {
                volume: 1.0,
                polish: mode,
                mono: false,
            };
            let mut bus = MasterBusProcessor::new(48_000, cfg);
            let mut peak = 0.0f32;
            for i in 0..9_600 {
                let s = (TAU * 220.0 * i as f32 / 48_000.0).sin() * 0.65;
                let (l, r) = bus.process_stereo(s, s * 0.8);
                assert!(l.is_finite() && r.is_finite());
                peak = peak.max(l.abs()).max(r.abs());
            }
            assert!(peak > 0.3 && peak < 1.5, "{mode:?} peak={peak}");
        }
    }

    #[test]
    fn master_mono_sums_channels_equally() {
        let cfg = MasterBusConfig {
            volume: 1.0,
            polish: MasterPolishMode::Off,
            mono: true,
        };
        let mut bus = MasterBusProcessor::new(48_000, cfg);
        let (l, r) = bus.process_stereo(0.8, 0.2);
        assert!((l - 0.5).abs() < 1e-5);
        assert!((r - 0.5).abs() < 1e-5);
    }
}
