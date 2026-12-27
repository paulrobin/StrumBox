use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{self, Color32, CornerRadius, Stroke};

static DARK_MODE: AtomicBool = AtomicBool::new(true);

pub fn is_dark_mode() -> bool {
    DARK_MODE.load(Ordering::Relaxed)
}

// Shared vibrant studio accents (look great in both Light and Dark mode)
pub const PLAY_GREEN: Color32 = Color32::from_rgb(0x10, 0xB9, 0x81);
pub const RECORD_RED: Color32 = Color32::from_rgb(0xEF, 0x44, 0x44);
pub const STOP_SLATE: Color32 = Color32::from_rgb(0x33, 0x41, 0x55);
pub const SKY_BLUE: Color32 = Color32::from_rgb(0x0E, 0xA5, 0xE9);
pub const AMBER: Color32 = Color32::from_rgb(0xF5, 0x9E, 0x0B);
pub const READOUT_BG: Color32 = Color32::from_rgb(0x0F, 0x17, 0x2A);
pub const READOUT_CYAN: Color32 = Color32::from_rgb(0x38, 0xBD, 0xF8);
pub const READOUT_YELLOW: Color32 = Color32::from_rgb(0xFD, 0xE0, 0x47);

// Dynamic Light / Dark surface & text palette
pub fn canvas_bg() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(0x0B, 0x11, 0x20)
    } else {
        Color32::from_rgb(0xFA, 0xF8, 0xF5)
    }
}

pub fn card_bg() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(0x13, 0x1C, 0x2E)
    } else {
        Color32::WHITE
    }
}

pub fn subtle_bg() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(0x1E, 0x29, 0x3B)
    } else {
        Color32::from_rgb(0xF1, 0xF5, 0xF9)
    }
}

pub fn transport_bg() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(0x0F, 0x17, 0x2A)
    } else {
        Color32::from_rgb(0xFF, 0xFD, 0xF9)
    }
}

pub fn border_color() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(0x33, 0x41, 0x55)
    } else {
        Color32::from_rgb(0xCB, 0xD5, 0xE1)
    }
}

pub fn light_border() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(0x23, 0x31, 0x47)
    } else {
        Color32::from_rgb(0xE2, 0xE8, 0xF0)
    }
}

pub fn text_primary() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(0xF1, 0xF5, 0xF9)
    } else {
        Color32::from_rgb(0x0F, 0x17, 0x2A)
    }
}

pub fn text_secondary() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(0xCB, 0xD5, 0xE1)
    } else {
        Color32::from_rgb(0x47, 0x55, 0x69)
    }
}

pub fn text_muted() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(0x94, 0xA3, 0xB8)
    } else {
        Color32::from_rgb(0x64, 0x74, 0x8B)
    }
}

pub fn clip_bg() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(0x45, 0x0A, 0x0A)
    } else {
        Color32::from_rgb(0xFE, 0xE2, 0xE2)
    }
}

pub fn clip_border() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(0xDC, 0x26, 0x26)
    } else {
        Color32::from_rgb(0xFC, 0xA5, 0xA5)
    }
}

pub fn clip_text() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(0xFC, 0xA5, 0xA5)
    } else {
        Color32::from_rgb(0xB9, 0x1C, 0x1C)
    }
}

pub fn active_lane_bg() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(0x18, 0x23, 0x38)
    } else {
        Color32::from_rgb(0xFF, 0xFD, 0xF4)
    }
}

/// Pick between a light-mode and dark-mode color cleanly.
pub fn adaptive(light: Color32, dark: Color32) -> Color32 {
    if is_dark_mode() {
        dark
    } else {
        light
    }
}

/// Compute a rich soft background fill for a track's clip or active header.
/// In Light Mode uses the track's pastel `soft`; in Dark Mode blends `accent` subtly over `card_bg`.
pub fn track_soft_bg(accent: Color32, soft: Color32) -> Color32 {
    if is_dark_mode() {
        let base = card_bg();
        let mix = |a: u8, b: u8| -> u8 { ((a as u16 * 22 + b as u16 * 78) / 100) as u8 };
        Color32::from_rgb(
            mix(accent.r(), base.r()),
            mix(accent.g(), base.g()),
            mix(accent.b(), base.b()),
        )
    } else {
        soft
    }
}

/// Apply StrumBox's Light or Dark studio theme to an `egui::Context`.
pub fn apply_theme(ctx: &egui::Context, dark: bool) {
    DARK_MODE.store(dark, Ordering::Relaxed);

    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };

    let c_canvas = canvas_bg();
    let c_card = card_bg();
    let c_subtle = subtle_bg();
    let c_border = border_color();
    let c_light_border = light_border();
    let c_text = text_primary();

    visuals.panel_fill = c_canvas;
    visuals.window_fill = c_card;
    visuals.extreme_bg_color = if dark {
        Color32::from_rgb(0x0F, 0x17, 0x2A)
    } else {
        c_card
    };
    visuals.faint_bg_color = c_subtle;
    visuals.override_text_color = Some(c_text);

    visuals.widgets.noninteractive.bg_fill = c_card;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, c_light_border);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(10);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, c_text);

    visuals.widgets.inactive.bg_fill = c_subtle;
    visuals.widgets.inactive.weak_bg_fill = c_subtle;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, c_border);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(10);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.5_f32, c_text);

    let hovered_bg = if dark {
        Color32::from_rgb(0x28, 0x35, 0x4C)
    } else {
        Color32::from_rgb(0xE2, 0xE8, 0xF0)
    };
    visuals.widgets.hovered.bg_fill = hovered_bg;
    visuals.widgets.hovered.weak_bg_fill = hovered_bg;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.5_f32, SKY_BLUE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(10);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, c_text);

    visuals.widgets.active.bg_fill = if dark {
        Color32::from_rgb(0x33, 0x41, 0x55)
    } else {
        Color32::from_rgb(0xCB, 0xD5, 0xE1)
    };
    visuals.widgets.active.bg_stroke = Stroke::new(1.5_f32, SKY_BLUE);
    visuals.widgets.active.corner_radius = CornerRadius::same(10);

    visuals.selection.bg_fill = SKY_BLUE;
    visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.interact_size.y = 20.0;
    ctx.set_style(style);
}
