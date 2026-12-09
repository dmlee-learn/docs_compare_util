//! Headless workspace state machine — the tab lifecycle of the GUI
//! (agents.md §4.D.1) with zero `egui` dependency, so UI-01..UI-04 run as
//! plain unit/integration tests.
//!
//! The egui layer (`app.rs`, `*_view.rs`) reads this state every frame and
//! mutates it through the methods below; all mutation flows through
//! [`WorkspaceController`] so tab invariants (dedup, focus, ordering) hold
//! regardless of which widget triggered the change.

use std::collections::{HashMap, HashSet};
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

/// Two-stage flow of a folder comparison (agents.md multi-tier pipeline):
/// the listing pass fills the tree immediately with metadata statuses, the
/// content-verification pass then re-verifies rows in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FolderPhase {
    /// Not running (before the first pass or after the final one).
    #[default]
    Idle,
    /// 1단계: 좌우 트리 목록 수집 중 — 파일 내용은 읽지 않는다.
    Listing,
    /// 2단계: 내용(해시) 검증 중 — 1단계 목록을 제자리 갱신한다.
    Verifying,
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
    /// Two-stage flow stage (목록 수집 → 내용 검증).
    pub phase: FolderPhase,
    pub rows: Vec<AlignedDirRow>,
    pub summary: DirDiffSummary,
    /// Last progress event: (completed rows, current relative path).
    pub progress: (u64, String),
    pub error: Option<String>,
    /// "동일 파일 숨기기" display filter (rows are kept; only rendering is
    /// filtered).
    pub hide_identical: bool,
    /// 파일/폴더 이름 검색어 (부분 일치, 미사용 시 전체 표시).
    pub search: String,
    /// Cancellation token of the running comparison, if any.
    pub cancel: Option<CancellationToken>,
    /// Index of the selected row in DISPLAY space (`None` = no selection).
    pub selected: Option<usize>,
    /// Relative paths of directories the user expanded (the tree view
    /// starts fully collapsed).
    expanded: HashSet<String>,
}

impl FolderTabState {
    pub fn new(left: SideFs, right: SideFs, rules: CompareRules, compare_content: bool) -> Self {
        Self {
            left,
            right,
            rules,
            compare_content,
            status: RunStatus::Idle,
            phase: FolderPhase::Idle,
            rows: Vec::new(),
            summary: DirDiffSummary::default(),
            progress: (0, String::new()),
            error: None,
            hide_identical: false,
            search: String::new(),
            cancel: None,
            selected: None,
            expanded: HashSet::new(),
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

    /// Inserts a streamed row or replaces the row with the same relative
    /// path in place. The listing pass appends new rows; the verification
    /// pass re-emits the same aligned paths with content-verified statuses,
    /// so row order and the expanded-directory set survive the second pass.
    pub fn upsert_row(&mut self, row: AlignedDirRow) {
        if let Some(slot) = self
            .rows
            .iter_mut()
            .find(|existing| existing.relative_path == row.relative_path)
        {
            *slot = row;
        } else {
            self.rows.push(row);
        }
    }

    /// Folds one comparison pass finishing into the state; returns `true`
    /// when the content-verification pass must start right now (the listing
    /// pass finished cleanly with content comparison enabled).
    pub fn on_pass_finished(&mut self, error: Option<&str>) -> bool {
        self.cancel = None;
        let failed = error.is_some();
        if !failed && self.phase == FolderPhase::Listing && self.compare_content {
            self.phase = FolderPhase::Verifying;
            self.status = RunStatus::Running;
            return true;
        }
        self.phase = FolderPhase::Idle;
        self.status = if failed {
            RunStatus::Failed
        } else {
            RunStatus::Done
        };
        self.error = error.map(str::to_string);
        false
    }

    /// Toggles the expanded state of one directory row (tree view).
    pub fn toggle_expanded(&mut self, relative_path: &str) {
        if !self.expanded.remove(relative_path) {
            self.expanded.insert(relative_path.to_string());
        }
    }

    /// Whether a directory row is currently expanded.
    pub fn is_expanded(&self, relative_path: &str) -> bool {
        self.expanded.contains(relative_path)
    }

    /// Rows to render in the collapsible folder tree, in DFS pre-order
    /// (parents immediately before their children, siblings by name).
    ///
    /// A row is visible when ① it survives the `hide_identical` filter and
    /// ② every ancestor directory present in `rows` is expanded; ancestors
    /// missing from `rows` are transparent (rows stream in children-first,
    /// so parents briefly lag behind their children). Directory rows
    /// aggregate their whole subtree, so an identical directory can never
    /// hide a non-identical descendant — the filter never orphans a row.
    pub fn visible_rows(&self) -> Vec<FolderDisplayRow> {
        let by_path: HashMap<&str, &AlignedDirRow> = self
            .rows
            .iter()
            .map(|row| (row.relative_path.as_str(), row))
            .collect();
        let mut parents: HashSet<&str> = HashSet::new();
        for row in &self.rows {
            parents.insert(parent_of(&row.relative_path));
        }
        let mut items: Vec<&AlignedDirRow> = self.rows.iter().collect();
        items.sort_by(|a, b| a.relative_path.split('/').cmp(b.relative_path.split('/')));
        let mut out = Vec::new();
        for row in items {
            if self.hide_identical && row.status == compare_core::DirRowStatus::Identical {
                continue;
            }
            if !self.search.is_empty()
                && !row
                    .relative_path
                    .to_ascii_lowercase()
                    .contains(&self.search.to_ascii_lowercase())
            {
                continue;
            }
            let (visible, depth) = tree_visibility(&row.relative_path, &by_path, &self.expanded);
            if !visible {
                continue;
            }
            out.push(FolderDisplayRow {
                row: row.clone(),
                depth,
                is_dir: is_dir_row(row),
                has_children: parents.contains(row.relative_path.as_str()),
                expanded: self.expanded.contains(row.relative_path.as_str()),
            });
        }
        out
    }
}

/// One rendered entry of the collapsible folder tree.
pub struct FolderDisplayRow {
    /// The aligned row pair (both sides, `None` = missing side).
    pub row: AlignedDirRow,
    /// Number of ancestor directories rendered above this row.
    pub depth: usize,
    /// Either side is a directory: clicking the row toggles expansion and
    /// double-click never opens a file tab.
    pub is_dir: bool,
    /// Descendant rows exist (`dir_diff` never descends into one-sided
    /// directories, so one-sided rows are childless leaves).
    pub has_children: bool,
    /// Whether the directory is currently expanded (dirs only).
    pub expanded: bool,
}

/// Parent path of a `/`-separated relative path (root children → `""`).
fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// Whether the row is a directory on either side (⇒ tree node).
fn is_dir_row(row: &AlignedDirRow) -> bool {
    let is_dir = |entry: Option<&compare_vfs::FileEntry>| matches!(entry, Some(e) if e.kind == compare_vfs::EntryKind::Directory);
    is_dir(row.left.as_ref()) || is_dir(row.right.as_ref())
}

/// `(visible, depth)` of one row: ancestors present in `by_path` must be
/// expanded; missing ones are transparent. Depth counts present ancestors.
fn tree_visibility(
    path: &str,
    by_path: &HashMap<&str, &AlignedDirRow>,
    expanded: &HashSet<String>,
) -> (bool, usize) {
    let mut depth = 0usize;
    let mut ancestor = parent_of(path);
    while !ancestor.is_empty() {
        if by_path.contains_key(ancestor) {
            if !expanded.contains(ancestor) {
                return (false, depth);
            }
            depth += 1;
        }
        ancestor = parent_of(ancestor);
    }
    (true, depth)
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

    /// Converts the focused folder-comparison tab into a file-comparison tab
    /// for the given pair, keeping the same tab id (no new tab created).
    /// Returns `false` when the tab is not a folder tab or not found.
    pub fn convert_folder_tab_to_file(
        &mut self,
        tab_id: &str,
        pair: FilePair,
        left: SideFs,
        right: SideFs,
        rules: CompareRules,
    ) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) else {
            return false;
        };
        let matches_folder = matches!(&tab.content, TabContent::Folder(_));
        if !matches_folder {
            return false;
        }
        let title = format!(
            "{} ↔ {}",
            file_name_of(&pair.left_path),
            file_name_of(&pair.right_path)
        );
        tab.title = title;
        tab.content = TabContent::File(FileTabState::new(
            pair,
            left,
            right,
            Some(tab_id.to_string()),
            rules,
        ));
        self.active = Some(tab_id.to_string());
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

    use compare_core::DirRowStatus;

    fn dir_entry(name: &str) -> compare_vfs::FileEntry {
        compare_vfs::FileEntry {
            name: name.to_string(),
            uri: format!("dir://{name}"),
            kind: compare_vfs::EntryKind::Directory,
            size: 0,
            modified: None,
        }
    }

    fn file_entry(name: &str, size: u64) -> compare_vfs::FileEntry {
        compare_vfs::FileEntry {
            name: name.to_string(),
            uri: format!("file://{name}"),
            kind: compare_vfs::EntryKind::File,
            size,
            modified: None,
        }
    }

    fn aligned_row(
        rel: &str,
        left: Option<compare_vfs::FileEntry>,
        right: Option<compare_vfs::FileEntry>,
        status: DirRowStatus,
    ) -> AlignedDirRow {
        AlignedDirRow {
            relative_path: rel.to_string(),
            left,
            right,
            status,
        }
    }

    fn folder_with_rows(rows: Vec<AlignedDirRow>) -> FolderTabState {
        let (l, r) = local_pair();
        let mut folder = FolderTabState::new(l, r, CompareRules::default(), true);
        folder.rows = rows;
        folder
    }

    fn visible_paths(folder: &FolderTabState) -> Vec<String> {
        folder
            .visible_rows()
            .iter()
            .map(|item| item.row.relative_path.clone())
            .collect()
    }

    #[test]
    fn tree_starts_collapsed_and_toggle_reveals_children() {
        let mut folder = folder_with_rows(vec![
            aligned_row(
                "a/b.txt",
                Some(file_entry("b.txt", 3)),
                Some(file_entry("b.txt", 4)),
                DirRowStatus::Modified,
            ),
            aligned_row(
                "a",
                Some(dir_entry("a")),
                Some(dir_entry("a")),
                DirRowStatus::Modified,
            ),
            aligned_row(
                "z.txt",
                Some(file_entry("z.txt", 1)),
                Some(file_entry("z.txt", 1)),
                DirRowStatus::Identical,
            ),
        ]);
        let visible = folder.visible_rows();
        assert_eq!(visible.len(), 2, "collapsed 'a' hides its children");
        assert_eq!(visible[0].row.relative_path, "a");
        assert!(visible[0].is_dir);
        assert!(visible[0].has_children);
        assert!(!visible[0].expanded);
        assert_eq!(visible[0].depth, 0);
        assert_eq!(visible[1].row.relative_path, "z.txt");

        folder.toggle_expanded("a");
        let visible = folder.visible_rows();
        let paths: Vec<&str> = visible
            .iter()
            .map(|d| d.row.relative_path.as_str())
            .collect();
        assert_eq!(paths, ["a", "a/b.txt", "z.txt"]);
        assert!(visible[0].expanded);
        assert!(!visible[1].is_dir);
        assert_eq!(visible[1].depth, 1, "child renders one level deeper");

        folder.toggle_expanded("a");
        assert_eq!(folder.visible_rows().len(), 2, "toggling again collapses");
    }

    #[test]
    fn tree_orders_parents_before_children_with_sorted_siblings() {
        let mut folder = folder_with_rows(vec![
            aligned_row(
                "a/z.txt",
                Some(file_entry("z.txt", 1)),
                Some(file_entry("z.txt", 1)),
                DirRowStatus::Identical,
            ),
            aligned_row(
                "a/b/x.txt",
                Some(file_entry("x.txt", 1)),
                Some(file_entry("x.txt", 1)),
                DirRowStatus::Identical,
            ),
            aligned_row(
                "a/b",
                Some(dir_entry("b")),
                Some(dir_entry("b")),
                DirRowStatus::Identical,
            ),
            aligned_row(
                "a",
                Some(dir_entry("a")),
                Some(dir_entry("a")),
                DirRowStatus::Modified,
            ),
            aligned_row(
                "b.txt",
                Some(file_entry("b.txt", 1)),
                Some(file_entry("b.txt", 1)),
                DirRowStatus::Identical,
            ),
        ]);
        folder.toggle_expanded("a");
        folder.toggle_expanded("a/b");
        assert_eq!(
            visible_paths(&folder),
            ["a", "a/b", "a/b/x.txt", "a/z.txt", "b.txt"],
            "DFS pre-order: parents immediately before children, siblings by name"
        );
        let visible = folder.visible_rows();
        assert_eq!(visible[2].depth, 2, "a/b/x.txt");
        assert_eq!(visible[3].depth, 1, "a/z.txt");
        assert_eq!(visible[4].depth, 0, "b.txt");
    }

    #[test]
    fn hide_identical_hides_identical_subtrees() {
        let mut folder = folder_with_rows(vec![
            aligned_row(
                "same/keep.txt",
                Some(file_entry("keep.txt", 1)),
                Some(file_entry("keep.txt", 1)),
                DirRowStatus::Identical,
            ),
            aligned_row(
                "same",
                Some(dir_entry("same")),
                Some(dir_entry("same")),
                DirRowStatus::Identical,
            ),
            aligned_row(
                "diff/same.txt",
                Some(file_entry("same.txt", 1)),
                Some(file_entry("same.txt", 1)),
                DirRowStatus::Identical,
            ),
            aligned_row(
                "diff/hot.txt",
                Some(file_entry("hot.txt", 1)),
                Some(file_entry("hot.txt", 2)),
                DirRowStatus::Modified,
            ),
            aligned_row(
                "diff",
                Some(dir_entry("diff")),
                Some(dir_entry("diff")),
                DirRowStatus::Modified,
            ),
        ]);
        folder.hide_identical = true;
        assert_eq!(
            visible_paths(&folder),
            ["diff"],
            "identical dirs vanish with their identical children"
        );
        folder.toggle_expanded("diff");
        assert_eq!(visible_paths(&folder), ["diff", "diff/hot.txt"]);
    }

    #[test]
    fn upsert_row_replaces_in_place_and_appends_new() {
        let mut folder = folder_with_rows(vec![aligned_row(
            "a.txt",
            Some(file_entry("a.txt", 1)),
            Some(file_entry("a.txt", 1)),
            DirRowStatus::Modified,
        )]);
        folder.upsert_row(aligned_row(
            "a.txt",
            Some(file_entry("a.txt", 1)),
            Some(file_entry("a.txt", 1)),
            DirRowStatus::Identical,
        ));
        assert_eq!(folder.rows.len(), 1, "same path must replace, not append");
        assert_eq!(folder.rows[0].status, DirRowStatus::Identical);

        folder.upsert_row(aligned_row(
            "b.txt",
            Some(file_entry("b.txt", 2)),
            None,
            DirRowStatus::LeftOnly,
        ));
        assert_eq!(folder.rows.len(), 2, "new path appends");
        assert_eq!(folder.rows[1].relative_path, "b.txt");
    }

    #[test]
    fn listing_pass_chains_into_verify_then_finishes() {
        let mut folder = folder_with_rows(vec![]);
        folder.status = RunStatus::Running;
        folder.phase = FolderPhase::Listing;
        assert!(
            folder.on_pass_finished(None),
            "listing + content compare must chain into the verify pass"
        );
        assert_eq!(folder.phase, FolderPhase::Verifying);
        assert_eq!(folder.status, RunStatus::Running);
        assert!(
            !folder.on_pass_finished(None),
            "verify pass finish is final"
        );
        assert_eq!(folder.status, RunStatus::Done);
        assert_eq!(folder.phase, FolderPhase::Idle);
    }

    #[test]
    fn metadata_only_listing_pass_is_final() {
        let mut folder = folder_with_rows(vec![]);
        folder.compare_content = false;
        folder.phase = FolderPhase::Listing;
        assert!(!folder.on_pass_finished(None));
        assert_eq!(folder.status, RunStatus::Done);
        assert_eq!(folder.phase, FolderPhase::Idle);
    }

    #[test]
    fn failed_pass_never_chains_and_keeps_message() {
        let mut folder = folder_with_rows(vec![]);
        folder.phase = FolderPhase::Listing;
        assert!(!folder.on_pass_finished(Some("boom")));
        assert_eq!(folder.status, RunStatus::Failed);
        assert_eq!(folder.error.as_deref(), Some("boom"));
        assert_eq!(folder.phase, FolderPhase::Idle);
    }

    #[test]
    fn one_sided_directories_are_childless_leaves() {
        let folder = folder_with_rows(vec![aligned_row(
            "only-left",
            Some(dir_entry("only-left")),
            None,
            DirRowStatus::LeftOnly,
        )]);
        let visible = folder.visible_rows();
        assert_eq!(visible.len(), 1);
        assert!(visible[0].is_dir);
        assert!(
            !visible[0].has_children,
            "dir_diff never descends into one-sided dirs"
        );
        assert_eq!(visible[0].depth, 0);
    }
}
