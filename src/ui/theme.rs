use eframe::egui::{self, Color32, CornerRadius, Stroke};

// Warm, bright, playful GarageBand-inspired studio palette
pub const CANVAS_BG: Color32 = Color32::from_rgb(0xFA, 0xF8, 0xF5);
pub const CARD_BG: Color32 = Color32::WHITE;
pub const SUBTLE_BG: Color32 = Color32::from_rgb(0xF1, 0xF5, 0xF9);
pub const TRANSPORT_BG: Color32 = Color32::from_rgb(0xFF, 0xFD, 0xF9);
pub const BORDER_COLOR: Color32 = Color32::from_rgb(0xCB, 0xD5, 0xE1);
pub const LIGHT_BORDER: Color32 = Color32::from_rgb(0xE2, 0xE8, 0xF0);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0x0F, 0x17, 0x2A);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0x47, 0x55, 0x69);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x64, 0x74, 0x8B);

pub const PLAY_GREEN: Color32 = Color32::from_rgb(0x10, 0xB9, 0x81);
pub const RECORD_RED: Color32 = Color32::from_rgb(0xEF, 0x44, 0x44);
pub const STOP_SLATE: Color32 = Color32::from_rgb(0x33, 0x41, 0x55);
pub const SKY_BLUE: Color32 = Color32::from_rgb(0x0E, 0xA5, 0xE9);
pub const AMBER: Color32 = Color32::from_rgb(0xF5, 0x9E, 0x0B);
pub const READOUT_BG: Color32 = Color32::from_rgb(0x0F, 0x17, 0x2A);
pub const READOUT_CYAN: Color32 = Color32::from_rgb(0x38, 0xBD, 0xF8);
pub const READOUT_YELLOW: Color32 = Color32::from_rgb(0xFD, 0xE0, 0x47);
pub const CLIP_BG: Color32 = Color32::from_rgb(0xFE, 0xE2, 0xE2);
pub const CLIP_BORDER: Color32 = Color32::from_rgb(0xFC, 0xA5, 0xA5);
pub const CLIP_TEXT: Color32 = Color32::from_rgb(0xB9, 0x1C, 0x1C);

/// Apply StrumBox's bright & playful light theme to an `egui::Context`.
pub fn apply_bright_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = CANVAS_BG;
    visuals.window_fill = CARD_BG;
    visuals.extreme_bg_color = CARD_BG;
    visuals.faint_bg_color = SUBTLE_BG;
    visuals.override_text_color = Some(TEXT_PRIMARY);

    visuals.widgets.noninteractive.bg_fill = CARD_BG;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, LIGHT_BORDER);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(10);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);

    visuals.widgets.inactive.bg_fill = SUBTLE_BG;
    visuals.widgets.inactive.weak_bg_fill = SUBTLE_BG;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_COLOR);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(10);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.5_f32, TEXT_PRIMARY);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(0xE2, 0xE8, 0xF0);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0xE2, 0xE8, 0xF0);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.5_f32, SKY_BLUE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(10);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, TEXT_PRIMARY);

    visuals.widgets.active.bg_fill = Color32::from_rgb(0xCB, 0xD5, 0xE1);
    visuals.widgets.active.bg_stroke = Stroke::new(1.5_f32, SKY_BLUE);
    visuals.widgets.active.corner_radius = CornerRadius::same(10);

    visuals.selection.bg_fill = SKY_BLUE;
    visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 7.0);
    style.spacing.interact_size.y = 30.0;
    ctx.set_style(style);
}
