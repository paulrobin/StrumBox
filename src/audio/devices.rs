use std::f32::consts::TAU;
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering},
    Arc,
};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rtrb::{Consumer, Producer};

use super::calibrate::{calibration_ping_sample, CALIB_TOTAL_FRAMES};
use super::drums::{DrumKitSamples, DrumPattern, DrumSynthEngine, DrumVoice};
use super::metronome::Metronome;
use super::mixer::{soft_clip, MixTrack, MultiTrackMixer};
use super::resampler::{
    extract_input_sample, DcBlocker, InputChannelMode, StreamingResampler, INTERNAL_SAMPLE_RATE,
};

/// Replaced heap buffers returned from the audio thread to the UI thread so `free()` never
/// executes inside a real-time WASAPI audio callback.
#[allow(dead_code)]
pub enum ReclaimGarbage {
    OldTracks(Vec<MixTrack>),
    OldKit(Arc<DrumKitSamples>),
}

/// Sentinel value in `OutputShared::drum_step` indicating no active sequencer step.
pub const DRUM_STEP_NONE: u8 = 255;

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
        exclude_track_id: usize,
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
}

impl OutputShared {
    pub fn new() -> Self {
        Self {
            mode: AtomicU8::new(TransportMode::Stopped as u8),
            playhead_frames: AtomicU64::new(0),
            countin_beat: AtomicU8::new(0),
            drum_step: AtomicU8::new(DRUM_STEP_NONE),
            output_muted: AtomicBool::new(false),
        }
    }

    pub fn transport_mode(&self) -> TransportMode {
        TransportMode::from_u8(self.mode.load(Ordering::Relaxed))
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
    let default_name = host
        .default_input_device()
        .and_then(|d| d.name().ok());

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
    let default_name = host
        .default_output_device()
        .and_then(|d| d.name().ok());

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

/// Build and start a WASAPI input stream that feeds the live meter, recording ring buffer,
/// and (when open) the guitar pitch tuner ring buffer.
pub fn start_input_stream(
    device: &cpal::Device,
    shared: Arc<InputShared>,
    mut sample_tx: Producer<f32>,
    mut tuner_tx: Producer<f32>,
) -> Result<(cpal::Stream, u32, u16), String> {
    let supported = device
        .default_input_config()
        .map_err(|e| format!("Could not read input audio format: {e}"))?;

    let channels = supported.channels();
    let sample_rate = supported.sample_rate().0;
    let sample_format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();

    let mut dc_blocker = DcBlocker::new(sample_rate);
    let mut resampler = StreamingResampler::new(sample_rate, INTERNAL_SAMPLE_RATE);
    let mut frame_scratch = [0.0f32; 16];
    let ch_usize = (channels as usize).max(1);

    let err_fn = |err| {
        eprintln!("WASAPI input stream error: {err}");
    };

    let process_frame = |frame: &[f32],
                         shared: &InputShared,
                         dc_blocker: &mut DcBlocker,
                         resampler: &mut StreamingResampler,
                         sample_tx: &mut Producer<f32>,
                         tuner_tx: &mut Producer<f32>| {
        let mode = InputChannelMode::from_u8(shared.channel_mode.load(Ordering::Relaxed));
        let raw_mono = if shared.input_muted.load(Ordering::Relaxed) {
            0.0
        } else {
            extract_input_sample(frame, mode)
        };
        // Strip sub-20 Hz DC bias & desk rumble before metering, tuner, and recording
        let mono = dc_blocker.process(raw_mono);
        shared.update_peak(mono.abs());

        let recording = shared.is_recording.load(Ordering::Acquire);
        let tuning = shared.tuner_enabled.load(Ordering::Relaxed);
        resampler.push_sample(mono, |s| {
            if recording {
                let _ = sample_tx.push(s);
            }
            if tuning {
                let _ = tuner_tx.push(s);
            }
        });
    };

    let stream = match sample_format {
        cpal::SampleFormat::F32 => device.build_input_stream(
            &config,
            move |data: &[f32], _| {
                for frame in data.chunks_exact(ch_usize) {
                    process_frame(
                        frame,
                        &shared,
                        &mut dc_blocker,
                        &mut resampler,
                        &mut sample_tx,
                        &mut tuner_tx,
                    );
                }
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_input_stream(
            &config,
            move |data: &[i16], _| {
                let copy_len = ch_usize.min(frame_scratch.len());
                for frame in data.chunks_exact(ch_usize) {
                    for (dst, &src) in frame_scratch[..copy_len].iter_mut().zip(frame.iter()) {
                        *dst = f32::from(src) / 32768.0;
                    }
                    process_frame(
                        &frame_scratch[..copy_len],
                        &shared,
                        &mut dc_blocker,
                        &mut resampler,
                        &mut sample_tx,
                        &mut tuner_tx,
                    );
                }
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::U16 => device.build_input_stream(
            &config,
            move |data: &[u16], _| {
                let copy_len = ch_usize.min(frame_scratch.len());
                for frame in data.chunks_exact(ch_usize) {
                    for (dst, &src) in frame_scratch[..copy_len].iter_mut().zip(frame.iter()) {
                        *dst = (f32::from(src) - 32768.0) / 32768.0;
                    }
                    process_frame(
                        &frame_scratch[..copy_len],
                        &shared,
                        &mut dc_blocker,
                        &mut resampler,
                        &mut sample_tx,
                        &mut tuner_tx,
                    );
                }
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::I32 => device.build_input_stream(
            &config,
            move |data: &[i32], _| {
                let copy_len = ch_usize.min(frame_scratch.len());
                for frame in data.chunks_exact(ch_usize) {
                    for (dst, &src) in frame_scratch[..copy_len].iter_mut().zip(frame.iter()) {
                        *dst = (src as f64 / 2_147_483_648.0) as f32;
                    }
                    process_frame(
                        &frame_scratch[..copy_len],
                        &shared,
                        &mut dc_blocker,
                        &mut resampler,
                        &mut sample_tx,
                        &mut tuner_tx,
                    );
                }
            },
            err_fn,
            None,
        ),
        other => {
            return Err(format!("Unsupported input sample format: {other:?}"));
        }
    }
    .map_err(|e| format!("Could not open guitar input stream: {e}"))?;

    stream
        .play()
        .map_err(|e| format!("Could not start guitar input stream: {e}"))?;

    Ok((stream, sample_rate, channels))
}

/// Short plucked reference tone synthesizer for clicking strings in the Guitar Tuner.
struct RefToneState {
    active: bool,
    freq_hz: f32,
    t_secs: f32,
    dt: f32,
}

impl RefToneState {
    fn new(output_rate: u32) -> Self {
        Self {
            active: false,
            freq_hz: 110.0,
            t_secs: 0.0,
            dt: 1.0 / output_rate.max(1) as f32,
        }
    }

    fn trigger(&mut self, freq_hz: f32) {
        self.active = true;
        self.freq_hz = freq_hz.clamp(50.0, 2000.0);
        self.t_secs = 0.0;
    }

    #[inline]
    fn next_sample(&mut self) -> f32 {
        if !self.active {
            return 0.0;
        }
        let t = self.t_secs;
        if t >= 1.4 {
            self.active = false;
            return 0.0;
        }
        let attack = (t / 0.008).min(1.0);
        let env = (-t * 2.6).exp() * attack * 0.28;
        let f = self.freq_hz;
        let wave = (TAU * f * t).sin()
            + 0.32 * (TAU * f * 2.0 * t).sin() * (-t * 1.5).exp()
            + 0.12 * (TAU * f * 3.0 * t).sin() * (-t * 3.0).exp();
        self.t_secs += self.dt;
        wave * env
    }
}

/// Real-time multi-track + metronome + count-in + 6-piece drum machine state on the output thread.
struct OutputPlaybackState {
    mixer: MultiTrackMixer,
    metronome: Metronome,
    drums: DrumSynthEngine,
    ref_tone: RefToneState,
    input_shared: Arc<InputShared>,
    pos: f64,
    step: f64,
    mode: TransportMode,
    /// When no audio tracks exist yet and live Drums are ON, loop drums freely until Stop.
    loop_drums_only: bool,
    loop_enabled: bool,
    loop_start: usize,
    loop_end: usize,
    click_enabled: bool,
    bpm: u16,
    countin_pos: f64,
    pending_record_start: usize,
    /// Smooth (~5 ms) master output mute envelope so clicking Speakers Mute never pops.
    master_mute_gain: f32,
    master_mute_coeff: f32,
}

impl OutputPlaybackState {
    fn new(
        output_rate: u32,
        input_shared: Arc<InputShared>,
        click_enabled: bool,
        bpm: u16,
        drum_pattern: DrumPattern,
        drum_kit_samples: Arc<DrumKitSamples>,
    ) -> Self {
        let sr = output_rate.max(8_000) as f32;
        let master_mute_coeff = (1.0 - (-1.0 / (0.005 * sr)).exp()).clamp(0.001, 1.0);
        Self {
            mixer: MultiTrackMixer::with_sample_rate(output_rate),
            metronome: Metronome::new(),
            drums: DrumSynthEngine::new(output_rate, drum_pattern, drum_kit_samples),
            ref_tone: RefToneState::new(output_rate),
            input_shared,
            pos: 0.0,
            step: INTERNAL_SAMPLE_RATE as f64 / output_rate.max(1) as f64,
            mode: TransportMode::Stopped,
            loop_drums_only: false,
            loop_enabled: false,
            loop_start: 0,
            loop_end: 0,
            click_enabled,
            bpm: bpm.clamp(40, 240),
            countin_pos: 0.0,
            pending_record_start: 0,
            master_mute_gain: 1.0,
            master_mute_coeff,
        }
    }

    #[inline]
    fn drain_commands(
        &mut self,
        cmd_rx: &mut Consumer<OutputCommand>,
        reclaim_tx: &mut Producer<ReclaimGarbage>,
        shared: &OutputShared,
    ) {
        while let Ok(cmd) = cmd_rx.pop() {
            match cmd {
                OutputCommand::LoadMix(tracks) => {
                    let old_tracks = self.mixer.set_tracks(tracks);
                    if !old_tracks.is_empty() {
                        let _ = reclaim_tx.push(ReclaimGarbage::OldTracks(old_tracks));
                    }
                }
                OutputCommand::UpdateTrack {
                    id,
                    volume,
                    pan,
                    muted,
                    solo,
                } => {
                    self.mixer.update_track_params(id, volume, pan, muted, solo);
                }
                OutputCommand::SetMetronome { enabled, bpm } => {
                    self.click_enabled = enabled;
                    self.bpm = bpm.clamp(40, 240);
                }
                OutputCommand::SetLoop {
                    enabled,
                    start_frame,
                    end_frame,
                } => {
                    self.loop_enabled = enabled;
                    self.loop_start = start_frame;
                    self.loop_end = end_frame;
                }
                OutputCommand::SetDrums {
                    pattern,
                    kit_samples,
                } => {
                    if let Some(old_kit) = self.drums.set_pattern(*pattern, kit_samples) {
                        let _ = reclaim_tx.push(ReclaimGarbage::OldKit(old_kit));
                    }
                    if !self.drums.is_enabled() && self.loop_drums_only {
                        self.mode = TransportMode::Stopped;
                        self.loop_drums_only = false;
                        shared.drum_step.store(DRUM_STEP_NONE, Ordering::Relaxed);
                        shared
                            .mode
                            .store(TransportMode::Stopped as u8, Ordering::Relaxed);
                    }
                }
                OutputCommand::TriggerDrumPad { voice, gain } => {
                    self.drums.trigger_voice(voice, gain);
                }
                OutputCommand::PlayRefTone(freq_hz) => {
                    self.ref_tone.trigger(freq_hz);
                }
                OutputCommand::Seek(frame) => {
                    self.pos = frame as f64;
                    self.drums.reset_step_tracker();
                    shared.playhead_frames.store(frame as u64, Ordering::Relaxed);
                }
                OutputCommand::Play => {
                    self.mixer.set_recording_exclude(None);
                    self.drums.reset_step_tracker();
                    shared.countin_beat.store(0, Ordering::Relaxed);
                    let end = self.mixer.song_end_frames();
                    let has_loop = self.loop_enabled && self.loop_end > self.loop_start;

                    if has_loop && (end > 0 || self.drums.is_enabled() || self.click_enabled) {
                        if self.pos < self.loop_start as f64 || self.pos >= self.loop_end as f64 {
                            self.pos = self.loop_start as f64;
                        }
                        self.loop_drums_only = end == 0;
                        self.mode = TransportMode::Playing;
                        shared
                            .mode
                            .store(TransportMode::Playing as u8, Ordering::Relaxed);
                    } else if end > 0 {
                        if self.pos >= end as f64 {
                            self.pos = 0.0;
                        }
                        self.loop_drums_only = false;
                        self.mode = TransportMode::Playing;
                        shared
                            .mode
                            .store(TransportMode::Playing as u8, Ordering::Relaxed);
                    } else if self.drums.is_enabled() {
                        self.pos = 0.0;
                        self.loop_drums_only = true;
                        self.mode = TransportMode::Playing;
                        shared
                            .mode
                            .store(TransportMode::Playing as u8, Ordering::Relaxed);
                    } else {
                        self.loop_drums_only = false;
                        self.mode = TransportMode::Stopped;
                        shared.drum_step.store(DRUM_STEP_NONE, Ordering::Relaxed);
                        shared
                            .mode
                            .store(TransportMode::Stopped as u8, Ordering::Relaxed);
                    }
                }
                OutputCommand::StartOverdub {
                    start_frame,
                    exclude_track_id,
                    count_in,
                } => {
                    self.mixer.set_recording_exclude(Some(exclude_track_id));
                    self.pos = start_frame as f64;
                    self.pending_record_start = start_frame;
                    self.loop_drums_only = false;
                    self.drums.reset_step_tracker();
                    shared
                        .playhead_frames
                        .store(start_frame as u64, Ordering::Relaxed);

                    if count_in {
                        self.countin_pos = 0.0;
                        self.mode = TransportMode::CountIn;
                        shared.countin_beat.store(1, Ordering::Relaxed);
                        shared.drum_step.store(DRUM_STEP_NONE, Ordering::Relaxed);
                        shared
                            .mode
                            .store(TransportMode::CountIn as u8, Ordering::Relaxed);
                    } else {
                        self.mode = TransportMode::Overdubbing;
                        shared.countin_beat.store(0, Ordering::Relaxed);
                        shared
                            .mode
                            .store(TransportMode::Overdubbing as u8, Ordering::Relaxed);
                        self.input_shared
                            .is_recording
                            .store(true, Ordering::Release);
                    }
                }
                OutputCommand::StartCalibration => {
                    self.mixer.set_recording_exclude(None);
                    self.countin_pos = 0.0;
                    self.mode = TransportMode::Calibrating;
                    self.loop_drums_only = false;
                    self.drums.silence_all();
                    shared.countin_beat.store(0, Ordering::Relaxed);
                    shared.drum_step.store(DRUM_STEP_NONE, Ordering::Relaxed);
                    shared
                        .mode
                        .store(TransportMode::Calibrating as u8, Ordering::Relaxed);
                    // Arm capture on the exact output callback frame that ping time 0 begins!
                    self.input_shared
                        .is_recording
                        .store(true, Ordering::Release);
                }
                OutputCommand::Stop => {
                    self.mixer.set_recording_exclude(None);
                    self.mode = TransportMode::Stopped;
                    self.loop_drums_only = false;
                    self.drums.silence_all();
                    shared.countin_beat.store(0, Ordering::Relaxed);
                    shared.drum_step.store(DRUM_STEP_NONE, Ordering::Relaxed);
                    shared
                        .mode
                        .store(TransportMode::Stopped as u8, Ordering::Relaxed);
                }
            }
        }
    }

    #[inline]
    fn next_stereo_sample(&mut self, shared: &OutputShared) -> (f32, f32) {
        let ref_s = self.ref_tone.next_sample();
        match self.mode {
            TransportMode::Stopped => {
                // Keep rendering sounding tap-pad drum hits and tuner reference tones when stopped!
                let (dl, dr) = self.drums.next_stereo_sample();
                (soft_clip(dl + ref_s), soft_clip(dr + ref_s))
            }
            TransportMode::CountIn => {
                let countin_total = Metronome::frames_per_beat(self.bpm) * 4.0;
                if self.countin_pos >= countin_total {
                    self.mode = TransportMode::Overdubbing;
                    self.pos = self.pending_record_start as f64;
                    self.drums.reset_step_tracker();
                    shared.countin_beat.store(0, Ordering::Relaxed);
                    shared
                        .playhead_frames
                        .store(self.pending_record_start as u64, Ordering::Relaxed);
                    shared
                        .mode
                        .store(TransportMode::Overdubbing as u8, Ordering::Relaxed);
                    self.input_shared
                        .is_recording
                        .store(true, Ordering::Release);

                    let (l, r) = self.mixer.mix_raw_stereo_realtime(self.pos);
                    let step = self.drums.trigger_for_transport(self.pos, self.bpm);
                    if self.drums.is_enabled() {
                        shared.drum_step.store(step as u8, Ordering::Relaxed);
                    }
                    let (dl, dr) = self.drums.next_stereo_sample();
                    let click = if self.click_enabled {
                        self.metronome.sample_at_frame(self.pos, self.bpm)
                    } else {
                        0.0
                    };
                    self.pos += self.step;
                    return (
                        soft_clip(l + dl + click + ref_s),
                        soft_clip(r + dr + click + ref_s),
                    );
                }

                let beat = Metronome::beat_in_bar(self.countin_pos, self.bpm);
                shared.countin_beat.store(beat, Ordering::Relaxed);
                let click = self.metronome.sample_at_frame(self.countin_pos, self.bpm);
                let (dl, dr) = self.drums.next_stereo_sample();
                self.countin_pos += self.step;
                (
                    soft_clip(click + dl + ref_s),
                    soft_clip(click + dr + ref_s),
                )
            }
            TransportMode::Playing => {
                let has_loop = self.loop_enabled && self.loop_end > self.loop_start;
                if has_loop {
                    if self.pos >= self.loop_end as f64 {
                        self.pos = self.loop_start as f64;
                        self.drums.reset_step_tracker();
                    }
                } else {
                    let end = self.mixer.song_end_frames();
                    if !self.loop_drums_only && (end == 0 || self.pos >= end as f64) {
                        self.mode = TransportMode::Stopped;
                        self.drums.silence_all();
                        shared.drum_step.store(DRUM_STEP_NONE, Ordering::Relaxed);
                        shared
                            .mode
                            .store(TransportMode::Stopped as u8, Ordering::Relaxed);
                        shared.playhead_frames.store(end as u64, Ordering::Relaxed);
                        return (ref_s, ref_s);
                    }
                }
                let (l, r) = if self.loop_drums_only {
                    (0.0, 0.0)
                } else {
                    self.mixer.mix_raw_stereo_realtime(self.pos)
                };
                let step = self.drums.trigger_for_transport(self.pos, self.bpm);
                if self.drums.is_enabled() {
                    shared.drum_step.store(step as u8, Ordering::Relaxed);
                } else {
                    shared.drum_step.store(DRUM_STEP_NONE, Ordering::Relaxed);
                }
                let (dl, dr) = self.drums.next_stereo_sample();
                let click = if self.click_enabled {
                    self.metronome.sample_at_frame(self.pos, self.bpm)
                } else {
                    0.0
                };
                self.pos += self.step;
                (
                    soft_clip(l + dl + click + ref_s),
                    soft_clip(r + dr + click + ref_s),
                )
            }
            TransportMode::Overdubbing => {
                let (l, r) = self.mixer.mix_raw_stereo_realtime(self.pos);
                let step = self.drums.trigger_for_transport(self.pos, self.bpm);
                if self.drums.is_enabled() {
                    shared.drum_step.store(step as u8, Ordering::Relaxed);
                } else {
                    shared.drum_step.store(DRUM_STEP_NONE, Ordering::Relaxed);
                }
                let (dl, dr) = self.drums.next_stereo_sample();
                let click = if self.click_enabled {
                    self.metronome.sample_at_frame(self.pos, self.bpm)
                } else {
                    0.0
                };
                self.pos += self.step;
                (
                    soft_clip(l + dl + click + ref_s),
                    soft_clip(r + dr + click + ref_s),
                )
            }
            TransportMode::Calibrating => {
                if self.countin_pos >= CALIB_TOTAL_FRAMES as f64 {
                    self.input_shared
                        .is_recording
                        .store(false, Ordering::Release);
                    self.mode = TransportMode::Stopped;
                    shared
                        .mode
                        .store(TransportMode::Stopped as u8, Ordering::Relaxed);
                    return (0.0, 0.0);
                }
                let ping = calibration_ping_sample(self.countin_pos);
                self.countin_pos += self.step;
                (ping, ping)
            }
        }
    }

    #[inline]
    fn next_output_frame(&mut self, shared: &OutputShared, out_muted: bool) -> (f32, f32) {
        let (l, r) = self.next_stereo_sample(shared);
        let target = if out_muted { 0.0 } else { 1.0 };
        self.master_mute_gain += (target - self.master_mute_gain) * self.master_mute_coeff;
        if self.master_mute_gain < 1e-6 && target == 0.0 {
            self.master_mute_gain = 0.0;
        }
        (l * self.master_mute_gain, r * self.master_mute_gain)
    }

    #[inline]
    fn publish_playhead(&self, shared: &OutputShared) {
        if self.mode == TransportMode::Playing || self.mode == TransportMode::Overdubbing {
            shared
                .playhead_frames
                .store(self.pos.max(0.0) as u64, Ordering::Relaxed);
        }
    }
}

/// Build and start a WASAPI output stream targeting the selected PC speakers.
#[allow(clippy::too_many_arguments)]
pub fn start_output_stream(
    device: &cpal::Device,
    shared: Arc<OutputShared>,
    input_shared: Arc<InputShared>,
    mut cmd_rx: Consumer<OutputCommand>,
    mut reclaim_tx: Producer<ReclaimGarbage>,
    click_enabled: bool,
    bpm: u16,
    drum_pattern: DrumPattern,
    drum_kit_samples: Arc<DrumKitSamples>,
) -> Result<(cpal::Stream, u32, u16), String> {
    let supported = device
        .default_output_config()
        .map_err(|e| format!("Could not read speaker audio format: {e}"))?;

    let channels = supported.channels();
    let sample_rate = supported.sample_rate().0;
    let sample_format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();

    let ch_usize = (channels as usize).max(1);
    let mut pb = OutputPlaybackState::new(
        sample_rate,
        input_shared,
        click_enabled,
        bpm,
        drum_pattern,
        drum_kit_samples,
    );

    let err_fn = |err| {
        eprintln!("WASAPI output stream error: {err}");
    };

    let stream = match sample_format {
        cpal::SampleFormat::F32 => device.build_output_stream(
            &config,
            move |data: &mut [f32], _| {
                pb.drain_commands(&mut cmd_rx, &mut reclaim_tx, &shared);
                let out_muted = shared.output_muted.load(Ordering::Relaxed);
                for frame in data.chunks_exact_mut(ch_usize) {
                    let (l, r) = pb.next_output_frame(&shared, out_muted);
                    if ch_usize == 1 {
                        frame[0] = 0.5 * (l + r);
                    } else {
                        for (ch_idx, out) in frame.iter_mut().enumerate() {
                            *out = match ch_idx {
                                0 => l,
                                1 => r,
                                _ => 0.0,
                            };
                        }
                    }
                }
                pb.publish_playhead(&shared);
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_output_stream(
            &config,
            move |data: &mut [i16], _| {
                pb.drain_commands(&mut cmd_rx, &mut reclaim_tx, &shared);
                let out_muted = shared.output_muted.load(Ordering::Relaxed);
                for frame in data.chunks_exact_mut(ch_usize) {
                    let (l, r) = pb.next_output_frame(&shared, out_muted);
                    if ch_usize == 1 {
                        frame[0] = (0.5 * (l + r) * 32767.0) as i16;
                    } else {
                        let li = (l * 32767.0) as i16;
                        let ri = (r * 32767.0) as i16;
                        for (ch_idx, out) in frame.iter_mut().enumerate() {
                            *out = match ch_idx {
                                0 => li,
                                1 => ri,
                                _ => 0,
                            };
                        }
                    }
                }
                pb.publish_playhead(&shared);
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::U16 => device.build_output_stream(
            &config,
            move |data: &mut [u16], _| {
                pb.drain_commands(&mut cmd_rx, &mut reclaim_tx, &shared);
                let out_muted = shared.output_muted.load(Ordering::Relaxed);
                for frame in data.chunks_exact_mut(ch_usize) {
                    let (l, r) = pb.next_output_frame(&shared, out_muted);
                    if ch_usize == 1 {
                        frame[0] = ((0.5 * (l + r) * 32767.0) + 32768.0) as u16;
                    } else {
                        let lu = ((l * 32767.0) + 32768.0) as u16;
                        let ru = ((r * 32767.0) + 32768.0) as u16;
                        for (ch_idx, out) in frame.iter_mut().enumerate() {
                            *out = match ch_idx {
                                0 => lu,
                                1 => ru,
                                _ => 32768,
                            };
                        }
                    }
                }
                pb.publish_playhead(&shared);
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::I32 => device.build_output_stream(
            &config,
            move |data: &mut [i32], _| {
                pb.drain_commands(&mut cmd_rx, &mut reclaim_tx, &shared);
                let out_muted = shared.output_muted.load(Ordering::Relaxed);
                for frame in data.chunks_exact_mut(ch_usize) {
                    let (l, r) = pb.next_output_frame(&shared, out_muted);
                    if ch_usize == 1 {
                        frame[0] = (0.5 * (l + r) as f64 * 2_147_483_647.0) as i32;
                    } else {
                        let li = (l as f64 * 2_147_483_647.0) as i32;
                        let ri = (r as f64 * 2_147_483_647.0) as i32;
                        for (ch_idx, out) in frame.iter_mut().enumerate() {
                            *out = match ch_idx {
                                0 => li,
                                1 => ri,
                                _ => 0,
                            };
                        }
                    }
                }
                pb.publish_playhead(&shared);
            },
            err_fn,
            None,
        ),
        other => {
            return Err(format!("Unsupported speaker sample format: {other:?}"));
        }
    }
    .map_err(|e| format!("Could not open speaker output stream: {e}"))?;

    stream
        .play()
        .map_err(|e| format!("Could not start speaker output stream: {e}"))?;

    Ok((stream, sample_rate, channels))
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
