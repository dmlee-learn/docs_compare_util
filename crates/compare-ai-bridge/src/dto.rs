//! JSON response payloads.
//!
//! Field names are `snake_case` and stable — these DTOs are the public
//! contract for external AI consumers (agents.md §4.C.2), so renaming a
//! field is a breaking change.

use compare_core::{AlignedDirRow, DiffHunk, DirDiffSummary};
use serde::Serialize;

use crate::{TabKind, TabSnapshot};

/// `GET /health` response.
#[derive(Debug, Serialize)]
pub struct HealthResponse {
    pub status: &'static str,
    pub service: &'static str,
    pub version: &'static str,
}

/// One row of `GET /tabs` (summary only — diff payloads live in the
/// session endpoints).
#[derive(Debug, Serialize)]
pub struct TabSummaryDto {
    pub id: String,
    pub kind: TabKind,
    pub left_uri: String,
    pub right_uri: String,
    pub identical: u64,
    pub modified: u64,
    pub left_only: u64,
    pub right_only: u64,
    pub type_mismatch: u64,
    pub errors: u64,
    pub total_rows: u64,
    pub has_dir_rows: bool,
    pub has_file_hunks: bool,
}

impl TabSummaryDto {
    pub fn from_snapshot(tab: &TabSnapshot) -> Self {
        let s = tab.summary();
        Self {
            id: tab.id().clone(),
            kind: tab.kind(),
            left_uri: tab.left_uri().to_string(),
            right_uri: tab.right_uri().to_string(),
            identical: s.identical,
            modified: s.modified,
            left_only: s.left_only,
            right_only: s.right_only,
            type_mismatch: s.type_mismatch,
            errors: s.errors,
            total_rows: s.total_rows,
            has_dir_rows: tab.dir_rows().is_some(),
            has_file_hunks: tab.file_hunks().is_some(),
        }
    }
}

/// `GET /tabs` response.
#[derive(Debug, Serialize)]
pub struct TabsResponse {
    pub active_tab_id: Option<String>,
    pub tabs: Vec<TabSummaryDto>,
}

/// `GET /session/active` response.
#[derive(Debug, Serialize)]
pub struct ActiveSessionResponse {
    pub tab_id: String,
    pub kind: TabKind,
    pub left_uri: String,
    pub right_uri: String,
    pub summary: DirDiffSummary,
}

/// `GET /session/dir-tree` response.
#[derive(Debug, Serialize)]
pub struct DirTreeResponse {
    pub tab_id: String,
    /// Filter actually applied (`all` / `identical` / `missing` / `differing`).
    pub filter: String,
    pub page: u64,
    pub page_size: u64,
    pub total_matches: u64,
    pub rows: Vec<AlignedDirRow>,
}

/// `GET /session/file-diff` response.
#[derive(Debug, Serialize)]
pub struct FileDiffResponse {
    pub tab_id: String,
    pub page: u64,
    pub page_size: u64,
    pub total_hunks: usize,
    pub hunks: Vec<DiffHunk>,
}

/// Error body for non-2xx responses (`{"error": code, "message": ...}`).
#[derive(Debug, Serialize, serde::Deserialize)]
pub struct ErrorResponse {
    pub error: String,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_response_serializes_snake_case() {
        let body = serde_json::to_string(&HealthResponse {
            status: "ok",
            service: "compare-ai-bridge",
            version: "0.1.0",
        })
        .unwrap();
        assert!(body.contains("\"service\":\"compare-ai-bridge\""));
    }

    #[test]
    fn tab_summary_flattens_summary_counters() {
        let snap = TabSnapshot::new(
            "t1",
            TabKind::File,
            "ftps://u:pw@h/srv",
            "file:///R",
            DirDiffSummary {
                total_rows: 4,
                identical: 1,
                modified: 2,
                left_only: 1,
                right_only: 0,
                type_mismatch: 0,
                errors: 0,
            },
            None,
            None,
        );
        let dto = TabSummaryDto::from_snapshot(&snap);
        let json = serde_json::to_string(&dto).unwrap();
        assert!(json.contains("\"left_uri\":\"ftps://u:***@h/srv\""));
        assert!(json.contains("\"total_rows\":4"));
        assert!(json.contains("\"has_file_hunks\":false"));
    }
}
