//! Headless workspace state machine — the tab lifecycle of the GUI
//! (agents.md §4.D.1) with zero `egui` dependency, so UI-01..UI-04 run as
//! plain unit/integration tests.
//!
//! The egui layer (`app.rs`, `*_view.rs`) reads this state every frame and
//! mutates it through the methods below; all mutation flows through
//! [`WorkspaceController`] so tab invariants (dedup, focus, ordering) hold
//! regardless of which widget triggered the change.

use std::sync::Arc;

use compare_core::{
    aligned_line_diff, AlignedDirRow, AlignedLine, CompareRules, DirDiffSummary, TextDiffOptions,
};
use compare_vfs::FileSystem;
use tokio_util::sync::CancellationToken;

use crate::viewmodel;

/// Stable tab identifier (also used by the AI bridge snapshots).
pub type TabId = String;

/// Lifecycle of one comparison session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStatus {
    /// Nothing started / idle.
    Idle,
    /// Background task is producing data.
    Running,
    /// Finished successfully.
    Done,
    /// Finished with an error (`error` holds a user-presentable message).
    Failed,
}

/// A resolved side of a comparison: which backend + path to address.
#[derive(Clone)]
pub struct SideFs {
    pub fs: Arc<dyn FileSystem>,
    /// Absolute path/URI of the root (unredacted local path or ftps path).
    pub root: String,
    /// Credential-redacted URI for display / AI bridge payloads.
    pub display_uri: String,
}

impl std::fmt::Debug for SideFs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SideFs")
            .field("root", &self.root)
            .field("display_uri", &self.display_uri)
            .finish_non_exhaustive()
    }
}

/// Minimal 2D vector for the headless state (kept framework-free).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// Shared scroll state of BOTH panes of a comparison view (file view) —
/// one source of truth; every pane reads the same offset, so left and right
/// are always exactly aligned (UI-03).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SyncedScroll {
    /// Content-space offset of the viewport's top-left corner (pixels).
    pub offset: Vec2,
    /// Total scrollable content size (pixels).
    pub content: Vec2,
    /// Visible viewport size (pixels).
    pub viewport: Vec2,
}

impl SyncedScroll {
    pub fn new() -> Self {
        Self::default()
    }

    /// Viewport size changed; keeps the offset clamped.
    pub fn set_viewport(&mut self, viewport: Vec2) {
        self.viewport = viewport;
        self.clamp();
    }

    /// Content size changed (after a re-diff); keeps the offset clamped.
    pub fn set_content(&mut self, content: Vec2) {
        self.content = content;
        self.clamp();
    }

    /// Scrolls by `delta` pixels (positive y = towards the top). Both panes
    /// share this exact state — there is no per-pane offset to drift apart.
    pub fn scroll_by(&mut self, delta: Vec2) {
        self.offset.x -= delta.x;
        self.offset.y -= delta.y;
        self.clamp();
    }

    /// Jumps so that `content_y` is centered vertically (used by the
    /// minimap and next/prev diff navigation).
    pub fn center_on(&mut self, content_y: f32) {
        self.offset.y = content_y - self.viewport.y / 2.0;
        self.clamp();
    }

    fn clamp(&mut self) {
        let max_x = (self.content.x - self.viewport.x).max(0.0);
        let max_y = (self.content.y - self.viewport.y).max(0.0);
        self.offset.x = self.offset.x.clamp(0.0, max_x);
        self.offset.y = self.offset.y.clamp(0.0, max_y);
    }

    /// Left pane read accessor — structurally identical to [`Self::right`]
    /// because both panes render from this single shared offset.
    pub fn left(&self) -> Vec2 {
        self.offset
    }

    /// Right pane read accessor.
    pub fn right(&self) -> Vec2 {
        self.offset
    }
}

/// State of one folder-comparison tab.
pub struct FolderTabState {
    pub left: SideFs,
    pub right: SideFs,
    pub rules: CompareRules,
    pub compare_content: bool,
    pub status: RunStatus,
    pub rows: Vec<AlignedDirRow>,
    pub summary: DirDiffSummary,
    /// Last progress event: (completed rows, current relative path).
    pub progress: (u64, String),
    pub error: Option<String>,
    /// "동일 파일 숨기기" display filter (rows are kept; only rendering is
    /// filtered).
    pub hide_identical: bool,
    /// Cancellation token of the running comparison, if any.
    pub cancel: Option<CancellationToken>,
    /// Index of the selected row in DISPLAY space (`None` = no selection).
    pub selected: Option<usize>,
}

impl FolderTabState {
    pub fn new(left: SideFs, right: SideFs, rules: CompareRules, compare_content: bool) -> Self {
        Self {
            left,
            right,
            rules,
            compare_content,
            status: RunStatus::Idle,
            rows: Vec::new(),
            summary: DirDiffSummary::default(),
            progress: (0, String::new()),
            error: None,
            hide_identical: false,
            cancel: None,
            selected: None,
        }
    }

    /// Display rows (applies the `hide_identical` filter while keeping the
    /// full `rows` intact for sync planning).
    pub fn display_rows(&self) -> Vec<&AlignedDirRow> {
        self.rows
            .iter()
            .filter(|row| {
                !(self.hide_identical && row.status == compare_core::DirRowStatus::Identical)
            })
            .collect()
    }

    /// Replaces the whole row set (comparison completed).
    pub fn set_rows(&mut self, rows: Vec<AlignedDirRow>, summary: DirDiffSummary) {
        self.rows = rows;
        self.summary = summary;
    }
}

/// A left/right file pair addressed by a folder tab (the file-tab dedup
/// key, UI-01).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FilePair {
    pub left_path: String,
    pub right_path: String,
}

/// State of one side-by-side file comparison tab.
pub struct FileTabState {
    pub pair: FilePair,
    /// Display names (file name part of the pair).
    pub left_name: String,
    pub right_name: String,
    pub left: SideFs,
    pub right: SideFs,
    /// Parent folder tab, when opened from a folder comparison.
    pub parent_tab: Option<TabId>,
    pub rules: CompareRules,
    pub status: RunStatus,
    pub error: Option<String>,
    /// Decoded text of each side (binary files arrive flagged).
    pub left_text: String,
    pub right_text: String,
    pub left_binary: bool,
    pub right_binary: bool,
    /// Recomputed aligned view (ghost-aligned lines + changed groups).
    pub model: viewmodel::FileDiffModel,
    /// Shared, synchronized scroll of both panes (UI-03).
    pub scroll: SyncedScroll,
    /// Index of the currently focused changed group (next/prev diff).
    pub current_group: usize,
    /// Unsaved copy-arrow edits on each side.
    pub left_dirty: bool,
    pub right_dirty: bool,
}

impl FileTabState {
    pub fn new(
        pair: FilePair,
        left: SideFs,
        right: SideFs,
        parent_tab: Option<TabId>,
        rules: CompareRules,
    ) -> Self {
        let left_name = file_name_of(&pair.left_path);
        let right_name = file_name_of(&pair.right_path);
        Self {
            pair,
            left_name,
            right_name,
            left,
            right,
            parent_tab,
            rules,
            status: RunStatus::Idle,
            error: None,
            left_text: String::new(),
            right_text: String::new(),
            left_binary: false,
            right_binary: false,
            model: viewmodel::FileDiffModel::default(),
            scroll: SyncedScroll::new(),
            current_group: 0,
            left_dirty: false,
            right_dirty: false,
        }
    }

    /// Installs freshly loaded texts and computes the first diff view.
    pub fn set_texts(
        &mut self,
        left: String,
        right: String,
        left_binary: bool,
        right_binary: bool,
    ) {
        self.left_text = left;
        self.right_text = right;
        self.left_binary = left_binary;
        self.right_binary = right_binary;
        self.recompute();
    }

    /// Recomputes the aligned diff from the current texts (after a copy
    /// merge, UI-04).
    pub fn recompute(&mut self) {
        let options = TextDiffOptions {
            rules: self.rules,
            ..TextDiffOptions::default()
        };
        self.model = viewmodel::FileDiffModel::compute(&self.left_text, &self.right_text, &options);
        let last = self.model.groups.len().saturating_sub(1);
        self.current_group = self.current_group.min(last);
    }

    /// Copies changed group `group` from one side to the other, marks the
    /// target dirty and recomputes the diff (UI-04).
    ///
    /// Returns `true` when the copy changed the target text.
    pub fn copy_group(&mut self, group: usize, to_right: bool) -> bool {
        if group >= self.model.groups.len() {
            return false;
        }
        let range = self.model.groups[group].clone();
        let applied = viewmodel::copy_group(
            &self.model.lines,
            range,
            to_right,
            &self.left_text,
            &self.right_text,
        );
        let Some((new_left, new_right)) = applied else {
            return false;
        };
        if to_right {
            self.right_text = new_right;
            self.right_dirty = true;
        } else {
            self.left_text = new_left;
            self.left_dirty = true;
        }
        self.recompute();
        true
    }

    /// Jumps to the next (`forward`) / previous changed group, returning
    /// the group's first visual row (or `None` when there is no group).
    pub fn step_group(&mut self, forward: bool) -> Option<usize> {
        if self.model.groups.is_empty() {
            return None;
        }
        let last = self.model.groups.len() - 1;
        self.current_group = if forward {
            (self.current_group + 1).min(last)
        } else {
            self.current_group.saturating_sub(1)
        };
        Some(self.model.groups[self.current_group].start)
    }

    /// Sides with unsaved edits (save order: left first).
    pub fn dirty_sides(&self) -> (bool, bool) {
        (self.left_dirty, self.right_dirty)
    }

    /// Clears the dirty flags after a successful save.
    pub fn mark_saved(&mut self, left_saved: bool, right_saved: bool) {
        if left_saved {
            self.left_dirty = false;
        }
        if right_saved {
            self.right_dirty = false;
        }
    }
}

fn file_name_of(path: &str) -> String {
    path.rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
        .to_string()
}

/// One open comparison tab.
pub enum TabContent {
    Folder(FolderTabState),
    File(FileTabState),
}

/// A tab with its identity.
pub struct Tab {
    pub id: TabId,
    pub title: String,
    pub content: TabContent,
}

/// Owns all open tabs, the focused tab and the id generator. Mirrored into
/// the AI bridge by [`crate::bridge_link`] on every mutation.
#[derive(Default)]
pub struct WorkspaceController {
    tabs: Vec<Tab>,
    active: Option<TabId>,
    next_id: u64,
}

impl WorkspaceController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn active_id(&self) -> Option<&TabId> {
        self.active.as_ref()
    }

    /// The focused tab, if any.
    pub fn active_tab(&self) -> Option<&Tab> {
        let id = self.active.as_deref()?;
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        let id = self.active.clone()?;
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn tab(&self, id: &str) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn tab_mut(&mut self, id: &str) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    fn fresh_id(&mut self, prefix: &str) -> TabId {
        self.next_id += 1;
        format!("{prefix}-{}", self.next_id)
    }

    /// Opens a folder-comparison tab (new tab per session, focused on
    /// creation).
    pub fn open_folder_tab(
        &mut self,
        title: String,
        left: SideFs,
        right: SideFs,
        rules: CompareRules,
        compare_content: bool,
    ) -> TabId {
        let id = self.fresh_id("folder");
        self.tabs.push(Tab {
            id: id.clone(),
            title,
            content: TabContent::Folder(FolderTabState::new(left, right, rules, compare_content)),
        });
        self.active = Some(id.clone());
        id
    }

    /// Opens (or focuses) the file-comparison tab for the EXACT left/right
    /// pair (agents.md §4.D.1):
    ///
    /// * No matching tab → creates one, appends it and immediately focuses
    ///   it (`created == true`).
    /// * Existing tab for the same pair → focuses it WITHOUT duplicating
    ///   (`created == false`, same id as before).
    pub fn open_file_tab(
        &mut self,
        pair: FilePair,
        left: SideFs,
        right: SideFs,
        parent_tab: Option<TabId>,
        rules: CompareRules,
    ) -> FileTabOpen {
        let existing = self
            .tabs
            .iter()
            .find(|tab| matches!(&tab.content, TabContent::File(f) if f.pair == pair))
            .map(|tab| tab.id.clone());
        if let Some(id) = existing {
            self.active = Some(id.clone());
            return FileTabOpen {
                created: false,
                tab_id: id,
            };
        }
        let id = self.fresh_id("file");
        let title = format!(
            "{} ↔ {}",
            file_name_of(&pair.left_path),
            file_name_of(&pair.right_path)
        );
        self.tabs.push(Tab {
            id: id.clone(),
            title,
            content: TabContent::File(FileTabState::new(pair, left, right, parent_tab, rules)),
        });
        self.active = Some(id.clone());
        FileTabOpen {
            created: true,
            tab_id: id,
        }
    }

    /// Closes the tab with `id`; returns `true` when it existed. Closing
    /// the focused tab focuses the neighbour to its left (or the first).
    pub fn close_tab(&mut self, id: &str) -> bool {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else {
            return false;
        };
        let was_active = self.active.as_deref() == Some(id);
        self.tabs.remove(index);
        if was_active {
            let new_index = index.min(self.tabs.len().saturating_sub(1));
            self.active = self.tabs.get(new_index).map(|t| t.id.clone());
        }
        true
    }

    /// Closes the focused tab (`Ctrl+W`); `true` when one was closed.
    pub fn close_active(&mut self) -> bool {
        match self.active.clone() {
            Some(id) => self.close_tab(&id),
            None => false,
        }
    }

    /// Focuses the next (`+1`) or previous (`-1`) tab (Ctrl+Tab cycling).
    pub fn cycle_tab(&mut self, step: isize) {
        if self.tabs.is_empty() {
            return;
        }
        let current = self
            .active
            .as_deref()
            .and_then(|id| self.tabs.iter().position(|t| t.id == id))
            .unwrap_or(0);
        let len = self.tabs.len() as isize;
        let next = (current as isize + step).rem_euclid(len) as usize;
        self.active = Some(self.tabs[next].id.clone());
    }

    /// Focuses a tab directly; `false` when no such tab exists.
    pub fn focus(&mut self, id: &str) -> bool {
        if self.tabs.iter().any(|t| t.id == id) {
            self.active = Some(id.to_string());
            true
        } else {
            false
        }
    }
}

/// Result of [`WorkspaceController::open_file_tab`] (UI-01 contract).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileTabOpen {
    /// `true` when a NEW tab was created; `false` when an existing tab for
    /// the exact same pair was focused instead.
    pub created: bool,
    pub tab_id: TabId,
}

/// Convenience: a side pointing at the local disk.
pub fn local_side(root: String) -> SideFs {
    SideFs {
        fs: Arc::new(compare_vfs::LocalFs::new()),
        root: root.clone(),
        display_uri: root,
    }
}

/// Rebuilds the aligned lines of a file tab (exposed for tests).
pub fn aligned_lines(left: &str, right: &str, rules: CompareRules) -> Vec<AlignedLine> {
    let options = TextDiffOptions {
        rules,
        ..TextDiffOptions::default()
    };
    aligned_line_diff(left, right, &options)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local_pair() -> (SideFs, SideFs) {
        (local_side("C:/l".into()), local_side("C:/r".into()))
    }

    #[test]
    fn file_tab_dedup_focuses_existing() {
        let mut ws = WorkspaceController::new();
        let (l, r) = local_pair();
        ws.open_folder_tab("L ↔ R".into(), l, r, CompareRules::default(), true);
        let pair = FilePair {
            left_path: "C:/l/a.txt".into(),
            right_path: "C:/r/a.txt".into(),
        };
        let (l, r) = local_pair();
        let first = ws.open_file_tab(pair.clone(), l, r, None, CompareRules::default());
        assert!(first.created);
        assert_eq!(ws.active_id(), Some(&first.tab_id));

        let (l, r) = local_pair();
        let second = ws.open_file_tab(pair, l, r, None, CompareRules::default());
        assert!(!second.created, "duplicate tab must not be created");
        assert_eq!(second.tab_id, first.tab_id);
        assert_eq!(ws.active_id(), Some(&first.tab_id));
        assert_eq!(ws.tabs().len(), 2, "folder tab + exactly one file tab");
    }

    #[test]
    fn close_active_focuses_neighbour() {
        let mut ws = WorkspaceController::new();
        let (l, r) = local_pair();
        let f1 = ws.open_folder_tab("t1".into(), l, r, CompareRules::default(), true);
        let (l, r) = local_pair();
        let f2 = ws.open_folder_tab("t2".into(), l, r, CompareRules::default(), true);
        assert_eq!(ws.active_id(), Some(&f2));
        assert!(ws.close_active());
        assert_eq!(ws.active_id(), Some(&f1));
        assert!(ws.close_active());
        assert_eq!(ws.active_id(), None);
        assert!(!ws.close_active());
    }

    #[test]
    fn cycle_tabs_wraps() {
        let mut ws = WorkspaceController::new();
        let (l, r) = local_pair();
        let f1 = ws.open_folder_tab("t1".into(), l, r, CompareRules::default(), true);
        let (l, r) = local_pair();
        let f2 = ws.open_folder_tab("t2".into(), l, r, CompareRules::default(), true);
        ws.cycle_tab(1);
        assert_eq!(
            ws.active_id(),
            Some(&f1),
            "forward from the last tab wraps to first"
        );
        ws.cycle_tab(-1);
        assert_eq!(
            ws.active_id(),
            Some(&f2),
            "backward from the first tab wraps to last"
        );
        ws.cycle_tab(-1);
        assert_eq!(ws.active_id(), Some(&f1));
    }

    #[test]
    fn synced_scroll_clamps_and_keeps_panes_equal() {
        let mut s = SyncedScroll::new();
        s.set_viewport(Vec2::new(800.0, 600.0));
        s.set_content(Vec2::new(1200.0, 5000.0));
        s.scroll_by(Vec2::new(0.0, -1200.0));
        assert_eq!(s.left(), Vec2::new(0.0, 1200.0));
        assert_eq!(s.left(), s.right(), "panes read the same shared offset");
        s.scroll_by(Vec2::new(0.0, -999_999.0));
        assert_eq!(s.left().y, 4400.0, "clamped to content - viewport");
        s.scroll_by(Vec2::new(999_999.0, 0.0));
        assert_eq!(s.left().x, 0.0);
        s.center_on(2500.0);
        assert!((s.left().y - 2200.0).abs() < f32::EPSILON);
    }

    #[test]
    fn copy_group_marks_target_dirty_and_recomputes() {
        let mut ws = WorkspaceController::new();
        let (l, r) = local_pair();
        let pair = FilePair {
            left_path: "C:/l/a.txt".into(),
            right_path: "C:/r/a.txt".into(),
        };
        let open = ws.open_file_tab(pair, l, r, None, CompareRules::default());
        let tab = ws.tab_mut(&open.tab_id);
        let Some(TabContent::File(file)) = tab.map(|t| &mut t.content) else {
            panic!("file tab expected");
        };
        file.set_texts("old\nsame\n".into(), "new\nsame\n".into(), false, false);
        assert_eq!(file.model.group_count(), 1);
        assert!(file.copy_group(0, true));
        assert_eq!(file.right_text, "old\nsame\n");
        assert!(file.right_dirty);
        assert!(!file.left_dirty);
        assert_eq!(
            file.model.group_count(),
            0,
            "diff recalculated: no groups left"
        );
        assert!(!file.copy_group(0, true), "no group 0 anymore");
    }
}
