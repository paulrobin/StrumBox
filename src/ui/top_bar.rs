use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, StrokeKind};

use crate::audio::resampler::InputChannelMode;
use crate::updater;

use super::title_bar;
use super::{theme, StrumBoxApp};

impl StrumBoxApp {
    pub(super) fn show_top_gear_bar(&mut self, ui: &mut egui::Ui) {
        let busy =
            self.audio.is_recording() || self.audio.is_counting_in() || self.is_worker_busy();
        let input_muted = self.audio.is_input_muted();
        let output_muted = self.audio.is_output_muted();

        egui::Frame::new()
            .fill(theme::card_bg())
            .stroke(Stroke::new(1.0_f32, theme::border_color()))
            .corner_radius(CornerRadius::same(16))
            .outer_margin(egui::Margin {
                left: 18,
                right: 18,
                top: 12,
                bottom: 0,
            })
            .inner_margin(egui::Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                // Row 1: Brand + File Actions (New, Open, Save, Export .WAV) on left, Tuner on right
                ui.horizontal_wrapped(|ui| {
                    let (badge_rect, badge_resp) =
                        ui.allocate_exact_size(egui::vec2(44.0, 44.0), egui::Sense::click_and_drag());
                    if badge_resp.drag_started_by(egui::PointerButton::Primary) {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                    ui.painter().rect_filled(
                        badge_rect,
                        CornerRadius::same(13),
                        Color32::from_rgb(0xFF, 0x6B, 0x6B),
                    );
                    ui.painter().text(
                        badge_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "S",
                        egui::FontId::proportional(25.0),
                        Color32::WHITE,
                    );

                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("StrumBox")
                                    .size(19.0)
                                    .strong()
                                    .color(theme::text_primary()),
                            );
                            let song_badge = if self.project.dirty {
                                format!(
                                    "•  {}.sb *  •  v{}",
                                    self.project.name,
                                    updater::CURRENT_VERSION
                                )
                            } else if self.project.current_file.is_some() {
                                format!(
                                    "•  {}.sb  •  v{}",
                                    self.project.name,
                                    updater::CURRENT_VERSION
                                )
                            } else {
                                format!(
                                    "•  {}  •  v{}",
                                    self.project.name,
                                    updater::CURRENT_VERSION
                                )
                            };
                            ui.label(
                                RichText::new(song_badge)
                                    .size(13.0)
                                    .strong()
                                    .color(theme::text_secondary()),
                            );
                        });

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;

                            let new_btn = egui::Button::new(
                                RichText::new("New")
                                    .size(11.5)
                                    .strong()
                                    .color(theme::text_primary()),
                            )
                            .fill(theme::subtle_bg())
                            .corner_radius(CornerRadius::same(7))
                            .min_size(egui::vec2(46.0, 22.0));
                            if ui
                                .add_enabled(!busy, new_btn)
                                .on_hover_text("Start a fresh blank song")
                                .clicked()
                            {
                                self.request_new_song();
                            }

                            let open_btn = egui::Button::new(
                                RichText::new("Open")
                                    .size(11.5)
                                    .strong()
                                    .color(theme::text_primary()),
                            )
                            .fill(theme::subtle_bg())
                            .corner_radius(CornerRadius::same(7))
                            .min_size(egui::vec2(50.0, 22.0));
                            if ui
                                .add_enabled(!busy, open_btn)
                                .on_hover_text("Open a saved .sb song (Ctrl+O)")
                                .clicked()
                            {
                                self.request_open_song();
                            }

                            let save_label = if self.project.dirty { "Save *" } else { "Save" };
                            let save_btn = egui::Button::new(
                                RichText::new(save_label)
                                    .size(11.5)
                                    .strong()
                                    .color(theme::text_primary()),
                            )
                            .fill(theme::subtle_bg())
                            .corner_radius(CornerRadius::same(7))
                            .min_size(egui::vec2(54.0, 22.0));
                            if ui
                                .add_enabled(!busy, save_btn)
                                .on_hover_text(
                                    "Save StrumBox song (.sb) — Ctrl+S (Shift+Ctrl+S for Save As)",
                                )
                                .clicked()
                            {
                                self.save_song(false, None);
                            }

                            let export_btn = egui::Button::new(
                                RichText::new("Export .WAV")
                                    .size(11.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(Color32::from_rgb(0x25, 0x63, 0xEB))
                            .corner_radius(CornerRadius::same(7))
                            .min_size(egui::vec2(86.0, 22.0));
                            if ui
                                .add_enabled(!busy, export_btn)
                                .on_hover_text(
                                    "Mix all audible tracks into a playable stereo .WAV song",
                                )
                                .clicked()
                            {
                                self.export_song_dialog();
                            }
                        });
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Unified frameless window controls (Close, Maximize/Restore, Minimize)
                        title_bar::show_window_controls(ui);

                        // Dark / Light Mode Toggle button with crisp vector moon/sun icon
                        let dark = self.dark_mode;
                        let (dm_rect, dm_resp) =
                            ui.allocate_exact_size(egui::vec2(76.0, 30.0), egui::Sense::click());
                        let dm_fill = if dark {
                            if dm_resp.hovered() {
                                Color32::from_rgb(0x33, 0x41, 0x55)
                            } else {
                                Color32::from_rgb(0x1E, 0x29, 0x3B)
                            }
                        } else if dm_resp.hovered() {
                            Color32::from_rgb(0xE2, 0xE8, 0xF0)
                        } else {
                            theme::subtle_bg()
                        };
                        let dm_fg = if dark {
                            Color32::from_rgb(0xFD, 0xE0, 0x47)
                        } else {
                            theme::text_primary()
                        };
                        ui.painter().rect_filled(dm_rect, CornerRadius::same(10), dm_fill);
                        ui.painter().rect_stroke(
                            dm_rect,
                            CornerRadius::same(10),
                            Stroke::new(1.0_f32, theme::border_color()),
                            StrokeKind::Inside,
                        );
                        let icon_c = egui::pos2(dm_rect.left() + 18.0, dm_rect.center().y);
                        if dark {
                            // Sun icon (switch to Light Mode)
                            ui.painter().circle_filled(icon_c, 4.2, dm_fg);
                            for i in 0..8 {
                                let a = (i as f32) * std::f32::consts::FRAC_PI_4;
                                let p1 = egui::pos2(
                                    icon_c.x + 6.0 * a.cos(),
                                    icon_c.y + 6.0 * a.sin(),
                                );
                                let p2 = egui::pos2(
                                    icon_c.x + 8.0 * a.cos(),
                                    icon_c.y + 8.0 * a.sin(),
                                );
                                ui.painter()
                                    .line_segment([p1, p2], Stroke::new(1.4_f32, dm_fg));
                            }
                        } else {
                            // Crescent moon icon (switch to Dark Mode)
                            ui.painter().circle_filled(icon_c, 6.0, dm_fg);
                            ui.painter().circle_filled(
                                egui::pos2(icon_c.x + 3.0, icon_c.y - 2.0),
                                5.0,
                                dm_fill,
                            );
                        }
                        ui.painter().text(
                            egui::pos2(dm_rect.left() + 31.0, dm_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            if dark { "Light" } else { "Dark" },
                            egui::FontId::proportional(12.5),
                            theme::text_primary(),
                        );
                        if dm_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(if dark {
                                "Switch to Light Mode"
                            } else {
                                "Switch to Dark Mode"
                            })
                            .clicked()
                        {
                            self.dark_mode = !self.dark_mode;
                            theme::apply_theme(ui.ctx(), self.dark_mode);
                        }

                        // Built-In Guitar Tuner button!
                        let tuner_btn = egui::Button::new(
                            RichText::new(if self.tuner.open { "Tuner: ON" } else { "Tuner" })
                                .size(12.5)
                                .strong()
                                .color(if self.tuner.open {
                                    Color32::WHITE
                                } else {
                                    theme::adaptive(
                                        Color32::from_rgb(0x0F, 0x76, 0x6E),
                                        Color32::from_rgb(0x5E, 0xEA, 0xD4),
                                    )
                                }),
                        )
                        .fill(if self.tuner.open {
                            Color32::from_rgb(0x0D, 0x94, 0x88)
                        } else {
                            theme::adaptive(
                                Color32::from_rgb(0xCC, 0xFB, 0xF1),
                                Color32::from_rgb(0x13, 0x4E, 0x4A),
                            )
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            theme::adaptive(
                                Color32::from_rgb(0x5E, 0xEA, 0xD4),
                                Color32::from_rgb(0x0F, 0x76, 0x6E),
                            ),
                        ))
                        .corner_radius(CornerRadius::same(10))
                        .min_size(egui::vec2(72.0, 30.0));
                        if ui
                            .add(tuner_btn)
                            .on_hover_text("Open the built-in Guitar Tuner (E A D G B E)")
                            .clicked()
                        {
                            self.tuner.open = !self.tuner.open;
                            if !self.tuner.open {
                                self.tuner.clear();
                            }
                        }

                        // In-App Upgrade Button (shown automatically when a newer release exists)
                        if let Some(update_info) = self.available_update.clone() {
                            let upgrading = self.upgrade_rx.is_some();
                            let up_label = if upgrading {
                                "Upgrading...".to_string()
                            } else {
                                format!("Upgrade v{}", update_info.version)
                            };
                            let up_btn = egui::Button::new(
                                RichText::new(up_label)
                                    .size(12.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(if upgrading {
                                theme::AMBER
                            } else {
                                theme::PLAY_GREEN
                            })
                            .corner_radius(CornerRadius::same(10))
                            .min_size(egui::vec2(108.0, 30.0));
                            if ui
                                .add_enabled(!busy && !upgrading, up_btn)
                                .on_hover_text(format!(
                                    "Download and install StrumBox v{} automatically",
                                    update_info.version
                                ))
                                .clicked()
                            {
                                self.stop_all();
                                self.status_notice = Some(format!(
                                    "Downloading & installing StrumBox v{}...",
                                    update_info.version
                                ));
                                self.upgrade_rx =
                                    Some(updater::spawn_perform_upgrade(update_info));
                            }
                        }

                        // Remaining empty header strip: drag to move window, double-click to maximize
                        title_bar::show_title_drag_strip(ui);
                    });
                });

                ui.add_space(8.0);

                // Row 2: Guitar Input Card (with Mute!) + Speakers Card (with Mute!) + Live Meter
                let in_infos = self.audio.input_device_infos();
                let out_infos = self.audio.output_device_infos();
                let sel_in = self.audio.selected_input_index();
                let sel_out = self.audio.selected_output_index();
                let mode = self.audio.channel_mode();
                const GEAR_CARD_INNER_HEIGHT: f32 = 86.0;
                let row_right = ui.max_rect().right();

                ui.horizontal_top(|ui| {
                    ui.spacing_mut().interact_size.y = 24.0;
                    ui.spacing_mut().item_spacing.y = 5.0;

                    // Guitar Input Card
                    egui::Frame::new()
                        .fill(theme::canvas_bg())
                        .stroke(Stroke::new(
                            1.0_f32,
                            if input_muted {
                                theme::clip_border()
                            } else {
                                theme::light_border()
                            },
                        ))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_height(GEAR_CARD_INNER_HEIGHT);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 5.0;
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("Guitar Input")
                                            .size(12.0)
                                            .strong()
                                            .color(theme::text_muted()),
                                    );
                                    if let Some(idx) = sel_in {
                                        if in_infos.get(idx).map(|d| d.is_focusrite).unwrap_or(false)
                                        {
                                            ui.label(
                                                RichText::new("Focusrite")
                                                    .size(11.5)
                                                    .strong()
                                                    .color(Color32::from_rgb(0x04, 0x78, 0x57)),
                                            );
                                        }
                                    }

                                    // Input Mute button!
                                    let in_mute_btn = egui::Button::new(
                                        RichText::new(if input_muted { "Muted" } else { "Mute" })
                                            .size(11.0)
                                            .strong()
                                            .color(if input_muted {
                                                Color32::WHITE
                                            } else {
                                                theme::text_secondary()
                                            }),
                                    )
                                    .fill(if input_muted {
                                        theme::RECORD_RED
                                    } else {
                                        theme::subtle_bg()
                                    })
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(egui::vec2(48.0, 20.0));
                                    if ui
                                        .add(in_mute_btn)
                                        .on_hover_text("Mute / unmute the guitar input signal")
                                        .clicked()
                                    {
                                        self.audio.set_input_muted(!input_muted);
                                    }

                                    if ui
                                        .add_enabled(
                                            !busy,
                                            egui::Button::new(
                                                RichText::new("Refresh")
                                                    .size(11.0)
                                                    .strong()
                                                    .color(theme::text_secondary()),
                                            )
                                            .fill(theme::subtle_bg())
                                            .corner_radius(CornerRadius::same(6))
                                            .min_size(egui::vec2(52.0, 20.0)),
                                        )
                                        .on_hover_text(
                                            "Rescan devices if you just plugged in your Focusrite",
                                        )
                                        .clicked()
                                    {
                                        self.audio.refresh_devices();
                                        self.mix_dirty = true;
                                        self.status_notice = Some("Refreshed audio devices!".into());
                                    }
                                });

                                let selected_in_name = sel_in
                                    .and_then(|i| in_infos.get(i))
                                    .map(|d| d.name.as_str())
                                    .unwrap_or("No input found");

                                let mut new_in = sel_in;
                                egui::ComboBox::from_id_salt("guitar_input_combo")
                                    .width(245.0)
                                    .selected_text(selected_in_name)
                                    .show_ui(ui, |ui| {
                                        for (i, dev) in in_infos.iter().enumerate() {
                                            let label = if dev.is_focusrite {
                                                format!("* {}", dev.name)
                                            } else {
                                                dev.name.clone()
                                            };
                                            if ui
                                                .selectable_label(sel_in == Some(i), label)
                                                .clicked()
                                            {
                                                new_in = Some(i);
                                            }
                                        }
                                    });
                                if let Some(idx) = new_in {
                                    if sel_in != Some(idx) {
                                        self.audio.select_input(idx);
                                    }
                                }

                                ui.add_space(4.0);

                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("Plug:")
                                            .size(12.0)
                                            .strong()
                                            .color(theme::text_muted()),
                                    );
                                    for ch_mode in [
                                        InputChannelMode::Input1,
                                        InputChannelMode::Input2,
                                        InputChannelMode::Both,
                                    ] {
                                        let active = mode == ch_mode;
                                        let btn = egui::Button::new(
                                            RichText::new(ch_mode.label())
                                                .size(12.0)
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
                                            theme::subtle_bg()
                                        })
                                        .corner_radius(CornerRadius::same(8))
                                        .min_size(egui::vec2(44.0, 24.0));

                                        if ui.add(btn).clicked() {
                                            self.audio.set_channel_mode(ch_mode);
                                        }
                                    }
                                    ui.label(
                                        RichText::new(mode.hint())
                                            .size(11.5)
                                            .color(Color32::from_rgb(0x02, 0x84, 0xC7)),
                                    );
                                });
                            });
                        });

                    // Speakers Output Card (with Playback Mute!)
                    egui::Frame::new()
                        .fill(theme::canvas_bg())
                        .stroke(Stroke::new(
                            1.0_f32,
                            if output_muted {
                                theme::clip_border()
                            } else {
                                theme::light_border()
                            },
                        ))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_height(GEAR_CARD_INNER_HEIGHT);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 5.0;
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("Speakers (Playback)")
                                            .size(12.0)
                                            .strong()
                                            .color(theme::text_muted()),
                                    );

                                    // Master Playback Mute button!
                                    let out_mute_btn = egui::Button::new(
                                        RichText::new(if output_muted { "Muted" } else { "Mute" })
                                            .size(11.0)
                                            .strong()
                                            .color(if output_muted {
                                                Color32::WHITE
                                            } else {
                                                theme::text_secondary()
                                            }),
                                    )
                                    .fill(if output_muted {
                                        theme::RECORD_RED
                                    } else {
                                        theme::subtle_bg()
                                    })
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(egui::vec2(48.0, 20.0));
                                    if ui
                                        .add(out_mute_btn)
                                        .on_hover_text("Mute / unmute all speaker playback")
                                        .clicked()
                                    {
                                        self.audio.set_output_muted(!output_muted);
                                    }
                                });

                                let selected_out_name = sel_out
                                    .and_then(|i| out_infos.get(i))
                                    .map(|d| d.name.as_str())
                                    .unwrap_or("No speakers found");

                                let mut new_out = sel_out;
                                egui::ComboBox::from_id_salt("speakers_output_combo")
                                    .width(235.0)
                                    .selected_text(selected_out_name)
                                    .show_ui(ui, |ui| {
                                        for (i, dev) in out_infos.iter().enumerate() {
                                            let label = if dev.is_default {
                                                format!("{} (Default)", dev.name)
                                            } else {
                                                dev.name.clone()
                                            };
                                            if ui
                                                .selectable_label(sel_out == Some(i), label)
                                                .clicked()
                                            {
                                                new_out = Some(i);
                                            }
                                        }
                                    });
                                if let Some(idx) = new_out {
                                    if sel_out != Some(idx) {
                                        self.audio.select_output(idx);
                                        self.mix_dirty = true;
                                    }
                                }
                                ui.add_space(4.0);
                                let rate_str = if output_muted {
                                    "Speakers muted — click Muted to unmute".to_string()
                                } else {
                                    format!(
                                        "In: {}  •  Out: {}",
                                        self.audio
                                            .input_rate
                                            .map(|r| format!("{:.1}k", r as f32 / 1000.0))
                                            .unwrap_or_else(|| "—".into()),
                                        self.audio
                                            .output_rate
                                            .map(|r| format!("{:.1}k", r as f32 / 1000.0))
                                            .unwrap_or_else(|| "—".into()),
                                    )
                                };
                                ui.label(
                                    RichText::new(rate_str)
                                        .size(11.5)
                                        .color(if output_muted {
                                            theme::clip_text()
                                        } else {
                                            theme::text_muted()
                                        }),
                                );
                            });
                        });

                    // Live Guitar Input Meter (sized cleanly to remaining row width)
                    let meter_inner_w = (row_right - ui.cursor().left() - 26.0).clamp(180.0, 440.0);
                    self.meter.show(
                        ui,
                        self.audio.input_rate.is_some() && !input_muted,
                        meter_inner_w,
                        GEAR_CARD_INNER_HEIGHT,
                    );
                });
            });
    }

}
