use eframe::egui::{
    self, Color32, CornerRadius, CursorIcon, Order, Pos2, Rect, ResizeDirection, Stroke, StrokeKind,
    ViewportCommand,
};

use super::theme;

/// Handle edge/corner resizing and paint a subtle 1 px outer window border for the
/// frameless (`decorations = false`) window when not maximized.
pub(super) fn handle_window_frame(ctx: &egui::Context) {
    let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    if is_maximized {
        return;
    }

    let screen = ctx.screen_rect();
    let (hover_pos, primary_pressed) =
        ctx.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed()));

    // Subtle 1 px outer window border so the dark window edge stays crisp on any wallpaper
    let painter = ctx.layer_painter(egui::LayerId::new(
        Order::Foreground,
        egui::Id::new("frameless_window_border"),
    ));
    painter.rect_stroke(
        screen,
        CornerRadius::ZERO,
        Stroke::new(1.0_f32, theme::border_color()),
        StrokeKind::Inside,
    );

    let Some(pos) = hover_pos else {
        return;
    };

    const EDGE: f32 = 6.0;
    const CORNER: f32 = 12.0;

    let near_left = pos.x <= screen.left() + EDGE;
    let near_right = pos.x >= screen.right() - EDGE;
    let near_top = pos.y <= screen.top() + EDGE;
    let near_bottom = pos.y >= screen.bottom() - EDGE;

    let corner_left = pos.x <= screen.left() + CORNER;
    let corner_right = pos.x >= screen.right() - CORNER;
    let corner_top = pos.y <= screen.top() + CORNER;
    let corner_bottom = pos.y >= screen.bottom() - CORNER;

    let dir = if (near_left && corner_top) || (corner_left && near_top) {
        Some((ResizeDirection::NorthWest, CursorIcon::ResizeNwSe))
    } else if (near_right && corner_top) || (corner_right && near_top) {
        Some((ResizeDirection::NorthEast, CursorIcon::ResizeNeSw))
    } else if (near_left && corner_bottom) || (corner_left && near_bottom) {
        Some((ResizeDirection::SouthWest, CursorIcon::ResizeNeSw))
    } else if (near_right && corner_bottom) || (corner_right && near_bottom) {
        Some((ResizeDirection::SouthEast, CursorIcon::ResizeNwSe))
    } else if near_left {
        Some((ResizeDirection::West, CursorIcon::ResizeHorizontal))
    } else if near_right {
        Some((ResizeDirection::East, CursorIcon::ResizeHorizontal))
    } else if near_top {
        Some((ResizeDirection::North, CursorIcon::ResizeVertical))
    } else if near_bottom {
        Some((ResizeDirection::South, CursorIcon::ResizeVertical))
    } else {
        None
    };

    if let Some((resize_dir, cursor)) = dir {
        ctx.set_cursor_icon(cursor);
        if primary_pressed {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(resize_dir));
        }
    }
}

/// Render crisp vector Minimize (`—`), Maximize/Restore (`□`/`❐`), and Close (`×`) buttons
/// inside a `right_to_left` layout in the unified top header bar.
pub(super) fn show_window_controls(ui: &mut egui::Ui) {
    let is_maximized = ui
        .ctx()
        .input(|i| i.viewport().maximized.unwrap_or(false));
    let btn_size = egui::vec2(34.0, 28.0);

    // 1. Close (×) — rightmost in right_to_left layout
    let (close_rect, close_resp) = ui.allocate_exact_size(btn_size, egui::Sense::click());
    let close_hovered = close_resp.hovered();
    if close_hovered {
        ui.painter().rect_filled(
            close_rect,
            CornerRadius::same(7),
            Color32::from_rgb(0xE1, 0x1D, 0x48),
        );
    }
    let close_fg = if close_hovered {
        Color32::WHITE
    } else {
        theme::text_secondary()
    };
    let cc = close_rect.center();
    let r = 4.5_f32;
    ui.painter().line_segment(
        [Pos2::new(cc.x - r, cc.y - r), Pos2::new(cc.x + r, cc.y + r)],
        Stroke::new(1.5_f32, close_fg),
    );
    ui.painter().line_segment(
        [Pos2::new(cc.x + r, cc.y - r), Pos2::new(cc.x - r, cc.y + r)],
        Stroke::new(1.5_f32, close_fg),
    );
    if close_resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Close StrumBox")
        .clicked()
    {
        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
    }

    // 2. Maximize / Restore (□ / ❐)
    let (max_rect, max_resp) = ui.allocate_exact_size(btn_size, egui::Sense::click());
    if max_resp.hovered() {
        ui.painter()
            .rect_filled(max_rect, CornerRadius::same(7), theme::subtle_bg());
    }
    let max_fg = if max_resp.hovered() {
        theme::text_primary()
    } else {
        theme::text_secondary()
    };
    let mc = max_rect.center();
    if is_maximized {
        // Overlapping dual-square restore icon
        let front = Rect::from_center_size(Pos2::new(mc.x - 1.2, mc.y + 1.2), egui::vec2(7.5, 7.5));
        ui.painter().rect_stroke(
            front,
            CornerRadius::same(1),
            Stroke::new(1.4_f32, max_fg),
            StrokeKind::Inside,
        );
        // Back square top + right edges peeking behind
        ui.painter().line_segment(
            [
                Pos2::new(front.left() + 2.2, front.top() - 2.2),
                Pos2::new(front.right() + 2.2, front.top() - 2.2),
            ],
            Stroke::new(1.3_f32, max_fg),
        );
        ui.painter().line_segment(
            [
                Pos2::new(front.right() + 2.2, front.top() - 2.2),
                Pos2::new(front.right() + 2.2, front.bottom() - 2.2),
            ],
            Stroke::new(1.3_f32, max_fg),
        );
    } else {
        let sq = Rect::from_center_size(mc, egui::vec2(9.0, 9.0));
        ui.painter().rect_stroke(
            sq,
            CornerRadius::same(1),
            Stroke::new(1.4_f32, max_fg),
            StrokeKind::Inside,
        );
    }
    if max_resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(if is_maximized { "Restore" } else { "Maximize" })
        .clicked()
    {
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!is_maximized));
    }

    // 3. Minimize (—)
    let (min_rect, min_resp) = ui.allocate_exact_size(btn_size, egui::Sense::click());
    if min_resp.hovered() {
        ui.painter()
            .rect_filled(min_rect, CornerRadius::same(7), theme::subtle_bg());
    }
    let min_fg = if min_resp.hovered() {
        theme::text_primary()
    } else {
        theme::text_secondary()
    };
    let nc = min_rect.center();
    ui.painter().line_segment(
        [
            Pos2::new(nc.x - 5.0, nc.y + 1.0),
            Pos2::new(nc.x + 5.0, nc.y + 1.0),
        ],
        Stroke::new(1.5_f32, min_fg),
    );
    if min_resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Minimize")
        .clicked()
    {
        ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
    }

    // Subtle vertical divider separating window controls from app buttons
    let (sep_rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 20.0), egui::Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(sep_rect.center().x, sep_rect.top() + 2.0),
            Pos2::new(sep_rect.center().x, sep_rect.bottom() - 2.0),
        ],
        Stroke::new(1.0_f32, theme::border_color()),
    );
}

/// Interactive empty drag strip inside the unified top header bar (drag to move window,
/// double-click to maximize/restore).
pub(super) fn show_title_drag_strip(ui: &mut egui::Ui) {
    let w = ui.available_width();
    if w < 12.0 {
        return;
    }
    let (_, resp) = ui.allocate_exact_size(egui::vec2(w, 40.0), egui::Sense::click_and_drag());
    if resp.double_clicked() {
        let is_max = ui
            .ctx()
            .input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!is_max));
    } else if resp.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}
