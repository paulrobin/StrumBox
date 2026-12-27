use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, StrokeKind};

use super::theme;

const SEGMENTS: usize = 18;
const CLIP_HOLD: Duration = Duration::from_millis(1600);

/// Animated 18-segment guitar input level meter with smooth decay and clipping tip.
pub struct LevelMeterState {
    display_level: f32,
    last_clip_at: Option<Instant>,
}

impl LevelMeterState {
    pub fn new() -> Self {
        Self {
            display_level: 0.0,
            last_clip_at: None,
        }
    }

    /// Update the smoothed display level from the latest WASAPI peak sample (0.0..=1.0+).
    pub fn update(&mut self, raw_peak: f32, clipped: bool) {
        if clipped || raw_peak >= 0.98 {
            self.last_clip_at = Some(Instant::now());
        }
        // Perceptual curve (sqrt-ish / dB-mapped) makes quiet guitar plucks easy to see.
        let clamped = raw_peak.clamp(0.0, 1.0);
        let mapped = if clamped > 0.0005 {
            let db = 20.0 * clamped.log10(); // -66..0 dB
            ((db + 54.0) / 54.0).clamp(0.0, 1.0)
        } else {
            0.0
        };

        if mapped >= self.display_level {
            self.display_level = mapped;
        } else {
            // Smooth visual decay (~60fps)
            self.display_level = (self.display_level * 0.88).max(mapped);
            if self.display_level < 0.005 {
                self.display_level = 0.0;
            }
        }
    }

    pub fn is_clipping_recently(&self) -> bool {
        self.last_clip_at
            .map(|t| t.elapsed() < CLIP_HOLD)
            .unwrap_or(false)
    }

    pub fn show(
        &self,
        ui: &mut egui::Ui,
        has_input: bool,
        card_inner_w: f32,
        inner_height: f32,
    ) {
        let clipping = self.is_clipping_recently();

        egui::Frame::new()
            .fill(theme::canvas_bg())
            .stroke(Stroke::new(
                1.0_f32,
                if clipping {
                    theme::clip_border()
                } else {
                    theme::light_border()
                },
            ))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(card_inner_w);
                ui.set_max_width(card_inner_w);
                ui.set_height(inner_height);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Live Guitar Meter")
                                .size(12.0)
                                .strong()
                                .color(theme::text_muted()),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !has_input {
                                ui.label(
                                    RichText::new("No input")
                                        .size(12.0)
                                        .color(theme::text_muted()),
                                );
                            } else if clipping {
                                ui.label(
                                    RichText::new("CLIP!")
                                        .size(12.0)
                                        .strong()
                                        .color(theme::clip_text()),
                                );
                            } else {
                                let db_str = if self.display_level <= 0.01 {
                                    "-inf dB".to_string()
                                } else {
                                    let db = (self.display_level * 54.0 - 54.0).round() as i32;
                                    format!("{db} dB")
                                };
                                ui.label(
                                    RichText::new(db_str)
                                        .size(12.0)
                                        .monospace()
                                        .strong()
                                        .color(theme::text_primary()),
                                );
                            }
                        });
                    });

                    ui.add_space(4.0);

                    // 18-segment LED bar sized cleanly to the card's inner width
                    let desired = egui::vec2(card_inner_w, 20.0);
                    let (rect, _resp) = ui.allocate_exact_size(desired, egui::Sense::hover());
                    let painter = ui.painter();

                    let gap = 3.0;
                    let total_gaps = gap * (SEGMENTS - 1) as f32;
                    let seg_w = ((rect.width() - total_gaps) / SEGMENTS as f32).max(4.0);
                    let active_segs = (self.display_level * SEGMENTS as f32).round() as usize;

                    for i in 0..SEGMENTS {
                        let x0 = rect.left() + i as f32 * (seg_w + gap);
                        let seg_rect = egui::Rect::from_min_size(
                            egui::pos2(x0, rect.top()),
                            egui::vec2(seg_w, rect.height()),
                        );
                        let fill = if i < active_segs {
                            if i >= 15 {
                                theme::RECORD_RED
                            } else if i >= 11 {
                                theme::AMBER
                            } else {
                                Color32::from_rgb(0x22, 0xC5, 0x5E)
                            }
                        } else {
                            theme::light_border()
                        };
                        painter.rect_filled(seg_rect, CornerRadius::same(3), fill);
                    }

                    ui.add_space(4.0);

                    if clipping {
                        egui::Frame::new()
                            .fill(theme::clip_bg())
                            .stroke(Stroke::new(1.0_f32, theme::clip_border()))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(egui::Margin::symmetric(6, 2))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(
                                        "Too loud! Turn down the knob on your Focusrite",
                                    )
                                    .size(11.5)
                                    .strong()
                                    .color(theme::clip_text()),
                                );
                            });
                    } else if self.display_level > 0.08 {
                        ui.label(
                            RichText::new("Signal looks great — strum away!")
                                .size(11.5)
                                .color(Color32::from_rgb(0x04, 0x78, 0x57)),
                        );
                    } else {
                        ui.label(
                            RichText::new("Strum your guitar to check the level")
                                .size(11.5)
                                .color(theme::text_muted()),
                        );
                    }
                });
            });

        // Subtle outer highlight if clipping
        let _ = StrokeKind::Inside;
    }
}
