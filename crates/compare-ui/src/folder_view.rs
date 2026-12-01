//! Folder-comparison tab view: strict 1:1 aligned left/right panes with
//! hatched empty placeholder slots on the missing side (agents.md §4.D.2),
//! status badges, per-row copy arrows, display filters and sync triggers.

use egui::{Color32, Pos2, Rect, Sense, Ui, Vec2};

use compare_core::AlignedDirRow;

use crate::colors::{
    dir_row_badge, dir_row_color, to_egui, GHOST_BG, GHOST_HATCH, SELECTION, TEXT, TEXT_MUTED,
};
use crate::state::{FolderTabState, RunStatus, TabId};
use crate::widgets;

/// One folder-table row height.
const ROW_H: f32 = 24.0;
/// Column layout: [left pane][center gutter][right pane].
const NAME_COL: f32 = 300.0;
const SIZE_COL: f32 = 76.0;
const BADGE_COL: f32 = 104.0;
const ARROW_COL: f32 = 88.0;
const SIDE_W: f32 = NAME_COL + SIZE_COL;
const CENTER_W: f32 = BADGE_COL + ARROW_COL;

/// Actions the folder view requests from the app layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderViewAction {
    /// Double-clicked a file row: open (or focus) its file comparison tab.
    OpenFilePair {
        left_path: String,
        right_path: String,
    },
    /// Pressed a per-row copy arrow (stream copy of that single row).
    CopyRow {
        relative_path: String,
        to_right: bool,
    },
    /// (Re-)run the comparison.
    StartCompare,
    /// Cancel the running comparison.
    Cancel,
    ToggleHideIdentical,
    ToggleCompareContent,
    ToggleIgnoreCrlf,
    ToggleIgnoreWhitespace,
    /// Plan + apply a 2-way sync over ALL rows.
    Sync {
        to_right: bool,
    },
}

/// Renders one folder comparison tab body; returns the user's actions.
pub fn show(ui: &mut Ui, tab_id: &TabId, folder: &mut FolderTabState) -> Vec<FolderViewAction> {
    let mut actions = Vec::new();

    ui.horizontal(|ui| {
        match folder.status {
            RunStatus::Running => {
                if ui.button("⏹ 취소").clicked() {
                    actions.push(FolderViewAction::Cancel);
                }
                ui.add(egui::Spinner::new().size(14.0));
                let (completed, current) = folder.progress.clone();
                ui.label(egui::RichText::new(format!("{completed}행 처리 중… {current}")).weak());
            }
            _ => {
                let label = if folder.status == RunStatus::Idle {
                    "🔍 비교 시작"
                } else {
                    "🔄 다시 비교"
                };
                if ui.button(label).clicked() {
                    actions.push(FolderViewAction::StartCompare);
                }
            }
        }
        ui.separator();
        ui.checkbox(&mut folder.hide_identical, "동일 항목 숨기기");
        ui.checkbox(&mut folder.compare_content, "내용 비교");
        ui.separator();
        ui.label("규칙:");
        ui.checkbox(&mut folder.rules.ignore_crlf, "CRLF 무시");
        ui.checkbox(&mut folder.rules.ignore_whitespace, "공백 무시");
        ui.separator();
        if ui.button("→ 오른쪽으로 동기화").clicked() {
            actions.push(FolderViewAction::Sync { to_right: true });
        }
        if ui.button("← 왼쪽으로 동기화").clicked() {
            actions.push(FolderViewAction::Sync { to_right: false });
        }
    });

    let summary = folder.summary;
    ui.horizontal_wrapped(|ui| {
        ui.label(format!(
            "총 {} · 같음 {} · 다름 {} · 왼쪽만 {} · 오른쪽만 {} · 형식 불일치 {} · 오류 {}",
            summary.total_rows,
            summary.identical,
            summary.modified,
            summary.left_only,
            summary.right_only,
            summary.type_mismatch,
            summary.errors
        ));
        if let Some(error) = folder.error.clone() {
            ui.colored_label(Color32::from_rgb(255, 128, 128), error);
        }
    });
    ui.separator();

    if folder.rows.is_empty() {
        match folder.status {
            RunStatus::Idle => {
                ui.centered_and_justified(|ui| ui.label("비교를 시작하세요."));
            }
            RunStatus::Running => {
                ui.centered_and_justified(|ui| ui.label("비교 중…"));
            }
            RunStatus::Done => {
                ui.centered_and_justified(|ui| ui.label("차이를 찾지 못했습니다."));
            }
            RunStatus::Failed => {}
        }
        return actions;
    }

    let rows: Vec<AlignedDirRow> = folder.display_rows().into_iter().cloned().collect();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (display_index, row) in rows.iter().enumerate() {
                paint_dir_row(ui, tab_id, folder, display_index, row, &mut actions);
            }
        });
    actions
}

/// Formats a byte count for the size column (dashes for unknown sizes).
fn format_bytes(size: Option<u64>) -> String {
    match size {
        None => String::from("—"),
        Some(n) if n < 1024 => format!("{n} B"),
        Some(n) if n < 1024 * 1024 => format!("{:.1} KB", n as f64 / 1024.0),
        Some(n) if n < 1024 * 1024 * 1024 => format!("{:.1} MB", n as f64 / (1024.0 * 1024.0)),
        Some(n) => format!("{:.2} GB", n as f64 / (1024.0 * 1024.0 * 1024.0)),
    }
}

/// Joins a comparison root with a row's relative path (the file-tab open
/// key). Roots never end in a separator here, and mixed `/`/`\` separators
/// are accepted by both local filesystems and FTP servers.
fn join_root(root: &str, rel: &str) -> String {
    format!("{}/{}", root.trim_end_matches(['/', '\\']), rel)
}

/// Full path of each present side (used to open file comparison tabs).
fn row_pair_paths(
    folder: &FolderTabState,
    row: &AlignedDirRow,
) -> (Option<String>, Option<String>) {
    let left = row
        .left
        .as_ref()
        .map(|_| join_root(&folder.left.root, &row.relative_path));
    let right = row
        .right
        .as_ref()
        .map(|_| join_root(&folder.right.root, &row.relative_path));
    (left, right)
}

/// Paints ONE 1:1 aligned row: left pane, center gutter (badge + copy
/// arrows), right pane. A missing side always renders a hatched placeholder
/// of the exact same row height so both sides never drift apart
/// (agents.md §4.D.2).
fn paint_dir_row(
    ui: &mut Ui,
    _tab_id: &TabId,
    folder: &mut FolderTabState,
    display_index: usize,
    row: &AlignedDirRow,
    actions: &mut Vec<FolderViewAction>,
) {
    let (row_rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click());
    let painter = ui.painter_at(row_rect);
    let tint = to_egui(dir_row_color(row.status));
    painter.rect_filled(row_rect, 0.0, tint);
    if folder.selected == Some(display_index) {
        let border = Rect::from_min_max(
            row_rect.min,
            Pos2::new(row_rect.max.x, row_rect.min.y + 2.0),
        );
        painter.rect_filled(border, 0.0, to_egui(SELECTION));
    }
    if response.clicked() {
        folder.selected = Some(display_index);
    }
    if response.double_clicked() {
        let is_dir = |entry: Option<&compare_vfs::FileEntry>| matches!(entry, Some(entry) if entry.kind == compare_vfs::EntryKind::Directory);
        if !is_dir(row.left.as_ref()) && !is_dir(row.right.as_ref()) {
            let (left_path, right_path) = row_pair_paths(folder, row);
            if left_path.is_some() || right_path.is_some() {
                actions.push(FolderViewAction::OpenFilePair {
                    left_path: left_path.unwrap_or_default(),
                    right_path: right_path.unwrap_or_default(),
                });
            }
        }
    }

    let left_rect = Rect::from_min_size(row_rect.min, Vec2::new(SIDE_W, ROW_H));
    let gutter_rect = Rect::from_min_max(
        Pos2::new(row_rect.min.x + SIDE_W, row_rect.min.y),
        Pos2::new(row_rect.min.x + SIDE_W + CENTER_W, row_rect.max.y),
    );
    let right_rect = Rect::from_min_max(
        Pos2::new(gutter_rect.max.x, row_rect.min.y),
        Pos2::new(row_rect.max.x, row_rect.max.y),
    );
    paint_entry(&painter, left_rect, row.left.as_ref(), true);
    paint_entry(&painter, right_rect, row.right.as_ref(), false);
    paint_gutter(ui, &painter, gutter_rect, row, actions);
}

/// Paints one side of an aligned row (icon + name + size). A `None` entry
/// renders the hatched empty placeholder so the opposite side stays
/// horizontally aligned at the same row index (agents.md §4.D.2).
fn paint_entry(
    painter: &egui::Painter,
    rect: Rect,
    entry: Option<&compare_vfs::FileEntry>,
    left: bool,
) {
    let Some(entry) = entry else {
        widgets::paint_hatch(painter, rect, to_egui(GHOST_BG), to_egui(GHOST_HATCH));
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            if left {
                "왼쪽에만 있음"
            } else {
                "오른쪽에만 있음"
            },
            egui::FontId::proportional(11.0),
            to_egui(TEXT_MUTED),
        );
        return;
    };
    let name_rect = Rect::from_min_max(rect.min, Pos2::new(rect.min.x + NAME_COL, rect.max.y));
    let size_rect = Rect::from_min_max(name_rect.max, rect.max);
    let icon = if entry.kind == compare_vfs::EntryKind::Directory {
        "📁"
    } else {
        "📄"
    };
    painter.text(
        Pos2::new(name_rect.min.x + 6.0, name_rect.center().y),
        egui::Align2::LEFT_CENTER,
        format!("{icon} {}", entry.name),
        egui::FontId::proportional(13.0),
        to_egui(TEXT),
    );
    painter.text(
        Pos2::new(size_rect.center().x, size_rect.center().y),
        egui::Align2::CENTER_CENTER,
        format_bytes(Some(entry.size)),
        egui::FontId::monospace(11.0),
        to_egui(TEXT_MUTED),
    );
}

/// Center gutter of one row: status badge + one-click copy arrows
/// (row-level streaming sync).
fn paint_gutter(
    ui: &mut Ui,
    painter: &egui::Painter,
    rect: Rect,
    row: &AlignedDirRow,
    actions: &mut Vec<FolderViewAction>,
) {
    let badge_rect = Rect::from_min_size(
        Pos2::new(rect.min.x + 2.0, rect.center().y - 9.0),
        Vec2::new(BADGE_COL - 10.0, 18.0),
    );
    widgets::badge(
        ui,
        painter,
        badge_rect,
        dir_row_badge(row.status),
        dir_row_color(row.status),
    );

    let arrow_rect = Rect::from_min_max(
        Pos2::new(rect.min.x + BADGE_COL, rect.min.y + 2.0),
        Pos2::new(rect.max.x - 2.0, rect.max.y - 2.0),
    );
    let mid = arrow_rect.center().x;
    let to_right = Rect::from_min_max(arrow_rect.min, Pos2::new(mid - 2.0, arrow_rect.max.y));
    let to_left = Rect::from_min_max(Pos2::new(mid + 2.0, arrow_rect.min.y), arrow_rect.max);
    let relative_path = row.relative_path.clone();
    if arrow_button(ui, painter, to_right, "→") {
        actions.push(FolderViewAction::CopyRow {
            relative_path: relative_path.clone(),
            to_right: true,
        });
    }
    if arrow_button(ui, painter, to_left, "←") {
        actions.push(FolderViewAction::CopyRow {
            relative_path,
            to_right: false,
        });
    }
}
/// Tiny painted click target for the copy arrows.
fn arrow_button(ui: &mut Ui, painter: &egui::Painter, rect: Rect, label: &str) -> bool {
    let id = egui::Id::new(("folder-arrow", rect.min.x as i32, rect.min.y as i32));
    let response = ui.interact(rect, id, Sense::click());
    let hover = response.hovered();
    painter.rect_filled(
        rect,
        4.0,
        if hover {
            Color32::from_rgb(70, 76, 88)
        } else {
            Color32::from_rgb(48, 52, 60)
        },
    );
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(13.0),
        Color32::WHITE,
    );
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    use compare_core::DirRowStatus;

    #[test]
    fn format_bytes_scales_units() {
        assert_eq!(format_bytes(None), "—");
        assert_eq!(format_bytes(Some(512)), "512 B");
        assert_eq!(format_bytes(Some(2048)), "2.0 KB");
        assert_eq!(format_bytes(Some(5 * 1024 * 1024)), "5.0 MB");
    }

    #[test]
    fn row_pair_paths_join_folder_roots() {
        let folder = FolderTabState::new(
            crate::state::local_side("C:/data".into()),
            crate::state::local_side("D:/mirror".into()),
            compare_core::CompareRules::default(),
            true,
        );
        let row = AlignedDirRow {
            relative_path: "sub/a.txt".into(),
            left: Some(compare_vfs::FileEntry {
                name: "a.txt".into(),
                uri: "file:///C:/data/sub/a.txt".into(),
                kind: compare_vfs::EntryKind::File,
                size: 3,
                modified: None,
            }),
            right: None,
            status: DirRowStatus::LeftOnly,
        };
        let (left, right) = row_pair_paths(&folder, &row);
        assert_eq!(left.as_deref(), Some("C:/data/sub/a.txt"));
        assert_eq!(right, None, "LeftOnly row must not fabricate a right path");
    }
}
