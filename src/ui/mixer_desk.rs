use std::collections::HashMap;

use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, RichText, Stroke, StrokeKind};

use crate::audio::master::{MasterBusConfig, MasterPolishMode};
use crate::project::Project;

use super::theme;
use super::track_actions::{paint_mute_icon, paint_solo_icon};

const STRIP_WIDTH: f32 = 94.0;
const MASTER_WIDTH: f32 = 176.0;
const FADER_HEIGHT: f32 = 96.0;

/// Smoothed UI VU meter levels for the collapsible bottom Mixing Desk drawer.
pub struct MixerDeskState {
    track_vu: HashMap<usize, f32>,
    drum_vu: f32,
    master_l_vu: f32,
    master_r_vu: f32,
}

impl MixerDeskState {
    pub fn new() -> Self {
        Self {
            track_vu: HashMap::new(),
            drum_vu: 0.0,
            master_l_vu: 0.0,
            master_r_vu: 0.0,
        }
    }

    pub fn clear(&mut self) {
        self.track_vu.clear();
        self.drum_vu = 0.0;
        self.master_l_vu = 0.0;
        self.master_r_vu = 0.0;
    }

    /// Update all channel and master VU meters with fast attack and smooth decay.
    pub fn update_meters(
        &mut self,
        track_peaks: &[(usize, f32)],
        drum_peak: f32,
        master_l: f32,
        master_r: f32,
    ) {
        for v in self.track_vu.values_mut() {
            *v *= 0.84;
            if *v < 0.002 {
                *v = 0.0;
            }
        }
        for &(tid, peak) in track_peaks {
            let entry = self.track_vu.entry(tid).or_insert(0.0);
            *entry = smooth_vu(*entry, peak);
        }
        self.drum_vu = smooth_vu(self.drum_vu, drum_peak);
        self.master_l_vu = smooth_vu(self.master_l_vu, master_l);
        self.master_r_vu = smooth_vu(self.master_r_vu, master_r);
    }

    fn track_level(&self, track_id: usize) -> f32 {
        self.track_vu.get(&track_id).copied().unwrap_or(0.0)
    }
}

#[inline]
fn smooth_vu(cur: f32, incoming: f32) -> f32 {
    let clamped = incoming.clamp(0.0, 1.2);
    let next = if clamped > cur {
        cur + (clamped - cur) * 0.70
    } else {
        cur * 0.84
    };
    if next < 0.002 {
        0.0
    } else {
        next
    }
}

/// Deferred actions emitted by the Mixing Desk drawer.
#[derive(Default)]
pub struct MixerDeskAction {
    pub mix_updates: Vec<(usize, f32, f32, bool, bool)>,
    pub drums_changed: bool,
    pub master_changed: bool,
    pub toggle_output_mute: bool,
    pub open_fx_track_id: Option<usize>,
    pub close_requested: bool,
}

/// Paint a crisp 3-fader mixer icon in the drawer header.
fn paint_mixer_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let stroke = Stroke::new(1.5_f32, color);
    let xs = [rect.left() + 3.0, rect.center().x, rect.right() - 3.0];
    let knobs = [0.28_f32, 0.70_f32, 0.42_f32];
    for (x, k) in xs.into_iter().zip(knobs) {
        painter.line_segment(
            [Pos2::new(x, rect.top() + 1.5), Pos2::new(x, rect.bottom() - 1.5)],
            stroke,
        );
        let ky = rect.top() + 2.5 + k * (rect.height() - 5.0);
        painter.rect_filled(
            Rect::from_center_size(Pos2::new(x, ky), egui::vec2(4.2, 3.0)),
            CornerRadius::same(1),
            color,
        );
    }
}

/// Paint a vertical segmented green/amber/red LED VU meter.
fn paint_vertical_vu(ui: &mut egui::Ui, width: f32, height: f32, level: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(3), theme::subtle_bg());

    const SEGMENTS: usize = 14;
    let gap = 1.5_f32;
    let pad = 2.0_f32;
    let inner_h = (rect.height() - pad * 2.0).max(1.0);
    let seg_h = ((inner_h - gap * (SEGMENTS as f32 - 1.0)) / SEGMENTS as f32).max(1.5);
    let lit = ((level.clamp(0.0, 1.05) / 1.0) * SEGMENTS as f32).round() as usize;

    for i in 0..SEGMENTS {
        let y_bottom = rect.bottom() - pad - (i as f32) * (seg_h + gap);
        let y_top = (y_bottom - seg_h).max(rect.top() + pad);
        let seg_rect = Rect::from_min_max(
            Pos2::new(rect.left() + 1.5, y_top),
            Pos2::new(rect.right() - 1.5, y_bottom),
        );
        let is_lit = i < lit;
        let col = if i >= 12 {
            if is_lit {
                theme::RECORD_RED
            } else {
                theme::adaptive(
                    Color32::from_rgb(0xE2, 0xD4, 0xD4),
                    Color32::from_rgb(0x2D, 0x1A, 0x20),
                )
            }
        } else if i >= 9 {
            if is_lit {
                theme::AMBER
            } else {
                theme::adaptive(
                    Color32::from_rgb(0xE6, 0xDE, 0xCE),
                    Color32::from_rgb(0x2C, 0x25, 0x19),
                )
            }
        } else if is_lit {
            theme::PLAY_GREEN
        } else {
            theme::adaptive(
                Color32::from_rgb(0xD5, 0xE3, 0xDC),
                Color32::from_rgb(0x18, 0x29, 0x24),
            )
        };
        ui.painter()
            .rect_filled(seg_rect, CornerRadius::same(1), col);
    }
}

/// Studio console vertical volume fader with groove, colored fill, tactile cap, & double-click reset.
#[allow(clippy::too_many_arguments)]
fn vertical_fader(
    ui: &mut egui::Ui,
    id: egui::Id,
    value: &mut f32,
    min: f32,
    max: f32,
    default_val: f32,
    height: f32,
    accent: Color32,
    tooltip: &str,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(28.0, height), egui::Sense::click_and_drag());
    let mut changed = false;

    let pad_y = 9.0_f32;
    let track_top = rect.top() + pad_y;
    let track_bot = rect.bottom() - pad_y;
    let track_h = (track_bot - track_top).max(1.0);

    if resp.double_clicked() {
        if (*value - default_val).abs() > 1e-4 {
            *value = default_val;
            changed = true;
        }
    } else if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let norm = (1.0 - (pos.y - track_top) / track_h).clamp(0.0, 1.0);
            let next = min + norm * (max - min);
            if (next - *value).abs() > 1e-4 {
                *value = next;
                changed = true;
            }
        }
    }

    let p = ui.painter();
    let cx = rect.center().x;

    // Subtle scale ticks along the groove
    let tick_col = theme::border_color();
    for step in 0..=4 {
        let ty = track_top + (step as f32 / 4.0) * track_h;
        p.line_segment(
            [Pos2::new(rect.left() + 2.0, ty), Pos2::new(cx - 5.0, ty)],
            Stroke::new(1.0_f32, tick_col),
        );
        p.line_segment(
            [Pos2::new(cx + 5.0, ty), Pos2::new(rect.right() - 2.0, ty)],
            Stroke::new(1.0_f32, tick_col),
        );
    }

    // Center groove
    let groove = Rect::from_min_max(
        Pos2::new(cx - 2.5, track_top),
        Pos2::new(cx + 2.5, track_bot),
    );
    p.rect_filled(groove, CornerRadius::same(2), theme::subtle_bg());

    let norm = ((*value - min) / (max - min).max(1e-4)).clamp(0.0, 1.0);
    let knob_y = track_bot - norm * track_h;

    // Active fill below thumb
    let fill_rect = Rect::from_min_max(
        Pos2::new(cx - 2.5, knob_y),
        Pos2::new(cx + 2.5, track_bot),
    );
    p.rect_filled(fill_rect, CornerRadius::same(2), accent);

    // Tactile console fader cap
    let cap = Rect::from_center_size(Pos2::new(cx, knob_y), egui::vec2(22.0, 12.0));
    let cap_fill = if resp.dragged() || resp.hovered() {
        theme::adaptive(
            Color32::from_rgb(0xFF, 0xFF, 0xFF),
            Color32::from_rgb(0xE2, 0xE8, 0xF0),
        )
    } else {
        theme::adaptive(
            Color32::from_rgb(0xF8, 0xFA, 0xFC),
            Color32::from_rgb(0xCB, 0xD5, 0xE1),
        )
    };
    p.rect_filled(cap, CornerRadius::same(3), cap_fill);
    p.rect_stroke(
        cap,
        CornerRadius::same(3),
        Stroke::new(1.0_f32, theme::border_color()),
        StrokeKind::Inside,
    );
    p.line_segment(
        [Pos2::new(cap.left() + 4.0, knob_y), Pos2::new(cap.right() - 4.0, knob_y)],
        Stroke::new(1.5_f32, Color32::from_rgb(0x33, 0x41, 0x55)),
    );

    let _ = id;
    resp.on_hover_cursor(egui::CursorIcon::ResizeVertical)
        .on_hover_text(tooltip);
    changed
}

/// Render the collapsible bottom Mixing Desk drawer (track strips + Drums + pinned Master Bus).
pub fn show_mixer_desk_drawer(
    ui: &mut egui::Ui,
    project: &mut Project,
    desk: &MixerDeskState,
    output_muted: bool,
) -> MixerDeskAction {
    let mut action = MixerDeskAction::default();
    let before_master: MasterBusConfig = project.master;

    egui::Frame::new()
        .fill(theme::card_bg())
        .stroke(Stroke::new(1.0_f32, theme::border_color()))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            // Header bar
            ui.horizontal(|ui| {
                let (icon_r, _) =
                    ui.allocate_exact_size(egui::vec2(15.0, 14.0), egui::Sense::hover());
                paint_mixer_icon(ui.painter(), icon_r, theme::SKY_BLUE);
                ui.label(
                    RichText::new(format!(
                        "MIXING DESK  •  {} Tracks",
                        project.tracks.len()
                    ))
                    .size(13.0)
                    .strong()
                    .color(theme::text_primary()),
                );

                ui.add_space(6.0);
                let polish_hint = match project.master.polish {
                    MasterPolishMode::Off => "Master Polish: Off (Raw mix)",
                    MasterPolishMode::Rock => "Master Polish: Rock Glue (Warm punch + gentle bus compression)",
                    MasterPolishMode::Metal => "Master Polish: Metal Glue (Tight lows + aggressive punch)",
                };
                ui.label(
                    RichText::new(polish_hint)
                        .size(11.0)
                        .color(theme::text_muted()),
                );

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (cr, cresp) = ui.allocate_exact_size(
                        egui::vec2(24.0, 24.0),
                        egui::Sense::click(),
                    );
                    let cfill = if cresp.hovered() {
                        theme::RECORD_RED
                    } else {
                        theme::subtle_bg()
                    };
                    ui.painter()
                        .rect_filled(cr, CornerRadius::same(7), cfill);
                    let xc = cr.center();
                    let xcol = if cresp.hovered() {
                        Color32::WHITE
                    } else {
                        theme::text_secondary()
                    };
                    let xs = Stroke::new(1.6_f32, xcol);
                    ui.painter().line_segment(
                        [Pos2::new(xc.x - 4.0, xc.y - 4.0), Pos2::new(xc.x + 4.0, xc.y + 4.0)],
                        xs,
                    );
                    ui.painter().line_segment(
                        [Pos2::new(xc.x + 4.0, xc.y - 4.0), Pos2::new(xc.x - 4.0, xc.y + 4.0)],
                        xs,
                    );
                    if cresp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Hide Mixing Desk")
                        .clicked()
                    {
                        action.close_requested = true;
                    }
                });
            });

            ui.add_space(6.0);

            // Main desk body: scrollable channel strips on left + pinned MASTER strip on right
            let total_w = ui.available_width();
            let channels_w = (total_w - MASTER_WIDTH - 10.0).max(120.0);

            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;

                // Scrollable Track + Drums Channel Strips
                ui.allocate_ui_with_layout(
                    egui::vec2(channels_w, 224.0),
                    egui::Layout::left_to_right(egui::Align::TOP),
                    |ui| {
                        egui::ScrollArea::horizontal()
                            .id_salt("mixer_desk_channels_scroll")
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = 7.0;

                                    for idx in 0..project.tracks.len() {
                                        let is_active = idx == project.active_track;
                                        let track = &mut project.tracks[idx];
                                        let vu = desk.track_level(track.id);
                                        let mut changed = false;

                                        show_track_strip(
                                            ui,
                                            track,
                                            vu,
                                            is_active,
                                            &mut changed,
                                            &mut action,
                                        );

                                        if changed {
                                            action.mix_updates.push((
                                                track.id,
                                                track.volume,
                                                track.pan,
                                                track.muted,
                                                track.solo,
                                            ));
                                        }
                                    }

                                    // Optional Live Drums channel strip when Drums are ON
                                    if project.drums.enabled {
                                        show_drums_strip(
                                            ui,
                                            &mut project.drums.volume,
                                            project.drums.kit.label(),
                                            desk.drum_vu,
                                            &mut action.drums_changed,
                                        );
                                    }
                                });
                            });
                    },
                );

                // Pinned Far-Right MASTER Bus Strip
                show_master_strip(
                    ui,
                    &mut project.master,
                    desk.master_l_vu,
                    desk.master_r_vu,
                    output_muted,
                    &mut action.toggle_output_mute,
                );
            });
        });

    if project.master != before_master {
        action.master_changed = true;
    }
    action
}

fn show_track_strip(
    ui: &mut egui::Ui,
    track: &mut crate::project::Track,
    vu: f32,
    is_active: bool,
    changed: &mut bool,
    action: &mut MixerDeskAction,
) {
    let border = if is_active {
        track.color.accent
    } else {
        theme::border_color()
    };

    egui::Frame::new()
        .fill(theme::subtle_bg())
        .stroke(Stroke::new(if is_active { 1.4_f32 } else { 1.0_f32 }, border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(7, 7))
        .show(ui, |ui| {
            ui.set_width(STRIP_WIDTH - 14.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;

                // Top color accent strip
                let (bar_r, _) =
                    ui.allocate_exact_size(egui::vec2(ui.available_width(), 4.0), egui::Sense::hover());
                ui.painter()
                    .rect_filled(bar_r, CornerRadius::same(2), track.color.accent);

                // Track name (truncated cleanly)
                let short_name: String = if track.name.chars().count() > 11 {
                    format!("{}…", track.name.chars().take(10).collect::<String>())
                } else {
                    track.name.clone()
                };
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(short_name)
                            .size(11.0)
                            .strong()
                            .color(theme::text_primary()),
                    );
                });

                // Compact FX shortcut button
                let fx_on = track.fx.is_active();
                let fx_btn = egui::Button::new(
                    RichText::new(if fx_on { "FX ON" } else { "FX" })
                        .size(10.0)
                        .strong()
                        .color(if fx_on {
                            Color32::WHITE
                        } else {
                            theme::text_secondary()
                        }),
                )
                .fill(if fx_on {
                    Color32::from_rgb(0x7C, 0x3A, 0xED)
                } else {
                    theme::card_bg()
                })
                .corner_radius(CornerRadius::same(6))
                .min_size(egui::vec2(ui.available_width(), 19.0));
                if ui
                    .add(fx_btn)
                    .on_hover_text("Open Guitar Pedalboard (FX) for this track")
                    .clicked()
                {
                    action.open_fx_track_id = Some(track.id);
                }

                // Pan mini-slider (double-click to center)
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    ui.spacing_mut().slider_width = 50.0;
                    let pan_resp = ui
                        .add(
                            egui::Slider::new(&mut track.pan, -1.0..=1.0)
                                .show_value(false),
                        )
                        .on_hover_text("Stereo Pan (double-click to center)");
                    if pan_resp.double_clicked() {
                        track.pan = 0.0;
                        *changed = true;
                    } else if pan_resp.changed() {
                        *changed = true;
                    }
                    let pan_txt = if track.pan.abs() < 0.04 {
                        "C".to_string()
                    } else if track.pan < 0.0 {
                        format!("L{}", (track.pan.abs() * 100.0).round() as i32)
                    } else {
                        format!("R{}", (track.pan * 100.0).round() as i32)
                    };
                    ui.label(
                        RichText::new(pan_txt)
                            .size(9.5)
                            .monospace()
                            .color(theme::text_muted()),
                    );
                });

                // Tall vertical volume fader + live LED VU meter
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if vertical_fader(
                        ui,
                        ui.id().with(("mix_vol", track.id)),
                        &mut track.volume,
                        0.0,
                        1.5,
                        0.85,
                        FADER_HEIGHT,
                        track.color.accent,
                        "Track Volume (double-click to reset to 85%)",
                    ) {
                        *changed = true;
                    }
                    paint_vertical_vu(ui, 9.0, FADER_HEIGHT, vu);
                });

                // Volume percentage readout
                ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{}%", (track.volume * 100.0).round() as i32))
                            .size(10.5)
                            .monospace()
                            .strong()
                            .color(theme::text_secondary()),
                    );
                });

                // Mute + Solo icon buttons
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    ui.spacing_mut().item_spacing.x = 6.0;

                    let (mr, mresp) =
                        ui.allocate_exact_size(egui::vec2(28.0, 22.0), egui::Sense::click());
                    let mfill = if track.muted {
                        theme::RECORD_RED
                    } else if mresp.hovered() {
                        theme::border_color()
                    } else {
                        theme::card_bg()
                    };
                    ui.painter()
                        .rect_filled(mr, CornerRadius::same(6), mfill);
                    paint_mute_icon(
                        ui.painter(),
                        mr,
                        if track.muted {
                            Color32::WHITE
                        } else {
                            theme::text_secondary()
                        },
                    );
                    if mresp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Mute this track")
                        .clicked()
                    {
                        track.muted = !track.muted;
                        *changed = true;
                    }

                    let (sr, sresp) =
                        ui.allocate_exact_size(egui::vec2(28.0, 22.0), egui::Sense::click());
                    let sfill = if track.solo {
                        theme::AMBER
                    } else if sresp.hovered() {
                        theme::border_color()
                    } else {
                        theme::card_bg()
                    };
                    ui.painter()
                        .rect_filled(sr, CornerRadius::same(6), sfill);
                    paint_solo_icon(
                        ui.painter(),
                        sr,
                        if track.solo {
                            Color32::WHITE
                        } else {
                            theme::text_secondary()
                        },
                    );
                    if sresp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Solo (hear only this track)")
                        .clicked()
                    {
                        track.solo = !track.solo;
                        *changed = true;
                    }
                });
            });
        });
}

fn show_drums_strip(
    ui: &mut egui::Ui,
    volume: &mut f32,
    kit_label: &str,
    vu: f32,
    drums_changed: &mut bool,
) {
    let purple = Color32::from_rgb(0x8B, 0x5C, 0xF6);
    egui::Frame::new()
        .fill(theme::subtle_bg())
        .stroke(Stroke::new(1.0_f32, purple))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(7, 7))
        .show(ui, |ui| {
            ui.set_width(STRIP_WIDTH - 14.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;

                let (bar_r, _) =
                    ui.allocate_exact_size(egui::vec2(ui.available_width(), 4.0), egui::Sense::hover());
                ui.painter().rect_filled(bar_r, CornerRadius::same(2), purple);

                ui.label(
                    RichText::new("Drums")
                        .size(11.0)
                        .strong()
                        .color(theme::text_primary()),
                );
                ui.label(
                    RichText::new(kit_label)
                        .size(9.5)
                        .color(theme::text_muted()),
                );
                ui.add_space(19.0);

                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if vertical_fader(
                        ui,
                        ui.id().with("mix_drums_vol"),
                        volume,
                        0.0,
                        1.35,
                        0.85,
                        FADER_HEIGHT,
                        purple,
                        "Drum Machine Volume (double-click to reset)",
                    ) {
                        *drums_changed = true;
                    }
                    paint_vertical_vu(ui, 9.0, FADER_HEIGHT, vu);
                });

                ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{}%", (*volume * 100.0).round() as i32))
                            .size(10.5)
                            .monospace()
                            .strong()
                            .color(theme::text_secondary()),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("LIVE LOOP")
                            .size(9.5)
                            .strong()
                            .color(purple),
                    );
                });
            });
        });
}

fn show_master_strip(
    ui: &mut egui::Ui,
    master: &mut MasterBusConfig,
    vu_l: f32,
    vu_r: f32,
    output_muted: bool,
    toggle_output_mute: &mut bool,
) {
    let gold = theme::AMBER;
    egui::Frame::new()
        .fill(theme::subtle_bg())
        .stroke(Stroke::new(1.4_f32, gold))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(9, 7))
        .show(ui, |ui| {
            ui.set_width(MASTER_WIDTH - 18.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 5.0;

                let (bar_r, _) =
                    ui.allocate_exact_size(egui::vec2(ui.available_width(), 4.0), egui::Sense::hover());
                ui.painter().rect_filled(bar_r, CornerRadius::same(2), gold);

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("MASTER")
                            .size(11.5)
                            .strong()
                            .color(gold),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!(
                                "{}%",
                                (master.volume * 100.0).round() as i32
                            ))
                            .size(10.5)
                            .monospace()
                            .strong()
                            .color(theme::text_primary()),
                        );
                    });
                });

                // 1-Click Master Polish / Glue selector (Off | Rock | Metal)
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for mode in MasterPolishMode::ALL {
                        let active = master.polish == mode;
                        let fill = if active {
                            match mode {
                                MasterPolishMode::Off => theme::text_muted(),
                                MasterPolishMode::Rock => theme::AMBER,
                                MasterPolishMode::Metal => theme::RECORD_RED,
                            }
                        } else {
                            theme::card_bg()
                        };
                        let btn = egui::Button::new(
                            RichText::new(mode.label())
                                .size(10.5)
                                .strong()
                                .color(if active {
                                    Color32::WHITE
                                } else {
                                    theme::text_secondary()
                                }),
                        )
                        .fill(fill)
                        .corner_radius(CornerRadius::same(6))
                        .min_size(egui::vec2(48.0, 22.0));
                        let tip = match mode {
                            MasterPolishMode::Off => "Raw mix with no master bus glue",
                            MasterPolishMode::Rock => {
                                "Rock Polish: gentle bus glue compressor + warm punchy tone"
                            }
                            MasterPolishMode::Metal => {
                                "Metal Polish: tight sub-bass cleanup + punchy glue + crisp highs"
                            }
                        };
                        if ui.add(btn).on_hover_text(tip).clicked() {
                            master.polish = mode;
                        }
                    }
                });

                // Vertical Master Volume fader + Stereo L / R VU meters
                ui.horizontal(|ui| {
                    ui.add_space(26.0);
                    ui.spacing_mut().item_spacing.x = 12.0;
                    vertical_fader(
                        ui,
                        ui.id().with("master_vol_fader"),
                        &mut master.volume,
                        0.0,
                        1.25,
                        1.0,
                        FADER_HEIGHT,
                        gold,
                        "Master Output Volume (double-click to reset to 100%)",
                    );

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        paint_vertical_vu(ui, 11.0, FADER_HEIGHT, vu_l);
                        paint_vertical_vu(ui, 11.0, FADER_HEIGHT, vu_r);
                    });
                });

                // L / R channel labels + Mono Check & Mute Speakers buttons
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    let mono_btn = egui::Button::new(
                        RichText::new("Mono")
                            .size(10.5)
                            .strong()
                            .color(if master.mono {
                                Color32::WHITE
                            } else {
                                theme::text_secondary()
                            }),
                    )
                    .fill(if master.mono {
                        theme::SKY_BLUE
                    } else {
                        theme::card_bg()
                    })
                    .corner_radius(CornerRadius::same(6))
                    .min_size(egui::vec2(66.0, 22.0));
                    if ui
                        .add(mono_btn)
                        .on_hover_text("Sum stereo to mono to check guitar balance")
                        .clicked()
                    {
                        master.mono = !master.mono;
                    }

                    let (mr, mresp) =
                        ui.allocate_exact_size(egui::vec2(76.0, 22.0), egui::Sense::click());
                    let mfill = if output_muted {
                        theme::RECORD_RED
                    } else if mresp.hovered() {
                        theme::border_color()
                    } else {
                        theme::card_bg()
                    };
                    ui.painter()
                        .rect_filled(mr, CornerRadius::same(6), mfill);
                    let icon_r = Rect::from_min_size(
                        Pos2::new(mr.left() + 8.0, mr.top()),
                        egui::vec2(18.0, mr.height()),
                    );
                    let fg = if output_muted {
                        Color32::WHITE
                    } else {
                        theme::text_secondary()
                    };
                    paint_mute_icon(ui.painter(), icon_r, fg);
                    ui.painter().text(
                        Pos2::new(mr.left() + 30.0, mr.center().y),
                        egui::Align2::LEFT_CENTER,
                        if output_muted { "Muted" } else { "Mute" },
                        egui::FontId::proportional(10.5),
                        fg,
                    );
                    if mresp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Mute / unmute PC speakers")
                        .clicked()
                    {
                        *toggle_output_mute = true;
                    }
                });
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixer_desk_layout_renders_channels_and_master_cleanly() {
        let ctx = egui::Context::default();
        let mut project = Project::new();
        project.drums.enabled = true;
        let mut desk = MixerDeskState::new();
        desk.update_meters(&[(1, 0.5), (2, 0.8)], 0.6, 0.7, 0.65);

        let mut drawer_rect = Rect::NOTHING;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::TopBottomPanel::bottom("test_mixer_desk").show(ctx, |ui| {
                let _ = show_mixer_desk_drawer(ui, &mut project, &desk, false);
                drawer_rect = ui.min_rect();
            });
        });

        assert!(
            drawer_rect.height() > 180.0 && drawer_rect.height() < 340.0,
            "Unexpected mixer desk height: {}",
            drawer_rect.height()
        );
        assert!(desk.track_level(1) > 0.2);
        assert!(desk.master_l_vu > 0.3);
    }
}
