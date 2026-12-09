//! New-session dialog: picks the left/right comparison roots (local folder
//! or FTPS) and the compare rules, then hands validated side configurations
//! to the app layer. FTPS credentials never leave this dialog unredacted —
//! every display string goes through `redact_uri`-style masking.

use egui::{Color32, RichText, Ui};

use compare_core::CompareRules;
use serde::{Deserialize, Serialize};

use crate::history::HistoryEntry;

/// Which backend one comparison side uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideKind {
    #[default]
    Local,
    Ftps,
}

/// Editable configuration of one comparison side.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SideConfig {
    pub kind: SideKind,
    /// Local directory, or remote absolute path (`/srv/data`).
    pub path: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub implicit_tls: bool,
    pub allow_invalid_certs: bool,
}

impl Default for SideConfig {
    fn default() -> Self {
        Self::local_default()
    }
}

impl SideConfig {
    fn local_default() -> Self {
        Self {
            kind: SideKind::Local,
            path: String::new(),
            host: String::new(),
            port: 21,
            username: String::new(),
            password: String::new(),
            implicit_tls: false,
            allow_invalid_certs: false,
        }
    }

    fn ftps_default() -> Self {
        Self {
            kind: SideKind::Ftps,
            path: String::from("/"),
            host: String::new(),
            port: 21,
            username: String::new(),
            password: String::new(),
            implicit_tls: false,
            allow_invalid_certs: false,
        }
    }

    /// Credential-redacted summary used in titles and logs.
    pub fn describe(&self) -> String {
        match self.kind {
            SideKind::Local => self.path.clone(),
            SideKind::Ftps => format!(
                "ftps://{}:***@{}:{}/{}",
                self.username,
                self.host,
                self.port,
                self.path.trim_matches('/')
            ),
        }
    }

    fn is_complete(&self) -> bool {
        match self.kind {
            SideKind::Local => !self.path.trim().is_empty(),
            SideKind::Ftps => !self.host.trim().is_empty() && !self.username.trim().is_empty(),
        }
    }
}

/// What the user asked for by pressing "비교 시작".
#[derive(Debug, Clone)]
pub struct SessionRequest {
    pub left: SideConfig,
    pub right: SideConfig,
    pub rules: CompareRules,
    pub compare_content: bool,
}

/// Modal-ish new comparison dialog.
pub struct NewSessionDialog {
    open: bool,
    left: SideConfig,
    right: SideConfig,
    pub rules: CompareRules,
    pub compare_content: bool,
    /// Increments on every "연결 테스트" so stale probe results can be
    /// recognized.
    generation: u64,
    /// Last probe outcome shown under the FTPS fields.
    probe: Option<(u64, bool, String)>,
    probe_running: bool,
    /// Queued "연결 테스트" request, drained by the app each frame.
    pending_probe: Option<(u64, SideConfig)>,
    /// Queued "히스토리 지우기" request, drained by the app each frame.
    pending_history_clear: bool,
    /// Label of the most recently picked history entry (combo box text).
    history_selected: Option<String>,
}

impl Default for NewSessionDialog {
    fn default() -> Self {
        Self::new()
    }
}

impl NewSessionDialog {
    pub fn new() -> Self {
        Self {
            open: false,
            left: SideConfig::local_default(),
            right: SideConfig::local_default(),
            rules: CompareRules::default(),
            compare_content: true,
            generation: 0,
            probe: None,
            probe_running: false,
            pending_probe: None,
            pending_history_clear: false,
            history_selected: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// Called by the app when a probe event arrives. A stale event (older
    /// generation) releases the running flag but never overwrites the shown
    /// result, so a late response cannot leave the dialog spinning forever.
    pub fn record_probe(&mut self, generation: u64, ok: bool, message: String) {
        self.probe_running = false;
        if generation == self.generation {
            self.probe = Some((generation, ok, message));
        }
    }

    /// Renders the dialog; returns `Some(SessionRequest)` when confirmed.
    /// Confirming or cancelling closes the dialog within the same frame.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        history: &[HistoryEntry],
    ) -> Option<SessionRequest> {
        let mut request: Option<SessionRequest> = None;
        let mut user_closed = false;
        let mut open = self.open;
        egui::Window::new("새 비교 세션")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                if !history.is_empty() {
                    self.history_picker(ui, history);
                    ui.separator();
                }
                ui.label("왼쪽 / 오른쪽 비교 대상을 지정하세요 (로컬 폴더 또는 FTPS).");
                ui.separator();
                egui::Grid::new("session-grid")
                    .num_columns(3)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        Self::side_editor(
                            &mut self.generation,
                            &mut self.probe,
                            &mut self.probe_running,
                            &mut self.pending_probe,
                            ui,
                            "왼쪽",
                            &mut self.left,
                        );
                        ui.end_row();
                        Self::side_editor(
                            &mut self.generation,
                            &mut self.probe,
                            &mut self.probe_running,
                            &mut self.pending_probe,
                            ui,
                            "오른쪽",
                            &mut self.right,
                        );
                        ui.end_row();
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.compare_content, "내용 비교 (해시)");
                    ui.checkbox(&mut self.rules.ignore_crlf, "CRLF 무시");
                    ui.checkbox(&mut self.rules.ignore_whitespace, "공백 무시");
                });
                ui.separator();
                if self.probe_running {
                    ui.label("연결 테스트 중…");
                } else if let Some((generation, ok, message)) = &self.probe {
                    if *generation == self.generation {
                        let color = if *ok {
                            Color32::from_rgb(140, 220, 140)
                        } else {
                            Color32::from_rgb(255, 128, 128)
                        };
                        ui.label(RichText::new(message).color(color));
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let valid = self.left.is_complete() && self.right.is_complete();
                    if ui.add_enabled(valid, egui::Button::new("열기")).clicked() {
                        request = Some(SessionRequest {
                            left: self.left.clone(),
                            right: self.right.clone(),
                            rules: self.rules,
                            compare_content: self.compare_content,
                        });
                        user_closed = true;
                    }
                    if ui.button("취소").clicked() {
                        user_closed = true;
                    }
                });
            });
        self.open = open && !user_closed;
        request
    }

    /// Editor for one comparison side (kind switch + fields + probe test).
    /// Takes the dialog fields it mutates as explicit parameters so the
    /// per-frame grid closure can borrow `left` and `right` disjointly.
    fn side_editor(
        generation: &mut u64,
        probe: &mut Option<(u64, bool, String)>,
        probe_running: &mut bool,
        pending_probe: &mut Option<(u64, SideConfig)>,
        ui: &mut Ui,
        label: &str,
        side: &mut SideConfig,
    ) {
        ui.label(RichText::new(label).strong());
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                if ui
                    .radio(side.kind == SideKind::Local, "로컬 폴더")
                    .clicked()
                    && side.kind != SideKind::Local
                {
                    *side = SideConfig::local_default();
                    *generation += 1;
                }
                if ui.radio(side.kind == SideKind::Ftps, "FTPS").clicked()
                    && side.kind != SideKind::Ftps
                {
                    *side = SideConfig::ftps_default();
                    *generation += 1;
                }
            });
            match side.kind {
                SideKind::Local => {
                    ui.horizontal(|ui| {
                        let path = ui.add(
                            egui::TextEdit::singleline(&mut side.path)
                                .desired_width(250.0)
                                .hint_text("폴더 경로"),
                        );
                        if path.changed() {
                            *generation += 1;
                        }
                        if ui.button("찾아보기…").clicked() {
                            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                side.path = dir.display().to_string();
                                *generation += 1;
                            }
                        }
                    });
                }
                SideKind::Ftps => {
                    ui.horizontal(|ui| {
                        let host = ui.add(
                            egui::TextEdit::singleline(&mut side.host)
                                .desired_width(110.0)
                                .hint_text("호스트"),
                        );
                        ui.add(egui::DragValue::new(&mut side.port).range(1..=65535));
                        ui.checkbox(&mut side.implicit_tls, "Implicit TLS(990)");
                        ui.checkbox(&mut side.allow_invalid_certs, "자체 서명 허용");
                        if host.changed() {
                            *generation += 1;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut side.username)
                                .desired_width(90.0)
                                .hint_text("사용자"),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut side.password)
                                .password(true)
                                .desired_width(90.0)
                                .hint_text("비밀번호"),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut side.path)
                                .desired_width(120.0)
                                .hint_text("/원격 경로"),
                        );
                        if ui.button("연결 테스트").clicked() {
                            *generation += 1;
                            *probe = None;
                            *probe_running = true;
                            *pending_probe = Some((*generation, side.clone()));
                        }
                    });
                }
            }
            ui.label(RichText::new(side.describe()).weak().small());
        });
    }

    /// "최근 세션" picker: refills both sides, rules and the content flag
    /// from the chosen entry (FTPS passwords stay empty — re-enter them).
    fn history_picker(&mut self, ui: &mut Ui, history: &[HistoryEntry]) {
        ui.horizontal(|ui| {
            let selected = self
                .history_selected
                .clone()
                .unwrap_or_else(|| "선택…".to_string());
            egui::ComboBox::from_label("최근 세션")
                .selected_text(selected)
                .width(340.0)
                .show_ui(ui, |ui| {
                    for entry in history {
                        let label = entry.label();
                        if ui.selectable_label(false, &label).clicked() {
                            self.left = entry.left.clone();
                            self.right = entry.right.clone();
                            self.rules = entry.rules;
                            self.compare_content = entry.compare_content;
                            self.generation += 1;
                            self.probe = None;
                            self.history_selected = Some(label);
                        }
                    }
                });
            if ui.small_button("히스토리 지우기").clicked() {
                self.pending_history_clear = true;
            }
        });
    }

    /// Pops the queued FTPS probe request (drained by the app each frame).
    pub fn take_probe_request(&mut self) -> Option<(u64, SideConfig)> {
        self.pending_probe.take()
    }

    /// Pops the "히스토리 지우기" request (drained by the app each frame).
    pub fn take_history_clear(&mut self) -> bool {
        std::mem::take(&mut self.pending_history_clear)
    }
}

#[cfg(test)]
mod tests {
    use super::{NewSessionDialog, SideConfig, SideKind};

    #[test]
    fn stale_probe_event_releases_running_state() {
        let mut dialog = NewSessionDialog::new();
        dialog.generation = 5;
        dialog.probe_running = true;
        dialog.record_probe(4, false, "stale".to_string());
        assert!(
            !dialog.probe_running,
            "stale event must clear the running flag"
        );
        assert!(dialog.probe.is_none(), "stale event must not set a result");
        dialog.record_probe(5, true, "ok".to_string());
        assert_eq!(dialog.probe, Some((5, true, "ok".to_string())));
    }

    #[test]
    fn side_config_serializes_with_defaults() {
        let side = SideConfig::default();
        assert_eq!(side.kind, SideKind::Local);
        let json = serde_json::to_string(&side).expect("serialize side");
        let back: SideConfig = serde_json::from_str(&json).expect("deserialize side");
        assert_eq!(back, side);
    }

    #[test]
    fn history_clear_request_is_taken_once() {
        let mut dialog = NewSessionDialog::new();
        assert!(!dialog.take_history_clear());
        dialog.pending_history_clear = true;
        assert!(dialog.take_history_clear());
        assert!(!dialog.take_history_clear(), "flag must be consumed once");
    }
}
