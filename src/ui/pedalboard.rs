use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, RichText, Stroke, StrokeKind};

use crate::audio::fx::{DelaySubdiv, DriveMode, FxPreset, ReverbMode, TrackFxConfig};
use crate::project::Track;

use super::theme;

/// Deferred events emitted by the collapsible bottom Guitar Pedalboard drawer.
#[derive(Default)]
pub struct PedalboardAction {
    pub fx_changed: bool,
    pub toggle_live_monitor: bool,
    pub close_requested: bool,
}

/// Paint a crisp rounded pill button with a vector LED dot (no Unicode circle glyphs!).
#[allow(clippy::too_many_arguments)]
fn led_toggle_pill(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    label: &str,
    active: bool,
    active_bg: Color32,
    active_led: Color32,
    enabled: bool,
    tooltip: &str,
) -> bool {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let fill = if active {
        if enabled && resp.hovered() {
            Color32::from_rgb(
                active_bg.r().saturating_add(16),
                active_bg.g().saturating_add(16),
                active_bg.b().saturating_add(16),
            )
        } else {
            active_bg
        }
    } else if enabled && resp.hovered() {
        theme::card_bg()
    } else {
        theme::subtle_bg()
    };
    let stroke = if active {
        Stroke::new(1.0_f32, active_bg)
    } else {
        Stroke::new(1.0_f32, theme::border_color())
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(9), fill);
    ui.painter()
        .rect_stroke(rect, CornerRadius::same(9), stroke, StrokeKind::Inside);

    let led_pos = Pos2::new(rect.left() + 13.0, rect.center().y);
    let led_col = if active {
        active_led
    } else {
        theme::text_muted()
    };
    ui.painter().circle_filled(led_pos, 3.6, led_col);

    ui.painter().text(
        Pos2::new(rect.left() + 23.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(11.5),
        if active {
            Color32::WHITE
        } else {
            theme::text_secondary()
        },
    );

    let resp = if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };
    resp.on_hover_text(tooltip).clicked() && enabled
}

/// Render the collapsible bottom 6-stompbox Guitar Pedalboard drawer for `track`.
pub fn show_pedalboard_drawer(
    ui: &mut egui::Ui,
    track: &mut Track,
    live_monitor_on: bool,
    busy: bool,
) -> PedalboardAction {
    let mut action = PedalboardAction::default();
    let before = track.fx;

    egui::Frame::new()
        .fill(theme::card_bg())
        .stroke(Stroke::new(1.0_f32, theme::border_color()))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            // Top Header Strip: Track badge, Master FX toggle, Tone Presets, Live FX Monitor, Close
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;

                // Track color dot + Pedalboard label
                let (dot_r, _) =
                    ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(dot_r.center(), 5.0, track.color.accent);
                ui.label(
                    RichText::new(format!("PEDALBOARD  •  {}", track.name))
                        .size(13.0)
                        .strong()
                        .color(theme::text_primary()),
                );

                // Master Pedalboard Power toggle (vector LED!)
                let fx_on = track.fx.enabled;
                if led_toggle_pill(
                    ui,
                    egui::vec2(96.0, 26.0),
                    if fx_on { "FX: ON" } else { "FX: Bypass" },
                    fx_on,
                    Color32::from_rgb(0x7C, 0x3A, 0xED),
                    Color32::from_rgb(0x6E, 0xE7, 0xB7),
                    true,
                    "Switch all pedals on this track ON or Bypass (clean)",
                ) {
                    track.fx.enabled = !track.fx.enabled;
                }

                // 1-Click Metal & Rock Tone Presets dropdown
                let active_preset_label = FxPreset::ALL
                    .iter()
                    .find(|p| p.to_config() == track.fx)
                    .map(|p| p.label())
                    .unwrap_or("Custom Tone");
                egui::ComboBox::from_id_salt(("fx_preset_combo", track.id))
                    .selected_text(RichText::new(active_preset_label).size(11.5))
                    .width(124.0)
                    .show_ui(ui, |ui| {
                        for preset in FxPreset::ALL {
                            let selected = track.fx == preset.to_config();
                            if ui.selectable_label(selected, preset.label()).clicked() {
                                track.fx = preset.to_config();
                            }
                        }
                    });

                // Quick-click Metal & Rock shortcut chips
                for &(label, preset, accent) in &[
                    ("Clean", FxPreset::CleanIntro, Color32::from_rgb(0x0E, 0xA5, 0xE9)),
                    ("Crunch", FxPreset::ClassicCrunch, Color32::from_rgb(0xF5, 0x9E, 0x0B)),
                    ("Thrash", FxPreset::ThrashMetal, Color32::from_rgb(0xEF, 0x44, 0x44)),
                    ("Modern", FxPreset::ModernMetal, Color32::from_rgb(0xDC, 0x26, 0x26)),
                    ("Lead", FxPreset::ShredLead, Color32::from_rgb(0x8B, 0x5C, 0xF6)),
                ] {
                    let is_match = track.fx == preset.to_config();
                    let chip = egui::Button::new(
                        RichText::new(label)
                            .size(11.0)
                            .strong()
                            .color(if is_match { Color32::WHITE } else { accent }),
                    )
                    .fill(if is_match { accent } else { theme::subtle_bg() })
                    .corner_radius(CornerRadius::same(8))
                    .min_size(egui::vec2(54.0, 24.0));
                    if ui
                        .add(chip)
                        .on_hover_text(format!("Apply {} preset", preset.label()))
                        .clicked()
                    {
                        track.fx = preset.to_config();
                    }
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Close drawer button (crisp vector X)
                    let (x_rect, x_resp) =
                        ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::click());
                    ui.painter().rect_filled(
                        x_rect,
                        CornerRadius::same(8),
                        if x_resp.hovered() {
                            theme::border_color()
                        } else {
                            theme::subtle_bg()
                        },
                    );
                    let xc = x_rect.center();
                    let xr = 4.0_f32;
                    let xs = Stroke::new(1.5_f32, theme::text_secondary());
                    ui.painter()
                        .line_segment([Pos2::new(xc.x - xr, xc.y - xr), Pos2::new(xc.x + xr, xc.y + xr)], xs);
                    ui.painter()
                        .line_segment([Pos2::new(xc.x + xr, xc.y - xr), Pos2::new(xc.x - xr, xc.y + xr)], xs);
                    if x_resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Hide Pedalboard")
                        .clicked()
                    {
                        action.close_requested = true;
                    }

                    // Live FX Monitor toggle (vector LED!)
                    if led_toggle_pill(
                        ui,
                        egui::vec2(108.0, 26.0),
                        if live_monitor_on {
                            "Live FX: ON"
                        } else {
                            "Live FX: OFF"
                        },
                        live_monitor_on,
                        theme::RECORD_RED,
                        Color32::from_rgb(0xFE, 0xF0, 0x8A),
                        !busy,
                        "Hear your live guitar through this pedalboard (headphones recommended for high-gain Metal to prevent speaker feedback)",
                    ) {
                        action.toggle_live_monitor = true;
                    }
                });
            });

            ui.add_space(10.0);

            // 6 Equal-Width Vertical Stompbox Pedals Side-by-Side
            let avail_w = ui.available_width();
            let gap = 8.0_f32;
            let pedal_w = ((avail_w - gap * 5.0) / 6.0).floor().max(152.0);

            egui::ScrollArea::horizontal()
                .id_salt("pedalboard_h_scroll")
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        show_gate_pedal(ui, &mut track.fx, pedal_w);
                        show_drive_pedal(ui, &mut track.fx, pedal_w);
                        show_eq_pedal(ui, &mut track.fx, pedal_w);
                        show_chorus_pedal(ui, &mut track.fx, pedal_w);
                        show_delay_pedal(ui, &mut track.fx, pedal_w);
                        show_reverb_pedal(ui, &mut track.fx, pedal_w);
                    });
                });
        });

    if track.fx != before {
        action.fx_changed = true;
    }
    action
}

/// Shared vertical stompbox card: colored header + LED at top, fixed-height controls in middle,
/// full-width stomp footswitch at bottom.
fn show_stompbox(
    ui: &mut egui::Ui,
    title: &str,
    accent: Color32,
    width: f32,
    master_on: &mut bool,
    pedal_on: &mut bool,
    body: impl FnOnce(&mut egui::Ui, f32),
) -> Rect {
    let active = *master_on && *pedal_on;
    let border_col = if active { accent } else { theme::border_color() };
    // Frame has 8 px horizontal inner margin on each side + 1 px border -> inner content width
    let inner_w = (width - 18.0).max(134.0);

    let frame_resp = egui::Frame::new()
        .fill(theme::canvas_bg())
        .stroke(Stroke::new(if active { 1.5_f32 } else { 1.0_f32 }, border_col))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(8, 8))
        .show(ui, |ui| {
            // Explicit vertical layout so header -> controls -> footswitch stack top-to-bottom!
            ui.vertical(|ui| {
                ui.set_width(inner_w);
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.spacing_mut().interact_size.y = 18.0;

                // 1. Top Header Strip with LED dot
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (led_r, _) =
                        ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                    ui.painter().circle_filled(
                        led_r.center(),
                        4.0,
                        if active { accent } else { theme::border_color() },
                    );
                    ui.label(
                        RichText::new(title)
                            .size(11.5)
                            .strong()
                            .color(if active { accent } else { theme::text_muted() }),
                    );
                });

                // Subtle divider under pedal title
                let (div_r, _) =
                    ui.allocate_exact_size(egui::vec2(inner_w, 1.0), egui::Sense::hover());
                ui.painter().line_segment(
                    [div_r.left_center(), div_r.right_center()],
                    Stroke::new(
                        1.0_f32,
                        if active {
                            Color32::from_rgba_unmultiplied(
                                accent.r(),
                                accent.g(),
                                accent.b(),
                                80,
                            )
                        } else {
                            theme::light_border()
                        },
                    ),
                );

                // 2. Pedal Body Controls (exact 96 px min height so all 6 footswitches line up!)
                ui.allocate_ui_with_layout(
                    egui::vec2(inner_w, 96.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(inner_w);
                        ui.set_min_height(96.0);
                        ui.spacing_mut().item_spacing.y = 6.0;
                        body(ui, inner_w);
                    },
                );

                // 3. Full-Width Bottom Stomp Footswitch
                let (sw_rect, sw_resp) =
                    ui.allocate_exact_size(egui::vec2(inner_w, 24.0), egui::Sense::click());
                let sw_bg = if active {
                    if sw_resp.hovered() {
                        Color32::from_rgb(
                            accent.r().saturating_add(16),
                            accent.g().saturating_add(16),
                            accent.b().saturating_add(16),
                        )
                    } else {
                        accent
                    }
                } else if sw_resp.hovered() {
                    theme::card_bg()
                } else {
                    theme::subtle_bg()
                };
                ui.painter()
                    .rect_filled(sw_rect, CornerRadius::same(7), sw_bg);
                ui.painter().rect_stroke(
                    sw_rect,
                    CornerRadius::same(7),
                    Stroke::new(
                        1.0_f32,
                        if active { accent } else { theme::border_color() },
                    ),
                    StrokeKind::Inside,
                );
                ui.painter().text(
                    sw_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    if active { "ON" } else { "OFF" },
                    egui::FontId::proportional(11.0),
                    if active {
                        Color32::WHITE
                    } else {
                        theme::text_muted()
                    },
                );
                if sw_resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    if !*master_on && !*pedal_on {
                        *master_on = true;
                        *pedal_on = true;
                    } else if !*master_on && *pedal_on {
                        *master_on = true;
                    } else {
                        *pedal_on = !*pedal_on;
                    }
                }
            });
        });

    frame_resp.response.rect
}

/// Pixel-aligned pedal slider row: fixed 36 px label + exact-width slider + 28 px value readout.
fn pedal_slider(
    ui: &mut egui::Ui,
    label: &str,
    val: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    inner_w: f32,
    value_text: String,
    reset_val: Option<f32>,
) {
    const LABEL_W: f32 = 36.0;
    const VAL_W: f32 = 28.0;
    const GAP: f32 = 4.0;
    let slider_w = (inner_w - LABEL_W - VAL_W - GAP * 2.0).max(52.0);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        ui.allocate_ui_with_layout(
            egui::vec2(LABEL_W, 18.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_width(LABEL_W);
                ui.label(
                    RichText::new(label)
                        .size(10.0)
                        .strong()
                        .color(theme::text_secondary()),
                );
            },
        );

        ui.spacing_mut().slider_width = slider_w;
        let resp = ui.add(egui::Slider::new(val, range).show_value(false));
        if let Some(rv) = reset_val {
            if resp.double_clicked() {
                *val = rv;
            }
        }

        ui.allocate_ui_with_layout(
            egui::vec2(VAL_W, 18.0),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.set_width(VAL_W);
                ui.label(
                    RichText::new(value_text)
                        .size(9.5)
                        .monospace()
                        .color(theme::text_muted()),
                );
            },
        );
    });
}

/// Draw a full-width row of equal-width selectable pill buttons inside a pedal.
fn equal_pill_row<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    inner_w: f32,
    items: &[(T, &str)],
    current: T,
    accent: Color32,
) -> Option<T> {
    let gap = 3.0_f32;
    let count = items.len().max(1);
    let btn_w = ((inner_w - gap * (count - 1) as f32) / count as f32).floor().max(24.0);
    let mut picked = None;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for &(val, label) in items {
            let active = val == current;
            let (rect, resp) =
                ui.allocate_exact_size(egui::vec2(btn_w, 19.0), egui::Sense::click());
            let fill = if active {
                accent
            } else if resp.hovered() {
                theme::card_bg()
            } else {
                theme::subtle_bg()
            };
            ui.painter()
                .rect_filled(rect, CornerRadius::same(5), fill);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(9.5),
                if active {
                    Color32::WHITE
                } else {
                    theme::text_secondary()
                },
            );
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                picked = Some(val);
            }
        }
    });

    picked
}

fn equal_toggle_row(
    ui: &mut egui::Ui,
    inner_w: f32,
    a_label: &str,
    a_on: &mut bool,
    a_accent: Color32,
    b_label: &str,
    b_on: &mut bool,
    b_accent: Color32,
) {
    let gap = 4.0_f32;
    let btn_w = ((inner_w - gap) * 0.5).floor().max(40.0);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (label, flag, accent) in [(a_label, a_on, a_accent), (b_label, b_on, b_accent)] {
            let active = *flag;
            let (rect, resp) =
                ui.allocate_exact_size(egui::vec2(btn_w, 19.0), egui::Sense::click());
            let fill = if active {
                accent
            } else if resp.hovered() {
                theme::card_bg()
            } else {
                theme::subtle_bg()
            };
            ui.painter()
                .rect_filled(rect, CornerRadius::same(5), fill);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(9.5),
                if active {
                    Color32::WHITE
                } else {
                    theme::text_secondary()
                },
            );
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                *flag = !*flag;
            }
        }
    });
}

fn pct(v: f32) -> String {
    format!("{}%", (v * 100.0).round() as i32)
}

fn signed_eq(v: f32) -> String {
    let n = (v * 10.0).round() as i32;
    if n > 0 {
        format!("+{n}")
    } else {
        format!("{n}")
    }
}

fn show_gate_pedal(ui: &mut egui::Ui, fx: &mut TrackFxConfig, width: f32) -> Rect {
    let accent = Color32::from_rgb(0x0E, 0xA5, 0xE9);
    show_stompbox(
        ui,
        "NOISE GATE",
        accent,
        width,
        &mut fx.enabled,
        &mut fx.gate_on,
        |ui, w| {
            let txt = pct(fx.gate_threshold);
            pedal_slider(ui, "Thresh", &mut fx.gate_threshold, 0.0..=1.0, w, txt, Some(0.4));
            ui.add_space(6.0);
            ui.label(
                RichText::new("Silences pickup hum & tightens metal palm mutes.")
                    .size(10.0)
                    .color(theme::text_muted()),
            );
        },
    )
}

fn show_drive_pedal(ui: &mut egui::Ui, fx: &mut TrackFxConfig, width: f32) -> Rect {
    let accent = Color32::from_rgb(0xEF, 0x44, 0x44);
    show_stompbox(
        ui,
        "AMP / DRIVE",
        accent,
        width,
        &mut fx.enabled,
        &mut fx.drive_on,
        |ui, w| {
            let modes = DriveMode::ALL.map(|m| (m, m.label()));
            if let Some(m) = equal_pill_row(ui, w, &modes, fx.drive_mode, accent) {
                fx.drive_mode = m;
            }
            let g_txt = pct(fx.drive_gain);
            pedal_slider(ui, "Gain", &mut fx.drive_gain, 0.0..=1.0, w, g_txt, Some(0.75));
            let l_txt = pct(fx.drive_level);
            pedal_slider(ui, "Level", &mut fx.drive_level, 0.1..=1.0, w, l_txt, Some(0.76));
            equal_toggle_row(
                ui,
                w,
                "Tight Boost",
                &mut fx.drive_tight,
                theme::AMBER,
                "4x12 Cab",
                &mut fx.cab_sim,
                accent,
            );
        },
    )
}

fn show_eq_pedal(ui: &mut egui::Ui, fx: &mut TrackFxConfig, width: f32) -> Rect {
    let accent = Color32::from_rgb(0xF5, 0x9E, 0x0B);
    show_stompbox(
        ui,
        "TONE EQ",
        accent,
        width,
        &mut fx.enabled,
        &mut fx.eq_on,
        |ui, w| {
            let b = signed_eq(fx.eq_bass);
            pedal_slider(ui, "Bass", &mut fx.eq_bass, -1.0..=1.0, w, b, Some(0.0));
            let m = signed_eq(fx.eq_mid);
            pedal_slider(ui, "Mid", &mut fx.eq_mid, -1.0..=1.0, w, m, Some(0.0));
            let t = signed_eq(fx.eq_treble);
            pedal_slider(ui, "Treble", &mut fx.eq_treble, -1.0..=1.0, w, t, Some(0.0));
            ui.label(
                RichText::new("Double-click slider to reset")
                    .size(9.5)
                    .color(theme::text_muted()),
            );
        },
    )
}

fn show_chorus_pedal(ui: &mut egui::Ui, fx: &mut TrackFxConfig, width: f32) -> Rect {
    let accent = Color32::from_rgb(0x38, 0xBD, 0xF8);
    show_stompbox(
        ui,
        "CHORUS",
        accent,
        width,
        &mut fx.enabled,
        &mut fx.chorus_on,
        |ui, w| {
            let m = pct(fx.chorus_mix);
            pedal_slider(ui, "Mix", &mut fx.chorus_mix, 0.0..=1.0, w, m, Some(0.4));
            let r = pct(fx.chorus_rate);
            pedal_slider(ui, "Rate", &mut fx.chorus_rate, 0.0..=1.0, w, r, Some(0.35));
            ui.add_space(4.0);
            ui.label(
                RichText::new("Wide stereo shimmer for clean intros.")
                    .size(10.0)
                    .color(theme::text_muted()),
            );
        },
    )
}

fn show_delay_pedal(ui: &mut egui::Ui, fx: &mut TrackFxConfig, width: f32) -> Rect {
    let accent = Color32::from_rgb(0x10, 0xB9, 0x81);
    show_stompbox(
        ui,
        "BPM DELAY",
        accent,
        width,
        &mut fx.enabled,
        &mut fx.delay_on,
        |ui, w| {
            let subs = DelaySubdiv::ALL.map(|s| {
                let lbl = match s {
                    DelaySubdiv::DottedEighth => "Dot",
                    other => other.label(),
                };
                (s, lbl)
            });
            if let Some(s) = equal_pill_row(ui, w, &subs, fx.delay_subdiv, accent) {
                fx.delay_subdiv = s;
            }
            let m = pct(fx.delay_mix);
            pedal_slider(ui, "Mix", &mut fx.delay_mix, 0.0..=1.0, w, m, Some(0.3));
            let e = pct(fx.delay_feedback);
            pedal_slider(ui, "Echo", &mut fx.delay_feedback, 0.0..=0.82, w, e, Some(0.35));
        },
    )
}

fn show_reverb_pedal(ui: &mut egui::Ui, fx: &mut TrackFxConfig, width: f32) -> Rect {
    let accent = Color32::from_rgb(0x8B, 0x5C, 0xF6);
    show_stompbox(
        ui,
        "REVERB",
        accent,
        width,
        &mut fx.enabled,
        &mut fx.reverb_on,
        |ui, w| {
            let modes = ReverbMode::ALL.map(|m| (m, m.label()));
            if let Some(m) = equal_pill_row(ui, w, &modes, fx.reverb_mode, accent) {
                fx.reverb_mode = m;
            }
            let m = pct(fx.reverb_mix);
            pedal_slider(ui, "Mix", &mut fx.reverb_mix, 0.0..=1.0, w, m, Some(0.28));
            let s = pct(fx.reverb_size);
            pedal_slider(ui, "Size", &mut fx.reverb_size, 0.0..=1.0, w, s, Some(0.55));
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_six_stompboxes_fit_side_by_side_with_equal_dimensions() {
        let ctx = egui::Context::default();
        let mut fx = FxPreset::ThrashMetal.to_config();
        let mut rects = [Rect::NOTHING; 6];
        let total_w = 1124.0_f32;
        let gap = 8.0_f32;
        let pedal_w = ((total_w - gap * 5.0) / 6.0).floor();

        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1200.0, 400.0))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        rects[0] = show_gate_pedal(ui, &mut fx, pedal_w);
                        rects[1] = show_drive_pedal(ui, &mut fx, pedal_w);
                        rects[2] = show_eq_pedal(ui, &mut fx, pedal_w);
                        rects[3] = show_chorus_pedal(ui, &mut fx, pedal_w);
                        rects[4] = show_delay_pedal(ui, &mut fx, pedal_w);
                        rects[5] = show_reverb_pedal(ui, &mut fx, pedal_w);
                    });
                });
            },
        );

        let w0 = rects[0].width();
        let h0 = rects[0].height();
        assert!(w0 <= pedal_w + 4.0, "pedal width expanded unexpectedly: {w0} vs {pedal_w}");
        assert!(h0 >= 140.0 && h0 <= 200.0, "pedal height should be vertical stompbox: {h0}");
        for (i, r) in rects.iter().enumerate() {
            assert!(
                (r.width() - w0).abs() < 2.0,
                "pedal {i} width mismatch: {} vs {w0}",
                r.width()
            );
            assert!(
                (r.height() - h0).abs() < 2.0,
                "pedal {i} height mismatch: {} vs {h0}",
                r.height()
            );
        }
        assert!(
            rects[5].right() <= rects[0].left() + total_w + 20.0,
            "all 6 pedals must fit across window: right={} left={}",
            rects[5].right(),
            rects[0].left()
        );
    }
}
