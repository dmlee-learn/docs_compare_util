//! Settings dialog: UI theme, editor font and editor text color. Edits a
//! draft copy; confirming returns the new [`UiSettings`] which the app layer
//! applies live and persists.

use egui::{Color32, RichText, Ui};

use compare_core::{ChangeType, DirRowStatus};

use crate::colors::{contrasting_text, line_pair_colors, to_egui, EditorPalette, Rgba, ThemeKind};
use crate::settings::{available_fonts, default_text_color, FontChoice, UiSettings};

/// (change family, left sample, right sample) rows of the live preview.
const PREVIEW_ROWS: &[(ChangeType, &str, &str)] = &[
    (ChangeType::Deleted, "int main() {", "(비어 있음)"),
    (ChangeType::Inserted, "(비어 있음)", "return 0;"),
    (ChangeType::Modified, "for i in 0..n {", "for i in 0..m {"),
    (ChangeType::Equal, "}", "}"),
];

/// Named editor text color presets offered as swatch buttons (the theme
/// default is rendered separately so each theme gets its own default).
const TEXT_PRESETS: &[(&str, Rgba)] = &[
    ("흰색", Rgba::new(255, 255, 255, 255)),
    ("레몬", Rgba::new(240, 224, 140, 255)),
    ("민트", Rgba::new(150, 235, 190, 255)),
];

/// Modal look-&-feel dialog. `open` snapshots the current settings into the
/// draft; `show` returns `Some(UiSettings)` exactly when the user confirms
/// (취소 or closing the window discards the draft).
pub struct SettingsDialog {
    open: bool,
    draft: UiSettings,
    fonts: Vec<FontChoice>,
}

impl Default for SettingsDialog {
    fn default() -> Self {
        Self::new()
    }
}

impl SettingsDialog {
    pub fn new() -> Self {
        Self {
            open: false,
            draft: UiSettings::default(),
            fonts: Vec::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens the dialog seeded with the current settings and a freshly
    /// scanned system font list.
    pub fn open(&mut self, current: &UiSettings) {
        self.draft = current.clone();
        self.fonts = available_fonts();
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// Renders the dialog; `Some(new_settings)` on 확인 (immediate-apply +
    /// persist is the caller's job).
    pub fn show(&mut self, ctx: &egui::Context) -> Option<UiSettings> {
        let mut confirmed: Option<UiSettings> = None;
        let mut confirmed_now = false;
        let mut open = self.open;
        egui::Window::new("설정")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label(
                    "테마·에디터 폰트·글자색을 지정합니다. 확인을 누르면 즉시 적용되고 다음 실행에도 유지됩니다.",
                );
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(RichText::new("테마").strong());
                    if ui
                        .radio(self.draft.theme == ThemeKind::Dark, "다크")
                        .clicked()
                    {
                        self.draft.theme = ThemeKind::Dark;
                    }
                    if ui
                        .radio(self.draft.theme == ThemeKind::Light, "라이트")
                        .clicked()
                    {
                        self.draft.theme = ThemeKind::Light;
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    let selected = self.draft.font.name.clone();
                    egui::ComboBox::from_label("에디터 폰트")
                        .selected_text(selected)
                        .width(240.0)
                        .show_ui(ui, |ui| {
                            for font in &self.fonts {
                                ui.selectable_value(
                                    &mut self.draft.font,
                                    font.clone(),
                                    font.name.as_str(),
                                );
                            }
                        });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(RichText::new("글자색").strong());
                    let current = self.draft.text_color_of(self.draft.theme);
                    let mut color = Color32::from_rgb(current.r, current.g, current.b);
                    if ui.color_edit_button_srgba(&mut color).changed() {
                        self.draft
                            .set_text_color(self.draft.theme, Rgba::new(color.r(), color.g(), color.b(), 255));
                    }
                    let default_color = default_text_color(self.draft.theme);
                    let fill = to_egui(default_color);
                    let fg = to_egui(contrasting_text(default_color));
                    if ui
                        .add(egui::Button::new(RichText::new("기본").color(fg)).fill(fill))
                        .clicked()
                    {
                        self.draft.set_text_color(self.draft.theme, default_color);
                    }
                    for (label, preset) in TEXT_PRESETS {
                        let fill = to_egui(*preset);
                        let fg = to_egui(contrasting_text(*preset));
                        if ui
                            .add(
                                egui::Button::new(RichText::new(*label).color(fg)).fill(fill),
                            )
                            .clicked()
                        {
                            self.draft.set_text_color(self.draft.theme, *preset);
                        }
                    }
                });
                ui.separator();
                ui.label(RichText::new("미리보기").strong());
                let palette = self.draft.palette();
                for (change, left, right) in PREVIEW_ROWS {
                    ui.horizontal(|ui| {
                        preview_cell(ui, &palette, left, *change);
                        preview_cell(ui, &palette, right, *change);
                    });
                }
                ui.separator();
                ui.collapsing("단축키", |ui| {
                    ui.label("각 동작의 단축키를 변경할 수 있습니다. 키 이름(예: N, W, F8, Tab)과 수정자 키를 지정하세요.");
                    ui.separator();
                    let shortcut_names = [
                        ("new_session", "새 비교 세션"),
                        ("close_tab", "활성 탭 닫기"),
                        ("next_tab", "다음 탭"),
                        ("prev_tab", "이전 탭"),
                        ("next_diff", "다음 차이점 이동"),
                        ("prev_diff", "이전 차이점 이동"),
                    ];
                    for (action, label) in shortcut_names {
                        ui.horizontal(|ui| {
                            ui.label(label);
                            if let Some(shortcut) = self.draft.shortcuts.get_mut(action) {
                                ui.label("키:");
                                let mut key_text = shortcut.key.clone();
                                if ui.text_edit_singleline(&mut key_text).changed() {
                                    shortcut.key = key_text;
                                }
                                ui.checkbox(&mut shortcut.ctrl, "Ctrl");
                                ui.checkbox(&mut shortcut.shift, "Shift");
                                ui.checkbox(&mut shortcut.alt, "Alt");
                            }
                        });
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("확인").clicked() {
                        confirmed = Some(self.draft.clone());
                        confirmed_now = true;
                    }
                    if ui.button("취소").clicked() {
                        confirmed_now = true;
                    }
                });
            });
        self.open = open && !confirmed_now;
        confirmed
    }
}

/// One preview cell: a colored strip approximating a diff row (ghost cells
/// render with the muted text color, like the hatched placeholders).
fn preview_cell(ui: &mut Ui, palette: &EditorPalette, text: &str, change: ChangeType) {
    // 테마별 텍스트 색상을 사용합니다.
    let status = match change {
        ChangeType::Equal => DirRowStatus::Identical,
        ChangeType::Modified => DirRowStatus::Modified,
        ChangeType::Inserted => DirRowStatus::RightOnly,
        ChangeType::Deleted => DirRowStatus::LeftOnly,
    };
    let fg = palette.text_color_for_status(status);
    let pair = line_pair_colors(change, palette.theme);
    let bg = match change {
        ChangeType::Inserted => pair.right_bg,
        _ => pair.left_bg,
    };
    ui.add(egui::Button::new(RichText::new(text).monospace().color(to_egui(fg))).fill(to_egui(bg)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_snapshots_draft_and_close_resets_open_flag() {
        let mut dialog = SettingsDialog::new();
        assert!(!dialog.is_open());
        let current = UiSettings {
            theme: ThemeKind::Light,
            ..UiSettings::default()
        };
        dialog.open(&current);
        assert!(dialog.is_open());
        assert_eq!(dialog.draft, current);
        assert!(
            !dialog.fonts.is_empty(),
            "opening refreshes the scanned font list"
        );
        dialog.close();
        assert!(!dialog.is_open());
    }

    #[test]
    fn text_color_edits_apply_to_active_draft_theme() {
        let mut dialog = SettingsDialog::new();
        let current = UiSettings::default();
        dialog.open(&current);
        dialog
            .draft
            .set_text_color(ThemeKind::Light, Rgba::new(10, 20, 30, 255));
        assert_eq!(
            dialog.draft.text_color_of(ThemeKind::Light),
            Rgba::new(10, 20, 30, 255)
        );
        assert_eq!(
            dialog.draft.text_color_of(ThemeKind::Dark),
            default_text_color(ThemeKind::Dark)
        );
    }

    #[test]
    fn builtin_font_is_always_first_in_scanned_list() {
        let fonts = available_fonts();
        assert_eq!(fonts.first(), Some(&FontChoice::builtin()));
        assert!(fonts.iter().skip(1).all(|f| f.file.is_some()));
    }
}
