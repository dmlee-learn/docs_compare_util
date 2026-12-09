//! Diff color semantics (agents.md §4.D.3) and folder-row badges.
//!
//! Pure data — no `egui` dependency — so the UI-02 color-family contract is
//! unit-testable headlessly. `Color32` values are resolved to `egui` colors
//! by [`to_egui`] at render time.

use std::collections::HashMap;

use compare_core::{ChangeType, DirRowStatus};
use serde::{Deserialize, Serialize};

/// RGBA color (8 bit per channel).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

/// Alternating row background 1 (white).
pub const ROW_BG_ALT1: Rgba = Rgba::new(255, 255, 255, 255);
/// Alternating row background 2 (light green).
pub const ROW_BG_ALT2: Rgba = Rgba::new(235, 255, 235, 255);

/// Text color for Identical status.
pub const TEXT_IDENTICAL: Rgba = Rgba::new(140, 144, 154, 255);
/// Text color for Modified status (amber).
pub const TEXT_MODIFIED: Rgba = Rgba::new(230, 190, 60, 255);
/// Text color for LeftOnly status (warm red).
pub const TEXT_LEFT_ONLY: Rgba = Rgba::new(230, 80, 80, 255);
/// Text color for RightOnly status (cool blue).
pub const TEXT_RIGHT_ONLY: Rgba = Rgba::new(60, 170, 220, 255);
/// Text color for TypeMismatch status (purple).
pub const TEXT_TYPE_MISMATCH: Rgba = Rgba::new(180, 100, 220, 255);
/// Text color for Error status (dark red).
pub const TEXT_ERROR: Rgba = Rgba::new(230, 50, 50, 255);

/// One theme's folder-view color settings that can be persisted to settings.json.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeColors {
    /// Text color for `Identical` status in folder view.
    pub text_identical: Rgba,
    /// Text color for `Modified` status in folder view.
    pub text_modified: Rgba,
    /// Text color for `LeftOnly` status in folder view.
    pub text_left_only: Rgba,
    /// Text color for `RightOnly` status in folder view.
    pub text_right_only: Rgba,
    /// Text color for `TypeMismatch` status in folder view.
    pub text_type_mismatch: Rgba,
    /// Text color for `Error` status in folder view.
    pub text_error: Rgba,
    /// Alternating row background 1 (folder view).
    pub row_bg_alt1: Rgba,
    /// Alternating row background 2 (folder view).
    pub row_bg_alt2: Rgba,
}

impl Default for ThemeColors {
    fn default() -> Self {
        Self {
            text_identical: TEXT_IDENTICAL,
            text_modified: TEXT_MODIFIED,
            text_left_only: TEXT_LEFT_ONLY,
            text_right_only: TEXT_RIGHT_ONLY,
            text_type_mismatch: TEXT_TYPE_MISMATCH,
            text_error: TEXT_ERROR,
            row_bg_alt1: ROW_BG_ALT1,
            row_bg_alt2: ROW_BG_ALT2,
        }
    }
}

/// Resolves the text color for one folder-row status from a [`ThemeColors`].
pub fn dir_row_text_color_from_colors(colors: &ThemeColors, status: DirRowStatus) -> Rgba {
    match status {
        DirRowStatus::Identical => colors.text_identical,
        DirRowStatus::Modified => colors.text_modified,
        DirRowStatus::LeftOnly => colors.text_left_only,
        DirRowStatus::RightOnly => colors.text_right_only,
        DirRowStatus::TypeMismatch => colors.text_type_mismatch,
        DirRowStatus::Error => colors.text_error,
    }
}

/// Navigation overlay drawn behind the current changed group (semi-
/// transparent accent; theme-independent).
pub const CURRENT_GROUP_OVERLAY: Rgba = Rgba::new(90, 160, 255, 22);

/// Minimap tick color marking changed groups (theme-independent amber).
pub const MINIMAP_TICK: Rgba = Rgba::new(200, 160, 60, 255);

/// Which UI theme the workspace renders with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeKind {
    Dark,
    Light,
}

/// Chrome + text palette of the comparison views for one [`ThemeKind`].
/// Diff semantics families (red/blue/amber/ghost) carry per-theme variants
/// so light mode keeps dark text readable (agents.md §4.D.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorPalette {
    /// Theme this palette was built for.
    pub theme: ThemeKind,
    /// Panel chrome background (headers, gutters, minimap track).
    pub panel_bg: Rgba,
    /// Background of rows whose content is identical (the neutral base).
    pub identical_bg: Rgba,
    /// Editor text color (user-configurable via settings).
    pub text: Rgba,
    /// Muted text (line numbers, placeholders).
    pub text_muted: Rgba,
    /// Hovered small click-target background.
    pub row_hover: Rgba,
    /// Small click-target (copy arrow) background.
    pub arrow_bg: Rgba,
    /// Horizontal scrollbar track.
    pub scroll_track: Rgba,
    /// Horizontal scrollbar thumb.
    pub scroll_thumb: Rgba,
    /// Text color for `Identical` status in folder view.
    pub text_identical: Rgba,
    /// Text color for `Modified` status in folder view.
    pub text_modified: Rgba,
    /// Text color for `LeftOnly` status in folder view.
    pub text_left_only: Rgba,
    /// Text color for `RightOnly` status in folder view.
    pub text_right_only: Rgba,
    /// Text color for `TypeMismatch` status in folder view.
    pub text_type_mismatch: Rgba,
    /// Text color for `Error` status in folder view.
    pub text_error: Rgba,
    /// Alternating row background 1 (folder view).
    pub row_bg_alt1: Rgba,
    /// Alternating row background 2 (folder view).
    pub row_bg_alt2: Rgba,
}

impl EditorPalette {
    pub const fn dark() -> Self {
        Self {
            theme: ThemeKind::Dark,
            panel_bg: PANEL_BG,
            identical_bg: IDENTICAL_BG,
            text: TEXT,
            text_muted: TEXT_MUTED,
            row_hover: Rgba::new(70, 76, 88, 255),
            arrow_bg: Rgba::new(48, 52, 60, 255),
            scroll_track: Rgba::new(24, 26, 30, 255),
            scroll_thumb: Rgba::new(86, 92, 104, 255),
            // Dark theme: light text colors on dark background
            text_identical: Rgba::new(200, 200, 200, 255),
            text_modified: Rgba::new(255, 220, 100, 255),
            text_left_only: Rgba::new(255, 150, 150, 255),
            text_right_only: Rgba::new(150, 220, 255, 255),
            text_type_mismatch: Rgba::new(220, 150, 255, 255),
            text_error: Rgba::new(255, 100, 100, 255),
            // Dark theme: dark alternating row backgrounds
            row_bg_alt1: Rgba::new(38, 40, 46, 255),
            row_bg_alt2: Rgba::new(48, 52, 60, 255),
        }
    }

    pub const fn light() -> Self {
        Self {
            theme: ThemeKind::Light,
            panel_bg: Rgba::new(243, 244, 246, 255),
            identical_bg: Rgba::new(250, 250, 251, 255),
            text: Rgba::new(24, 26, 32, 255),
            text_muted: Rgba::new(90, 95, 105, 255),
            row_hover: Rgba::new(210, 214, 222, 255),
            arrow_bg: Rgba::new(226, 228, 233, 255),
            scroll_track: Rgba::new(229, 231, 235, 255),
            scroll_thumb: Rgba::new(160, 165, 175, 255),
            // Light theme: darker text colors on light background for better readability
            text_identical: Rgba::new(60, 60, 60, 255),
            text_modified: Rgba::new(160, 120, 30, 255),
            text_left_only: Rgba::new(160, 40, 40, 255),
            text_right_only: Rgba::new(30, 110, 160, 255),
            text_type_mismatch: Rgba::new(120, 50, 160, 255),
            text_error: Rgba::new(160, 30, 30, 255),
            // Light theme: light alternating row backgrounds
            row_bg_alt1: Rgba::new(255, 255, 255, 255),
            row_bg_alt2: Rgba::new(235, 255, 235, 255),
        }
    }

    /// Palette of `theme` with the editor text color overridden by the
    /// user's setting. `theme_colors` overrides per-theme colors when
    /// present (persisted from settings.json).
    pub fn of(
        theme: ThemeKind,
        text: Rgba,
        theme_colors: Option<&HashMap<ThemeKind, ThemeColors>>,
    ) -> Self {
        let mut palette = match theme {
            ThemeKind::Dark => Self::dark(),
            ThemeKind::Light => Self::light(),
        };
        palette.text = text;
        if let Some(colors_map) = theme_colors {
            if let Some(colors) = colors_map.get(&theme) {
                palette.text_identical = colors.text_identical;
                palette.text_modified = colors.text_modified;
                palette.text_left_only = colors.text_left_only;
                palette.text_right_only = colors.text_right_only;
                palette.text_type_mismatch = colors.text_type_mismatch;
                palette.text_error = colors.text_error;
                palette.row_bg_alt1 = colors.row_bg_alt1;
                palette.row_bg_alt2 = colors.row_bg_alt2;
            }
        }
        palette
    }

    /// Folder-row status에 따른 텍스트 색상을 반환합니다.
    pub fn text_color_for_status(&self, status: compare_core::DirRowStatus) -> Rgba {
        match status {
            compare_core::DirRowStatus::Identical => self.text_identical,
            compare_core::DirRowStatus::Modified => self.text_modified,
            compare_core::DirRowStatus::LeftOnly => self.text_left_only,
            compare_core::DirRowStatus::RightOnly => self.text_right_only,
            compare_core::DirRowStatus::TypeMismatch => self.text_type_mismatch,
            compare_core::DirRowStatus::Error => self.text_error,
        }
    }
}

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

/// Light-theme pastel variants: high-luminance backgrounds so the dark
/// body text stays readable in the light theme (agents.md §4.D.3).
const DELETED_BG_LIGHT: Rgba = Rgba::new(255, 208, 208, 255);
const DELETED_INLINE_LIGHT: Rgba = Rgba::new(240, 130, 130, 255);
const INSERTED_BG_LIGHT: Rgba = Rgba::new(208, 236, 250, 255);
const INSERTED_INLINE_LIGHT: Rgba = Rgba::new(120, 200, 230, 255);
const MODIFIED_BG_LIGHT: Rgba = Rgba::new(252, 240, 194, 255);
const MODIFIED_INLINE_LIGHT: Rgba = Rgba::new(240, 200, 90, 255);
const GHOST_BG_LIGHT: Rgba = Rgba::new(226, 229, 234, 255);
const GHOST_HATCH_LIGHT: Rgba = Rgba::new(196, 200, 208, 255);
const IDENTICAL_BG_LIGHT: Rgba = Rgba::new(250, 250, 251, 255);

/// Resolves the color scheme of one aligned line pair.
///
/// Presence beats absence: the side holding content gets its family color,
/// the other side always gets the ghost grey (both for deleted and inserted
/// rows). `Modified` colors BOTH sides amber with dark inline highlights.
/// Light theme swaps in pastel variants so dark body text stays readable.
pub fn line_pair_colors(change: ChangeType, theme: ThemeKind) -> LinePairColors {
    let light = theme == ThemeKind::Light;
    match change {
        ChangeType::Equal => {
            let bg = if light {
                IDENTICAL_BG_LIGHT
            } else {
                IDENTICAL_BG
            };
            LinePairColors {
                left_bg: bg,
                right_bg: bg,
                inline: bg,
            }
        }
        ChangeType::Deleted => LinePairColors {
            left_bg: if light { DELETED_BG_LIGHT } else { DELETED_BG },
            right_bg: if light { GHOST_BG_LIGHT } else { GHOST_BG },
            inline: if light {
                DELETED_INLINE_LIGHT
            } else {
                DELETED_INLINE
            },
        },
        ChangeType::Inserted => LinePairColors {
            left_bg: if light { GHOST_BG_LIGHT } else { GHOST_BG },
            right_bg: if light {
                INSERTED_BG_LIGHT
            } else {
                INSERTED_BG
            },
            inline: if light {
                INSERTED_INLINE_LIGHT
            } else {
                INSERTED_INLINE
            },
        },
        ChangeType::Modified => LinePairColors {
            left_bg: if light {
                MODIFIED_BG_LIGHT
            } else {
                MODIFIED_BG
            },
            right_bg: if light {
                MODIFIED_BG_LIGHT
            } else {
                MODIFIED_BG
            },
            inline: if light {
                MODIFIED_INLINE_LIGHT
            } else {
                MODIFIED_INLINE
            },
        },
    }
}

/// Background + hatch stroke colors of the ghost placeholder block.
pub fn ghost_colors(theme: ThemeKind) -> (Rgba, Rgba) {
    if theme == ThemeKind::Light {
        (GHOST_BG_LIGHT, GHOST_HATCH_LIGHT)
    } else {
        (GHOST_BG, GHOST_HATCH)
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

/// Black or white — whichever contrasts better against `bg`, so small
/// painted click targets stay legible in both themes.
pub fn contrasting_text(bg: Rgba) -> Rgba {
    let luminance = 0.299 * f32::from(bg.r) + 0.587 * f32::from(bg.g) + 0.114 * f32::from(bg.b);
    if luminance >= 128.0 {
        Rgba::new(24, 24, 28, 255)
    } else {
        Rgba::new(255, 255, 255, 255)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleted_is_red_family_on_left_with_right_ghost() {
        let c = line_pair_colors(ChangeType::Deleted, ThemeKind::Dark);
        assert!(c.left_bg.r > c.left_bg.g && c.left_bg.r > c.left_bg.b);
        assert_eq!(c.right_bg, GHOST_BG);
    }

    #[test]
    fn inserted_is_blue_family_on_right_with_left_ghost() {
        let c = line_pair_colors(ChangeType::Inserted, ThemeKind::Dark);
        assert!(c.right_bg.b > c.right_bg.r || c.right_bg.g > c.right_bg.r);
        assert_eq!(c.left_bg, GHOST_BG);
    }

    #[test]
    fn modified_is_amber_on_both_sides() {
        let c = line_pair_colors(ChangeType::Modified, ThemeKind::Dark);
        assert_eq!(c.left_bg, c.right_bg);
        assert!(c.left_bg.r > c.left_bg.b && c.left_bg.g > c.left_bg.b);
    }

    #[test]
    fn families_are_distinct() {
        for theme in [ThemeKind::Dark, ThemeKind::Light] {
            let equal = line_pair_colors(ChangeType::Equal, theme);
            let deleted = line_pair_colors(ChangeType::Deleted, theme);
            let inserted = line_pair_colors(ChangeType::Inserted, theme);
            let modified = line_pair_colors(ChangeType::Modified, theme);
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

    #[test]
    fn light_theme_family_backgrounds_stay_readable_with_dark_text() {
        for change in [
            ChangeType::Equal,
            ChangeType::Deleted,
            ChangeType::Inserted,
            ChangeType::Modified,
        ] {
            let c = line_pair_colors(change, ThemeKind::Light);
            for bg in [c.left_bg, c.right_bg, c.inline] {
                let luminance =
                    0.299 * f32::from(bg.r) + 0.587 * f32::from(bg.g) + 0.114 * f32::from(bg.b);
                assert!(
                    luminance >= 128.0,
                    "light-theme {change:?} background must be pastel: {bg:?}"
                );
            }
        }
    }

    #[test]
    fn ghost_hatch_follows_theme() {
        assert_eq!(ghost_colors(ThemeKind::Dark).0, GHOST_BG);
        assert_ne!(ghost_colors(ThemeKind::Light).0, GHOST_BG);
    }

    #[test]
    fn palettes_follow_theme_and_text_override() {
        let dark = EditorPalette::of(ThemeKind::Dark, TEXT, None);
        let light = EditorPalette::of(ThemeKind::Light, TEXT, None);
        assert_eq!(dark.theme, ThemeKind::Dark);
        assert_eq!(light.theme, ThemeKind::Light);
        assert_ne!(dark.panel_bg, light.panel_bg);
        assert_eq!(dark.text, TEXT);
        assert_eq!(light.text, TEXT);
        let custom = Rgba::new(1, 2, 3, 255);
        assert_eq!(
            EditorPalette::of(ThemeKind::Light, custom, None).text,
            custom
        );
        assert_eq!(
            EditorPalette::of(ThemeKind::Light, custom, None).panel_bg,
            EditorPalette::light().panel_bg
        );
    }

    #[test]
    fn theme_kind_round_trips_through_json() {
        for theme in [ThemeKind::Dark, ThemeKind::Light] {
            let json = serde_json::to_string(&theme).expect("serialize theme");
            let back: ThemeKind = serde_json::from_str(&json).expect("deserialize theme");
            assert_eq!(back, theme);
        }
    }

    #[test]
    fn contrasting_text_follows_luminance() {
        assert_eq!(
            contrasting_text(Rgba::new(226, 228, 233, 255)),
            Rgba::new(24, 24, 28, 255),
            "light arrow background needs dark text"
        );
        assert_eq!(
            contrasting_text(Rgba::new(48, 52, 60, 255)),
            Rgba::new(255, 255, 255, 255),
            "dark arrow background needs light text"
        );
    }
}
