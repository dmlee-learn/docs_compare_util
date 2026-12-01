//! DIR-03: identical size AND timestamp but different bytes — the streaming
//! BLAKE3 comparison must detect the mismatch (`Modified`).

mod support;

use compare_core::models::{DirDiffOptions, DirRowStatus};

#[tokio::test]
async fn equal_size_and_mtime_with_different_content_is_modified() {
    let base = tempfile::tempdir().expect("tempdir");
    let left = base.path().join("left");
    let right = base.path().join("right");
    std::fs::create_dir_all(&left).expect("mkdir left");
    std::fs::create_dir_all(&right).expect("mkdir right");
    support::write_file(&left, "same_meta.txt", b"abc\n");
    support::write_file(&right, "same_meta.txt", b"abd\n");
    // Force byte-length AND mtime equality.
    support::set_mtime(&left.join("same_meta.txt"), 1_234_567_890);
    support::set_mtime(&right.join("same_meta.txt"), 1_234_567_890);

    let out = support::run_compare(&left, &right, DirDiffOptions::default()).await;
    assert!(out.failure.is_none(), "compare failed: {:?}", out.failure);
    assert_eq!(out.rows.len(), 1);
    assert_eq!(out.rows[0].status, DirRowStatus::Modified);
}

#[tokio::test]
async fn metadata_only_mode_considers_them_identical() {
    let base = tempfile::tempdir().expect("tempdir");
    let left = base.path().join("left");
    let right = base.path().join("right");
    std::fs::create_dir_all(&left).expect("mkdir left");
    std::fs::create_dir_all(&right).expect("mkdir right");
    support::write_file(&left, "same_meta.txt", b"abc\n");
    support::write_file(&right, "same_meta.txt", b"abd\n");
    support::set_mtime(&left.join("same_meta.txt"), 1_234_567_890);
    support::set_mtime(&right.join("same_meta.txt"), 1_234_567_890);

    let options = DirDiffOptions {
        compare_content: false,
        ..DirDiffOptions::default()
    };
    let out = support::run_compare(&left, &right, options).await;
    assert!(out.failure.is_none());
    assert_eq!(out.rows[0].status, DirRowStatus::Identical);
}
