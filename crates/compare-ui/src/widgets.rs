//! Small egui building blocks shared by the comparison views: hatched
//! placeholders and status badges.

use egui::{Color32, Pos2, Rect, Stroke};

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

/// Paints a small rounded status badge.
pub fn badge(painter: &egui::Painter, rect: Rect, text: &str, color: Rgba) {
    painter.rect_filled(rect, 4.0, to_egui(color));
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(11.0),
        Color32::WHITE,
    );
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
