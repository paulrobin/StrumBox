use eframe::egui::{self, Color32, CornerRadius, Stroke};

use crate::project::Track;

use super::theme;
use super::track_card::TrackCardOutcome;

/// Paint a crisp vector speaker-with-X icon for the track Mute button.
pub(super) fn paint_mute_icon(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let c = rect.center();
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
pub(super) fn paint_solo_icon(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let c = rect.center();
    let mut arch = Vec::with_capacity(11);
    let r = 5.1_f32;
    let cy = c.y + 0.6;
    for i in 0..=10 {
        let angle = std::f32::consts::PI * (1.0 - i as f32 / 10.0);
        arch.push(egui::pos2(c.x + r * angle.cos(), cy - r * angle.sin()));
    }
    painter.add(egui::Shape::line(arch, Stroke::new(1.6_f32, color)));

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
pub(super) fn paint_action_pill(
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
    ui.painter().rect_filled(rect, CornerRadius::same(4), fill);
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

/// Right-hand 5-button vertical action stack (`Rec/Pick`, `Dup`, `Rep`, `Clr`, `Del`).
#[allow(clippy::too_many_arguments)]
pub(super) fn show_action_stack(
    ui: &mut egui::Ui,
    track: &Track,
    track_count: usize,
    is_active: bool,
    is_recording_this: bool,
    busy: bool,
    action_btn_w: f32,
    action_font: &egui::FontId,
    out: &mut TrackCardOutcome,
) {
    ui.vertical(|ui| {
        ui.spacing_mut().interact_size.y = 16.0;
        ui.spacing_mut().button_padding = egui::vec2(0.0, 1.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        let btn_size = egui::vec2(action_btn_w, 16.0);
        let has_audio = !track.is_empty();

        // 1. Rec / Pick / Back
        if track.is_backing {
            let (r, _) = ui.allocate_exact_size(btn_size, egui::Sense::hover());
            ui.painter().rect_filled(
                r,
                CornerRadius::same(4),
                theme::adaptive(
                    Color32::from_rgb(0xD1, 0xFA, 0xE5),
                    Color32::from_rgb(0x06, 0x4E, 0x3B),
                ),
            );
            ui.painter().text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                "Back",
                action_font.clone(),
                theme::adaptive(
                    Color32::from_rgb(0x04, 0x78, 0x57),
                    Color32::from_rgb(0x6E, 0xE7, 0xB7),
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
            let (r, _) = ui.allocate_exact_size(btn_size, egui::Sense::hover());
            ui.painter()
                .rect_filled(r, CornerRadius::same(4), badge_bg);
            ui.painter().text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                if is_recording_this { "REC" } else { "Rec" },
                action_font.clone(),
                badge_fg,
            );
        } else if paint_action_pill(
            ui,
            btn_size,
            "Pick",
            action_font,
            theme::text_secondary(),
            theme::subtle_bg(),
            !busy,
            "Target this lane for recording",
        ) {
            out.select_track = true;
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
        if paint_action_pill(
            ui,
            btn_size,
            "Dup",
            action_font,
            dup_fg,
            dup_bg,
            dup_enabled,
            if has_audio {
                "Duplicate onto a new track below (Undoable)"
            } else {
                "Record or load audio first to duplicate"
            },
        ) {
            out.duplicate = true;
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
        if paint_action_pill(
            ui,
            btn_size,
            "Rep",
            action_font,
            rep_fg,
            rep_bg,
            rep_enabled,
            if has_audio {
                "Repeat clip right after itself on this track (Undoable)"
            } else {
                "Record or load audio first to repeat"
            },
        ) {
            out.repeat = true;
        }

        // 4. Clr (grayed out when empty or backing)
        let clr_enabled = !busy && !track.is_backing && has_audio;
        let clr_tip = if clr_enabled {
            format!("Clear {:.1}s take (Undoable)", track.duration_seconds())
        } else {
            "Clear recorded audio on this track".to_string()
        };
        if paint_action_pill(
            ui,
            btn_size,
            "Clr",
            action_font,
            if clr_enabled {
                theme::text_secondary()
            } else {
                theme::text_muted()
            },
            theme::subtle_bg(),
            clr_enabled,
            &clr_tip,
        ) {
            out.clear = true;
        }

        // 5. Del (delete track)
        if paint_action_pill(
            ui,
            btn_size,
            "Del",
            action_font,
            theme::clip_text(),
            theme::clip_bg(),
            !busy,
            if track_count > 1 {
                "Delete track (Undoable)"
            } else {
                "Clear track"
            },
        ) {
            out.delete = true;
        }
    });
}
