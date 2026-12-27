pub mod drums;
pub mod meter;
pub mod theme;
pub mod tuner;
pub mod waveform;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, StrokeKind};

use crate::audio::calibrate::{self, CALIB_TOTAL_FRAMES};
use crate::audio::drums::{render_pattern_to_stereo, DrumVoice};
use crate::audio::import::{decode_audio_file, ImportedAudio};
use crate::audio::metronome::Metronome;
use crate::audio::resampler::{InputChannelMode, INTERNAL_SAMPLE_RATE};
use crate::audio::AudioEngine;
use crate::project::{palette_color, Clip, Project, MIN_CLIP_FRAMES, SECTION_PRESETS};
use crate::storage::{
    default_songs_dir, export_mix_wav, load_project_sb, save_snapshot_sb, ExportSummary,
    SaveSnapshot,
};
use crate::updater::{self, UpdateInfo};

use drums::DrumDrawerState;
use meter::LevelMeterState;
use tuner::TunerUiState;
use waveform::{ClipDragKind, MarkerAction, TimelineScale};

const TRACK_STRIP_WIDTH: f32 = 18.0;
const TRACK_HEADER_WIDTH: f32 = 290.0;
const TRACK_ROW_HEIGHT: f32 = 104.0;

enum WorkerJob {
    Import(Receiver<Result<ImportedAudio, String>>),
    Save {
        rx: Receiver<Result<PathBuf, String>>,
        then_action: Option<PendingAction>,
    },
    Load(Receiver<Result<Project, String>>),
    Export(Receiver<Result<ExportSummary, String>>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingAction {
    NewSong,
    OpenSong,
}

/// Active interactive drag gesture for moving, cropping, or fading one clip on the timeline.
struct ClipDragState {
    track_idx: usize,
    track_id: usize,
    clip_id: usize,
    kind: ClipDragKind,
    anchor_x: f32,
    lane_width: f32,
    frozen_visible_frames: usize,
    orig_clips: Vec<Clip>,
    orig_start_frame: usize,
    orig_trim_start: usize,
    orig_trim_end: Option<usize>,
    orig_fade_in: usize,
    orig_fade_out: usize,
    guide_frame: Option<usize>,
}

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
    /// Active background file operation (Import / Save / Open / Export).
    worker: Option<WorkerJob>,
    /// Confirmation modal shown when clicking New or Open with unsaved changes.
    pending_confirm: Option<PendingAction>,
    /// Active clip move / crop drag gesture, if the mouse is dragging a clip right now.
    clip_drag: Option<ClipDragState>,
    /// Active vertical track reorder drag (`from_idx` -> live `target_idx`).
    track_drag: Option<(usize, usize)>,
    /// Collapsible bottom Drum Machine drawer state.
    show_drums_drawer: bool,
    drum_drawer: DrumDrawerState,
    /// Floating Guitar Tuner popup state.
    tuner: TunerUiState,
    /// Horizontal timeline zoom multiplier (`1.0` = fit all, up to `8.0` zoomed in).
    timeline_zoom: f32,
    /// Cached screen rect of the right-hand waveform timeline area (for mouse-wheel zoom capture).
    timeline_viewport_rect: Option<egui::Rect>,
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
            worker: None,
            pending_confirm: None,
            clip_drag: None,
            track_drag: None,
            show_drums_drawer: false,
            drum_drawer,
            tuner: TunerUiState::new(),
            timeline_zoom: 1.0,
            timeline_viewport_rect: None,
            dark_mode: true,
            update_check_rx: Some(updater::spawn_update_check()),
            available_update: None,
            upgrade_rx: None,
            last_window_title: String::new(),
        }
    }

    fn is_worker_busy(&self) -> bool {
        self.worker.is_some()
    }

    fn format_time(frames: usize) -> String {
        let secs = frames as f64 / INTERNAL_SAMPLE_RATE as f64;
        let mins = (secs / 60.0).floor() as u32;
        let rem = secs - (mins as f64 * 60.0);
        format!("{mins:02}:{rem:04.1}")
    }

    fn format_bar_beat(&self, frames: usize) -> String {
        let secs = frames as f64 / INTERNAL_SAMPLE_RATE as f64;
        let total_beats = secs * (self.project.bpm as f64 / 60.0);
        let bar = (total_beats / 4.0).floor() as u32 + 1;
        let beat = (total_beats.floor() as u32 % 4) + 1;
        format!("Bar {bar}.{beat}")
    }

    fn format_pan(pan: f32) -> String {
        let pct = (pan * 100.0).round() as i32;
        if pct.abs() < 3 {
            "C".to_string()
        } else if pct < 0 {
            format!("L{}", -pct)
        } else {
            format!("R{pct}")
        }
    }

    fn snap_frame(frame: usize, bpm: u16, subdivisions_per_beat: f64) -> usize {
        let step = (Metronome::frames_per_beat(bpm) / subdivisions_per_beat.max(1.0)).max(1.0);
        ((frame as f64 / step).round() * step).max(0.0) as usize
    }

    fn sync_mix_to_audio(&mut self) {
        let mix = self.project.build_mix_snapshot();
        self.audio.load_mix(mix);
        self.mix_dirty = false;
    }

    fn sync_metronome_to_audio(&mut self) {
        self.audio
            .set_metronome(self.project.click_enabled, self.project.bpm);
        self.sync_loop_to_audio();
    }

    fn sync_loop_to_audio(&mut self) {
        let (ls, le) = self.project.loop_frame_range();
        self.audio.set_loop(self.project.loop_enabled, ls, le);
    }

    fn sync_drums_to_audio(&mut self) {
        self.audio.set_drums(self.project.drums.clone());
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

    fn current_playhead(&self) -> usize {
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

    /// Update or finalize an active clip Move / TrimLeft / TrimRight / FadeIn / FadeOut drag gesture.
    fn update_clip_drag(&mut self, ctx: &egui::Context) {
        let Some(mut drag) = self.clip_drag.take() else {
            return;
        };

        let pointer_down = ctx.input(|i| i.pointer.primary_down());
        let pointer_x =
            ctx.input(|i| i.pointer.interact_pos().or(i.pointer.latest_pos()).map(|p| p.x));
        let shift_held = ctx.input(|i| i.modifiers.shift);
        let alt_held = ctx.input(|i| i.modifiers.alt);
        let do_snap = self.project.snap_to_beat ^ shift_held;
        let bpm = self.project.bpm;

        if drag.track_idx < self.project.tracks.len()
            && self.project.tracks[drag.track_idx].id == drag.track_id
        {
            if let Some(cur_x) = pointer_x {
                let delta_px = cur_x - drag.anchor_x;
                let delta_frames =
                    ((delta_px / drag.lane_width.max(1.0)) * drag.frozen_visible_frames as f32)
                        .round() as i64;

                // Collect magnetic snap edges from all other clips on the same track
                let neighbor_edges: Vec<(usize, usize)> = self.project.tracks[drag.track_idx]
                    .clips
                    .iter()
                    .filter(|c| c.id != drag.clip_id && !c.is_empty())
                    .map(|c| (c.start_frame, c.end_frame()))
                    .collect();
                let magnet_frames =
                    ((10.0 / drag.lane_width.max(1.0)) * drag.frozen_visible_frames as f32)
                        .round() as usize;

                if let Some(clip) = self.project.tracks[drag.track_idx].clip_by_id_mut(drag.clip_id)
                {
                    let total_len = clip.samples.len();
                    let min_len = MIN_CLIP_FRAMES.min(total_len);
                    let orig_end = drag.orig_trim_end.unwrap_or(total_len).min(total_len);

                    match drag.kind {
                        ClipDragKind::Move => {
                            let raw_start =
                                (drag.orig_start_frame as i64 + delta_frames).max(0) as usize;
                            let mut new_start = if do_snap {
                                Self::snap_frame(raw_start, bpm, 1.0)
                            } else {
                                raw_start
                            };
                            let mut guide = new_start;

                            // Magnetic clip-edge snapping (works even in Free mode; hold Alt to bypass)
                            if !alt_held && magnet_frames > 0 {
                                let vis_len = clip.visible_len();
                                let mut best_dist = magnet_frames + 1;
                                let mut snapped_start = new_start;
                                let mut snapped_guide = guide;

                                // Snap left edge to Bar 1 (0)
                                if raw_start <= magnet_frames && raw_start < best_dist {
                                    best_dist = raw_start;
                                    snapped_start = 0;
                                    snapped_guide = 0;
                                }

                                for &(n_start, n_end) in &neighbor_edges {
                                    // Snap dragged clip's LEFT edge flush to neighbor's RIGHT edge
                                    let d_left = raw_start.abs_diff(n_end);
                                    if d_left < best_dist {
                                        best_dist = d_left;
                                        snapped_start = n_end;
                                        snapped_guide = n_end;
                                    }
                                    // Snap dragged clip's RIGHT edge flush to neighbor's LEFT edge
                                    if n_start >= vis_len {
                                        let target_s = n_start - vis_len;
                                        let d_right = raw_start.abs_diff(target_s);
                                        if d_right < best_dist {
                                            best_dist = d_right;
                                            snapped_start = target_s;
                                            snapped_guide = n_start;
                                        }
                                    }
                                }

                                if best_dist <= magnet_frames {
                                    new_start = snapped_start;
                                    guide = snapped_guide;
                                }
                            }

                            clip.start_frame = new_start;
                            drag.guide_frame = Some(guide);
                        }
                        ClipDragKind::TrimLeft => {
                            let max_trim_start = orig_end.saturating_sub(min_len);
                            if delta_frames < 0
                                && drag.orig_start_frame == 0
                                && drag.orig_trim_start > 0
                            {
                                let new_trim =
                                    (drag.orig_trim_start as i64 + delta_frames).max(0) as usize;
                                clip.trim_start = new_trim.min(max_trim_start);
                                clip.start_frame = 0;
                                drag.guide_frame = Some(0);
                            } else {
                                let raw_left =
                                    (drag.orig_start_frame as i64 + delta_frames).max(0) as usize;
                                let target_left = if do_snap {
                                    Self::snap_frame(raw_left, bpm, 2.0)
                                } else {
                                    raw_left
                                };
                                let mut applied =
                                    target_left as i64 - drag.orig_start_frame as i64;
                                let min_delta =
                                    -(drag.orig_trim_start.min(drag.orig_start_frame) as i64);
                                let max_delta =
                                    (max_trim_start as i64) - (drag.orig_trim_start as i64);
                                applied = applied.clamp(min_delta, max_delta);

                                clip.trim_start = (drag.orig_trim_start as i64 + applied) as usize;
                                clip.start_frame =
                                    (drag.orig_start_frame as i64 + applied) as usize;
                                drag.guide_frame = Some(clip.start_frame);
                            }
                            clip.clamp_bounds();
                        }
                        ClipDragKind::TrimRight => {
                            let orig_vis_len = orig_end.saturating_sub(drag.orig_trim_start);
                            let orig_right_timeline = drag.orig_start_frame + orig_vis_len;
                            let raw_right =
                                (orig_right_timeline as i64 + delta_frames).max(0) as usize;
                            let target_right = if do_snap {
                                Self::snap_frame(raw_right, bpm, 2.0)
                            } else {
                                raw_right
                            };
                            let new_vis_len = target_right.saturating_sub(drag.orig_start_frame);
                            let new_trim_end = (drag.orig_trim_start + new_vis_len)
                                .clamp(drag.orig_trim_start + min_len, total_len);
                            clip.trim_end = if new_trim_end >= total_len {
                                None
                            } else {
                                Some(new_trim_end)
                            };
                            clip.clamp_bounds();
                            drag.guide_frame = Some(clip.end_frame());
                        }
                        ClipDragKind::FadeIn => {
                            let vis_len = clip.visible_len();
                            let max_fi = vis_len.saturating_sub(clip.fade_out_frames / 2);
                            let new_fi = ((drag.orig_fade_in as i64 + delta_frames).max(0) as usize)
                                .min(max_fi);
                            clip.fade_in_frames = if new_fi < 240 { 0 } else { new_fi };
                            drag.guide_frame = Some(clip.start_frame + clip.fade_in_frames);
                        }
                        ClipDragKind::FadeOut => {
                            let vis_len = clip.visible_len();
                            let max_fo = vis_len.saturating_sub(clip.fade_in_frames / 2);
                            // Dragging LEFT increases fade-out length
                            let new_fo = ((drag.orig_fade_out as i64 - delta_frames).max(0)
                                as usize)
                                .min(max_fo);
                            clip.fade_out_frames = if new_fo < 240 { 0 } else { new_fo };
                            drag.guide_frame =
                                Some(clip.end_frame().saturating_sub(clip.fade_out_frames));
                        }
                    }
                }
            }
        }

        if pointer_down {
            self.clip_drag = Some(drag);
        } else if drag.track_idx < self.project.tracks.len()
            && self.project.tracks[drag.track_idx].id == drag.track_id
        {
            let t = &self.project.tracks[drag.track_idx];
            if let Some(c) = t.clip_by_id(drag.clip_id) {
                let changed = c.start_frame != drag.orig_start_frame
                    || c.trim_start != drag.orig_trim_start
                    || c.trim_end != drag.orig_trim_end
                    || c.fade_in_frames != drag.orig_fade_in
                    || c.fade_out_frames != drag.orig_fade_out;

                if changed {
                    let t_name = t.name.clone();
                    let new_start = c.start_frame;
                    let new_dur = c.duration_seconds();
                    let new_fi = c.fade_in_frames as f64 / INTERNAL_SAMPLE_RATE as f64;
                    let new_fo = c.fade_out_frames as f64 / INTERNAL_SAMPLE_RATE as f64;
                    let desc = match drag.kind {
                        ClipDragKind::Move => format!("move clip on \"{t_name}\""),
                        ClipDragKind::TrimLeft | ClipDragKind::TrimRight => {
                            format!("crop clip on \"{t_name}\"")
                        }
                        ClipDragKind::FadeIn => format!("fade-in on \"{t_name}\""),
                        ClipDragKind::FadeOut => format!("fade-out on \"{t_name}\""),
                    };
                    self.project
                        .push_captured_clips_undo(drag.track_id, drag.orig_clips, desc);
                    self.project.dirty = true;
                    self.mix_dirty = true;
                    self.sync_mix_to_audio();

                    self.status_notice = Some(match drag.kind {
                        ClipDragKind::Move => format!(
                            "Moved clip on \"{t_name}\" to {}",
                            self.format_bar_beat(new_start)
                        ),
                        ClipDragKind::TrimLeft | ClipDragKind::TrimRight => {
                            format!("Cropped clip on \"{t_name}\" (now {new_dur:.1}s)")
                        }
                        ClipDragKind::FadeIn => {
                            format!("Set Fade-In on \"{t_name}\" to {new_fi:.2}s")
                        }
                        ClipDragKind::FadeOut => {
                            format!("Set Fade-Out on \"{t_name}\" to {new_fo:.2}s")
                        }
                    });
                }
            }
        }
    }

    fn trigger_split_at_playhead(&mut self) {
        if self.audio.is_recording()
            || self.audio.is_counting_in()
            || self.calibrating
            || self.is_worker_busy()
        {
            return;
        }
        let ph = self.audio.playhead_frames();
        self.stop_all();

        // Try selected clip's track first, then active track, then any track with a clip under playhead
        let mut candidate_indices = Vec::new();
        if let Some((tid, _)) = self.project.selected_clip {
            if let Some(idx) = self.project.tracks.iter().position(|t| t.id == tid) {
                candidate_indices.push(idx);
            }
        }
        if !candidate_indices.contains(&self.project.active_track) {
            candidate_indices.push(self.project.active_track);
        }
        for i in 0..self.project.tracks.len() {
            if !candidate_indices.contains(&i) {
                candidate_indices.push(i);
            }
        }

        for idx in candidate_indices {
            if let Some(msg) = self.project.split_track_at_frame(idx, ph) {
                self.mix_dirty = true;
                self.sync_mix_to_audio();
                self.status_notice = Some(msg);
                return;
            }
        }
        self.status_notice = Some(
            "Move the red playhead over the middle of a clip, then click Split (or press S)!"
                .into(),
        );
    }

    fn start_recording(&mut self) {
        if self.is_worker_busy() || self.calibrating {
            return;
        }
        if self.audio.is_input_muted() {
            self.status_notice =
                Some("Guitar Input is Muted — unmute it before recording!".into());
            return;
        }
        self.clip_drag = None;
        self.status_notice = None;
        let active_idx = self.project.ensure_guitar_record_target();
        let total_before = self.project.total_frames();

        let mut start_frame = self.audio.playhead_frames();
        if total_before == 0 || start_frame >= total_before {
            start_frame = 0;
        }
        self.record_start_frame = start_frame;

        self.project.push_track_clips_undo(active_idx, "recording");

        let target_id = self.project.tracks[active_idx].id;
        let target_name = self.project.tracks[active_idx].name.clone();
        let has_backing = self.project.has_other_audible_audio(target_id);
        let count_in = self.project.count_in_enabled && self.audio.output_rate.is_some();
        let apply_sync =
            has_backing || self.project.click_enabled || count_in || self.project.drums.enabled;

        self.project
            .prepare_track_for_recording(active_idx, start_frame);

        self.sync_metronome_to_audio();
        self.sync_drums_to_audio();
        self.sync_mix_to_audio();

        match self.audio.start_overdub(
            start_frame,
            target_id,
            self.project.sync_offset_ms,
            apply_sync,
            count_in,
        ) {
            Ok(()) => {
                self.mix_dirty = true;
                self.recording_in_progress = !count_in;
                if count_in {
                    self.status_notice =
                        Some(format!("Counting in 4 beats for \"{target_name}\"..."));
                } else if has_backing {
                    self.status_notice = Some(format!(
                        "Overdubbing \"{target_name}\" while playing your other tracks!"
                    ));
                } else {
                    self.status_notice = Some(format!("Recording \"{target_name}\"..."));
                }
            }
            Err(e) => {
                let _ = self.project.undo();
                self.recording_in_progress = false;
                self.status_notice = Some(e);
            }
        }
    }

    fn stop_all(&mut self) {
        let was_counting_in = self.audio.is_counting_in();
        let was_calibrating = self.calibrating;
        let was_recording = (self.audio.is_recording() || self.recording_in_progress) && !was_calibrating;
        self.audio.stop_all();
        self.recording_in_progress = false;
        self.calibrating = false;

        if was_calibrating {
            self.calib_samples.clear();
            return;
        }

        if was_counting_in && !was_recording {
            let _ = self.project.undo();
            self.mix_dirty = true;
            self.sync_mix_to_audio();
            self.audio.seek_playback(self.record_start_frame);
            self.status_notice = Some("Count-in cancelled.".into());
            return;
        }

        if was_recording {
            self.incoming_scratch.clear();
            self.audio
                .drain_recorded_samples(&mut self.incoming_scratch);
            if !self.incoming_scratch.is_empty() {
                self.project
                    .append_recording_samples(&self.incoming_scratch);
            }
            self.project.active_track_mut().clamp_all_bounds();
            self.project.dirty = true;
            self.mix_dirty = true;
            self.sync_mix_to_audio();
            self.audio.seek_playback(self.record_start_frame);
            let name = self.project.active_track().name.clone();
            self.status_notice = Some(format!("Recorded \"{name}\" — press Play to hear the mix!"));
        }
    }

    fn start_playback(&mut self) {
        if self.is_worker_busy() {
            return;
        }
        self.status_notice = None;
        let can_play = self.project.has_any_audio()
            || self.project.drums.enabled
            || (self.project.loop_enabled && self.project.click_enabled);
        if !can_play {
            self.status_notice =
                Some("Record guitar, import a backing track, or turn on Drums first!".into());
            return;
        }
        self.sync_metronome_to_audio();
        self.sync_drums_to_audio();
        if self.mix_dirty {
            self.sync_mix_to_audio();
        }
        let total = self.project.total_frames();
        if !self.project.loop_enabled && total > 0 && self.audio.playhead_frames() >= total {
            self.audio.seek_playback(0);
        }
        if let Err(e) = self.audio.start_playback() {
            self.status_notice = Some(e);
        }
    }

    fn trigger_undo(&mut self) {
        if self.audio.is_recording() || self.audio.is_counting_in() || self.is_worker_busy() {
            return;
        }
        self.clip_drag = None;
        self.stop_all();
        if let Some(msg) = self.project.undo() {
            self.mix_dirty = true;
            self.sync_mix_to_audio();
            let clamped = self
                .audio
                .playhead_frames()
                .min(self.project.total_frames());
            self.audio.seek_playback(clamped);
            self.status_notice = Some(msg);
        }
    }

    // ------------------------------------------------------------------
    // Song File Actions: New / Open (.sb) / Save (.sb) / Import / Export (.WAV)
    // ------------------------------------------------------------------

    fn request_new_song(&mut self) {
        if self.is_worker_busy() {
            return;
        }
        self.clip_drag = None;
        self.stop_all();
        if self.project.dirty && self.project.has_any_audio() {
            self.pending_confirm = Some(PendingAction::NewSong);
        } else {
            self.execute_new_song();
        }
    }

    fn execute_new_song(&mut self) {
        self.stop_all();
        self.project = Project::new();
        self.drum_drawer = DrumDrawerState::new();
        self.timeline_zoom = 1.0;
        self.sync_metronome_to_audio();
        self.sync_drums_to_audio();
        self.sync_mix_to_audio();
        self.audio.seek_playback(0);
        self.status_notice = Some("Started a fresh blank song!".into());
    }

    fn request_open_song(&mut self) {
        if self.is_worker_busy() {
            return;
        }
        self.clip_drag = None;
        self.stop_all();
        if self.project.dirty && self.project.has_any_audio() {
            self.pending_confirm = Some(PendingAction::OpenSong);
        } else {
            self.open_song_dialog();
        }
    }

    fn open_song_dialog(&mut self) {
        let dir = default_songs_dir();
        let file = rfd::FileDialog::new()
            .set_title("Open a StrumBox Song (.sb)")
            .set_directory(&dir)
            .add_filter("StrumBox Song (*.sb)", &["sb"])
            .pick_file();

        let Some(path) = file else {
            return;
        };

        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("song.sb")
            .to_string();
        self.status_notice = Some(format!("Opening \"{fname}\"..."));

        let (tx, rx) = mpsc::channel();
        self.worker = Some(WorkerJob::Load(rx));
        std::thread::spawn(move || {
            let res = load_project_sb(&path);
            let _ = tx.send(res);
        });
    }

    fn save_song(&mut self, force_save_as: bool, then_action: Option<PendingAction>) {
        if self.is_worker_busy() {
            return;
        }
        self.clip_drag = None;
        self.stop_all();

        let target_path = if !force_save_as {
            self.project.current_file.clone()
        } else {
            None
        };

        let path = match target_path {
            Some(existing) => existing,
            None => {
                let dir = default_songs_dir();
                let default_name = format!("{}.sb", self.project.safe_file_stem());
                let picked = rfd::FileDialog::new()
                    .set_title("Save StrumBox Song (.sb)")
                    .set_directory(&dir)
                    .set_file_name(&default_name)
                    .add_filter("StrumBox Song (*.sb)", &["sb"])
                    .save_file();
                let Some(mut p) = picked else {
                    return;
                };
                if p.extension().is_none() {
                    p.set_extension("sb");
                }
                p
            }
        };

        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("song.sb")
            .to_string();
        self.status_notice = Some(format!("Saving \"{fname}\"..."));

        let snapshot = SaveSnapshot::from_project(&self.project);
        let (tx, rx) = mpsc::channel();
        self.worker = Some(WorkerJob::Save { rx, then_action });
        std::thread::spawn(move || {
            let res = save_snapshot_sb(&snapshot, &path);
            let _ = tx.send(res);
        });
    }

    fn open_backing_track_dialog(&mut self) {
        if self.is_worker_busy() {
            return;
        }
        self.clip_drag = None;
        self.stop_all();

        let file = rfd::FileDialog::new()
            .set_title("Pick a Backing Track (.MP3 or .WAV)")
            .add_filter("Audio Files (MP3, WAV)", &["mp3", "wav"])
            .pick_file();

        let Some(path) = file else {
            return;
        };

        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("backing track")
            .to_string();
        self.status_notice = Some(format!("Loading \"{fname}\"..."));

        let (tx, rx) = mpsc::channel();
        self.worker = Some(WorkerJob::Import(rx));
        std::thread::spawn(move || {
            let res = decode_audio_file(&path);
            let _ = tx.send(res);
        });
    }

    fn export_song_dialog(&mut self) {
        if self.is_worker_busy() {
            return;
        }
        self.clip_drag = None;
        self.stop_all();

        if !self.project.has_any_audio() && !self.project.drums.enabled {
            self.status_notice =
                Some("Record some guitar or turn on Drums before exporting a WAV!".into());
            return;
        }

        let dir = default_songs_dir();
        let default_name = format!("{}.wav", self.project.safe_file_stem());
        let picked = rfd::FileDialog::new()
            .set_title("Export Mixed Song (.WAV)")
            .set_directory(&dir)
            .set_file_name(&default_name)
            .add_filter("WAV Audio (*.wav)", &["wav"])
            .save_file();

        let Some(mut path) = picked else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("wav");
        }

        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("song.wav")
            .to_string();
        self.status_notice = Some(format!("Exporting \"{fname}\"..."));

        let mix = self.project.build_mix_snapshot();
        let live_drums = if self.project.drums.enabled {
            Some((self.project.drums.clone(), self.project.bpm))
        } else {
            None
        };
        let (tx, rx) = mpsc::channel();
        self.worker = Some(WorkerJob::Export(rx));
        std::thread::spawn(move || {
            let res = export_mix_wav(mix, live_drums, &path);
            let _ = tx.send(res);
        });
    }

    fn poll_worker(&mut self) {
        let Some(job) = self.worker.take() else {
            return;
        };

        match job {
            WorkerJob::Import(rx) => match rx.try_recv() {
                Ok(Ok(imported)) => {
                    let secs = imported.left.len() as f64 / INTERNAL_SAMPLE_RATE as f64;
                    let ch_desc = if imported.right.is_some() {
                        "stereo"
                    } else {
                        "mono"
                    };
                    let track_name = imported.name.clone();
                    self.project
                        .add_backing_track(imported.name, imported.left, imported.right);
                    self.mix_dirty = true;
                    self.sync_mix_to_audio();
                    self.status_notice = Some(format!(
                        "Loaded \"{track_name}\" ({secs:.1}s {ch_desc}) — ready to jam!"
                    ));
                }
                Ok(Err(err)) => {
                    self.status_notice = Some(format!("Could not import backing track: {err}"));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.worker = Some(WorkerJob::Import(rx));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status_notice = Some("Backing track import stopped unexpectedly.".into());
                }
            },
            WorkerJob::Save { rx, then_action } => match rx.try_recv() {
                Ok(Ok(saved_path)) => {
                    if let Some(stem) = saved_path.file_stem().and_then(|s| s.to_str()) {
                        self.project.name = stem.to_string();
                    }
                    let fname = saved_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("song.sb")
                        .to_string();
                    self.project.current_file = Some(saved_path);
                    self.project.dirty = false;
                    self.status_notice = Some(format!("Saved \"{fname}\"!"));

                    match then_action {
                        Some(PendingAction::NewSong) => self.execute_new_song(),
                        Some(PendingAction::OpenSong) => self.open_song_dialog(),
                        None => {}
                    }
                }
                Ok(Err(err)) => {
                    self.status_notice = Some(format!("Save failed: {err}"));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.worker = Some(WorkerJob::Save { rx, then_action });
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status_notice = Some("Save stopped unexpectedly.".into());
                }
            },
            WorkerJob::Load(rx) => match rx.try_recv() {
                Ok(Ok(loaded)) => {
                    let count = loaded.tracks.len();
                    let name = loaded.name.clone();
                    self.project = loaded;
                    self.drum_drawer = DrumDrawerState::new();
                    self.drum_drawer.preset_label = "Saved Beat".to_string();
                    self.timeline_zoom = 1.0;
                    self.sync_metronome_to_audio();
                    self.sync_drums_to_audio();
                    self.sync_mix_to_audio();
                    self.audio.seek_playback(0);
                    self.status_notice =
                        Some(format!("Opened \"{name}.sb\" ({count} tracks)!"));
                }
                Ok(Err(err)) => {
                    self.status_notice = Some(format!("Could not open song: {err}"));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.worker = Some(WorkerJob::Load(rx));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status_notice = Some("Open song stopped unexpectedly.".into());
                }
            },
            WorkerJob::Export(rx) => match rx.try_recv() {
                Ok(Ok(summary)) => {
                    let fname = summary
                        .path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("song.wav");
                    self.status_notice = Some(format!(
                        "Exported \"{fname}\" ({:.1}s, {} tracks)!",
                        summary.duration_secs, summary.audible_tracks
                    ));
                }
                Ok(Err(err)) => {
                    self.status_notice = Some(format!("Export failed: {err}"));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.worker = Some(WorkerJob::Export(rx));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status_notice = Some("Export stopped unexpectedly.".into());
                }
            },
        }
    }

    fn poll_updater(&mut self, ctx: &egui::Context) {
        if let Some(rx) = self.update_check_rx.take() {
            match rx.try_recv() {
                Ok(info) => {
                    self.available_update = info;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.update_check_rx = Some(rx);
                }
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
        }

        if let Some(rx) = self.upgrade_rx.take() {
            match rx.try_recv() {
                Ok(Ok(())) => {
                    self.stop_all();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Ok(Err(err)) => {
                    self.status_notice = Some(format!("Upgrade failed: {err}"));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.upgrade_rx = Some(rx);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status_notice = Some("Upgrade stopped unexpectedly.".into());
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // UI Sections
    // ------------------------------------------------------------------

    fn show_top_gear_bar(&mut self, ui: &mut egui::Ui) {
        let busy =
            self.audio.is_recording() || self.audio.is_counting_in() || self.is_worker_busy();
        let input_muted = self.audio.is_input_muted();
        let output_muted = self.audio.is_output_muted();

        egui::Frame::new()
            .fill(theme::card_bg())
            .stroke(Stroke::new(1.0_f32, theme::light_border()))
            .inner_margin(egui::Margin::symmetric(18, 10))
            .show(ui, |ui| {
                // Row 1: Brand + File Actions (New, Open, Save, Export .WAV) on left, Tuner on right
                ui.horizontal_wrapped(|ui| {
                    let (badge_rect, _) =
                        ui.allocate_exact_size(egui::vec2(44.0, 44.0), egui::Sense::hover());
                    ui.painter().rect_filled(
                        badge_rect,
                        CornerRadius::same(13),
                        Color32::from_rgb(0xFF, 0x6B, 0x6B),
                    );
                    ui.painter().text(
                        badge_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "S",
                        egui::FontId::proportional(25.0),
                        Color32::WHITE,
                    );

                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("StrumBox")
                                    .size(19.0)
                                    .strong()
                                    .color(theme::text_primary()),
                            );
                            let song_badge = if self.project.dirty {
                                format!(
                                    "•  {}.sb *  •  v{}",
                                    self.project.name,
                                    updater::CURRENT_VERSION
                                )
                            } else if self.project.current_file.is_some() {
                                format!(
                                    "•  {}.sb  •  v{}",
                                    self.project.name,
                                    updater::CURRENT_VERSION
                                )
                            } else {
                                format!(
                                    "•  {}  •  v{}",
                                    self.project.name,
                                    updater::CURRENT_VERSION
                                )
                            };
                            ui.label(
                                RichText::new(song_badge)
                                    .size(13.0)
                                    .strong()
                                    .color(theme::text_secondary()),
                            );
                        });

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;

                            let new_btn = egui::Button::new(
                                RichText::new("New")
                                    .size(11.5)
                                    .strong()
                                    .color(theme::text_primary()),
                            )
                            .fill(theme::subtle_bg())
                            .corner_radius(CornerRadius::same(7))
                            .min_size(egui::vec2(46.0, 22.0));
                            if ui
                                .add_enabled(!busy, new_btn)
                                .on_hover_text("Start a fresh blank song")
                                .clicked()
                            {
                                self.request_new_song();
                            }

                            let open_btn = egui::Button::new(
                                RichText::new("Open")
                                    .size(11.5)
                                    .strong()
                                    .color(theme::text_primary()),
                            )
                            .fill(theme::subtle_bg())
                            .corner_radius(CornerRadius::same(7))
                            .min_size(egui::vec2(50.0, 22.0));
                            if ui
                                .add_enabled(!busy, open_btn)
                                .on_hover_text("Open a saved .sb song (Ctrl+O)")
                                .clicked()
                            {
                                self.request_open_song();
                            }

                            let save_label = if self.project.dirty { "Save *" } else { "Save" };
                            let save_btn = egui::Button::new(
                                RichText::new(save_label)
                                    .size(11.5)
                                    .strong()
                                    .color(theme::text_primary()),
                            )
                            .fill(theme::subtle_bg())
                            .corner_radius(CornerRadius::same(7))
                            .min_size(egui::vec2(54.0, 22.0));
                            if ui
                                .add_enabled(!busy, save_btn)
                                .on_hover_text(
                                    "Save StrumBox song (.sb) — Ctrl+S (Shift+Ctrl+S for Save As)",
                                )
                                .clicked()
                            {
                                self.save_song(false, None);
                            }

                            let export_btn = egui::Button::new(
                                RichText::new("Export .WAV")
                                    .size(11.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(Color32::from_rgb(0x25, 0x63, 0xEB))
                            .corner_radius(CornerRadius::same(7))
                            .min_size(egui::vec2(86.0, 22.0));
                            if ui
                                .add_enabled(!busy, export_btn)
                                .on_hover_text(
                                    "Mix all audible tracks into a playable stereo .WAV song",
                                )
                                .clicked()
                            {
                                self.export_song_dialog();
                            }
                        });
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Dark / Light Mode Toggle button with crisp vector moon/sun icon
                        let dark = self.dark_mode;
                        let (dm_rect, dm_resp) =
                            ui.allocate_exact_size(egui::vec2(76.0, 30.0), egui::Sense::click());
                        let dm_fill = if dark {
                            if dm_resp.hovered() {
                                Color32::from_rgb(0x33, 0x41, 0x55)
                            } else {
                                Color32::from_rgb(0x1E, 0x29, 0x3B)
                            }
                        } else if dm_resp.hovered() {
                            Color32::from_rgb(0xE2, 0xE8, 0xF0)
                        } else {
                            theme::subtle_bg()
                        };
                        let dm_fg = if dark {
                            Color32::from_rgb(0xFD, 0xE0, 0x47)
                        } else {
                            theme::text_primary()
                        };
                        ui.painter().rect_filled(dm_rect, CornerRadius::same(10), dm_fill);
                        ui.painter().rect_stroke(
                            dm_rect,
                            CornerRadius::same(10),
                            Stroke::new(1.0_f32, theme::border_color()),
                            StrokeKind::Inside,
                        );
                        let icon_c = egui::pos2(dm_rect.left() + 18.0, dm_rect.center().y);
                        if dark {
                            // Sun icon (switch to Light Mode)
                            ui.painter().circle_filled(icon_c, 4.2, dm_fg);
                            for i in 0..8 {
                                let a = (i as f32) * std::f32::consts::FRAC_PI_4;
                                let p1 = egui::pos2(
                                    icon_c.x + 6.0 * a.cos(),
                                    icon_c.y + 6.0 * a.sin(),
                                );
                                let p2 = egui::pos2(
                                    icon_c.x + 8.0 * a.cos(),
                                    icon_c.y + 8.0 * a.sin(),
                                );
                                ui.painter()
                                    .line_segment([p1, p2], Stroke::new(1.4_f32, dm_fg));
                            }
                        } else {
                            // Crescent moon icon (switch to Dark Mode)
                            ui.painter().circle_filled(icon_c, 6.0, dm_fg);
                            ui.painter().circle_filled(
                                egui::pos2(icon_c.x + 3.0, icon_c.y - 2.0),
                                5.0,
                                dm_fill,
                            );
                        }
                        ui.painter().text(
                            egui::pos2(dm_rect.left() + 31.0, dm_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            if dark { "Light" } else { "Dark" },
                            egui::FontId::proportional(12.5),
                            theme::text_primary(),
                        );
                        if dm_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(if dark {
                                "Switch to Light Mode"
                            } else {
                                "Switch to Dark Mode"
                            })
                            .clicked()
                        {
                            self.dark_mode = !self.dark_mode;
                            theme::apply_theme(ui.ctx(), self.dark_mode);
                        }

                        // Built-In Guitar Tuner button!
                        let tuner_btn = egui::Button::new(
                            RichText::new(if self.tuner.open { "Tuner: ON" } else { "Tuner" })
                                .size(12.5)
                                .strong()
                                .color(if self.tuner.open {
                                    Color32::WHITE
                                } else {
                                    theme::adaptive(
                                        Color32::from_rgb(0x0F, 0x76, 0x6E),
                                        Color32::from_rgb(0x5E, 0xEA, 0xD4),
                                    )
                                }),
                        )
                        .fill(if self.tuner.open {
                            Color32::from_rgb(0x0D, 0x94, 0x88)
                        } else {
                            theme::adaptive(
                                Color32::from_rgb(0xCC, 0xFB, 0xF1),
                                Color32::from_rgb(0x13, 0x4E, 0x4A),
                            )
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            theme::adaptive(
                                Color32::from_rgb(0x5E, 0xEA, 0xD4),
                                Color32::from_rgb(0x0F, 0x76, 0x6E),
                            ),
                        ))
                        .corner_radius(CornerRadius::same(10))
                        .min_size(egui::vec2(72.0, 30.0));
                        if ui
                            .add(tuner_btn)
                            .on_hover_text("Open the built-in Guitar Tuner (E A D G B E)")
                            .clicked()
                        {
                            self.tuner.open = !self.tuner.open;
                            if !self.tuner.open {
                                self.tuner.clear();
                            }
                        }

                        // In-App Upgrade Button (shown automatically when a newer release exists)
                        if let Some(update_info) = self.available_update.clone() {
                            let upgrading = self.upgrade_rx.is_some();
                            let up_label = if upgrading {
                                "Upgrading...".to_string()
                            } else {
                                format!("Upgrade v{}", update_info.version)
                            };
                            let up_btn = egui::Button::new(
                                RichText::new(up_label)
                                    .size(12.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(if upgrading {
                                theme::AMBER
                            } else {
                                theme::PLAY_GREEN
                            })
                            .corner_radius(CornerRadius::same(10))
                            .min_size(egui::vec2(108.0, 30.0));
                            if ui
                                .add_enabled(!busy && !upgrading, up_btn)
                                .on_hover_text(format!(
                                    "Download and install StrumBox v{} automatically",
                                    update_info.version
                                ))
                                .clicked()
                            {
                                self.stop_all();
                                self.status_notice = Some(format!(
                                    "Downloading & installing StrumBox v{}...",
                                    update_info.version
                                ));
                                self.upgrade_rx =
                                    Some(updater::spawn_perform_upgrade(update_info));
                            }
                        }
                    });
                });

                ui.add_space(8.0);

                // Row 2: Guitar Input Card (with Mute!) + Speakers Card (with Mute!) + Live Meter
                let in_infos = self.audio.input_device_infos();
                let out_infos = self.audio.output_device_infos();
                let sel_in = self.audio.selected_input_index();
                let sel_out = self.audio.selected_output_index();
                let mode = self.audio.channel_mode();
                const GEAR_CARD_INNER_HEIGHT: f32 = 86.0;
                let row_right = ui.max_rect().right();

                ui.horizontal_top(|ui| {
                    ui.spacing_mut().interact_size.y = 24.0;
                    ui.spacing_mut().item_spacing.y = 5.0;

                    // Guitar Input Card
                    egui::Frame::new()
                        .fill(theme::canvas_bg())
                        .stroke(Stroke::new(
                            1.0_f32,
                            if input_muted {
                                theme::clip_border()
                            } else {
                                theme::light_border()
                            },
                        ))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_height(GEAR_CARD_INNER_HEIGHT);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 5.0;
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("Guitar Input")
                                            .size(12.0)
                                            .strong()
                                            .color(theme::text_muted()),
                                    );
                                    if let Some(idx) = sel_in {
                                        if in_infos.get(idx).map(|d| d.is_focusrite).unwrap_or(false)
                                        {
                                            ui.label(
                                                RichText::new("Focusrite")
                                                    .size(11.5)
                                                    .strong()
                                                    .color(Color32::from_rgb(0x04, 0x78, 0x57)),
                                            );
                                        }
                                    }

                                    // Input Mute button!
                                    let in_mute_btn = egui::Button::new(
                                        RichText::new(if input_muted { "Muted" } else { "Mute" })
                                            .size(11.0)
                                            .strong()
                                            .color(if input_muted {
                                                Color32::WHITE
                                            } else {
                                                theme::text_secondary()
                                            }),
                                    )
                                    .fill(if input_muted {
                                        theme::RECORD_RED
                                    } else {
                                        theme::subtle_bg()
                                    })
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(egui::vec2(48.0, 20.0));
                                    if ui
                                        .add(in_mute_btn)
                                        .on_hover_text("Mute / unmute the guitar input signal")
                                        .clicked()
                                    {
                                        self.audio.set_input_muted(!input_muted);
                                    }

                                    if ui
                                        .add_enabled(
                                            !busy,
                                            egui::Button::new(
                                                RichText::new("Refresh")
                                                    .size(11.0)
                                                    .strong()
                                                    .color(theme::text_secondary()),
                                            )
                                            .fill(theme::subtle_bg())
                                            .corner_radius(CornerRadius::same(6))
                                            .min_size(egui::vec2(52.0, 20.0)),
                                        )
                                        .on_hover_text(
                                            "Rescan devices if you just plugged in your Focusrite",
                                        )
                                        .clicked()
                                    {
                                        self.audio.refresh_devices();
                                        self.mix_dirty = true;
                                        self.status_notice = Some("Refreshed audio devices!".into());
                                    }
                                });

                                let selected_in_name = sel_in
                                    .and_then(|i| in_infos.get(i))
                                    .map(|d| d.name.as_str())
                                    .unwrap_or("No input found");

                                let mut new_in = sel_in;
                                egui::ComboBox::from_id_salt("guitar_input_combo")
                                    .width(245.0)
                                    .selected_text(selected_in_name)
                                    .show_ui(ui, |ui| {
                                        for (i, dev) in in_infos.iter().enumerate() {
                                            let label = if dev.is_focusrite {
                                                format!("* {}", dev.name)
                                            } else {
                                                dev.name.clone()
                                            };
                                            if ui
                                                .selectable_label(sel_in == Some(i), label)
                                                .clicked()
                                            {
                                                new_in = Some(i);
                                            }
                                        }
                                    });
                                if let Some(idx) = new_in {
                                    if sel_in != Some(idx) {
                                        self.audio.select_input(idx);
                                    }
                                }

                                ui.add_space(4.0);

                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("Plug:")
                                            .size(12.0)
                                            .strong()
                                            .color(theme::text_muted()),
                                    );
                                    for ch_mode in [
                                        InputChannelMode::Input1,
                                        InputChannelMode::Input2,
                                        InputChannelMode::Both,
                                    ] {
                                        let active = mode == ch_mode;
                                        let btn = egui::Button::new(
                                            RichText::new(ch_mode.label())
                                                .size(12.0)
                                                .strong()
                                                .color(if active {
                                                    Color32::WHITE
                                                } else {
                                                    theme::text_secondary()
                                                }),
                                        )
                                        .fill(if active {
                                            theme::SKY_BLUE
                                        } else {
                                            theme::subtle_bg()
                                        })
                                        .corner_radius(CornerRadius::same(8))
                                        .min_size(egui::vec2(44.0, 24.0));

                                        if ui.add(btn).clicked() {
                                            self.audio.set_channel_mode(ch_mode);
                                        }
                                    }
                                    ui.label(
                                        RichText::new(mode.hint())
                                            .size(11.5)
                                            .color(Color32::from_rgb(0x02, 0x84, 0xC7)),
                                    );
                                });
                            });
                        });

                    // Speakers Output Card (with Playback Mute!)
                    egui::Frame::new()
                        .fill(theme::canvas_bg())
                        .stroke(Stroke::new(
                            1.0_f32,
                            if output_muted {
                                theme::clip_border()
                            } else {
                                theme::light_border()
                            },
                        ))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_height(GEAR_CARD_INNER_HEIGHT);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 5.0;
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("Speakers (Playback)")
                                            .size(12.0)
                                            .strong()
                                            .color(theme::text_muted()),
                                    );

                                    // Master Playback Mute button!
                                    let out_mute_btn = egui::Button::new(
                                        RichText::new(if output_muted { "Muted" } else { "Mute" })
                                            .size(11.0)
                                            .strong()
                                            .color(if output_muted {
                                                Color32::WHITE
                                            } else {
                                                theme::text_secondary()
                                            }),
                                    )
                                    .fill(if output_muted {
                                        theme::RECORD_RED
                                    } else {
                                        theme::subtle_bg()
                                    })
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(egui::vec2(48.0, 20.0));
                                    if ui
                                        .add(out_mute_btn)
                                        .on_hover_text("Mute / unmute all speaker playback")
                                        .clicked()
                                    {
                                        self.audio.set_output_muted(!output_muted);
                                    }
                                });

                                let selected_out_name = sel_out
                                    .and_then(|i| out_infos.get(i))
                                    .map(|d| d.name.as_str())
                                    .unwrap_or("No speakers found");

                                let mut new_out = sel_out;
                                egui::ComboBox::from_id_salt("speakers_output_combo")
                                    .width(235.0)
                                    .selected_text(selected_out_name)
                                    .show_ui(ui, |ui| {
                                        for (i, dev) in out_infos.iter().enumerate() {
                                            let label = if dev.is_default {
                                                format!("{} (Default)", dev.name)
                                            } else {
                                                dev.name.clone()
                                            };
                                            if ui
                                                .selectable_label(sel_out == Some(i), label)
                                                .clicked()
                                            {
                                                new_out = Some(i);
                                            }
                                        }
                                    });
                                if let Some(idx) = new_out {
                                    if sel_out != Some(idx) {
                                        self.audio.select_output(idx);
                                        self.mix_dirty = true;
                                    }
                                }
                                ui.add_space(4.0);
                                let rate_str = if output_muted {
                                    "Speakers muted — click Muted to unmute".to_string()
                                } else {
                                    format!(
                                        "In: {}  •  Out: {}",
                                        self.audio
                                            .input_rate
                                            .map(|r| format!("{:.1}k", r as f32 / 1000.0))
                                            .unwrap_or_else(|| "—".into()),
                                        self.audio
                                            .output_rate
                                            .map(|r| format!("{:.1}k", r as f32 / 1000.0))
                                            .unwrap_or_else(|| "—".into()),
                                    )
                                };
                                ui.label(
                                    RichText::new(rate_str)
                                        .size(11.5)
                                        .color(if output_muted {
                                            theme::clip_text()
                                        } else {
                                            theme::text_muted()
                                        }),
                                );
                            });
                        });

                    // Live Guitar Input Meter (sized cleanly to remaining row width)
                    let meter_inner_w = (row_right - ui.cursor().left() - 26.0).clamp(180.0, 440.0);
                    self.meter.show(
                        ui,
                        self.audio.input_rate.is_some() && !input_muted,
                        meter_inner_w,
                        GEAR_CARD_INNER_HEIGHT,
                    );
                });
            });
    }

    fn show_transport_bar(&mut self, ui: &mut egui::Ui) {
        let is_recording = self.audio.is_recording();
        let is_counting_in = self.audio.is_counting_in();
        let busy_recording = is_recording || is_counting_in;
        let busy = busy_recording || self.is_worker_busy();
        let is_playing = self.audio.is_playing();
        let display_frames = self.current_playhead();

        egui::Frame::new()
            .fill(theme::transport_bg())
            .stroke(Stroke::new(1.0_f32, theme::light_border()))
            .inner_margin(egui::Margin::symmetric(18, 10))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    // Rewind
                    let rewind_btn = egui::Button::new(
                        RichText::new("|<<")
                            .size(14.5)
                            .strong()
                            .color(theme::text_primary()),
                    )
                    .fill(theme::subtle_bg())
                    .corner_radius(CornerRadius::same(14))
                    .min_size(egui::vec2(44.0, 40.0));
                    if ui
                        .add_enabled(!busy, rewind_btn)
                        .on_hover_text("Rewind to Bar 1 (Up Arrow)")
                        .clicked()
                    {
                        self.audio.seek_playback(0);
                    }

                    // Giant Green Play button
                    let play_label = if is_playing { "Playing" } else { "Play" };
                    let play_btn = egui::Button::new(
                        RichText::new(play_label)
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(if is_playing {
                        Color32::from_rgb(0x05, 0x96, 0x69)
                    } else {
                        theme::PLAY_GREEN
                    })
                    .corner_radius(CornerRadius::same(14))
                    .min_size(egui::vec2(82.0, 40.0));
                    if ui
                        .add_enabled(!busy, play_btn)
                        .on_hover_text("Play all audible tracks (Space)")
                        .clicked()
                    {
                        if is_playing {
                            self.stop_all();
                        } else {
                            self.start_playback();
                        }
                    }

                    // Giant Red Record button
                    let rec_label = if is_counting_in {
                        "● Count-In"
                    } else if is_recording {
                        "● Recording"
                    } else {
                        "● Record"
                    };
                    let rec_btn = egui::Button::new(
                        RichText::new(rec_label)
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(if busy_recording {
                        Color32::from_rgb(0xB9, 0x1C, 0x1C)
                    } else {
                        theme::RECORD_RED
                    })
                    .corner_radius(CornerRadius::same(14))
                    .min_size(egui::vec2(104.0, 40.0));
                    if ui
                        .add_enabled(!self.is_worker_busy(), rec_btn)
                        .on_hover_text("Record on the highlighted guitar lane")
                        .clicked()
                    {
                        if busy_recording {
                            self.stop_all();
                        } else {
                            self.start_recording();
                        }
                    }

                    // Stop button
                    let stop_btn = egui::Button::new(
                        RichText::new("■ Stop")
                            .size(13.5)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(theme::STOP_SLATE)
                    .corner_radius(CornerRadius::same(14))
                    .min_size(egui::vec2(70.0, 40.0));
                    if ui.add(stop_btn).clicked() {
                        self.stop_all();
                    }

                    // Undo button
                    let can_undo = self.project.can_undo() && !busy;
                    let undo_tip = self
                        .project
                        .next_undo_label()
                        .map(|d| format!("Undo {d} (Ctrl+Z)"))
                        .unwrap_or_else(|| "Nothing to undo yet".into());
                    let undo_btn = egui::Button::new(
                        RichText::new("Undo")
                            .size(12.5)
                            .strong()
                            .color(if can_undo {
                                theme::text_primary()
                            } else {
                                theme::text_muted()
                            }),
                    )
                    .fill(theme::subtle_bg())
                    .corner_radius(CornerRadius::same(14))
                    .min_size(egui::vec2(54.0, 40.0));
                    if ui
                        .add_enabled(can_undo, undo_btn)
                        .on_hover_text(undo_tip)
                        .clicked()
                    {
                        self.trigger_undo();
                    }

                    // Digital Playful Readout + Beat Pulse Dot
                    egui::Frame::new()
                        .fill(theme::READOUT_BG)
                        .corner_radius(CornerRadius::same(14))
                        .inner_margin(egui::Margin::symmetric(11, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(Self::format_time(display_frames))
                                        .size(14.0)
                                        .monospace()
                                        .strong()
                                        .color(theme::READOUT_CYAN),
                                );
                                ui.label(
                                    RichText::new("•")
                                        .size(14.0)
                                        .color(theme::text_muted()),
                                );
                                ui.label(
                                    RichText::new(self.format_bar_beat(display_frames))
                                        .size(14.0)
                                        .monospace()
                                        .strong()
                                        .color(theme::READOUT_YELLOW),
                                );

                                let (dot_rect, _) = ui.allocate_exact_size(
                                    egui::vec2(12.0, 12.0),
                                    egui::Sense::hover(),
                                );
                                let dot_color = if let Some(b) = self.audio.countin_beat() {
                                    if b == 1 {
                                        theme::READOUT_YELLOW
                                    } else {
                                        theme::AMBER
                                    }
                                } else if (is_playing || is_recording) && self.project.click_enabled
                                {
                                    let fpb = Metronome::frames_per_beat(self.project.bpm);
                                    let beat_frac = (display_frames as f64 % fpb) / fpb;
                                    let beat_num = Metronome::beat_in_bar(
                                        display_frames as f64,
                                        self.project.bpm,
                                    );
                                    if beat_frac < 0.25 {
                                        if beat_num == 1 {
                                            theme::READOUT_YELLOW
                                        } else {
                                            theme::PLAY_GREEN
                                        }
                                    } else {
                                        Color32::from_rgb(0x33, 0x41, 0x55)
                                    }
                                } else {
                                    Color32::from_rgb(0x33, 0x41, 0x55)
                                };
                                ui.painter()
                                    .circle_filled(dot_rect.center(), 5.0, dot_color);
                            });
                        });

                    // Metronome Click ON/OFF
                    let click_on = self.project.click_enabled;
                    let click_btn = egui::Button::new(
                        RichText::new(if click_on { "Click: ON" } else { "Click: OFF" })
                            .size(12.0)
                            .strong()
                            .color(if click_on {
                                Color32::from_rgb(0xB4, 0x53, 0x09)
                            } else {
                                theme::text_muted()
                            }),
                    )
                    .fill(if click_on {
                        Color32::from_rgb(0xFE, 0xF3, 0xC7)
                    } else {
                        theme::card_bg()
                    })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if click_on {
                            Color32::from_rgb(0xFC, 0xD3, 0x4D)
                        } else {
                            theme::border_color()
                        },
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(egui::vec2(74.0, 32.0));
                    if ui
                        .add(click_btn)
                        .on_hover_text("Toggle the steady metronome click during Play & Record")
                        .clicked()
                    {
                        self.project.click_enabled = !self.project.click_enabled;
                        self.project.dirty = true;
                        self.sync_metronome_to_audio();
                    }

                    // BPM Stepper
                    let mut bpm_changed = false;
                    egui::Frame::new()
                        .fill(theme::card_bg())
                        .stroke(Stroke::new(1.0_f32, theme::border_color()))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(egui::Margin::symmetric(3, 2))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                if ui
                                    .add(
                                        egui::Button::new(RichText::new("-").size(13.5).strong())
                                            .fill(theme::subtle_bg())
                                            .corner_radius(CornerRadius::same(7))
                                            .min_size(egui::vec2(22.0, 26.0)),
                                    )
                                    .on_hover_text("Slower (-5 BPM)")
                                    .clicked()
                                {
                                    self.project.bpm = self.project.bpm.saturating_sub(5).max(60);
                                    bpm_changed = true;
                                }

                                let prev_bpm = self.project.bpm;
                                ui.add(
                                    egui::DragValue::new(&mut self.project.bpm)
                                        .range(60..=180)
                                        .speed(0.4)
                                        .suffix(" BPM"),
                                )
                                .on_hover_text("Drag or click to change tempo (60-180 BPM)");
                                if self.project.bpm != prev_bpm {
                                    bpm_changed = true;
                                }

                                if ui
                                    .add(
                                        egui::Button::new(RichText::new("+").size(13.5).strong())
                                            .fill(theme::subtle_bg())
                                            .corner_radius(CornerRadius::same(7))
                                            .min_size(egui::vec2(22.0, 26.0)),
                                    )
                                    .on_hover_text("Faster (+5 BPM)")
                                    .clicked()
                                {
                                    self.project.bpm = (self.project.bpm + 5).min(180);
                                    bpm_changed = true;
                                }
                            });
                        });
                    if bpm_changed {
                        self.project.dirty = true;
                        self.sync_metronome_to_audio();
                    }

                    // Count-In Toggle
                    let ci_on = self.project.count_in_enabled;
                    let ci_btn = egui::Button::new(
                        RichText::new(if ci_on { "Count-In" } else { "No Count" })
                            .size(12.0)
                            .strong()
                            .color(if ci_on {
                                theme::adaptive(
                                    Color32::from_rgb(0x6D, 0x28, 0xD9),
                                    Color32::from_rgb(0xC4, 0xB5, 0xFD),
                                )
                            } else {
                                theme::text_muted()
                            }),
                    )
                    .fill(if ci_on {
                        theme::adaptive(
                            Color32::from_rgb(0xED, 0xE9, 0xFE),
                            Color32::from_rgb(0x2E, 0x10, 0x65),
                        )
                    } else {
                        theme::card_bg()
                    })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if ci_on {
                            theme::adaptive(
                                Color32::from_rgb(0xC4, 0xB5, 0xFD),
                                Color32::from_rgb(0x6D, 0x28, 0xD9),
                            )
                        } else {
                            theme::border_color()
                        },
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(egui::vec2(74.0, 32.0));
                    if ui
                        .add(ci_btn)
                        .on_hover_text("Plays 4 beats (1 - 2 - 3 - 4!) before recording starts")
                        .clicked()
                    {
                        self.project.count_in_enabled = !self.project.count_in_enabled;
                        self.project.dirty = true;
                    }

                    // A-B Loop Section Toggle + Bar Range Steppers!
                    let loop_on = self.project.loop_enabled;
                    let mut loop_changed = false;
                    let loop_btn = egui::Button::new(
                        RichText::new(if loop_on { "Loop: ON" } else { "Loop" })
                            .size(12.0)
                            .strong()
                            .color(if loop_on {
                                Color32::WHITE
                            } else {
                                theme::adaptive(
                                    Color32::from_rgb(0x04, 0x78, 0x57),
                                    Color32::from_rgb(0x6E, 0xE7, 0xB7),
                                )
                            }),
                    )
                    .fill(if loop_on {
                        theme::PLAY_GREEN
                    } else {
                        theme::adaptive(
                            Color32::from_rgb(0xEC, 0xFD, 0xF5),
                            Color32::from_rgb(0x06, 0x4E, 0x3B),
                        )
                    })
                    .stroke(Stroke::new(
                        1.0_f32,
                        theme::adaptive(
                            Color32::from_rgb(0x6E, 0xE7, 0xB7),
                            Color32::from_rgb(0x04, 0x78, 0x57),
                        ),
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(egui::vec2(68.0, 32.0));
                    if ui
                        .add(loop_btn)
                        .on_hover_text("Loop a section of bars endlessly to practice solos or jam!")
                        .clicked()
                    {
                        self.project.loop_enabled = !self.project.loop_enabled;
                        loop_changed = true;
                    }

                    if self.project.loop_enabled {
                        egui::Frame::new()
                            .fill(theme::adaptive(
                                Color32::from_rgb(0xEC, 0xFD, 0xF5),
                                Color32::from_rgb(0x06, 0x4E, 0x3B),
                            ))
                            .stroke(Stroke::new(
                                1.0_f32,
                                theme::adaptive(
                                    Color32::from_rgb(0x6E, 0xE7, 0xB7),
                                    Color32::from_rgb(0x04, 0x78, 0x57),
                                ),
                            ))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(egui::Margin::symmetric(6, 3))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    let prev_s = self.project.loop_start_bar;
                                    let prev_e = self.project.loop_end_bar;
                                    ui.add(
                                        egui::DragValue::new(&mut self.project.loop_start_bar)
                                            .range(1..=64)
                                            .speed(0.1)
                                            .prefix("Bar "),
                                    )
                                    .on_hover_text("Loop start bar");
                                    ui.label(
                                        RichText::new("to").size(11.5).color(theme::adaptive(
                                            Color32::from_rgb(0x04, 0x78, 0x57),
                                            Color32::from_rgb(0x6E, 0xE7, 0xB7),
                                        )),
                                    );
                                    ui.add(
                                        egui::DragValue::new(&mut self.project.loop_end_bar)
                                            .range(2..=65)
                                            .speed(0.1)
                                            .prefix("Bar "),
                                    )
                                    .on_hover_text("Loop end bar (exclusive)");

                                    if self.project.loop_start_bar >= self.project.loop_end_bar {
                                        if self.project.loop_start_bar != prev_s {
                                            self.project.loop_end_bar =
                                                self.project.loop_start_bar + 1;
                                        } else {
                                            self.project.loop_start_bar =
                                                self.project.loop_end_bar.saturating_sub(1).max(1);
                                        }
                                    }
                                    if self.project.loop_start_bar != prev_s
                                        || self.project.loop_end_bar != prev_e
                                    {
                                        loop_changed = true;
                                    }
                                });
                            });
                    }
                    if loop_changed {
                        self.project.dirty = true;
                        self.sync_loop_to_audio();
                    }

                    // Snap-to-Beat Toggle
                    let snap_on = self.project.snap_to_beat;
                    let snap_btn = egui::Button::new(
                        RichText::new(if snap_on { "Snap" } else { "Free" })
                            .size(12.0)
                            .strong()
                            .color(if snap_on {
                                theme::adaptive(
                                    Color32::from_rgb(0x03, 0x69, 0xA1),
                                    Color32::from_rgb(0x7D, 0xD3, 0xFC),
                                )
                            } else {
                                theme::text_muted()
                            }),
                    )
                    .fill(if snap_on {
                        theme::adaptive(
                            Color32::from_rgb(0xE0, 0xF2, 0xFE),
                            Color32::from_rgb(0x0C, 0x4A, 0x6E),
                        )
                    } else {
                        theme::card_bg()
                    })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if snap_on {
                            theme::adaptive(
                                Color32::from_rgb(0x7D, 0xD3, 0xFC),
                                Color32::from_rgb(0x03, 0x69, 0xA1),
                            )
                        } else {
                            theme::border_color()
                        },
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(egui::vec2(54.0, 32.0));
                    if ui
                        .add(snap_btn)
                        .on_hover_text(
                            "Free slide or snap clips to beat lines while dragging/cropping (hold Shift to temporarily toggle)",
                        )
                        .clicked()
                    {
                        self.project.snap_to_beat = !self.project.snap_to_beat;
                    }

                    // Split Clip at Playhead Button (S key)
                    let split_btn = egui::Button::new(
                        RichText::new("Split")
                            .size(12.0)
                            .strong()
                            .color(theme::adaptive(
                                Color32::from_rgb(0xB4, 0x53, 0x09),
                                Color32::from_rgb(0xFD, 0xE6, 0x8A),
                            )),
                    )
                    .fill(theme::adaptive(
                        Color32::from_rgb(0xFE, 0xF3, 0xC7),
                        Color32::from_rgb(0x45, 0x1A, 0x03),
                    ))
                    .stroke(Stroke::new(
                        1.0_f32,
                        theme::adaptive(
                            Color32::from_rgb(0xFC, 0xD3, 0x4D),
                            Color32::from_rgb(0xB4, 0x53, 0x09),
                        ),
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(egui::vec2(52.0, 32.0));
                    if ui
                        .add_enabled(!busy && self.project.has_any_audio(), split_btn)
                        .on_hover_text("Split the clip under the red playhead into 2 clips (S key)")
                        .clicked()
                    {
                        self.trigger_split_at_playhead();
                    }

                    // Sync Offset Button
                    let sync_btn = egui::Button::new(
                        RichText::new(format!("Sync {}ms", self.project.sync_offset_ms))
                            .size(11.5)
                            .strong()
                            .color(if self.show_sync_window {
                                Color32::WHITE
                            } else {
                                theme::text_secondary()
                            }),
                    )
                    .fill(if self.show_sync_window {
                        theme::SKY_BLUE
                    } else {
                        theme::subtle_bg()
                    })
                    .corner_radius(CornerRadius::same(10))
                    .min_size(egui::vec2(74.0, 32.0));
                    if ui
                        .add(sync_btn)
                        .on_hover_text("Adjust WASAPI overdub timing alignment")
                        .clicked()
                    {
                        self.show_sync_window = !self.show_sync_window;
                    }
                });
            });
    }

    fn show_sync_offset_window(&mut self, ctx: &egui::Context) {
        if !self.show_sync_window {
            return;
        }
        let mut open = self.show_sync_window;
        let can_calibrate = !self.audio.is_recording()
            && !self.audio.is_counting_in()
            && !self.is_worker_busy()
            && !self.calibrating
            && !self.audio.is_input_muted()
            && !self.audio.is_output_muted();

        egui::Window::new("Overdub Sync Offset")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(370.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Because your Focusrite input and PC speakers run separately over WASAPI, StrumBox nudges each new take earlier by this amount so your guitar lines up tightly with earlier tracks.",
                    )
                    .size(12.5)
                    .color(theme::text_secondary()),
                );
                ui.add_space(10.0);

                // 3-Second Auto-Sync Calibration Wizard Card
                egui::Frame::new()
                    .fill(theme::subtle_bg())
                    .stroke(Stroke::new(1.0_f32, theme::border_color()))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("Auto-Sync Calibration Wizard (3 sec)")
                                .size(13.0)
                                .strong()
                                .color(theme::text_primary()),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "Turn your speakers up a little (or hold headphones near your guitar pickup / mic), stay quiet, and click Start — StrumBox will play 3 test clicks and measure the exact delay automatically.",
                            )
                            .size(11.5)
                            .color(theme::text_muted()),
                        );
                        ui.add_space(8.0);

                        if self.calibrating {
                            let prog = (self.calib_samples.len() as f32
                                / CALIB_TOTAL_FRAMES as f32)
                                .clamp(0.0, 1.0);
                            ui.add(
                                egui::ProgressBar::new(prog)
                                    .text("Listening for 3 test clicks... stay quiet!")
                                    .animate(true),
                            );
                            ui.add_space(4.0);
                            if ui.button("Cancel").clicked() {
                                self.stop_all();
                                self.calib_feedback =
                                    Some((false, "Calibration cancelled.".into()));
                            }
                        } else {
                            let cal_btn = egui::Button::new(
                                RichText::new("Start 3-Second Auto-Calibrate")
                                    .size(12.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(theme::PLAY_GREEN)
                            .corner_radius(CornerRadius::same(9))
                            .min_size(egui::vec2(210.0, 30.0));
                            if ui
                                .add_enabled(can_calibrate, cal_btn)
                                .on_hover_text(
                                    "Unmute both Guitar Input and Speakers before calibrating",
                                )
                                .clicked()
                            {
                                self.calib_samples.clear();
                                self.calib_feedback = None;
                                match self.audio.start_calibration() {
                                    Ok(()) => {
                                        self.calibrating = true;
                                    }
                                    Err(e) => {
                                        self.calib_feedback = Some((false, e));
                                    }
                                }
                            }
                        }

                        if let Some((ok, msg)) = &self.calib_feedback {
                            ui.add_space(6.0);
                            let (bg, fg) = if *ok {
                                (
                                    theme::adaptive(
                                        Color32::from_rgb(0xD1, 0xFA, 0xE5),
                                        Color32::from_rgb(0x06, 0x4E, 0x3B),
                                    ),
                                    theme::adaptive(
                                        Color32::from_rgb(0x04, 0x78, 0x57),
                                        Color32::from_rgb(0x6E, 0xE7, 0xB7),
                                    ),
                                )
                            } else {
                                (
                                    theme::adaptive(
                                        Color32::from_rgb(0xFE, 0xF3, 0xC7),
                                        Color32::from_rgb(0x45, 0x1A, 0x03),
                                    ),
                                    theme::adaptive(
                                        Color32::from_rgb(0xB4, 0x53, 0x09),
                                        Color32::from_rgb(0xFD, 0xE6, 0x8A),
                                    ),
                                )
                            };
                            egui::Frame::new()
                                .fill(bg)
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(egui::Margin::symmetric(8, 5))
                                .show(ui, |ui| {
                                    ui.label(RichText::new(msg).size(11.5).strong().color(fg));
                                });
                        }
                    });

                ui.add_space(10.0);

                let prev_sync = self.project.sync_offset_ms;
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Manual nudge:")
                            .size(13.0)
                            .strong()
                            .color(theme::text_primary()),
                    );
                    ui.add(
                        egui::Slider::new(&mut self.project.sync_offset_ms, 0..=150)
                            .suffix(" ms"),
                    );
                });
                if self.project.sync_offset_ms != prev_sync {
                    self.project.dirty = true;
                }

                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Tip: If Track 2 sounds slightly late compared to Track 1 or the click, turn this up (e.g. 45-65 ms). If it sounds early, turn it down.",
                    )
                    .size(11.5)
                    .color(theme::text_muted()),
                );

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Reset to 35 ms").clicked() {
                        self.project.sync_offset_ms = 35;
                        self.project.dirty = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Done").clicked() {
                            self.show_sync_window = false;
                        }
                    });
                });
            });
        if !open {
            if self.calibrating {
                self.stop_all();
            }
            self.show_sync_window = false;
        }
    }

    fn show_section_marker_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut bar) = self.marker_dialog_bar else {
            return;
        };
        let mut open = true;
        let mut chosen: Option<(usize, String, usize)> = None;

        egui::Window::new("Add Song Section Marker")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, -20.0))
            .default_width(340.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Place at:")
                            .size(13.0)
                            .strong()
                            .color(theme::text_primary()),
                    );
                    ui.add(
                        egui::DragValue::new(&mut bar)
                            .range(1..=128)
                            .speed(0.1)
                            .prefix("Bar "),
                    );
                });
                self.marker_dialog_bar = Some(bar);

                ui.add_space(8.0);
                ui.label(
                    RichText::new("Quick presets:")
                        .size(12.0)
                        .color(theme::text_muted()),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for &(label, col_idx) in &SECTION_PRESETS {
                        let col = palette_color(col_idx);
                        let btn = egui::Button::new(
                            RichText::new(label)
                                .size(12.5)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(col.accent)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(egui::vec2(68.0, 28.0));
                        if ui.add(btn).clicked() {
                            chosen = Some((bar, label.to_string(), col_idx));
                        }
                    }
                });

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Or custom:")
                            .size(12.0)
                            .color(theme::text_muted()),
                    );
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.marker_custom_label)
                            .desired_width(140.0)
                            .hint_text("e.g. Breakdown"),
                    );
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let custom_trimmed = self.marker_custom_label.trim().to_string();
                    if (ui
                        .add_enabled(
                            !custom_trimmed.is_empty(),
                            egui::Button::new(
                                RichText::new("Add")
                                    .size(12.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(theme::SKY_BLUE)
                            .corner_radius(CornerRadius::same(7)),
                        )
                        .clicked()
                        || enter)
                        && !custom_trimmed.is_empty()
                    {
                        chosen = Some((bar, custom_trimmed, self.project.sections.len()));
                    }
                });
            });

        if let Some((b, label, col_idx)) = chosen {
            let msg = self.project.add_section_marker(b, label, col_idx);
            self.status_notice = Some(msg);
            self.marker_custom_label.clear();
            self.marker_dialog_bar = None;
        } else if !open {
            self.marker_dialog_bar = None;
        }
    }

    fn show_unsaved_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(action) = self.pending_confirm else {
            return;
        };

        let prompt = match action {
            PendingAction::NewSong => {
                "You have unsaved recordings! Want to save your song before starting a new one?"
            }
            PendingAction::OpenSong => {
                "You have unsaved recordings! Want to save this song before opening another one?"
            }
        };

        let mut choice: Option<&str> = None;

        egui::Window::new("Save Your Song First?")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .default_width(360.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(prompt)
                        .size(13.5)
                        .color(theme::text_primary()),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Save First")
                                    .size(13.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(theme::PLAY_GREEN)
                            .corner_radius(CornerRadius::same(10))
                            .min_size(egui::vec2(96.0, 34.0)),
                        )
                        .clicked()
                    {
                        choice = Some("save");
                    }

                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Don't Save")
                                    .size(13.0)
                                    .strong()
                                    .color(theme::clip_text()),
                            )
                            .fill(theme::clip_bg())
                            .corner_radius(CornerRadius::same(10))
                            .min_size(egui::vec2(96.0, 34.0)),
                        )
                        .clicked()
                    {
                        choice = Some("discard");
                    }

                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Cancel")
                                    .size(13.0)
                                    .strong()
                                    .color(theme::text_secondary()),
                            )
                            .fill(theme::subtle_bg())
                            .corner_radius(CornerRadius::same(10))
                            .min_size(egui::vec2(80.0, 34.0)),
                        )
                        .clicked()
                    {
                        choice = Some("cancel");
                    }
                });
            });

        match choice {
            Some("save") => {
                self.pending_confirm = None;
                self.save_song(false, Some(action));
            }
            Some("discard") => {
                self.pending_confirm = None;
                match action {
                    PendingAction::NewSong => self.execute_new_song(),
                    PendingAction::OpenSong => self.open_song_dialog(),
                }
            }
            Some("cancel") => {
                self.pending_confirm = None;
            }
            _ => {}
        }
    }

    fn show_countin_overlay(&mut self, ctx: &egui::Context) {
        let Some(beat) = self.audio.countin_beat() else {
            return;
        };

        let mut cancel_clicked = false;

        let screen = ctx.screen_rect();
        let scrim_painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("countin_scrim"),
        ));
        scrim_painter.rect_filled(
            screen,
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(0x0F, 0x17, 0x2A, 95),
        );

        egui::Area::new(egui::Id::new("countin_overlay_card"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 20.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(theme::card_bg())
                    .stroke(Stroke::new(4.0_f32, theme::AMBER))
                    .corner_radius(CornerRadius::same(24))
                    .inner_margin(egui::Margin::symmetric(44, 26))
                    .show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("GET READY TO PLAY!")
                                    .size(14.0)
                                    .strong()
                                    .color(Color32::from_rgb(0xB4, 0x53, 0x09)),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!("{beat}"))
                                    .size(76.0)
                                    .strong()
                                    .color(theme::RECORD_RED),
                            );
                            ui.add_space(6.0);

                            let (dots_rect, _) = ui.allocate_exact_size(
                                egui::vec2(100.0, 18.0),
                                egui::Sense::hover(),
                            );
                            let p = ui.painter();
                            for i in 1..=4u8 {
                                let cx = dots_rect.left() + 14.0 + (i - 1) as f32 * 24.0;
                                let col = if i <= beat {
                                    theme::AMBER
                                } else {
                                    theme::light_border()
                                };
                                p.circle_filled(egui::pos2(cx, dots_rect.center().y), 7.0, col);
                            }

                            ui.add_space(12.0);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Cancel")
                                            .size(12.5)
                                            .strong()
                                            .color(theme::text_secondary()),
                                    )
                                    .fill(theme::subtle_bg())
                                    .corner_radius(CornerRadius::same(10))
                                    .min_size(egui::vec2(88.0, 30.0)),
                                )
                                .clicked()
                            {
                                cancel_clicked = true;
                            }
                        });
                    });
            });

        if cancel_clicked {
            self.stop_all();
        }
        let _ = StrokeKind::Inside;
    }

    /// Paint a crisp vector speaker-with-X icon for the track Mute button.
    fn paint_mute_icon(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
        let c = rect.center();
        // Speaker base + cone (left side)
        let body = egui::Rect::from_min_max(
            egui::pos2(c.x - 6.2, c.y - 2.2),
            egui::pos2(c.x - 3.6, c.y + 2.2),
        );
        painter.rect_filled(body, CornerRadius::same(1), color);

        let cone = vec![
            egui::pos2(c.x - 3.8, c.y - 2.2),
            egui::pos2(c.x + 0.2, c.y - 5.2),
            egui::pos2(c.x + 0.2, c.y + 5.2),
            egui::pos2(c.x - 3.8, c.y + 2.2),
        ];
        painter.add(egui::Shape::convex_polygon(cone, color, Stroke::NONE));

        // Crisp "X" mute mark (right side)
        let x_stroke = Stroke::new(1.6_f32, color);
        painter.line_segment(
            [
                egui::pos2(c.x + 2.4, c.y - 2.4),
                egui::pos2(c.x + 6.4, c.y + 2.4),
            ],
            x_stroke,
        );
        painter.line_segment(
            [
                egui::pos2(c.x + 6.4, c.y - 2.4),
                egui::pos2(c.x + 2.4, c.y + 2.4),
            ],
            x_stroke,
        );
    }

    /// Paint a crisp vector headphones icon for the track Solo button.
    fn paint_solo_icon(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
        let c = rect.center();
        // Headband arch
        let mut arch = Vec::with_capacity(11);
        let r = 5.1_f32;
        let cy = c.y + 0.6;
        for i in 0..=10 {
            let angle = std::f32::consts::PI * (1.0 - i as f32 / 10.0);
            arch.push(egui::pos2(c.x + r * angle.cos(), cy - r * angle.sin()));
        }
        painter.add(egui::Shape::line(arch, Stroke::new(1.6_f32, color)));

        // Left & right earcups
        let left_cup = egui::Rect::from_min_max(
            egui::pos2(c.x - 6.4, c.y + 0.0),
            egui::pos2(c.x - 3.8, c.y + 5.4),
        );
        let right_cup = egui::Rect::from_min_max(
            egui::pos2(c.x + 3.8, c.y + 0.0),
            egui::pos2(c.x + 6.4, c.y + 5.4),
        );
        painter.rect_filled(left_cup, CornerRadius::same(2), color);
        painter.rect_filled(right_cup, CornerRadius::same(2), color);
    }

    /// Render a compact, pixel-perfect centered pill button for the track card action column.
    #[allow(clippy::too_many_arguments)]
    fn paint_action_pill(
        ui: &mut egui::Ui,
        size: egui::Vec2,
        label: &str,
        font: &egui::FontId,
        fg: Color32,
        bg: Color32,
        enabled: bool,
        tooltip: &str,
    ) -> bool {
        let sense = if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let (rect, resp) = ui.allocate_exact_size(size, sense);
        let fill = if enabled && resp.hovered() {
            Color32::from_rgb(
                bg.r().saturating_add(16),
                bg.g().saturating_add(16),
                bg.b().saturating_add(16),
            )
        } else {
            bg
        };
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), fill);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            font.clone(),
            fg,
        );
        let resp = if enabled {
            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            resp
        };
        resp.on_hover_text(tooltip).clicked() && enabled
    }

    fn show_multitrack_workspace(&mut self, ui: &mut egui::Ui) {
        let is_recording = self.audio.is_recording() && !self.calibrating;
        let busy = is_recording
            || self.audio.is_counting_in()
            || self.calibrating
            || self.is_worker_busy();
        let playhead_frames = self.current_playhead();
        let total_frames = self.project.total_frames();
        let loop_range = if self.project.loop_enabled {
            Some(self.project.loop_frame_range())
        } else {
            None
        };
        let loop_end_frame = loop_range.map(|(_, e)| e).unwrap_or(0);
        let marker_end_frame = self
            .project
            .sections
            .iter()
            .map(|s| self.project.bar_to_frame(s.bar + 1))
            .max()
            .unwrap_or(0);
        let max_content = total_frames
            .max(playhead_frames)
            .max(loop_end_frame)
            .max(marker_end_frame);

        let scale = if let Some(drag) = &self.clip_drag {
            TimelineScale::from_frozen(self.project.bpm, drag.frozen_visible_frames)
        } else {
            TimelineScale::compute(self.project.bpm, max_content, self.timeline_zoom)
        };
        let snap_guide = self.clip_drag.as_ref().and_then(|d| d.guide_frame);

        let mut select_track_idx: Option<usize> = None;
        let mut select_clip_pair: Option<(usize, usize)> = None;
        let mut seek_to_frame: Option<usize> = None;
        let mut marker_action: Option<MarkerAction> = None;
        let mut delete_track_idx: Option<usize> = None;
        let mut duplicate_track_idx: Option<usize> = None;
        let mut repeat_track_idx: Option<usize> = None;
        let mut auto_level_idx: Option<usize> = None;
        let mut clear_track_idx: Option<usize> = None;
        let mut reset_trim_idx: Option<usize> = None;
        let mut move_track_req: Option<(usize, usize)> = None;
        let mut start_drag: Option<(usize, waveform::ClipDragStart)> = None;
        let mut first_track_top_y: Option<f32> = None;
        let mut mix_updates: Vec<(usize, f32, f32, bool, bool)> = Vec::new();
        let mut any_edit = false;

        let audibilities: Vec<bool> = (0..self.project.tracks.len())
            .map(|i| self.project.is_track_audible(i))
            .collect();

        let timeline_card = egui::Frame::new()
            .fill(theme::card_bg())
            .stroke(Stroke::new(1.0_f32, theme::border_color()))
            .corner_radius(CornerRadius::same(16))
            .inner_margin(egui::Margin::same(1))
            .show(ui, |ui| {
                let available_timeline_viewport =
                    (ui.available_width() - TRACK_HEADER_WIDTH).max(320.0);
                let zoomed_timeline_width = if self.timeline_zoom >= 1.0 {
                    (available_timeline_viewport * self.timeline_zoom).max(320.0)
                } else {
                    available_timeline_viewport
                };
                let available_h = (ui.available_height() - 54.0).max(160.0);

                // Outer vertical ScrollArea keeps pinned Track Headers (left) and horizontally
                // scrollable Markers + Ruler + Waveforms (right) perfectly aligned row-by-row!
                egui::ScrollArea::vertical()
                    .max_height(available_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let active_idx = self.project.active_track;
                        let track_count = self.project.tracks.len();
                        let active_drag_info = self
                            .clip_drag
                            .as_ref()
                            .map(|d| (d.track_id, d.clip_id, d.kind));
                        let selected_clip = self.project.selected_clip;
                        let current_bar = self.project.frame_to_bar(playhead_frames);

                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);

                            // ==================================================
                            // LEFT PINNED COLUMN: SECTIONS + TRACKS HEADER + CARDS
                            // ==================================================
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                                ui.spacing_mut().interact_size.y = 16.0;
                                ui.set_width(TRACK_HEADER_WIDTH);

                                // Top-left SECTIONS cell (22 px exact match with section markers strip, rounded nw: 15)
                                let sec_hdr = egui::Frame::new()
                                    .fill(theme::subtle_bg())
                                    .corner_radius(CornerRadius {
                                        nw: 15,
                                        ne: 0,
                                        sw: 0,
                                        se: 0,
                                    })
                                    .inner_margin(egui::Margin::symmetric(10, 3))
                                    .show(ui, |ui| {
                                        ui.set_width(TRACK_HEADER_WIDTH - 20.0);
                                        ui.set_height(16.0);
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new("SECTIONS")
                                                    .size(10.5)
                                                    .strong()
                                                    .color(theme::text_muted()),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if Self::paint_action_pill(
                                                        ui,
                                                        egui::vec2(48.0, 16.0),
                                                        "+ Mark",
                                                        &egui::FontId::proportional(10.0),
                                                        Color32::WHITE,
                                                        theme::SKY_BLUE,
                                                        !busy,
                                                        "Add an Intro / Verse / Chorus section marker at the current bar",
                                                    ) {
                                                        marker_action =
                                                            Some(MarkerAction::AddAtBar(current_bar));
                                                    }
                                                },
                                            );
                                        });
                                    });
                                let sec_rect = sec_hdr.response.rect;
                                ui.painter().line_segment(
                                    [sec_rect.right_top(), sec_rect.right_bottom()],
                                    Stroke::new(1.0_f32, theme::border_color()),
                                );
                                ui.painter().line_segment(
                                    [sec_rect.left_bottom(), sec_rect.right_bottom()],
                                    Stroke::new(1.0_f32, theme::light_border()),
                                );

                                ui.spacing_mut().interact_size.y = 20.0;

                                // TRACKS cell (30 px exact match with bar ruler)
                                let tracks_hdr = egui::Frame::new()
                                    .fill(theme::subtle_bg())
                                    .corner_radius(CornerRadius::ZERO)
                                    .inner_margin(egui::Margin::symmetric(10, 5))
                                    .show(ui, |ui| {
                                        ui.set_width(TRACK_HEADER_WIDTH - 20.0);
                                        ui.set_height(20.0);
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new("TRACKS")
                                                    .size(12.0)
                                                    .strong()
                                                    .color(theme::text_secondary()),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.label(
                                                        RichText::new("Vol • Pan • M/S")
                                                            .size(11.0)
                                                            .color(theme::text_muted()),
                                                    );
                                                },
                                            );
                                        });
                                    });
                                let hdr_rect = tracks_hdr.response.rect;
                                ui.painter().line_segment(
                                    [hdr_rect.right_top(), hdr_rect.right_bottom()],
                                    Stroke::new(1.0_f32, theme::border_color()),
                                );
                                ui.painter().line_segment(
                                    [hdr_rect.left_bottom(), hdr_rect.right_bottom()],
                                    Stroke::new(1.0_f32, theme::border_color()),
                                );

                                // Stacked Track Header Cards (104 px exact match with each lane)
                                for idx in 0..track_count {
                                    let is_active = idx == active_idx;
                                    let is_recording_this = is_recording && is_active;
                                    let track = &mut self.project.tracks[idx];

                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 0.0;

                                        // 18 px Color Reorder Strip: ▲ up button, ⋮⋮ drag grip, ▼ down button
                                        let (strip_rect, _) = ui.allocate_exact_size(
                                            egui::vec2(TRACK_STRIP_WIDTH, TRACK_ROW_HEIGHT),
                                            egui::Sense::hover(),
                                        );
                                        if idx == 0 {
                                            first_track_top_y = Some(strip_rect.top());
                                        }
                                        let strip_radius = if idx + 1 == track_count {
                                            CornerRadius {
                                                nw: 0,
                                                ne: 0,
                                                sw: 15,
                                                se: 0,
                                            }
                                        } else {
                                            CornerRadius::ZERO
                                        };
                                        ui.painter().rect_filled(
                                            strip_rect,
                                            strip_radius,
                                            track.color.accent,
                                        );

                                        let can_up = !busy && idx > 0;
                                        let can_down = !busy && idx + 1 < track_count;

                                        // Top 24 px: Move Track Up (▲)
                                        let up_rect = egui::Rect::from_min_max(
                                            strip_rect.left_top(),
                                            egui::pos2(strip_rect.right(), strip_rect.top() + 24.0),
                                        );
                                        let up_resp = ui.interact(
                                            up_rect,
                                            ui.id().with(("track_up", track.id)),
                                            if can_up {
                                                egui::Sense::click()
                                            } else {
                                                egui::Sense::hover()
                                            },
                                        );
                                        if can_up && up_resp.hovered() {
                                            ui.painter().rect_filled(
                                                up_rect.shrink(2.0),
                                                CornerRadius::same(4),
                                                Color32::from_rgba_unmultiplied(0, 0, 0, 55),
                                            );
                                        }
                                        let uc = up_rect.center();
                                        let up_col = if can_up {
                                            Color32::WHITE
                                        } else {
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 70)
                                        };
                                        ui.painter().add(egui::Shape::convex_polygon(
                                            vec![
                                                egui::pos2(uc.x, uc.y - 3.2),
                                                egui::pos2(uc.x + 4.2, uc.y + 2.8),
                                                egui::pos2(uc.x - 4.2, uc.y + 2.8),
                                            ],
                                            up_col,
                                            Stroke::NONE,
                                        ));
                                        if can_up {
                                            if up_resp
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .on_hover_text("Move track up")
                                                .clicked()
                                            {
                                                move_track_req = Some((idx, idx - 1));
                                            }
                                        }

                                        // Middle 56 px: Drag-to-Reorder Grip (⋮⋮)
                                        let grip_rect = egui::Rect::from_min_max(
                                            egui::pos2(strip_rect.left(), strip_rect.top() + 24.0),
                                            egui::pos2(
                                                strip_rect.right(),
                                                strip_rect.bottom() - 24.0,
                                            ),
                                        );
                                        let grip_resp = ui.interact(
                                            grip_rect,
                                            ui.id().with(("track_grip", track.id)),
                                            if !busy && track_count > 1 {
                                                egui::Sense::click_and_drag()
                                            } else if !track.is_backing {
                                                egui::Sense::click()
                                            } else {
                                                egui::Sense::hover()
                                            },
                                        );
                                        let gc = grip_rect.center();
                                        let dot_col = if track_count > 1 {
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 195)
                                        } else {
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 80)
                                        };
                                        for row in [-1.0_f32, 0.0, 1.0] {
                                            for col in [-2.3_f32, 2.3] {
                                                ui.painter().circle_filled(
                                                    egui::pos2(gc.x + col, gc.y + row * 5.2),
                                                    1.3,
                                                    dot_col,
                                                );
                                            }
                                        }
                                        if !busy && track_count > 1 {
                                            if grip_resp.drag_started() {
                                                self.track_drag = Some((idx, idx));
                                            }
                                            let cursor = if self.track_drag.is_some() {
                                                egui::CursorIcon::Grabbing
                                            } else {
                                                egui::CursorIcon::Grab
                                            };
                                            let grip_resp = grip_resp
                                                .on_hover_cursor(cursor)
                                                .on_hover_text("Drag up/down to reorder track");
                                            if !track.is_backing && grip_resp.clicked() {
                                                select_track_idx = Some(idx);
                                            }
                                        } else if !track.is_backing
                                            && grip_resp.clicked()
                                            && !busy
                                        {
                                            select_track_idx = Some(idx);
                                        }

                                        // Bottom 24 px: Move Track Down (▼)
                                        let down_rect = egui::Rect::from_min_max(
                                            egui::pos2(
                                                strip_rect.left(),
                                                strip_rect.bottom() - 24.0,
                                            ),
                                            strip_rect.right_bottom(),
                                        );
                                        let down_resp = ui.interact(
                                            down_rect,
                                            ui.id().with(("track_down", track.id)),
                                            if can_down {
                                                egui::Sense::click()
                                            } else {
                                                egui::Sense::hover()
                                            },
                                        );
                                        if can_down && down_resp.hovered() {
                                            ui.painter().rect_filled(
                                                down_rect.shrink(2.0),
                                                CornerRadius::same(4),
                                                Color32::from_rgba_unmultiplied(0, 0, 0, 55),
                                            );
                                        }
                                        let dc = down_rect.center();
                                        let down_col = if can_down {
                                            Color32::WHITE
                                        } else {
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 70)
                                        };
                                        ui.painter().add(egui::Shape::convex_polygon(
                                            vec![
                                                egui::pos2(dc.x - 4.2, dc.y - 2.8),
                                                egui::pos2(dc.x + 4.2, dc.y - 2.8),
                                                egui::pos2(dc.x, dc.y + 3.2),
                                            ],
                                            down_col,
                                            Stroke::NONE,
                                        ));
                                        if can_down {
                                            if down_resp
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .on_hover_text("Move track down")
                                                .clicked()
                                            {
                                                move_track_req = Some((idx, idx + 1));
                                            }
                                        }

                                        let header_bg = if is_active && !track.is_backing {
                                            let soft = theme::track_soft_bg(
                                                track.color.accent,
                                                track.color.soft,
                                            );
                                            if theme::is_dark_mode() {
                                                soft
                                            } else {
                                                Color32::from_rgba_unmultiplied(
                                                    soft.r(),
                                                    soft.g(),
                                                    soft.b(),
                                                    150,
                                                )
                                            }
                                        } else {
                                            theme::card_bg()
                                        };

                                        egui::Frame::new()
                                            .fill(header_bg)
                                            .stroke(Stroke::new(1.0_f32, theme::light_border()))
                                            .inner_margin(egui::Margin::symmetric(8, 6))
                                            .show(ui, |ui| {
                                                ui.set_width(
                                                    TRACK_HEADER_WIDTH - TRACK_STRIP_WIDTH - 18.0,
                                                );
                                                ui.set_height(TRACK_ROW_HEIGHT - 14.0);

                                                // Measure widest action button label + 4px buffer on each side
                                                let action_font = egui::FontId::proportional(10.0);
                                                let max_label_w = [
                                                    "Pick", "Back", "REC", "Rec", "Dup", "Rep",
                                                    "Clr", "Del",
                                                ]
                                                .iter()
                                                .map(|lbl| {
                                                    ui.painter()
                                                        .layout_no_wrap(
                                                            (*lbl).to_string(),
                                                            action_font.clone(),
                                                            Color32::WHITE,
                                                        )
                                                        .size()
                                                        .x
                                                })
                                                .fold(0.0_f32, f32::max);
                                                let action_btn_w = (max_label_w + 8.0).ceil();
                                                let left_col_w = (TRACK_HEADER_WIDTH
                                                    - TRACK_STRIP_WIDTH
                                                    - 18.0
                                                    - action_btn_w
                                                    - 8.0)
                                                    .max(160.0);

                                                ui.horizontal_top(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 8.0;

                                                    // Left column: Track Name, Vol + M/S, Pan
                                                    ui.vertical(|ui| {
                                                        ui.set_width(left_col_w);
                                                        ui.spacing_mut().item_spacing.y = 6.0;

                                                        // Row 1: Track Name (+ Auto-Level 'Lvl' & 'Full' badges when applicable)
                                                        ui.horizontal(|ui| {
                                                            ui.spacing_mut().item_spacing.x = 4.0;
                                                            let has_audio = !track.is_empty();
                                                            let has_trim = track.is_trimmed();
                                                            let extra_w =
                                                                if has_audio { 30.0 } else { 0.0 }
                                                                    + if has_trim {
                                                                        32.0
                                                                    } else {
                                                                        0.0
                                                                    };
                                                            let name_w =
                                                                (left_col_w - 6.0 - extra_w)
                                                                    .max(96.0);
                                                            let name_resp = ui.add(
                                                                egui::TextEdit::singleline(
                                                                    &mut track.name,
                                                                )
                                                                .desired_width(name_w)
                                                                .font(egui::TextStyle::Body),
                                                            );
                                                            if name_resp.changed() {
                                                                any_edit = true;
                                                            }

                                                            if has_audio {
                                                                if Self::paint_action_pill(
                                                                    ui,
                                                                    egui::vec2(26.0, 19.0),
                                                                    "Lvl",
                                                                    &egui::FontId::proportional(
                                                                        10.0,
                                                                    ),
                                                                    theme::adaptive(
                                                                        Color32::from_rgb(
                                                                            0x5B, 0x21, 0xB6,
                                                                        ),
                                                                        Color32::from_rgb(
                                                                            0xC4, 0xB5, 0xFD,
                                                                        ),
                                                                    ),
                                                                    theme::adaptive(
                                                                        Color32::from_rgb(
                                                                            0xED, 0xE9, 0xFE,
                                                                        ),
                                                                        Color32::from_rgb(
                                                                            0x2E, 0x10, 0x65,
                                                                        ),
                                                                    ),
                                                                    !busy,
                                                                    "Auto-Level: cleanly boost a quiet guitar track to -3 dB (Undoable)",
                                                                ) {
                                                                    auto_level_idx = Some(idx);
                                                                }
                                                            }

                                                            if has_trim {
                                                                if Self::paint_action_pill(
                                                                    ui,
                                                                    egui::vec2(28.0, 19.0),
                                                                    "Full",
                                                                    &egui::FontId::proportional(
                                                                        10.0,
                                                                    ),
                                                                    theme::adaptive(
                                                                        Color32::from_rgb(
                                                                            0x03, 0x69, 0xA1,
                                                                        ),
                                                                        Color32::from_rgb(
                                                                            0x7D, 0xD3, 0xFC,
                                                                        ),
                                                                    ),
                                                                    theme::adaptive(
                                                                        Color32::from_rgb(
                                                                            0xE0, 0xF2, 0xFE,
                                                                        ),
                                                                        Color32::from_rgb(
                                                                            0x0C, 0x4A, 0x6E,
                                                                        ),
                                                                    ),
                                                                    !busy,
                                                                    "Reset crop to full clip",
                                                                ) {
                                                                    reset_trim_idx = Some(idx);
                                                                }
                                                            }
                                                        });

                                                        const SLIDER_PREFIX_W: f32 = 54.0;
                                                        let shared_slider_w = (left_col_w
                                                            - SLIDER_PREFIX_W
                                                            - 72.0)
                                                            .max(74.0);

                                                        // Row 2: Volume slider + Mute icon + Solo icon
                                                        ui.horizontal(|ui| {
                                                            ui.spacing_mut().item_spacing.x = 5.0;
                                                            ui.allocate_ui_with_layout(
                                                                egui::vec2(SLIDER_PREFIX_W, 20.0),
                                                                egui::Layout::left_to_right(
                                                                    egui::Align::Center,
                                                                ),
                                                                |ui| {
                                                                    ui.set_width(SLIDER_PREFIX_W);
                                                                    ui.label(
                                                                        RichText::new("Vol")
                                                                            .size(11.0)
                                                                            .strong()
                                                                            .color(
                                                                                theme::text_muted(),
                                                                            ),
                                                                    );
                                                                    ui.with_layout(
                                                                        egui::Layout::right_to_left(
                                                                            egui::Align::Center,
                                                                        ),
                                                                        |ui| {
                                                                            ui.label(
                                                                                RichText::new(
                                                                                    format!(
                                                                                        "{}%",
                                                                                        (track.volume
                                                                                            * 100.0)
                                                                                            .round()
                                                                                            as i32
                                                                                    ),
                                                                                )
                                                                                .size(10.0)
                                                                                .monospace()
                                                                                .color(
                                                                                    theme::text_secondary(),
                                                                                ),
                                                                            );
                                                                        },
                                                                    );
                                                                },
                                                            );

                                                            let prev_vol = track.volume;
                                                            ui.spacing_mut().slider_width =
                                                                shared_slider_w;
                                                            ui.add(
                                                                egui::Slider::new(
                                                                    &mut track.volume,
                                                                    0.0..=1.2,
                                                                )
                                                                .show_value(false),
                                                            )
                                                            .on_hover_text(format!(
                                                                "Volume: {}%",
                                                                (track.volume * 100.0).round()
                                                                    as i32
                                                            ));
                                                            if (track.volume - prev_vol).abs() > 1e-4
                                                            {
                                                                any_edit = true;
                                                                mix_updates.push((
                                                                    track.id,
                                                                    track.volume,
                                                                    track.pan,
                                                                    track.muted,
                                                                    track.solo,
                                                                ));
                                                            }

                                                            // Mute button (speaker-with-X vector icon)
                                                            let (m_rect, m_resp) = ui
                                                                .allocate_exact_size(
                                                                    egui::vec2(26.0, 24.0),
                                                                    egui::Sense::click(),
                                                                );
                                                            let m_fill = if track.muted {
                                                                theme::RECORD_RED
                                                            } else if m_resp.hovered() {
                                                                theme::subtle_bg()
                                                            } else {
                                                                theme::card_bg()
                                                            };
                                                            let m_stroke = if track.muted {
                                                                Stroke::NONE
                                                            } else {
                                                                Stroke::new(
                                                                    1.0_f32,
                                                                    theme::border_color(),
                                                                )
                                                            };
                                                            let m_fg = if track.muted {
                                                                Color32::WHITE
                                                            } else {
                                                                theme::text_secondary()
                                                            };
                                                            ui.painter().rect_filled(
                                                                m_rect,
                                                                CornerRadius::same(7),
                                                                m_fill,
                                                            );
                                                            ui.painter().rect_stroke(
                                                                m_rect,
                                                                CornerRadius::same(7),
                                                                m_stroke,
                                                                StrokeKind::Inside,
                                                            );
                                                            Self::paint_mute_icon(
                                                                ui.painter(),
                                                                m_rect,
                                                                m_fg,
                                                            );
                                                            if m_resp
                                                                .on_hover_cursor(
                                                                    egui::CursorIcon::PointingHand,
                                                                )
                                                                .on_hover_text(if track.muted {
                                                                    "Unmute this track"
                                                                } else {
                                                                    "Mute this track (silence)"
                                                                })
                                                                .clicked()
                                                            {
                                                                track.muted = !track.muted;
                                                                any_edit = true;
                                                                mix_updates.push((
                                                                    track.id,
                                                                    track.volume,
                                                                    track.pan,
                                                                    track.muted,
                                                                    track.solo,
                                                                ));
                                                            }

                                                            // Solo button (headphones vector icon)
                                                            let (s_rect, s_resp) = ui
                                                                .allocate_exact_size(
                                                                    egui::vec2(26.0, 24.0),
                                                                    egui::Sense::click(),
                                                                );
                                                            let s_fill = if track.solo {
                                                                theme::AMBER
                                                            } else if s_resp.hovered() {
                                                                theme::subtle_bg()
                                                            } else {
                                                                theme::card_bg()
                                                            };
                                                            let s_stroke = if track.solo {
                                                                Stroke::NONE
                                                            } else {
                                                                Stroke::new(
                                                                    1.0_f32,
                                                                    theme::border_color(),
                                                                )
                                                            };
                                                            let s_fg = if track.solo {
                                                                Color32::WHITE
                                                            } else {
                                                                theme::text_secondary()
                                                            };
                                                            ui.painter().rect_filled(
                                                                s_rect,
                                                                CornerRadius::same(7),
                                                                s_fill,
                                                            );
                                                            ui.painter().rect_stroke(
                                                                s_rect,
                                                                CornerRadius::same(7),
                                                                s_stroke,
                                                                StrokeKind::Inside,
                                                            );
                                                            Self::paint_solo_icon(
                                                                ui.painter(),
                                                                s_rect,
                                                                s_fg,
                                                            );
                                                            if s_resp
                                                                .on_hover_cursor(
                                                                    egui::CursorIcon::PointingHand,
                                                                )
                                                                .on_hover_text(if track.solo {
                                                                    "Turn off Solo"
                                                                } else {
                                                                    "Solo (hear only this track)"
                                                                })
                                                                .clicked()
                                                            {
                                                                track.solo = !track.solo;
                                                                any_edit = true;
                                                                mix_updates.push((
                                                                    track.id,
                                                                    track.volume,
                                                                    track.pan,
                                                                    track.muted,
                                                                    track.solo,
                                                                ));
                                                            }
                                                        });

                                                        // Row 3: Stereo Pan (L — C — R, aligned with Vol slider!)
                                                        ui.horizontal(|ui| {
                                                            ui.spacing_mut().item_spacing.x = 5.0;
                                                            ui.allocate_ui_with_layout(
                                                                egui::vec2(SLIDER_PREFIX_W, 20.0),
                                                                egui::Layout::left_to_right(
                                                                    egui::Align::Center,
                                                                ),
                                                                |ui| {
                                                                    ui.set_width(SLIDER_PREFIX_W);
                                                                    ui.label(
                                                                        RichText::new("Pan")
                                                                            .size(11.0)
                                                                            .strong()
                                                                            .color(
                                                                                theme::text_muted(),
                                                                            ),
                                                                    );
                                                                    ui.with_layout(
                                                                        egui::Layout::right_to_left(
                                                                            egui::Align::Center,
                                                                        ),
                                                                        |ui| {
                                                                            ui.label(
                                                                                RichText::new("L")
                                                                                    .size(10.5)
                                                                                    .color(
                                                                                        theme::text_muted(),
                                                                                    ),
                                                                            );
                                                                        },
                                                                    );
                                                                },
                                                            );

                                                            let prev_pan = track.pan;
                                                            ui.spacing_mut().slider_width =
                                                                shared_slider_w;
                                                            let pan_resp = ui
                                                                .add(
                                                                    egui::Slider::new(
                                                                        &mut track.pan,
                                                                        -1.0..=1.0,
                                                                    )
                                                                    .show_value(false),
                                                                )
                                                                .on_hover_text(
                                                                    "Pan Left / Right (double-click to center)",
                                                                );
                                                            if pan_resp.double_clicked() {
                                                                track.pan = 0.0;
                                                            }
                                                            if (track.pan - prev_pan).abs() > 1e-4 {
                                                                any_edit = true;
                                                                mix_updates.push((
                                                                    track.id,
                                                                    track.volume,
                                                                    track.pan,
                                                                    track.muted,
                                                                    track.solo,
                                                                ));
                                                            }

                                                            ui.label(
                                                                RichText::new("R")
                                                                    .size(10.5)
                                                                    .color(theme::text_muted()),
                                                            );
                                                            ui.label(
                                                                RichText::new(Self::format_pan(
                                                                    track.pan,
                                                                ))
                                                                .size(11.0)
                                                                .monospace()
                                                                .strong()
                                                                .color(if track.pan.abs() < 0.03 {
                                                                    theme::text_muted()
                                                                } else {
                                                                    Color32::from_rgb(
                                                                        0x03, 0x69, 0xA1,
                                                                    )
                                                                }),
                                                            );
                                                        });
                                                    });

                                                    // Right-hand vertical action column: Rec/Pick, Dup, Rep, Clr, Del
                                                    ui.vertical(|ui| {
                                                        ui.spacing_mut().interact_size.y = 16.0;
                                                        ui.spacing_mut().button_padding =
                                                            egui::vec2(0.0, 1.0);
                                                        ui.spacing_mut().item_spacing.y = 2.0;
                                                        let btn_size =
                                                            egui::vec2(action_btn_w, 16.0);
                                                        let has_audio = !track.is_empty();

                                                        // 1. Rec / Pick / Back
                                                        if track.is_backing {
                                                            let (r, _) = ui.allocate_exact_size(
                                                                btn_size,
                                                                egui::Sense::hover(),
                                                            );
                                                            ui.painter().rect_filled(
                                                                r,
                                                                CornerRadius::same(4),
                                                                theme::adaptive(
                                                                    Color32::from_rgb(
                                                                        0xD1, 0xFA, 0xE5,
                                                                    ),
                                                                    Color32::from_rgb(
                                                                        0x06, 0x4E, 0x3B,
                                                                    ),
                                                                ),
                                                            );
                                                            ui.painter().text(
                                                                r.center(),
                                                                egui::Align2::CENTER_CENTER,
                                                                "Back",
                                                                action_font.clone(),
                                                                theme::adaptive(
                                                                    Color32::from_rgb(
                                                                        0x04, 0x78, 0x57,
                                                                    ),
                                                                    Color32::from_rgb(
                                                                        0x6E, 0xE7, 0xB7,
                                                                    ),
                                                                ),
                                                            );
                                                        } else if is_active {
                                                            let badge_bg = if is_recording_this {
                                                                theme::RECORD_RED
                                                            } else {
                                                                theme::clip_bg()
                                                            };
                                                            let badge_fg = if is_recording_this {
                                                                Color32::WHITE
                                                            } else {
                                                                theme::clip_text()
                                                            };
                                                            let (r, _) = ui.allocate_exact_size(
                                                                btn_size,
                                                                egui::Sense::hover(),
                                                            );
                                                            ui.painter().rect_filled(
                                                                r,
                                                                CornerRadius::same(4),
                                                                badge_bg,
                                                            );
                                                            ui.painter().text(
                                                                r.center(),
                                                                egui::Align2::CENTER_CENTER,
                                                                if is_recording_this {
                                                                    "REC"
                                                                } else {
                                                                    "Rec"
                                                                },
                                                                action_font.clone(),
                                                                badge_fg,
                                                            );
                                                        } else if Self::paint_action_pill(
                                                            ui,
                                                            btn_size,
                                                            "Pick",
                                                            &action_font,
                                                            theme::text_secondary(),
                                                            theme::subtle_bg(),
                                                            !busy,
                                                            "Target this lane for recording",
                                                        ) {
                                                            select_track_idx = Some(idx);
                                                        }

                                                        // 2. Dup (grayed out until track has audio)
                                                        let dup_enabled = !busy && has_audio;
                                                        let dup_fg = if dup_enabled {
                                                            theme::adaptive(
                                                                Color32::from_rgb(0x03, 0x69, 0xA1),
                                                                Color32::from_rgb(0x7D, 0xD3, 0xFC),
                                                            )
                                                        } else {
                                                            theme::text_muted()
                                                        };
                                                        let dup_bg = if dup_enabled {
                                                            theme::adaptive(
                                                                Color32::from_rgb(0xE0, 0xF2, 0xFE),
                                                                Color32::from_rgb(0x0C, 0x4A, 0x6E),
                                                            )
                                                        } else {
                                                            theme::subtle_bg()
                                                        };
                                                        if Self::paint_action_pill(
                                                            ui,
                                                            btn_size,
                                                            "Dup",
                                                            &action_font,
                                                            dup_fg,
                                                            dup_bg,
                                                            dup_enabled,
                                                            if has_audio {
                                                                "Duplicate onto a new track below (Undoable)"
                                                            } else {
                                                                "Record or load audio first to duplicate"
                                                            },
                                                        ) {
                                                            duplicate_track_idx = Some(idx);
                                                        }

                                                        // 3. Rep (grayed out until track has audio)
                                                        let rep_enabled = !busy && has_audio;
                                                        let rep_fg = if rep_enabled {
                                                            theme::adaptive(
                                                                Color32::from_rgb(0x04, 0x78, 0x57),
                                                                Color32::from_rgb(0x6E, 0xE7, 0xB7),
                                                            )
                                                        } else {
                                                            theme::text_muted()
                                                        };
                                                        let rep_bg = if rep_enabled {
                                                            theme::adaptive(
                                                                Color32::from_rgb(0xD1, 0xFA, 0xE5),
                                                                Color32::from_rgb(0x06, 0x4E, 0x3B),
                                                            )
                                                        } else {
                                                            theme::subtle_bg()
                                                        };
                                                        if Self::paint_action_pill(
                                                            ui,
                                                            btn_size,
                                                            "Rep",
                                                            &action_font,
                                                            rep_fg,
                                                            rep_bg,
                                                            rep_enabled,
                                                            if has_audio {
                                                                "Repeat clip right after itself on this track (Undoable)"
                                                            } else {
                                                                "Record or load audio first to repeat"
                                                            },
                                                        ) {
                                                            repeat_track_idx = Some(idx);
                                                        }

                                                        // 4. Clr (grayed out when empty or backing)
                                                        let clr_enabled =
                                                            !busy && !track.is_backing && has_audio;
                                                        let clr_tip = if clr_enabled {
                                                            format!(
                                                                "Clear {:.1}s take (Undoable)",
                                                                track.duration_seconds()
                                                            )
                                                        } else {
                                                            "Clear recorded audio on this track"
                                                                .to_string()
                                                        };
                                                        if Self::paint_action_pill(
                                                            ui,
                                                            btn_size,
                                                            "Clr",
                                                            &action_font,
                                                            if clr_enabled {
                                                                theme::text_secondary()
                                                            } else {
                                                                theme::text_muted()
                                                            },
                                                            theme::subtle_bg(),
                                                            clr_enabled,
                                                            &clr_tip,
                                                        ) {
                                                            clear_track_idx = Some(idx);
                                                        }

                                                        // 5. Del (delete track)
                                                        if Self::paint_action_pill(
                                                            ui,
                                                            btn_size,
                                                            "Del",
                                                            &action_font,
                                                            theme::clip_text(),
                                                            theme::clip_bg(),
                                                            !busy,
                                                            if track_count > 1 {
                                                                "Delete track (Undoable)"
                                                            } else {
                                                                "Clear track"
                                                            },
                                                        ) {
                                                            delete_track_idx = Some(idx);
                                                        }
                                                    });
                                                });
                                            });
                                    });
                                }
                            });

                            // ==================================================
                            // RIGHT SCROLLABLE COLUMN: SECTIONS + RULER + LANES
                            // ==================================================
                            let h_scroll_out = egui::ScrollArea::horizontal()
                                .id_salt("timeline_h_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);

                                        // Song Section Markers Strip (22 px)
                                        if let Some(ma) = waveform::show_section_markers_bar(
                                            ui,
                                            zoomed_timeline_width,
                                            scale,
                                            &self.project.sections,
                                            !busy && self.clip_drag.is_none(),
                                        ) {
                                            marker_action = Some(ma);
                                        }

                                        // Shared Top Bar Ruler (30 px)
                                        if let Some(frame) = waveform::show_timeline_ruler(
                                            ui,
                                            zoomed_timeline_width,
                                            scale,
                                            playhead_frames,
                                            total_frames.max(loop_end_frame),
                                            !busy && self.clip_drag.is_none(),
                                            snap_guide,
                                            loop_range,
                                        ) {
                                            seek_to_frame = Some(frame);
                                        }

                                        // Stacked Multi-Clip Waveform Lanes (104 px each)
                                        for idx in 0..track_count {
                                            let is_active = idx == active_idx;
                                            let is_recording_this = is_recording && is_active;
                                            let is_audible = audibilities[idx];
                                            let track = &self.project.tracks[idx];
                                            let this_drag = active_drag_info.and_then(
                                                |(tid, cid, k)| {
                                                    if tid == track.id {
                                                        Some((cid, k))
                                                    } else {
                                                        None
                                                    }
                                                },
                                            );
                                            let this_selected_clip =
                                                selected_clip.and_then(|(tid, cid)| {
                                                    if tid == track.id {
                                                        Some(cid)
                                                    } else {
                                                        None
                                                    }
                                                });

                                            let lane_action = waveform::show_track_lane(
                                                ui,
                                                zoomed_timeline_width,
                                                track,
                                                scale,
                                                playhead_frames,
                                                is_recording_this,
                                                is_active,
                                                is_audible,
                                                !busy,
                                                idx + 1 == track_count,
                                                this_selected_clip,
                                                this_drag,
                                                snap_guide,
                                                loop_range,
                                            );
                                            if lane_action.select_track && !busy {
                                                select_track_idx = Some(idx);
                                            }
                                            if let Some(cid) = lane_action.select_clip {
                                                if !busy {
                                                    select_clip_pair = Some((track.id, cid));
                                                }
                                            }
                                            if let Some(ds) = lane_action.drag_started {
                                                if !busy {
                                                    start_drag = Some((idx, ds));
                                                }
                                            }
                                        }
                                    });
                                });
                            self.timeline_viewport_rect = Some(h_scroll_out.inner_rect);
                        });
                    });
            });

        // Live vertical track reorder drag indicator & drop handler
        if let Some((from_idx, prev_target)) = self.track_drag {
            let track_count = self.project.tracks.len();
            let card_rect = timeline_card.response.rect;
            let pointer_down = ui.ctx().input(|i| i.pointer.primary_down());
            let pointer_y = ui.ctx().input(|i| {
                i.pointer
                    .interact_pos()
                    .or(i.pointer.latest_pos())
                    .map(|p| p.y)
            });

            if busy || track_count <= 1 || from_idx >= track_count {
                self.track_drag = None;
            } else if let Some(top_y) = first_track_top_y {
                let target_idx = if let Some(py) = pointer_y {
                    (((py - top_y) / TRACK_ROW_HEIGHT).floor() as isize)
                        .clamp(0, track_count as isize - 1) as usize
                } else {
                    prev_target.min(track_count - 1)
                };
                self.track_drag = Some((from_idx, target_idx));

                if target_idx != from_idx {
                    let line_y = if target_idx > from_idx {
                        top_y + (target_idx + 1) as f32 * TRACK_ROW_HEIGHT
                    } else {
                        top_y + target_idx as f32 * TRACK_ROW_HEIGHT
                    }
                    .clamp(card_rect.top() + 34.0, card_rect.bottom() - 2.0);

                    let p = ui.painter();
                    let x0 = card_rect.left() + 4.0;
                    let x1 = card_rect.right() - 4.0;
                    p.line_segment(
                        [egui::pos2(x0, line_y), egui::pos2(x1, line_y)],
                        Stroke::new(3.0_f32, theme::SKY_BLUE),
                    );
                    p.circle_filled(egui::pos2(x0 + 2.0, line_y), 4.5, theme::SKY_BLUE);
                    p.circle_filled(egui::pos2(x1 - 2.0, line_y), 4.5, theme::SKY_BLUE);
                }

                if !pointer_down {
                    self.track_drag = None;
                    if target_idx != from_idx {
                        move_track_req = Some((from_idx, target_idx));
                    }
                }
            } else if !pointer_down {
                self.track_drag = None;
            }
        }

        // Bottom Action Row: + Add Guitar Track + Timeline Zoom + Status Pill
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            let add_btn = egui::Button::new(
                RichText::new("+ Add Guitar Track")
                    .size(13.0)
                    .strong()
                    .color(Color32::WHITE),
            )
            .fill(theme::SKY_BLUE)
            .corner_radius(CornerRadius::same(12))
            .min_size(egui::vec2(160.0, 34.0));

            if ui.add_enabled(!busy, add_btn).clicked() {
                let new_idx = self.project.add_guitar_track();
                let new_name = self.project.tracks[new_idx].name.clone();
                self.mix_dirty = true;
                self.status_notice =
                    Some(format!("Added \"{new_name}\" — press Record to overdub!"));
            }

            // + Add Drum Track (opens/toggles the 6-piece Drum Machine drawer)
            let drums_on = self.project.drums.enabled;
            let drums_label = if drums_on {
                "● Drum Track (ON)"
            } else if self.show_drums_drawer {
                "Drum Track ▼"
            } else {
                "+ Add Drum Track"
            };
            let drums_btn = egui::Button::new(
                RichText::new(drums_label)
                    .size(13.0)
                    .strong()
                    .color(if drums_on || self.show_drums_drawer {
                        Color32::WHITE
                    } else {
                        theme::adaptive(
                            Color32::from_rgb(0x5B, 0x21, 0xB6),
                            Color32::from_rgb(0xC4, 0xB5, 0xFD),
                        )
                    }),
            )
            .fill(if drums_on {
                Color32::from_rgb(0x7C, 0x3A, 0xED)
            } else if self.show_drums_drawer {
                Color32::from_rgb(0x8B, 0x5C, 0xF6)
            } else {
                theme::adaptive(
                    Color32::from_rgb(0xED, 0xE9, 0xFE),
                    Color32::from_rgb(0x2E, 0x10, 0x65),
                )
            })
            .stroke(Stroke::new(
                1.0_f32,
                theme::adaptive(
                    Color32::from_rgb(0xA7, 0x8B, 0xFA),
                    Color32::from_rgb(0x6D, 0x28, 0xD9),
                ),
            ))
            .corner_radius(CornerRadius::same(12))
            .min_size(egui::vec2(150.0, 34.0));
            if ui
                .add(drums_btn)
                .on_hover_text("Open the 6-piece Drum Machine beat maker!")
                .clicked()
            {
                self.show_drums_drawer = !self.show_drums_drawer;
            }

            // + Add Backing Track (import .MP3 or .WAV song/beat)
            let backing_btn = egui::Button::new(
                RichText::new("+ Add Backing Track")
                    .size(13.0)
                    .strong()
                    .color(theme::adaptive(
                        Color32::from_rgb(0x04, 0x78, 0x57),
                        Color32::from_rgb(0x6E, 0xE7, 0xB7),
                    )),
            )
            .fill(theme::adaptive(
                Color32::from_rgb(0xEC, 0xFD, 0xF5),
                Color32::from_rgb(0x06, 0x4E, 0x3B),
            ))
            .stroke(Stroke::new(
                1.0_f32,
                theme::adaptive(
                    Color32::from_rgb(0x6E, 0xE7, 0xB7),
                    Color32::from_rgb(0x04, 0x78, 0x57),
                ),
            ))
            .corner_radius(CornerRadius::same(12))
            .min_size(egui::vec2(160.0, 34.0));
            if ui
                .add_enabled(!busy, backing_btn)
                .on_hover_text("Import an .MP3 or .WAV drum beat / song to play along with")
                .clicked()
            {
                self.open_backing_track_dialog();
            }

            // Timeline Zoom control (- | 100% | +)
            egui::Frame::new()
                .fill(theme::card_bg())
                .stroke(Stroke::new(1.0_f32, theme::border_color()))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(5, 3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        ui.label(
                            RichText::new("Zoom")
                                .size(11.5)
                                .strong()
                                .color(theme::text_muted()),
                        );
                        if ui
                            .add_enabled(
                                self.timeline_zoom > 0.26,
                                egui::Button::new(RichText::new("-").size(13.0).strong())
                                    .fill(theme::subtle_bg())
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(egui::vec2(24.0, 24.0)),
                            )
                            .on_hover_text("Zoom out (-5% down to 25% to view more bars)")
                            .clicked()
                        {
                            let next = (((self.timeline_zoom - 0.05) * 20.0).round() / 20.0)
                                .clamp(0.25, 8.0);
                            self.timeline_zoom = next;
                        }

                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!(
                                        "{}%",
                                        (self.timeline_zoom * 100.0).round() as i32
                                    ))
                                    .size(11.5)
                                    .monospace()
                                    .strong()
                                    .color(theme::text_primary()),
                                )
                                .fill(Color32::TRANSPARENT)
                                .min_size(egui::vec2(44.0, 24.0)),
                            )
                            .on_hover_text("Click to reset zoom to 100%")
                            .clicked()
                        {
                            self.timeline_zoom = 1.0;
                        }

                        if ui
                            .add_enabled(
                                self.timeline_zoom < 7.99,
                                egui::Button::new(RichText::new("+").size(13.0).strong())
                                    .fill(theme::subtle_bg())
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(egui::vec2(24.0, 24.0)),
                            )
                            .on_hover_text("Zoom in (+5% up to 800%)")
                            .clicked()
                        {
                            let next = (((self.timeline_zoom + 0.05) * 20.0).round() / 20.0)
                                .clamp(0.25, 8.0);
                            self.timeline_zoom = next;
                        }
                    });
                });

            let (pill_bg, pill_text_color, msg) = if let Some(err) = &self.audio.last_error {
                (theme::clip_bg(), theme::clip_text(), err.as_str())
            } else if let Some(notice) = &self.status_notice {
                (
                    theme::adaptive(
                        Color32::from_rgb(0xFE, 0xF3, 0xC7),
                        Color32::from_rgb(0x45, 0x1A, 0x03),
                    ),
                    theme::adaptive(
                        Color32::from_rgb(0xB4, 0x53, 0x09),
                        Color32::from_rgb(0xFD, 0xE6, 0x8A),
                    ),
                    notice.as_str(),
                )
            } else if is_recording {
                (theme::clip_bg(), theme::clip_text(), "Recording...")
            } else if self.audio.is_playing() {
                (
                    theme::adaptive(
                        Color32::from_rgb(0xD1, 0xFA, 0xE5),
                        Color32::from_rgb(0x06, 0x4E, 0x3B),
                    ),
                    theme::adaptive(
                        Color32::from_rgb(0x04, 0x78, 0x57),
                        Color32::from_rgb(0x6E, 0xE7, 0xB7),
                    ),
                    if self.project.loop_enabled {
                        "Looping section..."
                    } else {
                        "Playing mix through speakers"
                    },
                )
            } else {
                (
                    theme::subtle_bg(),
                    theme::text_secondary(),
                    "Drag clips to slide • Edges to crop",
                )
            };

            egui::Frame::new()
                .fill(pill_bg)
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(msg)
                            .size(12.0)
                            .strong()
                            .color(pill_text_color),
                    );
                });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new("S = Split  •  ←/→ = Skip Bar  •  ↑ = Start  •  Ctrl+S = Save  •  Ctrl+Z = Undo")
                        .size(11.5)
                        .color(theme::text_muted()),
                );
            });
        });

        // Apply deferred actions cleanly outside borrow scopes
        if any_edit {
            self.project.dirty = true;
        }
        for (id, vol, pan, muted, solo) in mix_updates {
            self.audio.update_track_mix(id, vol, pan, muted, solo);
        }
        if let Some(pair) = select_clip_pair {
            self.project.selected_clip = Some(pair);
        }
        if let Some((idx, ds)) = start_drag {
            if let Some(t) = self.project.tracks.get(idx) {
                if let Some(c) = t.clip_by_id(ds.clip_id) {
                    self.clip_drag = Some(ClipDragState {
                        track_idx: idx,
                        track_id: t.id,
                        clip_id: c.id,
                        kind: ds.kind,
                        anchor_x: ds.pointer_x,
                        lane_width: ds.lane_width,
                        frozen_visible_frames: scale.visible_frames,
                        orig_clips: t.clips.clone(),
                        orig_start_frame: c.start_frame,
                        orig_trim_start: c.trim_start,
                        orig_trim_end: c.trim_end,
                        orig_fade_in: c.fade_in_frames,
                        orig_fade_out: c.fade_out_frames,
                        guide_frame: Some(match ds.kind {
                            ClipDragKind::TrimRight => c.end_frame(),
                            ClipDragKind::FadeIn => c.start_frame + c.fade_in_frames,
                            ClipDragKind::FadeOut => {
                                c.end_frame().saturating_sub(c.fade_out_frames)
                            }
                            _ => c.start_frame,
                        }),
                    });
                }
            }
        }
        if let Some(idx) = select_track_idx {
            if idx < self.project.tracks.len() && !self.project.tracks[idx].is_backing {
                self.project.active_track = idx;
            }
        }
        if let Some(ma) = marker_action {
            match ma {
                MarkerAction::JumpToBar(bar) => {
                    let frame = self.project.bar_to_frame(bar);
                    self.audio.seek_playback(frame);
                }
                MarkerAction::Remove(id) => {
                    if let Some(msg) = self.project.remove_section_marker(id) {
                        self.status_notice = Some(msg);
                    }
                }
                MarkerAction::AddAtBar(bar) => {
                    self.marker_dialog_bar = Some(bar.max(1));
                }
            }
        }
        if let Some(frame) = seek_to_frame {
            self.audio.seek_playback(frame);
        }
        if let Some((from, to)) = move_track_req {
            if let Some(msg) = self.project.move_track(from, to) {
                self.status_notice = Some(msg);
            }
        }
        if let Some(idx) = duplicate_track_idx {
            self.stop_all();
            if let Some(msg) = self.project.duplicate_track(idx) {
                self.mix_dirty = true;
                self.sync_mix_to_audio();
                self.status_notice = Some(msg);
            }
        }
        if let Some(idx) = repeat_track_idx {
            self.stop_all();
            if let Some(msg) = self.project.repeat_track_clip(idx) {
                self.mix_dirty = true;
                self.sync_mix_to_audio();
                self.status_notice = Some(msg);
            }
        }
        if let Some(idx) = auto_level_idx {
            self.stop_all();
            if let Some(msg) = self.project.auto_level_track(idx) {
                self.mix_dirty = true;
                self.sync_mix_to_audio();
                self.status_notice = Some(msg);
            }
        }
        if let Some(idx) = reset_trim_idx {
            if let Some(t) = self.project.tracks.get(idx) {
                let name = t.name.clone();
                self.project.push_track_clips_undo(idx, "reset crop");
                self.project.tracks[idx].reset_all_trims();
                self.project.dirty = true;
                self.mix_dirty = true;
                self.sync_mix_to_audio();
                self.status_notice = Some(format!("Restored full clips on \"{name}\""));
            }
        }
        if let Some(idx) = clear_track_idx {
            self.stop_all();
            self.project.push_track_clips_undo(idx, "clear");
            let name = self.project.tracks[idx].name.clone();
            self.project.tracks[idx].clear();
            self.project.dirty = true;
            self.mix_dirty = true;
            self.sync_mix_to_audio();
            self.status_notice = Some(format!("Cleared \"{name}\" (click Undo to bring it back)"));
        }
        if let Some(idx) = delete_track_idx {
            self.stop_all();
            if let Some(msg) = self.project.delete_track(idx) {
                self.mix_dirty = true;
                self.sync_mix_to_audio();
                let clamped = self
                    .audio
                    .playhead_frames()
                    .min(self.project.total_frames());
                self.audio.seek_playback(clamped);
                self.status_notice = Some(msg);
            }
        }
    }
}

impl eframe::App for StrumBoxApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 1. Poll background file operations, update checker, active clip drag, & sync window title
        self.poll_worker();
        self.poll_updater(ctx);
        self.update_clip_drag(ctx);
        self.update_window_title(ctx);

        // 2. Poll live guitar meter, tuner pitch stream, & recorded audio samples
        let (peak, clipped) = self.audio.poll_input_meter();
        self.meter.update(peak, clipped);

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
                // Sequence finished on the output stream — drain any final samples & analyze!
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

        // 3. Mouse wheel timeline zoom at exact 5% intervals (captures plain wheel over the
        //    waveform timeline or Ctrl+Wheel anywhere, without vertically scrolling tracks)
        let popup_open = self.show_sync_window
            || self.marker_dialog_bar.is_some()
            || self.pending_confirm.is_some()
            || self.tuner.open;
        let pointer_over_timeline = !popup_open
            && self.timeline_viewport_rect.map_or(false, |r| {
                ctx.input(|i| i.pointer.hover_pos().map_or(false, |p| r.contains(p)))
            });

        let mut wheel_dir = 0.0_f32;
        if self.clip_drag.is_none() {
            ctx.input_mut(|i| {
                let ctrl = i.modifiers.ctrl || i.modifiers.command;
                let shift = i.modifiers.shift;
                let z = i.zoom_delta();
                if (z - 1.0).abs() > 1e-3 {
                    wheel_dir = if z > 1.0 { 1.0 } else { -1.0 };
                } else if (ctrl || (pointer_over_timeline && !shift))
                    && i.raw_scroll_delta.y.abs() > 0.5
                {
                    wheel_dir = if i.raw_scroll_delta.y > 0.0 { 1.0 } else { -1.0 };
                    // Consume vertical scroll so the track list doesn't scroll while zooming!
                    i.raw_scroll_delta.y = 0.0;
                    i.smooth_scroll_delta.y = 0.0;
                }
            });
        }
        if wheel_dir != 0.0 {
            let next =
                (((self.timeline_zoom + wheel_dir * 0.05) * 20.0).round() / 20.0).clamp(0.25, 8.0);
            self.timeline_zoom = next;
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

        // 8. Floating Popups: Guitar Tuner, Sync Offset, Unsaved Confirm, & Count-In Overlay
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

        // Keep UI smooth at ~60fps for live meter, tuner needle, beat pulse, count-in, and waveforms.
        ctx.request_repaint_after(Duration::from_millis(16));
    }
}
