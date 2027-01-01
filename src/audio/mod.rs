pub mod calibrate;
pub mod devices;
pub mod drums;
pub mod fx;
pub mod import;
pub mod master;
pub mod metronome;
pub mod mixer;
pub mod resampler;
pub mod tuner;

use std::collections::HashSet;
use std::sync::{atomic::Ordering, Arc};

use rtrb::{Consumer, Producer, RingBuffer};

use devices::{
    list_input_devices, list_output_devices, pick_preferred_input_index,
    pick_preferred_output_index, start_input_stream, start_output_stream, AudioDeviceInfo,
    InputShared, OutputCommand, OutputShared, ReclaimGarbage, TransportMode, DRUM_STEP_NONE,
};
use drums::{DrumKitSamples, DrumPattern, DrumVoice};
use fx::{TrackFxConfig, TrackFxProcessor};
use master::MasterBusConfig;
use mixer::MixTrack;
use resampler::{InputChannelMode, INTERNAL_SAMPLE_RATE};

/// Capacity of the lock-free recording ring buffer (~4 seconds at 48 kHz).
const RECORD_RING_CAPACITY: usize = 48_000 * 4;
const TUNER_RING_CAPACITY: usize = 16_384;
const LIVE_MONITOR_RING_CAPACITY: usize = 4_096;
const CMD_RING_CAPACITY: usize = 128;
const RECLAIM_RING_CAPACITY: usize = 64;

/// High-level Windows WASAPI audio engine owning separate input (Scarlett 2i2)
/// and output (PC speakers) streams, with multi-track overdubbing, metronome, count-in, and drums.
pub struct AudioEngine {
    input_devices: Vec<(AudioDeviceInfo, cpal::Device)>,
    output_devices: Vec<(AudioDeviceInfo, cpal::Device)>,

    selected_input: Option<usize>,
    selected_output: Option<usize>,
    channel_mode: InputChannelMode,
    click_enabled: bool,
    bpm: u16,
    drum_pattern: DrumPattern,
    drum_kit_samples: Arc<DrumKitSamples>,
    live_monitor_enabled: bool,
    live_fx: TrackFxConfig,
    master_config: MasterBusConfig,
    /// Track IDs that already have a pre-allocated `TrackFxProcessor` on the output thread.
    fx_allocated_tracks: HashSet<usize>,
    /// Live monitor consumer staged when input starts before output.
    pending_live_rx: Option<Consumer<f32>>,

    input_shared: Arc<InputShared>,
    output_shared: Arc<OutputShared>,

    _input_stream: Option<cpal::Stream>,
    _output_stream: Option<cpal::Stream>,

    record_rx: Option<Consumer<f32>>,
    tuner_rx: Option<Consumer<f32>>,
    cmd_tx: Option<Producer<OutputCommand>>,
    reclaim_rx: Option<Consumer<ReclaimGarbage>>,

    /// Leading samples to drop at the start of a newly recorded take to compensate
    /// for WASAPI output + input round-trip latency during overdubs / metronome / drum takes.
    record_skip_remaining: usize,

    pub input_rate: Option<u32>,
    pub output_rate: Option<u32>,
    pub last_error: Option<String>,
}

impl AudioEngine {
    pub fn new(click_enabled: bool, bpm: u16, drum_pattern: DrumPattern) -> Self {
        let kit_samples = DrumKitSamples::build(drum_pattern.kit);
        let mut engine = Self {
            input_devices: Vec::new(),
            output_devices: Vec::new(),
            selected_input: None,
            selected_output: None,
            channel_mode: InputChannelMode::Input1,
            click_enabled,
            bpm,
            drum_pattern,
            drum_kit_samples: kit_samples,
            live_monitor_enabled: false,
            live_fx: TrackFxConfig::default(),
            master_config: MasterBusConfig::default(),
            fx_allocated_tracks: HashSet::new(),
            pending_live_rx: None,
            input_shared: Arc::new(InputShared::new(InputChannelMode::Input1)),
            output_shared: Arc::new(OutputShared::new()),
            _input_stream: None,
            _output_stream: None,
            record_rx: None,
            tuner_rx: None,
            cmd_tx: None,
            reclaim_rx: None,
            record_skip_remaining: 0,
            input_rate: None,
            output_rate: None,
            last_error: None,
        };
        engine.refresh_devices();
        engine
    }

    /// Re-scan Windows WASAPI audio devices and connect preferred input & output streams.
    pub fn refresh_devices(&mut self) {
        self.stop_all();

        let prev_in_name = self
            .selected_input
            .and_then(|i| self.input_devices.get(i))
            .map(|(info, _)| info.name.clone());
        let prev_out_name = self
            .selected_output
            .and_then(|i| self.output_devices.get(i))
            .map(|(info, _)| info.name.clone());

        self.input_devices = list_input_devices();
        self.output_devices = list_output_devices();

        let in_infos: Vec<AudioDeviceInfo> =
            self.input_devices.iter().map(|(i, _)| i.clone()).collect();
        let out_infos: Vec<AudioDeviceInfo> =
            self.output_devices.iter().map(|(i, _)| i.clone()).collect();

        self.selected_input = prev_in_name
            .and_then(|name| in_infos.iter().position(|d| d.name == name))
            .or_else(|| pick_preferred_input_index(&in_infos));

        self.selected_output = prev_out_name
            .and_then(|name| out_infos.iter().position(|d| d.name == name))
            .or_else(|| pick_preferred_output_index(&out_infos));

        self.last_error = None;
        self.rebuild_input_stream();
        self.rebuild_output_stream();
    }

    pub fn input_device_infos(&self) -> Vec<AudioDeviceInfo> {
        self.input_devices.iter().map(|(i, _)| i.clone()).collect()
    }

    pub fn output_device_infos(&self) -> Vec<AudioDeviceInfo> {
        self.output_devices.iter().map(|(i, _)| i.clone()).collect()
    }

    pub fn selected_input_index(&self) -> Option<usize> {
        self.selected_input
    }

    pub fn selected_output_index(&self) -> Option<usize> {
        self.selected_output
    }

    pub fn select_input(&mut self, index: usize) {
        if index < self.input_devices.len() && self.selected_input != Some(index) {
            self.stop_all();
            self.selected_input = Some(index);
            self.last_error = None;
            self.rebuild_input_stream();
        }
    }

    pub fn select_output(&mut self, index: usize) {
        if index < self.output_devices.len() && self.selected_output != Some(index) {
            self.stop_all();
            self.selected_output = Some(index);
            self.last_error = None;
            self.rebuild_output_stream();
            if self._input_stream.is_some() {
                self.rebuild_input_stream();
            }
        }
    }

    pub fn channel_mode(&self) -> InputChannelMode {
        self.channel_mode
    }

    pub fn set_channel_mode(&mut self, mode: InputChannelMode) {
        self.channel_mode = mode;
        self.input_shared
            .channel_mode
            .store(mode.to_u8(), Ordering::Relaxed);
    }

    pub fn is_input_muted(&self) -> bool {
        self.input_shared.input_muted.load(Ordering::Relaxed)
    }

    pub fn set_input_muted(&self, muted: bool) {
        self.input_shared
            .input_muted
            .store(muted, Ordering::Relaxed);
    }

    pub fn is_output_muted(&self) -> bool {
        self.output_shared.output_muted.load(Ordering::Relaxed)
    }

    pub fn set_output_muted(&self, muted: bool) {
        self.output_shared
            .output_muted
            .store(muted, Ordering::Relaxed);
    }

    pub fn set_metronome(&mut self, enabled: bool, bpm: u16) {
        self.click_enabled = enabled;
        self.bpm = bpm.clamp(40, 240);
        self.send_output_cmd(OutputCommand::SetMetronome {
            enabled: self.click_enabled,
            bpm: self.bpm,
        });
    }

    /// Push updated drum pattern (and re-synthesized kit samples if the kit changed) to the audio thread.
    pub fn set_drums(&mut self, pattern: DrumPattern) {
        let new_kit = if pattern.kit != self.drum_kit_samples.kit {
            let built = DrumKitSamples::build(pattern.kit);
            self.drum_kit_samples = Arc::clone(&built);
            Some(built)
        } else {
            None
        };
        self.drum_pattern = pattern.clone();
        self.send_output_cmd(OutputCommand::SetDrums {
            pattern: Box::new(pattern),
            kit_samples: new_kit,
        });
    }

    /// Immediately sound a drum pad (for clicking tap pads or pressing keys 1..=6).
    pub fn trigger_drum_pad(&mut self, voice: DrumVoice, gain: f32) {
        self.send_output_cmd(OutputCommand::TriggerDrumPad {
            voice,
            gain: gain.clamp(0.1, 1.4),
        });
    }

    /// Play a gentle plucked reference note through PC speakers (for tuning by ear).
    pub fn play_reference_tone(&mut self, freq_hz: f32) {
        self.send_output_cmd(OutputCommand::PlayRefTone(freq_hz));
    }

    /// Configure A-B section looping on the WASAPI output thread.
    pub fn set_loop(&mut self, enabled: bool, start_frame: usize, end_frame: usize) {
        self.send_output_cmd(OutputCommand::SetLoop {
            enabled,
            start_frame,
            end_frame,
        });
    }

    /// Enable or disable pushing live 48 kHz guitar samples into the tuner ring buffer.
    pub fn set_tuner_enabled(&mut self, enabled: bool) {
        self.input_shared
            .tuner_enabled
            .store(enabled, Ordering::Relaxed);
        if !enabled {
            if let Some(rx) = &mut self.tuner_rx {
                while rx.pop().is_ok() {}
            }
        }
    }

    /// Drain live 48 kHz mono guitar samples for pitch detection in the Tuner popup.
    pub fn drain_tuner_samples(&mut self, out: &mut Vec<f32>) {
        if let Some(rx) = &mut self.tuner_rx {
            while let Ok(s) = rx.pop() {
                out.push(s);
            }
        }
    }

    /// Current playing drum step (`0..32`), or `None` when stopped/idle.
    pub fn active_drum_step(&self) -> Option<usize> {
        let s = self.output_shared.drum_step.load(Ordering::Relaxed);
        if s == DRUM_STEP_NONE {
            None
        } else {
            Some(s as usize)
        }
    }

    pub fn is_recording(&self) -> bool {
        self.input_shared.is_recording.load(Ordering::Acquire)
    }

    pub fn is_counting_in(&self) -> bool {
        self.output_shared.transport_mode() == TransportMode::CountIn
    }

    pub fn is_calibrating(&self) -> bool {
        self.output_shared.transport_mode() == TransportMode::Calibrating
    }

    /// Returns `Some(1..=4)` while the 4-beat count-in is running, or `None` otherwise.
    pub fn countin_beat(&self) -> Option<u8> {
        if !self.is_counting_in() {
            return None;
        }
        let b = self.output_shared.countin_beat.load(Ordering::Relaxed);
        if (1..=4).contains(&b) {
            Some(b)
        } else {
            None
        }
    }

    pub fn is_playing(&self) -> bool {
        self.output_shared.transport_mode() == TransportMode::Playing
    }

    pub fn is_active(&self) -> bool {
        self.is_recording() || self.is_counting_in() || self.is_calibrating() || self.is_playing()
    }

    pub fn playhead_frames(&self) -> usize {
        self.output_shared.playhead_frames.load(Ordering::Relaxed) as usize
    }

    /// Take peak input level (0.0..=1.0+) and clipping flag since last UI frame,
    /// and free any replaced audio buffers returned lock-free from the WASAPI callback thread.
    pub fn poll_input_meter(&mut self) -> (f32, bool) {
        if let Some(rx) = &mut self.reclaim_rx {
            while let Ok(garbage) = rx.pop() {
                drop(garbage);
            }
        }
        self.input_shared.take_peak()
    }

    /// Drain newly recorded 48 kHz mono samples from the lock-free ring buffer,
    /// discarding the configured WASAPI latency sync offset at the start of the take.
    pub fn drain_recorded_samples(&mut self, out: &mut Vec<f32>) {
        if let Some(rx) = &mut self.record_rx {
            while let Ok(s) = rx.pop() {
                if self.record_skip_remaining > 0 {
                    self.record_skip_remaining -= 1;
                } else {
                    out.push(s);
                }
            }
        }
    }

    /// Upload the full multi-track mix snapshot to the output thread, pre-allocating
    /// per-track FX processors on the UI thread for any active pedalboards.
    pub fn load_mix(&mut self, mut tracks: Vec<MixTrack>) {
        let sr = self.output_rate.unwrap_or(INTERNAL_SAMPLE_RATE);
        let live_ids: HashSet<usize> = tracks.iter().map(|t| t.id).collect();
        self.fx_allocated_tracks.retain(|id| live_ids.contains(id));

        for t in &mut tracks {
            if t.fx_config.is_active() && !self.fx_allocated_tracks.contains(&t.id) {
                t.fx = Some(Box::new(TrackFxProcessor::new(sr, t.fx_config)));
                self.fx_allocated_tracks.insert(t.id);
            }
        }
        self.send_output_cmd(OutputCommand::LoadMix(tracks));
    }

    /// Live-update a single track's pedalboard config (allocating its DSP buffers once on the UI thread).
    pub fn update_track_fx(&mut self, id: usize, fx: TrackFxConfig) {
        let new_processor = if fx.is_active() && !self.fx_allocated_tracks.contains(&id) {
            let sr = self.output_rate.unwrap_or(INTERNAL_SAMPLE_RATE);
            self.fx_allocated_tracks.insert(id);
            Some(Box::new(TrackFxProcessor::new(sr, fx)))
        } else {
            None
        };
        self.send_output_cmd(OutputCommand::UpdateTrackFx {
            id,
            fx,
            new_processor,
        });
    }

    pub fn is_live_monitor_enabled(&self) -> bool {
        self.live_monitor_enabled
    }

    /// Toggle real-time Live FX guitar monitoring through PC speakers / headphones.
    pub fn set_live_monitor(&mut self, enabled: bool, fx: TrackFxConfig) {
        self.live_monitor_enabled = enabled;
        self.live_fx = fx;
        self.input_shared
            .live_monitor_enabled
            .store(enabled, Ordering::Relaxed);
        self.send_output_cmd(OutputCommand::SetLiveMonitor { enabled, fx });
    }

    /// Update the active Live FX pedalboard config without changing on/off state.
    pub fn set_live_fx(&mut self, fx: TrackFxConfig) {
        self.live_fx = fx;
        if self.live_monitor_enabled {
            self.send_output_cmd(OutputCommand::SetLiveMonitor { enabled: true, fx });
        }
    }

    /// Update the Master Bus (Polish/Glue mode, Master Volume, Mono Check) on the output thread.
    pub fn set_master(&mut self, cfg: MasterBusConfig) {
        self.master_config = cfg;
        self.send_output_cmd(OutputCommand::SetMaster(cfg));
    }

    /// Poll per-track, drum machine, and stereo Master L/R VU meter peaks lock-free (~60 fps).
    pub fn poll_mixer_meters(&self) -> (Vec<(usize, f32)>, f32, f32, f32) {
        self.output_shared.take_mixer_meters()
    }

    /// Live-update a single track's volume, stereo pan, mute, or solo without reloading sample buffers.
    pub fn update_track_mix(
        &mut self,
        id: usize,
        volume: f32,
        pan: f32,
        muted: bool,
        solo: bool,
    ) {
        self.send_output_cmd(OutputCommand::UpdateTrack {
            id,
            volume,
            pan,
            muted,
            solo,
        });
    }

    pub fn seek_playback(&mut self, frame: usize) {
        self.output_shared
            .playhead_frames
            .store(frame as u64, Ordering::Relaxed);
        self.send_output_cmd(OutputCommand::Seek(frame));
    }

    pub fn start_playback(&mut self) -> Result<(), String> {
        if self._output_stream.is_none() {
            return Err("No speakers output device is available.".into());
        }
        self.input_shared.is_recording.store(false, Ordering::Release);
        self.output_shared.countin_beat.store(0, Ordering::Relaxed);
        self.output_shared
            .mode
            .store(TransportMode::Playing as u8, Ordering::Relaxed);
        self.send_output_cmd(OutputCommand::Play);
        Ok(())
    }

    /// Start simultaneous recording on `target_track_id` (optionally preceded by a sample-accurate
    /// 4-beat count-in) while playing back all other audible tracks + live drums + metronome.
    pub fn start_overdub(
        &mut self,
        start_frame: usize,
        exclude_track_id: Option<usize>,
        sync_offset_ms: u32,
        apply_sync_offset: bool,
        count_in: bool,
    ) -> Result<(), String> {
        if self._input_stream.is_none() {
            return Err(
                "No guitar input device is connected. Plug in your Focusrite and click Refresh!"
                    .into(),
            );
        }

        self.input_shared.is_recording.store(false, Ordering::Release);
        if let Some(rx) = &mut self.record_rx {
            while rx.pop().is_ok() {}
        }

        self.record_skip_remaining = if apply_sync_offset {
            ((sync_offset_ms as u64 * INTERNAL_SAMPLE_RATE as u64) / 1000) as usize
        } else {
            0
        };

        if self._output_stream.is_some() {
            self.output_shared
                .playhead_frames
                .store(start_frame as u64, Ordering::Relaxed);
            if count_in {
                self.output_shared.countin_beat.store(1, Ordering::Relaxed);
                self.output_shared
                    .mode
                    .store(TransportMode::CountIn as u8, Ordering::Relaxed);
            } else {
                self.output_shared.countin_beat.store(0, Ordering::Relaxed);
                self.output_shared
                    .mode
                    .store(TransportMode::Overdubbing as u8, Ordering::Relaxed);
            }
            self.send_output_cmd(OutputCommand::StartOverdub {
                start_frame,
                exclude_track_id,
                count_in,
            });
        } else {
            self.input_shared.is_recording.store(true, Ordering::Release);
        }

        Ok(())
    }

    /// Start the 3-second Auto-Sync latency calibration test (emits 3 clicks while capturing input).
    pub fn start_calibration(&mut self) -> Result<(), String> {
        if self._input_stream.is_none() {
            return Err("Connect your guitar input first before calibrating.".into());
        }
        if self._output_stream.is_none() {
            return Err("No speaker output device is available for calibration.".into());
        }
        self.stop_all();
        if let Some(rx) = &mut self.record_rx {
            while rx.pop().is_ok() {}
        }
        self.record_skip_remaining = 0;
        self.output_shared
            .mode
            .store(TransportMode::Calibrating as u8, Ordering::Relaxed);
        self.send_output_cmd(OutputCommand::StartCalibration);
        Ok(())
    }

    pub fn stop_all(&mut self) {
        self.input_shared.is_recording.store(false, Ordering::Release);
        self.output_shared.countin_beat.store(0, Ordering::Relaxed);
        self.output_shared
            .drum_step
            .store(DRUM_STEP_NONE, Ordering::Relaxed);
        self.output_shared
            .mode
            .store(TransportMode::Stopped as u8, Ordering::Relaxed);
        self.send_output_cmd(OutputCommand::Stop);
    }

    fn send_output_cmd(&mut self, cmd: OutputCommand) {
        if let Some(tx) = &mut self.cmd_tx {
            let _ = tx.push(cmd);
        }
    }

    fn rebuild_input_stream(&mut self) {
        self._input_stream = None;
        self.record_rx = None;
        self.tuner_rx = None;
        self.input_rate = None;

        let Some(idx) = self.selected_input else {
            self.last_error = Some("No audio input devices found.".into());
            return;
        };
        let Some((_, dev)) = self.input_devices.get(idx) else {
            return;
        };

        let (tx, rx) = RingBuffer::new(RECORD_RING_CAPACITY);
        let (tuner_tx, tuner_rx) = RingBuffer::new(TUNER_RING_CAPACITY);
        let (live_tx, live_rx) = RingBuffer::new(LIVE_MONITOR_RING_CAPACITY);
        match start_input_stream(
            dev,
            Arc::clone(&self.input_shared),
            tx,
            tuner_tx,
            live_tx,
        ) {
            Ok((stream, rate, _ch)) => {
                self._input_stream = Some(stream);
                self.record_rx = Some(rx);
                self.tuner_rx = Some(tuner_rx);
                self.input_rate = Some(rate);
                if self.cmd_tx.is_some() {
                    self.send_output_cmd(OutputCommand::AttachLiveInput(live_rx));
                } else {
                    self.pending_live_rx = Some(live_rx);
                }
            }
            Err(e) => {
                self.last_error = Some(e);
            }
        }
    }

    fn rebuild_output_stream(&mut self) {
        self._output_stream = None;
        self.cmd_tx = None;
        self.reclaim_rx = None;
        self.output_rate = None;
        self.fx_allocated_tracks.clear();

        let Some(idx) = self.selected_output else {
            if self.last_error.is_none() {
                self.last_error = Some("No speaker output devices found.".into());
            }
            return;
        };
        let Some((_, dev)) = self.output_devices.get(idx) else {
            return;
        };

        let (tx, rx) = RingBuffer::new(CMD_RING_CAPACITY);
        let (reclaim_tx, reclaim_rx) = RingBuffer::new(RECLAIM_RING_CAPACITY);
        let live_rx = self.pending_live_rx.take();
        match start_output_stream(
            dev,
            Arc::clone(&self.output_shared),
            Arc::clone(&self.input_shared),
            rx,
            reclaim_tx,
            self.click_enabled,
            self.bpm,
            self.drum_pattern.clone(),
            Arc::clone(&self.drum_kit_samples),
            live_rx,
            self.live_monitor_enabled,
            self.live_fx,
            self.master_config,
        ) {
            Ok((stream, rate, _ch)) => {
                self._output_stream = Some(stream);
                self.cmd_tx = Some(tx);
                self.reclaim_rx = Some(reclaim_rx);
                self.output_rate = Some(rate);
            }
            Err(e) => {
                self.last_error = Some(e);
            }
        }
    }
}
