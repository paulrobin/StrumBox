use std::f32::consts::PI;

use eframe::egui::{self, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Stroke, StrokeKind};

use crate::audio::resampler::INTERNAL_SAMPLE_RATE;
use crate::project::{palette_color, SectionMarker, Track};

use super::theme;

/// Shared horizontal time scale used across the section bar, bar ruler, and every track lane
/// so all bars, beats, markers, clips, loop guides, and the playhead line up vertically.
#[derive(Debug, Clone, Copy)]
pub struct TimelineScale {
    pub needed_bars: usize,
    pub visible_frames: usize,
}

impl TimelineScale {
    pub fn compute(bpm: u16, max_content_frames: usize, zoom: f32) -> Self {
        let seconds_per_beat = 60.0 / (bpm.max(40) as f64);
        let seconds_per_bar = seconds_per_beat * 4.0;
        let frames_per_bar =
            ((seconds_per_bar * INTERNAL_SAMPLE_RATE as f64).round() as usize).max(1);

        let min_bars = 8usize;
        let base_bars = if max_content_frames == 0 {
            min_bars
        } else {
            ((max_content_frames / frames_per_bar) + 2).max(min_bars)
        };
        // When zoomed out below 100%, expand the visible bar count so more of the song
        // fits across the full card width with zero empty space on the right!
        let needed_bars = if zoom < 1.0 {
            ((base_bars as f32 / zoom.clamp(0.25, 1.0)).ceil() as usize).max(base_bars)
        } else {
            base_bars
        };
        let visible_frames = (needed_bars * frames_per_bar).max(1);

        Self {
            needed_bars,
            visible_frames,
        }
    }

    pub fn from_frozen(bpm: u16, visible_frames: usize) -> Self {
        let seconds_per_bar = (60.0 / (bpm.max(40) as f64)) * 4.0;
        let frames_per_bar =
            ((seconds_per_bar * INTERNAL_SAMPLE_RATE as f64).round() as usize).max(1);
        let needed_bars = ((visible_frames + frames_per_bar - 1) / frames_per_bar).max(8);
        Self {
            needed_bars,
            visible_frames: visible_frames.max(1),
        }
    }

    pub fn frame_to_x(&self, frame: usize, rect: Rect) -> f32 {
        let frac = (frame as f32 / self.visible_frames as f32).clamp(0.0, 1.0);
        rect.left() + frac * rect.width()
    }

    pub fn x_to_frame(&self, x: f32, rect: Rect) -> usize {
        let frac = ((x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
        (frac * self.visible_frames as f32).round() as usize
    }

    pub fn bar_to_x(&self, bar_1based: usize, rect: Rect) -> f32 {
        let idx = bar_1based.saturating_sub(1);
        let frac = (idx as f32 / self.needed_bars.max(1) as f32).clamp(0.0, 1.0);
        rect.left() + frac * rect.width()
    }
}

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
pub struct LaneAction {
    pub select_track: bool,
    pub select_clip: Option<usize>,
    pub drag_started: Option<ClipDragStart>,
}

/// Interaction emitted from the Song Section Markers lane above the bar ruler.
pub enum MarkerAction {
    JumpToBar(usize),
    Remove(usize),
    AddAtBar(usize),
}

/// Draw the 22 px Song Section Markers strip (`Intro`, `Verse`, `Chorus`, `Solo`, ...)
/// directly above the bar ruler, aligned to `scale`.
pub fn show_section_markers_bar(
    ui: &mut egui::Ui,
    timeline_width: f32,
    scale: TimelineScale,
    sections: &[SectionMarker],
    allow_edit: bool,
) -> Option<MarkerAction> {
    let desired = egui::vec2(timeline_width.max(320.0), 22.0);
    let (rect, bg_resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    let painter = ui.painter_at(rect);

    painter.rect_filled(
        rect,
        CornerRadius {
            nw: 0,
            ne: 15,
            sw: 0,
            se: 0,
        },
        theme::subtle_bg(),
    );

    // Subtle vertical bar ticks
    let bar_width = rect.width() / scale.needed_bars as f32;
    for bar in 1..scale.needed_bars {
        let x = rect.left() + bar as f32 * bar_width;
        painter.line_segment(
            [Pos2::new(x, rect.top() + 4.0), Pos2::new(x, rect.bottom() - 2.0)],
            Stroke::new(1.0_f32, theme::light_border()),
        );
    }

    let mut action: Option<MarkerAction> = None;

    if sections.is_empty() {
        painter.text(
            Pos2::new(rect.left() + 8.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            "Double-click any bar (or use + Mark) to add Intro, Verse, Chorus markers",
            FontId::proportional(10.5),
            theme::text_muted(),
        );
    } else {
        let font = FontId::proportional(10.5);
        for (i, sec) in sections.iter().enumerate() {
            if sec.bar > scale.needed_bars {
                continue;
            }
            let x0 = scale.bar_to_x(sec.bar, rect) + 2.0;
            let next_x = sections
                .get(i + 1)
                .map(|n| scale.bar_to_x(n.bar, rect) - 3.0)
                .unwrap_or(rect.right() - 4.0);
            let max_w = (next_x - x0).max(28.0);
            let label_w = painter
                .layout_no_wrap(sec.label.clone(), font.clone(), Color32::WHITE)
                .size()
                .x;
            let pill_w = (label_w + 26.0).min(max_w).max(32.0);
            let pill_rect = Rect::from_min_max(
                Pos2::new(x0, rect.top() + 2.5),
                Pos2::new((x0 + pill_w).min(rect.right() - 2.0), rect.bottom() - 2.5),
            );

            let col = palette_color(sec.color_index);
            let pill_bg = theme::adaptive(col.accent, col.accent);

            // Tiny 'x' delete zone on right side of pill when hovered
            let close_rect = Rect::from_min_max(
                Pos2::new((pill_rect.right() - 15.0).max(pill_rect.left()), pill_rect.top()),
                pill_rect.right_bottom(),
            );
            let body_rect = Rect::from_min_max(
                pill_rect.left_top(),
                Pos2::new(close_rect.left(), pill_rect.bottom()),
            );

            let close_resp = ui.interact(
                close_rect,
                ui.id().with(("sec_del", sec.id)),
                if allow_edit {
                    egui::Sense::click()
                } else {
                    egui::Sense::hover()
                },
            );
            let body_resp = ui.interact(
                body_rect,
                ui.id().with(("sec_jump", sec.id)),
                egui::Sense::click(),
            );
            let hovered = body_resp.hovered() || close_resp.hovered();

            painter.rect_filled(
                pill_rect,
                CornerRadius::same(6),
                if hovered {
                    Color32::from_rgb(
                        pill_bg.r().saturating_add(16),
                        pill_bg.g().saturating_add(16),
                        pill_bg.b().saturating_add(16),
                    )
                } else {
                    pill_bg
                },
            );
            painter.text(
                Pos2::new(pill_rect.left() + 6.0, pill_rect.center().y),
                egui::Align2::LEFT_CENTER,
                &sec.label,
                font.clone(),
                Color32::WHITE,
            );
            if allow_edit && pill_rect.width() >= 38.0 {
                painter.text(
                    close_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "x",
                    FontId::proportional(9.5),
                    if close_resp.hovered() {
                        Color32::WHITE
                    } else {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 175)
                    },
                );
            }

            let body_resp = body_resp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(format!(
                    "Jump to {} (Bar {}) — right-click to remove",
                    sec.label, sec.bar
                ));
            if allow_edit
                && close_resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("Remove section marker")
                    .clicked()
            {
                action = Some(MarkerAction::Remove(sec.id));
            } else if body_resp.clicked() {
                action = Some(MarkerAction::JumpToBar(sec.bar));
            } else if allow_edit && body_resp.secondary_clicked() {
                action = Some(MarkerAction::Remove(sec.id));
            }
        }
    }

    if action.is_none() && allow_edit && bg_resp.double_clicked() {
        if let Some(pos) = bg_resp.interact_pointer_pos() {
            let bar_idx = (((pos.x - rect.left()) / bar_width.max(1.0)).floor() as usize)
                .min(scale.needed_bars.saturating_sub(1));
            action = Some(MarkerAction::AddAtBar(bar_idx + 1));
        }
    }

    // Subtle bottom divider separating sections strip from bar ruler
    painter.line_segment(
        [
            Pos2::new(rect.left(), rect.bottom()),
            Pos2::new(rect.right(), rect.bottom()),
        ],
        Stroke::new(1.0_f32, theme::light_border()),
    );

    action
}

/// Draw the shared bar ruler (`Bar 1`, `Bar 2`, ...) with A-B loop highlight bar and clickable playhead.
#[allow(clippy::too_many_arguments)]
pub fn show_timeline_ruler(
    ui: &mut egui::Ui,
    timeline_width: f32,
    scale: TimelineScale,
    playhead_frames: usize,
    max_seek_frame: usize,
    allow_seek: bool,
    snap_guide_frame: Option<usize>,
    loop_range: Option<(usize, usize)>,
) -> Option<usize> {
    let desired = egui::vec2(timeline_width.max(320.0), 30.0);
    let sense = if allow_seek {
        egui::Sense::click_and_drag()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(desired, sense);
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, CornerRadius::ZERO, theme::subtle_bg());

    if let Some((ls, le)) = loop_range {
        if le > ls {
            let lx0 = scale.frame_to_x(ls, rect);
            let lx1 = scale.frame_to_x(le, rect);
            if lx1 > lx0 + 2.0 {
                let loop_rect = Rect::from_min_max(
                    Pos2::new(lx0, rect.top() + 2.0),
                    Pos2::new(lx1, rect.bottom() - 2.0),
                );
                painter.rect_filled(
                    loop_rect,
                    CornerRadius::same(6),
                    Color32::from_rgba_unmultiplied(0x10, 0xB9, 0x81, 55),
                );
                painter.rect_stroke(
                    loop_rect,
                    CornerRadius::same(6),
                    Stroke::new(1.5_f32, theme::PLAY_GREEN),
                    StrokeKind::Inside,
                );
                if loop_rect.width() >= 54.0 {
                    painter.text(
                        Pos2::new(loop_rect.right() - 6.0, loop_rect.center().y),
                        egui::Align2::RIGHT_CENTER,
                        "LOOP",
                        FontId::proportional(10.5),
                        theme::adaptive(
                            Color32::from_rgb(0x04, 0x78, 0x57),
                            Color32::from_rgb(0x6E, 0xE7, 0xB7),
                        ),
                    );
                }
            }
        }
    }

    let bar_width = rect.width() / scale.needed_bars as f32;
    let label_step = if bar_width < 22.0 {
        4
    } else if bar_width < 40.0 {
        2
    } else {
        1
    };

    for bar in 0..scale.needed_bars {
        let x = rect.left() + bar as f32 * bar_width;
        if bar > 0 && (bar_width >= 16.0 || bar % label_step == 0) {
            painter.line_segment(
                [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                Stroke::new(1.0_f32, theme::border_color()),
            );
        }
        if bar % label_step == 0 {
            painter.text(
                Pos2::new(x + 6.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                format!("Bar {}", bar + 1),
                FontId::proportional(12.0),
                theme::text_secondary(),
            );
        }
    }

    painter.line_segment(
        [
            Pos2::new(rect.left(), rect.bottom()),
            Pos2::new(rect.right(), rect.bottom()),
        ],
        Stroke::new(1.0_f32, theme::border_color()),
    );

    if let Some(gf) = snap_guide_frame {
        let gx = scale.frame_to_x(gf, rect);
        painter.line_segment(
            [Pos2::new(gx, rect.top()), Pos2::new(gx, rect.bottom())],
            Stroke::new(2.0_f32, theme::SKY_BLUE),
        );
    }

    let ph_x = scale.frame_to_x(playhead_frames, rect);
    let cap = vec![
        Pos2::new(ph_x - 6.5, rect.top() + 4.0),
        Pos2::new(ph_x + 6.5, rect.top() + 4.0),
        Pos2::new(ph_x, rect.bottom() - 2.0),
    ];
    painter.add(egui::Shape::convex_polygon(
        cap,
        theme::RECORD_RED,
        Stroke::NONE,
    ));

    let response = response.on_hover_text("Click or drag to move the playhead");
    if allow_seek && (response.clicked() || response.dragged()) {
        if let Some(pos) = response.interact_pointer_pos() {
            let target = scale.x_to_frame(pos.x, rect);
            return Some(if max_seek_frame > 0 {
                target.min(max_seek_frame)
            } else {
                target
            });
        }
    }
    None
}

/// Draw one multi-clip color-coded track waveform lane aligned to `scale`, with interactive
/// drag-to-move body, left/right non-destructive crop handles, and top-corner Fade-In / Fade-Out handles.
#[allow(clippy::too_many_arguments)]
pub fn show_track_lane(
    ui: &mut egui::Ui,
    timeline_width: f32,
    track: &Track,
    scale: TimelineScale,
    playhead_frames: usize,
    is_recording_this: bool,
    is_active: bool,
    is_audible: bool,
    allow_edit: bool,
    is_last_track: bool,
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
            "Recording your guitar now... strum away!"
        } else if is_active {
            "Hit the big red Record button to play!"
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

            // Fade-in & Fade-out corner handle positions follow the current fade lengths!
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
                            "Drag to slide • Top corners to Fade • Press S to Split • Del to remove clip",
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

            let fill = if !is_audible && !is_recording_this {
                theme::subtle_bg()
            } else {
                theme::track_soft_bg(track.color.accent, track.color.soft)
            };
            let border = if is_recording_this {
                theme::RECORD_RED
            } else if clip_drag_kind.is_some() || is_selected_clip {
                theme::SKY_BLUE
            } else if !is_audible {
                theme::border_color()
            } else if body_hover || left_hover || right_hover || fi_hover || fo_hover {
                track.color.accent
            } else {
                track.color.border
            };
            let wave_color = if !is_audible && !is_recording_this {
                Color32::from_rgb(0x94, 0xA3, 0xB8)
            } else {
                track.color.accent
            };

            painter.rect_filled(audio_rect, CornerRadius::same(10), fill);

            let mid_y = audio_rect.center().y;
            painter.line_segment(
                [
                    Pos2::new(audio_rect.left() + 8.0, mid_y),
                    Pos2::new(audio_rect.right() - 8.0, mid_y),
                ],
                Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(
                        wave_color.r(),
                        wave_color.g(),
                        wave_color.b(),
                        80,
                    ),
                ),
            );

            // Render waveform peaks (attenuated visually along any active Fade-In / Fade-Out!)
            let wf_inner = audio_rect.shrink2(egui::vec2(8.0, 6.0));
            if wf_inner.width() > 2.0 {
                let bar_pitch = 4.0_f32;
                let bar_w = 2.6_f32;
                let num_bars = ((wf_inner.width() / bar_pitch).floor() as usize).max(1);
                let bins_total = vis_peaks.len();
                let half_h = (wf_inner.height() * 0.5).max(4.0);
                let fi_frac = clip.fade_in_frames as f32 / vis_len_f;
                let fo_frac = clip.fade_out_frames as f32 / vis_len_f;

                for i in 0..num_bars {
                    let b0 = (i * bins_total) / num_bars;
                    let b1 = (((i + 1) * bins_total) / num_bars)
                        .max(b0 + 1)
                        .min(bins_total);

                    let mut peak_abs = 0.0_f32;
                    for &(mn, mx) in &vis_peaks[b0..b1] {
                        peak_abs = peak_abs.max(mn.abs()).max(mx.abs());
                    }

                    // Apply fade envelope visually so the kid sees the fade-in/out shape right on the wave!
                    let u = (i as f32 + 0.5) / num_bars as f32;
                    let mut fade_env = 1.0f32;
                    if fi_frac > 0.002 && u < fi_frac {
                        let t = (u / fi_frac).clamp(0.0, 1.0);
                        fade_env *= 0.5 - 0.5 * (PI * t).cos();
                    }
                    if fo_frac > 0.002 && (1.0 - u) < fo_frac {
                        let t = ((1.0 - u) / fo_frac).clamp(0.0, 1.0);
                        fade_env *= 0.5 - 0.5 * (PI * t).cos();
                    }

                    let amp = (peak_abs * fade_env).clamp(0.0, 1.0).powf(0.8);
                    let x = wf_inner.left() + i as f32 * bar_pitch;
                    let w = bar_w.min(wf_inner.right() - x);
                    if w <= 0.5 {
                        continue;
                    }

                    if track.is_backing && clip.is_stereo() {
                        let lane_h = (half_h - 3.0).max(4.0);
                        let bh = (amp * lane_h).max(2.5);
                        let top_cy = wf_inner.top() + half_h * 0.5;
                        let bot_cy = wf_inner.bottom() - half_h * 0.5;
                        painter.rect_filled(
                            Rect::from_min_size(Pos2::new(x, top_cy - bh * 0.5), egui::vec2(w, bh)),
                            CornerRadius::same(1),
                            wave_color,
                        );
                        painter.rect_filled(
                            Rect::from_min_size(Pos2::new(x, bot_cy - bh * 0.5), egui::vec2(w, bh)),
                            CornerRadius::same(1),
                            Color32::from_rgba_unmultiplied(
                                wave_color.r(),
                                wave_color.g(),
                                wave_color.b(),
                                220,
                            ),
                        );
                    } else {
                        let bh = (amp * half_h * 2.0).max(3.0);
                        let bar_rect = Rect::from_min_size(
                            Pos2::new(x, mid_y - bh * 0.5),
                            egui::vec2(w, bh),
                        );
                        painter.rect_filled(bar_rect, CornerRadius::same(2), wave_color);
                    }
                }
            }

            // Draw visual Fade-In & Fade-Out curve lines + shaded wedges
            let curve_col = Color32::from_rgba_unmultiplied(255, 255, 255, 210);
            if fi_px > 2.0 {
                let mut pts = Vec::with_capacity(13);
                for s in 0..=12 {
                    let t = s as f32 / 12.0;
                    let env = 0.5 - 0.5 * (PI * t).cos();
                    pts.push(Pos2::new(
                        audio_rect.left() + t * fi_px,
                        audio_rect.bottom() - env * audio_rect.height(),
                    ));
                }
                painter.add(egui::Shape::line(pts, Stroke::new(1.8_f32, curve_col)));
            }
            if fo_px > 2.0 {
                let mut pts = Vec::with_capacity(13);
                for s in 0..=12 {
                    let t = s as f32 / 12.0;
                    let env = 0.5 - 0.5 * (PI * (1.0 - t)).cos();
                    pts.push(Pos2::new(
                        audio_rect.right() - fo_px + t * fo_px,
                        audio_rect.bottom() - env * audio_rect.height(),
                    ));
                }
                painter.add(egui::Shape::line(pts, Stroke::new(1.8_f32, curve_col)));
            }

            // Draw crop grips & top-corner fade diamond dots
            if allow_edit && !is_recording_this && audio_rect.width() >= 22.0 {
                let draw_trim = |edge_rect: Rect, active_h: bool, is_left: bool| {
                    if active_h {
                        let tint = Color32::from_rgba_unmultiplied(
                            track.color.accent.r(),
                            track.color.accent.g(),
                            track.color.accent.b(),
                            80,
                        );
                        let cr = if is_left {
                            CornerRadius {
                                nw: 0,
                                sw: 10,
                                ne: 0,
                                se: 0,
                            }
                        } else {
                            CornerRadius {
                                nw: 0,
                                sw: 0,
                                ne: 0,
                                se: 10,
                            }
                        };
                        painter.rect_filled(edge_rect, cr, tint);
                    }
                    let grip_w = if active_h { 4.0 } else { 2.5 };
                    let grip_h = if active_h { 28.0 } else { 18.0 };
                    let gx = edge_rect.center().x - grip_w * 0.5;
                    let gy = edge_rect.center().y - grip_h * 0.5;
                    let grip_col = if active_h {
                        Color32::WHITE
                    } else {
                        Color32::from_rgba_unmultiplied(
                            track.color.accent.r(),
                            track.color.accent.g(),
                            track.color.accent.b(),
                            155,
                        )
                    };
                    painter.rect_filled(
                        Rect::from_min_size(Pos2::new(gx, gy), egui::vec2(grip_w, grip_h)),
                        CornerRadius::same(2),
                        grip_col,
                    );
                };
                draw_trim(left_trim_rect, left_hover, true);
                draw_trim(right_trim_rect, right_hover, false);

                if audio_rect.width() >= 34.0 {
                    let draw_fade_dot = |center: Pos2, active_f: bool, has_fade: bool| {
                        let r = if active_f { 5.0 } else if has_fade { 4.0 } else { 3.2 };
                        let col = if active_f {
                            theme::AMBER
                        } else if has_fade {
                            Color32::WHITE
                        } else {
                            Color32::from_rgba_unmultiplied(255, 255, 255, 130)
                        };
                        painter.circle_filled(center, r, col);
                        painter.circle_stroke(
                            center,
                            r,
                            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0, 0, 0, 120)),
                        );
                    };
                    draw_fade_dot(fi_handle_rect.center(), fi_hover, clip.fade_in_frames > 0);
                    draw_fade_dot(fo_handle_rect.center(), fo_hover, clip.fade_out_frames > 0);
                }
            }

            painter.rect_stroke(
                audio_rect,
                CornerRadius::same(10),
                Stroke::new(
                    if clip_drag_kind.is_some() || is_selected_clip {
                        2.0_f32
                    } else {
                        1.5_f32
                    },
                    border,
                ),
                StrokeKind::Inside,
            );
        }

        if !track.is_backing && lane_response.clicked() && drag_started.is_none() {
            select_track = true;
        }
    }

    // Active-lane subtle inner highlight
    if is_active && !track.is_backing {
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
            CornerRadius::ZERO,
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
    }
}
