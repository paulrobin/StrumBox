use eframe::egui::Color32;
use serde::{Deserialize, Serialize};

pub const NUM_DRUM_VOICES: usize = 6;
pub const MAX_DRUM_STEPS: usize = 32;

/// 6-piece rock drum kit ordered top-to-bottom (cymbals down to kick).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DrumVoice {
    Crash = 0,
    OpenHat = 1,
    ClosedHat = 2,
    Tom = 3,
    Snare = 4,
    Kick = 5,
}

impl DrumVoice {
    pub const ALL: [DrumVoice; NUM_DRUM_VOICES] = [
        Self::Crash,
        Self::OpenHat,
        Self::ClosedHat,
        Self::Tom,
        Self::Snare,
        Self::Kick,
    ];

    #[inline]
    pub fn index(self) -> usize {
        self as usize
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Crash => "Crash",
            Self::OpenHat => "Open Hat",
            Self::ClosedHat => "Hi-Hat",
            Self::Tom => "Tom",
            Self::Snare => "Snare",
            Self::Kick => "Kick",
        }
    }

    pub fn key_hint(self) -> &'static str {
        match self {
            Self::Crash => "1",
            Self::OpenHat => "2",
            Self::ClosedHat => "3",
            Self::Tom => "4",
            Self::Snare => "5",
            Self::Kick => "6",
        }
    }

    pub fn accent_color(self) -> Color32 {
        match self {
            Self::Crash => Color32::from_rgb(0xF5, 0x9E, 0x0B),     // Amber Gold
            Self::OpenHat => Color32::from_rgb(0x14, 0xB8, 0xA6),   // Teal
            Self::ClosedHat => Color32::from_rgb(0x0E, 0xA5, 0xE9), // Sky Blue
            Self::Tom => Color32::from_rgb(0x8B, 0x5C, 0xF6),       // Purple
            Self::Snare => Color32::from_rgb(0xF9, 0x73, 0x16),     // Orange
            Self::Kick => Color32::from_rgb(0xEF, 0x44, 0x44),      // Red
        }
    }

    pub fn soft_color(self) -> Color32 {
        match self {
            Self::Crash => Color32::from_rgb(0xFE, 0xF3, 0xC7),
            Self::OpenHat => Color32::from_rgb(0xCC, 0xFB, 0xF1),
            Self::ClosedHat => Color32::from_rgb(0xE0, 0xF2, 0xFE),
            Self::Tom => Color32::from_rgb(0xED, 0xE9, 0xFE),
            Self::Snare => Color32::from_rgb(0xFF, 0xED, 0xD5),
            Self::Kick => Color32::from_rgb(0xFE, 0xE2, 0xE2),
        }
    }
}

/// Selectable synthesized drum kit flavors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DrumKit {
    #[default]
    Rock,
    Electronic808,
    WarmLofi,
}

impl DrumKit {
    pub const ALL: [DrumKit; 3] = [Self::Rock, Self::Electronic808, Self::WarmLofi];

    pub fn label(self) -> &'static str {
        match self {
            Self::Rock => "Rock",
            Self::Electronic808 => "808",
            Self::WarmLofi => "Warm",
        }
    }
}

/// Built-in kid-friendly drum groove presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrumPreset {
    BasicRock,
    PopGroove,
    FastPunk,
    BluesRock,
    FunkBeat,
    HipHop,
    MetalDrive,
    Clear,
}

impl DrumPreset {
    pub const ALL: [DrumPreset; 8] = [
        Self::BasicRock,
        Self::PopGroove,
        Self::FastPunk,
        Self::BluesRock,
        Self::FunkBeat,
        Self::HipHop,
        Self::MetalDrive,
        Self::Clear,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::BasicRock => "Basic Rock",
            Self::PopGroove => "Pop Groove",
            Self::FastPunk => "Fast Punk",
            Self::BluesRock => "Blues Rock",
            Self::FunkBeat => "Funk Beat",
            Self::HipHop => "Hip-Hop",
            Self::MetalDrive => "Metal Drive",
            Self::Clear => "Clear Grid",
        }
    }
}

/// Serializable drum machine state saved inside `.sb` projects.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrumPattern {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub kit: DrumKit,
    /// `1` (16 steps) or `2` (32 steps).
    #[serde(default = "default_bars")]
    pub bars: u8,
    #[serde(default = "default_drum_volume")]
    pub volume: f32,
    #[serde(default = "default_steps")]
    pub steps: [[bool; MAX_DRUM_STEPS]; NUM_DRUM_VOICES],
}

fn default_bars() -> u8 {
    1
}

fn default_drum_volume() -> f32 {
    0.78
}

fn default_steps() -> [[bool; MAX_DRUM_STEPS]; NUM_DRUM_VOICES] {
    let mut p = DrumPattern {
        enabled: false,
        kit: DrumKit::Rock,
        bars: 1,
        volume: 0.78,
        steps: [[false; MAX_DRUM_STEPS]; NUM_DRUM_VOICES],
    };
    p.apply_preset(DrumPreset::BasicRock);
    p.steps
}

impl Default for DrumPattern {
    fn default() -> Self {
        let mut p = Self {
            enabled: false,
            kit: DrumKit::Rock,
            bars: 1,
            volume: 0.78,
            steps: [[false; MAX_DRUM_STEPS]; NUM_DRUM_VOICES],
        };
        p.apply_preset(DrumPreset::BasicRock);
        p
    }
}

impl DrumPattern {
    #[inline]
    pub fn total_steps(&self) -> usize {
        if self.bars >= 2 {
            32
        } else {
            16
        }
    }

    pub fn set_bars(&mut self, new_bars: u8) {
        let clamped = if new_bars >= 2 { 2 } else { 1 };
        if clamped == 2 && self.bars == 1 {
            // If Bar 2 is empty when expanding from 1 Bar -> 2 Bars, copy Bar 1 into Bar 2
            // so the groove immediately stays full and ready for a Bar 2 fill!
            let bar2_empty = self
                .steps
                .iter()
                .all(|row| row[16..32].iter().all(|&b| !b));
            if bar2_empty {
                for row in &mut self.steps {
                    for s in 0..16 {
                        row[16 + s] = row[s];
                    }
                }
                // Don't repeat Crash on Bar 2 Beat 1 automatically.
                self.steps[DrumVoice::Crash.index()][16] = false;
            }
        }
        self.bars = clamped;
    }

    pub fn set_step(&mut self, voice: DrumVoice, step: usize, active: bool) {
        if step < MAX_DRUM_STEPS {
            self.steps[voice.index()][step] = active;
        }
    }

    pub fn apply_preset(&mut self, preset: DrumPreset) {
        self.steps = [[false; MAX_DRUM_STEPS]; NUM_DRUM_VOICES];
        let set = |steps: &mut [[bool; MAX_DRUM_STEPS]; NUM_DRUM_VOICES],
                   v: DrumVoice,
                   idxs: &[usize]| {
            for &i in idxs {
                if i < MAX_DRUM_STEPS {
                    steps[v.index()][i] = true;
                }
            }
        };

        match preset {
            DrumPreset::Clear => {}
            DrumPreset::BasicRock => {
                set(&mut self.steps, DrumVoice::Crash, &[0]);
                set(
                    &mut self.steps,
                    DrumVoice::ClosedHat,
                    &[2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 26],
                );
                set(&mut self.steps, DrumVoice::OpenHat, &[14]);
                set(&mut self.steps, DrumVoice::Tom, &[28, 30]);
                set(&mut self.steps, DrumVoice::Snare, &[4, 12, 20, 29, 31]);
                set(&mut self.steps, DrumVoice::Kick, &[0, 8, 10, 16, 24, 26]);
            }
            DrumPreset::PopGroove => {
                set(&mut self.steps, DrumVoice::Crash, &[0]);
                set(
                    &mut self.steps,
                    DrumVoice::ClosedHat,
                    &[0, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 26, 28],
                );
                set(&mut self.steps, DrumVoice::OpenHat, &[30]);
                set(&mut self.steps, DrumVoice::Snare, &[4, 12, 20, 28]);
                set(
                    &mut self.steps,
                    DrumVoice::Kick,
                    &[0, 6, 8, 14, 16, 22, 24],
                );
            }
            DrumPreset::FastPunk => {
                set(&mut self.steps, DrumVoice::Crash, &[0, 16]);
                set(
                    &mut self.steps,
                    DrumVoice::OpenHat,
                    &[2, 4, 6, 8, 10, 12, 14, 18, 20, 22, 24, 26],
                );
                set(&mut self.steps, DrumVoice::Tom, &[28, 29, 30, 31]);
                set(&mut self.steps, DrumVoice::Snare, &[4, 12, 20, 26]);
                set(
                    &mut self.steps,
                    DrumVoice::Kick,
                    &[0, 2, 8, 10, 16, 18, 24],
                );
            }
            DrumPreset::BluesRock => {
                set(&mut self.steps, DrumVoice::Crash, &[0]);
                set(
                    &mut self.steps,
                    DrumVoice::ClosedHat,
                    &[0, 3, 4, 7, 8, 11, 12, 16, 19, 20, 23, 24, 27],
                );
                set(&mut self.steps, DrumVoice::OpenHat, &[15, 31]);
                set(&mut self.steps, DrumVoice::Tom, &[30]);
                set(&mut self.steps, DrumVoice::Snare, &[4, 12, 20, 28]);
                set(&mut self.steps, DrumVoice::Kick, &[0, 7, 8, 16, 23, 24]);
            }
            DrumPreset::FunkBeat => {
                set(
                    &mut self.steps,
                    DrumVoice::ClosedHat,
                    &[
                        0, 1, 2, 3, 4, 5, 6, 8, 9, 10, 11, 12, 13, 14, 16, 17, 18, 19, 20, 21, 22,
                        24, 25, 26, 28, 29,
                    ],
                );
                set(&mut self.steps, DrumVoice::OpenHat, &[7, 15, 23, 31]);
                set(&mut self.steps, DrumVoice::Tom, &[30]);
                set(&mut self.steps, DrumVoice::Snare, &[4, 9, 12, 20, 25, 28]);
                set(
                    &mut self.steps,
                    DrumVoice::Kick,
                    &[0, 2, 10, 14, 16, 18, 26],
                );
            }
            DrumPreset::HipHop => {
                set(
                    &mut self.steps,
                    DrumVoice::ClosedHat,
                    &[0, 2, 4, 6, 8, 10, 12, 14, 15, 16, 18, 20, 22, 24, 26, 28, 30],
                );
                set(&mut self.steps, DrumVoice::OpenHat, &[14]);
                set(&mut self.steps, DrumVoice::Snare, &[4, 12, 20, 28]);
                set(
                    &mut self.steps,
                    DrumVoice::Kick,
                    &[0, 7, 10, 16, 22, 26, 27],
                );
            }
            DrumPreset::MetalDrive => {
                set(&mut self.steps, DrumVoice::Crash, &[0, 8, 16, 24]);
                set(
                    &mut self.steps,
                    DrumVoice::ClosedHat,
                    &[2, 4, 6, 10, 12, 14, 18, 20, 22, 26],
                );
                set(&mut self.steps, DrumVoice::Tom, &[28, 29, 30, 31]);
                set(&mut self.steps, DrumVoice::Snare, &[4, 12, 20, 28]);
                set(
                    &mut self.steps,
                    DrumVoice::Kick,
                    &[0, 1, 2, 6, 8, 9, 10, 14, 16, 17, 18, 22, 24, 25, 26],
                );
            }
        }
    }

    /// Generate a musically grooving "Surprise Beat!" that actually feels great to jam guitar over.
    pub fn randomize_smart(&mut self, seed: u64) {
        let mut rng = XorShift64::new(seed.max(1));
        self.steps = [[false; MAX_DRUM_STEPS]; NUM_DRUM_VOICES];

        // 1. Anchor Snare on backbeats (Beats 2 & 4)
        for bar in 0..2 {
            let base = bar * 16;
            self.steps[DrumVoice::Snare.index()][base + 4] = true;
            self.steps[DrumVoice::Snare.index()][base + 12] = true;
            // Optional fun ghost snare
            if rng.chance(35) {
                let ghost = if rng.chance(50) { 9 } else { 15 };
                self.steps[DrumVoice::Snare.index()][base + ghost] = true;
            }
        }

        // 2. Grooving Kick pattern anchored on Beat 1
        let kick_templates: [&[usize]; 6] = [
            &[0, 8],
            &[0, 8, 10],
            &[0, 6, 8],
            &[0, 3, 8, 10],
            &[0, 2, 8, 14],
            &[0, 7, 10],
        ];
        let k_pat = kick_templates[rng.next_usize(kick_templates.len())];
        for bar in 0..2 {
            let base = bar * 16;
            for &s in k_pat {
                self.steps[DrumVoice::Kick.index()][base + s] = true;
            }
        }

        // 3. Hi-Hat groove (steady 8ths, driving 16ths, or bouncy open-hat lift)
        let hat_style = rng.next_usize(3);
        for bar in 0..2 {
            let base = bar * 16;
            match hat_style {
                0 => {
                    for s in (0..16).step_by(2) {
                        self.steps[DrumVoice::ClosedHat.index()][base + s] = true;
                    }
                }
                1 => {
                    for s in 0..16 {
                        self.steps[DrumVoice::ClosedHat.index()][base + s] = true;
                    }
                }
                _ => {
                    for s in (0..14).step_by(2) {
                        self.steps[DrumVoice::ClosedHat.index()][base + s] = true;
                    }
                    self.steps[DrumVoice::OpenHat.index()][base + 14] = true;
                }
            }
            if rng.chance(40) {
                self.steps[DrumVoice::OpenHat.index()][base + 6] = true;
                self.steps[DrumVoice::ClosedHat.index()][base + 6] = false;
            }
        }

        // 4. Crash on Bar 1 Beat 1 (65% chance)
        if rng.chance(65) {
            self.steps[DrumVoice::Crash.index()][0] = true;
            self.steps[DrumVoice::ClosedHat.index()][0] = false;
        }

        // 5. Fun rock Tom/Snare fill at end of Bar 2
        if rng.chance(80) {
            for s in 28..32 {
                self.steps[DrumVoice::ClosedHat.index()][s] = false;
                self.steps[DrumVoice::OpenHat.index()][s] = false;
            }
            if rng.chance(50) {
                self.steps[DrumVoice::Tom.index()][28] = true;
                self.steps[DrumVoice::Tom.index()][30] = true;
                self.steps[DrumVoice::Snare.index()][29] = true;
                self.steps[DrumVoice::Snare.index()][31] = true;
            } else {
                self.steps[DrumVoice::Snare.index()][28] = true;
                self.steps[DrumVoice::Tom.index()][29] = true;
                self.steps[DrumVoice::Tom.index()][30] = true;
                self.steps[DrumVoice::Tom.index()][31] = true;
            }
        }
    }
}

/// Deterministic fast PRNG shared by `randomize_smart` and noise-based drum voice synthesis.
pub(super) struct XorShift64(u64);

impl XorShift64 {
    pub(super) fn new(seed: u64) -> Self {
        Self(if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        })
    }

    #[inline]
    pub(super) fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    #[inline]
    pub(super) fn next_f32(&mut self) -> f32 {
        let v = (self.next_u64() >> 40) as f32 / ((1u32 << 24) as f32);
        v * 2.0 - 1.0
    }

    #[inline]
    pub(super) fn next_usize(&mut self, max: usize) -> usize {
        (self.next_u64() as usize) % max.max(1)
    }

    #[inline]
    pub(super) fn chance(&mut self, percent: u64) -> bool {
        (self.next_u64() % 100) < percent
    }
}
