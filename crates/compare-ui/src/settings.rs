//! Persisted look-&-feel preferences (theme, editor font, editor text color)
//! plus the egui glue that applies them live.
//!
//! Pure data + JSON persistence — no `eframe` dependency. The app layer
//! loads once at startup, re-applies only when settings actually change
//! (the font pipeline must not be rebuilt every frame) and saves when the
//! settings dialog confirms.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::colors::{EditorPalette, Rgba, ThemeColors, ThemeKind, TEXT};

/// Cap on scanned system fonts (keeps the dialog dropdown responsive).
const MAX_FONTS: usize = 64;

/// Editor body font: the egui built-in fonts or one validated system font.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontChoice {
    /// Display name (settings dialog dropdown label).
    pub name: String,
    /// Absolute path of the font file; `None` = egui built-in fonts.
    pub file: Option<PathBuf>,
}

impl FontChoice {
    /// The default egui font set (no file loading).
    pub fn builtin() -> Self {
        Self {
            name: String::from("기본 (egui 내장)"),
            file: None,
        }
    }
}

/// One keyboard shortcut binding (stored as plain data for JSON persistence).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shortcut {
    /// Key name (e.g. "N", "W", "F8", "Tab").
    pub key: String,
    /// Ctrl modifier.
    pub ctrl: bool,
    /// Shift modifier.
    pub shift: bool,
    /// Alt modifier.
    pub alt: bool,
}

impl Shortcut {
    pub fn new(key: impl Into<String>, ctrl: bool, shift: bool, alt: bool) -> Self {
        Self {
            key: key.into(),
            ctrl,
            shift,
            alt,
        }
    }

    /// Whether the current egui input matches this shortcut.
    pub fn matches(&self, input: &egui::InputState) -> bool {
        let Some(key) = egui::Key::from_name(&self.key) else {
            return false;
        };
        if input.modifiers.ctrl != self.ctrl
            || input.modifiers.shift != self.shift
            || input.modifiers.alt != self.alt
        {
            return false;
        }
        input.key_pressed(key)
    }
}

/// Default shortcut bindings.
fn default_shortcuts() -> HashMap<String, Shortcut> {
    let mut m = HashMap::new();
    m.insert("new_session".to_string(), Shortcut::new("N", true, false, false));
    m.insert("close_tab".to_string(), Shortcut::new("W", true, false, false));
    m.insert("next_tab".to_string(), Shortcut::new("Tab", true, false, false));
    m.insert(
        "prev_tab".to_string(),
        Shortcut::new("Tab", true, true, false),
    );
    m.insert("next_diff".to_string(), Shortcut::new("F8", false, false, false));
    m.insert(
        "prev_diff".to_string(),
        Shortcut::new("F8", false, true, false),
    );
    m
}

/// Persisted look-&-feel preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiSettings {
    /// UI chrome theme (diff semantics colors are theme-independent).
    pub theme: ThemeKind,
    /// Per-theme folder-view color settings.
    pub theme_colors: HashMap<ThemeKind, ThemeColors>,
    /// Editor body font of the file comparison view.
    pub font: FontChoice,
    /// Per-theme editor text color (file comparison view body).
    #[serde(default = "default_theme_text_colors")]
    pub theme_text_colors: HashMap<ThemeKind, Rgba>,
    /// Keyboard shortcut bindings (action name → shortcut).
    #[serde(default = "default_shortcuts")]
    pub shortcuts: HashMap<String, Shortcut>,
}

/// Default editor body text color of `theme` (dark theme: light text,
/// light theme: dark text).
pub fn default_text_color(theme: ThemeKind) -> Rgba {
    match theme {
        ThemeKind::Dark => TEXT,
        ThemeKind::Light => Rgba::new(32, 34, 40, 255),
    }
}

fn default_theme_text_colors() -> HashMap<ThemeKind, Rgba> {
    [
        (ThemeKind::Dark, default_text_color(ThemeKind::Dark)),
        (ThemeKind::Light, default_text_color(ThemeKind::Light)),
    ]
    .into_iter()
    .collect()
}

impl Default for UiSettings {
    fn default() -> Self {
        let mut theme_colors = HashMap::new();
        theme_colors.insert(
            ThemeKind::Light,
            ThemeColors {
                text_identical: Rgba::new(80, 80, 80, 255),
                text_modified: Rgba::new(180, 140, 40, 255),
                text_left_only: Rgba::new(180, 50, 50, 255),
                text_right_only: Rgba::new(40, 130, 180, 255),
                text_type_mismatch: Rgba::new(140, 60, 180, 255),
                text_error: Rgba::new(180, 40, 40, 255),
                row_bg_alt1: Rgba::new(255, 255, 255, 255),
                row_bg_alt2: Rgba::new(235, 255, 235, 255),
            },
        );
        theme_colors.insert(
            ThemeKind::Dark,
            ThemeColors {
                text_identical: Rgba::new(200, 200, 200, 255),
                text_modified: Rgba::new(255, 220, 100, 255),
                text_left_only: Rgba::new(255, 150, 150, 255),
                text_right_only: Rgba::new(150, 220, 255, 255),
                text_type_mismatch: Rgba::new(220, 150, 255, 255),
                text_error: Rgba::new(255, 100, 100, 255),
                row_bg_alt1: Rgba::new(38, 40, 46, 255),
                row_bg_alt2: Rgba::new(48, 52, 60, 255),
            },
        );
        Self {
            theme: ThemeKind::Light,
            theme_colors,
            font: FontChoice::builtin(),
            theme_text_colors: default_theme_text_colors(),
            shortcuts: default_shortcuts(),
        }
    }
}

impl UiSettings {
    /// Editor text color of `theme` (falls back to the theme default when
    /// the persisted map lacks the entry).
    pub fn text_color_of(&self, theme: ThemeKind) -> Rgba {
        self.theme_text_colors
            .get(&theme)
            .copied()
            .unwrap_or_else(|| default_text_color(theme))
    }

    /// Overrides the editor text color of `theme`.
    pub fn set_text_color(&mut self, theme: ThemeKind, color: Rgba) {
        self.theme_text_colors.insert(theme, color);
    }

    /// Palette of the active theme with the theme's editor text color.
    pub fn palette(&self) -> EditorPalette {
        EditorPalette::of(
            self.theme,
            self.text_color_of(self.theme),
            Some(&self.theme_colors),
        )
    }

    /// Applies the theme's egui visuals (dark/light window chrome).
    pub fn apply_visuals(&self, ctx: &egui::Context) {
        ctx.set_visuals(match self.theme {
            ThemeKind::Dark => egui::Visuals::dark(),
            ThemeKind::Light => egui::Visuals::light(),
        });
    }

    /// Installs the editor font as the primary Monospace family (the file
    /// view renders with `FontId::monospace`) plus a Korean-capable fallback
    /// so CJK strings render on any locale. Replaces the whole font set —
    /// call only when settings changed, never every frame.
    pub fn install_fonts(&self, ctx: &egui::Context) {
        let mut fonts = egui::FontDefinitions::default();
        if let Some(korean) = read_first_font(KOREAN_FALLBACKS) {
            fonts.font_data.insert(
                "korean_fallback".to_owned(),
                egui::FontData::from_owned(korean),
            );
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts
                    .families
                    .entry(family)
                    .or_default()
                    .push("korean_fallback".to_owned());
            }
        }
        if let Some(file) = &self.font.file {
            match std::fs::read(file) {
                Ok(bytes) => {
                    fonts
                        .font_data
                        .insert("user_editor".to_owned(), egui::FontData::from_owned(bytes));
                    fonts
                        .families
                        .entry(egui::FontFamily::Monospace)
                        .or_default()
                        .insert(0, "user_editor".to_owned());
                }
                Err(error) => {
                    tracing::warn!("에디터 폰트 로드 실패({error}) — 내장 폰트 유지: {file:?}");
                }
            }
        }
        ctx.set_fonts(fonts);
    }

    /// Loads persisted settings; any missing or corrupt file falls back to
    /// the defaults (never panics).
    pub fn load() -> Self {
        Self::read_from(&settings_path())
    }

    /// Persists the settings (creates parent directories as needed).
    pub fn save(&self) -> std::io::Result<()> {
        self.write_to(&settings_path())
    }

    fn write_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_vec_pretty(self)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        std::fs::write(path, json)
    }

    fn read_from(path: &Path) -> Self {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                tracing::warn!("설정 파일 손상({error}) — 기본값으로 복구: {path:?}");
                Self::default()
            }),
            Err(_) => {
                // 파일이 없으면 기본값을 파일로 생성
                let default = Self::default();
                if let Err(error) = default.write_to(path) {
                    tracing::warn!("설정 파일 생성 실패({error})");
                }
                default
            }
        }
    }
}

/// Platform settings file location (Windows: `%APPDATA%\RustCompare\settings.json`).
pub fn settings_path() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata)
            .join("RustCompare")
            .join("settings.json");
    }
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        return PathBuf::from(home)
            .join(".config")
            .join("rustcompare")
            .join("settings.json");
    }
    PathBuf::from("rustcompare-settings.json")
}

/// Korean-capable fallback fonts (first hit wins) so CJK strings render on
/// any locale.
const KOREAN_FALLBACKS: &[&str] = &[
    "C:\\Windows\\Fonts\\malgun.ttf",
    "C:\\Windows\\Fonts\\gulim.ttc",
    "/usr/share/fonts/truetype/nanum/NanumGothic.ttf",
];

fn read_first_font(candidates: &[&str]) -> Option<Vec<u8>> {
    candidates.iter().find_map(|path| std::fs::read(path).ok())
}

/// System fonts offered in the settings dialog: scans the platform font
/// directories and keeps only the files ab_glyph can parse. The egui
/// built-in choice is always first.
pub fn available_fonts() -> Vec<FontChoice> {
    let mut out = vec![FontChoice::builtin()];
    let mut seen: Vec<PathBuf> = Vec::new();
    for dir in font_dirs() {
        let walker = walkdir::WalkDir::new(dir)
            .max_depth(4)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
            .map(walkdir::DirEntry::into_path)
            .filter(|path| {
                matches!(
                    path.extension().and_then(|ext| ext.to_str()),
                    Some("ttf" | "otf" | "ttc")
                )
            });
        for path in walker {
            if out.len() > MAX_FONTS {
                break;
            }
            if seen.contains(&path) {
                continue;
            }
            seen.push(path.clone());
            if let Some(name) = validated_font_name(&path) {
                out.push(FontChoice {
                    name,
                    file: Some(path),
                });
            }
        }
    }
    out
}

/// Reads `file` and returns its stem when the bytes parse as a font.
fn validated_font_name(file: &Path) -> Option<String> {
    let bytes = std::fs::read(file).ok()?;
    if ab_glyph::FontRef::try_from_slice(&bytes).is_err() {
        return None;
    }
    let stem = file.file_stem()?.to_str()?.to_string();
    Some(stem)
}

fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(windir) = std::env::var("WINDIR") {
        dirs.push(PathBuf::from(windir).join("Fonts"));
    }
    dirs.push(PathBuf::from("C:\\Windows\\Fonts"));
    if let Ok(home) = std::env::var("HOME") {
        let home = PathBuf::from(home);
        dirs.push(home.join(".fonts"));
        dirs.push(home.join(".local/share/fonts"));
    }
    dirs.push(PathBuf::from("/usr/share/fonts"));
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_through_json() {
        let mut theme_colors = HashMap::new();
        theme_colors.insert(ThemeKind::Light, ThemeColors::default());
        theme_colors.insert(ThemeKind::Dark, ThemeColors::default());
        let mut theme_text_colors = default_theme_text_colors();
        theme_text_colors.insert(ThemeKind::Light, Rgba::new(1, 2, 3, 255));
        let settings = UiSettings {
            theme: ThemeKind::Light,
            theme_colors,
            font: FontChoice {
                name: "Consolas".into(),
                file: Some(PathBuf::from("C:/Windows/Fonts/consola.ttf")),
            },
            theme_text_colors,
            shortcuts: default_shortcuts(),
        };
        let json = serde_json::to_string(&settings).expect("serialize settings");
        let back: UiSettings = serde_json::from_str(&json).expect("deserialize settings");
        assert_eq!(back, settings);
    }

    #[test]
    fn legacy_text_color_setting_still_loads() {
        let legacy = r#"{
            "theme": "dark",
            "theme_colors": {},
            "font": {"name": "builtin", "file": null},
            "text_color": {"r": 1, "g": 2, "b": 3, "a": 255}
        }"#;
        let settings: UiSettings = serde_json::from_str(legacy).expect("legacy settings parse");
        assert_eq!(
            settings.text_color_of(ThemeKind::Dark),
            default_text_color(ThemeKind::Dark)
        );
        assert_eq!(
            settings.text_color_of(ThemeKind::Light),
            default_text_color(ThemeKind::Light)
        );
    }

    #[test]
    fn editor_text_color_follows_theme_by_default() {
        let settings = UiSettings::default();
        assert_eq!(settings.text_color_of(ThemeKind::Dark), TEXT);
        assert_eq!(
            settings.text_color_of(ThemeKind::Light),
            Rgba::new(32, 34, 40, 255)
        );
    }

    #[test]
    fn defaults_serialize_cleanly() {
        let json = serde_json::to_string(&UiSettings::default()).expect("serialize defaults");
        let back: UiSettings = serde_json::from_str(&json).expect("deserialize defaults");
        assert_eq!(back, UiSettings::default());
    }

    #[test]
    fn file_round_trip_and_corrupt_or_missing_fall_back_to_defaults() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("nested").join("settings.json");
        let settings = UiSettings {
            theme: ThemeKind::Light,
            ..UiSettings::default()
        };
        settings.write_to(&path).expect("write settings");
        assert_eq!(UiSettings::read_from(&path), settings);

        std::fs::write(&path, b"{not json").expect("corrupt file");
        assert_eq!(UiSettings::read_from(&path), UiSettings::default());
        assert_eq!(
            UiSettings::read_from(&dir.path().join("missing.json")),
            UiSettings::default()
        );
    }

    #[test]
    fn available_fonts_start_with_builtin_and_only_reference_existing_files() {
        let fonts = available_fonts();
        assert_eq!(fonts.first(), Some(&FontChoice::builtin()));
        assert!(fonts.iter().all(|font| match &font.file {
            None => true,
            Some(file) => file.exists(),
        }));
    }

    #[test]
    fn palette_matches_theme_and_text_color() {
        let settings = UiSettings::default();
        assert_eq!(
            settings.palette(),
            EditorPalette::of(
                settings.theme,
                settings.text_color_of(settings.theme),
                Some(&settings.theme_colors)
            )
        );
    }
}
