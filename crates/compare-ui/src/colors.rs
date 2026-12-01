//! Diff color semantics (agents.md §4.D.3) and folder-row badges.
//!
//! Pure data — no `egui` dependency — so the UI-02 color-family contract is
//! unit-testable headlessly. `Color32` values are resolved to `egui` colors
//! by [`to_egui`] at render time.

use compare_core::{ChangeType, DirRowStatus};

/// RGBA color (8 bit per channel).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
}

/// One line-pair color scheme for the side-by-side file view.
///
/// * `left_bg` / `right_bg` — full-row backgrounds of each pane.
/// * `inline` — darker highlight behind the exact differing characters
///   ([`ChangeType::Modified`] only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinePairColors {
    pub left_bg: Rgba,
    pub right_bg: Rgba,
    pub inline: Rgba,
}

/// Muted grey used for the ghost/phantom block on the side WITHOUT content
/// (the hatched, non-editable placeholder row).
pub const GHOST_BG: Rgba = Rgba::new(96, 100, 108, 255);
/// Background of the ghost hatching strokes (drawn over [`GHOST_BG`]).
pub const GHOST_HATCH: Rgba = Rgba::new(140, 145, 155, 255);
/// Neutral background for identical content.
pub const IDENTICAL_BG: Rgba = Rgba::new(38, 40, 46, 255);
/// Editor default text color.
pub const TEXT: Rgba = Rgba::new(214, 216, 222, 255);
/// Muted text (line numbers, placeholders).
pub const TEXT_MUTED: Rgba = Rgba::new(140, 144, 154, 255);
/// Panel chrome background (headers, gutters, minimap track).
pub const PANEL_BG: Rgba = Rgba::new(30, 32, 37, 255);
/// Selection border.
pub const SELECTION: Rgba = Rgba::new(90, 160, 255, 255);

/// Warm red/coral family — content that exists ONLY on the left (deleted
/// from the right's point of view). Rendered on the LEFT pane, with a ghost
/// block on the right.
const DELETED_BG: Rgba = Rgba::new(112, 48, 48, 255);
const DELETED_INLINE: Rgba = Rgba::new(178, 58, 58, 255);

/// Cool blue/emerald family — content that exists ONLY on the right (added).
/// Rendered on the RIGHT pane, with a ghost block on the left.
const INSERTED_BG: Rgba = Rgba::new(38, 92, 110, 255);
const INSERTED_INLINE: Rgba = Rgba::new(52, 148, 138, 255);

/// Amber/soft-yellow family — both sides present but different, with a
/// darker saturated inline highlight of the exact changed characters.
const MODIFIED_BG: Rgba = Rgba::new(120, 96, 32, 255);
const MODIFIED_INLINE: Rgba = Rgba::new(186, 148, 44, 255);

/// Resolves the color scheme of one aligned line pair.
///
/// Presence beats absence: the side holding content gets its family color,
/// the other side always gets the ghost grey (both for deleted and inserted
/// rows). `Modified` colors BOTH sides amber with dark inline highlights.
pub fn line_pair_colors(change: ChangeType) -> LinePairColors {
    match change {
        ChangeType::Equal => LinePairColors {
            left_bg: IDENTICAL_BG,
            right_bg: IDENTICAL_BG,
            inline: IDENTICAL_BG,
        },
        ChangeType::Deleted => LinePairColors {
            left_bg: DELETED_BG,
            right_bg: GHOST_BG,
            inline: DELETED_INLINE,
        },
        ChangeType::Inserted => LinePairColors {
            left_bg: GHOST_BG,
            right_bg: INSERTED_BG,
            inline: INSERTED_INLINE,
        },
        ChangeType::Modified => LinePairColors {
            left_bg: MODIFIED_BG,
            right_bg: MODIFIED_BG,
            inline: MODIFIED_INLINE,
        },
    }
}

/// Folder-row status color (row tint + badge background).
pub fn dir_row_color(status: DirRowStatus) -> Rgba {
    match status {
        DirRowStatus::Identical => IDENTICAL_BG,
        DirRowStatus::Modified => MODIFIED_BG,
        DirRowStatus::LeftOnly => DELETED_BG,
        DirRowStatus::RightOnly => INSERTED_BG,
        DirRowStatus::TypeMismatch => Rgba::new(96, 62, 128, 255),
        DirRowStatus::Error => Rgba::new(140, 40, 40, 255),
    }
}

/// Short badge label shown in the folder view status column.
pub fn dir_row_badge(status: DirRowStatus) -> &'static str {
    match status {
        DirRowStatus::Identical => "내용 같음",
        DirRowStatus::Modified => "내용 다름",
        DirRowStatus::LeftOnly => "왼쪽만 있음",
        DirRowStatus::RightOnly => "오른쪽만 있음",
        DirRowStatus::TypeMismatch => "형식 불일치",
        DirRowStatus::Error => "오류",
    }
}

/// Converts to an `egui` color.
pub fn to_egui(c: Rgba) -> egui::Color32 {
    egui::Color32::from_rgba_premultiplied(c.r, c.g, c.b, c.a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleted_is_red_family_on_left_with_right_ghost() {
        let c = line_pair_colors(ChangeType::Deleted);
        assert!(c.left_bg.r > c.left_bg.g && c.left_bg.r > c.left_bg.b);
        assert_eq!(c.right_bg, GHOST_BG);
    }

    #[test]
    fn inserted_is_blue_family_on_right_with_left_ghost() {
        let c = line_pair_colors(ChangeType::Inserted);
        assert!(c.right_bg.b > c.right_bg.r || c.right_bg.g > c.right_bg.r);
        assert_eq!(c.left_bg, GHOST_BG);
    }

    #[test]
    fn modified_is_amber_on_both_sides() {
        let c = line_pair_colors(ChangeType::Modified);
        assert_eq!(c.left_bg, c.right_bg);
        assert!(c.left_bg.r > c.left_bg.b && c.left_bg.g > c.left_bg.b);
    }

    #[test]
    fn families_are_distinct() {
        let equal = line_pair_colors(ChangeType::Equal);
        let deleted = line_pair_colors(ChangeType::Deleted);
        let inserted = line_pair_colors(ChangeType::Inserted);
        let modified = line_pair_colors(ChangeType::Modified);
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
}
