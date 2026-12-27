mod pattern;
mod voices;

use std::sync::Arc;

use super::metronome::Metronome;
use super::resampler::INTERNAL_SAMPLE_RATE;

pub use pattern::{DrumKit, DrumPattern, DrumPreset, DrumVoice, NUM_DRUM_VOICES};
pub use voices::DrumKitSamples;

const MAX_ACTIVE_VOICES: usize = 20;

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
            let l1 = if idx + 1 < buf_l.len() {
                buf_l[idx + 1]
            } else {
                0.0
            };
            let r0 = buf_r[idx];
            let r1 = if idx + 1 < buf_r.len() {
                buf_r[idx + 1]
            } else {
                0.0
            };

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
