//! DIR-05 (plan §9 extension): mid-comparison cancellation — the engine
//! returns `CompareError::Cancelled` and the event stream terminates.

mod support;

use std::sync::Arc;

use compare_core::models::{DirDiffEvent, DirDiffOptions};
use compare_core::{compare_dirs, CompareError};
use compare_vfs::{FileSystem, LocalFs};
use tokio_util::sync::CancellationToken;

fn six_file_tree(base: &std::path::Path, name: &str) -> std::path::PathBuf {
    let root = base.join(name);
    std::fs::create_dir_all(&root).expect("mkdir");
    for i in 1..=6 {
        support::write_file(
            &root,
            &format!("f{i}.txt"),
            format!("content {i}\n").as_bytes(),
        );
    }
    root
}

#[tokio::test]
async fn cancel_after_first_row_stops_the_stream_early() {
    let base = tempfile::tempdir().expect("tempdir");
    let left = six_file_tree(base.path(), "left");
    let right = six_file_tree(base.path(), "right");

    // Capacity 1 → the producer blocks on send, so cancellation is
    // deterministic after the consumer saw the first row.
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let cancel = CancellationToken::new();
    let left_fs: Arc<dyn FileSystem> = Arc::new(LocalFs::new());
    let right_fs: Arc<dyn FileSystem> = Arc::new(LocalFs::new());
    let handle = tokio::spawn(compare_dirs(
        left_fs,
        left.to_string_lossy().into_owned(),
        right_fs,
        right.to_string_lossy().into_owned(),
        DirDiffOptions::default(),
        cancel.clone(),
        tx,
    ));

    let mut rows_seen = 0usize;
    while let Some(event) = rx.recv().await {
        if let DirDiffEvent::RowReady(_) = event {
            rows_seen += 1;
            if rows_seen == 1 {
                cancel.cancel();
            }
        }
    }

    let result = handle.await.expect("task join");
    assert!(matches!(result, Err(CompareError::Cancelled)));
    assert!(
        rows_seen < 6,
        "expected early termination, saw {rows_seen} rows"
    );
}

#[tokio::test]
async fn pre_cancelled_comparison_emits_no_events() {
    let base = tempfile::tempdir().expect("tempdir");
    let left = six_file_tree(base.path(), "left");
    let right = six_file_tree(base.path(), "right");

    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    let cancel = CancellationToken::new();
    cancel.cancel();

    let left_fs: Arc<dyn FileSystem> = Arc::new(LocalFs::new());
    let right_fs: Arc<dyn FileSystem> = Arc::new(LocalFs::new());
    let result = compare_dirs(
        left_fs,
        left.to_string_lossy().into_owned(),
        right_fs,
        right.to_string_lossy().into_owned(),
        DirDiffOptions::default(),
        cancel,
        tx,
    )
    .await;

    assert!(matches!(result, Err(CompareError::Cancelled)));
    assert!(rx.recv().await.is_none(), "no events must be emitted");
}
