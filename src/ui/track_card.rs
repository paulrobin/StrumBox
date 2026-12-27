use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, StrokeKind};

use crate::project::{palette_color, Track};

use super::context_menus::{show_track_card_context_menu, TrackContextAction};
use super::track_actions::{paint_action_pill, paint_mute_icon, paint_solo_icon, show_action_stack};
use super::{theme, StrumBoxApp, TRACK_HEADER_WIDTH, TRACK_ROW_HEIGHT, TRACK_STRIP_WIDTH};

/// Deferred user actions emitted by a single track header card in the pinned left column.
#[derive(Default)]
pub(super) struct TrackCardOutcome {
    pub strip_top_y: f32,
    pub any_edit: bool,
    pub mix_changed: bool,
    pub select_track: bool,
    pub start_reorder_drag: bool,
    pub move_to: Option<usize>,
    pub duplicate: bool,
    pub repeat: bool,
    pub auto_level: bool,
    pub reset_trim: bool,
    pub open_fx: bool,
    pub clear: bool,
    pub delete: bool,
}

/// Draw one exact-104 px track header card (18 px colored reorder bar + controls + right action column).
#[allow(clippy::too_many_arguments)]
pub(super) fn show_track_card(
    ui: &mut egui::Ui,
    track: &mut Track,
    idx: usize,
    track_count: usize,
    is_active: bool,
    is_recording_this: bool,
    busy: bool,
    is_dragging_track: bool,
) -> TrackCardOutcome {
    let mut out = TrackCardOutcome::default();

    let card_resp = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;

        // 18 px Color Reorder Strip: ▲ up button, ⋮⋮ drag grip, ▼ down button
        let (strip_rect, _) = ui.allocate_exact_size(
            egui::vec2(TRACK_STRIP_WIDTH, TRACK_ROW_HEIGHT),
            egui::Sense::hover(),
        );
        out.strip_top_y = strip_rect.top();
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
        ui.painter()
            .rect_filled(strip_rect, strip_radius, track.color.accent);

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
        if can_up
            && up_resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Move track up")
                .clicked()
        {
            out.move_to = Some(idx - 1);
        }

        // Middle 56 px: Drag-to-Reorder Grip (⋮⋮)
        let grip_rect = egui::Rect::from_min_max(
            egui::pos2(strip_rect.left(), strip_rect.top() + 24.0),
            egui::pos2(strip_rect.right(), strip_rect.bottom() - 24.0),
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
                ui.painter()
                    .circle_filled(egui::pos2(gc.x + col, gc.y + row * 5.2), 1.3, dot_col);
            }
        }
        if !busy && track_count > 1 {
            if grip_resp.drag_started() {
                out.start_reorder_drag = true;
            }
            let cursor = if is_dragging_track {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            };
            let grip_resp = grip_resp
                .on_hover_cursor(cursor)
                .on_hover_text("Drag up/down to reorder track");
            if !track.is_backing && grip_resp.clicked() {
                out.select_track = true;
            }
        } else if !track.is_backing && grip_resp.clicked() && !busy {
            out.select_track = true;
        }

        // Bottom 24 px: Move Track Down (▼)
        let down_rect = egui::Rect::from_min_max(
            egui::pos2(strip_rect.left(), strip_rect.bottom() - 24.0),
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
        if can_down
            && down_resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Move track down")
                .clicked()
        {
            out.move_to = Some(idx + 1);
        }

        let header_bg = if is_active && !track.is_backing {
            let soft = theme::track_soft_bg(track.color.accent, track.color.soft);
            if theme::is_dark_mode() {
                soft
            } else {
                Color32::from_rgba_unmultiplied(soft.r(), soft.g(), soft.b(), 150)
            }
        } else {
            theme::card_bg()
        };

        egui::Frame::new()
            .fill(header_bg)
            .stroke(Stroke::new(1.0_f32, theme::light_border()))
            .inner_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.set_width(TRACK_HEADER_WIDTH - TRACK_STRIP_WIDTH - 18.0);
                ui.set_height(TRACK_ROW_HEIGHT - 14.0);

                // Measure widest action button label + 4 px buffer on each side
                let action_font = egui::FontId::proportional(10.0);
                let max_label_w = ["Pick", "Back", "REC", "Rec", "Dup", "Rep", "Clr", "Del"]
                    .iter()
                    .map(|lbl| {
                        ui.painter()
                            .layout_no_wrap((*lbl).to_string(), action_font.clone(), Color32::WHITE)
                            .size()
                            .x
                    })
                    .fold(0.0_f32, f32::max);
                let action_btn_w = (max_label_w + 8.0).ceil();
                let left_col_w =
                    (TRACK_HEADER_WIDTH - TRACK_STRIP_WIDTH - 18.0 - action_btn_w - 8.0).max(160.0);

                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;

                    // Left column: Track Name (+ Lvl/Full), aligned Vol + M/S, aligned Pan
                    ui.vertical(|ui| {
                        ui.set_width(left_col_w);
                        ui.spacing_mut().item_spacing.y = 6.0;

                        show_name_row(ui, track, left_col_w, busy, &mut out);
                        show_vol_pan_rows(ui, track, left_col_w, &mut out);
                    });

                    // Right-hand 5-button vertical action stack: Rec/Pick, Dup, Rep, Clr, Del
                    show_action_stack(
                        ui,
                        track,
                        track_count,
                        is_active,
                        is_recording_this,
                        busy,
                        action_btn_w,
                        &action_font,
                        &mut out,
                    );
                });
            });
    });

    if let Some(ctx_act) = show_track_card_context_menu(
        ui,
        card_resp.response.rect,
        track,
        idx,
        track_count,
        busy,
    ) {
        match ctx_act {
            TrackContextAction::SetColor(ci) => {
                track.color_index = ci;
                track.color = palette_color(ci);
                out.any_edit = true;
            }
            TrackContextAction::MoveUp if idx > 0 => out.move_to = Some(idx - 1),
            TrackContextAction::MoveDown if idx + 1 < track_count => out.move_to = Some(idx + 1),
            TrackContextAction::MoveUp | TrackContextAction::MoveDown => {}
            TrackContextAction::ToggleMute => {
                track.muted = !track.muted;
                out.any_edit = true;
                out.mix_changed = true;
            }
            TrackContextAction::ToggleSolo => {
                track.solo = !track.solo;
                out.any_edit = true;
                out.mix_changed = true;
            }
            TrackContextAction::OpenFx => out.open_fx = true,
            TrackContextAction::Duplicate => out.duplicate = true,
            TrackContextAction::Clear => out.clear = true,
            TrackContextAction::Delete => out.delete = true,
        }
    }

    out
}

const SLIDER_PREFIX_W: f32 = 54.0;
const ROW_ITEM_SPACING_X: f32 = 5.0;

#[inline]
fn shared_slider_width(left_col_w: f32) -> f32 {
    (left_col_w - SLIDER_PREFIX_W - 72.0).max(74.0)
}

fn show_name_row(
    ui: &mut egui::Ui,
    track: &mut Track,
    left_col_w: f32,
    busy: bool,
    out: &mut TrackCardOutcome,
) {
    let name_box_w = SLIDER_PREFIX_W + ROW_ITEM_SPACING_X + shared_slider_width(left_col_w);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = ROW_ITEM_SPACING_X;
        let has_audio = !track.is_empty();
        let has_trim = track.is_trimmed();
        let name_resp = ui.add_sized(
            egui::vec2(name_box_w, 20.0),
            egui::TextEdit::singleline(&mut track.name)
                .desired_width(name_box_w)
                .font(egui::TextStyle::Body),
        );
        if name_resp.changed() {
            out.any_edit = true;
        }

        if has_audio
            && paint_action_pill(
                ui,
                egui::vec2(26.0, 19.0),
                "Lvl",
                &egui::FontId::proportional(10.0),
                theme::adaptive(
                    Color32::from_rgb(0x5B, 0x21, 0xB6),
                    Color32::from_rgb(0xC4, 0xB5, 0xFD),
                ),
                theme::adaptive(
                    Color32::from_rgb(0xED, 0xE9, 0xFE),
                    Color32::from_rgb(0x2E, 0x10, 0x65),
                ),
                !busy,
                "Auto-Level: cleanly boost a quiet guitar track to -3 dB (Undoable)",
            )
        {
            out.auto_level = true;
        }

        if has_trim
            && paint_action_pill(
                ui,
                egui::vec2(26.0, 19.0),
                "Full",
                &egui::FontId::proportional(10.0),
                theme::adaptive(
                    Color32::from_rgb(0x03, 0x69, 0xA1),
                    Color32::from_rgb(0x7D, 0xD3, 0xFC),
                ),
                theme::adaptive(
                    Color32::from_rgb(0xE0, 0xF2, 0xFE),
                    Color32::from_rgb(0x0C, 0x4A, 0x6E),
                ),
                !busy,
                "Restore full uncropped clip (rejoins split pieces; Undoable)",
            )
        {
            out.reset_trim = true;
        }
    });
}

fn show_vol_pan_rows(
    ui: &mut egui::Ui,
    track: &mut Track,
    left_col_w: f32,
    out: &mut TrackCardOutcome,
) {
    let shared_slider_w = shared_slider_width(left_col_w);

    // Row 2: Vol + % + slider + Mute icon + Solo icon
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = ROW_ITEM_SPACING_X;
        ui.allocate_ui_with_layout(
            egui::vec2(SLIDER_PREFIX_W, 20.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_width(SLIDER_PREFIX_W);
                ui.label(
                    RichText::new("Vol")
                        .size(11.0)
                        .strong()
                        .color(theme::text_muted()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{}%", (track.volume * 100.0).round() as i32))
                            .size(10.0)
                            .monospace()
                            .color(theme::text_secondary()),
                    );
                });
            },
        );

        let prev_vol = track.volume;
        ui.spacing_mut().slider_width = shared_slider_w;
        ui.add(egui::Slider::new(&mut track.volume, 0.0..=1.2).show_value(false))
            .on_hover_text(format!("Volume: {}%", (track.volume * 100.0).round() as i32));
        if (track.volume - prev_vol).abs() > 1e-4 {
            out.any_edit = true;
            out.mix_changed = true;
        }

        // Mute button (speaker-with-X vector icon)
        let (m_rect, m_resp) =
            ui.allocate_exact_size(egui::vec2(26.0, 24.0), egui::Sense::click());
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
            Stroke::new(1.0_f32, theme::border_color())
        };
        let m_fg = if track.muted {
            Color32::WHITE
        } else {
            theme::text_secondary()
        };
        ui.painter()
            .rect_filled(m_rect, CornerRadius::same(7), m_fill);
        ui.painter()
            .rect_stroke(m_rect, CornerRadius::same(7), m_stroke, StrokeKind::Inside);
        paint_mute_icon(ui.painter(), m_rect, m_fg);
        if m_resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(if track.muted {
                "Unmute this track"
            } else {
                "Mute this track (silence)"
            })
            .clicked()
        {
            track.muted = !track.muted;
            out.any_edit = true;
            out.mix_changed = true;
        }

        // Solo button (headphones vector icon)
        let (s_rect, s_resp) =
            ui.allocate_exact_size(egui::vec2(26.0, 24.0), egui::Sense::click());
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
            Stroke::new(1.0_f32, theme::border_color())
        };
        let s_fg = if track.solo {
            Color32::WHITE
        } else {
            theme::text_secondary()
        };
        ui.painter()
            .rect_filled(s_rect, CornerRadius::same(7), s_fill);
        ui.painter()
            .rect_stroke(s_rect, CornerRadius::same(7), s_stroke, StrokeKind::Inside);
        paint_solo_icon(ui.painter(), s_rect, s_fg);
        if s_resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(if track.solo {
                "Turn off Solo"
            } else {
                "Solo (hear only this track)"
            })
            .clicked()
        {
            track.solo = !track.solo;
            out.any_edit = true;
            out.mix_changed = true;
        }
    });

    // Row 3: Pan L — slider (pixel-aligned with Vol) — R C
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = ROW_ITEM_SPACING_X;
        ui.allocate_ui_with_layout(
            egui::vec2(SLIDER_PREFIX_W, 20.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_width(SLIDER_PREFIX_W);
                ui.label(
                    RichText::new("Pan")
                        .size(11.0)
                        .strong()
                        .color(theme::text_muted()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new("L").size(10.5).color(theme::text_muted()));
                });
            },
        );

        let prev_pan = track.pan;
        ui.spacing_mut().slider_width = shared_slider_w;
        let pan_resp = ui
            .add(egui::Slider::new(&mut track.pan, -1.0..=1.0).show_value(false))
            .on_hover_text("Pan Left / Right (double-click to center)");
        if pan_resp.double_clicked() {
            track.pan = 0.0;
        }
        if (track.pan - prev_pan).abs() > 1e-4 {
            out.any_edit = true;
            out.mix_changed = true;
        }

        ui.allocate_ui_with_layout(
            egui::vec2(26.0, 20.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.label(RichText::new("R").size(9.5).color(theme::text_muted()));
                ui.label(
                    RichText::new(StrumBoxApp::format_pan(track.pan))
                        .size(9.5)
                        .monospace()
                        .strong()
                        .color(if track.pan.abs() < 0.03 {
                            theme::text_muted()
                        } else {
                            Color32::from_rgb(0x03, 0x69, 0xA1)
                        }),
                );
            },
        );

        // FX Pedalboard button (26 px wide — aligned directly under Solo & Full!)
        let fx_active = track.fx.is_active();
        if paint_action_pill(
            ui,
            egui::vec2(26.0, 19.0),
            "FX",
            &egui::FontId::proportional(10.0),
            if fx_active {
                Color32::WHITE
            } else {
                theme::text_secondary()
            },
            if fx_active {
                Color32::from_rgb(0x7C, 0x3A, 0xED)
            } else {
                theme::subtle_bg()
            },
            true,
            if fx_active {
                "Open Guitar Pedalboard (FX active on this track)"
            } else {
                "Open Guitar Pedalboard (Gate, Metal Amp, EQ, Chorus, Delay, Reverb)"
            },
        ) {
            out.open_fx = true;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_name_right_edge_matches_vol_slider_right_edge() {
        let ctx = egui::Context::default();
        let mut name = "Guitar 1".to_string();
        let mut vol = 0.85_f32;
        let left_col_w = 216.0_f32;
        let shared_slider_w = shared_slider_width(left_col_w);
        let name_box_w = SLIDER_PREFIX_W + ROW_ITEM_SPACING_X + shared_slider_w;
        let mut name_outer_rect = egui::Rect::NOTHING;
        let mut long_name_outer_rect = egui::Rect::NOTHING;
        let mut slider_rect = egui::Rect::NOTHING;
        let mut long_name = "My Super Long Acoustic Guitar Solo Track Name".to_string();

        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(left_col_w);
                    ui.spacing_mut().interact_size.y = 20.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = ROW_ITEM_SPACING_X;
                        name_outer_rect = ui
                            .scope(|ui| {
                                ui.add_sized(
                                    egui::vec2(name_box_w, 20.0),
                                    egui::TextEdit::singleline(&mut name)
                                        .desired_width(name_box_w)
                                        .font(egui::TextStyle::Body),
                                );
                            })
                            .response
                            .rect;
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = ROW_ITEM_SPACING_X;
                        long_name_outer_rect = ui
                            .scope(|ui| {
                                ui.add_sized(
                                    egui::vec2(name_box_w, 20.0),
                                    egui::TextEdit::singleline(&mut long_name)
                                        .desired_width(name_box_w)
                                        .font(egui::TextStyle::Body),
                                );
                            })
                            .response
                            .rect;
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = ROW_ITEM_SPACING_X;
                        ui.allocate_ui_with_layout(
                            egui::vec2(SLIDER_PREFIX_W, 20.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_width(SLIDER_PREFIX_W);
                                ui.label("Vol");
                            },
                        );
                        ui.spacing_mut().slider_width = shared_slider_w;
                        slider_rect = ui
                            .add(egui::Slider::new(&mut vol, 0.0..=1.2).show_value(false))
                            .rect;
                    });
                });
            });
        });

        assert!(
            (name_outer_rect.right() - slider_rect.right()).abs() < 0.5,
            "name_outer={name_outer_rect:?}, slider={slider_rect:?}"
        );
        assert!(
            (long_name_outer_rect.right() - slider_rect.right()).abs() < 0.5,
            "long_name_outer={long_name_outer_rect:?}, slider={slider_rect:?}"
        );
    }
}
