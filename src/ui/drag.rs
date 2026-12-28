use eframe::egui;

use crate::audio::resampler::INTERNAL_SAMPLE_RATE;
use crate::project::{resolve_non_overlapping_start, Clip, MIN_CLIP_FRAMES};

use super::waveform::ClipDragKind;
use super::{StrumBoxApp, TRACK_ROW_HEIGHT};
/// Active interactive drag gesture for moving, cropping, or fading one clip on the timeline.
pub(super) struct ClipDragState {
    pub(super) track_idx: usize,
    pub(super) track_id: usize,
    pub(super) clip_id: usize,
    pub(super) kind: ClipDragKind,
    pub(super) anchor_x: f32,
    pub(super) lane_width: f32,
    pub(super) frozen_visible_frames: usize,
    pub(super) orig_clips: Vec<Clip>,
    pub(super) orig_start_frame: usize,
    pub(super) orig_trim_start: usize,
    pub(super) orig_trim_end: Option<usize>,
    pub(super) orig_fade_in: usize,
    pub(super) orig_fade_out: usize,
    pub(super) guide_frame: Option<usize>,
    /// Target track index when dragging a clip vertically onto another track lane.
    pub(super) target_track_idx: Option<usize>,
}

impl StrumBoxApp {
    /// Update or finalize an active clip Move / TrimLeft / TrimRight / FadeIn / FadeOut drag gesture.
    pub(super) fn update_clip_drag(&mut self, ctx: &egui::Context) {
        let Some(mut drag) = self.clip_drag.take() else {
            return;
        };

        let pointer_down = ctx.input(|i| i.pointer.primary_down());
        let pointer_pos =
            ctx.input(|i| i.pointer.interact_pos().or(i.pointer.latest_pos()));
        let pointer_x = pointer_pos.map(|p| p.x);
        let pointer_y = pointer_pos.map(|p| p.y);
        let shift_held = ctx.input(|i| i.modifiers.shift);
        let alt_held = ctx.input(|i| i.modifiers.alt);
        let do_snap = self.project.snap_to_beat ^ shift_held;
        let bpm = self.project.bpm;

        if drag.track_idx < self.project.tracks.len()
            && self.project.tracks[drag.track_idx].id == drag.track_id
        {
            // Track vertical hover over other track lanes during a Move drag
            if drag.kind == ClipDragKind::Move && self.project.tracks.len() > 1 {
                if let (Some(py), Some(top_y)) = (pointer_y, self.first_lane_top_y) {
                    let max_idx = self.project.tracks.len() as isize - 1;
                    let idx = (((py - top_y) / TRACK_ROW_HEIGHT).floor() as isize)
                        .clamp(0, max_idx) as usize;
                    drag.target_track_idx = Some(idx);
                }
            } else {
                drag.target_track_idx = Some(drag.track_idx);
            }

            if let Some(cur_x) = pointer_x {
                let delta_px = cur_x - drag.anchor_x;
                let delta_frames =
                    ((delta_px / drag.lane_width.max(1.0)) * drag.frozen_visible_frames as f32)
                        .round() as i64;

                // Collect magnetic snap edges from all other clips on the target lane
                let snap_track_idx = drag
                    .target_track_idx
                    .filter(|&i| i < self.project.tracks.len())
                    .unwrap_or(drag.track_idx);
                let neighbor_edges: Vec<(usize, usize)> = self.project.tracks[snap_track_idx]
                    .clips
                    .iter()
                    .filter(|c| !(snap_track_idx == drag.track_idx && c.id == drag.clip_id) && !c.is_empty())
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

                            // Prevent overlapping any other clip on the target lane
                            let vis_len = clip.visible_len();
                            let resolved =
                                resolve_non_overlapping_start(new_start, vis_len, &neighbor_edges);
                            if resolved != new_start {
                                new_start = resolved;
                                guide = resolved;
                            }

                            clip.start_frame = new_start;
                            drag.guide_frame = Some(guide);
                        }
                        ClipDragKind::TrimLeft => {
                            let prev_end = neighbor_edges
                                .iter()
                                .filter(|&&(_, e)| e <= drag.orig_start_frame)
                                .map(|&(_, e)| e)
                                .max()
                                .unwrap_or(0);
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
                                    (drag.orig_start_frame as i64 + delta_frames).max(prev_end as i64) as usize;
                                let target_left = if do_snap {
                                    Self::snap_frame(raw_left, bpm, 2.0).max(prev_end)
                                } else {
                                    raw_left
                                };
                                let mut applied =
                                    target_left as i64 - drag.orig_start_frame as i64;
                                let max_left_shift =
                                    drag.orig_trim_start.min(drag.orig_start_frame.saturating_sub(prev_end));
                                let min_delta = -(max_left_shift as i64);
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
                            let next_start = neighbor_edges
                                .iter()
                                .filter(|&&(s, _)| s >= orig_right_timeline)
                                .map(|&(s, _)| s)
                                .min()
                                .unwrap_or(usize::MAX);
                            let raw_right = ((orig_right_timeline as i64 + delta_frames).max(0)
                                as usize)
                                .min(next_start);
                            let target_right = if do_snap {
                                Self::snap_frame(raw_right, bpm, 2.0).min(next_start)
                            } else {
                                raw_right
                            };
                            let max_vis_len = next_start.saturating_sub(drag.orig_start_frame);
                            let new_vis_len = target_right
                                .saturating_sub(drag.orig_start_frame)
                                .min(max_vis_len);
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
            let cross_dst_idx = drag
                .target_track_idx
                .filter(|&dst| {
                    drag.kind == ClipDragKind::Move
                        && dst != drag.track_idx
                        && dst < self.project.tracks.len()
                });

            if let Some(dst_idx) = cross_dst_idx {
                if let Some(new_start) = self.project.tracks[drag.track_idx]
                    .clip_by_id(drag.clip_id)
                    .map(|c| c.start_frame)
                {
                    let dst_id = self.project.tracks[dst_idx].id;
                    if let Some(msg) = self.project.finish_move_clip_to_track(
                        drag.track_id,
                        drag.clip_id,
                        drag.orig_clips,
                        dst_id,
                        new_start,
                    ) {
                        self.mix_dirty = true;
                        self.sync_mix_to_audio();
                        self.status_notice = Some(msg);
                    }
                }
            } else {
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
    }

    pub(super) fn trigger_split_at_playhead(&mut self) {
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

    pub(super) fn start_recording(&mut self) {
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
        let track_end = self.project.tracks[active_idx].end_frame();

        // If this track already has clips, append at (or after) the end of the current clips
        // so a new recording never overlays on top of an existing clip on the same track.
        let start_frame = if total_before == 0 {
            0
        } else {
            self.audio.playhead_frames().max(track_end)
        };
        self.record_start_frame = start_frame;

        self.project.push_track_clips_undo(active_idx, "recording");

        let target_id = self.project.tracks[active_idx].id;
        let target_name = self.project.tracks[active_idx].name.clone();
        let has_existing_audio = self.project.has_other_audible_audio(target_id)
            || (!self.project.tracks[active_idx].is_empty()
                && self.project.is_track_audible(active_idx));
        let count_in = self.project.count_in_enabled && self.audio.output_rate.is_some();
        let apply_sync = has_existing_audio
            || self.project.click_enabled
            || count_in
            || self.project.drums.enabled;

        self.project
            .prepare_track_for_recording(active_idx, start_frame);

        self.playback_metro_on = false;
        self.audio
            .set_metronome(self.project.click_enabled, self.project.bpm);
        self.sync_loop_to_audio();
        self.sync_drums_to_audio();
        self.sync_mix_to_audio();

        match self.audio.start_overdub(
            start_frame,
            None,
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
                } else if has_existing_audio {
                    self.status_notice = Some(format!(
                        "Recording new clip on \"{target_name}\"..."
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

    pub(super) fn stop_all(&mut self) {
        let was_counting_in = self.audio.is_counting_in();
        let was_calibrating = self.calibrating;
        let was_recording = (self.audio.is_recording() || self.recording_in_progress) && !was_calibrating;
        self.audio.stop_all();
        self.recording_in_progress = false;
        self.calibrating = false;
        self.playback_metro_on = false;
        self.audio
            .set_metronome(self.project.click_enabled, self.project.bpm);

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
            self.project
                .active_track_mut()
                .clips
                .sort_by_key(|c| c.start_frame);
            self.project.dirty = true;
            self.mix_dirty = true;
            self.sync_mix_to_audio();
            self.audio.seek_playback(self.record_start_frame);
            let name = self.project.active_track().name.clone();
            self.status_notice = Some(format!("Recorded \"{name}\" — press Play to hear the mix!"));
        }
    }

    pub(super) fn start_playback(&mut self) {
        if self.is_worker_busy() {
            return;
        }
        self.status_notice = None;
        let can_play = self.project.has_any_audio() || self.project.drums.enabled;
        if !can_play {
            self.status_notice =
                Some("Record guitar, import a backing track, or turn on Drums first!".into());
            return;
        }
        self.playback_metro_on = false;
        self.audio.set_metronome(false, self.project.bpm);
        self.sync_loop_to_audio();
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

    pub(super) fn trigger_undo(&mut self) {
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

}
