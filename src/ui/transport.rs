use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke};

use crate::audio::metronome::Metronome;

use super::{theme, StrumBoxApp};

impl StrumBoxApp {
    pub(super) fn show_transport_bar(&mut self, ui: &mut egui::Ui) {
        let is_recording = self.audio.is_recording();
        let is_counting_in = self.audio.is_counting_in();
        let busy_recording = is_recording || is_counting_in;
        let busy = busy_recording || self.is_worker_busy();
        let is_playing = self.audio.is_playing();
        let display_frames = self.current_playhead();

        egui::Frame::new()
            .fill(theme::transport_bg())
            .stroke(Stroke::new(1.0_f32, theme::border_color()))
            .corner_radius(CornerRadius::same(16))
            .outer_margin(egui::Margin {
                left: 18,
                right: 18,
                top: 8,
                bottom: 0,
            })
            .inner_margin(egui::Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    // Rewind
                    let rewind_btn = egui::Button::new(
                        RichText::new("|<<")
                            .size(14.5)
                            .strong()
                            .color(theme::text_primary()),
                    )
                    .fill(theme::subtle_bg())
                    .corner_radius(CornerRadius::same(14))
                    .min_size(egui::vec2(44.0, 40.0));
                    if ui
                        .add_enabled(!busy, rewind_btn)
                        .on_hover_text("Rewind to Bar 1 (Up Arrow)")
                        .clicked()
                    {
                        self.audio.seek_playback(0);
                    }

                    // Giant Green Play button
                    let play_label = if is_playing { "Playing" } else { "Play" };
                    let play_btn = egui::Button::new(
                        RichText::new(play_label)
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(if is_playing {
                        Color32::from_rgb(0x05, 0x96, 0x69)
                    } else {
                        theme::PLAY_GREEN
                    })
                    .corner_radius(CornerRadius::same(14))
                    .min_size(egui::vec2(82.0, 40.0));
                    if ui
                        .add_enabled(!busy, play_btn)
                        .on_hover_text("Play all audible tracks (Space)")
                        .clicked()
                    {
                        if is_playing {
                            self.stop_all();
                        } else {
                            self.start_playback();
                        }
                    }

                    // Giant Red Record button
                    let rec_label = if is_counting_in {
                        "● Count-In"
                    } else if is_recording {
                        "● Recording"
                    } else {
                        "● Record"
                    };
                    let rec_btn = egui::Button::new(
                        RichText::new(rec_label)
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(if busy_recording {
                        Color32::from_rgb(0xB9, 0x1C, 0x1C)
                    } else {
                        theme::RECORD_RED
                    })
                    .corner_radius(CornerRadius::same(14))
                    .min_size(egui::vec2(104.0, 40.0));
                    if ui
                        .add_enabled(!self.is_worker_busy(), rec_btn)
                        .on_hover_text("Record on the highlighted guitar lane")
                        .clicked()
                    {
                        if busy_recording {
                            self.stop_all();
                        } else {
                            self.start_recording();
                        }
                    }

                    // Stop button
                    let stop_btn = egui::Button::new(
                        RichText::new("■ Stop")
                            .size(13.5)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(theme::STOP_SLATE)
                    .corner_radius(CornerRadius::same(14))
                    .min_size(egui::vec2(70.0, 40.0));
                    if ui.add(stop_btn).clicked() {
                        self.stop_all();
                    }

                    // Undo button
                    let can_undo = self.project.can_undo() && !busy;
                    let undo_tip = self
                        .project
                        .next_undo_label()
                        .map(|d| format!("Undo {d} (Ctrl+Z)"))
                        .unwrap_or_else(|| "Nothing to undo yet".into());
                    let undo_btn = egui::Button::new(
                        RichText::new("Undo")
                            .size(12.5)
                            .strong()
                            .color(if can_undo {
                                theme::text_primary()
                            } else {
                                theme::text_muted()
                            }),
                    )
                    .fill(theme::subtle_bg())
                    .corner_radius(CornerRadius::same(14))
                    .min_size(egui::vec2(54.0, 40.0));
                    if ui
                        .add_enabled(can_undo, undo_btn)
                        .on_hover_text(undo_tip)
                        .clicked()
                    {
                        self.trigger_undo();
                    }

                    // Digital Playful Readout + Beat Pulse Dot
                    egui::Frame::new()
                        .fill(theme::READOUT_BG)
                        .corner_radius(CornerRadius::same(14))
                        .inner_margin(egui::Margin::symmetric(11, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(Self::format_time(display_frames))
                                        .size(14.0)
                                        .monospace()
                                        .strong()
                                        .color(theme::READOUT_CYAN),
                                );
                                ui.label(
                                    RichText::new("•")
                                        .size(14.0)
                                        .color(theme::text_muted()),
                                );
                                ui.label(
                                    RichText::new(self.format_bar_beat(display_frames))
                                        .size(14.0)
                                        .monospace()
                                        .strong()
                                        .color(theme::READOUT_YELLOW),
                                );

                                let (dot_rect, _) = ui.allocate_exact_size(
                                    egui::vec2(12.0, 12.0),
                                    egui::Sense::hover(),
                                );
                                let metro_active = if is_playing {
                                    self.playback_metro_on
                                } else {
                                    self.project.click_enabled
                                };
                                let dot_color = if let Some(b) = self.audio.countin_beat() {
                                    if b == 1 {
                                        theme::READOUT_YELLOW
                                    } else {
                                        theme::AMBER
                                    }
                                } else if (is_playing || is_recording) && metro_active {
                                    let fpb = Metronome::frames_per_beat(self.project.bpm);
                                    let beat_frac = (display_frames as f64 % fpb) / fpb;
                                    let beat_num = Metronome::beat_in_bar(
                                        display_frames as f64,
                                        self.project.bpm,
                                    );
                                    if beat_frac < 0.25 {
                                        if beat_num == 1 {
                                            theme::READOUT_YELLOW
                                        } else {
                                            theme::PLAY_GREEN
                                        }
                                    } else {
                                        Color32::from_rgb(0x33, 0x41, 0x55)
                                    }
                                } else {
                                    Color32::from_rgb(0x33, 0x41, 0x55)
                                };
                                ui.painter()
                                    .circle_filled(dot_rect.center(), 5.0, dot_color);
                            });
                        });

                    // Metronome ON/OFF (auto-OFF when Play starts; user can toggle back ON live)
                    let metro_on = if is_playing {
                        self.playback_metro_on
                    } else {
                        self.project.click_enabled
                    };
                    let metro_btn = egui::Button::new(
                        RichText::new(if metro_on { "Metro: ON" } else { "Metro: OFF" })
                            .size(12.0)
                            .strong()
                            .color(if metro_on {
                                Color32::from_rgb(0xB4, 0x53, 0x09)
                            } else {
                                theme::text_muted()
                            }),
                    )
                    .fill(if metro_on {
                        Color32::from_rgb(0xFE, 0xF3, 0xC7)
                    } else {
                        theme::card_bg()
                    })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if metro_on {
                            Color32::from_rgb(0xFC, 0xD3, 0x4D)
                        } else {
                            theme::border_color()
                        },
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(egui::vec2(78.0, 32.0));
                    if ui
                        .add(metro_btn)
                        .on_hover_text(
                            "Toggle metronome (auto-off during Playback — click to turn back on)",
                        )
                        .clicked()
                    {
                        if is_playing {
                            self.playback_metro_on = !self.playback_metro_on;
                            self.audio
                                .set_metronome(self.playback_metro_on, self.project.bpm);
                        } else {
                            self.project.click_enabled = !self.project.click_enabled;
                            self.project.dirty = true;
                            self.sync_metronome_to_audio();
                        }
                    }

                    // BPM Stepper
                    let mut bpm_changed = false;
                    egui::Frame::new()
                        .fill(theme::card_bg())
                        .stroke(Stroke::new(1.0_f32, theme::border_color()))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(egui::Margin::symmetric(3, 2))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                if ui
                                    .add(
                                        egui::Button::new(RichText::new("-").size(13.5).strong())
                                            .fill(theme::subtle_bg())
                                            .corner_radius(CornerRadius::same(7))
                                            .min_size(egui::vec2(22.0, 26.0)),
                                    )
                                    .on_hover_text("Slower (-5 BPM)")
                                    .clicked()
                                {
                                    self.project.bpm = self.project.bpm.saturating_sub(5).max(60);
                                    bpm_changed = true;
                                }

                                let prev_bpm = self.project.bpm;
                                ui.add(
                                    egui::DragValue::new(&mut self.project.bpm)
                                        .range(60..=180)
                                        .speed(0.4)
                                        .suffix(" BPM"),
                                )
                                .on_hover_text("Drag or click to change tempo (60-180 BPM)");
                                if self.project.bpm != prev_bpm {
                                    bpm_changed = true;
                                }

                                if ui
                                    .add(
                                        egui::Button::new(RichText::new("+").size(13.5).strong())
                                            .fill(theme::subtle_bg())
                                            .corner_radius(CornerRadius::same(7))
                                            .min_size(egui::vec2(22.0, 26.0)),
                                    )
                                    .on_hover_text("Faster (+5 BPM)")
                                    .clicked()
                                {
                                    self.project.bpm = (self.project.bpm + 5).min(180);
                                    bpm_changed = true;
                                }
                            });
                        });
                    if bpm_changed {
                        self.project.dirty = true;
                        self.sync_metronome_to_audio();
                    }

                    // Count-In Toggle
                    let ci_on = self.project.count_in_enabled;
                    let ci_btn = egui::Button::new(
                        RichText::new(if ci_on { "Count-In" } else { "No Count" })
                            .size(12.0)
                            .strong()
                            .color(if ci_on {
                                theme::adaptive(
                                    Color32::from_rgb(0x6D, 0x28, 0xD9),
                                    Color32::from_rgb(0xC4, 0xB5, 0xFD),
                                )
                            } else {
                                theme::text_muted()
                            }),
                    )
                    .fill(if ci_on {
                        theme::adaptive(
                            Color32::from_rgb(0xED, 0xE9, 0xFE),
                            Color32::from_rgb(0x2E, 0x10, 0x65),
                        )
                    } else {
                        theme::card_bg()
                    })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if ci_on {
                            theme::adaptive(
                                Color32::from_rgb(0xC4, 0xB5, 0xFD),
                                Color32::from_rgb(0x6D, 0x28, 0xD9),
                            )
                        } else {
                            theme::border_color()
                        },
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(egui::vec2(74.0, 32.0));
                    if ui
                        .add(ci_btn)
                        .on_hover_text("Plays 4 beats (1 - 2 - 3 - 4!) before recording starts")
                        .clicked()
                    {
                        self.project.count_in_enabled = !self.project.count_in_enabled;
                        self.project.dirty = true;
                    }

                    // A-B Loop Section Toggle + Bar Range Steppers!
                    let loop_on = self.project.loop_enabled;
                    let mut loop_changed = false;
                    let loop_btn = egui::Button::new(
                        RichText::new(if loop_on { "Loop: ON" } else { "Loop" })
                            .size(12.0)
                            .strong()
                            .color(if loop_on {
                                Color32::WHITE
                            } else {
                                theme::adaptive(
                                    Color32::from_rgb(0x04, 0x78, 0x57),
                                    Color32::from_rgb(0x6E, 0xE7, 0xB7),
                                )
                            }),
                    )
                    .fill(if loop_on {
                        theme::PLAY_GREEN
                    } else {
                        theme::adaptive(
                            Color32::from_rgb(0xEC, 0xFD, 0xF5),
                            Color32::from_rgb(0x06, 0x4E, 0x3B),
                        )
                    })
                    .stroke(Stroke::new(
                        1.0_f32,
                        theme::adaptive(
                            Color32::from_rgb(0x6E, 0xE7, 0xB7),
                            Color32::from_rgb(0x04, 0x78, 0x57),
                        ),
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(egui::vec2(68.0, 32.0));
                    if ui
                        .add(loop_btn)
                        .on_hover_text("Loop a section of bars endlessly to practice solos or jam!")
                        .clicked()
                    {
                        self.project.loop_enabled = !self.project.loop_enabled;
                        loop_changed = true;
                    }

                    if self.project.loop_enabled {
                        egui::Frame::new()
                            .fill(theme::adaptive(
                                Color32::from_rgb(0xEC, 0xFD, 0xF5),
                                Color32::from_rgb(0x06, 0x4E, 0x3B),
                            ))
                            .stroke(Stroke::new(
                                1.0_f32,
                                theme::adaptive(
                                    Color32::from_rgb(0x6E, 0xE7, 0xB7),
                                    Color32::from_rgb(0x04, 0x78, 0x57),
                                ),
                            ))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(egui::Margin::symmetric(6, 3))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    let prev_s = self.project.loop_start_bar;
                                    let prev_e = self.project.loop_end_bar;
                                    ui.add(
                                        egui::DragValue::new(&mut self.project.loop_start_bar)
                                            .range(1..=64)
                                            .speed(0.1)
                                            .prefix("Bar "),
                                    )
                                    .on_hover_text("Loop start bar");
                                    ui.label(
                                        RichText::new("to").size(11.5).color(theme::adaptive(
                                            Color32::from_rgb(0x04, 0x78, 0x57),
                                            Color32::from_rgb(0x6E, 0xE7, 0xB7),
                                        )),
                                    );
                                    ui.add(
                                        egui::DragValue::new(&mut self.project.loop_end_bar)
                                            .range(2..=65)
                                            .speed(0.1)
                                            .prefix("Bar "),
                                    )
                                    .on_hover_text("Loop end bar (exclusive)");

                                    if self.project.loop_start_bar >= self.project.loop_end_bar {
                                        if self.project.loop_start_bar != prev_s {
                                            self.project.loop_end_bar =
                                                self.project.loop_start_bar + 1;
                                        } else {
                                            self.project.loop_start_bar =
                                                self.project.loop_end_bar.saturating_sub(1).max(1);
                                        }
                                    }
                                    if self.project.loop_start_bar != prev_s
                                        || self.project.loop_end_bar != prev_e
                                    {
                                        loop_changed = true;
                                    }
                                });
                            });
                    }
                    if loop_changed {
                        self.project.dirty = true;
                        self.sync_loop_to_audio();
                    }

                    // Snap-to-Beat Toggle
                    let snap_on = self.project.snap_to_beat;
                    let snap_btn = egui::Button::new(
                        RichText::new(if snap_on { "Snap" } else { "Free" })
                            .size(12.0)
                            .strong()
                            .color(if snap_on {
                                theme::adaptive(
                                    Color32::from_rgb(0x03, 0x69, 0xA1),
                                    Color32::from_rgb(0x7D, 0xD3, 0xFC),
                                )
                            } else {
                                theme::text_muted()
                            }),
                    )
                    .fill(if snap_on {
                        theme::adaptive(
                            Color32::from_rgb(0xE0, 0xF2, 0xFE),
                            Color32::from_rgb(0x0C, 0x4A, 0x6E),
                        )
                    } else {
                        theme::card_bg()
                    })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if snap_on {
                            theme::adaptive(
                                Color32::from_rgb(0x7D, 0xD3, 0xFC),
                                Color32::from_rgb(0x03, 0x69, 0xA1),
                            )
                        } else {
                            theme::border_color()
                        },
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(egui::vec2(54.0, 32.0));
                    if ui
                        .add(snap_btn)
                        .on_hover_text(
                            "Free slide or snap clips to beat lines while dragging/cropping (hold Shift to temporarily toggle)",
                        )
                        .clicked()
                    {
                        self.project.snap_to_beat = !self.project.snap_to_beat;
                    }

                    // Split Clip at Playhead Button (S key)
                    let split_btn = egui::Button::new(
                        RichText::new("Split")
                            .size(12.0)
                            .strong()
                            .color(theme::adaptive(
                                Color32::from_rgb(0xB4, 0x53, 0x09),
                                Color32::from_rgb(0xFD, 0xE6, 0x8A),
                            )),
                    )
                    .fill(theme::adaptive(
                        Color32::from_rgb(0xFE, 0xF3, 0xC7),
                        Color32::from_rgb(0x45, 0x1A, 0x03),
                    ))
                    .stroke(Stroke::new(
                        1.0_f32,
                        theme::adaptive(
                            Color32::from_rgb(0xFC, 0xD3, 0x4D),
                            Color32::from_rgb(0xB4, 0x53, 0x09),
                        ),
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(egui::vec2(52.0, 32.0));
                    if ui
                        .add_enabled(!busy && self.project.has_any_audio(), split_btn)
                        .on_hover_text("Split the clip under the red playhead into 2 clips (S key)")
                        .clicked()
                    {
                        self.trigger_split_at_playhead();
                    }

                    // Sync Offset Button
                    let sync_btn = egui::Button::new(
                        RichText::new(format!("Sync {}ms", self.project.sync_offset_ms))
                            .size(11.5)
                            .strong()
                            .color(if self.show_sync_window {
                                Color32::WHITE
                            } else {
                                theme::text_secondary()
                            }),
                    )
                    .fill(if self.show_sync_window {
                        theme::SKY_BLUE
                    } else {
                        theme::subtle_bg()
                    })
                    .corner_radius(CornerRadius::same(10))
                    .min_size(egui::vec2(74.0, 32.0));
                    if ui
                        .add(sync_btn)
                        .on_hover_text("Adjust WASAPI overdub timing alignment")
                        .clicked()
                    {
                        self.show_sync_window = !self.show_sync_window;
                    }
                });
            });
    }

}
