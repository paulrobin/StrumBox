use eframe::egui::{self, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Stroke, StrokeKind};

use crate::audio::resampler::INTERNAL_SAMPLE_RATE;
use crate::project::{palette_color, SectionMarker};

use super::context_menus::{
    attach_marker_context_menu, attach_ruler_context_menu, RulerContextAction,
};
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

/// Interaction emitted from the Song Section Markers lane above the bar ruler.
pub enum MarkerAction {
    JumpToBar(usize),
    Edit(usize),
    Remove(usize),
    AddAtBar(usize),
}

/// Interaction emitted from the bar ruler (left-click/drag playhead seek or right-click menu).
pub(super) struct RulerOutcome {
    pub seek_frame: Option<usize>,
    pub context_action: Option<RulerContextAction>,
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
                    "Jump to {} (Bar {}) — right-click for options",
                    sec.label, sec.bar
                ));
            attach_marker_context_menu(&body_resp, sec, allow_edit, &mut action);
            if allow_edit
                && close_resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("Remove section marker")
                    .clicked()
            {
                action = Some(MarkerAction::Remove(sec.id));
            } else if body_resp.clicked() {
                action = Some(MarkerAction::JumpToBar(sec.bar));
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
pub(super) fn show_timeline_ruler(
    ui: &mut egui::Ui,
    timeline_width: f32,
    scale: TimelineScale,
    playhead_frames: usize,
    max_seek_frame: usize,
    allow_seek: bool,
    snap_guide_frame: Option<usize>,
    loop_range: Option<(usize, usize)>,
) -> RulerOutcome {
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

    let response = response.on_hover_text("Click or drag to move playhead • Right-click for bar options");
    let clicked_bar = response.interact_pointer_pos().map(|pos| {
        (((pos.x - rect.left()) / bar_width.max(1.0)).floor() as usize)
            .min(scale.needed_bars.saturating_sub(1))
            + 1
    });
    let mut context_action = None;
    attach_ruler_context_menu(&response, clicked_bar, allow_seek, &mut context_action);

    let seek_frame = if allow_seek && (response.clicked() || response.dragged()) {
        response.interact_pointer_pos().map(|pos| {
            let target = scale.x_to_frame(pos.x, rect);
            if max_seek_frame > 0 {
                target.min(max_seek_frame)
            } else {
                target
            }
        })
    } else {
        None
    };

    RulerOutcome {
        seek_frame,
        context_action,
    }
}
