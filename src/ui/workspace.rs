use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke};

use super::context_menus::{ClipContextAction, RulerContextAction};
use super::drag::ClipDragState;
use super::track_actions::paint_action_pill;
use super::track_card::show_track_card;
use super::waveform::{self, ClipDragKind, MarkerAction, TimelineScale};
use super::{theme, StrumBoxApp, TRACK_HEADER_WIDTH, TRACK_ROW_HEIGHT};

impl StrumBoxApp {
    pub(super) fn show_multitrack_workspace(&mut self, ui: &mut egui::Ui) {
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
        let mut ruler_context: Option<RulerContextAction> = None;
        let mut clip_context: Option<(usize, ClipContextAction)> = None;
        let mut marker_action: Option<MarkerAction> = None;
        let mut delete_track_idx: Option<usize> = None;
        let mut duplicate_track_idx: Option<usize> = None;
        let mut repeat_track_idx: Option<usize> = None;
        let mut auto_level_idx: Option<usize> = None;
        let mut clear_track_idx: Option<usize> = None;
        let mut reset_trim_idx: Option<usize> = None;
        let mut open_fx_track_id: Option<usize> = None;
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
                let tracks_scroll_h = (available_h - 52.0).max(108.0);
                let active_idx = self.project.active_track;
                let track_count = self.project.tracks.len();
                let active_drag_info = self
                    .clip_drag
                    .as_ref()
                    .map(|d| (d.track_id, d.clip_id, d.kind));
                let selected_clip = self.project.selected_clip;
                let current_bar = self.project.frame_to_bar(playhead_frames);

                let max_h_scroll = (zoomed_timeline_width - available_timeline_viewport).max(0.0);
                self.timeline_scroll_x = self.timeline_scroll_x.clamp(0.0, max_h_scroll);

                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);

                // 1. PINNED STICKY HEADER (locked in place while scrolling tracks vertically):
                //    Left: SECTIONS (22 px) + TRACKS (30 px) | Right: Section Markers (22 px) + Bar Ruler (30 px)
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);

                    // Left pinned header (290 px x 52 px)
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                        ui.spacing_mut().interact_size.y = 16.0;
                        ui.set_width(TRACK_HEADER_WIDTH);

                        // Top-left SECTIONS cell (22 px exact match with section markers strip)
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
                                            if paint_action_pill(
                                                ui,
                                                egui::vec2(48.0, 16.0),
                                                "+ Mark",
                                                &egui::FontId::proportional(10.0),
                                                Color32::WHITE,
                                                theme::SKY_BLUE,
                                                !busy,
                                                "Add an Intro / Verse / Chorus section marker at the current bar",
                                            ) {
                                                marker_action = Some(
                                                    MarkerAction::AddAtBar(current_bar),
                                                );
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
                    });

                    // Right pinned header (horizontally synced with the track lanes below)
                    let header_scroll_out = egui::ScrollArea::horizontal()
                        .id_salt("timeline_header_h_scroll")
                        .scroll_bar_visibility(
                            egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                        )
                        .horizontal_scroll_offset(self.timeline_scroll_x)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);

                                if let Some(ma) = waveform::show_section_markers_bar(
                                    ui,
                                    zoomed_timeline_width,
                                    scale,
                                    &self.project.sections,
                                    !busy && self.clip_drag.is_none(),
                                ) {
                                    marker_action = Some(ma);
                                }

                                let ruler_out = waveform::show_timeline_ruler(
                                    ui,
                                    zoomed_timeline_width,
                                    scale,
                                    playhead_frames,
                                    scale.visible_frames,
                                    !busy && self.clip_drag.is_none(),
                                    snap_guide,
                                    loop_range,
                                );
                                if let Some(frame) = ruler_out.seek_frame {
                                    seek_to_frame = Some(frame);
                                }
                                if let Some(rc) = ruler_out.context_action {
                                    ruler_context = Some(rc);
                                }
                            });
                        });
                    if (header_scroll_out.state.offset.x - self.timeline_scroll_x).abs() > 0.1 {
                        self.timeline_scroll_x = header_scroll_out.state.offset.x;
                    }
                });

                // 2. VERTICALLY SCROLLABLE TRACKS BODY (Track Cards on left + Waveform Lanes on right)
                egui::ScrollArea::vertical()
                    .id_salt("timeline_tracks_v_scroll")
                    .max_height(tracks_scroll_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);

                            // LEFT PINNED COLUMN: TRACK CARDS (104 px each)
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                                ui.spacing_mut().interact_size.y = 20.0;
                                ui.set_width(TRACK_HEADER_WIDTH);

                                // Stacked Track Header Cards (104 px exact match with each lane)
                                for idx in 0..track_count {
                                    let is_active = idx == active_idx;
                                    let is_recording_this = is_recording && is_active;
                                    let track = &mut self.project.tracks[idx];
                                    let outcome = show_track_card(
                                        ui,
                                        track,
                                        idx,
                                        track_count,
                                        is_active,
                                        is_recording_this,
                                        busy,
                                        self.track_drag.is_some(),
                                    );
                                    if idx == 0 {
                                        first_track_top_y = Some(outcome.strip_top_y);
                                    }
                                    if outcome.any_edit {
                                        any_edit = true;
                                    }
                                    if outcome.mix_changed {
                                        mix_updates.push((
                                            track.id,
                                            track.volume,
                                            track.pan,
                                            track.muted,
                                            track.solo,
                                        ));
                                    }
                                    if outcome.select_track {
                                        select_track_idx = Some(idx);
                                    }
                                    if outcome.start_reorder_drag {
                                        self.track_drag = Some((idx, idx));
                                    }
                                    if let Some(target) = outcome.move_to {
                                        move_track_req = Some((idx, target));
                                    }
                                    if outcome.duplicate {
                                        duplicate_track_idx = Some(idx);
                                    }
                                    if outcome.repeat {
                                        repeat_track_idx = Some(idx);
                                    }
                                    if outcome.auto_level {
                                        auto_level_idx = Some(idx);
                                    }
                                    if outcome.reset_trim {
                                        reset_trim_idx = Some(idx);
                                    }
                                    if outcome.open_fx {
                                        open_fx_track_id = Some(track.id);
                                    }
                                    if outcome.clear {
                                        clear_track_idx = Some(idx);
                                    }
                                    if outcome.delete {
                                        delete_track_idx = Some(idx);
                                    }
                                }
                            });

                            // RIGHT SCROLLABLE COLUMN: TRACK LANES (synced horizontally with pinned ruler)
                            let lanes_scroll_out = egui::ScrollArea::horizontal()
                                .id_salt("timeline_h_scroll")
                                .horizontal_scroll_offset(self.timeline_scroll_x)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);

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

                                            let is_drop_target = self.clip_drag.as_ref().is_some_and(
                                                |d| {
                                                    d.kind == ClipDragKind::Move
                                                        && d.target_track_idx == Some(idx)
                                                        && d.track_idx != idx
                                                },
                                            );
                                            let lane_action = waveform::show_track_lane(
                                                ui,
                                                zoomed_timeline_width,
                                                track,
                                                &self.project.tracks,
                                                scale,
                                                playhead_frames,
                                                is_recording_this,
                                                is_active,
                                                is_audible,
                                                !busy,
                                                idx + 1 == track_count,
                                                is_drop_target,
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
                                            if let Some(cc) = lane_action.clip_context {
                                                if !busy {
                                                    clip_context = Some((idx, cc));
                                                }
                                            }
                                        }
                                    });
                                });
                            if (lanes_scroll_out.state.offset.x - self.timeline_scroll_x).abs()
                                > 0.1
                            {
                                self.timeline_scroll_x = lanes_scroll_out.state.offset.x;
                            }
                        });
                    });
            });

        self.first_lane_top_y = first_track_top_y;

        // Live vertical track reorder drag indicator & drop handler
        self.update_track_reorder_drag(
            ui,
            timeline_card.response.rect,
            first_track_top_y,
            busy,
            &mut move_track_req,
        );

        // Bottom Action Row: + Add Guitar / Drum / Backing + Zoom + Status Pill + Hints
        self.show_bottom_action_row(ui, is_recording, busy);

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
                        target_track_idx: Some(idx),
                    });
                }
            }
        }
        if let Some(idx) = select_track_idx {
            if idx < self.project.tracks.len() && !self.project.tracks[idx].is_backing {
                self.project.active_track = idx;
                if self.fx_drawer_track_id.is_some() {
                    self.fx_drawer_track_id = Some(self.project.tracks[idx].id);
                }
                self.sync_live_fx_to_audio();
            }
        }
        if let Some(tid) = open_fx_track_id {
            self.toggle_fx_drawer_for_track(tid);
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
                MarkerAction::Edit(id) => {
                    if let Some(sec) = self.project.sections.iter().find(|s| s.id == id) {
                        self.marker_dialog_bar = Some(sec.bar);
                        self.marker_custom_label = sec.label.clone();
                    }
                }
                MarkerAction::AddAtBar(bar) => {
                    self.marker_dialog_bar = Some(bar.max(1));
                    self.marker_custom_label.clear();
                }
            }
        }
        if let Some(rc) = ruler_context {
            self.apply_ruler_context_action(rc);
        }
        if let Some((idx, cc)) = clip_context {
            self.apply_clip_context_action(idx, cc);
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
                let track_id = t.id;
                let before_count = t.clips.len();
                self.project.push_track_clips_undo(idx, "restore full clip");
                self.project.tracks[idx].reset_all_trims();
                let after_count = self.project.tracks[idx].clips.len();
                if let Some((sel_tid, sel_cid)) = self.project.selected_clip {
                    if sel_tid == track_id && self.project.tracks[idx].clip_by_id(sel_cid).is_none()
                    {
                        self.project.selected_clip = self.project.tracks[idx]
                            .clips
                            .first()
                            .map(|c| (track_id, c.id));
                    }
                }
                self.project.dirty = true;
                self.mix_dirty = true;
                self.sync_mix_to_audio();
                self.status_notice = Some(if before_count > after_count && after_count == 1 {
                    format!("Restored \"{name}\" back to 1 full clip (Ctrl+Z to undo)")
                } else {
                    format!("Restored full clip on \"{name}\"")
                });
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

    fn update_track_reorder_drag(
        &mut self,
        ui: &egui::Ui,
        card_rect: egui::Rect,
        first_track_top_y: Option<f32>,
        busy: bool,
        move_track_req: &mut Option<(usize, usize)>,
    ) {
        let Some((from_idx, prev_target)) = self.track_drag else {
            return;
        };
        let track_count = self.project.tracks.len();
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
                .clamp(card_rect.top() + 54.0, card_rect.bottom() - 2.0);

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
                    *move_track_req = Some((from_idx, target_idx));
                }
            }
        } else if !pointer_down {
            self.track_drag = None;
        }
    }
}
