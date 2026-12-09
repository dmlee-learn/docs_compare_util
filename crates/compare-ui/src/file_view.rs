//! Side-by-side file comparison view: shared-scroll panes (UI-03),
//! color-coded diff regions with ghost/phantom lines and inline highlights
//! (UI-02), a diff minimap (location pane) and one-click center-gutter
//! copy arrows (UI-04).

use egui::{Align2, Color32, Pos2, Rect, Rounding, Sense, Ui, Vec2};

use crate::colors::{
    contrasting_text, ghost_colors, line_pair_colors, to_egui, EditorPalette,
    CURRENT_GROUP_OVERLAY, MINIMAP_TICK,
};
use crate::state::{FileTabState, RunStatus, SyncedScroll, TabId};
use crate::widgets;

/// Monospace body font size (pixels).
const FONT_SIZE: f32 = 13.5;
/// One rendered visual row height — keep in sync with the font.
pub(crate) const LINE_H: f32 = 19.0;
/// Left gutter (line numbers) width inside each pane.
const LINE_NUM_W: f32 = 52.0;
/// Tab expansion width (characters).
const TABSTOP: usize = 4;
/// Diff minimap (location pane) width on the right edge.
const MINIMAP_W: f32 = 46.0;
/// Center gutter width (copy arrows live here).
const GUTTER_W: f32 = 56.0;
/// Bottom status strip height.
const STATUS_H: f32 = 20.0;

/// Actions the file view requests from the app layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileViewAction {
    /// One of the center-gutter copy arrows was clicked (UI-04).
    CopyGroup { group: usize, to_right: bool },
    /// Next / previous changed group navigation.
    StepGroup { forward: bool },
    /// Save the side carrying unsaved copy edits.
    Save { left: bool },
}

/// Renders one file comparison tab (UI-02 colors, UI-03 shared scroll,
/// UI-04 gutter copy arrows); returns the user's actions.
pub fn show(
    ui: &mut Ui,
    tab_id: &TabId,
    file: &mut FileTabState,
    palette: &EditorPalette,
) -> Vec<FileViewAction> {
    let mut actions = Vec::new();

    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(&file.left_name).strong());
        ui.label("↔");
        ui.label(egui::RichText::new(&file.right_name).strong());
        if file.left_binary || file.right_binary {
            ui.colored_label(Color32::from_rgb(255, 200, 90), "바이너리");
        }
        match file.status {
            RunStatus::Running => {
                ui.add(egui::Spinner::new().size(14.0));
                ui.label("불러오는 중…");
            }
            RunStatus::Failed => {
                if let Some(error) = &file.error {
                    ui.colored_label(Color32::from_rgb(255, 128, 128), error);
                }
            }
            _ => {}
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let groups = file.model.group_count();
            ui.label(format!(
                "그룹 {}/{}",
                if groups == 0 {
                    0
                } else {
                    file.current_group + 1
                },
                groups
            ));
            if ui.button("이전 (Shift+F8)").clicked() {
                actions.push(FileViewAction::StepGroup { forward: false });
            }
            if ui.button("다음 (F8)").clicked() {
                actions.push(FileViewAction::StepGroup { forward: true });
            }
            let (left_dirty, right_dirty) = file.dirty_sides();
            if ui
                .add_enabled(left_dirty, egui::Button::new("← 왼쪽 저장"))
                .clicked()
            {
                actions.push(FileViewAction::Save { left: true });
            }
            if ui
                .add_enabled(right_dirty, egui::Button::new("오른쪽 저장 →"))
                .clicked()
            {
                actions.push(FileViewAction::Save { left: false });
            }
        });
    });
    ui.separator();

    let body_size = ui.available_size_before_wrap();
    let body_h = (body_size.y - STATUS_H).max(120.0);
    let pane_w = ((body_size.x - GUTTER_W - MINIMAP_W) / 2.0).max(60.0);
    let (body, _) = ui.allocate_exact_size(Vec2::new(body_size.x, body_h), Sense::click_and_drag());
    let painter = ui.painter_at(body);

    // ONE scroll consumer feeds BOTH panes + the minimap: they all read the
    // same `SyncedScroll`, so alignment can never drift (UI-03).
    let wheel = ui.ctx().input(|i| i.smooth_scroll_delta);
    if ui.rect_contains_pointer(body) {
        file.scroll
            .scroll_by(crate::state::Vec2::new(wheel.x, wheel.y));
    }
    let content_w = max_content_width(file, char_width_hint(ui));
    let total_h = file.model.lines.len() as f32 * LINE_H;
    file.scroll
        .set_viewport(crate::state::Vec2::new(pane_w, body_h - 10.0));
    file.scroll.set_content(crate::state::Vec2::new(
        content_w.max(pane_w),
        total_h.max(body_h),
    ));
    let offset = file.scroll.offset;

    let pane_l = Rect::from_min_size(body.min, Vec2::new(pane_w, body_h - 10.0));
    let pane_r = Rect::from_min_max(
        Pos2::new(body.min.x + pane_w + GUTTER_W, body.min.y),
        Pos2::new(
            body.min.x + pane_w * 2.0 + GUTTER_W,
            body.min.y + body_h - 10.0,
        ),
    );
    let gutter = Rect::from_min_max(pane_l.max, Pos2::new(pane_r.min.x, pane_l.max.y));
    let minimap = Rect::from_min_max(
        Pos2::new(pane_r.max.x + 2.0, body.min.y),
        Pos2::new(body.max.x, body.min.y + body_h - 10.0),
    );

    paint_panes(ui, &painter, tab_id, file, pane_l, pane_r, offset, palette);
    paint_gutter_arrows(
        ui,
        &painter,
        tab_id,
        file,
        gutter,
        offset,
        &mut actions,
        palette,
    );
    paint_minimap(
        ui,
        &painter,
        minimap,
        &file.model.groups,
        file.model.lines.len(),
        &mut file.scroll,
        tab_id,
        palette,
    );

    let track = Rect::from_min_max(
        Pos2::new(body.min.x, body.max.y - 9.0),
        Pos2::new(minimap.min.x - 2.0, body.max.y),
    );
    let dx = horizontal_scrollbar(
        ui,
        tab_id.as_str(),
        track,
        offset.x,
        content_w,
        pane_w,
        palette,
    );
    if dx != 0.0 {
        file.scroll.scroll_by(crate::state::Vec2::new(dx, 0.0));
    }

    let status = Rect::from_min_max(
        Pos2::new(body.min.x, body.max.y),
        Pos2::new(body.max.x, body.max.y + STATUS_H),
    );
    ui.allocate_rect(status, Sense::hover());
    let status_painter = ui.painter_at(status);
    status_painter.rect_filled(status, 0.0, to_egui(palette.panel_bg));
    status_painter.text(
        Pos2::new(status.min.x + 8.0, status.center().y),
        Align2::LEFT_CENTER,
        format!(
            "행 {} · 그룹 {} · 같은 Y 정렬 보장 (공유 스크롤 y={:.0})",
            file.model.lines.len(),
            file.model.group_count(),
            file.scroll.offset.y
        ),
        egui::FontId::monospace(11.0),
        to_egui(palette.text_muted),
    );
    actions
}

/// Paints both panes' visible rows with color-coded diff regions and
/// hatched ghost lines; the shared `offset` keeps them 1:1 aligned (UI-02/03).
#[allow(clippy::too_many_arguments)]
fn paint_panes(
    ui: &egui::Ui,
    painter: &egui::Painter,
    tab_id: &TabId,
    file: &FileTabState,
    pane_l: Rect,
    pane_r: Rect,
    offset: crate::state::Vec2,
    palette: &EditorPalette,
) {
    painter.rect_filled(pane_l, 0.0, to_egui(palette.panel_bg));
    painter.rect_filled(pane_r, 0.0, to_egui(palette.panel_bg));
    let total = file.model.lines.len();
    let first = (offset.y / LINE_H).floor().max(0.0) as usize;
    let last = (((offset.y + pane_l.height()) / LINE_H).ceil() as usize).min(total);
    let (ghost_bg, ghost_hatch) = ghost_colors(palette.theme);
    for i in first..last {
        let y = pane_l.min.y + i as f32 * LINE_H - offset.y;
        let row_l = Rect::from_min_max(
            Pos2::new(pane_l.min.x, y),
            Pos2::new(pane_l.max.x, y + LINE_H),
        );
        let row_r = Rect::from_min_max(
            Pos2::new(pane_r.min.x, y),
            Pos2::new(pane_r.max.x, y + LINE_H),
        );
        let line = &file.model.lines[i];
        let colors = line_pair_colors(line.change, palette.theme);
        match line.left.as_ref() {
            Some(view) => paint_line(
                painter,
                ui,
                row_l,
                view,
                &line.left_inline,
                offset.x,
                to_egui(colors.left_bg),
                to_egui(colors.inline),
                i,
                tab_id,
                palette,
            ),
            None => widgets::paint_hatch(painter, row_l, to_egui(ghost_bg), to_egui(ghost_hatch)),
        }
        match line.right.as_ref() {
            Some(view) => paint_line(
                painter,
                ui,
                row_r,
                view,
                &line.right_inline,
                offset.x,
                to_egui(colors.right_bg),
                to_egui(colors.inline),
                i,
                tab_id,
                palette,
            ),
            None => widgets::paint_hatch(painter, row_r, to_egui(ghost_bg), to_egui(ghost_hatch)),
        }
    }
    // Current-group overlay (navigation target highlight).
    if let Some(group) = file.model.groups.get(file.current_group) {
        let y0 = pane_l.min.y + group.start as f32 * LINE_H - offset.y;
        let y1 = pane_l.min.y + group.end as f32 * LINE_H - offset.y;
        if y1 >= pane_l.min.y && y0 <= pane_l.max.y {
            let overlay = Rect::from_min_max(
                Pos2::new(pane_l.min.x, y0.max(pane_l.min.y)),
                Pos2::new(pane_r.max.x, y1.min(pane_l.max.y)),
            );
            painter.rect_filled(overlay, 0.0, to_egui(CURRENT_GROUP_OVERLAY));
        }
    }
}

/// Center-gutter one-click copy arrows for every visible changed row
/// (UI-04). Each arrow maps its row back to the owning changed-group index.
#[allow(clippy::too_many_arguments)]
fn paint_gutter_arrows(
    ui: &mut Ui,
    painter: &egui::Painter,
    _tab_id: &TabId,
    file: &FileTabState,
    gutter: Rect,
    offset: crate::state::Vec2,
    actions: &mut Vec<FileViewAction>,
    palette: &EditorPalette,
) {
    painter.rect_filled(gutter, 0.0, to_egui(palette.panel_bg));
    let first = (offset.y / LINE_H).floor().max(0.0) as usize;
    let last =
        (((offset.y + gutter.height()) / LINE_H).ceil() as usize).min(file.model.lines.len());
    for (group_index, group) in file.model.groups.iter().enumerate() {
        if group.end <= first || group.start >= last {
            continue;
        }
        for i in group.start.max(first)..group.end.min(last) {
            let y = gutter.min.y + i as f32 * LINE_H - offset.y;
            let row = Rect::from_min_max(
                Pos2::new(gutter.min.x + 2.0, y + 1.0),
                Pos2::new(gutter.max.x - 2.0, y + LINE_H - 1.0),
            );
            let mid = gutter.center().x;
            let to_left = Rect::from_min_max(row.min, Pos2::new(mid - 2.0, row.max.y));
            let to_right = Rect::from_min_max(Pos2::new(mid + 2.0, row.min.y), row.max);
            if arrow_button(ui, painter, to_right, "→", palette) {
                actions.push(FileViewAction::CopyGroup {
                    group: group_index,
                    to_right: true,
                });
            }
            if arrow_button(ui, painter, to_left, "←", palette) {
                actions.push(FileViewAction::CopyGroup {
                    group: group_index,
                    to_right: false,
                });
            }
        }
    }
}

/// Widest expanded line of both panes → horizontal content width (pixels).
fn max_content_width(file: &FileTabState, char_w: f32) -> f32 {
    let mut max_chars = 0usize;
    for line in &file.model.lines {
        if let Some(view) = &line.left {
            max_chars = max_chars.max(expanded_len(&view.text));
        }
        if let Some(view) = &line.right {
            max_chars = max_chars.max(expanded_len(&view.text));
        }
    }
    LINE_NUM_W + 8.0 + max_chars as f32 * char_w
}
/// Paints one line inside a pane (line number + text + inline highlights).
#[allow(clippy::too_many_arguments)]
fn paint_line(
    painter: &egui::Painter,
    ui: &egui::Ui,
    row: Rect,
    view: &compare_core::LineView,
    inline: &[compare_core::InlineSpan],
    scroll_x: f32,
    bg: Color32,
    inline_bg: Color32,
    _row_index: usize,
    _tab_id: &TabId,
    palette: &EditorPalette,
) {
    painter.rect_filled(row, 0.0, bg);
    // Line number.
    painter.text(
        Pos2::new(
            row.left() + LINE_NUM_W - 6.0 - scroll_x.clamp(0.0, LINE_NUM_W),
            row.center().y,
        ),
        Align2::RIGHT_CENTER,
        format!("{}", view.line_number),
        egui::FontId::monospace(11.0),
        to_egui(palette.text_muted),
    );
    let (text, spans) = crate::viewmodel::expand_tabs_with_spans(&view.text, inline, TABSTOP);
    let text_x = row.left() + LINE_NUM_W - scroll_x;
    // Inline highlights behind the text.
    for span in &spans {
        if span.end > span.start {
            let sx = text_x + span.start as f32 * char_width_hint(ui);
            let sw = (span.end - span.start) as f32 * char_width_hint(ui);
            let rect =
                Rect::from_min_size(Pos2::new(sx, row.top() + 1.0), Vec2::new(sw, LINE_H - 2.0));
            painter.rect_filled(rect, Rounding::same(2.0), inline_bg);
        }
    }
    painter.text(
        Pos2::new(text_x, row.center().y),
        Align2::LEFT_CENTER,
        &text,
        egui::FontId::monospace(FONT_SIZE),
        to_egui(palette.text),
    );
}

/// Approximate monospace advance width (px) at the body font size; tab
/// expansion and inline highlight spans are pixel-positioned with it.
fn char_width_hint(_ui: &egui::Ui) -> f32 {
    7.25
}

/// Paints the diff minimap: colored ticks for every changed group + click/
/// drag jump (location pane).
#[allow(clippy::too_many_arguments)]
fn paint_minimap(
    ui: &egui::Ui,
    painter: &egui::Painter,
    rect: Rect,
    groups: &[std::ops::Range<usize>],
    total_lines: usize,
    scroll: &mut SyncedScroll,
    tab_id: &TabId,
    palette: &EditorPalette,
) {
    painter.rect_filled(rect, 0.0, to_egui(palette.panel_bg));
    if total_lines == 0 {
        return;
    }
    let track = rect.shrink2(Vec2::new(3.0, 2.0));
    // Viewport indicator.
    let total_h = total_lines as f32 * LINE_H;
    let frac_start = (scroll.offset.y / total_h).clamp(0.0, 1.0);
    let frac_size = (scroll.viewport.y / total_h).clamp(0.02, 1.0);
    let vp_rect = Rect::from_min_max(
        Pos2::new(track.left(), track.top() + track.height() * frac_start),
        Pos2::new(
            track.right(),
            track.top() + track.height() * (frac_start + frac_size).min(1.0),
        ),
    );
    painter.rect_filled(
        vp_rect,
        1.0,
        Color32::from_rgba_premultiplied(
            palette.scroll_thumb.r,
            palette.scroll_thumb.g,
            palette.scroll_thumb.b,
            160,
        ),
    );

    for group in groups {
        let start_frac = group.start as f32 / total_lines as f32;
        let end_frac =
            (group.end as f32 / total_lines as f32).max(start_frac + 1.0 / total_lines as f32);
        let y0 = track.top() + track.height() * start_frac;
        let y1 = track.top() + track.height() * end_frac;
        let color = to_egui(MINIMAP_TICK);
        let tick = Rect::from_min_max(
            Pos2::new(track.left(), y0),
            Pos2::new(track.right(), y1.max(y0 + 1.5)),
        );
        painter.rect_filled(tick, 1.0, color);
    }

    // Click / drag to jump.
    let response = ui.interact(
        rect,
        egui::Id::new(("minimap", tab_id.as_str())),
        Sense::click_and_drag(),
    );
    let engage = response.clicked() || response.dragged();
    if engage {
        if let Some(pos) = response.interact_pointer_pos() {
            let frac = ((pos.y - track.top()) / track.height()).clamp(0.0, 1.0);
            scroll.center_on(frac * total_h);
        }
    }
}

/// Minimal horizontal scrollbar; returns the content-space drag delta.
fn horizontal_scrollbar(
    ui: &egui::Ui,
    id: &str,
    track: Rect,
    offset: f32,
    content: f32,
    viewport: f32,
    palette: &EditorPalette,
) -> f32 {
    let max_offset = (content - viewport).max(0.0);
    if max_offset <= 0.0 || content <= 0.0 {
        return 0.0;
    }
    let fraction = (viewport / content).clamp(0.02, 1.0);
    let thumb_w = (track.width() * fraction).max(24.0);
    let scrollable = track.width() - thumb_w;
    let thumb_x = track.left()
        + if max_offset > 0.0 {
            offset / max_offset * scrollable
        } else {
            0.0
        };
    let thumb = Rect::from_min_size(
        Pos2::new(thumb_x, track.top() + 1.0),
        Vec2::new(thumb_w, track.height() - 2.0),
    );
    let response = ui.interact(track, egui::Id::new(id), Sense::drag());
    let mut delta = 0.0;
    if response.dragged() && scrollable > 0.0 {
        delta = response.drag_delta().x * (max_offset / scrollable);
    }
    let painter = ui.painter();
    painter.rect_filled(track, 2.0, to_egui(palette.scroll_track));
    painter.rect_filled(thumb, 3.0, to_egui(palette.scroll_thumb));
    delta
}

/// A tiny click target painted as text.
fn arrow_button(
    ui: &egui::Ui,
    painter: &egui::Painter,
    rect: Rect,
    label: &str,
    palette: &EditorPalette,
) -> bool {
    let response = ui.interact(
        rect,
        egui::Id::new(("file-arrow", rect.min.x as i32, rect.min.y as i32)),
        Sense::click(),
    );
    let hover = response.hovered();
    painter.rect_filled(
        rect,
        4.0,
        if hover {
            to_egui(palette.row_hover)
        } else {
            to_egui(palette.arrow_bg)
        },
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(13.0),
        to_egui(contrasting_text(palette.arrow_bg)),
    );
    response.clicked()
}
fn expanded_len(text: &str) -> usize {
    text.chars()
        .map(|c| if c == '\t' { TABSTOP } else { 1 })
        .sum()
}
