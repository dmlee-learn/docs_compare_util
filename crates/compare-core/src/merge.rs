//! 2-way synchronization planning/application and 3-way text merge.
//!
//! Copies stream through `FileSystem::open_read_stream` /
//! `FileSystem::write_stream` (never whole-file buffers); directories are
//! copied recursively with `create_dir_all`. Deletes are file-only for now
//! (recursive directory removal needs a trait extension and is out of scope
//! for Phase 2 — the planner simply skips directory deletes).

use std::ops::Range;
use std::sync::Arc;

use compare_vfs::{EntryKind, FileSystem, STREAM_BUF_SIZE};
use similar::capture_diff_slices;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use crate::models::{AlignedDirRow, DirRowStatus, SyncAction, SyncDirection};
use crate::{join_path, CompareError, CompareResult};

/// Plans sync actions for the given rows in the given direction.
///
/// * `LeftToRight`: `LeftOnly` → copy, `RightOnly` → delete (file only),
///   `Modified` → overwrite right with left.
/// * `RightToLeft`: mirrored.
///
/// `Identical` rows produce no action; one-sided directories are copied as
/// whole subtrees, not deleted.
pub fn plan_sync(rows: &[AlignedDirRow], direction: SyncDirection) -> Vec<SyncAction> {
    let mut actions = Vec::new();
    for row in rows {
        let rel = row.relative_path.clone();
        match (direction, row.status) {
            (SyncDirection::LeftToRight, DirRowStatus::LeftOnly) => {
                actions.push(SyncAction::CopyLeftToRight { relative_path: rel });
            }
            (SyncDirection::LeftToRight, DirRowStatus::RightOnly) => {
                if is_file(&row.right) {
                    actions.push(SyncAction::DeleteRight { relative_path: rel });
                }
            }
            (SyncDirection::LeftToRight, DirRowStatus::Modified) => {
                actions.push(SyncAction::CopyLeftToRight { relative_path: rel });
            }
            (SyncDirection::RightToLeft, DirRowStatus::RightOnly) => {
                actions.push(SyncAction::CopyRightToLeft { relative_path: rel });
            }
            (SyncDirection::RightToLeft, DirRowStatus::LeftOnly) => {
                if is_file(&row.left) {
                    actions.push(SyncAction::DeleteLeft { relative_path: rel });
                }
            }
            (SyncDirection::RightToLeft, DirRowStatus::Modified) => {
                actions.push(SyncAction::CopyRightToLeft { relative_path: rel });
            }
            _ => {}
        }
    }
    actions
}

fn is_file(entry: &Option<compare_vfs::FileEntry>) -> bool {
    match entry {
        Some(entry) => entry.kind != EntryKind::Directory,
        None => true,
    }
}

/// Applies sync actions.
///
/// * Copies stream file content through the VFS (directories copy whole
///   subtrees, creating missing parents first).
/// * Deletes call `remove_file` (planner only generates file deletes).
///
/// Returns the number of successfully applied actions; stops at the first
/// failure (already-applied actions stay applied — the caller can re-compare
/// and re-plan).
pub async fn apply_sync(
    left: Arc<dyn FileSystem>,
    left_root: impl Into<String>,
    right: Arc<dyn FileSystem>,
    right_root: impl Into<String>,
    actions: &[SyncAction],
    cancel: &CancellationToken,
) -> CompareResult<usize> {
    let left_root = left_root.into();
    let right_root = right_root.into();
    let mut applied = 0usize;
    for action in actions {
        if cancel.is_cancelled() {
            return Err(CompareError::Cancelled);
        }
        match action {
            SyncAction::CopyLeftToRight { relative_path } => {
                copy_entry(
                    left.as_ref(),
                    &left_root,
                    right.as_ref(),
                    &right_root,
                    relative_path,
                    cancel,
                )
                .await?;
                applied += 1;
            }
            SyncAction::CopyRightToLeft { relative_path } => {
                copy_entry(
                    right.as_ref(),
                    &right_root,
                    left.as_ref(),
                    &left_root,
                    relative_path,
                    cancel,
                )
                .await?;
                applied += 1;
            }
            SyncAction::DeleteLeft { relative_path } => {
                left.remove_file(&join_path(&left_root, relative_path))
                    .await?;
                applied += 1;
            }
            SyncAction::DeleteRight { relative_path } => {
                right
                    .remove_file(&join_path(&right_root, relative_path))
                    .await?;
                applied += 1;
            }
        }
    }
    Ok(applied)
}

/// Copies one entry (file → stream copy, directory → recursive copy).
async fn copy_entry(
    source: &dyn FileSystem,
    source_root: &str,
    dest: &dyn FileSystem,
    dest_root: &str,
    rel: &str,
    cancel: &CancellationToken,
) -> CompareResult<()> {
    let source_path = join_path(source_root, rel);
    let entry = source.stat(&source_path).await?;
    if entry.kind == EntryKind::Directory {
        copy_tree(source, source_root, dest, dest_root, rel, cancel).await
    } else {
        let dest_path = join_path(dest_root, rel);
        copy_file(source, &source_path, dest, &dest_path, cancel).await
    }
}

/// Streams one file from `source_path` to `dest_path`.
async fn copy_file(
    source: &dyn FileSystem,
    source_path: &str,
    dest: &dyn FileSystem,
    dest_path: &str,
    cancel: &CancellationToken,
) -> CompareResult<()> {
    if let Some((parent, _)) = split_parent(dest_path) {
        dest.create_dir_all(parent).await?;
    }
    let mut reader = source.open_read_stream(source_path).await?;
    let mut writer = dest.write_stream(dest_path).await?;
    let mut buffer = vec![0u8; STREAM_BUF_SIZE];
    loop {
        if cancel.is_cancelled() {
            return Err(CompareError::Cancelled);
        }
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        writer.write_all(&buffer[..read]).await?;
    }
    writer.flush().await?;
    // Closing the write stream finalizes the FTP data connection and awaits
    // the server's completion reply (mandatory per the FileSystem contract).
    writer.shutdown().await?;
    Ok(())
}

/// Recursively copies a directory subtree.
async fn copy_tree(
    source: &dyn FileSystem,
    source_root: &str,
    dest: &dyn FileSystem,
    dest_root: &str,
    rel: &str,
    cancel: &CancellationToken,
) -> CompareResult<()> {
    dest.create_dir_all(&join_path(dest_root, rel)).await?;
    let children = source.list_dir(&join_path(source_root, rel)).await?;
    for child in children {
        if cancel.is_cancelled() {
            return Err(CompareError::Cancelled);
        }
        let child_rel = if rel.is_empty() {
            child.name.clone()
        } else {
            format!("{rel}/{}", child.name)
        };
        if child.kind == EntryKind::Directory {
            Box::pin(copy_tree(
                source,
                source_root,
                dest,
                dest_root,
                &child_rel,
                cancel,
            ))
            .await?;
        } else {
            let source_path = join_path(source_root, &child_rel);
            let dest_path = join_path(dest_root, &child_rel);
            copy_file(source, &source_path, dest, &dest_path, cancel).await?;
        }
    }
    Ok(())
}

/// Splits `path` into (parent, file name) on the last path separator.
fn split_parent(path: &str) -> Option<(&str, &str)> {
    let index = path.rfind(['/', '\\'])?;
    Some((&path[..index], &path[index + 1..]))
}

fn flush_base(merged: &mut Vec<String>, base_lines: &[&str], pos: &mut usize, until: usize) {
    while *pos < until && *pos < base_lines.len() {
        merged.push(base_lines[*pos].to_string());
        *pos += 1;
    }
    if *pos < until {
        // Change start beyond the base length (pure append at EOF).
        *pos = until;
    }
}

/// Whether two base-coordinate ranges conflict.
///
/// Two empty ranges (pure inserts) conflict when they sit at the same base
/// position; an empty range strictly inside a replaced region conflicts too.
fn ranges_overlap(a: &Range<usize>, b: &Range<usize>) -> bool {
    if a.is_empty() && b.is_empty() {
        return a.start == b.start;
    }
    if a.is_empty() {
        return b.start < a.start && a.start < b.end;
    }
    if b.is_empty() {
        return a.start < b.start && b.start < a.end;
    }
    a.start < b.end && b.start < a.end
}

/// Diffs `side` against `base` and returns changes in base coordinates.
fn changes_vs_base(base: &[&str], side: &[&str]) -> Vec<(Range<usize>, Vec<String>)> {
    let ops = capture_diff_slices(similar::Algorithm::Myers, base, side);
    ops.into_iter()
        .filter(|op| op.tag() != similar::DiffTag::Equal)
        .map(|op| {
            let old = op.old_range();
            let new = op.new_range();
            let lines = side[new].iter().map(|l| l.to_string()).collect::<Vec<_>>();
            (old, lines)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_maps_rows_to_actions_left_to_right() {
        let row = |rel: &str, status: DirRowStatus| AlignedDirRow {
            relative_path: rel.to_string(),
            left: None,
            right: None,
            status,
        };
        let rows = vec![
            row("same.txt", DirRowStatus::Identical),
            row("mod.txt", DirRowStatus::Modified),
            row("only_l.txt", DirRowStatus::LeftOnly),
            row("only_r.txt", DirRowStatus::RightOnly),
        ];
        let actions = plan_sync(&rows, SyncDirection::LeftToRight);
        assert_eq!(
            actions,
            vec![
                SyncAction::CopyLeftToRight {
                    relative_path: "mod.txt".into()
                },
                SyncAction::CopyLeftToRight {
                    relative_path: "only_l.txt".into()
                },
                SyncAction::DeleteRight {
                    relative_path: "only_r.txt".into()
                },
            ]
        );
    }

    #[test]
    fn plan_mirrors_for_right_to_left() {
        let row = |rel: &str, status: DirRowStatus| AlignedDirRow {
            relative_path: rel.to_string(),
            left: None,
            right: None,
            status,
        };
        let rows = vec![
            row("mod.txt", DirRowStatus::Modified),
            row("only_l.txt", DirRowStatus::LeftOnly),
            row("only_r.txt", DirRowStatus::RightOnly),
        ];
        let actions = plan_sync(&rows, SyncDirection::RightToLeft);
        assert_eq!(
            actions,
            vec![
                SyncAction::CopyRightToLeft {
                    relative_path: "mod.txt".into()
                },
                SyncAction::DeleteLeft {
                    relative_path: "only_l.txt".into()
                },
                SyncAction::CopyRightToLeft {
                    relative_path: "only_r.txt".into()
                },
            ]
        );
    }

    #[test]
    fn merge3_applies_non_overlapping_changes() {
        let result = merge3("a\nb\nc\n", "A\nb\nc\n", "a\nb\nC\n");
        assert!(result.is_clean());
        assert_eq!(result.merged, vec!["A", "b", "C"]);
        assert_eq!(
            result.as_text("a\nb\nc\n", "A\nb\nc\n", "a\nb\nC\n"),
            "A\nb\nC\n"
        );
    }

    #[test]
    fn merge3_detects_conflicting_edits_of_same_line() {
        let result = merge3("a\nb\nc\n", "a\nB1\nc\n", "a\nB2\nc\n");
        assert_eq!(result.conflicts.len(), 1);
        let conflict = &result.conflicts[0];
        assert_eq!(conflict.base_start, 1);
        assert_eq!(conflict.base_end, 2);
        assert_eq!(conflict.ours_lines, vec!["B1"]);
        assert_eq!(conflict.theirs_lines, vec!["B2"]);
        let text = result.as_text("a\nb\nc\n", "a\nB1\nc\n", "a\nB2\nc\n");
        assert!(text.contains("<<<<<<< ours"));
        assert!(text.contains("======="));
        assert!(text.contains(">>>>>>> theirs"));
    }

    #[test]
    fn merge3_applies_identical_changes_once() {
        let result = merge3("a\nb\nc\n", "a\nB\nc\n", "a\nB\nc\n");
        assert!(result.is_clean());
        assert_eq!(result.merged, vec!["a", "B", "c"]);
    }

    #[test]
    fn merge3_conflicts_on_same_position_inserts() {
        let result = merge3("a\n", "a\nX\n", "a\nY\n");
        assert_eq!(result.conflicts.len(), 1);
    }

    #[test]
    fn split_parent_finds_last_separator() {
        assert_eq!(
            split_parent("C:\\root\\sub\\f.txt"),
            Some(("C:\\root\\sub", "f.txt"))
        );
        assert_eq!(split_parent("/srv/f.txt"), Some(("/srv", "f.txt")));
        assert_eq!(split_parent("f.txt"), None);
    }
}

/// One conflicting region from a 3-way merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictRegion {
    /// 0-based start line in `base` (inclusive).
    pub base_start: usize,
    /// 0-based end line in `base` (exclusive).
    pub base_end: usize,
    /// Lines chosen by `ours` for this region.
    pub ours_lines: Vec<String>,
    /// Lines chosen by `theirs` for this region.
    pub theirs_lines: Vec<String>,
}

/// Result of [`merge3`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merge3Result {
    /// Structured conflict regions (empty when the merge is clean).
    pub conflicts: Vec<ConflictRegion>,
    /// Merged lines; conflict regions are rendered with
    /// `<<<<<<< ours` / `=======` / `>>>>>>> theirs` markers.
    pub merged: Vec<String>,
}

impl Merge3Result {
    /// `true` when the merge applied without conflicts.
    pub fn is_clean(&self) -> bool {
        self.conflicts.is_empty()
    }

    /// Merged content joined by `\n` with a trailing newline when any input
    /// ended with one.
    pub fn as_text(&self, base: &str, ours: &str, theirs: &str) -> String {
        let mut text = self.merged.join("\n");
        if !text.is_empty()
            && (base.ends_with('\n') || ours.ends_with('\n') || theirs.ends_with('\n'))
        {
            text.push('\n');
        }
        text
    }
}

/// 3-way merge of `base`, `ours`, `theirs`.
///
/// Changes that do not overlap in base coordinates are applied
/// automatically; identical changes from both sides are applied once;
/// overlapping (or same-position insert) changes with different content are
/// reported as [`ConflictRegion`]s and rendered with markers.
///
/// This is the "conflict detection & display" scope from the Phase 2 plan —
/// the resolution UI comes with Phase 4.
pub fn merge3(base: &str, ours: &str, theirs: &str) -> Merge3Result {
    let base_lines: Vec<&str> = base.lines().collect();
    let ours_lines: Vec<&str> = ours.lines().collect();
    let theirs_lines: Vec<&str> = theirs.lines().collect();

    let ours_changes = changes_vs_base(&base_lines, &ours_lines);
    let theirs_changes = changes_vs_base(&base_lines, &theirs_lines);

    let mut merged: Vec<String> = Vec::new();
    let mut conflicts: Vec<ConflictRegion> = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    let mut pos = 0usize;

    while i < ours_changes.len() || j < theirs_changes.len() {
        let next_ours = ours_changes.get(i).map(|c| c.0.start);
        let next_theirs = theirs_changes.get(j).map(|c| c.0.start);
        let ours_first = match (next_ours, next_theirs) {
            (Some(a), Some(b)) => a <= b,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => break,
        };
        if ours_first {
            let (o_range, o_lines) = &ours_changes[i];
            let overlapping = theirs_changes
                .get(j)
                .map(|(t_range, _)| ranges_overlap(o_range, t_range))
                .unwrap_or(false);
            if overlapping {
                let (t_range, t_lines) = &theirs_changes[j];
                if o_lines == t_lines {
                    // Both sides made the same change — apply it once.
                    flush_base(&mut merged, &base_lines, &mut pos, o_range.start);
                    merged.extend(o_lines.iter().cloned());
                    pos = o_range.end;
                } else {
                    emit_conflict(
                        &mut merged,
                        &mut conflicts,
                        &base_lines,
                        &mut pos,
                        o_range.start.min(t_range.start),
                        o_range.end.max(t_range.end),
                        o_lines.clone(),
                        t_lines.clone(),
                    );
                }
                i += 1;
                j += 1;
            } else {
                flush_base(&mut merged, &base_lines, &mut pos, o_range.start);
                merged.extend(o_lines.iter().cloned());
                pos = o_range.end;
                i += 1;
            }
        } else {
            let (t_range, t_lines) = &theirs_changes[j];
            let overlapping = ours_changes
                .get(i)
                .map(|(o_range, _)| ranges_overlap(t_range, o_range))
                .unwrap_or(false);
            if overlapping {
                let (o_range, o_lines) = &ours_changes[i];
                emit_conflict(
                    &mut merged,
                    &mut conflicts,
                    &base_lines,
                    &mut pos,
                    o_range.start.min(t_range.start),
                    o_range.end.max(t_range.end),
                    o_lines.clone(),
                    t_lines.clone(),
                );
                i += 1;
                j += 1;
            } else {
                flush_base(&mut merged, &base_lines, &mut pos, t_range.start);
                merged.extend(t_lines.iter().cloned());
                pos = t_range.end;
                j += 1;
            }
        }
    }
    flush_base(&mut merged, &base_lines, &mut pos, base_lines.len());
    Merge3Result { conflicts, merged }
}

/// Emits one conflict block (base flush + markers + both sides).
#[allow(clippy::too_many_arguments)]
fn emit_conflict(
    merged: &mut Vec<String>,
    conflicts: &mut Vec<ConflictRegion>,
    base_lines: &[&str],
    pos: &mut usize,
    start: usize,
    end: usize,
    ours_lines: Vec<String>,
    theirs_lines: Vec<String>,
) {
    flush_base(merged, base_lines, pos, start);
    conflicts.push(ConflictRegion {
        base_start: start,
        base_end: end,
        ours_lines: ours_lines.clone(),
        theirs_lines: theirs_lines.clone(),
    });
    merged.push("<<<<<<< ours".to_string());
    merged.extend(ours_lines);
    merged.push("=======".to_string());
    merged.extend(theirs_lines);
    merged.push(">>>>>>> theirs".to_string());
    *pos = end;
}
