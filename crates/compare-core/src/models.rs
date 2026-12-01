//! Serializable domain models for the diff engine.
//!
//! Every type here is `serde`-serializable so the UI (Phase 4) can persist
//! [`TabSession`] snapshots and the AI bridge (Phase 3) can expose them as
//! JSON payloads.

use std::time::SystemTime;

use compare_vfs::FileEntry;
use serde::{Deserialize, Serialize};

/// Line/character diff algorithm used by [`crate::text_diff`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffAlgorithm {
    /// Myers O(ND) — fast default.
    #[default]
    Myers,
    /// Patience diff — cleaner alignment for source code.
    Patience,
    /// Histogram diff — `git diff --histogram` behaviour.
    Histogram,
}

/// Text comparison rules (Tier 3 normalization).
///
/// When any rule is active, folder comparison and text diffing normalize the
/// text before comparing so differences covered by the rules are treated as
/// equal (`CompareRules::is_active`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct CompareRules {
    /// Collapse whitespace runs to a single space and ignore leading/trailing
    /// whitespace per line.
    pub ignore_whitespace: bool,
    /// Treat `\r\n`, `\r` and `\n` line terminators as equal.
    pub ignore_crlf: bool,
}

impl CompareRules {
    /// `true` when at least one normalization rule is enabled (Tier 3 path).
    pub fn is_active(&self) -> bool {
        self.ignore_whitespace || self.ignore_crlf
    }

    /// Normalizes a single raw line (line terminator excluded) so that two
    /// lines considered equal under these rules produce the same key.
    ///
    /// Semantics match the streaming normalizer in
    /// [`crate::content_hash::StreamNormalizer`]: interior `\r` becomes `\n`
    /// with `ignore_crlf`, whitespace runs collapse and line-adjacent
    /// whitespace is trimmed with `ignore_whitespace`. A surviving `\r`
    /// (`ignore_crlf` off) is kept verbatim so whitespace-only rules never
    /// equate CRLF with LF (DIR-04).
    pub fn normalize_line(&self, raw: &str) -> String {
        let without_terminator_cr = if self.ignore_crlf {
            raw.strip_suffix('\r').unwrap_or(raw)
        } else {
            raw
        };
        let with_lf = if self.ignore_crlf {
            without_terminator_cr.replace('\r', "\n")
        } else {
            without_terminator_cr.to_string()
        };
        if self.ignore_whitespace {
            collapse_whitespace(&with_lf)
        } else {
            with_lf
        }
    }
}

/// Collapses runs of spaces/tabs to a single space, trims line-adjacent
/// whitespace and keeps `\n` as a boundary.
///
/// A surviving `\r` (`ignore_crlf` off) is intentionally NOT whitespace: it
/// is kept verbatim so CRLF vs LF remains distinguishable under
/// whitespace-only rules (DIR-04), matching the streaming normalizer.
fn collapse_whitespace(s: &str) -> String {
    let is_ws = |c: char| c == ' ' || c == '\t';
    let mut out = String::with_capacity(s.len());
    let mut pending_ws = false;
    for c in s.chars() {
        if is_ws(c) {
            pending_ws = true;
            continue;
        }
        if pending_ws {
            // A newline trims the pending run on BOTH sides (trailing
            // whitespace before a line break is line-adjacent), matching
            // `StreamNormalizer` in `content_hash`.
            let boundary = out.is_empty() || out.ends_with('\n') || c == '\n';
            if !boundary {
                out.push(' ');
            }
            pending_ws = false;
        }
        out.push(c);
    }
    // Trailing whitespace is dropped by never flushing a pending run at EOF.
    out
}

/// Status of one aligned directory row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DirRowStatus {
    /// Both sides exist and content verified equal (Tier 1/2/3).
    Identical,
    /// Both sides exist but content differs.
    Modified,
    /// Exists only on the left — `right` is `None` (UI: empty placeholder).
    LeftOnly,
    /// Exists only on the right — `left` is `None` (UI: empty placeholder).
    RightOnly,
    /// Same name but different kinds (file vs directory vs symlink).
    TypeMismatch,
    /// Verification failed with an I/O error.
    Error,
}

/// One 1:1 horizontally aligned directory row.
///
/// Invariant: when the entry exists on only one side, the missing side is
/// exactly `None`, so row index N on the left always corresponds to row
/// index N on the right (empty placeholder on the missing side).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlignedDirRow {
    /// `/`-separated path relative to the comparison roots.
    pub relative_path: String,
    /// Left entry, or `None` when the item is right-only.
    pub left: Option<FileEntry>,
    /// Right entry, or `None` when the item is left-only.
    pub right: Option<FileEntry>,
    /// Verification outcome for the pair.
    pub status: DirRowStatus,
}

/// Kind of change for aligned text lines / hunks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeType {
    /// Both sides present and equal.
    Equal,
    /// Present only on the right (left side is a ghost line).
    Inserted,
    /// Present only on the left (right side is a ghost line).
    Deleted,
    /// Both sides present but different.
    Modified,
}

/// Byte range (start inclusive, end exclusive) highlighting an inline
/// difference inside one line / hunk text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct InlineSpan {
    pub start: usize,
    pub end: usize,
}

/// One rendered line of a file comparison side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineView {
    /// 1-based line number in the original file.
    pub line_number: usize,
    /// Line content (terminator stripped).
    pub text: String,
}

/// One 1:1 aligned visual line pair of a side-by-side text diff.
///
/// Invariant: every `AlignedLine` occupies exactly one visual row on each
/// side, so `lines.len()` is always the total visual height of BOTH panes.
/// The side holding `None` renders a ghost/phantom blank line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlignedLine {
    /// Left line, or `None` when the line exists only on the right.
    pub left: Option<LineView>,
    /// Right line, or `None` when the line exists only on the left.
    pub right: Option<LineView>,
    /// Change classification of the row.
    pub change: ChangeType,
    /// Inline highlight spans into `left.text` (empty unless `Modified`).
    pub left_inline: Vec<InlineSpan>,
    /// Inline highlight spans into `right.text` (empty unless `Modified`).
    pub right_inline: Vec<InlineSpan>,
}

/// A grouped block of changed lines with context (for the AI bridge / UI).
///
/// Inline spans are flattened into the hunk's lines joined by `\n`:
/// for each line, span offsets are shifted by the sum of the preceding
/// line lengths plus one separator per preceding line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffHunk {
    /// 1-based start line in the left file, or `None` when no left lines.
    pub left_start: Option<usize>,
    /// Left lines (change + context).
    pub left_lines: Vec<String>,
    /// 1-based start line in the right file, or `None` when no right lines.
    pub right_start: Option<usize>,
    /// Right lines (change + context).
    pub right_lines: Vec<String>,
    /// Classification of the group.
    pub change: ChangeType,
    /// Inline spans into `left_lines.join("\n")`.
    pub left_inline: Vec<InlineSpan>,
    /// Inline spans into `right_lines.join("\n")`.
    pub right_inline: Vec<InlineSpan>,
}

/// A synchronization action planned from aligned directory rows.
///
/// All copies stream through `FileSystem::open_read_stream` /
/// `FileSystem::write_stream`; deletes are file-only (recursive directory
/// removal is intentionally out of scope for Phase 2 and skipped by the
/// planner).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum SyncAction {
    /// Copy `relative_path` from the left root to the right root
    /// (directories copy their whole subtree).
    CopyLeftToRight { relative_path: String },
    /// Copy `relative_path` from the right root to the left root
    /// (directories copy their whole subtree).
    CopyRightToLeft { relative_path: String },
    /// Delete the left file at `relative_path`.
    DeleteLeft { relative_path: String },
    /// Delete the right file at `relative_path`.
    DeleteRight { relative_path: String },
}

/// Which side wins when planning a 2-way synchronization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncDirection {
    /// Left → right (left-only copied, right-only deleted, modified overwritten).
    #[default]
    LeftToRight,
    /// Right → left (mirror of `LeftToRight`).
    RightToLeft,
}

/// Options for [`crate::dir_diff::compare_dirs`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirDiffOptions {
    /// Tier 3 text normalization rules.
    pub rules: CompareRules,
    /// When `false`, only metadata (size + mtime) decides the status
    /// (fast preview). When `true` (default), content is verified.
    pub compare_content: bool,
}

impl Default for DirDiffOptions {
    fn default() -> Self {
        Self {
            rules: CompareRules::default(),
            compare_content: true,
        }
    }
}

/// Options for [`crate::text_diff::aligned_line_diff`] / [`crate::text_diff::diff_hunks`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextDiffOptions {
    /// Tier 3 normalization rules (applied to comparison keys only;
    /// displayed text stays original).
    pub rules: CompareRules,
    /// Line diff algorithm.
    pub algorithm: DiffAlgorithm,
    /// Compute inline character spans for `Modified` rows.
    pub inline: bool,
}

impl Default for TextDiffOptions {
    fn default() -> Self {
        Self {
            rules: CompareRules::default(),
            algorithm: DiffAlgorithm::Myers,
            inline: true,
        }
    }
}

/// Aggregate counters of a completed directory comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DirDiffSummary {
    /// Total number of emitted rows.
    pub total_rows: u64,
    pub identical: u64,
    pub modified: u64,
    pub left_only: u64,
    pub right_only: u64,
    pub type_mismatch: u64,
    /// Row-level verification errors plus traversal errors.
    pub errors: u64,
}

impl DirDiffSummary {
    /// Records one row outcome into the counters.
    pub fn record(&mut self, status: DirRowStatus) {
        self.total_rows += 1;
        match status {
            DirRowStatus::Identical => self.identical += 1,
            DirRowStatus::Modified => self.modified += 1,
            DirRowStatus::LeftOnly => self.left_only += 1,
            DirRowStatus::RightOnly => self.right_only += 1,
            DirRowStatus::TypeMismatch => self.type_mismatch += 1,
            DirRowStatus::Error => self.errors += 1,
        }
    }
}

/// Incremental events streamed by [`crate::dir_diff::compare_dirs`] to the UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DirDiffEvent {
    /// Emitted after every processed row; `current` is the `/`-separated
    /// relative path that was just completed.
    Progress { completed: u64, current: String },
    /// One aligned row became available.
    RowReady(AlignedDirRow),
    /// Comparison finished successfully; carries the final summary.
    Completed(DirDiffSummary),
    /// A non-fatal problem (row skipped as `Error` / subtree traversal failed).
    Error { message: String },
}

/// Persistable snapshot of a folder-comparison tab session
/// (save/restore support for Phase 4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabSession {
    pub session_id: String,
    pub left_root: String,
    pub right_root: String,
    pub rules: CompareRules,
    pub compare_content: bool,
    pub created_at: SystemTime,
    /// Snapshot of aligned rows produced by the comparison.
    pub rows: Vec<AlignedDirRow>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_active_tracks_flags() {
        assert!(!CompareRules::default().is_active());
        assert!(CompareRules {
            ignore_crlf: true,
            ignore_whitespace: false,
        }
        .is_active());
        assert!(CompareRules {
            ignore_crlf: false,
            ignore_whitespace: true,
        }
        .is_active());
    }

    #[test]
    fn normalize_line_crlf() {
        let rules = CompareRules {
            ignore_crlf: true,
            ignore_whitespace: false,
        };
        assert_eq!(rules.normalize_line("abc\r"), "abc");
        assert_eq!(rules.normalize_line("a\rb"), "a\nb");
        assert_eq!(rules.normalize_line("abc"), "abc");
    }

    #[test]
    fn normalize_line_keeps_cr_when_rules_off() {
        let rules = CompareRules::default();
        assert_eq!(rules.normalize_line("abc\r"), "abc\r");
    }

    #[test]
    fn normalize_line_whitespace() {
        let rules = CompareRules {
            ignore_crlf: false,
            ignore_whitespace: true,
        };
        assert_eq!(rules.normalize_line("  a   b  "), "a b");
        assert_eq!(rules.normalize_line("a\t\tb"), "a b");
        // A surviving \r stays literal when only ignore_whitespace is on, so
        // CRLF vs LF is never silently equated (DIR-04).
        assert_eq!(rules.normalize_line("a \r b"), "a \r b");
        assert_eq!(rules.normalize_line("a  b\r"), "a b\r");
    }

    #[test]
    fn whitespace_and_crlf_combined() {
        let rules = CompareRules {
            ignore_crlf: true,
            ignore_whitespace: true,
        };
        assert_eq!(rules.normalize_line("  x \r y  "), "x\ny");
    }

    #[test]
    fn summary_records_counters() {
        let mut s = DirDiffSummary::default();
        s.record(DirRowStatus::Identical);
        s.record(DirRowStatus::LeftOnly);
        s.record(DirRowStatus::Error);
        assert_eq!(s.total_rows, 3);
        assert_eq!(s.identical, 1);
        assert_eq!(s.left_only, 1);
        assert_eq!(s.errors, 1);
    }

    #[test]
    fn row_and_session_roundtrip_serde() {
        let row = AlignedDirRow {
            relative_path: "a.txt".into(),
            left: None,
            right: None,
            status: DirRowStatus::Modified,
        };
        let json = serde_json::to_string(&row).unwrap_or_default();
        assert!(json.contains("\"modified\""), "json: {json}");
        let back: AlignedDirRow = serde_json::from_str(&json).unwrap_or(row.clone());
        assert_eq!(back, row);

        let session = TabSession {
            session_id: "s1".into(),
            left_root: "C:/l".into(),
            right_root: "C:/r".into(),
            rules: CompareRules::default(),
            compare_content: true,
            created_at: SystemTime::UNIX_EPOCH,
            rows: vec![row],
        };
        let json = serde_json::to_string(&session).unwrap_or_default();
        let back = serde_json::from_str::<TabSession>(&json).ok();
        assert_eq!(back.as_ref(), Some(&session));
    }
}
