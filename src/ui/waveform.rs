use eframe::egui::{self, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Stroke, StrokeKind};

use crate::audio::resampler::INTERNAL_SAMPLE_RATE;
use crate::project::Track;

use super::theme;

/// Shared horizontal time scale used across the top bar ruler and every track lane
/// so all bars, beats, clips, loop markers, and the playhead line up vertically.
#[derive(Debug, Clone, Copy)]
pub struct TimelineScale {
    pub needed_bars: usize,
    pub visible_frames: usize,
}

impl TimelineScale {
    pub fn compute(bpm: u16, max_content_frames: usize) -> Self {
        let seconds_per_beat = 60.0 / (bpm.max(40) as f64);
        let seconds_per_bar = seconds_per_beat * 4.0;
        let frames_per_bar =
            ((seconds_per_bar * INTERNAL_SAMPLE_RATE as f64).round() as usize).max(1);

        let min_bars = 8usize;
        let needed_bars = if max_content_frames == 0 {
            min_bars
        } else {
            ((max_content_frames / frames_per_bar) + 2).max(min_bars)
        };
        let visible_frames = (needed_bars * frames_per_bar).max(1);

        Self {
            needed_bars,
            visible_frames,
        }
    }

    /// Construct a frozen scale during an active clip drag so the timeline never jitters under the cursor.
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
}

/// Which drag gesture the user initiated on a track's waveform clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipDragKind {
    Move,
    TrimLeft,
    TrimRight,
}

/// Payload emitted on the frame a user begins dragging or cropping a clip.
#[derive(Debug, Clone, Copy)]
pub struct ClipDragStart {
    pub kind: ClipDragKind,
    pub pointer_x: f32,
    pub lane_width: f32,
}

/// Interaction result from a single track's waveform lane.
pub struct LaneAction {
    pub select_track: bool,
    pub drag_started: Option<ClipDragStart>,
}

/// Draw the shared top bar ruler (`Bar 1`, `Bar 2`, ...) with A-B loop highlight bar and clickable playhead.
/// Returns `Some(frame)` when the user clicks or drags the ruler to seek.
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
    let desired = egui::vec2(timeline_width.max(320.0), 32.0);
    let sense = if allow_seek {
        egui::Sense::click_and_drag()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(desired, sense);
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

    // Highlight A-B Loop section band on the top ruler when Loop is ON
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
                        Color32::from_rgb(0x04, 0x78, 0x57),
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

    // Bottom divider
    painter.line_segment(
        [
            Pos2::new(rect.left(), rect.bottom()),
            Pos2::new(rect.right(), rect.bottom()),
        ],
        Stroke::new(1.0_f32, theme::border_color()),
    );

    // Optional bright sky-blue snap guide tick while dragging/cropping a clip
    if let Some(gf) = snap_guide_frame {
        let gx = scale.frame_to_x(gf, rect);
        painter.line_segment(
            [Pos2::new(gx, rect.top()), Pos2::new(gx, rect.bottom())],
            Stroke::new(2.0_f32, theme::SKY_BLUE),
        );
    }

    // Playhead cap triangle
    let ph_x = scale.frame_to_x(playhead_frames, rect);
    let cap = vec![
        Pos2::new(ph_x - 6.5, rect.top() + 5.0),
        Pos2::new(ph_x + 6.5, rect.top() + 5.0),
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

/// Draw one color-coded track waveform lane aligned to `scale`, with interactive
/// drag-to-move body, left/right non-destructive crop handles, and A-B loop wash.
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
    active_drag_kind: Option<ClipDragKind>,
    snap_guide_frame: Option<usize>,
    loop_range: Option<(usize, usize)>,
) -> LaneAction {
    let desired = egui::vec2(timeline_width.max(320.0), 104.0);
    let (rect, lane_response) = ui.allocate_exact_size(desired, egui::Sense::click());
    let painter = ui.painter_at(rect);

    let mut select_track = false;
    let mut drag_started = None;

    // Lane background (subtle highlight on the selected recording lane)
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

    // Subtle emerald wash across the active A-B loop region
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

    for bar in 0..scale.needed_bars {
        let x = rect.left() + bar as f32 * bar_width;
        let beat_line_col = theme::adaptive(
            Color32::from_rgba_unmultiplied(0xCB, 0xD5, 0xE1, 95),
            Color32::from_rgba_unmultiplied(0x47, 0x55, 0x69, 80),
        );
        let bar_line_col = theme::adaptive(
            Color32::from_rgba_unmultiplied(0x94, 0xA3, 0xB8, 125),
            Color32::from_rgba_unmultiplied(0x64, 0x74, 0x8B, 130),
        );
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
    let vis_peaks = track.visible_peaks();

    if vis_peaks.is_empty() {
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
        let x0 = scale.frame_to_x(track.start_frame, inner_rect);
        let x1 = scale
            .frame_to_x(track.end_frame(), inner_rect)
            .max(x0 + 18.0)
            .min(inner_rect.right());
        let audio_rect = Rect::from_min_max(
            Pos2::new(x0, inner_rect.top()),
            Pos2::new(x1, inner_rect.bottom()),
        );

        let handle_w = (audio_rect.width() * 0.22).clamp(6.0, 12.0);
        let left_handle_rect = Rect::from_min_max(
            audio_rect.min,
            Pos2::new(audio_rect.left() + handle_w, audio_rect.bottom()),
        );
        let right_handle_rect = Rect::from_min_max(
            Pos2::new(audio_rect.right() - handle_w, audio_rect.top()),
            audio_rect.max,
        );
        let body_rect = Rect::from_min_max(
            Pos2::new(left_handle_rect.right(), audio_rect.top()),
            Pos2::new(
                right_handle_rect.left().max(left_handle_rect.right()),
                audio_rect.bottom(),
            ),
        );

        let mut left_hover = false;
        let mut right_hover = false;
        let mut body_hover = false;

        if allow_edit && !is_recording_this {
            let left_resp = ui
                .interact(
                    left_handle_rect,
                    ui.id().with(("clip_trim_l", track.id)),
                    egui::Sense::drag(),
                )
                .on_hover_cursor(CursorIcon::ResizeHorizontal)
                .on_hover_text("Drag to crop start (hold Shift for free trim)");
            left_hover = left_resp.hovered() || active_drag_kind == Some(ClipDragKind::TrimLeft);
            if left_resp.drag_started() {
                if let Some(pos) = left_resp.interact_pointer_pos() {
                    drag_started = Some(ClipDragStart {
                        kind: ClipDragKind::TrimLeft,
                        pointer_x: pos.x,
                        lane_width: inner_rect.width().max(1.0),
                    });
                }
            }

            let right_resp = ui
                .interact(
                    right_handle_rect,
                    ui.id().with(("clip_trim_r", track.id)),
                    egui::Sense::drag(),
                )
                .on_hover_cursor(CursorIcon::ResizeHorizontal)
                .on_hover_text("Drag to crop end (hold Shift for free trim)");
            right_hover = right_resp.hovered() || active_drag_kind == Some(ClipDragKind::TrimRight);
            if right_resp.drag_started() {
                if let Some(pos) = right_resp.interact_pointer_pos() {
                    drag_started = Some(ClipDragStart {
                        kind: ClipDragKind::TrimRight,
                        pointer_x: pos.x,
                        lane_width: inner_rect.width().max(1.0),
                    });
                }
            }

            if body_rect.width() > 1.0 {
                let cursor = if active_drag_kind == Some(ClipDragKind::Move) {
                    CursorIcon::Grabbing
                } else {
                    CursorIcon::Grab
                };
                let body_resp = ui
                    .interact(
                        body_rect,
                        ui.id().with(("clip_move", track.id)),
                        egui::Sense::click_and_drag(),
                    )
                    .on_hover_cursor(cursor)
                    .on_hover_text("Drag left/right to move clip (hold Shift for free slide)");
                body_hover = body_resp.hovered() || active_drag_kind == Some(ClipDragKind::Move);
                if body_resp.drag_started() {
                    if let Some(pos) = body_resp.interact_pointer_pos() {
                        drag_started = Some(ClipDragStart {
                            kind: ClipDragKind::Move,
                            pointer_x: pos.x,
                            lane_width: inner_rect.width().max(1.0),
                        });
                    }
                } else if body_resp.clicked() && !track.is_backing {
                    select_track = true;
                }
            }
        }

        if !track.is_backing && lane_response.clicked() && drag_started.is_none() {
            select_track = true;
        }

        let fill = if !is_audible && !is_recording_this {
            theme::subtle_bg()
        } else {
            theme::track_soft_bg(track.color.accent, track.color.soft)
        };
        let border = if is_recording_this {
            theme::RECORD_RED
        } else if active_drag_kind.is_some() {
            theme::SKY_BLUE
        } else if !is_audible {
            theme::border_color()
        } else if body_hover || left_hover || right_hover {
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
                Color32::from_rgba_unmultiplied(wave_color.r(), wave_color.g(), wave_color.b(), 80),
            ),
        );

        let wf_inner = audio_rect.shrink2(egui::vec2(8.0, 6.0));
        if wf_inner.width() > 2.0 {
            let bar_pitch = 4.0_f32;
            let bar_w = 2.6_f32;
            let num_bars = ((wf_inner.width() / bar_pitch).floor() as usize).max(1);
            let bins_total = vis_peaks.len();
            let half_h = (wf_inner.height() * 0.5).max(4.0);

            for i in 0..num_bars {
                let b0 = (i * bins_total) / num_bars;
                let b1 = (((i + 1) * bins_total) / num_bars)
                    .max(b0 + 1)
                    .min(bins_total);

                let mut peak_abs = 0.0_f32;
                for &(mn, mx) in &vis_peaks[b0..b1] {
                    peak_abs = peak_abs.max(mn.abs()).max(mx.abs());
                }

                let amp = peak_abs.clamp(0.0, 1.0).powf(0.8);
                let x = wf_inner.left() + i as f32 * bar_pitch;
                let w = bar_w.min(wf_inner.right() - x);
                if w <= 0.5 {
                    continue;
                }

                if track.is_backing && track.is_stereo() {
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

        if allow_edit && !is_recording_this && audio_rect.width() >= 22.0 {
            let draw_handle = |edge_rect: Rect, active_h: bool, is_left: bool| {
                if active_h {
                    let tint = Color32::from_rgba_unmultiplied(
                        track.color.accent.r(),
                        track.color.accent.g(),
                        track.color.accent.b(),
                        80,
                    );
                    let cr = if is_left {
                        CornerRadius {
                            nw: 10,
                            sw: 10,
                            ne: 0,
                            se: 0,
                        }
                    } else {
                        CornerRadius {
                            nw: 0,
                            sw: 0,
                            ne: 10,
                            se: 10,
                        }
                    };
                    painter.rect_filled(edge_rect, cr, tint);
                }
                let grip_w = if active_h { 4.0 } else { 2.5 };
                let grip_h = if active_h { 30.0 } else { 20.0 };
                let gx = edge_rect.center().x - grip_w * 0.5;
                let gy = edge_rect.center().y - grip_h * 0.5;
                let grip_col = if active_h {
                    track.color.text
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

            draw_handle(left_handle_rect, left_hover, true);
            draw_handle(right_handle_rect, right_hover, false);
        }

        painter.rect_stroke(
            audio_rect,
            CornerRadius::same(10),
            Stroke::new(
                if active_drag_kind.is_some() {
                    2.0_f32
                } else {
                    1.5_f32
                },
                border,
            ),
            StrokeKind::Inside,
        );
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
        drag_started,
    }
}
