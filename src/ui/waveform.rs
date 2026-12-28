use eframe::egui::{self, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Stroke, StrokeKind};

use crate::audio::resampler::INTERNAL_SAMPLE_RATE;
use crate::project::Track;

use super::clip_paint::{paint_clip, ClipPaintInput};
use super::context_menus::{attach_clip_context_menu, ClipContextAction};
use super::theme;

pub(super) use super::ruler::{
    show_section_markers_bar, show_timeline_ruler, MarkerAction, TimelineScale,
};

/// Which drag gesture the user initiated on one of a track's waveform clips.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipDragKind {
    Move,
    TrimLeft,
    TrimRight,
    FadeIn,
    FadeOut,
}

/// Payload emitted on the frame a user begins dragging, cropping, or fading a specific clip.
#[derive(Debug, Clone, Copy)]
pub struct ClipDragStart {
    pub clip_id: usize,
    pub kind: ClipDragKind,
    pub pointer_x: f32,
    pub lane_width: f32,
}

/// Interaction result from a single multi-clip track lane.
pub(super) struct LaneAction {
    pub select_track: bool,
    pub select_clip: Option<usize>,
    pub drag_started: Option<ClipDragStart>,
    pub clip_context: Option<ClipContextAction>,
}

/// Draw one multi-clip color-coded track waveform lane aligned to `scale`, with interactive
/// drag-to-move body, left/right non-destructive crop handles, and top-corner Fade-In / Fade-Out handles.
#[allow(clippy::too_many_arguments)]
pub(super) fn show_track_lane(
    ui: &mut egui::Ui,
    timeline_width: f32,
    track: &Track,
    all_tracks: &[Track],
    scale: TimelineScale,
    playhead_frames: usize,
    is_recording_this: bool,
    is_active: bool,
    is_audible: bool,
    allow_edit: bool,
    is_last_track: bool,
    is_drop_target: bool,
    selected_clip_id: Option<usize>,
    active_drag: Option<(usize, ClipDragKind)>,
    snap_guide_frame: Option<usize>,
    loop_range: Option<(usize, usize)>,
) -> LaneAction {
    let desired = egui::vec2(timeline_width.max(320.0), 104.0);
    let (rect, lane_response) = ui.allocate_exact_size(desired, egui::Sense::click());
    let painter = ui.painter_at(rect);

    let mut select_track = false;
    let mut select_clip: Option<usize> = None;
    let mut drag_started: Option<ClipDragStart> = None;
    let mut clip_context: Option<ClipContextAction> = None;

    let lane_bg = if is_active && !track.is_backing {
        theme::active_lane_bg()
    } else {
        theme::card_bg()
    };
    let lane_radius = if is_last_track {
        CornerRadius {
            nw: 0,
            ne: 0,
            sw: 0,
            se: 15,
        }
    } else {
        CornerRadius::ZERO
    };
    painter.rect_filled(rect, lane_radius, lane_bg);

    // Subtle emerald wash across active A-B loop region
    if let Some((ls, le)) = loop_range {
        if le > ls {
            let lx0 = scale.frame_to_x(ls, rect);
            let lx1 = scale.frame_to_x(le, rect);
            if lx1 > lx0 + 1.0 {
                painter.rect_filled(
                    Rect::from_min_max(Pos2::new(lx0, rect.top()), Pos2::new(lx1, rect.bottom())),
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(0x10, 0xB9, 0x81, 18),
                );
            }
        }
    }

    // Subtle bar & beat grid lines
    let bar_width = rect.width() / scale.needed_bars as f32;
    let bar_step = if bar_width < 18.0 {
        4
    } else if bar_width < 32.0 {
        2
    } else {
        1
    };
    let beat_line_col = theme::adaptive(
        Color32::from_rgba_unmultiplied(0xCB, 0xD5, 0xE1, 95),
        Color32::from_rgba_unmultiplied(0x47, 0x55, 0x69, 80),
    );
    let bar_line_col = theme::adaptive(
        Color32::from_rgba_unmultiplied(0x94, 0xA3, 0xB8, 125),
        Color32::from_rgba_unmultiplied(0x64, 0x74, 0x8B, 130),
    );
    for bar in 0..scale.needed_bars {
        let x = rect.left() + bar as f32 * bar_width;
        if bar_width >= 44.0 {
            for beat in 1..4 {
                let bx = x + (beat as f32 / 4.0) * bar_width;
                painter.line_segment(
                    [Pos2::new(bx, rect.top()), Pos2::new(bx, rect.bottom())],
                    Stroke::new(1.0_f32, beat_line_col),
                );
            }
        }
        if bar > 0 && bar % bar_step == 0 {
            painter.line_segment(
                [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                Stroke::new(1.0_f32, bar_line_col),
            );
        }
    }

    let inner_rect = rect.shrink2(egui::vec2(6.0, 9.0));
    let has_visible_clips = track.clips.iter().any(|c| !c.visible_peaks().is_empty());

    if !has_visible_clips {
        let bg = if is_active {
            let soft = theme::track_soft_bg(track.color.accent, track.color.soft);
            if theme::is_dark_mode() {
                soft
            } else {
                Color32::from_rgba_unmultiplied(soft.r(), soft.g(), soft.b(), 170)
            }
        } else {
            theme::subtle_bg()
        };
        let border_col = if is_active {
            track.color.accent
        } else {
            theme::border_color()
        };
        painter.rect_filled(inner_rect, CornerRadius::same(10), bg);
        painter.rect_stroke(
            inner_rect,
            CornerRadius::same(10),
            Stroke::new(1.5_f32, border_col),
            StrokeKind::Inside,
        );

        let msg = if is_recording_this {
            "Recording..."
        } else if is_active {
            "Ready to record — press Record to start"
        } else {
            "Click this lane to record here"
        };
        painter.text(
            inner_rect.center(),
            egui::Align2::CENTER_CENTER,
            msg,
            FontId::proportional(13.0),
            if is_active {
                theme::adaptive(track.color.text, theme::text_primary())
            } else {
                theme::text_muted()
            },
        );
        if !track.is_backing && lane_response.clicked() {
            select_track = true;
        }
    } else {
        for clip in &track.clips {
            let vis_peaks = clip.visible_peaks();
            if vis_peaks.is_empty() {
                continue;
            }
            let x0 = scale.frame_to_x(clip.start_frame, inner_rect);
            let x1 = scale
                .frame_to_x(clip.end_frame(), inner_rect)
                .max(x0 + 18.0)
                .min(inner_rect.right());
            let audio_rect = Rect::from_min_max(
                Pos2::new(x0, inner_rect.top()),
                Pos2::new(x1, inner_rect.bottom()),
            );

            let clip_drag_kind = active_drag.and_then(|(cid, k)| {
                if cid == clip.id {
                    Some(k)
                } else {
                    None
                }
            });
            let is_selected_clip = selected_clip_id == Some(clip.id);

            let fade_h = 16.0_f32;
            let handle_w = (audio_rect.width() * 0.16).clamp(8.0, 12.0);
            let left_trim_rect = Rect::from_min_max(
                Pos2::new(audio_rect.left(), audio_rect.top() + fade_h),
                Pos2::new(audio_rect.left() + handle_w, audio_rect.bottom()),
            );
            let right_trim_rect = Rect::from_min_max(
                Pos2::new(audio_rect.right() - handle_w, audio_rect.top() + fade_h),
                audio_rect.right_bottom(),
            );
            // Keep top 16 px strip clear of body_rect so Fade-In / Fade-Out dots are always grabbable!
            let body_rect = Rect::from_min_max(
                Pos2::new(left_trim_rect.right(), audio_rect.top() + fade_h),
                Pos2::new(right_trim_rect.left(), audio_rect.bottom()),
            );

            let vis_len_f = clip.visible_len().max(1) as f32;
            let fi_px = (clip.fade_in_frames as f32 / vis_len_f) * audio_rect.width();
            let fo_px = (clip.fade_out_frames as f32 / vis_len_f) * audio_rect.width();
            let fi_max_x = (audio_rect.right() - 18.0).max(audio_rect.left() + 6.0);
            let fi_handle_x = (audio_rect.left() + fi_px).clamp(audio_rect.left() + 6.0, fi_max_x);
            let fo_min_x = (fi_handle_x + 12.0).min(audio_rect.right() - 6.0);
            let fo_handle_x =
                (audio_rect.right() - fo_px).clamp(fo_min_x, audio_rect.right() - 6.0);

            let fi_handle_rect = Rect::from_center_size(
                Pos2::new(fi_handle_x, audio_rect.top() + 8.0),
                egui::vec2(18.0, 18.0),
            );
            let fo_handle_rect = Rect::from_center_size(
                Pos2::new(fo_handle_x, audio_rect.top() + 8.0),
                egui::vec2(18.0, 18.0),
            );

            let mut left_hover = false;
            let mut right_hover = false;
            let mut fi_hover = false;
            let mut fo_hover = false;
            let mut body_hover = false;

            if allow_edit && !is_recording_this {
                // Register clip body first, then trim edges, then fade handles LAST (highest z-order!)
                if body_rect.width() > 2.0 {
                    let body_resp = ui
                        .interact(
                            body_rect,
                            ui.id().with(("clip_body", track.id, clip.id)),
                            egui::Sense::click_and_drag(),
                        )
                        .on_hover_cursor(if clip_drag_kind == Some(ClipDragKind::Move) {
                            CursorIcon::Grabbing
                        } else {
                            CursorIcon::Grab
                        })
                        .on_hover_text(
                            "Drag left/right to slide • Drag up/down to move to another track • Right-click for clip menu",
                        );
                    let clicked_frame = body_resp
                        .interact_pointer_pos()
                        .map(|p| scale.x_to_frame(p.x, inner_rect));
                    attach_clip_context_menu(
                        &body_resp,
                        track,
                        all_tracks,
                        clip,
                        clicked_frame,
                        allow_edit && !is_recording_this,
                        &mut clip_context,
                    );
                    body_hover =
                        body_resp.hovered() || clip_drag_kind == Some(ClipDragKind::Move);
                    if body_resp.drag_started() {
                        if let Some(pos) = body_resp.interact_pointer_pos() {
                            select_clip = Some(clip.id);
                            if !track.is_backing {
                                select_track = true;
                            }
                            drag_started = Some(ClipDragStart {
                                clip_id: clip.id,
                                kind: ClipDragKind::Move,
                                pointer_x: pos.x,
                                lane_width: inner_rect.width().max(1.0),
                            });
                        }
                    } else if body_resp.clicked() {
                        select_clip = Some(clip.id);
                        if !track.is_backing {
                            select_track = true;
                        }
                    }
                }

                if audio_rect.width() >= 24.0 {
                    let left_resp = ui
                        .interact(
                            left_trim_rect,
                            ui.id().with(("clip_trim_l", track.id, clip.id)),
                            egui::Sense::drag(),
                        )
                        .on_hover_cursor(CursorIcon::ResizeHorizontal)
                        .on_hover_text("Drag left edge to crop start");
                    left_hover =
                        left_resp.hovered() || clip_drag_kind == Some(ClipDragKind::TrimLeft);
                    if left_resp.drag_started() {
                        if let Some(pos) = left_resp.interact_pointer_pos() {
                            select_clip = Some(clip.id);
                            drag_started = Some(ClipDragStart {
                                clip_id: clip.id,
                                kind: ClipDragKind::TrimLeft,
                                pointer_x: pos.x,
                                lane_width: inner_rect.width().max(1.0),
                            });
                        }
                    }

                    let right_resp = ui
                        .interact(
                            right_trim_rect,
                            ui.id().with(("clip_trim_r", track.id, clip.id)),
                            egui::Sense::drag(),
                        )
                        .on_hover_cursor(CursorIcon::ResizeHorizontal)
                        .on_hover_text("Drag right edge to crop end");
                    right_hover =
                        right_resp.hovered() || clip_drag_kind == Some(ClipDragKind::TrimRight);
                    if right_resp.drag_started() {
                        if let Some(pos) = right_resp.interact_pointer_pos() {
                            select_clip = Some(clip.id);
                            drag_started = Some(ClipDragStart {
                                clip_id: clip.id,
                                kind: ClipDragKind::TrimRight,
                                pointer_x: pos.x,
                                lane_width: inner_rect.width().max(1.0),
                            });
                        }
                    }
                }

                if audio_rect.width() >= 34.0 {
                    // Top-left Fade-In handle (registered last so it ALWAYS has top hit priority!)
                    let fi_resp = ui
                        .interact(
                            fi_handle_rect,
                            ui.id().with(("clip_fi", track.id, clip.id)),
                            egui::Sense::drag(),
                        )
                        .on_hover_cursor(CursorIcon::ResizeHorizontal)
                        .on_hover_text(format!(
                            "Drag left/right to adjust Fade In ({:.2}s)",
                            clip.fade_in_frames as f64 / INTERNAL_SAMPLE_RATE as f64
                        ));
                    fi_hover = fi_resp.hovered() || clip_drag_kind == Some(ClipDragKind::FadeIn);
                    if fi_resp.drag_started() {
                        if let Some(pos) = fi_resp.interact_pointer_pos() {
                            select_clip = Some(clip.id);
                            drag_started = Some(ClipDragStart {
                                clip_id: clip.id,
                                kind: ClipDragKind::FadeIn,
                                pointer_x: pos.x,
                                lane_width: inner_rect.width().max(1.0),
                            });
                        }
                    }

                    // Top-right Fade-Out handle
                    let fo_resp = ui
                        .interact(
                            fo_handle_rect,
                            ui.id().with(("clip_fo", track.id, clip.id)),
                            egui::Sense::drag(),
                        )
                        .on_hover_cursor(CursorIcon::ResizeHorizontal)
                        .on_hover_text(format!(
                            "Drag left/right to adjust Fade Out ({:.2}s)",
                            clip.fade_out_frames as f64 / INTERNAL_SAMPLE_RATE as f64
                        ));
                    fo_hover = fo_resp.hovered() || clip_drag_kind == Some(ClipDragKind::FadeOut);
                    if fo_resp.drag_started() {
                        if let Some(pos) = fo_resp.interact_pointer_pos() {
                            select_clip = Some(clip.id);
                            drag_started = Some(ClipDragStart {
                                clip_id: clip.id,
                                kind: ClipDragKind::FadeOut,
                                pointer_x: pos.x,
                                lane_width: inner_rect.width().max(1.0),
                            });
                        }
                    }
                }
            }

            paint_clip(
                &painter,
                track,
                clip,
                vis_peaks,
                &ClipPaintInput {
                    audio_rect,
                    left_trim_rect,
                    right_trim_rect,
                    fi_handle_rect,
                    fo_handle_rect,
                    fi_px,
                    fo_px,
                    vis_len_f,
                    is_recording_this,
                    is_audible,
                    is_selected_clip,
                    allow_edit,
                    clip_drag_kind,
                    body_hover,
                    left_hover,
                    right_hover,
                    fi_hover,
                    fo_hover,
                },
            );
        }

        if !track.is_backing && lane_response.clicked() && drag_started.is_none() {
            select_track = true;
        }
    }

    // Subtle row box around every timeline lane (matching the left track cards so rows never merge)
    painter.rect_stroke(
        rect,
        lane_radius,
        Stroke::new(1.0_f32, theme::light_border()),
        StrokeKind::Inside,
    );

    // Cross-track clip drop target highlight (when dragging a clip vertically from another lane)
    if is_drop_target {
        painter.rect_filled(
            rect,
            lane_radius,
            Color32::from_rgba_unmultiplied(0x38, 0xBD, 0xF8, 34),
        );
        painter.rect_stroke(
            rect,
            lane_radius,
            Stroke::new(2.5_f32, theme::SKY_BLUE),
            StrokeKind::Inside,
        );
        let pill_rect = Rect::from_center_size(
            Pos2::new(rect.center().x, rect.top() + 14.0),
            egui::vec2(210.0, 20.0),
        );
        painter.rect_filled(pill_rect, CornerRadius::same(8), theme::SKY_BLUE);
        painter.text(
            pill_rect.center(),
            egui::Align2::CENTER_CENTER,
            format!("Drop clip onto \"{}\"", track.name),
            FontId::proportional(11.0),
            Color32::WHITE,
        );
    } else if is_active && !track.is_backing {
        let hl = if is_recording_this {
            theme::RECORD_RED
        } else {
            Color32::from_rgba_unmultiplied(
                track.color.accent.r(),
                track.color.accent.g(),
                track.color.accent.b(),
                150,
            )
        };
        painter.rect_stroke(
            rect,
            lane_radius,
            Stroke::new(2.0_f32, hl),
            StrokeKind::Inside,
        );
    }

    // Loop boundary vertical emerald guides
    if let Some((ls, le)) = loop_range {
        if le > ls {
            let lx0 = scale.frame_to_x(ls, rect);
            let lx1 = scale.frame_to_x(le, rect);
            let col = Color32::from_rgba_unmultiplied(0x10, 0xB9, 0x81, 150);
            painter.line_segment(
                [Pos2::new(lx0, rect.top()), Pos2::new(lx0, rect.bottom())],
                Stroke::new(1.5_f32, col),
            );
            painter.line_segment(
                [Pos2::new(lx1, rect.top()), Pos2::new(lx1, rect.bottom())],
                Stroke::new(1.5_f32, col),
            );
        }
    }

    // Snap guide line while dragging/cropping
    if let Some(gf) = snap_guide_frame {
        let gx = scale.frame_to_x(gf, inner_rect);
        painter.line_segment(
            [Pos2::new(gx, rect.top()), Pos2::new(gx, rect.bottom())],
            Stroke::new(1.5_f32, theme::SKY_BLUE),
        );
    }

    // Playhead line slicing vertically across the lane
    let ph_x = scale.frame_to_x(playhead_frames, rect);
    let ph_color = if is_recording_this {
        theme::RECORD_RED
    } else {
        theme::text_primary()
    };
    painter.line_segment(
        [Pos2::new(ph_x, rect.top()), Pos2::new(ph_x, rect.bottom())],
        Stroke::new(2.0_f32, ph_color),
    );

    LaneAction {
        select_track,
        select_clip,
        drag_started,
        clip_context,
    }
}
