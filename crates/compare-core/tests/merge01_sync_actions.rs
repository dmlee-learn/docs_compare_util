//! MRG-01 (plan §9 extension): 2-way SyncAction planning + application —
//! after applying, re-comparing yields `Identical` rows.

mod support;

use std::sync::Arc;

use compare_core::models::{DirDiffOptions, DirRowStatus, SyncAction, SyncDirection};
use compare_core::{apply_sync, plan_sync};
use compare_vfs::{FileSystem, LocalFs};
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn left_to_right_sync_makes_trees_identical() {
    let base = tempfile::tempdir().expect("tempdir");
    let left = base.path().join("left");
    let right = base.path().join("right");
    std::fs::create_dir_all(&left).expect("mkdir left");
    std::fs::create_dir_all(&right).expect("mkdir right");

    support::write_file(&left, "same.txt", b"same\n");
    support::write_file(&left, "mod.txt", b"v1\n");
    support::write_file(&left, "only_l.txt", b"L\n");
    support::write_file(&left, "only_l_dir/nested.txt", b"N\n");
    support::write_file(&right, "same.txt", b"same\n");
    support::write_file(&right, "mod.txt", b"v2\n");
    support::write_file(&right, "only_r.txt", b"R\n");

    let before = support::run_compare(&left, &right, DirDiffOptions::default()).await;
    assert!(before.failure.is_none(), "{:?}", before.failure);
    assert_eq!(before.rows.len(), 5);

    // Plan: copy mod.txt + only_l.txt + only_l_dir (whole subtree), delete only_r.txt.
    let actions = plan_sync(&before.rows, SyncDirection::LeftToRight);
    assert_eq!(actions.len(), 4);
    assert!(actions.contains(&SyncAction::CopyLeftToRight {
        relative_path: "mod.txt".into()
    }));
    assert!(actions.contains(&SyncAction::CopyLeftToRight {
        relative_path: "only_l.txt".into()
    }));
    assert!(actions.contains(&SyncAction::CopyLeftToRight {
        relative_path: "only_l_dir".into()
    }));
    assert!(actions.contains(&SyncAction::DeleteRight {
        relative_path: "only_r.txt".into()
    }));

    let left_fs: Arc<dyn FileSystem> = Arc::new(LocalFs::new());
    let right_fs: Arc<dyn FileSystem> = Arc::new(LocalFs::new());
    let applied = apply_sync(
        left_fs,
        left.to_string_lossy().into_owned(),
        right_fs,
        right.to_string_lossy().into_owned(),
        &actions,
        &CancellationToken::new(),
    )
    .await
    .expect("apply sync");
    assert_eq!(applied, 4);

    // Re-compare: everything identical now.
    let after = support::run_compare(&left, &right, DirDiffOptions::default()).await;
    assert!(after.failure.is_none(), "{:?}", after.failure);
    assert!(after
        .rows
        .iter()
        .all(|r| r.status == DirRowStatus::Identical));
    let summary = after.summary.expect("completed");
    assert_eq!(summary.modified, 0);
    assert_eq!(summary.left_only, 0);
    assert_eq!(summary.right_only, 0);

    // The copied subtree landed with its content.
    let nested = right.join("only_l_dir").join("nested.txt");
    assert_eq!(std::fs::read(&nested).expect("read nested"), b"N\n");
    assert!(
        !right.join("only_r.txt").exists(),
        "right-only file deleted"
    );
}

#[tokio::test]
async fn right_to_left_sync_makes_trees_identical() {
    let base = tempfile::tempdir().expect("tempdir");
    let left = base.path().join("left");
    let right = base.path().join("right");
    std::fs::create_dir_all(&left).expect("mkdir left");
    std::fs::create_dir_all(&right).expect("mkdir right");

    support::write_file(&left, "a.txt", b"1\n");
    support::write_file(&left, "b.txt", b"2L\n");
    support::write_file(&right, "a.txt", b"1\n");
    support::write_file(&right, "b.txt", b"2R\n");
    support::write_file(&right, "c.txt", b"3\n");

    let before = support::run_compare(&left, &right, DirDiffOptions::default()).await;
    assert!(before.failure.is_none());
    let actions = plan_sync(&before.rows, SyncDirection::RightToLeft);
    assert_eq!(
        actions,
        vec![
            SyncAction::CopyRightToLeft {
                relative_path: "b.txt".into()
            },
            SyncAction::CopyRightToLeft {
                relative_path: "c.txt".into()
            },
        ]
    );

    let left_fs: Arc<dyn FileSystem> = Arc::new(LocalFs::new());
    let right_fs: Arc<dyn FileSystem> = Arc::new(LocalFs::new());
    let applied = apply_sync(
        left_fs,
        left.to_string_lossy().into_owned(),
        right_fs,
        right.to_string_lossy().into_owned(),
        &actions,
        &CancellationToken::new(),
    )
    .await
    .expect("apply sync");
    assert_eq!(applied, 2);

    let after = support::run_compare(&left, &right, DirDiffOptions::default()).await;
    assert!(after.failure.is_none());
    assert!(after
        .rows
        .iter()
        .all(|r| r.status == DirRowStatus::Identical));
    assert_eq!(std::fs::read(left.join("b.txt")).expect("read b"), b"2R\n");
    assert_eq!(std::fs::read(left.join("c.txt")).expect("read c"), b"3\n");
}
