//! DIR-01: 1:1 horizontal alignment — one-sided entries become placeholder
//! rows so matching items stay at the same vertical index.

mod support;

use compare_core::models::{DirDiffOptions, DirRowStatus};

#[tokio::test]
async fn emits_one_row_per_paired_name_with_placeholders() {
    let base = tempfile::tempdir().expect("tempdir");
    let left = base.path().join("left");
    let right = base.path().join("right");
    std::fs::create_dir_all(&left).expect("mkdir left");
    std::fs::create_dir_all(&right).expect("mkdir right");
    support::write_file(&left, "a.txt", b"alpha\n");
    support::write_file(&left, "b.txt", b"beta\n");
    support::write_file(&right, "b.txt", b"beta\n");
    support::write_file(&right, "c.txt", b"gamma\n");

    let out = support::run_compare(&left, &right, DirDiffOptions::default()).await;
    assert!(out.failure.is_none(), "compare failed: {:?}", out.failure);

    // Exactly 3 aligned rows, sorted by name — row index i matches 1:1.
    assert_eq!(out.rows.len(), 3);
    assert_eq!(out.rows[0].relative_path, "a.txt");
    assert_eq!(out.rows[1].relative_path, "b.txt");
    assert_eq!(out.rows[2].relative_path, "c.txt");

    // (Some(a), None) — LeftOnly with an explicit right placeholder.
    assert_eq!(out.rows[0].status, DirRowStatus::LeftOnly);
    assert!(out.rows[0].left.is_some());
    assert!(out.rows[0].right.is_none());

    // (Some(b), Some(b)) — paired.
    assert_eq!(out.rows[1].status, DirRowStatus::Identical);
    assert!(out.rows[1].left.is_some() && out.rows[1].right.is_some());

    // (None, Some(c)) — RightOnly with an explicit left placeholder.
    assert_eq!(out.rows[2].status, DirRowStatus::RightOnly);
    assert!(out.rows[2].left.is_none());
    assert!(out.rows[2].right.is_some());

    let summary = out.summary.expect("comparison completed");
    assert_eq!(summary.total_rows, 3);
    assert_eq!(summary.identical, 1);
    assert_eq!(summary.left_only, 1);
    assert_eq!(summary.right_only, 1);

    // Placeholder semantics survive serialization (AI bridge payloads).
    let json = serde_json::to_string(&out.rows).expect("serialize rows");
    assert!(json.contains("\"left_only\""), "json: {json}");
}
