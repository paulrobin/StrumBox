use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui::{self, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Stroke, StrokeKind};

use crate::audio::drums::{DrumKit, DrumPattern, DrumPreset, DrumVoice, NUM_DRUM_VOICES};

use super::theme;

const FLASH_DURATION: Duration = Duration::from_millis(140);

/// Actions returned from rendering the Drum Machine drawer each frame.
pub struct DrumDrawerAction {
    pub pattern_changed: bool,
    pub triggered_pad: Option<DrumVoice>,
    pub toggle_play: bool,
    pub bounce_bars: Option<u8>,
    pub close_requested: bool,
    pub status_message: Option<String>,
}

impl Default for DrumDrawerAction {
    fn default() -> Self {
        Self {
            pattern_changed: false,
            triggered_pad: None,
            toggle_play: false,
            bounce_bars: None,
            close_requested: false,
            status_message: None,
        }
    }
}

/// UI-local state for the collapsible Drum Machine drawer.
pub struct DrumDrawerState {
    /// Currently viewed bar page (`0` = Bar 1 steps 0..16, `1` = Bar 2 steps 16..32).
    pub viewing_bar: u8,
    /// Number of bars to render when clicking "Put on Timeline".
    pub bounce_bars: u8,
    /// Active preset name shown in the preset dropdown.
    pub preset_label: String,
    /// Active click-and-drag paint state (`Some(true)` = painting ON, `Some(false)` = erasing).
    paint_value: Option<bool>,
    /// Recent tap-pad trigger times for tactile visual flashes.
    pad_flash: [Option<Instant>; NUM_DRUM_VOICES],
    /// Counter mixed into Surprise Beat! seeds so rapid clicks always differ.
    surprise_counter: u64,
}

impl DrumDrawerState {
    pub fn new() -> Self {
        Self {
            viewing_bar: 0,
            bounce_bars: 8,
            preset_label: DrumPreset::BasicRock.label().to_string(),
            paint_value: None,
            pad_flash: [None; NUM_DRUM_VOICES],
            surprise_counter: 1,
        }
    }

    pub fn flash_pad(&mut self, voice: DrumVoice) {
        self.pad_flash[voice.index()] = Some(Instant::now());
    }

    fn is_pad_flashing(&self, voice: DrumVoice) -> bool {
        self.pad_flash[voice.index()]
            .map(|t| t.elapsed() < FLASH_DURATION)
            .unwrap_or(false)
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        drums: &mut DrumPattern,
        active_step: Option<usize>,
        is_playing: bool,
        busy: bool,
    ) -> DrumDrawerAction {
        let mut action = DrumDrawerAction::default();

        // Keep viewing_bar valid if switched back to 1-bar mode
        if drums.bars <= 1 {
            self.viewing_bar = 0;
        }

        // End click-and-drag step painting as soon as mouse button releases
        if !ui.input(|i| i.pointer.primary_down()) {
            self.paint_value = None;
        }

        egui::Frame::new()
            .fill(theme::card_bg())
            .stroke(Stroke::new(1.5_f32, Color32::from_rgb(0xC4, 0xB5, 0xFD)))
            .corner_radius(CornerRadius::same(16))
            .inner_margin(egui::Margin::symmetric(14, 10))
            .show(ui, |ui| {
                // --------------------------------------------------------------
                // Row 1: Controls Strip
                // --------------------------------------------------------------
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;

                    ui.label(
                        RichText::new("Drum Machine")
                            .size(14.5)
                            .strong()
                            .color(Color32::from_rgb(0x5B, 0x21, 0xB6)),
                    );

                    // ON / OFF live loop toggle
                    let on_btn = egui::Button::new(
                        RichText::new(if drums.enabled { "ON" } else { "OFF" })
                            .size(12.0)
                            .strong()
                            .color(if drums.enabled {
                                Color32::WHITE
                            } else {
                                theme::text_secondary()
                            }),
                    )
                    .fill(if drums.enabled {
                        theme::PLAY_GREEN
                    } else {
                        theme::subtle_bg()
                    })
                    .corner_radius(CornerRadius::same(9))
                    .min_size(egui::vec2(46.0, 28.0));
                    if ui
                        .add(on_btn)
                        .on_hover_text("Turn live drum beat ON or OFF during Play & Record")
                        .clicked()
                    {
                        drums.enabled = !drums.enabled;
                        action.pattern_changed = true;
                    }

                    // Quick Play/Stop Beat preview button
                    let preview_btn = egui::Button::new(
                        RichText::new(if is_playing { "■ Stop" } else { "▶ Play Beat" })
                            .size(12.0)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(if is_playing {
                        theme::STOP_SLATE
                    } else {
                        Color32::from_rgb(0x8B, 0x5C, 0xF6)
                    })
                    .corner_radius(CornerRadius::same(9))
                    .min_size(egui::vec2(86.0, 28.0));
                    if ui
                        .add_enabled(!busy, preview_btn)
                        .on_hover_text("Audition your drum beat right away")
                        .clicked()
                    {
                        if !is_playing && !drums.enabled {
                            drums.enabled = true;
                            action.pattern_changed = true;
                        }
                        action.toggle_play = true;
                    }

                    // Preset dropdown
                    egui::ComboBox::from_id_salt("drum_preset_combo")
                        .width(108.0)
                        .selected_text(&self.preset_label)
                        .show_ui(ui, |ui| {
                            for preset in DrumPreset::ALL {
                                if ui
                                    .selectable_label(
                                        self.preset_label == preset.label(),
                                        preset.label(),
                                    )
                                    .clicked()
                                {
                                    drums.apply_preset(preset);
                                    if preset != DrumPreset::Clear {
                                        drums.enabled = true;
                                    }
                                    self.preset_label = preset.label().to_string();
                                    action.pattern_changed = true;
                                    action.status_message = Some(format!(
                                        "Loaded \"{}\" drum groove!",
                                        preset.label()
                                    ));
                                }
                            }
                        });

                    // Surprise Beat! smart randomizer
                    let surprise_btn = egui::Button::new(
                        RichText::new("Surprise Beat!")
                            .size(12.0)
                            .strong()
                            .color(Color32::from_rgb(0x92, 0x40, 0x0E)),
                    )
                    .fill(Color32::from_rgb(0xFE, 0xF3, 0xC7))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(0xFC, 0xD3, 0x4D)))
                    .corner_radius(CornerRadius::same(9))
                    .min_size(egui::vec2(102.0, 28.0));
                    if ui
                        .add(surprise_btn)
                        .on_hover_text("Generate a fresh, grooving beat automatically!")
                        .clicked()
                    {
                        let nanos = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.as_nanos() as u64)
                            .unwrap_or(12345);
                        self.surprise_counter = self.surprise_counter.wrapping_add(1);
                        drums.randomize_smart(nanos ^ self.surprise_counter.wrapping_mul(0x9E37_79B9));
                        drums.enabled = true;
                        self.preset_label = "Surprise!".to_string();
                        action.pattern_changed = true;
                        action.status_message = Some("Created a fresh Surprise Beat!".into());
                    }

                    // Kit Flavor pills: Rock | 808 | Warm
                    egui::Frame::new()
                        .fill(theme::subtle_bg())
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(egui::Margin::symmetric(3, 2))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                for kit in DrumKit::ALL {
                                    let active = drums.kit == kit;
                                    let btn = egui::Button::new(
                                        RichText::new(kit.label())
                                            .size(11.5)
                                            .strong()
                                            .color(if active {
                                                Color32::WHITE
                                            } else {
                                                theme::text_secondary()
                                            }),
                                    )
                                    .fill(if active {
                                        theme::SKY_BLUE
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .corner_radius(CornerRadius::same(7))
                                    .min_size(egui::vec2(42.0, 24.0));
                                    if ui.add(btn).clicked() && !active {
                                        drums.kit = kit;
                                        action.pattern_changed = true;
                                        action.status_message =
                                            Some(format!("Switched to {} drum kit!", kit.label()));
                                    }
                                }
                            });
                        });

                    // 1 Bar / 2 Bars length toggle
                    egui::Frame::new()
                        .fill(theme::subtle_bg())
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(egui::Margin::symmetric(3, 2))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                for bars in [1u8, 2u8] {
                                    let active = drums.bars == bars;
                                    let label = if bars == 1 { "1 Bar" } else { "2 Bars" };
                                    let btn = egui::Button::new(
                                        RichText::new(label)
                                            .size(11.5)
                                            .strong()
                                            .color(if active {
                                                Color32::WHITE
                                            } else {
                                                theme::text_secondary()
                                            }),
                                    )
                                    .fill(if active {
                                        Color32::from_rgb(0x8B, 0x5C, 0xF6)
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .corner_radius(CornerRadius::same(7))
                                    .min_size(egui::vec2(46.0, 24.0));
                                    if ui.add(btn).clicked() && !active {
                                        drums.set_bars(bars);
                                        if bars == 1 {
                                            self.viewing_bar = 0;
                                        }
                                        action.pattern_changed = true;
                                    }
                                }
                            });
                        });

                    // Bar 1 / Bar 2 page tabs when in 2-bar mode
                    if drums.bars >= 2 {
                        let playing_bar = active_step.map(|s| if s >= 16 { 1u8 } else { 0u8 });
                        for b in [0u8, 1u8] {
                            let viewing = self.viewing_bar == b;
                            let is_now = playing_bar == Some(b);
                            let label = if is_now {
                                format!("● Bar {}", b + 1)
                            } else {
                                format!("Bar {}", b + 1)
                            };
                            let btn = egui::Button::new(
                                RichText::new(label)
                                    .size(11.5)
                                    .strong()
                                    .color(if viewing {
                                        Color32::from_rgb(0x5B, 0x21, 0xB6)
                                    } else {
                                        theme::text_muted()
                                    }),
                            )
                            .fill(if viewing {
                                Color32::from_rgb(0xED, 0xE9, 0xFE)
                            } else {
                                theme::card_bg()
                            })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if viewing {
                                    Color32::from_rgb(0x8B, 0x5C, 0xF6)
                                } else {
                                    theme::border_color()
                                },
                            ))
                            .corner_radius(CornerRadius::same(8))
                            .min_size(egui::vec2(54.0, 26.0));
                            if ui.add(btn).clicked() {
                                self.viewing_bar = b;
                            }
                        }
                    }

                    // Drum Volume slider
                    let prev_vol = drums.volume;
                    ui.label(
                        RichText::new("Vol")
                            .size(11.5)
                            .strong()
                            .color(theme::text_muted()),
                    );
                    ui.spacing_mut().slider_width = 74.0;
                    ui.add(egui::Slider::new(&mut drums.volume, 0.0..=1.2).show_value(false))
                        .on_hover_text(format!(
                            "Drum Volume: {}%",
                            (drums.volume * 100.0).round() as i32
                        ));
                    if (drums.volume - prev_vol).abs() > 1e-4 {
                        action.pattern_changed = true;
                    }

                    // Right side: Put on Timeline (bars picker + button) + Hide button
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let hide_btn = egui::Button::new(
                            RichText::new("Hide")
                                .size(11.5)
                                .strong()
                                .color(theme::text_muted()),
                        )
                        .fill(theme::subtle_bg())
                        .corner_radius(CornerRadius::same(8))
                        .min_size(egui::vec2(44.0, 26.0));
                        if ui.add(hide_btn).clicked() {
                            action.close_requested = true;
                        }

                        let put_btn = egui::Button::new(
                            RichText::new("Put on Timeline")
                                .size(11.5)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(Color32::from_rgb(0x7C, 0x3A, 0xED))
                        .corner_radius(CornerRadius::same(8))
                        .min_size(egui::vec2(106.0, 26.0));
                        if ui
                            .add_enabled(!busy, put_btn)
                            .on_hover_text(
                                "Render this beat as a stereo track lane you can move and crop!",
                            )
                            .clicked()
                        {
                            action.bounce_bars = Some(self.bounce_bars);
                        }

                        egui::ComboBox::from_id_salt("drum_bounce_bars_combo")
                            .width(66.0)
                            .selected_text(format!("{} bars", self.bounce_bars))
                            .show_ui(ui, |ui| {
                                for n in [4u8, 8, 16, 32] {
                                    ui.selectable_value(
                                        &mut self.bounce_bars,
                                        n,
                                        format!("{n} bars"),
                                    );
                                }
                            });
                    });
                });

                ui.add_space(8.0);

                // --------------------------------------------------------------
                // Row 2: 6 x 16 Playable Tap Pads + Step Sequencer Grid
                // --------------------------------------------------------------
                let step_offset = (self.viewing_bar as usize) * 16;
                let tap_col_w = 112.0_f32;
                let beat_gap = 10.0_f32;
                let step_gap = 4.0_f32;
                let total_grid_w = (ui.available_width() - tap_col_w - 10.0).max(360.0);
                // 16 steps have 12 intra-beat gaps + 3 inter-beat gaps
                let pad_w = ((total_grid_w - 12.0 * step_gap - 3.0 * beat_gap) / 16.0).max(16.0);

                let step_x_offset = |local_step: usize| -> f32 {
                    let beat_idx = local_step / 4;
                    local_step as f32 * (pad_w + step_gap) + beat_idx as f32 * (beat_gap - step_gap)
                };

                // Beat & subdivision header row ("1 e & a | 2 e & a | 3 e & a | 4 e & a")
                let sub_labels = ["e", "&", "a"];
                let (hdr_rect, _) = ui.allocate_exact_size(
                    egui::vec2(tap_col_w + 10.0 + total_grid_w, 18.0),
                    egui::Sense::hover(),
                );
                let hdr_painter = ui.painter_at(hdr_rect);
                hdr_painter.text(
                    Pos2::new(hdr_rect.left() + 4.0, hdr_rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    "Tap Pads (Keys 1-6)",
                    FontId::proportional(11.0),
                    theme::text_muted(),
                );

                let grid_left = hdr_rect.left() + tap_col_w + 10.0;
                for local in 0..16usize {
                    let global = step_offset + local;
                    let is_now = active_step == Some(global);
                    let x = grid_left + step_x_offset(local);
                    let cell = Rect::from_min_size(
                        Pos2::new(x, hdr_rect.top()),
                        egui::vec2(pad_w, hdr_rect.height()),
                    );
                    if is_now {
                        hdr_painter.rect_filled(cell, CornerRadius::same(5), theme::AMBER);
                    }
                    let label = if local % 4 == 0 {
                        format!("{}", (local / 4) + 1)
                    } else {
                        sub_labels[(local % 4) - 1].to_string()
                    };
                    let col = if is_now {
                        Color32::WHITE
                    } else if local % 4 == 0 {
                        theme::text_primary()
                    } else {
                        theme::text_muted()
                    };
                    hdr_painter.text(
                        cell.center(),
                        egui::Align2::CENTER_CENTER,
                        label,
                        FontId::proportional(if local % 4 == 0 { 12.0 } else { 10.5 }),
                        col,
                    );
                }

                ui.add_space(3.0);

                // 6 Voice Rows
                let row_h = 26.0_f32;
                for voice in DrumVoice::ALL {
                    let v_idx = voice.index();
                    let accent = voice.accent_color();
                    let soft = voice.soft_color();
                    let flashing = self.is_pad_flashing(voice)
                        || active_step
                            .map(|s| drums.enabled && drums.steps[v_idx][s])
                            .unwrap_or(false);

                    let (row_rect, _) = ui.allocate_exact_size(
                        egui::vec2(tap_col_w + 10.0 + total_grid_w, row_h),
                        egui::Sense::hover(),
                    );
                    let painter = ui.painter_at(row_rect);

                    // Left Playable Tap Pad Button
                    let tap_rect = Rect::from_min_size(row_rect.min, egui::vec2(tap_col_w, row_h));
                    let tap_resp = ui
                        .interact(
                            tap_rect,
                            ui.id().with(("drum_tap_pad", v_idx)),
                            egui::Sense::click(),
                        )
                        .on_hover_text(format!(
                            "Click or press '{}' to play {}",
                            voice.key_hint(),
                            voice.label()
                        ));

                    let tap_fill = if flashing || tap_resp.is_pointer_button_down_on() {
                        accent
                    } else if tap_resp.hovered() {
                        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 65)
                    } else {
                        soft
                    };
                    let tap_text_col = if flashing || tap_resp.is_pointer_button_down_on() {
                        Color32::WHITE
                    } else {
                        theme::text_primary()
                    };

                    painter.rect_filled(tap_rect, CornerRadius::same(8), tap_fill);
                    painter.rect_stroke(
                        tap_rect,
                        CornerRadius::same(8),
                        Stroke::new(1.2_f32, accent),
                        StrokeKind::Inside,
                    );

                    // Small key-number pill inside tap pad
                    let key_rect = Rect::from_min_size(
                        Pos2::new(tap_rect.left() + 5.0, tap_rect.center().y - 8.5),
                        egui::vec2(17.0, 17.0),
                    );
                    painter.rect_filled(
                        key_rect,
                        CornerRadius::same(5),
                        if flashing {
                            Color32::from_rgba_unmultiplied(255, 255, 255, 70)
                        } else {
                            Color32::WHITE
                        },
                    );
                    painter.text(
                        key_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        voice.key_hint(),
                        FontId::proportional(11.0),
                        if flashing { Color32::WHITE } else { accent },
                    );

                    painter.text(
                        Pos2::new(key_rect.right() + 7.0, tap_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        voice.label(),
                        FontId::proportional(12.0),
                        tap_text_col,
                    );

                    if tap_resp.clicked() {
                        self.flash_pad(voice);
                        action.triggered_pad = Some(voice);
                    }

                    // 16 Step Pads with click-and-drag painting!
                    let row_grid_left = row_rect.left() + tap_col_w + 10.0;
                    for local in 0..16usize {
                        let global = step_offset + local;
                        let is_on = drums.steps[v_idx][global];
                        let is_now = active_step == Some(global);
                        let beat_even = (local / 4) % 2 == 0;

                        let x = row_grid_left + step_x_offset(local);
                        let pad_rect = Rect::from_min_size(
                            Pos2::new(x, row_rect.top()),
                            egui::vec2(pad_w, row_h),
                        );

                        let pad_resp = ui.interact(
                            pad_rect,
                            ui.id().with(("drum_step", v_idx, global)),
                            egui::Sense::click_and_drag(),
                        );

                        // Handle click toggle (respecting popups via hovered()) AND smooth swipe painting!
                        let pointer_over = ui
                            .input(|i| i.pointer.interact_pos())
                            .map(|p| pad_rect.contains(p))
                            .unwrap_or(false);
                        let primary_pressed = ui.input(|i| i.pointer.primary_pressed());
                        let primary_down = ui.input(|i| i.pointer.primary_down());

                        if pad_resp.hovered() && primary_pressed {
                            let next_val = !is_on;
                            self.paint_value = Some(next_val);
                            drums.set_step(voice, global, next_val);
                            if next_val {
                                if !drums.enabled {
                                    drums.enabled = true;
                                }
                                self.flash_pad(voice);
                                action.triggered_pad = Some(voice);
                            }
                            self.preset_label = "Custom".to_string();
                            action.pattern_changed = true;
                        } else if pointer_over && primary_down {
                            if let Some(paint) = self.paint_value {
                                if drums.steps[v_idx][global] != paint {
                                    drums.set_step(voice, global, paint);
                                    if paint && !drums.enabled {
                                        drums.enabled = true;
                                    }
                                    self.preset_label = "Custom".to_string();
                                    action.pattern_changed = true;
                                }
                            }
                        }

                        let now_on = drums.steps[v_idx][global];
                        let fill = if now_on {
                            if is_now {
                                Color32::from_rgb(0xFD, 0xE0, 0x47)
                            } else {
                                accent
                            }
                        } else if is_now {
                            theme::adaptive(
                                Color32::from_rgb(0xFE, 0xF3, 0xC7),
                                Color32::from_rgb(0x45, 0x32, 0x0A),
                            )
                        } else if pad_resp.hovered() {
                            theme::track_soft_bg(accent, soft)
                        } else if beat_even {
                            theme::adaptive(
                                Color32::from_rgb(0xF8, 0xFA, 0xFC),
                                Color32::from_rgb(0x16, 0x20, 0x33),
                            )
                        } else {
                            theme::subtle_bg()
                        };

                        let stroke = if is_now {
                            Stroke::new(2.0_f32, theme::AMBER)
                        } else if now_on {
                            Stroke::new(1.0_f32, accent)
                        } else {
                            Stroke::new(1.0_f32, theme::light_border())
                        };

                        painter.rect_filled(pad_rect, CornerRadius::same(6), fill);
                        painter.rect_stroke(
                            pad_rect,
                            CornerRadius::same(6),
                            stroke,
                            StrokeKind::Inside,
                        );

                        if now_on {
                            painter.circle_filled(
                                pad_rect.center(),
                                if is_now { 4.2 } else { 3.2 },
                                if is_now {
                                    theme::text_primary()
                                } else {
                                    Color32::from_rgba_unmultiplied(255, 255, 255, 215)
                                },
                            );
                        }
                    }

                    ui.add_space(3.0);
                }
            });

        action
    }
}
