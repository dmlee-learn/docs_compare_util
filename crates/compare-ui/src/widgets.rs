//! Small egui building blocks shared by the comparison views:
//! hatched placeholders, status badges, tab-close buttons and a simple
//! drag-scroll scrollbar.

use egui::{Color32, Pos2, Rect, Rounding, Sense, Stroke, Ui, Vec2};

use crate::colors::{to_egui, Rgba};

/// Paints a diagonal-hatched placeholder (the "empty slot" of a row whose
/// content exists only on the opposite side).
pub fn paint_hatch(painter: &egui::Painter, rect: Rect, bg: Color32, line: Color32) {
    painter.rect_filled(rect, 0.0, bg);
    let step = 9.0;
    let mut x = rect.left() - rect.height();
    while x < rect.right() {
        let a = Pos2::new(x, rect.bottom());
        let b = Pos2::new(x + rect.height(), rect.top());
        painter.line_segment([a, b.clamp_to_rect(rect)], Stroke::new(1.0_f32, line));
        x += step;
    }
}

/// Paints a small rounded status badge and returns its rect.
pub fn badge(ui: &Ui, painter: &egui::Painter, rect: Rect, text: &str, color: Rgba) {
    painter.rect_filled(rect, 4.0, to_egui(color));
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(11.0),
        Color32::WHITE,
    );
    let _ = ui;
}

/// Measures text width with the monospace font.
pub fn mono_width(painter: &egui::Painter, text: &str, size: f32) -> f32 {
    let galley = painter.layout_no_wrap(
        text.to_owned(),
        egui::FontId::monospace(size),
        Color32::WHITE,
    );
    galley.size().x
}

/// A minimal vertical scrollbar. Returns the drag delta the caller must
/// apply (already in content pixels).
pub fn vertical_scrollbar(
    ui: &Ui,
    id: &str,
    track: Rect,
    offset: f32,
    content: f32,
    viewport: f32,
) -> f32 {
    let max_offset = (content - viewport).max(0.0);
    if max_offset <= 0.0 || content <= 0.0 {
        return 0.0;
    }
    let fraction = viewport / content;
    let thumb_h = (track.height() * fraction).clamp(24.0, track.height());
    let scrollable = track.height() - thumb_h;
    let thumb_y = track.top()
        + if max_offset > 0.0 {
            offset / max_offset * scrollable
        } else {
            0.0
        };
    let thumb = Rect::from_min_size(
        Pos2::new(track.left() + 1.0, thumb_y),
        Vec2::new(track.width() - 2.0, thumb_h),
    );
    let response = ui
        .interact(track, egui::Id::new(id), Sense::drag())
        .on_hover_cursor(egui::CursorIcon::Grab);
    let mut delta = 0.0;
    if response.dragged() {
        let dy = response.drag_delta().y;
        if scrollable > 0.0 {
            delta = dy * (max_offset / scrollable);
        }
    }
    painter_stub(ui, |p| {
        p.rect_filled(track, 2.0, Color32::from_rgb(24, 26, 30));
        p.rect_filled(thumb, 3.0, Color32::from_rgb(86, 92, 104));
    });
    delta
}

fn painter_stub(ui: &Ui, draw: impl FnOnce(&egui::Painter)) {
    draw(ui.painter());
}

/// Quick helper: rounded filled rect with the given color.
pub fn fill_rect(painter: &egui::Painter, rect: Rect, color: Color32) {
    painter.rect_filled(rect, Rounding::same(2.0), color);
}

trait ClampToRect {
    fn clamp_to_rect(self, rect: Rect) -> Pos2;
}

impl ClampToRect for Pos2 {
    fn clamp_to_rect(self, rect: Rect) -> Pos2 {
        Pos2::new(
            self.x.clamp(rect.left(), rect.right()),
            self.y.clamp(rect.top(), rect.bottom()),
        )
    }
}
