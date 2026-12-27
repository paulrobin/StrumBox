use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, StrokeKind};

use crate::audio::calibrate::CALIB_TOTAL_FRAMES;
use crate::project::{palette_color, SECTION_PRESETS};

use super::workers::PendingAction;
use super::{theme, StrumBoxApp};

impl StrumBoxApp {
    pub(super) fn show_sync_offset_window(&mut self, ctx: &egui::Context) {
        if !self.show_sync_window {
            return;
        }
        let mut open = self.show_sync_window;
        let can_calibrate = !self.audio.is_recording()
            && !self.audio.is_counting_in()
            && !self.is_worker_busy()
            && !self.calibrating
            && !self.audio.is_input_muted()
            && !self.audio.is_output_muted();

        egui::Window::new("Overdub Sync Offset")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(370.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Because your Focusrite input and PC speakers run separately over WASAPI, StrumBox nudges each new take earlier by this amount so your guitar lines up tightly with earlier tracks.",
                    )
                    .size(12.5)
                    .color(theme::text_secondary()),
                );
                ui.add_space(10.0);

                // 3-Second Auto-Sync Calibration Wizard Card
                egui::Frame::new()
                    .fill(theme::subtle_bg())
                    .stroke(Stroke::new(1.0_f32, theme::border_color()))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("Auto-Sync Calibration Wizard (3 sec)")
                                .size(13.0)
                                .strong()
                                .color(theme::text_primary()),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "Turn your speakers up a little (or hold headphones near your guitar pickup / mic), stay quiet, and click Start — StrumBox will play 3 test clicks and measure the exact delay automatically.",
                            )
                            .size(11.5)
                            .color(theme::text_muted()),
                        );
                        ui.add_space(8.0);

                        if self.calibrating {
                            let prog = (self.calib_samples.len() as f32
                                / CALIB_TOTAL_FRAMES as f32)
                                .clamp(0.0, 1.0);
                            ui.add(
                                egui::ProgressBar::new(prog)
                                    .text("Listening for 3 test clicks... stay quiet!")
                                    .animate(true),
                            );
                            ui.add_space(4.0);
                            if ui.button("Cancel").clicked() {
                                self.stop_all();
                                self.calib_feedback =
                                    Some((false, "Calibration cancelled.".into()));
                            }
                        } else {
                            let cal_btn = egui::Button::new(
                                RichText::new("Start 3-Second Auto-Calibrate")
                                    .size(12.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(theme::PLAY_GREEN)
                            .corner_radius(CornerRadius::same(9))
                            .min_size(egui::vec2(210.0, 30.0));
                            if ui
                                .add_enabled(can_calibrate, cal_btn)
                                .on_hover_text(
                                    "Unmute both Guitar Input and Speakers before calibrating",
                                )
                                .clicked()
                            {
                                self.calib_samples.clear();
                                self.calib_feedback = None;
                                match self.audio.start_calibration() {
                                    Ok(()) => {
                                        self.calibrating = true;
                                    }
                                    Err(e) => {
                                        self.calib_feedback = Some((false, e));
                                    }
                                }
                            }
                        }

                        if let Some((ok, msg)) = &self.calib_feedback {
                            ui.add_space(6.0);
                            let (bg, fg) = if *ok {
                                (
                                    theme::adaptive(
                                        Color32::from_rgb(0xD1, 0xFA, 0xE5),
                                        Color32::from_rgb(0x06, 0x4E, 0x3B),
                                    ),
                                    theme::adaptive(
                                        Color32::from_rgb(0x04, 0x78, 0x57),
                                        Color32::from_rgb(0x6E, 0xE7, 0xB7),
                                    ),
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
                                )
                            };
                            egui::Frame::new()
                                .fill(bg)
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(egui::Margin::symmetric(8, 5))
                                .show(ui, |ui| {
                                    ui.label(RichText::new(msg).size(11.5).strong().color(fg));
                                });
                        }
                    });

                ui.add_space(10.0);

                let prev_sync = self.project.sync_offset_ms;
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Manual nudge:")
                            .size(13.0)
                            .strong()
                            .color(theme::text_primary()),
                    );
                    ui.add(
                        egui::Slider::new(&mut self.project.sync_offset_ms, 0..=150)
                            .suffix(" ms"),
                    );
                });
                if self.project.sync_offset_ms != prev_sync {
                    self.project.dirty = true;
                }

                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Tip: If Track 2 sounds slightly late compared to Track 1 or the click, turn this up (e.g. 45-65 ms). If it sounds early, turn it down.",
                    )
                    .size(11.5)
                    .color(theme::text_muted()),
                );

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Reset to 35 ms").clicked() {
                        self.project.sync_offset_ms = 35;
                        self.project.dirty = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Done").clicked() {
                            self.show_sync_window = false;
                        }
                    });
                });
            });
        if !open {
            if self.calibrating {
                self.stop_all();
            }
            self.show_sync_window = false;
        }
    }

    pub(super) fn show_section_marker_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut bar) = self.marker_dialog_bar else {
            return;
        };
        let mut open = true;
        let mut chosen: Option<(usize, String, usize)> = None;

        egui::Window::new("Add Song Section Marker")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, -20.0))
            .default_width(340.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Place at:")
                            .size(13.0)
                            .strong()
                            .color(theme::text_primary()),
                    );
                    ui.add(
                        egui::DragValue::new(&mut bar)
                            .range(1..=128)
                            .speed(0.1)
                            .prefix("Bar "),
                    );
                });
                self.marker_dialog_bar = Some(bar);

                ui.add_space(8.0);
                ui.label(
                    RichText::new("Quick presets:")
                        .size(12.0)
                        .color(theme::text_muted()),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for &(label, col_idx) in &SECTION_PRESETS {
                        let col = palette_color(col_idx);
                        let btn = egui::Button::new(
                            RichText::new(label)
                                .size(12.5)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(col.accent)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(egui::vec2(68.0, 28.0));
                        if ui.add(btn).clicked() {
                            chosen = Some((bar, label.to_string(), col_idx));
                        }
                    }
                });

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Or custom:")
                            .size(12.0)
                            .color(theme::text_muted()),
                    );
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.marker_custom_label)
                            .desired_width(140.0)
                            .hint_text("e.g. Breakdown"),
                    );
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let custom_trimmed = self.marker_custom_label.trim().to_string();
                    if (ui
                        .add_enabled(
                            !custom_trimmed.is_empty(),
                            egui::Button::new(
                                RichText::new("Add")
                                    .size(12.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(theme::SKY_BLUE)
                            .corner_radius(CornerRadius::same(7)),
                        )
                        .clicked()
                        || enter)
                        && !custom_trimmed.is_empty()
                    {
                        chosen = Some((bar, custom_trimmed, self.project.sections.len()));
                    }
                });
            });

        if let Some((b, label, col_idx)) = chosen {
            let msg = self.project.add_section_marker(b, label, col_idx);
            self.status_notice = Some(msg);
            self.marker_custom_label.clear();
            self.marker_dialog_bar = None;
        } else if !open {
            self.marker_dialog_bar = None;
        }
    }

    pub(super) fn show_unsaved_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(action) = self.pending_confirm else {
            return;
        };

        let prompt = match action {
            PendingAction::NewSong => {
                "You have unsaved recordings! Want to save your song before starting a new one?"
            }
            PendingAction::OpenSong => {
                "You have unsaved recordings! Want to save this song before opening another one?"
            }
        };

        let mut choice: Option<&str> = None;

        egui::Window::new("Save Your Song First?")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .default_width(360.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(prompt)
                        .size(13.5)
                        .color(theme::text_primary()),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Save First")
                                    .size(13.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(theme::PLAY_GREEN)
                            .corner_radius(CornerRadius::same(10))
                            .min_size(egui::vec2(96.0, 34.0)),
                        )
                        .clicked()
                    {
                        choice = Some("save");
                    }

                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Don't Save")
                                    .size(13.0)
                                    .strong()
                                    .color(theme::clip_text()),
                            )
                            .fill(theme::clip_bg())
                            .corner_radius(CornerRadius::same(10))
                            .min_size(egui::vec2(96.0, 34.0)),
                        )
                        .clicked()
                    {
                        choice = Some("discard");
                    }

                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Cancel")
                                    .size(13.0)
                                    .strong()
                                    .color(theme::text_secondary()),
                            )
                            .fill(theme::subtle_bg())
                            .corner_radius(CornerRadius::same(10))
                            .min_size(egui::vec2(80.0, 34.0)),
                        )
                        .clicked()
                    {
                        choice = Some("cancel");
                    }
                });
            });

        match choice {
            Some("save") => {
                self.pending_confirm = None;
                self.save_song(false, Some(action));
            }
            Some("discard") => {
                self.pending_confirm = None;
                match action {
                    PendingAction::NewSong => self.execute_new_song(),
                    PendingAction::OpenSong => self.open_song_dialog(),
                }
            }
            Some("cancel") => {
                self.pending_confirm = None;
            }
            _ => {}
        }
    }

    pub(super) fn show_countin_overlay(&mut self, ctx: &egui::Context) {
        let Some(beat) = self.audio.countin_beat() else {
            return;
        };

        let mut cancel_clicked = false;

        let screen = ctx.screen_rect();
        let scrim_painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("countin_scrim"),
        ));
        scrim_painter.rect_filled(
            screen,
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(0x0F, 0x17, 0x2A, 95),
        );

        egui::Area::new(egui::Id::new("countin_overlay_card"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 20.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(theme::card_bg())
                    .stroke(Stroke::new(4.0_f32, theme::AMBER))
                    .corner_radius(CornerRadius::same(24))
                    .inner_margin(egui::Margin::symmetric(44, 26))
                    .show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("GET READY TO PLAY!")
                                    .size(14.0)
                                    .strong()
                                    .color(Color32::from_rgb(0xB4, 0x53, 0x09)),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!("{beat}"))
                                    .size(76.0)
                                    .strong()
                                    .color(theme::RECORD_RED),
                            );
                            ui.add_space(6.0);

                            let (dots_rect, _) = ui.allocate_exact_size(
                                egui::vec2(100.0, 18.0),
                                egui::Sense::hover(),
                            );
                            let p = ui.painter();
                            for i in 1..=4u8 {
                                let cx = dots_rect.left() + 14.0 + (i - 1) as f32 * 24.0;
                                let col = if i <= beat {
                                    theme::AMBER
                                } else {
                                    theme::light_border()
                                };
                                p.circle_filled(egui::pos2(cx, dots_rect.center().y), 7.0, col);
                            }

                            ui.add_space(12.0);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Cancel")
                                            .size(12.5)
                                            .strong()
                                            .color(theme::text_secondary()),
                                    )
                                    .fill(theme::subtle_bg())
                                    .corner_radius(CornerRadius::same(10))
                                    .min_size(egui::vec2(88.0, 30.0)),
                                )
                                .clicked()
                            {
                                cancel_clicked = true;
                            }
                        });
                    });
            });

        if cancel_clicked {
            self.stop_all();
        }
        let _ = StrokeKind::Inside;
    }


}
