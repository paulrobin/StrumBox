mod bottom_bar;
mod clip_paint;
mod context_menus;
mod drag;
pub mod drums;
pub mod meter;
mod mixer_desk;
mod modals;
pub mod pedalboard;
mod ruler;
pub mod theme;
mod title_bar;
mod top_bar;
mod track_actions;
mod track_card;
mod transport;
pub mod tuner;
pub mod waveform;
mod workers;
mod workspace;

use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use eframe::egui;

use crate::audio::calibrate;
use crate::audio::drums::{render_pattern_to_stereo, DrumVoice};
use crate::audio::metronome::Metronome;
use crate::audio::resampler::INTERNAL_SAMPLE_RATE;
use crate::audio::AudioEngine;
use crate::project::Project;
use crate::storage::load_project_sb;
use crate::updater::{self, UpdateInfo};

use drag::ClipDragState;
use drums::DrumDrawerState;
use meter::LevelMeterState;
use mixer_desk::MixerDeskState;
use tuner::TunerUiState;
use workers::{PendingAction, WorkerJob};

pub(super) const TRACK_STRIP_WIDTH: f32 = 18.0;
pub(super) const TRACK_HEADER_WIDTH: f32 = 290.0;
pub(super) const TRACK_ROW_HEIGHT: f32 = 104.0;

pub struct StrumBoxApp {
    audio: AudioEngine,
    project: Project,
    meter: LevelMeterState,
    incoming_scratch: Vec<f32>,
    tuner_scratch: Vec<f32>,
    status_notice: Option<String>,
    mix_dirty: bool,
    show_sync_window: bool,
    /// Active 3-second Auto-Sync latency calibration capture state.
    calibrating: bool,
    calib_samples: Vec<f32>,
    calib_feedback: Option<(bool, String)>,
    /// Pop-up dialog to add a Song Section Marker at a chosen bar (`Some(bar)` when open).
    marker_dialog_bar: Option<usize>,
    marker_custom_label: String,
    /// Frame where the current recording take began (used to rewind nicely on Stop).
    record_start_frame: usize,
    /// True once a recording take has actually started (past any count-in).
    recording_in_progress: bool,
    /// Playback-scoped metronome toggle (auto-OFF when Play starts; user can toggle back ON live).
    playback_metro_on: bool,
    /// Active background file operation (Import / Save / Open / Export).
    worker: Option<WorkerJob>,
    /// Confirmation modal shown when clicking New or Open with unsaved changes.
    pending_confirm: Option<PendingAction>,
    /// Active clip move / crop / fade drag gesture, if the mouse is dragging a clip right now.
    clip_drag: Option<ClipDragState>,
    /// Active vertical track reorder drag (`from_idx` -> live `target_idx`).
    track_drag: Option<(usize, usize)>,
    /// Collapsible bottom Drum Machine drawer state.
    show_drums_drawer: bool,
    drum_drawer: DrumDrawerState,
    /// Collapsible bottom Guitar Pedalboard drawer (`Some(track_id)` when open).
    fx_drawer_track_id: Option<usize>,
    /// Collapsible bottom Mixing Desk drawer state (per-track faders, VU meters, Master Polish).
    show_mixer_drawer: bool,
    mixer_desk: MixerDeskState,
    /// Floating Guitar Tuner popup state.
    tuner: TunerUiState,
    /// Horizontal timeline zoom multiplier (`0.25` = zoomed out 4x, `1.0` = fit, up to `8.0`).
    timeline_zoom: f32,
    /// Synced horizontal scroll offset between the pinned bar ruler and the scrollable track lanes.
    timeline_scroll_x: f32,
    /// Cached screen Y of Track 0's lane top edge (for dragging clips vertically between tracks).
    first_lane_top_y: Option<f32>,
    /// True when Dark Mode studio theme is active.
    dark_mode: bool,
    /// Non-blocking boot-up check for a newer GitHub Release.
    update_check_rx: Option<Receiver<Option<UpdateInfo>>>,
    /// Newer release ready to install via the in-app Upgrade button.
    available_update: Option<UpdateInfo>,
    /// Active background download + in-place upgrade receiver.
    upgrade_rx: Option<Receiver<Result<(), String>>>,
    /// Last viewport window title sent to Windows so we only send updates when it changes.
    last_window_title: String,
}

impl StrumBoxApp {
    pub fn new(cc: &eframe::CreationContext<'_>, startup_file: Option<PathBuf>) -> Self {
        theme::apply_theme(&cc.egui_ctx, true);
        let mut project = Project::new();
        let mut status_notice = None;
        let mut drum_drawer = DrumDrawerState::new();

        if let Some(path) = startup_file {
            if path.is_file() {
                match load_project_sb(&path) {
                    Ok(loaded) => {
                        let count = loaded.tracks.len();
                        let name = loaded.name.clone();
                        project = loaded;
                        drum_drawer.preset_label = "Saved Beat".to_string();
                        status_notice = Some(format!("Opened \"{name}.sb\" ({count} tracks)!"));
                    }
                    Err(err) => {
                        status_notice = Some(format!("Could not open song: {err}"));
                    }
                }
            }
        }

        let mut audio = AudioEngine::new(project.click_enabled, project.bpm, project.drums.clone());
        audio.set_master(project.master);
        audio.load_mix(project.build_mix_snapshot());
        let (ls, le) = project.loop_frame_range();
        audio.set_loop(project.loop_enabled, ls, le);

        Self {
            audio,
            project,
            meter: LevelMeterState::new(),
            incoming_scratch: Vec::with_capacity(4096),
            tuner_scratch: Vec::with_capacity(4096),
            status_notice,
            mix_dirty: false,
            show_sync_window: false,
            calibrating: false,
            calib_samples: Vec::new(),
            calib_feedback: None,
            marker_dialog_bar: None,
            marker_custom_label: String::new(),
            record_start_frame: 0,
            recording_in_progress: false,
            playback_metro_on: false,
            worker: None,
            pending_confirm: None,
            clip_drag: None,
            track_drag: None,
            show_drums_drawer: false,
            drum_drawer,
            fx_drawer_track_id: None,
            show_mixer_drawer: false,
            mixer_desk: MixerDeskState::new(),
            tuner: TunerUiState::new(),
            timeline_zoom: 1.0,
            timeline_scroll_x: 0.0,
            first_lane_top_y: None,
            dark_mode: true,
            update_check_rx: Some(updater::spawn_update_check()),
            available_update: None,
            upgrade_rx: None,
            last_window_title: String::new(),
        }
    }

    pub(super) fn is_worker_busy(&self) -> bool {
        self.worker.is_some()
    }

    pub(super) fn format_time(frames: usize) -> String {
        let secs = frames as f64 / INTERNAL_SAMPLE_RATE as f64;
        let mins = (secs / 60.0).floor() as u32;
        let rem = secs - (mins as f64 * 60.0);
        format!("{mins:02}:{rem:04.1}")
    }

    pub(super) fn format_bar_beat(&self, frames: usize) -> String {
        let secs = frames as f64 / INTERNAL_SAMPLE_RATE as f64;
        let total_beats = secs * (self.project.bpm as f64 / 60.0);
        let bar = (total_beats / 4.0).floor() as u32 + 1;
        let beat = (total_beats.floor() as u32 % 4) + 1;
        format!("Bar {bar}.{beat}")
    }

    pub(super) fn format_pan(pan: f32) -> String {
        if pan.abs() < 0.03 {
            "C".to_string()
        } else if pan < 0.0 {
            format!("L{}", (pan.abs() * 100.0).round() as i32)
        } else {
            format!("R{}", (pan * 100.0).round() as i32)
        }
    }

    pub(super) fn snap_frame(frame: usize, bpm: u16, subdivisions_per_beat: f64) -> usize {
        let grid = (Metronome::frames_per_beat(bpm) / subdivisions_per_beat.max(1.0)).max(1.0);
        ((frame as f64 / grid).round() * grid).max(0.0) as usize
    }

    pub(super) fn sync_mix_to_audio(&mut self) {
        self.audio.load_mix(self.project.build_mix_snapshot());
        self.sync_loop_to_audio();
        self.mix_dirty = false;
    }

    pub(super) fn sync_metronome_to_audio(&mut self) {
        let enabled = if self.audio.is_playing() {
            self.playback_metro_on
        } else {
            self.project.click_enabled
        };
        self.audio.set_metronome(enabled, self.project.bpm);
        self.sync_loop_to_audio();
    }

    pub(super) fn sync_loop_to_audio(&mut self) {
        let (ls, le) = self.project.loop_frame_range();
        self.audio.set_loop(self.project.loop_enabled, ls, le);
    }

    pub(super) fn sync_drums_to_audio(&mut self) {
        self.audio.set_drums(self.project.drums.clone());
    }

    pub(super) fn sync_master_to_audio(&mut self) {
        self.audio.set_master(self.project.master);
    }

    pub(super) fn sync_live_fx_to_audio(&mut self) {
        let fx = self
            .fx_drawer_track_id
            .and_then(|tid| self.project.tracks.iter().find(|t| t.id == tid))
            .map(|t| t.fx)
            .unwrap_or_else(|| self.project.active_track().fx);
        self.audio.set_live_fx(fx);
    }

    pub(super) fn toggle_fx_drawer_for_track(&mut self, track_id: usize) {
        if self.fx_drawer_track_id == Some(track_id) {
            self.fx_drawer_track_id = None;
        } else {
            self.show_drums_drawer = false;
            self.show_mixer_drawer = false;
            self.fx_drawer_track_id = Some(track_id);
            self.sync_live_fx_to_audio();
        }
    }

    fn bounce_drums_to_timeline(&mut self, bars: u8) {
        self.stop_all();
        let frames_per_bar = (Metronome::frames_per_beat(self.project.bpm) * 4.0).round() as usize;
        let total_frames = (frames_per_bar * bars.max(1) as usize).max(1);
        let (left, right) =
            render_pattern_to_stereo(&self.project.drums, self.project.bpm, total_frames);
        let track_name = format!(
            "Drums ({} · {} bars)",
            self.project.drums.kit.label(),
            bars
        );
        self.project
            .add_drum_audio_track(track_name.clone(), left, right);
        self.project.drums.enabled = false;
        self.sync_drums_to_audio();
        self.mix_dirty = true;
        self.sync_mix_to_audio();
        self.status_notice = Some(format!(
            "Added \"{track_name}\" to timeline (live drum loop switched OFF so it won't double up)!"
        ));
    }

    pub(super) fn current_playhead(&self) -> usize {
        if self.audio.is_recording() && !self.calibrating {
            self.project.active_recording_playhead()
        } else {
            self.audio.playhead_frames()
        }
    }

    fn update_window_title(&mut self, ctx: &egui::Context) {
        let file_label = self
            .project
            .current_file
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("{}.sb (Unsaved)", self.project.name));
        let star = if self.project.dirty && self.project.current_file.is_some() {
            " *"
        } else {
            ""
        };
        let title = format!("StrumBox — {file_label}{star}");
        if title != self.last_window_title {
            self.last_window_title = title.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
    }
}

impl eframe::App for StrumBoxApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        title_bar::handle_window_frame(ctx);

        // 1. Poll background file operations, update checker, active clip drag, & sync window title
        self.poll_worker();
        self.poll_updater(ctx);
        self.update_clip_drag(ctx);
        self.update_window_title(ctx);

        // 2. Poll live guitar meter, mixer VU meters, tuner pitch stream, calibration, & recorded audio samples
        let (peak, clipped) = self.audio.poll_input_meter();
        self.meter.update(peak, clipped);
        if self.show_mixer_drawer {
            let (t_peaks, d_peak, ml, mr) = self.audio.poll_mixer_meters();
            self.mixer_desk.update_meters(&t_peaks, d_peak, ml, mr);
        }

        self.audio.set_tuner_enabled(self.tuner.open);
        if self.tuner.open {
            self.tuner_scratch.clear();
            self.audio.drain_tuner_samples(&mut self.tuner_scratch);
            if !self.tuner_scratch.is_empty() {
                self.tuner.push_samples(&self.tuner_scratch);
            }
        }

        if self.calibrating {
            self.incoming_scratch.clear();
            self.audio
                .drain_recorded_samples(&mut self.incoming_scratch);
            if !self.incoming_scratch.is_empty() {
                self.calib_samples.extend_from_slice(&self.incoming_scratch);
            }
            if !self.audio.is_calibrating() {
                self.incoming_scratch.clear();
                self.audio
                    .drain_recorded_samples(&mut self.incoming_scratch);
                self.calib_samples.extend_from_slice(&self.incoming_scratch);
                self.calibrating = false;

                match calibrate::detect_roundtrip_latency_ms(&self.calib_samples) {
                    Ok(res) => {
                        self.project.sync_offset_ms = res.latency_ms;
                        self.project.dirty = true;
                        let msg = format!(
                            "Measured {} ms ({}/3 clicks matched, ±{} ms) — Sync updated!",
                            res.latency_ms, res.pings_detected, res.spread_ms
                        );
                        self.calib_feedback = Some((true, msg.clone()));
                        self.status_notice = Some(msg);
                    }
                    Err(err) => {
                        self.calib_feedback = Some((false, err));
                    }
                }
                self.calib_samples.clear();
            }
        } else if self.audio.is_recording() {
            if !self.recording_in_progress {
                self.recording_in_progress = true;
                let name = self.project.active_track().name.clone();
                self.status_notice = Some(format!("Recording \"{name}\"..."));
            }
            self.incoming_scratch.clear();
            self.audio
                .drain_recorded_samples(&mut self.incoming_scratch);
            if !self.incoming_scratch.is_empty() {
                self.project
                    .append_recording_samples(&self.incoming_scratch);
                self.project.dirty = true;
                self.mix_dirty = true;
            }
        }

        // 3. Ctrl + Mouse Wheel timeline zoom at exact 5% intervals (25%..800%)
        // Plain mouse wheel is left untouched so vertical track scrolling works smoothly!
        let popup_open = self.show_sync_window
            || self.marker_dialog_bar.is_some()
            || self.pending_confirm.is_some()
            || self.tuner.open;

        let mut wheel_dir = 0.0_f32;
        if !popup_open && self.clip_drag.is_none() {
            ctx.input_mut(|i| {
                let ctrl = i.modifiers.ctrl || i.modifiers.command;
                let z = i.zoom_delta();
                if (z - 1.0).abs() > 1e-3 {
                    wheel_dir = if z > 1.0 { 1.0 } else { -1.0 };
                    i.raw_scroll_delta.y = 0.0;
                    i.smooth_scroll_delta.y = 0.0;
                } else if ctrl && i.raw_scroll_delta.y.abs() > 0.5 {
                    wheel_dir = if i.raw_scroll_delta.y > 0.0 { 1.0 } else { -1.0 };
                    i.raw_scroll_delta.y = 0.0;
                    i.smooth_scroll_delta.y = 0.0;
                }
            });
        }
        if wheel_dir != 0.0 {
            self.timeline_zoom = (((self.timeline_zoom + wheel_dir * 0.05) * 20.0).round() / 20.0)
                .clamp(0.25, 8.0);
        }

        // 4. Keyboard shortcuts (ignored while typing inside a track name box)
        if !ctx.wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && self.audio.is_counting_in() {
                self.stop_all();
            }
            if self.show_drums_drawer && self.pending_confirm.is_none() {
                let pad_keys = [
                    (egui::Key::Num1, DrumVoice::Crash),
                    (egui::Key::Num2, DrumVoice::OpenHat),
                    (egui::Key::Num3, DrumVoice::ClosedHat),
                    (egui::Key::Num4, DrumVoice::Tom),
                    (egui::Key::Num5, DrumVoice::Snare),
                    (egui::Key::Num6, DrumVoice::Kick),
                ];
                for (key, voice) in pad_keys {
                    if ctx.input(|i| i.key_pressed(key)) {
                        self.drum_drawer.flash_pad(voice);
                        self.audio
                            .trigger_drum_pad(voice, self.project.drums.volume.max(0.55));
                    }
                }
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Space)) && self.pending_confirm.is_none() {
                if self.audio.is_active() {
                    self.stop_all();
                } else {
                    self.start_playback();
                }
            }
            let busy_rec = self.audio.is_recording() || self.audio.is_counting_in();
            if !busy_rec && !self.is_worker_busy() && self.pending_confirm.is_none() {
                let frames_per_bar =
                    (Metronome::frames_per_beat(self.project.bpm) * 4.0).round() as usize;
                let total_frames = self.project.total_frames();

                if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                    self.audio.seek_playback(0);
                } else if ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                    let cur = self.audio.playhead_frames();
                    self.audio.seek_playback(cur.saturating_sub(frames_per_bar));
                } else if ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                    let cur = self.audio.playhead_frames();
                    let next = cur.saturating_add(frames_per_bar);
                    let target = if total_frames > 0 {
                        next.min(total_frames)
                    } else {
                        next
                    };
                    self.audio.seek_playback(target);
                }

                if ctx.input(|i| !i.modifiers.command && i.key_pressed(egui::Key::S)) {
                    self.trigger_split_at_playhead();
                }
                if ctx.input(|i| {
                    i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace)
                }) {
                    if let Some((tid, cid)) = self.project.selected_clip {
                        self.stop_all();
                        if let Some(msg) = self.project.delete_clip(tid, cid) {
                            self.mix_dirty = true;
                            self.sync_mix_to_audio();
                            self.status_notice = Some(msg);
                        }
                    }
                }

                if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Z))
                    && self.project.can_undo()
                {
                    self.trigger_undo();
                }
                if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) {
                    let save_as = ctx.input(|i| i.modifiers.shift);
                    self.save_song(save_as, None);
                }
                if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::O)) {
                    self.request_open_song();
                }
            }
        }

        // 5. Top Gear Bar + Transport & Metronome Bar
        egui::TopBottomPanel::top("gear_and_transport")
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(theme::canvas_bg()))
            .show(ctx, |ui| {
                self.show_top_gear_bar(ui);
                self.show_transport_bar(ui);
            });

        // 6. Collapsible Bottom Drum Machine Drawer
        if self.show_drums_drawer {
            let active_step = self.audio.active_drum_step();
            let is_playing = self.audio.is_playing();
            let busy =
                self.audio.is_recording() || self.audio.is_counting_in() || self.is_worker_busy();
            let mut drum_action = drums::DrumDrawerAction::default();

            egui::TopBottomPanel::bottom("drum_machine_drawer")
                .frame(
                    egui::Frame::new()
                        .fill(theme::canvas_bg())
                        .inner_margin(egui::Margin {
                            left: 18,
                            right: 18,
                            top: 4,
                            bottom: 12,
                        }),
                )
                .show(ctx, |ui| {
                    drum_action = self.drum_drawer.show(
                        ui,
                        &mut self.project.drums,
                        active_step,
                        is_playing,
                        busy,
                    );
                });

            if drum_action.pattern_changed {
                self.project.dirty = true;
                self.sync_drums_to_audio();
            }
            if let Some(voice) = drum_action.triggered_pad {
                self.audio
                    .trigger_drum_pad(voice, self.project.drums.volume.max(0.55));
            }
            if drum_action.toggle_play {
                if self.audio.is_playing() {
                    self.stop_all();
                } else {
                    self.start_playback();
                }
            }
            if let Some(bars) = drum_action.bounce_bars {
                self.bounce_drums_to_timeline(bars);
            }
            if drum_action.close_requested {
                self.show_drums_drawer = false;
            }
            if let Some(msg) = drum_action.status_message {
                self.status_notice = Some(msg);
            }
        }

        // 6b. Collapsible Bottom Guitar Pedalboard (FX) Drawer
        if let Some(fx_tid) = self.fx_drawer_track_id {
            if let Some(t_idx) = self.project.tracks.iter().position(|t| t.id == fx_tid) {
                let live_on = self.audio.is_live_monitor_enabled();
                let busy = self.calibrating || self.is_worker_busy();
                let mut pb_action = pedalboard::PedalboardAction::default();

                egui::TopBottomPanel::bottom("pedalboard_drawer")
                    .show_separator_line(false)
                    .frame(
                        egui::Frame::new()
                            .fill(theme::canvas_bg())
                            .inner_margin(egui::Margin {
                                left: 18,
                                right: 18,
                                top: 4,
                                bottom: 12,
                            }),
                    )
                    .show(ctx, |ui| {
                        pb_action = pedalboard::show_pedalboard_drawer(
                            ui,
                            &mut self.project.tracks[t_idx],
                            live_on,
                            busy,
                        );
                    });

                if pb_action.fx_changed {
                    let fx = self.project.tracks[t_idx].fx;
                    self.project.dirty = true;
                    self.audio.update_track_fx(fx_tid, fx);
                    self.sync_live_fx_to_audio();
                }
                if pb_action.toggle_live_monitor {
                    let next = !self.audio.is_live_monitor_enabled();
                    let fx = self.project.tracks[t_idx].fx;
                    self.audio.set_live_monitor(next, fx);
                    self.status_notice = Some(if next {
                        "Live FX Monitor ON — wear headphones for high-gain Metal to prevent feedback!"
                            .into()
                    } else {
                        "Live FX Monitor OFF".into()
                    });
                }
                if pb_action.close_requested {
                    self.fx_drawer_track_id = None;
                }
            } else {
                self.fx_drawer_track_id = None;
            }
        }

        // 6c. Collapsible Bottom Mixing Desk Drawer (per-track faders, VU meters, Master Polish)
        if self.show_mixer_drawer {
            let out_muted = self.audio.is_output_muted();
            let mut m_action = mixer_desk::MixerDeskAction::default();

            egui::TopBottomPanel::bottom("mixer_desk_drawer")
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(theme::canvas_bg())
                        .inner_margin(egui::Margin {
                            left: 18,
                            right: 18,
                            top: 4,
                            bottom: 12,
                        }),
                )
                .show(ctx, |ui| {
                    m_action = mixer_desk::show_mixer_desk_drawer(
                        ui,
                        &mut self.project,
                        &self.mixer_desk,
                        out_muted,
                    );
                });

            if !m_action.mix_updates.is_empty() {
                self.project.dirty = true;
                for (id, vol, pan, muted, solo) in m_action.mix_updates {
                    self.audio.update_track_mix(id, vol, pan, muted, solo);
                }
            }
            if m_action.drums_changed {
                self.project.dirty = true;
                self.sync_drums_to_audio();
            }
            if m_action.master_changed {
                self.project.dirty = true;
                self.sync_master_to_audio();
            }
            if m_action.toggle_output_mute {
                let next = !self.audio.is_output_muted();
                self.audio.set_output_muted(next);
            }
            if let Some(tid) = m_action.open_fx_track_id {
                self.show_mixer_drawer = false;
                self.fx_drawer_track_id = Some(tid);
                self.sync_live_fx_to_audio();
            }
            if m_action.close_requested {
                self.show_mixer_drawer = false;
            }
        }

        // 7. Multi-Track Timeline Workspace
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::canvas_bg())
                    .inner_margin(egui::Margin::symmetric(18, 12)),
            )
            .show(ctx, |ui| {
                self.show_multitrack_workspace(ui);
            });

        // 8. Floating Popups: Guitar Tuner, Sync Offset, Section Markers, Confirm, & Count-In
        if let Some(ref_hz) = self.tuner.show(
            ctx,
            self.audio.input_rate.is_some(),
            self.audio.is_input_muted(),
        ) {
            self.audio.play_reference_tone(ref_hz);
        }
        self.show_sync_offset_window(ctx);
        self.show_section_marker_dialog(ctx);
        self.show_unsaved_confirm_modal(ctx);
        self.show_countin_overlay(ctx);

        ctx.request_repaint_after(Duration::from_millis(16));
    }
}
