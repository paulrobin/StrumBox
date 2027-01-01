use std::f32::consts::TAU;
use std::sync::{atomic::Ordering, Arc};

use cpal::traits::{DeviceTrait, StreamTrait};
use rtrb::{Consumer, Producer};

use crate::audio::calibrate::{calibration_ping_sample, CALIB_TOTAL_FRAMES};
use crate::audio::drums::{DrumKitSamples, DrumPattern, DrumSynthEngine};
use crate::audio::fx::{TrackFxConfig, TrackFxProcessor};
use crate::audio::master::{MasterBusConfig, MasterBusProcessor};
use crate::audio::metronome::Metronome;
use crate::audio::mixer::{soft_clip, MultiTrackMixer};
use crate::audio::resampler::INTERNAL_SAMPLE_RATE;

use super::{
    InputShared, OutputCommand, OutputShared, ReclaimGarbage, TransportMode, DRUM_STEP_NONE,
    MAX_METER_TRACKS,
};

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
    /// Lock-free live input monitor ring buffer + pre-allocated active track pedalboard.
    live_rx: Option<Consumer<f32>>,
    live_monitor_enabled: bool,
    live_monitor_gain: f32,
    live_fx: Box<TrackFxProcessor>,
    live_frac: f64,
    live_prev: f32,
    live_curr: f32,
    /// Master Bus Glue/Polish compressor + EQ + smoothed master volume + mono check.
    master: MasterBusProcessor,
    /// Per-block VU peak accumulators (published lock-free once per WASAPI buffer).
    block_drum_peak: f32,
    block_master_l: f32,
    block_master_r: f32,
    meter_scratch: [(usize, f32); MAX_METER_TRACKS],
}

impl OutputPlaybackState {
    #[allow(clippy::too_many_arguments)]
    fn new(
        output_rate: u32,
        input_shared: Arc<InputShared>,
        click_enabled: bool,
        bpm: u16,
        drum_pattern: DrumPattern,
        drum_kit_samples: Arc<DrumKitSamples>,
        live_rx: Option<Consumer<f32>>,
        live_monitor_enabled: bool,
        live_fx_config: TrackFxConfig,
        master_config: MasterBusConfig,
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
            live_rx,
            live_monitor_enabled,
            live_monitor_gain: if live_monitor_enabled { 1.0 } else { 0.0 },
            live_fx: Box::new(TrackFxProcessor::new(output_rate, live_fx_config)),
            live_frac: 0.0,
            live_prev: 0.0,
            live_curr: 0.0,
            master: MasterBusProcessor::new(output_rate, master_config),
            block_drum_peak: 0.0,
            block_master_l: 0.0,
            block_master_r: 0.0,
            meter_scratch: [(0, 0.0); MAX_METER_TRACKS],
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
                OutputCommand::UpdateTrackFx {
                    id,
                    fx,
                    new_processor,
                } => {
                    if let Some(unused) = self.mixer.update_track_fx(id, fx, new_processor) {
                        let _ = reclaim_tx.push(ReclaimGarbage::OldFx(unused));
                    }
                }
                OutputCommand::SetLiveMonitor { enabled, fx } => {
                    if !enabled && self.live_monitor_enabled {
                        self.live_fx.reset();
                    }
                    self.live_monitor_enabled = enabled;
                    self.live_fx.set_config(fx);
                }
                OutputCommand::SetMaster(cfg) => {
                    self.master.set_config(cfg);
                }
                OutputCommand::AttachLiveInput(rx) => {
                    if let Some(old_rx) = self.live_rx.replace(rx) {
                        let _ = reclaim_tx.push(ReclaimGarbage::OldLiveRx(old_rx));
                    }
                    self.live_frac = 0.0;
                    self.live_prev = 0.0;
                    self.live_curr = 0.0;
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
                    self.mixer.reset_all_fx();
                    self.master.reset();
                    shared.playhead_frames.store(frame as u64, Ordering::Relaxed);
                }
                OutputCommand::Play => {
                    self.mixer.set_recording_exclude(None);
                    self.drums.reset_step_tracker();
                    shared.countin_beat.store(0, Ordering::Relaxed);
                    let end = self.mixer.song_end_frames();
                    let has_loop = self.loop_enabled && self.loop_end > self.loop_start;

                    if has_loop && (end > 0 || self.drums.is_enabled()) {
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
                    self.mixer.set_recording_exclude(exclude_track_id);
                    self.pos = start_frame as f64;
                    self.pending_record_start = start_frame;
                    self.loop_drums_only = false;
                    self.drums.reset_step_tracker();
                    self.mixer.reset_all_fx();
                    self.master.reset();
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
                    self.mixer.reset_all_fx();
                    self.master.reset();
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
                    self.mixer.reset_all_fx();
                    self.master.reset();
                    shared.countin_beat.store(0, Ordering::Relaxed);
                    shared.drum_step.store(DRUM_STEP_NONE, Ordering::Relaxed);
                    shared
                        .mode
                        .store(TransportMode::Stopped as u8, Ordering::Relaxed);
                }
            }
        }
    }

    /// Clamp queued live-monitor samples before each output block so separate USB input
    /// and PC speaker output clocks can never build up latency drift over long sessions.
    #[inline]
    fn prepare_live_block(&mut self) {
        let Some(rx) = &mut self.live_rx else {
            return;
        };
        if !self.live_monitor_enabled || self.mode == TransportMode::Calibrating {
            while rx.pop().is_ok() {}
            return;
        }
        let queued = rx.slots();
        if queued > 512 {
            for _ in 0..(queued - 192) {
                let _ = rx.pop();
            }
        }
    }

    #[inline]
    fn next_live_monitor_stereo(&mut self) -> (f32, f32) {
        let target = if self.live_monitor_enabled && self.mode != TransportMode::Calibrating {
            1.0
        } else {
            0.0
        };
        self.live_monitor_gain += (target - self.live_monitor_gain) * self.master_mute_coeff;
        if self.live_monitor_gain < 1e-6 && target == 0.0 {
            self.live_monitor_gain = 0.0;
            return (0.0, 0.0);
        }

        let dry = if let Some(rx) = &mut self.live_rx {
            self.live_frac += self.step;
            while self.live_frac >= 1.0 {
                self.live_prev = self.live_curr;
                if let Ok(s) = rx.pop() {
                    self.live_curr = s;
                } else {
                    self.live_curr *= 0.96;
                }
                self.live_frac -= 1.0;
            }
            self.live_prev + (self.live_curr - self.live_prev) * self.live_frac as f32
        } else {
            0.0
        };

        let (fl, fr) = self.live_fx.process_stereo(dry, dry, self.bpm);
        (fl * self.live_monitor_gain, fr * self.live_monitor_gain)
    }

    #[inline]
    fn next_stereo_sample(&mut self, shared: &OutputShared) -> (f32, f32) {
        let ref_s = self.ref_tone.next_sample();
        let (ml, mr) = self.next_live_monitor_stereo();
        match self.mode {
            TransportMode::Stopped => {
                // Keep rendering sounding tap-pad drum hits, live FX guitar, and tuner tones when stopped!
                let (dl, dr) = self.drums.next_stereo_sample();
                self.block_drum_peak = self.block_drum_peak.max(dl.abs().max(dr.abs()));
                let (bl, br) = self.master.process_stereo(dl + ml, dr + mr);
                (soft_clip(bl + ref_s), soft_clip(br + ref_s))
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

                    let (l, r) = self.mixer.mix_raw_stereo_realtime(self.pos, self.bpm);
                    let step = self.drums.trigger_for_transport(self.pos, self.bpm);
                    if self.drums.is_enabled() {
                        shared.drum_step.store(step as u8, Ordering::Relaxed);
                    }
                    let (dl, dr) = self.drums.next_stereo_sample();
                    self.block_drum_peak = self.block_drum_peak.max(dl.abs().max(dr.abs()));
                    let (bl, br) = self.master.process_stereo(l + dl + ml, r + dr + mr);
                    let click = if self.click_enabled {
                        self.metronome.sample_at_frame(self.pos, self.bpm)
                    } else {
                        0.0
                    };
                    self.pos += self.step;
                    return (
                        soft_clip(bl + click + ref_s),
                        soft_clip(br + click + ref_s),
                    );
                }

                let beat = Metronome::beat_in_bar(self.countin_pos, self.bpm);
                shared.countin_beat.store(beat, Ordering::Relaxed);
                let click = self.metronome.sample_at_frame(self.countin_pos, self.bpm);
                let (dl, dr) = self.drums.next_stereo_sample();
                self.block_drum_peak = self.block_drum_peak.max(dl.abs().max(dr.abs()));
                let (bl, br) = self.master.process_stereo(dl + ml, dr + mr);
                self.countin_pos += self.step;
                (
                    soft_clip(bl + click + ref_s),
                    soft_clip(br + click + ref_s),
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
                        let (bl, br) = self.master.process_stereo(ml, mr);
                        return (soft_clip(bl + ref_s), soft_clip(br + ref_s));
                    }
                }
                let (l, r) = if self.loop_drums_only {
                    (0.0, 0.0)
                } else {
                    self.mixer.mix_raw_stereo_realtime(self.pos, self.bpm)
                };
                let step = self.drums.trigger_for_transport(self.pos, self.bpm);
                if self.drums.is_enabled() {
                    shared.drum_step.store(step as u8, Ordering::Relaxed);
                } else {
                    shared.drum_step.store(DRUM_STEP_NONE, Ordering::Relaxed);
                }
                let (dl, dr) = self.drums.next_stereo_sample();
                self.block_drum_peak = self.block_drum_peak.max(dl.abs().max(dr.abs()));
                let (bl, br) = self.master.process_stereo(l + dl + ml, r + dr + mr);
                let click = if self.click_enabled {
                    self.metronome.sample_at_frame(self.pos, self.bpm)
                } else {
                    0.0
                };
                self.pos += self.step;
                (
                    soft_clip(bl + click + ref_s),
                    soft_clip(br + click + ref_s),
                )
            }
            TransportMode::Overdubbing => {
                let (l, r) = self.mixer.mix_raw_stereo_realtime(self.pos, self.bpm);
                let step = self.drums.trigger_for_transport(self.pos, self.bpm);
                if self.drums.is_enabled() {
                    shared.drum_step.store(step as u8, Ordering::Relaxed);
                } else {
                    shared.drum_step.store(DRUM_STEP_NONE, Ordering::Relaxed);
                }
                let (dl, dr) = self.drums.next_stereo_sample();
                self.block_drum_peak = self.block_drum_peak.max(dl.abs().max(dr.abs()));
                let (bl, br) = self.master.process_stereo(l + dl + ml, r + dr + mr);
                let click = if self.click_enabled {
                    self.metronome.sample_at_frame(self.pos, self.bpm)
                } else {
                    0.0
                };
                self.pos += self.step;
                (
                    soft_clip(bl + click + ref_s),
                    soft_clip(br + click + ref_s),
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
    fn begin_block_meters(&mut self) {
        self.mixer.reset_block_peaks();
        self.block_drum_peak = 0.0;
        self.block_master_l = 0.0;
        self.block_master_r = 0.0;
    }

    #[inline]
    fn publish_block_meters(&mut self, shared: &OutputShared) {
        let count = self.mixer.collect_block_peaks(&mut self.meter_scratch);
        shared.publish_block_meters(
            &self.meter_scratch[..count],
            self.block_drum_peak,
            self.block_master_l,
            self.block_master_r,
        );
    }

    #[inline]
    fn next_output_frame(&mut self, shared: &OutputShared, out_muted: bool) -> (f32, f32) {
        let (l, r) = self.next_stereo_sample(shared);
        let target = if out_muted { 0.0 } else { 1.0 };
        self.master_mute_gain += (target - self.master_mute_gain) * self.master_mute_coeff;
        if self.master_mute_gain < 1e-6 && target == 0.0 {
            self.master_mute_gain = 0.0;
        }
        let ol = l * self.master_mute_gain;
        let or = r * self.master_mute_gain;
        self.block_master_l = self.block_master_l.max(ol.abs());
        self.block_master_r = self.block_master_r.max(or.abs());
        (ol, or)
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
    live_rx: Option<Consumer<f32>>,
    live_monitor_enabled: bool,
    live_fx_config: TrackFxConfig,
    master_config: MasterBusConfig,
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
        live_rx,
        live_monitor_enabled,
        live_fx_config,
        master_config,
    );

    let err_fn = |err| {
        eprintln!("WASAPI output stream error: {err}");
    };

    let stream = match sample_format {
        cpal::SampleFormat::F32 => device.build_output_stream(
            &config,
            move |data: &mut [f32], _| {
                pb.drain_commands(&mut cmd_rx, &mut reclaim_tx, &shared);
                pb.prepare_live_block();
                pb.begin_block_meters();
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
                pb.publish_block_meters(&shared);
                pb.publish_playhead(&shared);
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_output_stream(
            &config,
            move |data: &mut [i16], _| {
                pb.drain_commands(&mut cmd_rx, &mut reclaim_tx, &shared);
                pb.prepare_live_block();
                pb.begin_block_meters();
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
                pb.publish_block_meters(&shared);
                pb.publish_playhead(&shared);
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::U16 => device.build_output_stream(
            &config,
            move |data: &mut [u16], _| {
                pb.drain_commands(&mut cmd_rx, &mut reclaim_tx, &shared);
                pb.prepare_live_block();
                pb.begin_block_meters();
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
                pb.publish_block_meters(&shared);
                pb.publish_playhead(&shared);
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::I32 => device.build_output_stream(
            &config,
            move |data: &mut [i32], _| {
                pb.drain_commands(&mut cmd_rx, &mut reclaim_tx, &shared);
                pb.prepare_live_block();
                pb.begin_block_meters();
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
                pb.publish_block_meters(&shared);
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
    use crate::audio::drums::{DrumKit, DrumKitSamples, DrumPattern};
    use crate::audio::mixer::{MixClip, MixTrack};
    use crate::audio::resampler::InputChannelMode;

    #[test]
    fn metronome_is_silent_during_playback_and_audible_during_recording() {
        let input_shared = Arc::new(InputShared::new(InputChannelMode::Input1));
        let output_shared = OutputShared::new();
        let mut pat = DrumPattern::default();
        pat.enabled = false;
        let kit = DrumKitSamples::build(DrumKit::Rock);
        let mut pb = OutputPlaybackState::new(
            48_000,
            input_shared,
            true,
            120,
            pat,
            kit,
            None,
            false,
            TrackFxConfig::default(),
            MasterBusConfig::default(),
        );

        // Load a silent track so Playing stays active across beat 1
        pb.mixer.set_tracks(vec![MixTrack {
            id: 1,
            clips: vec![MixClip {
                start_frame: 0,
                trim_start: 0,
                trim_end: 48_000,
                fade_in_frames: 0,
                fade_out_frames: 0,
                samples_l: Arc::new(vec![0.0; 48_000]),
                samples_r: None,
            }],
            volume: 1.0,
            pan: 0.0,
            muted: false,
            solo: false,
            excluded_for_record: false,
            cur_gain_l: 0.0,
            cur_gain_r: 0.0,
            fx_config: TrackFxConfig::default(),
            fx: None,
            last_block_peak: 0.0,
        }]);

        // 1. Playing mode with click_enabled=false (default on Play start): silent
        pb.click_enabled = false;
        pb.mode = TransportMode::Playing;
        pb.pos = 0.0;
        let mut play_off_peak = 0.0f32;
        for _ in 0..2_000 {
            let (l, r) = pb.next_stereo_sample(&output_shared);
            play_off_peak = play_off_peak.max(l.abs()).max(r.abs());
        }
        assert!(
            play_off_peak < 1e-6,
            "metronome leaked while off during playback: peak={play_off_peak}"
        );

        // 2. Playing mode after user toggles Metro back ON: clearly audible
        pb.click_enabled = true;
        pb.pos = 0.0;
        let mut play_on_peak = 0.0f32;
        for _ in 0..2_000 {
            let (l, r) = pb.next_stereo_sample(&output_shared);
            play_on_peak = play_on_peak.max(l.abs()).max(r.abs());
        }
        assert!(
            play_on_peak > 0.2,
            "metronome should click when turned back on during playback: peak={play_on_peak}"
        );

        // 3. Overdubbing (Recording) mode: metronome audible on Beat 1
        pb.mode = TransportMode::Overdubbing;
        pb.pos = 0.0;
        let mut rec_peak = 0.0f32;
        for _ in 0..2_000 {
            let (l, r) = pb.next_stereo_sample(&output_shared);
            rec_peak = rec_peak.max(l.abs()).max(r.abs());
        }
        assert!(
            rec_peak > 0.2,
            "metronome should click during recording: peak={rec_peak}"
        );
    }
}
