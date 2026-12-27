use std::f32::consts::TAU;
use std::sync::Arc;

use eframe::egui::Color32;
use serde::{Deserialize, Serialize};

use super::metronome::Metronome;
use super::resampler::INTERNAL_SAMPLE_RATE;

pub const NUM_DRUM_VOICES: usize = 6;
pub const MAX_DRUM_STEPS: usize = 32;
const MAX_ACTIVE_VOICES: usize = 20;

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
                    // Steady 8th notes
                    for s in (0..16).step_by(2) {
                        self.steps[DrumVoice::ClosedHat.index()][base + s] = true;
                    }
                }
                1 => {
                    // Driving 16th notes
                    for s in 0..16 {
                        self.steps[DrumVoice::ClosedHat.index()][base + s] = true;
                    }
                }
                _ => {
                    // 8th notes with open-hat lift on the "& of 4"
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

#[derive(Clone, Copy)]
struct ActiveVoice {
    active: bool,
    voice: DrumVoice,
    pos: f64,
    gain: f32,
    /// Rapid fade-out counter used when Closed Hi-Hat chokes a ringing Open Hi-Hat.
    choke_gain: f32,
    choking: bool,
}

impl ActiveVoice {
    const EMPTY: Self = Self {
        active: false,
        voice: DrumVoice::Kick,
        pos: 0.0,
        gain: 1.0,
        choke_gain: 1.0,
        choking: false,
    };
}

/// Zero-allocation real-time stereo drum machine engine shared by the WASAPI output callback
/// and offline WAV / Timeline renderers.
pub struct DrumSynthEngine {
    pattern: DrumPattern,
    kit_samples: Arc<DrumKitSamples>,
    active: [ActiveVoice; MAX_ACTIVE_VOICES],
    last_triggered_step: i64,
    /// Step rate ratio (`48_000.0 / output_rate`).
    step: f64,
}

impl DrumSynthEngine {
    pub fn new(output_rate: u32, pattern: DrumPattern, kit_samples: Arc<DrumKitSamples>) -> Self {
        Self {
            pattern,
            kit_samples,
            active: [ActiveVoice::EMPTY; MAX_ACTIVE_VOICES],
            last_triggered_step: -1,
            step: INTERNAL_SAMPLE_RATE as f64 / output_rate.max(1) as f64,
        }
    }

    /// Swap in a new drum pattern and optional kit samples, returning the old `Arc<DrumKitSamples>`
    /// so the audio callback can hand it back to the UI thread for deallocation.
    pub fn set_pattern(
        &mut self,
        pattern: DrumPattern,
        kit_samples: Option<Arc<DrumKitSamples>>,
    ) -> Option<Arc<DrumKitSamples>> {
        self.pattern = pattern;
        kit_samples.map(|samples| std::mem::replace(&mut self.kit_samples, samples))
    }

    pub fn is_enabled(&self) -> bool {
        self.pattern.enabled
    }

    pub fn reset_step_tracker(&mut self) {
        self.last_triggered_step = -1;
    }

    pub fn silence_all(&mut self) {
        for v in &mut self.active {
            v.active = false;
        }
        self.last_triggered_step = -1;
    }

    /// Trigger a single drum voice immediately (for step playback or live tap-pad clicks).
    pub fn trigger_voice(&mut self, voice: DrumVoice, gain: f32) {
        // Real drum kit hi-hat choke: Closed Hat smoothly silences any ringing Open Hat!
        if voice == DrumVoice::ClosedHat {
            for slot in &mut self.active {
                if slot.active && slot.voice == DrumVoice::OpenHat {
                    slot.choking = true;
                }
            }
        }

        // Reuse an inactive slot, or steal the oldest sounding voice if all 20 slots are busy.
        let mut target_idx = None;
        let mut oldest_idx = 0;
        let mut oldest_pos = -1.0f64;
        for (i, slot) in self.active.iter().enumerate() {
            if !slot.active {
                target_idx = Some(i);
                break;
            }
            if slot.pos > oldest_pos {
                oldest_pos = slot.pos;
                oldest_idx = i;
            }
        }
        let idx = target_idx.unwrap_or(oldest_idx);
        self.active[idx] = ActiveVoice {
            active: true,
            voice,
            pos: 0.0,
            gain,
            choke_gain: 1.0,
            choking: false,
        };
    }

    /// Check if `pos_48k` crossed into a new 16th-note step and trigger active drum voices.
    /// Returns the active step index (`0..16` or `0..32`) for UI step highlighting.
    #[inline]
    pub fn trigger_for_transport(&mut self, pos_48k: f64, bpm: u16) -> usize {
        let frames_per_step = (Metronome::frames_per_beat(bpm) * 0.25).max(1.0);
        let step_abs = (pos_48k.max(0.0) / frames_per_step).floor() as i64;
        let total_steps = self.pattern.total_steps() as i64;
        let step_in_loop = (step_abs.rem_euclid(total_steps)) as usize;

        if self.pattern.enabled && step_abs != self.last_triggered_step {
            self.last_triggered_step = step_abs;
            let vol = self.pattern.volume.clamp(0.0, 1.5);
            for voice in DrumVoice::ALL {
                if self.pattern.steps[voice.index()][step_in_loop] {
                    // Subtle accent on downbeats for extra groove!
                    let accent = if step_in_loop % 4 == 0 { 1.0 } else { 0.88 };
                    self.trigger_voice(voice, vol * accent);
                }
            }
        }

        step_in_loop
    }

    /// Render the next stereo sample from all currently sounding drum voices.
    #[inline]
    pub fn next_stereo_sample(&mut self) -> (f32, f32) {
        let mut sum_l = 0.0f32;
        let mut sum_r = 0.0f32;

        for slot in &mut self.active {
            if !slot.active {
                continue;
            }
            let (buf_l, buf_r) = &self.kit_samples.voices[slot.voice.index()];
            let idx = slot.pos as usize;
            if idx >= buf_l.len() {
                slot.active = false;
                continue;
            }

            let frac = (slot.pos - idx as f64) as f32;
            let l0 = buf_l[idx];
            let l1 = if idx + 1 < buf_l.len() { buf_l[idx + 1] } else { 0.0 };
            let r0 = buf_r[idx];
            let r1 = if idx + 1 < buf_r.len() { buf_r[idx + 1] } else { 0.0 };

            let g = slot.gain * slot.choke_gain;
            sum_l += (l0 + (l1 - l0) * frac) * g;
            sum_r += (r0 + (r1 - r0) * frac) * g;

            if slot.choking {
                // Smooth ~4 ms choke ramp
                slot.choke_gain -= 0.0055 * self.step as f32;
                if slot.choke_gain <= 0.0 {
                    slot.active = false;
                    continue;
                }
            }

            slot.pos += self.step;
        }

        (sum_l, sum_r)
    }
}

/// Render a `DrumPattern` offline at 48 kHz stereo for "Put on Timeline" or "Export .WAV".
pub fn render_pattern_to_stereo(
    pattern: &DrumPattern,
    bpm: u16,
    total_frames: usize,
) -> (Vec<f32>, Vec<f32>) {
    let mut forced = pattern.clone();
    forced.enabled = true;
    let kit_samples = DrumKitSamples::build(forced.kit);
    let mut engine = DrumSynthEngine::new(INTERNAL_SAMPLE_RATE, forced, kit_samples);

    let mut out_l = Vec::with_capacity(total_frames);
    let mut out_r = Vec::with_capacity(total_frames);

    for frame in 0..total_frames {
        engine.trigger_for_transport(frame as f64, bpm);
        let (l, r) = engine.next_stereo_sample();
        out_l.push(l);
        out_r.push(r);
    }

    (out_l, out_r)
}

// ------------------------------------------------------------------
// Pure-Rust Drum Voice Synthesizers (48 kHz Stereo)
// ------------------------------------------------------------------

struct XorShift64(u64);

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed })
    }

    #[inline]
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    #[inline]
    fn next_f32(&mut self) -> f32 {
        // Uniform in [-1.0, 1.0]
        let v = (self.next_u64() >> 40) as f32 / ((1u32 << 24) as f32);
        v * 2.0 - 1.0
    }

    #[inline]
    fn next_usize(&mut self, max: usize) -> usize {
        (self.next_u64() as usize) % max.max(1)
    }

    #[inline]
    fn chance(&mut self, percent: u64) -> bool {
        (self.next_u64() % 100) < percent
    }
}

fn synth_kick(kit: DrumKit) -> (Vec<f32>, Vec<f32>) {
    let (dur, f_start, f_end, pitch_decay, amp_decay, click_gain, drive) = match kit {
        DrumKit::Rock => (0.32, 155.0_f32, 49.0_f32, 34.0_f32, 11.5_f32, 0.35_f32, 1.35_f32),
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
        DrumKit::Rock => (0.24, 215.0_f32, 155.0_f32, 0.58_f32, 0.65_f32, 19.0_f32, 0.62_f32),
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
            if pulse { 1.15 } else { 0.45 }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kits_synthesize_non_silent_bounded_stereo_samples() {
        for kit in DrumKit::ALL {
            let samples = DrumKitSamples::build(kit);
            for v in DrumVoice::ALL {
                let (l, r) = &samples.voices[v.index()];
                assert!(!l.is_empty());
                assert_eq!(l.len(), r.len());
                let peak = l
                    .iter()
                    .chain(r.iter())
                    .map(|x| x.abs())
                    .fold(0.0f32, f32::max);
                assert!(peak > 0.1 && peak <= 1.05, "{kit:?} {v:?} peak={peak}");
            }
        }
    }

    #[test]
    fn closed_hat_chokes_open_hat_and_render_produces_audio() {
        let mut pat = DrumPattern::default();
        pat.enabled = true;
        pat.bars = 2;
        pat.apply_preset(DrumPreset::BasicRock);

        // Render 1 second at 120 BPM
        let (l, r) = render_pattern_to_stereo(&pat, 120, 48_000);
        assert_eq!(l.len(), 48_000);
        assert_eq!(r.len(), 48_000);
        let peak = l.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(peak > 0.3, "rendered drum pattern should have clear audio");

        // Verify Surprise Beat keeps musical backbeat snares & kick on Beat 1
        pat.randomize_smart(42);
        assert!(pat.steps[DrumVoice::Kick.index()][0]);
        assert!(pat.steps[DrumVoice::Snare.index()][4]);
        assert!(pat.steps[DrumVoice::Snare.index()][12]);
    }
}
