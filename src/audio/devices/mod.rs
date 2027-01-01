mod input;
mod output;

use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering},
    Arc,
};

use cpal::traits::{DeviceTrait, HostTrait};
use rtrb::Consumer;

use super::drums::{DrumKitSamples, DrumPattern, DrumVoice};
use super::fx::{TrackFxConfig, TrackFxProcessor};
use super::master::MasterBusConfig;
use super::mixer::MixTrack;
use super::resampler::InputChannelMode;

pub use input::start_input_stream;
pub use output::start_output_stream;

/// Replaced heap buffers returned from the audio thread to the UI thread so `free()` never
/// executes inside a real-time WASAPI audio callback.
#[allow(dead_code)]
pub enum ReclaimGarbage {
    OldTracks(Vec<MixTrack>),
    OldKit(Arc<DrumKitSamples>),
    OldFx(Box<TrackFxProcessor>),
    OldLiveRx(Consumer<f32>),
}

/// Sentinel value in `OutputShared::drum_step` indicating no active sequencer step.
pub const DRUM_STEP_NONE: u8 = 255;

/// Maximum per-track VU meters published lock-free from the audio output callback.
pub const MAX_METER_TRACKS: usize = 32;

/// Metadata about an available Windows WASAPI audio device.
#[derive(Debug, Clone)]
pub struct AudioDeviceInfo {
    pub name: String,
    pub is_default: bool,
    pub is_focusrite: bool,
}

/// Playback mode running inside the WASAPI output callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportMode {
    Stopped = 0,
    Playing = 1,
    /// Playing existing tracks while recording a new overdub (does not auto-stop at song end).
    Overdubbing = 2,
    /// 4-beat audible count-in that seamlessly transitions into `Overdubbing` on Beat 1.
    CountIn = 3,
    /// 3-second Auto-Sync latency calibration test (emits 3 crisp clicks while recording).
    Calibrating = 4,
}

impl TransportMode {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Playing,
            2 => Self::Overdubbing,
            3 => Self::CountIn,
            4 => Self::Calibrating,
            _ => Self::Stopped,
        }
    }
}

/// Commands pushed lock-free from the UI thread to the WASAPI output callback.
pub enum OutputCommand {
    LoadMix(Vec<MixTrack>),
    UpdateTrack {
        id: usize,
        volume: f32,
        pan: f32,
        muted: bool,
        solo: bool,
    },
    UpdateTrackFx {
        id: usize,
        fx: TrackFxConfig,
        new_processor: Option<Box<TrackFxProcessor>>,
    },
    SetLiveMonitor {
        enabled: bool,
        fx: TrackFxConfig,
    },
    SetMaster(MasterBusConfig),
    AttachLiveInput(Consumer<f32>),
    SetMetronome {
        enabled: bool,
        bpm: u16,
    },
    SetLoop {
        enabled: bool,
        start_frame: usize,
        end_frame: usize,
    },
    SetDrums {
        pattern: Box<DrumPattern>,
        kit_samples: Option<Arc<DrumKitSamples>>,
    },
    TriggerDrumPad {
        voice: DrumVoice,
        gain: f32,
    },
    PlayRefTone(f32),
    Seek(usize),
    Play,
    StartOverdub {
        start_frame: usize,
        exclude_track_id: Option<usize>,
        count_in: bool,
    },
    StartCalibration,
    Stop,
}

/// Shared atomics updated by the WASAPI input callback (and armed on Beat 1 after count-in).
pub struct InputShared {
    pub channel_mode: AtomicU8,
    pub is_recording: AtomicBool,
    pub tuner_enabled: AtomicBool,
    pub live_monitor_enabled: AtomicBool,
    pub input_muted: AtomicBool,
    pub peak_bits: AtomicU32,
    pub clipped: AtomicBool,
}

impl InputShared {
    pub fn new(mode: InputChannelMode) -> Self {
        Self {
            channel_mode: AtomicU8::new(mode.to_u8()),
            is_recording: AtomicBool::new(false),
            tuner_enabled: AtomicBool::new(false),
            live_monitor_enabled: AtomicBool::new(false),
            input_muted: AtomicBool::new(false),
            peak_bits: AtomicU32::new(0.0f32.to_bits()),
            clipped: AtomicBool::new(false),
        }
    }

    /// Atomically update the peak level using CAS max so short peaks aren't missed between UI frames.
    #[inline]
    pub fn update_peak(&self, abs_sample: f32) {
        if abs_sample >= 0.98 {
            self.clipped.store(true, Ordering::Relaxed);
        }
        let mut prev_bits = self.peak_bits.load(Ordering::Relaxed);
        loop {
            let prev_val = f32::from_bits(prev_bits);
            if abs_sample <= prev_val {
                break;
            }
            match self.peak_bits.compare_exchange_weak(
                prev_bits,
                abs_sample.to_bits(),
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => prev_bits = actual,
            }
        }
    }

    /// Take and reset the peak value since the last UI poll.
    pub fn take_peak(&self) -> (f32, bool) {
        let bits = self.peak_bits.swap(0.0f32.to_bits(), Ordering::Relaxed);
        let clip = self.clipped.swap(false, Ordering::Relaxed);
        (f32::from_bits(bits), clip)
    }
}

/// Shared atomics updated by the WASAPI output callback.
pub struct OutputShared {
    pub mode: AtomicU8,
    pub playhead_frames: AtomicU64,
    /// Active count-in beat (`1..=4`), or `0` when not counting in.
    pub countin_beat: AtomicU8,
    /// Active drum sequencer step (`0..32`), or `DRUM_STEP_NONE` (255) when idle.
    pub drum_step: AtomicU8,
    /// Master speaker playback mute toggle.
    pub output_muted: AtomicBool,
    /// Lock-free per-track VU meter peaks published once per audio callback block.
    pub track_meter_ids: [AtomicU32; MAX_METER_TRACKS],
    pub track_meter_peaks: [AtomicU32; MAX_METER_TRACKS],
    /// Live Drum Machine VU peak.
    pub drum_peak_bits: AtomicU32,
    /// Master Bus Stereo L/R VU peaks.
    pub master_peak_l_bits: AtomicU32,
    pub master_peak_r_bits: AtomicU32,
}

#[inline]
fn atomic_max_f32(slot: &AtomicU32, val: f32) {
    let mut prev_bits = slot.load(Ordering::Relaxed);
    loop {
        if val <= f32::from_bits(prev_bits) {
            break;
        }
        match slot.compare_exchange_weak(
            prev_bits,
            val.to_bits(),
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => break,
            Err(actual) => prev_bits = actual,
        }
    }
}

impl OutputShared {
    pub fn new() -> Self {
        Self {
            mode: AtomicU8::new(TransportMode::Stopped as u8),
            playhead_frames: AtomicU64::new(0),
            countin_beat: AtomicU8::new(0),
            drum_step: AtomicU8::new(DRUM_STEP_NONE),
            output_muted: AtomicBool::new(false),
            track_meter_ids: std::array::from_fn(|_| AtomicU32::new(0)),
            track_meter_peaks: std::array::from_fn(|_| AtomicU32::new(0.0f32.to_bits())),
            drum_peak_bits: AtomicU32::new(0.0f32.to_bits()),
            master_peak_l_bits: AtomicU32::new(0.0f32.to_bits()),
            master_peak_r_bits: AtomicU32::new(0.0f32.to_bits()),
        }
    }

    pub fn transport_mode(&self) -> TransportMode {
        TransportMode::from_u8(self.mode.load(Ordering::Relaxed))
    }

    /// Publish per-block peak meters from the WASAPI output callback (zero allocations, lock-free).
    pub fn publish_block_meters(
        &self,
        track_peaks: &[(usize, f32)],
        drum_peak: f32,
        master_l: f32,
        master_r: f32,
    ) {
        let count = track_peaks.len().min(MAX_METER_TRACKS);
        for i in 0..count {
            let (tid, peak) = track_peaks[i];
            self.track_meter_ids[i].store(tid as u32, Ordering::Relaxed);
            atomic_max_f32(&self.track_meter_peaks[i], peak);
        }
        for i in count..MAX_METER_TRACKS {
            self.track_meter_ids[i].store(0, Ordering::Relaxed);
        }
        atomic_max_f32(&self.drum_peak_bits, drum_peak);
        atomic_max_f32(&self.master_peak_l_bits, master_l);
        atomic_max_f32(&self.master_peak_r_bits, master_r);
    }

    /// Take and reset all VU meter peaks on the UI thread (~60 fps).
    pub fn take_mixer_meters(&self) -> (Vec<(usize, f32)>, f32, f32, f32) {
        let mut tracks = Vec::with_capacity(8);
        for i in 0..MAX_METER_TRACKS {
            let tid = self.track_meter_ids[i].load(Ordering::Relaxed) as usize;
            let peak = f32::from_bits(
                self.track_meter_peaks[i].swap(0.0f32.to_bits(), Ordering::Relaxed),
            );
            if tid != 0 {
                tracks.push((tid, peak));
            }
        }
        let drum = f32::from_bits(
            self.drum_peak_bits
                .swap(0.0f32.to_bits(), Ordering::Relaxed),
        );
        let ml = f32::from_bits(
            self.master_peak_l_bits
                .swap(0.0f32.to_bits(), Ordering::Relaxed),
        );
        let mr = f32::from_bits(
            self.master_peak_r_bits
                .swap(0.0f32.to_bits(), Ordering::Relaxed),
        );
        (tracks, drum, ml, mr)
    }
}

/// Returns true if the Windows audio device name looks like a Focusrite / Scarlett interface.
pub fn is_focusrite_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("focusrite") || lower.contains("scarlett")
}

/// Choose the best default input device index: prefer Focusrite/Scarlett, else Windows default, else 0.
pub fn pick_preferred_input_index(devices: &[AudioDeviceInfo]) -> Option<usize> {
    if devices.is_empty() {
        return None;
    }
    if let Some(idx) = devices.iter().position(|d| d.is_focusrite) {
        return Some(idx);
    }
    if let Some(idx) = devices.iter().position(|d| d.is_default) {
        return Some(idx);
    }
    Some(0)
}

/// Choose the best default output device index: prefer Windows default (normally PC Speakers), else 0.
pub fn pick_preferred_output_index(devices: &[AudioDeviceInfo]) -> Option<usize> {
    if devices.is_empty() {
        return None;
    }
    if let Some(idx) = devices.iter().position(|d| d.is_default) {
        return Some(idx);
    }
    Some(0)
}

pub fn list_input_devices() -> Vec<(AudioDeviceInfo, cpal::Device)> {
    let host = cpal::default_host();
    let default_name = host.default_input_device().and_then(|d| d.name().ok());

    let Ok(iter) = host.input_devices() else {
        return Vec::new();
    };

    iter.filter_map(|dev| {
        let name = dev.name().ok()?;
        let is_default = default_name.as_deref() == Some(name.as_str());
        let is_focusrite = is_focusrite_name(&name);
        Some((
            AudioDeviceInfo {
                name,
                is_default,
                is_focusrite,
            },
            dev,
        ))
    })
    .collect()
}

pub fn list_output_devices() -> Vec<(AudioDeviceInfo, cpal::Device)> {
    let host = cpal::default_host();
    let default_name = host.default_output_device().and_then(|d| d.name().ok());

    let Ok(iter) = host.output_devices() else {
        return Vec::new();
    };

    iter.filter_map(|dev| {
        let name = dev.name().ok()?;
        let is_default = default_name.as_deref() == Some(name.as_str());
        let is_focusrite = is_focusrite_name(&name);
        Some((
            AudioDeviceInfo {
                name,
                is_default,
                is_focusrite,
            },
            dev,
        ))
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focusrite_detection_and_priority() {
        assert!(is_focusrite_name("Analogue 1 + 2 (Focusrite USB Audio)"));
        assert!(is_focusrite_name("Scarlett 2i2 USB"));
        assert!(!is_focusrite_name("Microphone Array (Realtek(R) Audio)"));

        let devs = vec![
            AudioDeviceInfo {
                name: "Microphone Array (Realtek Audio)".into(),
                is_default: true,
                is_focusrite: false,
            },
            AudioDeviceInfo {
                name: "Analogue 1 + 2 (Focusrite USB Audio)".into(),
                is_default: false,
                is_focusrite: true,
            },
        ];
        assert_eq!(pick_preferred_input_index(&devs), Some(1));
        assert_eq!(pick_preferred_output_index(&devs), Some(0));
    }
}
