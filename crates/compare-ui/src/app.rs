//! egui application shell: toolbar, tab bar, panels, keyboard shortcuts
//! and the per-frame event pump that folds [`UiEvent`]s into the
//! [`WorkspaceController`] state.

use std::time::{Duration, Instant};

use compare_core::{AlignedDirRow, CompareRules, DirDiffSummary, SyncDirection};
use egui::{Color32, Ui};
use tokio::sync::mpsc;

use compare_ai_bridge::server::DEFAULT_PORT;

use crate::bridge_link::BridgeLink;
use crate::dialogs::{NewSessionDialog, SessionRequest};
use crate::file_view::FileViewAction;
use crate::folder_view::FolderViewAction;
use crate::history::RecentSessions;
use crate::runner::{SessionRunner, UiEvent};
use crate::settings::UiSettings;
use crate::settings_dialog::SettingsDialog;
use crate::state::{FilePair, FolderPhase, RunStatus, SideFs, TabContent, TabId, WorkspaceController};

/// How long a toast/status flash stays visible.
const TOAST_TTL_SECS: f32 = 6.0;

/// A folder session whose sides are still being materialized (FTPS
/// connect resolves asynchronously in the runner).
struct PendingFolder {
    request_id: u64,
    title: String,
    rules: CompareRules,
    compare_content: bool,
}

/// Root egui application: owns the tabbed workspace, the background
/// session runner and the AI bridge link.
pub struct RustCompareApp {
    ws: WorkspaceController,
    runner: SessionRunner,
    events: mpsc::Receiver<UiEvent>,
    new_session: NewSessionDialog,
    bridge: BridgeLink,
    bridge_port: u16,
    pending: Option<PendingFolder>,
    next_request: u64,
    /// Transient status-line message with its expiry instant.
    toast: Option<(String, Instant)>,
    /// Look-&-feel preferences (theme, editor font, editor text color).
    settings: UiSettings,
    /// Recently used comparison sessions (persisted, credentials stripped).
    history: RecentSessions,
    /// Settings dialog (draft editor for [`Self::settings`]).
    settings_dialog: SettingsDialog,
    /// Last settings snapshot applied to egui — change detection so the
    /// font pipeline is not rebuilt every frame.
    applied_settings: Option<UiSettings>,
}

impl RustCompareApp {
    /// Called from `lib.rs::run` inside the eframe app creator closure.
    pub fn new(cc: &eframe::CreationContext<'_>, handle: tokio::runtime::Handle) -> Self {
        let settings = UiSettings::load();
        settings.apply_visuals(&cc.egui_ctx);
        settings.install_fonts(&cc.egui_ctx);
        let (runner, events) = SessionRunner::new(handle.clone());
        let bridge = BridgeLink::spawn(&handle, DEFAULT_PORT);
        Self {
            ws: WorkspaceController::new(),
            runner,
            events,
            new_session: NewSessionDialog::new(),
            bridge,
            bridge_port: DEFAULT_PORT,
            pending: None,
            next_request: 0,
            toast: None,
            settings_dialog: SettingsDialog::new(),
            applied_settings: Some(settings.clone()),
            history: RecentSessions::load(),
            settings,
        }
    }
}

/// Expiry instant for a freshly raised toast.
fn toast_expiry() -> Instant {
    Instant::now() + Duration::from_secs_f32(TOAST_TTL_SECS)
}

impl RustCompareApp {
    /// Drains every pending [`UiEvent`] and folds it into the workspace.
    /// Returns whether anything arrived, i.e. whether the workspace changed.
    fn pump_events(&mut self) -> bool {
        let mut mutated = false;
        while let Ok(event) = self.events.try_recv() {
            mutated = true;
            match event {
                UiEvent::FolderSessionReady {
                    request_id,
                    left,
                    right,
                    error,
                } => {
                    self.on_folder_session_ready(request_id, left, right, error);
                }
                UiEvent::FolderProgress {
                    tab_id,
                    completed,
                    current,
                } => {
                    if let Some(TabContent::Folder(folder)) =
                        self.ws.tab_mut(&tab_id).map(|t| &mut t.content)
                    {
                        folder.progress = (completed, current);
                        folder.status = RunStatus::Running;
                    }
                }
                UiEvent::FolderRow { tab_id, row } => {
                    if let Some(TabContent::Folder(folder)) =
                        self.ws.tab_mut(&tab_id).map(|t| &mut t.content)
                    {
                        folder.upsert_row(row);
                    }
                }
                UiEvent::FolderFinished {
                    tab_id,
                    summary,
                    error,
                } => {
                    let mut verify_started = false;
                    if let Some(TabContent::Folder(folder)) =
                        self.ws.tab_mut(&tab_id).map(|t| &mut t.content)
                    {
                        folder.summary = summary;
                        verify_started = folder.on_pass_finished(error.as_deref());
                        if verify_started {
                            let cancel = self.runner.compare_folder(tab_id.clone(), folder, true);
                            folder.cancel = Some(cancel);
                        }
                    }
                    let message = if verify_started {
                        "목록 수집 완료 — 내용 비교 진행 중…".to_string()
                    } else if error.is_some() {
                        "폴더 비교 실패".to_string()
                    } else {
                        format!("폴더 비교 완료: {}행", summary.total_rows)
                    };
                    self.toast = Some((message, toast_expiry()));
                }
                UiEvent::FileLoaded { tab_id, loaded } => {
                    if let Some(TabContent::File(file)) =
                        self.ws.tab_mut(&tab_id).map(|t| &mut t.content)
                    {
                        file.set_texts(
                            loaded.left,
                            loaded.right,
                            loaded.left_binary,
                            loaded.right_binary,
                        );
                        file.status = RunStatus::Done;
                        if let Some(group) = file.model.groups.first() {
                            file.scroll
                                .center_on(group.start as f32 * crate::file_view::LINE_H);
                        }
                    }
                }
                UiEvent::FileLoadFailed { tab_id, error } => {
                    if let Some(TabContent::File(file)) =
                        self.ws.tab_mut(&tab_id).map(|t| &mut t.content)
                    {
                        file.status = RunStatus::Failed;
                        file.error = Some(error.clone());
                    }
                    self.toast = Some((format!("파일 로드 실패: {error}"), toast_expiry()));
                }
                UiEvent::FileSaved {
                    tab_id,
                    left,
                    error,
                } => {
                    if let Some(TabContent::File(file)) =
                        self.ws.tab_mut(&tab_id).map(|t| &mut t.content)
                    {
                        match error {
                            None => file.mark_saved(left, !left),
                            Some(message) => {
                                file.status = RunStatus::Failed;
                                file.error = Some(message);
                            }
                        }
                    }
                }
                UiEvent::FtpsTested {
                    generation,
                    ok,
                    message,
                } => {
                    self.new_session.record_probe(generation, ok, message);
                }
                UiEvent::RowSynced {
                    tab_id,
                    applied,
                    error,
                } => match error {
                    None => {
                        self.toast = Some((format!("동기화 완료: {applied}항목"), toast_expiry()));
                        self.start_folder_listing(&tab_id);
                    }
                    Some(message) => {
                        self.toast = Some((format!("동기화 실패: {message}"), toast_expiry()));
                    }
                },
            }
        }
        mutated
    }

    /// A new folder session materialized both sides: open its comparison
    /// tab in the idle state and immediately load the folder listing so
    /// the user sees the file tree right away without an extra click.
    fn on_folder_session_ready(
        &mut self,
        request_id: u64,
        left: crate::state::SideFs,
        right: crate::state::SideFs,
        error: Option<String>,
    ) {
        let Some(pending) = self.pending.take_if(|p| p.request_id == request_id) else {
            return;
        };
        let tab_id = self.ws.open_folder_tab(
            pending.title,
            left,
            right,
            pending.rules,
            pending.compare_content,
        );
        let Some(TabContent::Folder(folder)) = self.ws.tab_mut(&tab_id).map(|t| &mut t.content)
        else {
            return;
        };
        if let Some(message) = error {
            folder.status = RunStatus::Failed;
            folder.error = Some(message);
        } else {
            // Immediately start the listing pass so the tree appears without
            // requiring an extra click on the tab toolbar button.
            self.start_folder_listing(&tab_id);
        }
    }

    /// Hands a confirmed dialog request to the runner; parked as pending
    /// until both sides materialize (FolderSessionReady). The confirmed
    /// pair is remembered in the recent-session history (credentials
    /// stripped, saved best-effort).
    fn start_new_session(&mut self, request: SessionRequest) {
        self.history.record(&request);
        if let Err(error) = self.history.save() {
            tracing::warn!("히스토리 저장 실패: {error}");
        }
        self.next_request += 1;
        let request_id = self.next_request;
        let title = format!("{} ↔ {}", request.left.describe(), request.right.describe());
        self.pending = Some(PendingFolder {
            request_id,
            title,
            rules: request.rules,
            compare_content: request.compare_content,
        });
        self.runner
            .open_folder_session(request_id, &request.left, &request.right);
    }

    /// Starts the folder listing pass only (metadata, no content
    /// verification). Rows appear immediately; content comparison is NOT
    /// run unless the user explicitly presses "내용 비교 시작".
    fn start_folder_listing(&mut self, tab_id: &str) {
        let Some(TabContent::Folder(folder)) = self.ws.tab_mut(tab_id).map(|t| &mut t.content)
        else {
            return;
        };
        folder.status = RunStatus::Running;
        folder.phase = FolderPhase::Listing;
        folder.error = None;
        folder.rows.clear();
        folder.summary = DirDiffSummary::default();
        folder.progress = (0, String::new());
        folder.selected = None;
        let cancel = self
            .runner
            .compare_folder(tab_id.to_string(), folder, false);
        folder.cancel = Some(cancel);
    }

    /// Starts content verification on rows already listed. Requires a
    /// previous listing pass; does nothing if no rows exist.
    fn start_content_verify(&mut self, tab_id: &str) {
        let Some(TabContent::Folder(folder)) = self.ws.tab_mut(tab_id).map(|t| &mut t.content)
        else {
            return;
        };
        if folder.rows.is_empty() {
            return;
        }
        folder.status = RunStatus::Running;
        folder.phase = FolderPhase::Verifying;
        folder.error = None;
        folder.progress = (0, String::new());
        let cancel = self.runner.compare_folder(tab_id.to_string(), folder, true);
        folder.cancel = Some(cancel);
    }

    /// Applies one folder-view action emitted by `folder_view::show`.
    fn handle_folder_action(&mut self, tab_id: &TabId, action: FolderViewAction) {
        match action {
            FolderViewAction::LoadListing => self.start_folder_listing(tab_id),
            FolderViewAction::StartVerify => self.start_content_verify(tab_id),
            FolderViewAction::Cancel => {
                if let Some(TabContent::Folder(folder)) =
                    self.ws.tab_mut(tab_id).map(|t| &mut t.content)
                {
                    if let Some(cancel) = folder.cancel.take() {
                        cancel.cancel();
                    }
                }
            }
            FolderViewAction::ToggleHideIdentical
            | FolderViewAction::ToggleCompareContent
            | FolderViewAction::ToggleIgnoreCrlf
            | FolderViewAction::ToggleIgnoreWhitespace => self.start_folder_listing(tab_id),
            FolderViewAction::OpenFilePair {
                left_path,
                right_path,
            } => {
                self.open_file_tab_from_row(tab_id, left_path, right_path);
            }
            FolderViewAction::CopyRow {
                relative_path,
                to_right,
            } => {
                self.copy_folder_row(tab_id, relative_path, to_right);
            }
            FolderViewAction::CompareFilePair {
                left_path,
                right_path,
            } => {
                self.open_file_tab_from_row(tab_id, left_path, right_path);
            }
            FolderViewAction::CompareInline {
                left_path,
                right_path,
            } => {
                self.convert_and_load_file(tab_id, left_path, right_path);
            }
            FolderViewAction::CompareFolder {
                left_path,
                right_path,
            } => {
                self.open_folder_tab_from_row(tab_id, left_path, right_path);
            }
            FolderViewAction::Sync { to_right } => self.sync_folder_tab(tab_id, to_right),
        }
    }

    /// Streams the whole filtered row set to the opposite side.
    fn sync_folder_tab(&mut self, tab_id: &TabId, to_right: bool) {
        let direction = if to_right {
            SyncDirection::LeftToRight
        } else {
            SyncDirection::RightToLeft
        };
        let Some(TabContent::Folder(folder)) = self.ws.tab(tab_id).map(|t| &t.content) else {
            return;
        };
        let rows: Vec<AlignedDirRow> = if folder.hide_identical {
            folder.display_rows().into_iter().cloned().collect()
        } else {
            folder.rows.clone()
        };
        if rows.is_empty() {
            return;
        }
        self.runner
            .apply_row_sync(tab_id.clone(), folder, rows, direction);
        self.toast = Some((String::from("동기화 시작…"), toast_expiry()));
    }

    /// Streams ONE row (file or folder subtree) to the opposite side.
    fn copy_folder_row(&mut self, tab_id: &TabId, relative_path: String, to_right: bool) {
        let direction = if to_right {
            SyncDirection::LeftToRight
        } else {
            SyncDirection::RightToLeft
        };
        let Some(TabContent::Folder(folder)) = self.ws.tab(tab_id).map(|t| &t.content) else {
            return;
        };
        let Some(row) = folder
            .rows
            .iter()
            .find(|r| r.relative_path == relative_path)
            .cloned()
        else {
            return;
        };
        self.runner
            .apply_row_sync(tab_id.clone(), folder, vec![row], direction);
        self.toast = Some((format!("복사 시작… {relative_path}"), toast_expiry()));
    }

    /// Opens (or focuses) the file tab for a folder-row pair (UI-01 dedup)
    /// and starts loading both texts for freshly created tabs.
    fn open_file_tab_from_row(
        &mut self,
        folder_tab_id: &TabId,
        left_path: String,
        right_path: String,
    ) {
        let (left, right, rules) = {
            let Some(TabContent::Folder(folder)) = self.ws.tab(folder_tab_id).map(|t| &t.content)
            else {
                return;
            };
            (folder.left.clone(), folder.right.clone(), folder.rules)
        };
        let pair = FilePair {
            left_path,
            right_path,
        };
        let opened = self.ws.open_file_tab(
            pair.clone(),
            left.clone(),
            right.clone(),
            Some(folder_tab_id.clone()),
            rules,
        );
        if opened.created {
            self.runner.load_file(opened.tab_id, pair, &left, &right);
        }
    }

    /// Opens a new folder-comparison tab for the subdirectory at the given
    /// left/right paths, then immediately starts the listing pass.
    fn open_folder_tab_from_row(
        &mut self,
        folder_tab_id: &TabId,
        left_path: String,
        right_path: String,
    ) {
        let (left, right, rules, compare_content) = {
            let Some(TabContent::Folder(folder)) = self.ws.tab(folder_tab_id).map(|t| &t.content)
            else {
                return;
            };
            (
                folder.left.clone(),
                folder.right.clone(),
                folder.rules,
                folder.compare_content,
            )
        };
        let left = SideFs {
            fs: left.fs,
            root: left_path.clone(),
            display_uri: left_path.clone(),
        };
        let right = SideFs {
            fs: right.fs,
            root: right_path.clone(),
            display_uri: right_path.clone(),
        };
        let title = format!(
            "{} ↔ {}",
            left_path.rsplit(['/', '\\']).next().unwrap_or(&left_path),
            right_path.rsplit(['/', '\\']).next().unwrap_or(&right_path)
        );
        let tab_id = self.ws.open_folder_tab(title, left, right, rules, compare_content);
        self.start_folder_listing(&tab_id);
    }

    /// Converts the current folder tab into a file-comparison tab for the
    /// given pair and starts loading both texts (no new tab created).
    fn convert_and_load_file(
        &mut self,
        folder_tab_id: &TabId,
        left_path: String,
        right_path: String,
    ) {
        let (left, right, rules) = {
            let Some(TabContent::Folder(folder)) = self.ws.tab(folder_tab_id).map(|t| &t.content)
            else {
                return;
            };
            (folder.left.clone(), folder.right.clone(), folder.rules)
        };
        let pair = FilePair {
            left_path,
            right_path,
        };
        let converted = self.ws.convert_folder_tab_to_file(
            folder_tab_id,
            pair.clone(),
            left.clone(),
            right.clone(),
            rules,
        );
        if converted {
            self.runner.load_file(folder_tab_id.to_string(), pair, &left, &right);
        }
    }

    /// Applies one file-view action emitted by `file_view::show`.
    fn handle_file_action(&mut self, tab_id: &TabId, action: FileViewAction) {
        match action {
            FileViewAction::CopyGroup { group, to_right } => {
                if let Some(TabContent::File(file)) =
                    self.ws.tab_mut(tab_id).map(|t| &mut t.content)
                {
                    if file.copy_group(group, to_right) {
                        let side = if to_right { "오른쪽" } else { "왼쪽" };
                        self.toast = Some((format!("{side}에 병합됨 — 저장 필요"), toast_expiry()));
                    }
                }
            }
            FileViewAction::StepGroup { forward } => {
                if let Some(TabContent::File(file)) =
                    self.ws.tab_mut(tab_id).map(|t| &mut t.content)
                {
                    if let Some(row) = file.step_group(forward) {
                        file.scroll.center_on(row as f32 * crate::file_view::LINE_H);
                    }
                }
            }
            FileViewAction::Save { left } => {
                let Some(TabContent::File(file)) = self.ws.tab(tab_id).map(|t| &t.content) else {
                    return;
                };
                let (side, path, text) = if left {
                    (
                        file.left.clone(),
                        file.pair.left_path.clone(),
                        file.left_text.clone(),
                    )
                } else {
                    (
                        file.right.clone(),
                        file.pair.right_path.clone(),
                        file.right_text.clone(),
                    )
                };
                self.runner
                    .save_side(tab_id.clone(), &side, &path, text, left);
            }
        }
    }

    /// Global keyboard shortcuts (Ctrl+N/W/Tab, F8 navigation).
    /// Shortcut bindings are read from [`UiSettings`] so users can change them.
    /// Returns whether any shortcut fired.
    fn handle_shortcuts(&mut self, ctx: &egui::Context) -> bool {
        let input = ctx.input(|i| i.clone());
        let shortcuts = &self.settings.shortcuts;
        let mut fired = false;

        if shortcuts.get("new_session").is_some_and(|s| s.matches(&input)) {
            self.new_session.open();
            fired = true;
        }
        if shortcuts.get("close_tab").is_some_and(|s| s.matches(&input)) {
            self.ws.close_active();
            fired = true;
        }
        if shortcuts.get("next_tab").is_some_and(|s| s.matches(&input)) {
            self.ws.cycle_tab(1);
            fired = true;
        }
        if shortcuts.get("prev_tab").is_some_and(|s| s.matches(&input)) {
            self.ws.cycle_tab(-1);
            fired = true;
        }
        if shortcuts.get("next_diff").is_some_and(|s| s.matches(&input))
            || shortcuts.get("prev_diff").is_some_and(|s| s.matches(&input))
        {
            if let Some(TabContent::File(file)) = self.ws.active_tab_mut().map(|t| &mut t.content) {
                let forward = shortcuts
                    .get("next_diff")
                    .is_some_and(|s| s.matches(&input));
                if let Some(row) = file.step_group(forward) {
                    file.scroll.center_on(row as f32 * crate::file_view::LINE_H);
                    fired = true;
                }
            }
        }
        fired
    }

    /// Mirrors the workspace into the AI bridge (best-effort, non-blocking).
    fn publish_bridge(&mut self) {
        self.bridge.publish(&self.ws);
    }

    /// Top toolbar: new session + AI bridge status.
    fn show_toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if ui.button("＋ 새 비교 (Ctrl+N)").clicked() {
                self.new_session.open();
            }
            ui.separator();
            ui.label(format!(
                "AI 브리지: 127.0.0.1:{} (GET /tabs · /session/active)",
                self.bridge_port
            ));
            ui.separator();
            if ui.button("⚙ 설정").clicked() {
                self.settings_dialog.open(&self.settings);
            }
        });
    }

    /// Window tab bar (agents.md §4.D.1): click focuses, × closes.
    /// Returns whether focus or the tab set changed.
    fn show_tab_bar(&mut self, ui: &mut Ui) -> bool {
        let mut mutated = false;
        ui.horizontal(|ui| {
            let active = self.ws.active_id().cloned();
            let tabs: Vec<(TabId, String)> = self
                .ws
                .tabs()
                .iter()
                .map(|t| (t.id.clone(), t.title.clone()))
                .collect();
            if tabs.is_empty() {
                ui.label("탭 없음 — Ctrl+N으로 시작");
            }
            for (id, title) in tabs {
                let is_active = active.as_deref() == Some(id.as_str());
                if ui
                    .selectable_label(is_active, format!(" {title} "))
                    .clicked()
                {
                    self.ws.focus(&id);
                    mutated = true;
                }
                if ui.small_button("×").clicked() && self.ws.close_tab(&id) {
                    self.toast = Some((format!("탭 닫힘: {title}"), toast_expiry()));
                    mutated = true;
                }
            }
        });
        mutated
    }

    /// Bottom status strip with the transient toast.
    fn show_status_bar(&mut self, ui: &mut Ui) {
        ui.separator();
        ui.horizontal(|ui| {
            if let Some((message, expiry)) = self.toast.clone() {
                if expiry > Instant::now() {
                    ui.label(egui::RichText::new(message).color(Color32::from_rgb(150, 200, 255)));
                } else {
                    self.toast = None;
                }
            }
        });
    }
}

impl eframe::App for RustCompareApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let mut mutated = self.pump_events();

        // Look-&-feel: persist and re-apply only when settings actually
        // changed (the font pipeline must not be rebuilt every frame).
        if self.applied_settings.as_ref() != Some(&self.settings) {
            if let Err(error) = self.settings.save() {
                tracing::warn!("설정 저장 실패: {error}");
            }
            self.settings.apply_visuals(ctx);
            self.settings.install_fonts(ctx);
            self.applied_settings = Some(self.settings.clone());
        }

        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| self.show_toolbar(ui));
        let mut tabs_changed = false;
        egui::TopBottomPanel::top("tab_bar").show(ctx, |ui| {
            tabs_changed = self.show_tab_bar(ui);
        });
        mutated |= tabs_changed;
        egui::TopBottomPanel::bottom("status_bar").show(ctx, |ui| self.show_status_bar(ui));

        egui::CentralPanel::default().show(ctx, |ui| {
            let Some(tab_id) = self.ws.active_id().cloned() else {
                ui.centered_and_justified(|ui| {
                    ui.label("Ctrl+N으로 새 비교 세션을 시작하세요.");
                });
                return;
            };
            let mut folder_actions: Vec<(TabId, FolderViewAction)> = Vec::new();
            let mut file_actions: Vec<(TabId, FileViewAction)> = Vec::new();
            let palette = self.settings.palette();
            if let Some(tab) = self.ws.tab_mut(&tab_id) {
                match &mut tab.content {
                    TabContent::Folder(folder) => {
                        for action in crate::folder_view::show(ui, folder, &palette) {
                            folder_actions.push((tab_id.clone(), action));
                        }
                    }
                    TabContent::File(file) => {
                        for action in crate::file_view::show(ui, &tab_id, file, &palette) {
                            file_actions.push((tab_id.clone(), action));
                        }
                    }
                }
            }
            for (id, action) in folder_actions {
                mutated = true;
                self.handle_folder_action(&id, action);
            }
            for (id, action) in file_actions {
                mutated = true;
                self.handle_file_action(&id, action);
            }
        });

        if let Some(request) = self.new_session.show(ctx, self.history.entries()) {
            mutated = true;
            self.start_new_session(request);
        }
        if self.new_session.take_history_clear() {
            mutated = true;
            self.history.clear();
            if let Err(error) = self.history.save() {
                tracing::warn!("히스토리 저장 실패: {error}");
            }
            self.toast = Some((
                "최근 세션 히스토리를 비웠습니다".to_string(),
                toast_expiry(),
            ));
        }
        if let Some(new_settings) = self.settings_dialog.show(ctx) {
            mutated = true;
            self.settings = new_settings;
        }
        if let Some((generation, config)) = self.new_session.take_probe_request() {
            mutated = true;
            self.runner.test_ftps(generation, &config);
        }

        mutated |= self.handle_shortcuts(ctx);
        if mutated {
            self.publish_bridge();
        }
    }
}
