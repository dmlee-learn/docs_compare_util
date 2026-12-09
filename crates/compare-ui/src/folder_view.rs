//! Folder-comparison tab view: collapsible 1:1 aligned left/right tree with
//! hatched empty placeholder slots on the missing side (agents.md §4.D.2),
//! status badges, per-row copy arrows, display filters and sync triggers.

use std::time::SystemTime;

use chrono::{DateTime, Utc};
use egui::{Color32, Pos2, Rect, Sense, Ui, Vec2};

use compare_core::AlignedDirRow;

use crate::colors::{contrasting_text, to_egui, EditorPalette, SELECTION};
use crate::state::{FolderDisplayRow, FolderPhase, FolderTabState, RunStatus};

/// One folder-table row height.
const ROW_H: f32 = 24.0;
/// Shared folder-row font size so every cell (name, size, arrows) renders
/// with identical vertical metrics inside the fixed row height.
const ROW_FONT_SIZE: f32 = 13.0;
/// Column layout: [left pane][center gutter][right pane].
const NAME_COL: f32 = 260.0;
/// Horizontal indent per tree depth level.
const TREE_INDENT: f32 = 16.0;
/// Deepest rendered indent (deeper levels clamp to keep names readable).
const MAX_TREE_DEPTH: usize = 10;
/// Size + modified column width (name, size, modified all in right pane cell).
const SIZE_COL: f32 = 150.0;
const BADGE_COL: f32 = 104.0;
const ARROW_COL: f32 = 88.0;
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
    /// Load folder listing only (metadata, no content verification).
    LoadListing,
    /// Start content verification on the already-listed rows.
    StartVerify,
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
    /// Right-click context menu: open this row's file pair in a file tab.
    CompareFilePair {
        left_path: String,
        right_path: String,
    },
    /// Right-click context menu: compare this row's file pair in the CURRENT
    /// folder tab (converts the folder view into a file view, no new tab).
    CompareInline {
        left_path: String,
        right_path: String,
    },
    /// Right-click context menu: open this row's folder pair in a new folder
    /// comparison tab (drill into the subdirectory).
    CompareFolder {
        left_path: String,
        right_path: String,
    },
}

/// Renders one folder comparison tab body; returns the user's actions.
pub fn show(
    ui: &mut Ui,
    folder: &mut FolderTabState,
    palette: &EditorPalette,
) -> Vec<FolderViewAction> {
    let mut actions = Vec::new();

    ui.horizontal(|ui| {
        match folder.status {
            RunStatus::Running => {
                if ui.button("⏹ 취소").clicked() {
                    actions.push(FolderViewAction::Cancel);
                }
                ui.add(egui::Spinner::new().size(14.0));
                let (completed, current) = folder.progress.clone();
                let stage = match folder.phase {
                    FolderPhase::Verifying => "내용 비교 중…",
                    _ => "목록 수집 중…",
                };
                ui.label(egui::RichText::new(format!("{stage} {completed}행 · {current}")).weak());
            }
            _ => {
                let is_listed = !folder.rows.is_empty();
                let label = if folder.status == RunStatus::Idle {
                    "📂 열기"
                } else {
                    "🔄 다시 열기"
                };
                if ui.button(label).clicked() {
                    actions.push(FolderViewAction::LoadListing);
                }
                if is_listed && folder.status != RunStatus::Running {
                    if ui.button("🔍 내용 비교 시작").clicked() {
                        actions.push(FolderViewAction::StartVerify);
                    }
                }
            }
        }
        ui.separator();
        ui.checkbox(&mut folder.hide_identical, "동일 항목 숨기기");
        ui.checkbox(&mut folder.compare_content, "내용 비교");
        ui.separator();
        ui.label("파일/폴더 검색:");
        ui.text_edit_singleline(&mut folder.search);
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
                ui.centered_and_justified(|ui| {
                    ui.label(
                        "비교 대상이 준비되었습니다. '열기 (목록만)'을 누르면 폴더/파일 목록을 표시한 뒤 \
                         '내용 비교 시작'을 눌러 내용 비교를 진행합니다.",
                    );
                });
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

    let visible = folder.visible_rows();
    if visible.is_empty() {
        let message = if folder.status == RunStatus::Done {
            "차이를 찾지 못했습니다."
        } else {
            "표시할 항목이 없습니다."
        };
        ui.centered_and_justified(|ui| ui.label(message));
        return actions;
    }

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // 행 사이 선 제거: 배경색만으로 줄을 구분하도록 간격을 0으로 맞춤
            ui.spacing_mut().item_spacing.y = 0.0;
            for (display_index, item) in visible.iter().enumerate() {
                paint_dir_row(ui, folder, display_index, item, &mut actions, palette);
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

/// Paints ONE tree row: left pane, center gutter (badge + copy arrows),
/// right pane. A missing side always renders a hatched placeholder of the
/// exact same row height so both sides never drift apart (agents.md
/// §4.D.2). Clicking a directory row toggles its expansion.
fn paint_dir_row(
    ui: &mut Ui,
    folder: &mut FolderTabState,
    display_index: usize,
    item: &FolderDisplayRow,
    actions: &mut Vec<FolderViewAction>,
    palette: &EditorPalette,
) {
    let row = &item.row;
    let (row_rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click());
    let painter = ui.painter_at(row_rect);
    let bg = if display_index % 2 == 0 {
        to_egui(palette.row_bg_alt1)
    } else {
        to_egui(palette.row_bg_alt2)
    };
    painter.rect_filled(row_rect, 0.0, bg);
    if folder.selected == Some(display_index) {
        let border = Rect::from_min_max(
            row_rect.min,
            Pos2::new(row_rect.max.x, row_rect.min.y + 2.0),
        );
        painter.rect_filled(border, 0.0, to_egui(SELECTION));
    }
    if response.clicked() {
        folder.selected = Some(display_index);
        if item.is_dir {
            folder.toggle_expanded(&row.relative_path);
        }
    }
    if response.double_clicked() && !item.is_dir {
        let (left_path, right_path) = row_pair_paths(folder, row);
        if left_path.is_some() || right_path.is_some() {
            actions.push(FolderViewAction::OpenFilePair {
                left_path: left_path.unwrap_or_default(),
                right_path: right_path.unwrap_or_default(),
            });
        }
    }

    // 우클릭 컨텍스트 메뉴: 파일/폴더 비교
    let (left_path, right_path) = row_pair_paths(folder, row);
    let both_sides_exist = left_path.is_some() && right_path.is_some();
    response.context_menu(|ui| {
        if both_sides_exist {
            // 비교 버튼들을 고정 너비로 한 줄에 배치 (경로 길이 변화에 영향 받지 않음)
            ui.horizontal(|ui| {
                ui.set_min_width(140.0);
                if !item.is_dir {
                    // 파일 행: 파일 비교 탭 열기
                    if ui
                        .add(egui::Button::new("비교하기 (새 탭)").min_size(egui::vec2(140.0, 0.0)))
                        .clicked()
                    {
                        actions.push(FolderViewAction::CompareFilePair {
                            left_path: left_path.clone().unwrap_or_default(),
                            right_path: right_path.clone().unwrap_or_default(),
                        });
                    }
                    if ui
                        .add(
                            egui::Button::new("비교하기 (현재 뷰)").min_size(egui::vec2(140.0, 0.0)),
                        )
                        .clicked()
                    {
                        actions.push(FolderViewAction::CompareInline {
                            left_path: left_path.clone().unwrap_or_default(),
                            right_path: right_path.clone().unwrap_or_default(),
                        });
                    }
                } else {
                    // 디렉토리 행: 해당 폴더로 새 폴더 비교 탭 열기
                    if ui
                        .add(
                            egui::Button::new("이 폴더 비교 (새 탭)").min_size(egui::vec2(140.0, 0.0)),
                        )
                        .clicked()
                    {
                        actions.push(FolderViewAction::CompareFolder {
                            left_path: left_path.clone().unwrap_or_default(),
                            right_path: right_path.clone().unwrap_or_default(),
                        });
                    }
                }
            });
        }
        if item.is_dir {
            if ui.button("폴더 확장/축소").clicked() {
                folder.toggle_expanded(&row.relative_path);
            }
        }
    });

    let total_width = row_rect.width();
    let side_width = ((total_width - CENTER_W) / 2.0).max(100.0);
    let left_rect = Rect::from_min_size(row_rect.min, Vec2::new(side_width, ROW_H));
    let gutter_rect = Rect::from_min_max(
        Pos2::new(row_rect.min.x + side_width, row_rect.min.y),
        Pos2::new(row_rect.min.x + side_width + CENTER_W, row_rect.max.y),
    );
    // 오른쪽 pane이 row_rect를 벗어나지 않도록 클램프 (윈도우 축소 시 오른쪽이 안 보이는 버그 방지)
    let right_width = (row_rect.max.x - gutter_rect.max.x).max(0.0);
    let right_rect = Rect::from_min_size(
        Pos2::new(gutter_rect.max.x, row_rect.min.y),
        Vec2::new(right_width, ROW_H),
    );
    let expandable = item.is_dir && item.has_children;
    paint_entry(
        &painter,
        left_rect,
        row.left.as_ref(),
        true,
        item.depth,
        expandable,
        item.expanded,
        palette,
        row.status,
    );
    paint_entry(
        &painter,
        right_rect,
        row.right.as_ref(),
        false,
        item.depth,
        expandable,
        item.expanded,
        palette,
        row.status,
    );
    paint_gutter(ui, &painter, gutter_rect, row, actions, palette);
}

/// Paints one side of an aligned tree row (expand arrow + icon + name +
/// size). A `None` entry renders nothing (blank space).
/// Status determines the text color of the entry name.
#[allow(clippy::too_many_arguments)]
fn paint_entry(
    painter: &egui::Painter,
    rect: Rect,
    entry: Option<&compare_vfs::FileEntry>,
    _left: bool,
    depth: usize,
    expandable: bool,
    expanded: bool,
    palette: &EditorPalette,
    status: compare_core::DirRowStatus,
) {
    let Some(entry) = entry else {
        return;
    };
    let name_rect = Rect::from_min_max(rect.min, Pos2::new(rect.min.x + NAME_COL, rect.max.y));
    // 크기 + 수정일은 각 pane의 가장 오른쪽에 고정 (윈도우 크기 변경 시에도 오른쪽 끝 유지)
    let size_rect = Rect::from_min_max(
        Pos2::new(rect.max.x - SIZE_COL, rect.min.y),
        Pos2::new(rect.max.x, rect.max.y),
    );
    let is_directory = entry.kind == compare_vfs::EntryKind::Directory;
    let arrow = if is_directory && expandable {
        if expanded {
            "▾ "
        } else {
            "▸ "
        }
    } else {
        ""
    };
    let icon = if is_directory { "📁" } else { "📄" };
    let indent = TREE_INDENT * depth.min(MAX_TREE_DEPTH) as f32;
    let text_color = to_egui(match status {
        compare_core::DirRowStatus::Identical => palette.text_identical,
        compare_core::DirRowStatus::Modified => palette.text_modified,
        compare_core::DirRowStatus::LeftOnly => palette.text_left_only,
        compare_core::DirRowStatus::RightOnly => palette.text_right_only,
        compare_core::DirRowStatus::TypeMismatch => palette.text_type_mismatch,
        compare_core::DirRowStatus::Error => palette.text_error,
    });
    let display_name = truncate_to_rect(
        &format!("{arrow}{icon} {}", entry.name),
        name_rect.width() as usize,
    );
    painter.text(
        Pos2::new(rect.min.x + 6.0 + indent, name_rect.center().y),
        egui::Align2::LEFT_CENTER,
        display_name,
        egui::FontId::proportional(ROW_FONT_SIZE),
        text_color,
    );
    let size_text = format_bytes(Some(entry.size));
    let modified_text = format_modified(entry.modified);
    let info_text = format!("{}  {}", size_text, modified_text);
    painter.text(
        Pos2::new(size_rect.max.x - 4.0, name_rect.center().y),
        egui::Align2::RIGHT_CENTER,
        info_text,
        egui::FontId::proportional(ROW_FONT_SIZE),
        text_color,
    );
}

/// `SystemTime`을 "YYYY-MM-DD HH:MM" 문자열로 포맷팅한다.
/// `None`이면 "-"를 반환한다.
fn format_modified(modified: Option<SystemTime>) -> String {
    match modified {
        Some(t) => {
            let dt: DateTime<Utc> = t.into();
            dt.format("%Y-%m-%d %H:%M").to_string()
        }
        None => "-".to_string(),
    }
}

/// 텍스트가 지정된 폭을 넘어가면 오른쪽을 줄임표(...)로 잘라 반환한다.
/// egui Painter::text는 자동 줄바꿈을 지원하지 않으므로 직접 처리한다.
fn truncate_to_rect(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut result = String::new();
    let mut count = 0usize;
    for c in text.chars() {
        if count >= max_chars.saturating_sub(3) {
            break;
        }
        result.push(c);
        count += 1;
    }
    result + "..."
}

/// Center gutter of one row: comparison symbol + copy arrows.
fn paint_gutter(
    ui: &mut Ui,
    painter: &egui::Painter,
    rect: Rect,
    row: &AlignedDirRow,
    actions: &mut Vec<FolderViewAction>,
    palette: &EditorPalette,
) {
    let arrow_rect = Rect::from_min_max(
        Pos2::new(rect.min.x + 2.0, rect.min.y + 2.0),
        Pos2::new(rect.max.x - 2.0, rect.max.y - 2.0),
    );
    let mid = arrow_rect.center().x;
    // 버튼 사이 여백 확보 (가로 크기 절반으로 축소)
    let button_width = 8.0;
    let to_right = Rect::from_min_max(arrow_rect.min, Pos2::new(mid - button_width, arrow_rect.max.y));
    let to_left = Rect::from_min_max(Pos2::new(mid + button_width, arrow_rect.min.y), arrow_rect.max);

    // 화살표 중간에 비교 상태 표시 (버튼 사이 여백에 위치)
    let status_symbol = match row.status {
        compare_core::DirRowStatus::Identical => "=",
        compare_core::DirRowStatus::Modified => "<>",
        compare_core::DirRowStatus::LeftOnly => "<",
        compare_core::DirRowStatus::RightOnly => ">",
        compare_core::DirRowStatus::TypeMismatch => "≠",
        compare_core::DirRowStatus::Error => "!",
    };
    let status_color = to_egui(match row.status {
        compare_core::DirRowStatus::Identical => palette.text_identical,
        compare_core::DirRowStatus::Modified => palette.text_modified,
        compare_core::DirRowStatus::LeftOnly => palette.text_left_only,
        compare_core::DirRowStatus::RightOnly => palette.text_right_only,
        compare_core::DirRowStatus::TypeMismatch => palette.text_type_mismatch,
        compare_core::DirRowStatus::Error => palette.text_error,
    });
    // 상태 기호는 버튼 사이 중앙에, 여백을 두고 표시
    painter.text(
        Pos2::new(mid, arrow_rect.center().y),
        egui::Align2::CENTER_CENTER,
        status_symbol,
        egui::FontId::proportional(ROW_FONT_SIZE),
        status_color,
    );

    let relative_path = row.relative_path.clone();
    if arrow_button(ui, painter, to_right, "→", palette) {
        actions.push(FolderViewAction::CopyRow {
            relative_path: relative_path.clone(),
            to_right: true,
        });
    }
    if arrow_button(ui, painter, to_left, "←", palette) {
        actions.push(FolderViewAction::CopyRow {
            relative_path,
            to_right: false,
        });
    }
}

/// Tiny painted click target for the copy arrows.
fn arrow_button(
    ui: &mut Ui,
    painter: &egui::Painter,
    rect: Rect,
    label: &str,
    palette: &EditorPalette,
) -> bool {
    let id = egui::Id::new(("folder-arrow", rect.min.x as i32, rect.min.y as i32));
    let response = ui.interact(rect, id, Sense::click());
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
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(ROW_FONT_SIZE),
        to_egui(contrasting_text(palette.arrow_bg)),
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
