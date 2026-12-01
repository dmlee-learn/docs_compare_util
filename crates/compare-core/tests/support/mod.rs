//! Shared helpers for compare-core integration tests.

#![allow(dead_code)]

use std::path::Path;
use std::sync::Arc;

use compare_core::{compare_dirs, AlignedDirRow, DirDiffEvent, DirDiffOptions, DirDiffSummary};
use compare_vfs::{FileSystem, LocalFs};
use tokio_util::sync::CancellationToken;

/// Writes `bytes` to `root/rel`, creating missing parent directories.
pub fn write_file(root: &Path, rel: &str, bytes: &[u8]) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create test parent dir");
    }
    std::fs::write(path, bytes).expect("write test file");
}

/// Collected result of a full `compare_dirs` run.
pub struct CompareOutput {
    pub rows: Vec<AlignedDirRow>,
    pub summary: Option<DirDiffSummary>,
    /// Non-fatal `DirDiffEvent::Error` messages.
    pub errors: Vec<String>,
    /// Error string when `compare_dirs` itself failed.
    pub failure: Option<String>,
}

/// Runs a local-to-local comparison to completion and collects all events.
pub async fn run_compare(
    left_root: &Path,
    right_root: &Path,
    options: DirDiffOptions,
) -> CompareOutput {
    let (tx, mut rx) = tokio::sync::mpsc::channel(4096);
    let left: Arc<dyn FileSystem> = Arc::new(LocalFs::new());
    let right: Arc<dyn FileSystem> = Arc::new(LocalFs::new());
    let result = compare_dirs(
        left,
        left_root.to_string_lossy().into_owned(),
        right,
        right_root.to_string_lossy().into_owned(),
        options,
        CancellationToken::new(),
        tx,
    )
    .await;

    let mut out = CompareOutput {
        rows: Vec::new(),
        summary: None,
        errors: Vec::new(),
        failure: None,
    };
    if let Err(err) = result {
        out.failure = Some(err.to_string());
    }
    while let Some(event) = rx.recv().await {
        match event {
            DirDiffEvent::RowReady(row) => out.rows.push(row),
            DirDiffEvent::Completed(summary) => out.summary = Some(summary),
            DirDiffEvent::Error { message } => out.errors.push(message),
            DirDiffEvent::Progress { .. } => {}
        }
    }
    out
}

/// Sets the modification time of an existing file (test helper).
pub fn set_mtime(path: &Path, millis: u64) {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("open for set_mtime");
    file.set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(millis))
        .expect("set_modified");
}
