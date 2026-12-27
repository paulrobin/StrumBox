use std::f32::consts::PI;

use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Stroke, StrokeKind};

use crate::project::{Clip, Track};

use super::theme;
use super::waveform::ClipDragKind;

/// Geometry and hover flags passed from `show_track_lane` to `paint_clip`.
pub(super) struct ClipPaintInput {
    pub audio_rect: Rect,
    pub left_trim_rect: Rect,
    pub right_trim_rect: Rect,
    pub fi_handle_rect: Rect,
    pub fo_handle_rect: Rect,
    pub fi_px: f32,
    pub fo_px: f32,
    pub vis_len_f: f32,
    pub is_recording_this: bool,
    pub is_audible: bool,
    pub is_selected_clip: bool,
    pub allow_edit: bool,
    pub clip_drag_kind: Option<ClipDragKind>,
    pub body_hover: bool,
    pub left_hover: bool,
    pub right_hover: bool,
    pub fi_hover: bool,
    pub fo_hover: bool,
}

/// Paint one clip's card background, attenuated waveform bars, fade curves, trim grips,
/// top-corner fade dots, and selection border.
pub(super) fn paint_clip(
    painter: &egui::Painter,
    track: &Track,
    clip: &Clip,
    vis_peaks: &[(f32, f32)],
    p: &ClipPaintInput,
) {
    let fill = if !p.is_audible && !p.is_recording_this {
        theme::subtle_bg()
    } else {
        theme::track_soft_bg(track.color.accent, track.color.soft)
    };
    let border = if p.is_recording_this {
        theme::RECORD_RED
    } else if p.clip_drag_kind.is_some() || p.is_selected_clip {
        theme::SKY_BLUE
    } else if !p.is_audible {
        theme::border_color()
    } else if p.body_hover || p.left_hover || p.right_hover || p.fi_hover || p.fo_hover {
        track.color.accent
    } else {
        track.color.border
    };
    let wave_color = if !p.is_audible && !p.is_recording_this {
        Color32::from_rgb(0x94, 0xA3, 0xB8)
    } else {
        track.color.accent
    };

    painter.rect_filled(p.audio_rect, CornerRadius::same(10), fill);

    let mid_y = p.audio_rect.center().y;
    painter.line_segment(
        [
            Pos2::new(p.audio_rect.left() + 8.0, mid_y),
            Pos2::new(p.audio_rect.right() - 8.0, mid_y),
        ],
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(wave_color.r(), wave_color.g(), wave_color.b(), 80),
        ),
    );

    // Render waveform peaks (attenuated visually along any active Fade-In / Fade-Out!)
    let wf_inner = p.audio_rect.shrink2(egui::vec2(8.0, 6.0));
    if wf_inner.width() > 2.0 {
        let bar_pitch = 4.0_f32;
        let bar_w = 2.6_f32;
        let num_bars = ((wf_inner.width() / bar_pitch).floor() as usize).max(1);
        let bins_total = vis_peaks.len();
        let half_h = (wf_inner.height() * 0.5).max(4.0);
        let fi_frac = clip.fade_in_frames as f32 / p.vis_len_f;
        let fo_frac = clip.fade_out_frames as f32 / p.vis_len_f;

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
                let bar_rect =
                    Rect::from_min_size(Pos2::new(x, mid_y - bh * 0.5), egui::vec2(w, bh));
                painter.rect_filled(bar_rect, CornerRadius::same(2), wave_color);
            }
        }
    }

    // Draw visual Fade-In & Fade-Out curve lines
    let curve_col = Color32::from_rgba_unmultiplied(255, 255, 255, 210);
    if p.fi_px > 2.0 {
        let mut pts = Vec::with_capacity(13);
        for s in 0..=12 {
            let t = s as f32 / 12.0;
            let env = 0.5 - 0.5 * (PI * t).cos();
            pts.push(Pos2::new(
                p.audio_rect.left() + t * p.fi_px,
                p.audio_rect.bottom() - env * p.audio_rect.height(),
            ));
        }
        painter.add(egui::Shape::line(pts, Stroke::new(1.8_f32, curve_col)));
    }
    if p.fo_px > 2.0 {
        let mut pts = Vec::with_capacity(13);
        for s in 0..=12 {
            let t = s as f32 / 12.0;
            let env = 0.5 - 0.5 * (PI * (1.0 - t)).cos();
            pts.push(Pos2::new(
                p.audio_rect.right() - p.fo_px + t * p.fo_px,
                p.audio_rect.bottom() - env * p.audio_rect.height(),
            ));
        }
        painter.add(egui::Shape::line(pts, Stroke::new(1.8_f32, curve_col)));
    }

    // Draw crop grips & top-corner fade dots
    if p.allow_edit && !p.is_recording_this && p.audio_rect.width() >= 22.0 {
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
        draw_trim(p.left_trim_rect, p.left_hover, true);
        draw_trim(p.right_trim_rect, p.right_hover, false);

        if p.audio_rect.width() >= 34.0 {
            let draw_fade_dot = |center: Pos2, active_f: bool, has_fade: bool| {
                let r = if active_f {
                    5.0
                } else if has_fade {
                    4.0
                } else {
                    3.2
                };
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
            draw_fade_dot(
                p.fi_handle_rect.center(),
                p.fi_hover,
                clip.fade_in_frames > 0,
            );
            draw_fade_dot(
                p.fo_handle_rect.center(),
                p.fo_hover,
                clip.fade_out_frames > 0,
            );
        }
    }

    painter.rect_stroke(
        p.audio_rect,
        CornerRadius::same(10),
        Stroke::new(
            if p.clip_drag_kind.is_some() || p.is_selected_clip {
                2.0_f32
            } else {
                1.5_f32
            },
            border,
        ),
        StrokeKind::Inside,
    );
}
