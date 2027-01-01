use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke};

use super::{theme, StrumBoxApp};

impl StrumBoxApp {
    /// Bottom action row beneath the multi-track timeline:
    /// `+ Add Guitar Track`, `+ Add Drum Track`, `+ Add Backing Track`, Zoom (`25%..800%`),
    /// live status pill, and keyboard shortcut hints.
    pub(super) fn show_bottom_action_row(
        &mut self,
        ui: &mut egui::Ui,
        is_recording: bool,
        busy: bool,
    ) {
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            let add_btn = egui::Button::new(
                RichText::new("+ Add Guitar Track")
                    .size(13.0)
                    .strong()
                    .color(Color32::WHITE),
            )
            .fill(theme::SKY_BLUE)
            .corner_radius(CornerRadius::same(12))
            .min_size(egui::vec2(160.0, 34.0));
            if ui.add_enabled(!busy, add_btn).clicked() {
                let new_idx = self.project.add_guitar_track();
                let new_name = self.project.tracks[new_idx].name.clone();
                self.mix_dirty = true;
                self.status_notice =
                    Some(format!("Added \"{new_name}\" — press Record to overdub!"));
            }

            let drums_on = self.project.drums.enabled;
            let drums_label = if drums_on {
                "● Drum Track (ON)"
            } else if self.show_drums_drawer {
                "Drum Track ▼"
            } else {
                "+ Add Drum Track"
            };
            let drums_btn = egui::Button::new(
                RichText::new(drums_label)
                    .size(13.0)
                    .strong()
                    .color(if drums_on || self.show_drums_drawer {
                        Color32::WHITE
                    } else {
                        theme::adaptive(
                            Color32::from_rgb(0x5B, 0x21, 0xB6),
                            Color32::from_rgb(0xC4, 0xB5, 0xFD),
                        )
                    }),
            )
            .fill(if drums_on {
                Color32::from_rgb(0x7C, 0x3A, 0xED)
            } else if self.show_drums_drawer {
                Color32::from_rgb(0x8B, 0x5C, 0xF6)
            } else {
                theme::adaptive(
                    Color32::from_rgb(0xED, 0xE9, 0xFE),
                    Color32::from_rgb(0x2E, 0x10, 0x65),
                )
            })
            .stroke(Stroke::new(
                1.0_f32,
                theme::adaptive(
                    Color32::from_rgb(0xA7, 0x8B, 0xFA),
                    Color32::from_rgb(0x6D, 0x28, 0xD9),
                ),
            ))
            .corner_radius(CornerRadius::same(12))
            .min_size(egui::vec2(150.0, 34.0));
            if ui
                .add(drums_btn)
                .on_hover_text("Open the 6-piece Drum Machine beat maker!")
                .clicked()
            {
                self.show_drums_drawer = !self.show_drums_drawer;
                if self.show_drums_drawer {
                    self.fx_drawer_track_id = None;
                    self.show_mixer_drawer = false;
                }
            }

            let fx_open = self.fx_drawer_track_id.is_some();
            let live_fx_on = self.audio.is_live_monitor_enabled();
            let active_fx_on = self.project.active_track().fx.is_active();
            let fx_label = if live_fx_on {
                "● Pedalboard (LIVE)"
            } else if fx_open {
                "Pedalboard ▼"
            } else if active_fx_on {
                "● Pedalboard (FX)"
            } else {
                "Pedalboard (FX)"
            };
            let fx_btn = egui::Button::new(
                RichText::new(fx_label)
                    .size(13.0)
                    .strong()
                    .color(if live_fx_on || fx_open || active_fx_on {
                        Color32::WHITE
                    } else {
                        theme::adaptive(
                            Color32::from_rgb(0xB9, 0x1C, 0x1C),
                            Color32::from_rgb(0xFC, 0xA5, 0xA5),
                        )
                    }),
            )
            .fill(if live_fx_on {
                theme::RECORD_RED
            } else if fx_open || active_fx_on {
                Color32::from_rgb(0x7C, 0x3A, 0xED)
            } else {
                theme::adaptive(
                    Color32::from_rgb(0xFF, 0xEA, 0xEA),
                    Color32::from_rgb(0x45, 0x0A, 0x0A),
                )
            })
            .stroke(Stroke::new(
                1.0_f32,
                theme::adaptive(
                    Color32::from_rgb(0xFC, 0xA5, 0xA5),
                    Color32::from_rgb(0x99, 0x1B, 0x1B),
                ),
            ))
            .corner_radius(CornerRadius::same(12))
            .min_size(egui::vec2(142.0, 34.0));
            if ui
                .add(fx_btn)
                .on_hover_text("Open the 6-pedal Guitar FX board (Gate, Metal Amp, EQ, Chorus, Delay, Reverb)")
                .clicked()
            {
                let tid = self.project.active_track().id;
                self.toggle_fx_drawer_for_track(tid);
            }

            let mixer_open = self.show_mixer_drawer;
            let polish = self.project.master.polish;
            let polish_on = polish != crate::audio::master::MasterPolishMode::Off;
            let mixer_label = if mixer_open {
                "Mixer ▼".to_string()
            } else if polish_on {
                format!("Mixer ({})", polish.label())
            } else {
                "Mixer".to_string()
            };
            let mixer_btn = egui::Button::new(
                RichText::new(mixer_label)
                    .size(13.0)
                    .strong()
                    .color(if mixer_open || polish_on {
                        Color32::WHITE
                    } else {
                        theme::adaptive(
                            Color32::from_rgb(0xB4, 0x53, 0x09),
                            Color32::from_rgb(0xFD, 0xE6, 0x8A),
                        )
                    }),
            )
            .fill(if mixer_open || polish_on {
                theme::AMBER
            } else {
                theme::adaptive(
                    Color32::from_rgb(0xFE, 0xF3, 0xC7),
                    Color32::from_rgb(0x45, 0x1A, 0x03),
                )
            })
            .stroke(Stroke::new(
                1.0_f32,
                theme::adaptive(
                    Color32::from_rgb(0xFC, 0xD3, 0x4D),
                    Color32::from_rgb(0xB4, 0x53, 0x09),
                ),
            ))
            .corner_radius(CornerRadius::same(12))
            .min_size(egui::vec2(106.0, 34.0));
            if ui
                .add(mixer_btn)
                .on_hover_text("Open the Mixing Desk (vertical faders, live VU meters, & Master Polish)")
                .clicked()
            {
                self.show_mixer_drawer = !self.show_mixer_drawer;
                if self.show_mixer_drawer {
                    self.show_drums_drawer = false;
                    self.fx_drawer_track_id = None;
                }
            }

            let backing_btn = egui::Button::new(
                RichText::new("+ Add Backing Track")
                    .size(13.0)
                    .strong()
                    .color(theme::adaptive(
                        Color32::from_rgb(0x04, 0x78, 0x57),
                        Color32::from_rgb(0x6E, 0xE7, 0xB7),
                    )),
            )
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
            .corner_radius(CornerRadius::same(12))
            .min_size(egui::vec2(160.0, 34.0));
            if ui
                .add_enabled(!busy, backing_btn)
                .on_hover_text("Import an .MP3 or .WAV drum beat / song to play along with")
                .clicked()
            {
                self.open_backing_track_dialog();
            }

            // Timeline Zoom control (- | 100% | +) across 25%..800% in 5% steps
            egui::Frame::new()
                .fill(theme::card_bg())
                .stroke(Stroke::new(1.0_f32, theme::border_color()))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(5, 3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        ui.label(
                            RichText::new("Zoom")
                                .size(11.5)
                                .strong()
                                .color(theme::text_muted()),
                        );
                        if ui
                            .add_enabled(
                                self.timeline_zoom > 0.26,
                                egui::Button::new(RichText::new("-").size(13.0).strong())
                                    .fill(theme::subtle_bg())
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(egui::vec2(24.0, 24.0)),
                            )
                            .on_hover_text("Zoom out (-5% down to 25% to view more bars)")
                            .clicked()
                        {
                            self.timeline_zoom =
                                (((self.timeline_zoom - 0.05) * 20.0).round() / 20.0)
                                    .clamp(0.25, 8.0);
                        }

                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!(
                                        "{}%",
                                        (self.timeline_zoom * 100.0).round() as i32
                                    ))
                                    .size(11.5)
                                    .monospace()
                                    .strong()
                                    .color(theme::text_primary()),
                                )
                                .fill(Color32::TRANSPARENT)
                                .min_size(egui::vec2(44.0, 24.0)),
                            )
                            .on_hover_text("Click to reset zoom to 100% (Ctrl+Wheel to zoom)")
                            .clicked()
                        {
                            self.timeline_zoom = 1.0;
                        }

                        if ui
                            .add_enabled(
                                self.timeline_zoom < 7.99,
                                egui::Button::new(RichText::new("+").size(13.0).strong())
                                    .fill(theme::subtle_bg())
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(egui::vec2(24.0, 24.0)),
                            )
                            .on_hover_text("Zoom in (+5% up to 800%)")
                            .clicked()
                        {
                            self.timeline_zoom =
                                (((self.timeline_zoom + 0.05) * 20.0).round() / 20.0)
                                    .clamp(0.25, 8.0);
                        }
                    });
                });

            let (pill_bg, pill_text_color, msg) = if let Some(err) = &self.audio.last_error {
                (theme::clip_bg(), theme::clip_text(), err.as_str())
            } else if let Some(notice) = &self.status_notice {
                (
                    theme::adaptive(
                        Color32::from_rgb(0xFE, 0xF3, 0xC7),
                        Color32::from_rgb(0x45, 0x1A, 0x03),
                    ),
                    theme::adaptive(
                        Color32::from_rgb(0xB4, 0x53, 0x09),
                        Color32::from_rgb(0xFD, 0xE6, 0x8A),
                    ),
                    notice.as_str(),
                )
            } else if is_recording {
                (theme::clip_bg(), theme::clip_text(), "Recording...")
            } else if self.audio.is_playing() {
                (
                    theme::adaptive(
                        Color32::from_rgb(0xD1, 0xFA, 0xE5),
                        Color32::from_rgb(0x06, 0x4E, 0x3B),
                    ),
                    theme::adaptive(
                        Color32::from_rgb(0x04, 0x78, 0x57),
                        Color32::from_rgb(0x6E, 0xE7, 0xB7),
                    ),
                    if self.project.loop_enabled {
                        "Looping section..."
                    } else {
                        "Playing mix through speakers"
                    },
                )
            } else {
                (
                    theme::subtle_bg(),
                    theme::text_secondary(),
                    "Drag clips to slide • Edges to crop",
                )
            };

            egui::Frame::new()
                .fill(pill_bg)
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(msg)
                            .size(12.0)
                            .strong()
                            .color(pill_text_color),
                    );
                });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(
                        "S = Split  •  ←/→ = Skip Bar  •  ↑ = Start  •  Ctrl+S = Save  •  Ctrl+Z = Undo",
                    )
                    .size(11.5)
                    .color(theme::text_muted()),
                );
            });
        });
    }
}
