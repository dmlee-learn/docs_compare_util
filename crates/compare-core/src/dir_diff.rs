//! Recursive directory comparison emitting 1:1 aligned rows.
//!
//! Both trees are traversed in lockstep, children paired by name
//! (sorted merge), and one [`AlignedDirRow`] is emitted per pair through an
//! `mpsc` channel as soon as it is ready. Content verification follows the
//! 3-tier pipeline:
//!
//! 1. **Metadata** — size + modification time (conclusive only when
//!    `compare_content == false`, i.e. preview mode).
//! 2. **Content hash** — streaming BLAKE3 over 64 KiB chunks (timestamp
//!    independent).
//! 3. **Rules** — with [`CompareRules`] active, text files are decoded and
//!    normalized (CRLF/whitespace) before hashing.
//!
//! Cancellation: every unit of work checks the [`CancellationToken`]; a
//! cancelled comparison returns [`CompareError::Cancelled`] and the event
//! stream ends (sender dropped).

use std::collections::BTreeMap;
use std::sync::Arc;

use compare_vfs::{EntryKind, FileEntry, FileSystem};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::debug;

use crate::content_hash;
use crate::models::{AlignedDirRow, DirDiffEvent, DirDiffOptions, DirDiffSummary, DirRowStatus};
use crate::{join_path, CompareError, CompareResult};

/// Performs a recursive, incrementally-streamed comparison of two directory
/// trees.
///
/// The root pair itself is never emitted as a row (it is the comparison
/// subject); every descendant file/directory pair becomes a
/// [`DirDiffEvent::RowReady`] followed by a [`DirDiffEvent::Progress`].
/// On success a final [`DirDiffEvent::Completed`] carries the summary.
pub async fn compare_dirs(
    left: Arc<dyn FileSystem>,
    left_root: impl Into<String>,
    right: Arc<dyn FileSystem>,
    right_root: impl Into<String>,
    options: DirDiffOptions,
    cancel: CancellationToken,
    events: mpsc::Sender<DirDiffEvent>,
) -> CompareResult<DirDiffSummary> {
    let mut ctx = WalkCtx {
        left,
        left_root: left_root.into(),
        right,
        right_root: right_root.into(),
        options,
        cancel,
        events,
        completed: 0,
        summary: DirDiffSummary::default(),
    };
    walk_dir(&mut ctx, "").await?;
    let summary = ctx.summary;
    send_event(&mut ctx, DirDiffEvent::Completed(summary)).await?;
    Ok(summary)
}

struct WalkCtx {
    left: Arc<dyn FileSystem>,
    left_root: String,
    right: Arc<dyn FileSystem>,
    right_root: String,
    options: DirDiffOptions,
    cancel: CancellationToken,
    events: mpsc::Sender<DirDiffEvent>,
    completed: u64,
    summary: DirDiffSummary,
}

/// Sends one event unless cancelled or the consumer is gone. Both surface as
/// [`CompareError::Cancelled`] so the event stream always terminates.
async fn send_event(ctx: &mut WalkCtx, event: DirDiffEvent) -> CompareResult<()> {
    if ctx.cancel.is_cancelled() {
        return Err(CompareError::Cancelled);
    }
    ctx.events
        .send(event)
        .await
        .map_err(|_| CompareError::Cancelled)
}

/// Walks one directory pair and emits all descendant rows.
///
/// Returns the aggregated status of the directory itself (used for the
/// parent's row). Rows are emitted children-first, so a subdirectory's row
/// (emitted by this call after its children) carries the aggregated status.
async fn walk_dir(ctx: &mut WalkCtx, rel: &str) -> CompareResult<DirRowStatus> {
    if ctx.cancel.is_cancelled() {
        return Err(CompareError::Cancelled);
    }
    let left_path = if rel.is_empty() {
        ctx.left_root.clone()
    } else {
        join_path(&ctx.left_root, rel)
    };
    let right_path = if rel.is_empty() {
        ctx.right_root.clone()
    } else {
        join_path(&ctx.right_root, rel)
    };
    let (left_entries, right_entries) = match tokio::try_join!(
        ctx.left.list_dir(&left_path),
        ctx.right.list_dir(&right_path)
    ) {
        Ok(pair) => pair,
        Err(error) => {
            debug!(rel = %rel, error = %error, "directory listing failed");
            ctx.summary.errors += 1;
            send_event(
                ctx,
                DirDiffEvent::Error {
                    message: format!("{rel}: {error}"),
                },
            )
            .await?;
            return Ok(DirRowStatus::Error);
        }
    };

    // Pair entries by name; BTreeMap iterates in sorted name order, keeping
    // every pair horizontally aligned at a stable row index.
    let mut names: BTreeMap<&str, (Option<&FileEntry>, Option<&FileEntry>)> = BTreeMap::new();
    for entry in &left_entries {
        names.insert(entry.name.as_str(), (Some(entry), None));
    }
    for entry in &right_entries {
        match names.get_mut(entry.name.as_str()) {
            Some(slot) => slot.1 = Some(entry),
            None => {
                names.insert(entry.name.as_str(), (None, Some(entry)));
            }
        }
    }

    let mut agg = StatusAgg::default();
    for (name, (left, right)) in names {
        if ctx.cancel.is_cancelled() {
            return Err(CompareError::Cancelled);
        }
        let child_rel = if rel.is_empty() {
            name.to_string()
        } else {
            format!("{rel}/{name}")
        };
        let status = match (left, right) {
            (Some(_), None) => DirRowStatus::LeftOnly,
            (None, Some(_)) => DirRowStatus::RightOnly,
            (None, None) => continue,
            (Some(left_entry), Some(right_entry)) => {
                if left_entry.kind != right_entry.kind {
                    DirRowStatus::TypeMismatch
                } else {
                    match left_entry.kind {
                        EntryKind::Directory => Box::pin(walk_dir(ctx, &child_rel)).await?,
                        _ => match verify_file_pair(ctx, left_entry, right_entry, &child_rel).await
                        {
                            Ok(status) => status,
                            Err(CompareError::Cancelled) => return Err(CompareError::Cancelled),
                            Err(error) => {
                                debug!(rel = %child_rel, error = %error, "verification failed");
                                send_event(
                                    ctx,
                                    DirDiffEvent::Error {
                                        message: format!("{child_rel}: {error}"),
                                    },
                                )
                                .await?;
                                DirRowStatus::Error
                            }
                        },
                    }
                }
            }
        };
        let row = AlignedDirRow {
            relative_path: child_rel.clone(),
            left: left.cloned(),
            right: right.cloned(),
            status,
        };
        agg.record(status);
        ctx.summary.record(status);
        ctx.completed += 1;
        send_event(ctx, DirDiffEvent::RowReady(row)).await?;
        send_event(
            ctx,
            DirDiffEvent::Progress {
                completed: ctx.completed,
                current: child_rel,
            },
        )
        .await?;
    }
    Ok(agg.finish())
}

/// Verifies one file pair through the tiered pipeline and returns the row
/// status (never `Error` — failures bubble up for the caller to map).
async fn verify_file_pair(
    ctx: &mut WalkCtx,
    left_entry: &FileEntry,
    right_entry: &FileEntry,
    rel: &str,
) -> CompareResult<DirRowStatus> {
    // Tier 1 (metadata) is only conclusive in preview mode; with content
    // verification enabled, equal size/mtime still requires a hash check
    // (same size & timestamp but different bytes must be detected).
    if !ctx.options.compare_content {
        let metadata_equal =
            left_entry.size == right_entry.size && left_entry.modified == right_entry.modified;
        return Ok(if metadata_equal {
            DirRowStatus::Identical
        } else {
            DirRowStatus::Modified
        });
    }
    let rules = ctx.options.rules;
    let left_path = join_path(&ctx.left_root, rel);
    let right_path = join_path(&ctx.right_root, rel);
    let equal = if rules.is_active() {
        // Tier 3: normalized text hashes. If the sides decode to different
        // classes (text vs binary), the bytes necessarily differ, so any
        // hash mismatch is correct.
        let left_hash =
            content_hash::hash_file_normalized(&*ctx.left, &left_path, &rules, &ctx.cancel).await?;
        let right_hash =
            content_hash::hash_file_normalized(&*ctx.right, &right_path, &rules, &ctx.cancel)
                .await?;
        left_hash.hash == right_hash.hash
    } else {
        // Tier 2: different sizes can never be byte-identical.
        if left_entry.size != right_entry.size {
            return Ok(DirRowStatus::Modified);
        }
        let left_hash = content_hash::hash_file(&*ctx.left, &left_path, &ctx.cancel).await?;
        let right_hash = content_hash::hash_file(&*ctx.right, &right_path, &ctx.cancel).await?;
        left_hash == right_hash
    };
    Ok(if equal {
        DirRowStatus::Identical
    } else {
        DirRowStatus::Modified
    })
}

/// Aggregates child statuses of one directory into the directory's own
/// row status.
#[derive(Default)]
struct StatusAgg {
    total: u64,
    identical: u64,
    differing: u64,
    errors: u64,
}

impl StatusAgg {
    fn record(&mut self, status: DirRowStatus) {
        self.total += 1;
        match status {
            DirRowStatus::Identical => self.identical += 1,
            DirRowStatus::Error => self.errors += 1,
            _ => self.differing += 1,
        }
    }

    fn finish(&self) -> DirRowStatus {
        if self.total == 0 {
            // Empty directories on both sides are equal.
            return DirRowStatus::Identical;
        }
        if self.differing > 0 {
            DirRowStatus::Modified
        } else if self.errors > 0 {
            DirRowStatus::Error
        } else {
            DirRowStatus::Identical
        }
    }
}

#[cfg(test)]
mod tests {
    use super::StatusAgg;
    use crate::models::DirRowStatus;

    #[test]
    fn aggregates_children() {
        let mut agg = StatusAgg::default();
        agg.record(DirRowStatus::Identical);
        agg.record(DirRowStatus::Identical);
        assert_eq!(agg.finish(), DirRowStatus::Identical);

        agg.record(DirRowStatus::LeftOnly);
        assert_eq!(agg.finish(), DirRowStatus::Modified);
    }

    #[test]
    fn empty_directories_are_identical() {
        assert_eq!(StatusAgg::default().finish(), DirRowStatus::Identical);
    }

    #[test]
    fn errors_only_directory_is_error() {
        let mut agg = StatusAgg::default();
        agg.record(DirRowStatus::Error);
        assert_eq!(agg.finish(), DirRowStatus::Error);
    }
}
