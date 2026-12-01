//! # compare-ai-bridge
//!
//! AI Context Bridge for RustCompare (Phase 3).
//!
//! Exposes the active GUI comparison state ([`WorkspaceState`]) over a
//! localhost-only HTTP JSON API ([`server`]) so external AI assistants can
//! inspect open tabs and their diff data (agents.md §4.C).
//!
//! ## Security guarantees
//!
//! * Binds strictly to `127.0.0.1` — [`server::spawn`] accepts a port only,
//!   there is no API to bind anywhere else.
//! * Every [`TabSnapshot`] URI is stored redacted: construction and
//!   deserialization both route through [`compare_vfs::redact_uri`], so raw
//!   credentials can never exist inside bridge state or response payloads.

pub mod dto;
pub mod server;

use compare_core::{AlignedDirRow, DiffHunk, DirDiffSummary};
use compare_vfs::redact_uri;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::RwLock;

/// Stable identifier of a comparison tab.
pub type TabId = String;

/// Kind of a comparison tab (mirrors the two tab types of the GUI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabKind {
    /// Folder (directory) comparison tab.
    Folder,
    /// Side-by-side file comparison tab.
    File,
}

/// Immutable snapshot of one open comparison tab.
///
/// Both URI fields are private and always stored redacted. The only entry
/// points are [`TabSnapshot::new`] and [`Deserialize`] (which re-redacts via
/// [`compare_vfs::redact_uri`]), so raw credentials cannot be held in state.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TabSnapshot {
    id: TabId,
    kind: TabKind,
    left_uri: String,
    right_uri: String,
    summary: DirDiffSummary,
    dir_rows: Option<Vec<AlignedDirRow>>,
    file_hunks: Option<Vec<DiffHunk>>,
}

impl TabSnapshot {
    /// Creates a snapshot, redacting both URIs.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: impl Into<TabId>,
        kind: TabKind,
        left_uri: impl Into<String>,
        right_uri: impl Into<String>,
        summary: DirDiffSummary,
        dir_rows: Option<Vec<AlignedDirRow>>,
        file_hunks: Option<Vec<DiffHunk>>,
    ) -> Self {
        Self {
            id: id.into(),
            kind,
            left_uri: redact_uri(&left_uri.into()),
            right_uri: redact_uri(&right_uri.into()),
            summary,
            dir_rows,
            file_hunks,
        }
    }

    pub fn id(&self) -> &TabId {
        &self.id
    }

    pub fn kind(&self) -> TabKind {
        self.kind
    }

    pub fn left_uri(&self) -> &str {
        &self.left_uri
    }

    pub fn right_uri(&self) -> &str {
        &self.right_uri
    }

    pub fn summary(&self) -> &DirDiffSummary {
        &self.summary
    }

    /// Folder-tab rows, or `None` when this is not a folder tab.
    pub fn dir_rows(&self) -> Option<&[AlignedDirRow]> {
        self.dir_rows.as_deref()
    }

    /// File-tab hunks, or `None` when this is not a file tab.
    pub fn file_hunks(&self) -> Option<&[DiffHunk]> {
        self.file_hunks.as_deref()
    }
}

impl<'de> Deserialize<'de> for TabSnapshot {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            id: TabId,
            kind: TabKind,
            left_uri: String,
            right_uri: String,
            summary: DirDiffSummary,
            dir_rows: Option<Vec<AlignedDirRow>>,
            file_hunks: Option<Vec<DiffHunk>>,
        }
        let raw = Raw::deserialize(deserializer)?;
        Ok(Self::new(
            raw.id,
            raw.kind,
            raw.left_uri,
            raw.right_uri,
            raw.summary,
            raw.dir_rows,
            raw.file_hunks,
        ))
    }
}

/// All open comparison tabs plus the currently focused one.
///
/// The GUI (Phase 4) owns writes; the bridge server only reads. The helpers
/// mirror Beyond Compare tab behaviour: opening a tab focuses it, closing
/// the focused tab clears the focus.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceState {
    /// Open tabs in creation order.
    pub tabs: Vec<TabSnapshot>,
    /// Focused tab, if any.
    pub active_tab_id: Option<TabId>,
}

impl WorkspaceState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends `snapshot` and makes it the active tab.
    pub fn open_tab(&mut self, snapshot: TabSnapshot) {
        self.active_tab_id = Some(snapshot.id.clone());
        self.tabs.push(snapshot);
    }

    /// Removes the tab with `id`. Returns `true` when a tab was removed;
    /// clears the active id when the closed tab was focused.
    pub fn close_tab(&mut self, id: &str) -> bool {
        let existed = self.tabs.iter().any(|t| t.id() == id);
        self.tabs.retain(|t| t.id() != id);
        if existed && self.active_tab_id.as_deref() == Some(id) {
            self.active_tab_id = None;
        }
        existed
    }

    /// Focuses the tab with `id`; returns `false` when no such tab exists.
    pub fn activate(&mut self, id: &str) -> bool {
        if self.tabs.iter().any(|t| t.id() == id) {
            self.active_tab_id = Some(id.to_string());
            true
        } else {
            false
        }
    }

    /// The focused tab snapshot, when one exists.
    pub fn active_tab(&self) -> Option<&TabSnapshot> {
        let id = self.active_tab_id.as_deref()?;
        self.tabs.iter().find(|t| t.id() == id)
    }
}

/// Handle shared between the GUI writer and the bridge server reader.
pub type SharedState = Arc<RwLock<WorkspaceState>>;

/// Creates a fresh empty [`SharedState`].
pub fn shared_state() -> SharedState {
    Arc::new(RwLock::new(WorkspaceState::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use compare_core::{ChangeType, DirRowStatus};
    use compare_vfs::{EntryKind, FileEntry};

    fn file_entry(name: &str, uri: &str) -> FileEntry {
        FileEntry {
            name: name.to_string(),
            uri: uri.to_string(),
            kind: EntryKind::File,
            size: 12,
            modified: None,
        }
    }

    fn sample_row() -> AlignedDirRow {
        AlignedDirRow {
            relative_path: "a.txt".to_string(),
            left: Some(file_entry("a.txt", "file:///L/a.txt")),
            right: None,
            status: DirRowStatus::LeftOnly,
        }
    }

    fn sample_hunk() -> DiffHunk {
        DiffHunk {
            left_start: Some(1),
            left_lines: vec!["old".to_string()],
            right_start: Some(1),
            right_lines: vec!["new".to_string()],
            change: ChangeType::Modified,
            left_inline: vec![],
            right_inline: vec![],
        }
    }

    #[test]
    fn snapshot_constructor_redacts_both_uris() {
        let snap = TabSnapshot::new(
            "t1",
            TabKind::Folder,
            "ftps://alice:s3cret@h:21/srv",
            "file:///C:/data",
            DirDiffSummary::default(),
            None,
            None,
        );
        assert_eq!(snap.left_uri(), "ftps://alice:***@h:21/srv");
        assert_eq!(snap.right_uri(), "file:///C:/data");
    }

    #[test]
    fn snapshot_deserialize_reredacts_credentials() {
        let json = r#"{"id":"t1","kind":"folder","left_uri":"ftps://u:pw@h/p","right_uri":"file:///C:/d","summary":{"total_rows":0,"identical":0,"modified":0,"left_only":0,"right_only":0,"type_mismatch":0,"errors":0},"dir_rows":null,"file_hunks":null}"#;
        let snap: TabSnapshot = serde_json::from_str(json).unwrap();
        assert_eq!(snap.left_uri(), "ftps://u:***@h/p");
        assert_eq!(snap.right_uri(), "file:///C:/d");
    }

    #[test]
    fn workspace_open_focus_close_and_activate() {
        let mut ws = WorkspaceState::new();
        ws.open_tab(TabSnapshot::new(
            "t1",
            TabKind::Folder,
            "file:///L",
            "file:///R",
            DirDiffSummary::default(),
            None,
            None,
        ));
        ws.open_tab(TabSnapshot::new(
            "t2",
            TabKind::File,
            "file:///L/a",
            "file:///R/a",
            DirDiffSummary::default(),
            None,
            None,
        ));
        assert_eq!(ws.active_tab_id.as_deref(), Some("t2"));
        assert_eq!(ws.active_tab().map(|t| t.id().clone()), Some("t2".into()));
        assert!(ws.activate("t1"));
        assert_eq!(ws.active_tab().map(|t| t.id().clone()), Some("t1".into()));
        assert!(!ws.activate("missing"));
        assert!(ws.close_tab("t1"));
        assert!(!ws.close_tab("t1"));
        assert_eq!(ws.active_tab_id, None);
        assert_eq!(ws.tabs.len(), 1);
    }

    #[test]
    fn workspace_state_serde_roundtrip_preserves_rows_and_hunks() {
        let mut ws = WorkspaceState::new();
        ws.open_tab(TabSnapshot::new(
            "f1",
            TabKind::Folder,
            "ftps://u:p@h/srv",
            "file:///R",
            DirDiffSummary {
                total_rows: 1,
                identical: 0,
                modified: 0,
                left_only: 1,
                right_only: 0,
                type_mismatch: 0,
                errors: 0,
            },
            Some(vec![sample_row()]),
            None,
        ));
        ws.open_tab(TabSnapshot::new(
            "f2",
            TabKind::File,
            "file:///L/a",
            "file:///R/a",
            DirDiffSummary::default(),
            None,
            Some(vec![sample_hunk()]),
        ));
        let json = serde_json::to_string(&ws).unwrap();
        let back: WorkspaceState = serde_json::from_str(&json).unwrap();
        assert_eq!(back, ws);
        assert_eq!(back.tabs[0].dir_rows().map(|r| r.len()), Some(1));
        assert_eq!(back.tabs[1].file_hunks().map(|h| h.len()), Some(1));
    }
}
