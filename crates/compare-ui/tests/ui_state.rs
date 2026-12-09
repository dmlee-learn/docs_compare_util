//! Phase 4 integration contract tests (UI-01..UI-04), driven through the
//! public headless API of `compare-ui` (no egui/eframe needed):
//!
//! * UI-01 — file-tab dedup: the exact left/right pair opens once; a repeat
//!   focuses the existing tab.
//! * UI-02 — diff color families: deleted=red-left+ghost-right,
//!   inserted=ghost-left+blue-right, modified=amber on BOTH sides, and all
//!   four families mutually distinct.
//! * UI-03 — synchronized scroll: both panes read ONE shared offset and it
//!   stays clamped to the content bounds.
//! * UI-04 — gutter copy merge (`to_right`): copying a changed group from
//!   left to right resolves the diff.

use compare_core::{ChangeType, CompareRules, TextDiffOptions};

use compare_ui::colors::{ghost_colors, line_pair_colors, ThemeKind};
use compare_ui::state::{local_side, FilePair, SyncedScroll, Vec2, WorkspaceController};
use compare_ui::viewmodel::{copy_group, FileDiffModel};

fn pair() -> FilePair {
    FilePair {
        left_path: "C:/l/a.txt".into(),
        right_path: "C:/r/a.txt".into(),
    }
}

/// UI-01: opening the same file pair twice must not duplicate the tab.
#[test]
fn ui01_file_tab_dedup_focuses_existing() {
    let mut ws = WorkspaceController::new();
    let first = ws.open_file_tab(
        pair(),
        local_side("C:/l".into()),
        local_side("C:/r".into()),
        None,
        CompareRules::default(),
    );
    assert!(first.created, "first open creates a tab");
    assert_eq!(ws.active_id().cloned(), Some(first.tab_id.clone()));
    assert_eq!(ws.tabs().len(), 1);

    let second = ws.open_file_tab(
        pair(),
        local_side("C:/l".into()),
        local_side("C:/r".into()),
        None,
        CompareRules::default(),
    );
    assert!(!second.created, "re-opening the same pair must not create");
    assert_eq!(second.tab_id, first.tab_id, "same tab is focused");
    assert_eq!(ws.active_id().cloned(), Some(first.tab_id));
    assert_eq!(ws.tabs().len(), 1, "still exactly one file tab");
}

/// UI-02: color families (agents.md §4.D.3).
#[test]
fn ui02_color_families() {
    let light_theme_pure_backgrounds = line_pair_colors(ChangeType::Equal, ThemeKind::Light);
    let light_luminance = 0.299 * f32::from(light_theme_pure_backgrounds.left_bg.r)
        + 0.587 * f32::from(light_theme_pure_backgrounds.left_bg.g)
        + 0.114 * f32::from(light_theme_pure_backgrounds.left_bg.b);
    assert!(
        light_luminance >= 128.0,
        "light theme identical background must be pastel"
    );
    let dark_ghost = ghost_colors(ThemeKind::Dark).0;
    let equal = line_pair_colors(ChangeType::Equal, ThemeKind::Dark);
    let deleted = line_pair_colors(ChangeType::Deleted, ThemeKind::Dark);
    let inserted = line_pair_colors(ChangeType::Inserted, ThemeKind::Dark);
    let modified = line_pair_colors(ChangeType::Modified, ThemeKind::Dark);

    // Deleted content exists ONLY on the left: warm red there, grey ghost right.
    assert!(deleted.left_bg.r > deleted.left_bg.g && deleted.left_bg.r > deleted.left_bg.b);
    assert_eq!(deleted.right_bg, dark_ghost);

    // Inserted content exists ONLY on the right: grey ghost left, cool blue/green right.
    assert_eq!(inserted.left_bg, dark_ghost);
    assert!(inserted.right_bg.b > inserted.right_bg.r || inserted.right_bg.g > inserted.right_bg.r);

    // Modified: amber tint on BOTH sides.
    assert_eq!(modified.left_bg, modified.right_bg);
    assert!(modified.left_bg.r > modified.left_bg.b && modified.left_bg.g > modified.left_bg.b);

    // The four families are mutually distinct.
    let set = [
        equal.left_bg,
        deleted.left_bg,
        inserted.right_bg,
        modified.left_bg,
    ];
    for i in 0..set.len() {
        for j in i + 1..set.len() {
            assert_ne!(set[i], set[j]);
        }
    }
}

/// UI-03: both panes read one shared offset, clamped to content bounds.
#[test]
fn ui03_scroll_panes_share_one_clamped_offset() {
    let mut s = SyncedScroll::new();
    s.set_viewport(Vec2::new(800.0, 600.0));
    s.set_content(Vec2::new(1200.0, 5000.0));

    s.scroll_by(Vec2::new(0.0, -900.0));
    assert_eq!(s.left(), Vec2::new(0.0, 900.0));
    assert_eq!(s.left(), s.right(), "left and right panes never drift");

    s.scroll_by(Vec2::new(0.0, -999_999.0));
    assert_eq!(s.left().y, 4400.0, "clamped to content - viewport");

    s.scroll_by(Vec2::new(999_999.0, 0.0));
    assert_eq!(s.left().x, 0.0, "clamped to zero on the left edge");
    assert_eq!(s.left(), s.right());
}

/// UI-04: gutter copy left → right resolves the changed group.
#[test]
fn ui04_copy_group_to_right_resolves_diff() {
    let options = TextDiffOptions::default();
    let model = FileDiffModel::compute("old\nsame\n", "new\nsame\n", &options);
    assert_eq!(model.group_count(), 1, "one changed group expected");

    let (_, right) = copy_group(
        &model.lines,
        model.groups[0].clone(),
        true,
        "old\nsame\n",
        "new\nsame\n",
    )
    .expect("copy must apply");
    assert_eq!(right, "old\nsame\n", "right now matches left");

    let resolved = FileDiffModel::compute("old\nsame\n", &right, &options);
    assert_eq!(resolved.group_count(), 0, "diff resolved after copy");
}
