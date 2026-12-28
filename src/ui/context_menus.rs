use eframe::egui::{self, CornerRadius, Order, Pos2, Rect, RichText, Stroke};

use crate::project::{Clip, SectionMarker, Track, MIN_CLIP_FRAMES, SECTION_PRESETS, TRACK_PALETTE};

use super::ruler::MarkerAction;
use super::{theme, StrumBoxApp};

const COLOR_NAMES: [&str; 6] = ["Coral", "Sky Blue", "Amber", "Mint", "Purple", "Orange"];

/// Action chosen from right-clicking a waveform clip.
#[derive(Debug, Clone, Copy)]
pub(super) enum ClipContextAction {
    SplitAt(usize),
    Repeat { clip_id: usize },
    MoveToTrack { clip_id: usize, dst_track_id: usize },
    DuplicateTrack,
    AutoLevel,
    ResetFades { clip_id: usize },
    RestoreFull,
    DeleteClip { clip_id: usize },
}

/// Action chosen from right-clicking a track header card.
#[derive(Debug, Clone, Copy)]
pub(super) enum TrackContextAction {
    OpenFx,
    SetColor(usize),
    MoveUp,
    MoveDown,
    ToggleMute,
    ToggleSolo,
    Duplicate,
    Clear,
    Delete,
}

/// Action chosen from right-clicking the bar ruler.
#[derive(Debug, Clone, Copy)]
pub(super) enum RulerContextAction {
    AddPresetMarker {
        bar: usize,
        label: &'static str,
        color_index: usize,
    },
    OpenMarkerDialog(usize),
    SetLoopStart(usize),
    SetLoopEnd(usize),
    JumpToBar(usize),
}

/// Attach the right-click context menu to a waveform clip's body response.
/// Captures the exact timeline frame where the user right-clicked so "Split Here" lands on the spot.
#[allow(clippy::too_many_arguments)]
pub(super) fn attach_clip_context_menu(
    body_resp: &egui::Response,
    track: &Track,
    all_tracks: &[Track],
    clip: &Clip,
    clicked_frame: Option<usize>,
    allow_edit: bool,
    out: &mut Option<ClipContextAction>,
) {
    if !allow_edit {
        return;
    }
    let pos_id = body_resp.id.with("ctx_split_frame");
    if body_resp.secondary_clicked() {
        if let Some(frame) = clicked_frame {
            body_resp
                .ctx
                .memory_mut(|m| m.data.insert_temp(pos_id, frame));
        }
    }

    body_resp.context_menu(|ui| {
        ui.set_min_width(170.0);
        let split_frame = ui
            .ctx()
            .memory(|m| m.data.get_temp::<usize>(pos_id))
            .unwrap_or_else(|| clip.start_frame + clip.visible_len() / 2);
        let can_split = split_frame >= clip.start_frame + MIN_CLIP_FRAMES
            && split_frame + MIN_CLIP_FRAMES <= clip.end_frame();

        if ui
            .add_enabled(can_split, egui::Button::new("Split Here"))
            .on_disabled_hover_text("Right-click closer to the middle of the clip to split")
            .clicked()
        {
            *out = Some(ClipContextAction::SplitAt(split_frame));
            ui.close_menu();
        }

        if ui.button("Repeat Clip").clicked() {
            *out = Some(ClipContextAction::Repeat { clip_id: clip.id });
            ui.close_menu();
        }
        if all_tracks.len() > 1 {
            ui.menu_button("Move to Track", |ui| {
                for other in all_tracks {
                    if other.id == track.id {
                        continue;
                    }
                    if ui
                        .button(RichText::new(&other.name).color(other.color.accent))
                        .clicked()
                    {
                        *out = Some(ClipContextAction::MoveToTrack {
                            clip_id: clip.id,
                            dst_track_id: other.id,
                        });
                        ui.close_menu();
                    }
                }
            });
        }
        if ui.button("Duplicate to New Track").clicked() {
            *out = Some(ClipContextAction::DuplicateTrack);
            ui.close_menu();
        }

        ui.separator();

        if ui.button("Auto-Level (-3 dB)").clicked() {
            *out = Some(ClipContextAction::AutoLevel);
            ui.close_menu();
        }
        if clip.fade_in_frames > 0 || clip.fade_out_frames > 0 {
            if ui.button("Reset Fades").clicked() {
                *out = Some(ClipContextAction::ResetFades { clip_id: clip.id });
                ui.close_menu();
            }
        }
        if track.is_trimmed() {
            if ui.button("Restore Full Clip").clicked() {
                *out = Some(ClipContextAction::RestoreFull);
                ui.close_menu();
            }
        }

        ui.separator();

        if ui
            .button(RichText::new("Delete Clip").color(theme::clip_text()))
            .clicked()
        {
            *out = Some(ClipContextAction::DeleteClip { clip_id: clip.id });
            ui.close_menu();
        }
    });
}

/// Attach the right-click context menu to the bar ruler (`Bar 1`, `Bar 2`, ...).
pub(super) fn attach_ruler_context_menu(
    ruler_resp: &egui::Response,
    clicked_bar: Option<usize>,
    allow_edit: bool,
    out: &mut Option<RulerContextAction>,
) {
    if !allow_edit {
        return;
    }
    let bar_id = ruler_resp.id.with("ctx_ruler_bar");
    if ruler_resp.secondary_clicked() {
        if let Some(bar) = clicked_bar {
            ruler_resp
                .ctx
                .memory_mut(|m| m.data.insert_temp(bar_id, bar));
        }
    }

    ruler_resp.context_menu(|ui| {
        ui.set_min_width(185.0);
        let bar = ui
            .ctx()
            .memory(|m| m.data.get_temp::<usize>(bar_id))
            .unwrap_or(1)
            .max(1);

        ui.label(
            RichText::new(format!("Bar {bar}"))
                .size(11.5)
                .strong()
                .color(theme::text_muted()),
        );
        ui.separator();

        ui.menu_button(format!("Add Section at Bar {bar}"), |ui| {
            for &(label, color_idx) in &SECTION_PRESETS {
                let col = TRACK_PALETTE[color_idx % TRACK_PALETTE.len()].accent;
                if ui
                    .button(RichText::new(format!("●  {label}")).color(col))
                    .clicked()
                {
                    *out = Some(RulerContextAction::AddPresetMarker {
                        bar,
                        label,
                        color_index: color_idx,
                    });
                    ui.close_menu();
                }
            }
            ui.separator();
            if ui.button("Custom...").clicked() {
                *out = Some(RulerContextAction::OpenMarkerDialog(bar));
                ui.close_menu();
            }
        });

        ui.separator();

        if ui.button(format!("Set Loop Start (Bar {bar})")).clicked() {
            *out = Some(RulerContextAction::SetLoopStart(bar));
            ui.close_menu();
        }
        if ui
            .button(format!("Set Loop End (through Bar {bar})"))
            .clicked()
        {
            *out = Some(RulerContextAction::SetLoopEnd(bar));
            ui.close_menu();
        }

        ui.separator();

        if ui.button(format!("Jump Playhead to Bar {bar}")).clicked() {
            *out = Some(RulerContextAction::JumpToBar(bar));
            ui.close_menu();
        }
    });
}

/// Attach the right-click context menu to an existing Section Marker pill (`Intro`, `Verse`, ...).
pub(super) fn attach_marker_context_menu(
    marker_resp: &egui::Response,
    sec: &SectionMarker,
    allow_edit: bool,
    out: &mut Option<MarkerAction>,
) {
    marker_resp.context_menu(|ui| {
        ui.set_min_width(155.0);
        if ui
            .button(format!("Jump to {} (Bar {})", sec.label, sec.bar))
            .clicked()
        {
            *out = Some(MarkerAction::JumpToBar(sec.bar));
            ui.close_menu();
        }
        if allow_edit {
            if ui.button("Edit Label / Color...").clicked() {
                *out = Some(MarkerAction::Edit(sec.id));
                ui.close_menu();
            }
            ui.separator();
            if ui
                .button(RichText::new("Remove Marker").color(theme::clip_text()))
                .clicked()
            {
                *out = Some(MarkerAction::Remove(sec.id));
                ui.close_menu();
            }
        }
    });
}

/// Show a passive right-click context menu for a Track Header Card without stealing any left-clicks
/// from sliders, text edits, or buttons inside the card.
#[allow(clippy::too_many_arguments)]
pub(super) fn show_track_card_context_menu(
    ui: &egui::Ui,
    card_rect: Rect,
    track: &Track,
    idx: usize,
    track_count: usize,
    busy: bool,
) -> Option<TrackContextAction> {
    let menu_id = ui.id().with(("track_ctx_menu", track.id));
    let pos_id = menu_id.with("pos");

    if !busy
        && ui.rect_contains_pointer(card_rect)
        && ui.input(|i| i.pointer.secondary_clicked())
    {
        if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
            ui.ctx().memory_mut(|m| {
                m.data.insert_temp(pos_id, pos);
                m.open_popup(menu_id);
            });
        }
    }

    if !ui.ctx().memory(|m| m.is_popup_open(menu_id)) {
        return None;
    }

    let pos = ui
        .ctx()
        .memory(|m| m.data.get_temp::<Pos2>(pos_id))
        .unwrap_or_else(|| card_rect.center());

    let mut action: Option<TrackContextAction> = None;
    let mut close = false;
    let has_audio = !track.is_empty();

    let area_resp = egui::Area::new(menu_id)
        .order(Order::Foreground)
        .fixed_pos(pos)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style())
                .corner_radius(CornerRadius::same(10))
                .show(ui, |ui| {
                    ui.set_min_width(175.0);
                    ui.label(
                        RichText::new(&track.name)
                            .size(11.5)
                            .strong()
                            .color(theme::text_muted()),
                    );
                    ui.separator();

                    if ui.button("Open Pedalboard (FX)...").clicked() {
                        action = Some(TrackContextAction::OpenFx);
                        close = true;
                    }
                    ui.separator();

                    // 6-swatch Track Color picker row
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        ui.label(RichText::new("Color:").size(11.5).color(theme::text_secondary()));
                        for (ci, pal) in TRACK_PALETTE.iter().enumerate() {
                            let (r, resp) = ui
                                .allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
                            ui.painter()
                                .circle_filled(r.center(), 6.5, pal.accent);
                            if ci == track.color_index {
                                ui.painter().circle_stroke(
                                    r.center(),
                                    7.5,
                                    Stroke::new(1.5_f32, theme::text_primary()),
                                );
                            }
                            if resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(COLOR_NAMES[ci])
                                .clicked()
                            {
                                action = Some(TrackContextAction::SetColor(ci));
                                close = true;
                            }
                        }
                    });

                    ui.separator();

                    if ui
                        .button(if track.muted { "Unmute Track" } else { "Mute Track" })
                        .clicked()
                    {
                        action = Some(TrackContextAction::ToggleMute);
                        close = true;
                    }
                    if ui
                        .button(if track.solo { "Turn Off Solo" } else { "Solo Track" })
                        .clicked()
                    {
                        action = Some(TrackContextAction::ToggleSolo);
                        close = true;
                    }

                    ui.separator();

                    if ui
                        .add_enabled(idx > 0, egui::Button::new("Move Track Up"))
                        .clicked()
                    {
                        action = Some(TrackContextAction::MoveUp);
                        close = true;
                    }
                    if ui
                        .add_enabled(idx + 1 < track_count, egui::Button::new("Move Track Down"))
                        .clicked()
                    {
                        action = Some(TrackContextAction::MoveDown);
                        close = true;
                    }

                    ui.separator();

                    if ui
                        .add_enabled(has_audio, egui::Button::new("Duplicate Track"))
                        .clicked()
                    {
                        action = Some(TrackContextAction::Duplicate);
                        close = true;
                    }
                    if ui
                        .add_enabled(!track.is_backing && has_audio, egui::Button::new("Clear Track"))
                        .clicked()
                    {
                        action = Some(TrackContextAction::Clear);
                        close = true;
                    }
                    if ui
                        .button(
                            RichText::new(if track_count > 1 {
                                "Delete Track"
                            } else {
                                "Clear Track"
                            })
                            .color(theme::clip_text()),
                        )
                        .clicked()
                    {
                        action = Some(TrackContextAction::Delete);
                        close = true;
                    }
                });
        });

    let (any_click, secondary_click, click_pos, escape_pressed) = ui.input(|i| {
        (
            i.pointer.primary_clicked() || i.pointer.secondary_clicked(),
            i.pointer.secondary_clicked(),
            i.pointer.interact_pos(),
            i.key_pressed(egui::Key::Escape),
        )
    });
    let in_menu = click_pos.is_some_and(|p| area_resp.response.rect.contains(p));
    let in_card = ui.rect_contains_pointer(card_rect);
    let clicked_outside = any_click && !in_menu && !(secondary_click && in_card);
    if close || clicked_outside || escape_pressed {
        ui.ctx().memory_mut(|m| m.close_popup());
    }

    action
}

impl StrumBoxApp {
    /// Execute a deferred action from right-clicking a waveform clip.
    pub(super) fn apply_clip_context_action(&mut self, track_idx: usize, action: ClipContextAction) {
        let Some(track_id) = self.project.tracks.get(track_idx).map(|t| t.id) else {
            return;
        };
        match action {
            ClipContextAction::SplitAt(frame) => {
                self.stop_all();
                if let Some(msg) = self.project.split_track_at_frame(track_idx, frame) {
                    self.mix_dirty = true;
                    self.sync_mix_to_audio();
                    self.status_notice = Some(msg);
                }
            }
            ClipContextAction::Repeat { clip_id } => {
                self.stop_all();
                self.project.selected_clip = Some((track_id, clip_id));
                if let Some(msg) = self.project.repeat_track_clip(track_idx) {
                    self.mix_dirty = true;
                    self.sync_mix_to_audio();
                    self.status_notice = Some(msg);
                }
            }
            ClipContextAction::MoveToTrack {
                clip_id,
                dst_track_id,
            } => {
                self.stop_all();
                if let Some(msg) = self
                    .project
                    .move_clip_to_track(track_id, clip_id, dst_track_id)
                {
                    self.mix_dirty = true;
                    self.sync_mix_to_audio();
                    self.status_notice = Some(msg);
                }
            }
            ClipContextAction::DuplicateTrack => {
                self.stop_all();
                if let Some(msg) = self.project.duplicate_track(track_idx) {
                    self.mix_dirty = true;
                    self.sync_mix_to_audio();
                    self.status_notice = Some(msg);
                }
            }
            ClipContextAction::AutoLevel => {
                self.stop_all();
                if let Some(msg) = self.project.auto_level_track(track_idx) {
                    self.mix_dirty = true;
                    self.sync_mix_to_audio();
                    self.status_notice = Some(msg);
                }
            }
            ClipContextAction::ResetFades { clip_id } => {
                self.project.push_track_clips_undo(track_idx, "reset fades");
                if let Some(c) = self.project.tracks[track_idx].clip_by_id_mut(clip_id) {
                    c.fade_in_frames = 0;
                    c.fade_out_frames = 0;
                }
                self.project.dirty = true;
                self.mix_dirty = true;
                self.sync_mix_to_audio();
                let name = self.project.tracks[track_idx].name.clone();
                self.status_notice = Some(format!("Cleared fades on \"{name}\" (Ctrl+Z to undo)"));
            }
            ClipContextAction::RestoreFull => {
                let name = self.project.tracks[track_idx].name.clone();
                let before_count = self.project.tracks[track_idx].clips.len();
                self.project
                    .push_track_clips_undo(track_idx, "restore full clip");
                self.project.tracks[track_idx].reset_all_trims();
                let after_count = self.project.tracks[track_idx].clips.len();
                if let Some((sel_tid, sel_cid)) = self.project.selected_clip {
                    if sel_tid == track_id
                        && self.project.tracks[track_idx].clip_by_id(sel_cid).is_none()
                    {
                        self.project.selected_clip = self.project.tracks[track_idx]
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
            ClipContextAction::DeleteClip { clip_id } => {
                self.stop_all();
                if let Some(msg) = self.project.delete_clip(track_id, clip_id) {
                    self.mix_dirty = true;
                    self.sync_mix_to_audio();
                    self.status_notice = Some(msg);
                }
            }
        }
    }

    /// Execute a deferred action from right-clicking the bar ruler.
    pub(super) fn apply_ruler_context_action(&mut self, action: RulerContextAction) {
        match action {
            RulerContextAction::AddPresetMarker {
                bar,
                label,
                color_index,
            } => {
                let msg = self.project.add_section_marker(bar, label, color_index);
                self.status_notice = Some(msg);
            }
            RulerContextAction::OpenMarkerDialog(bar) => {
                self.marker_dialog_bar = Some(bar.max(1));
                self.marker_custom_label.clear();
            }
            RulerContextAction::SetLoopStart(bar) => {
                let bar = bar.max(1);
                self.project.loop_start_bar = bar;
                if self.project.loop_end_bar <= bar {
                    self.project.loop_end_bar = bar + 1;
                }
                self.project.loop_enabled = true;
                self.project.dirty = true;
                self.sync_loop_to_audio();
                self.status_notice = Some(format!(
                    "Loop set to Bars {}–{}",
                    self.project.loop_start_bar,
                    self.project.loop_end_bar - 1
                ));
            }
            RulerContextAction::SetLoopEnd(bar) => {
                let end_excl = bar.max(1) + 1;
                if self.project.loop_start_bar >= end_excl {
                    self.project.loop_start_bar = bar.max(1);
                }
                self.project.loop_end_bar = end_excl;
                self.project.loop_enabled = true;
                self.project.dirty = true;
                self.sync_loop_to_audio();
                self.status_notice = Some(format!(
                    "Loop set to Bars {}–{}",
                    self.project.loop_start_bar,
                    self.project.loop_end_bar - 1
                ));
            }
            RulerContextAction::JumpToBar(bar) => {
                let frame = self.project.bar_to_frame(bar);
                self.audio.seek_playback(frame);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_right_clicks_on_track_card_do_not_deadlock() {
        let ctx = egui::Context::default();
        let track = Track::new(1, "Guitar 1", 0);
        let card_rect = Rect::from_min_size(Pos2::new(10.0, 10.0), egui::vec2(290.0, 104.0));

        // Simulate 4 consecutive right-clicks on the same track card (press + release each time)
        for click_i in 0..4 {
            let pos = Pos2::new(40.0 + click_i as f32 * 10.0, 40.0);
            for pressed in [true, false] {
                let raw = egui::RawInput {
                    events: vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Secondary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                };
                let _ = ctx.run(raw, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let _ = show_track_card_context_menu(ui, card_rect, &track, 0, 2, false);
                    });
                });
            }
        }
    }
}
