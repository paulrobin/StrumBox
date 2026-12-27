use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Stroke, StrokeKind};

use crate::audio::tuner::{
    detect_guitar_pitch, TunerReading, STANDARD_GUITAR_STRINGS, TUNER_WINDOW_SAMPLES,
};

use super::theme;

const READING_HOLD: Duration = Duration::from_millis(950);

/// UI state & rolling sample window for the built-in Guitar Tuner popup.
pub struct TunerUiState {
    pub open: bool,
    ring: Vec<f32>,
    last_reading: Option<(TunerReading, Instant)>,
    smoothed_cents: f32,
}

impl TunerUiState {
    pub fn new() -> Self {
        Self {
            open: false,
            ring: Vec::with_capacity(TUNER_WINDOW_SAMPLES * 2),
            last_reading: None,
            smoothed_cents: 0.0,
        }
    }

    /// Feed newly captured 48 kHz guitar samples and run pitch detection.
    pub fn push_samples(&mut self, incoming: &[f32]) {
        if incoming.is_empty() {
            return;
        }
        self.ring.extend_from_slice(incoming);
        // Keep only the latest window so detection is always fresh and low-latency.
        if self.ring.len() > TUNER_WINDOW_SAMPLES * 2 {
            let drain = self.ring.len() - TUNER_WINDOW_SAMPLES;
            self.ring.drain(0..drain);
        }

        if let Some(reading) = detect_guitar_pitch(&self.ring) {
            if reading.confidence >= 0.72 {
                // Smooth the needle gently when on the same note, snap when note changes.
                let same_note = self
                    .last_reading
                    .as_ref()
                    .map(|(prev, _)| prev.note_name == reading.note_name)
                    .unwrap_or(false);
                if same_note {
                    self.smoothed_cents = self.smoothed_cents * 0.65 + reading.cents * 0.35;
                } else {
                    self.smoothed_cents = reading.cents;
                }
                self.last_reading = Some((reading, Instant::now()));
            }
        }
    }

    pub fn clear(&mut self) {
        self.ring.clear();
        self.last_reading = None;
        self.smoothed_cents = 0.0;
    }

    /// Render the floating Guitar Tuner window. Returns `Some(freq_hz)` if the user clicked
    /// one of the 6 reference string buttons to hear that note through PC speakers.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        has_input: bool,
        input_muted: bool,
    ) -> Option<f32> {
        if !self.open {
            return None;
        }

        let mut play_ref_hz: Option<f32> = None;
        let mut open = self.open;

        // Expire stale readings after ~1 second of silence.
        let active_reading = self.last_reading.as_ref().and_then(|(r, at)| {
            if at.elapsed() < READING_HOLD {
                Some(r.clone())
            } else {
                None
            }
        });

        egui::Window::new("Guitar Tuner")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(390.0)
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    // 1. Six Standard Guitar Strings (click to hear reference note!)
                    ui.label(
                        RichText::new("Standard Tuning  •  Click any string to hear its note")
                            .size(11.5)
                            .color(theme::text_muted()),
                    );
                    ui.add_space(6.0);

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for (idx, s) in STANDARD_GUITAR_STRINGS.iter().enumerate() {
                            let is_nearest = active_reading
                                .as_ref()
                                .map(|r| r.nearest_string_idx == idx)
                                .unwrap_or(false);
                            let in_tune_this = is_nearest
                                && active_reading
                                    .as_ref()
                                    .map(|r| r.note_name == s.name && self.smoothed_cents.abs() <= 5.0)
                                    .unwrap_or(false);

                            let fill = if in_tune_this {
                                theme::PLAY_GREEN
                            } else if is_nearest {
                                theme::SKY_BLUE
                            } else {
                                theme::subtle_bg()
                            };
                            let fg = if in_tune_this || is_nearest {
                                Color32::WHITE
                            } else {
                                theme::text_primary()
                            };

                            let btn = egui::Button::new(
                                RichText::new(format!("{}\n{}", s.number, s.name))
                                    .size(12.5)
                                    .strong()
                                    .color(fg),
                            )
                            .fill(fill)
                            .corner_radius(CornerRadius::same(10))
                            .min_size(egui::vec2(54.0, 44.0));

                            if ui
                                .add(btn)
                                .on_hover_text(format!(
                                    "String {} ({} — {:.1} Hz). Click to play reference tone!",
                                    s.number, s.name, s.freq_hz
                                ))
                                .clicked()
                            {
                                play_ref_hz = Some(s.freq_hz);
                            }
                        }
                    });

                    ui.add_space(12.0);

                    // 2. Big Note Readout & Direction Tip
                    if !has_input {
                        ui.label(
                            RichText::new("No guitar input connected")
                                .size(15.0)
                                .strong()
                                .color(theme::clip_text()),
                        );
                    } else if input_muted {
                        egui::Frame::new()
                            .fill(theme::clip_bg())
                            .stroke(Stroke::new(1.0_f32, theme::clip_border()))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(egui::Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new("Guitar Input is Muted — unmute it to tune!")
                                        .size(13.0)
                                        .strong()
                                        .color(theme::clip_text()),
                                );
                            });
                    } else if let Some(r) = &active_reading {
                        let cents = self.smoothed_cents;
                        let in_tune = cents.abs() <= 5.0;
                        let note_col = if in_tune {
                            theme::PLAY_GREEN
                        } else if cents < 0.0 {
                            theme::SKY_BLUE
                        } else {
                            theme::AMBER
                        };

                        ui.label(
                            RichText::new(&r.note_name)
                                .size(52.0)
                                .strong()
                                .color(note_col),
                        );
                        ui.label(
                            RichText::new(format!("{:.1} Hz", r.freq_hz))
                                .size(13.0)
                                .monospace()
                                .color(theme::text_muted()),
                        );
                        ui.add_space(6.0);

                        let (pill_bg, pill_fg, hint) = if in_tune {
                            (
                                theme::adaptive(
                                    Color32::from_rgb(0xD1, 0xFA, 0xE5),
                                    Color32::from_rgb(0x06, 0x4E, 0x3B),
                                ),
                                theme::adaptive(
                                    Color32::from_rgb(0x04, 0x78, 0x57),
                                    Color32::from_rgb(0x6E, 0xE7, 0xB7),
                                ),
                                "IN TUNE! Awesome!".to_string(),
                            )
                        } else if cents < 0.0 {
                            (
                                theme::adaptive(
                                    Color32::from_rgb(0xE0, 0xF2, 0xFE),
                                    Color32::from_rgb(0x0C, 0x4A, 0x6E),
                                ),
                                theme::adaptive(
                                    Color32::from_rgb(0x03, 0x69, 0xA1),
                                    Color32::from_rgb(0x7D, 0xD3, 0xFC),
                                ),
                                format!("Too low — Tune UP ↑  ({:.0} cents)", cents),
                            )
                        } else {
                            (
                                theme::adaptive(
                                    Color32::from_rgb(0xFE, 0xF3, 0xC7),
                                    Color32::from_rgb(0x45, 0x1A, 0x03),
                                ),
                                theme::adaptive(
                                    Color32::from_rgb(0xB4, 0x53, 0x09),
                                    Color32::from_rgb(0xFD, 0xE6, 0x8A),
                                ),
                                format!("Too high — Tune DOWN ↓  (+{:.0} cents)", cents),
                            )
                        };

                        egui::Frame::new()
                            .fill(pill_bg)
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(egui::Margin::symmetric(14, 6))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(hint)
                                        .size(13.5)
                                        .strong()
                                        .color(pill_fg),
                                );
                            });
                    } else {
                        ui.label(
                            RichText::new("—")
                                .size(52.0)
                                .strong()
                                .color(theme::border_color()),
                        );
                        ui.label(
                            RichText::new("Pluck one guitar string at a time...")
                                .size(13.0)
                                .color(theme::text_muted()),
                        );
                    }

                    ui.add_space(12.0);

                    // 3. Colorful Cents Gauge Bar (-50 .. 0 .. +50)
                    let (gauge_rect, _) =
                        ui.allocate_exact_size(egui::vec2(354.0, 38.0), egui::Sense::hover());
                    let p = ui.painter_at(gauge_rect);

                    // Track background
                    let bar_rect = Rect::from_min_max(
                        Pos2::new(gauge_rect.left(), gauge_rect.top() + 8.0),
                        Pos2::new(gauge_rect.right(), gauge_rect.bottom() - 8.0),
                    );
                    p.rect_filled(bar_rect, CornerRadius::same(8), theme::subtle_bg());

                    // Green "in tune" center target zone (-5..+5 cents = 10% width)
                    let sweet_w = bar_rect.width() * 0.12;
                    let sweet_rect = Rect::from_center_size(
                        bar_rect.center(),
                        egui::vec2(sweet_w, bar_rect.height()),
                    );
                    p.rect_filled(
                        sweet_rect,
                        CornerRadius::same(4),
                        Color32::from_rgba_unmultiplied(0x10, 0xB9, 0x81, 75),
                    );
                    p.line_segment(
                        [
                            Pos2::new(bar_rect.center().x, gauge_rect.top() + 3.0),
                            Pos2::new(bar_rect.center().x, gauge_rect.bottom() - 3.0),
                        ],
                        Stroke::new(2.0_f32, theme::PLAY_GREEN),
                    );

                    // Outer bar border
                    p.rect_stroke(
                        bar_rect,
                        CornerRadius::same(8),
                        Stroke::new(1.0_f32, theme::border_color()),
                        StrokeKind::Inside,
                    );

                    // Flat / Sharp labels
                    p.text(
                        Pos2::new(bar_rect.left() + 8.0, bar_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        "♭ Flat",
                        FontId::proportional(11.0),
                        theme::text_muted(),
                    );
                    p.text(
                        Pos2::new(bar_rect.right() - 8.0, bar_rect.center().y),
                        egui::Align2::RIGHT_CENTER,
                        "Sharp ♯",
                        FontId::proportional(11.0),
                        theme::text_muted(),
                    );

                    // Live Needle Indicator
                    if active_reading.is_some() && !input_muted {
                        let norm = (self.smoothed_cents / 50.0).clamp(-1.0, 1.0);
                        let nx = bar_rect.center().x + norm * (bar_rect.width() * 0.46);
                        let needle_col = if self.smoothed_cents.abs() <= 5.0 {
                            theme::PLAY_GREEN
                        } else if self.smoothed_cents < 0.0 {
                            theme::SKY_BLUE
                        } else {
                            theme::AMBER
                        };
                        let needle = Rect::from_center_size(
                            Pos2::new(nx, gauge_rect.center().y),
                            egui::vec2(10.0, 32.0),
                        );
                        p.rect_filled(needle, CornerRadius::same(5), needle_col);
                        p.rect_stroke(
                            needle,
                            CornerRadius::same(5),
                            Stroke::new(1.5_f32, Color32::WHITE),
                            StrokeKind::Inside,
                        );
                    }
                });
            });

        self.open = open;
        play_ref_hz
    }
}
