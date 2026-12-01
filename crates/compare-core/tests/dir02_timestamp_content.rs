//! DIR-02: identical content with different timestamps — Tier 1 (metadata)
//! flags the difference, Tier 2 (BLAKE3 stream hash) resolves `Identical`.

mod support;

use compare_core::models::{DirDiffOptions, DirRowStatus};

#[tokio::test]
async fn identical_content_different_timestamps_is_identical() {
    let base = tempfile::tempdir().expect("tempdir");
    let left = base.path().join("left");
    let right = base.path().join("right");
    std::fs::create_dir_all(&left).expect("mkdir left");
    std::fs::create_dir_all(&right).expect("mkdir right");
    support::write_file(&left, "hello.txt", b"hello");
    support::write_file(&right, "hello.txt", b"hello");
    support::set_mtime(&left.join("hello.txt"), 1_000_000_000);
    support::set_mtime(&right.join("hello.txt"), 1_700_000_000);

    let out = support::run_compare(&left, &right, DirDiffOptions::default()).await;
    assert!(out.failure.is_none(), "compare failed: {:?}", out.failure);
    assert_eq!(out.rows.len(), 1);
    assert_eq!(out.rows[0].status, DirRowStatus::Identical);

    let summary = out.summary.expect("completed");
    assert_eq!(summary.identical, 1);
    assert_eq!(summary.modified, 0);
}

#[tokio::test]
async fn metadata_only_mode_flags_the_timestamp_difference() {
    let base = tempfile::tempdir().expect("tempdir");
    let left = base.path().join("left");
    let right = base.path().join("right");
    std::fs::create_dir_all(&left).expect("mkdir left");
    std::fs::create_dir_all(&right).expect("mkdir right");
    support::write_file(&left, "hello.txt", b"hello");
    support::write_file(&right, "hello.txt", b"hello");
    support::set_mtime(&left.join("hello.txt"), 1_000_000_000);
    support::set_mtime(&right.join("hello.txt"), 1_700_000_000);

    let options = DirDiffOptions {
        compare_content: false,
        ..DirDiffOptions::default()
    };
    let out = support::run_compare(&left, &right, options).await;
    assert!(out.failure.is_none());
    assert_eq!(out.rows[0].status, DirRowStatus::Modified);
}
