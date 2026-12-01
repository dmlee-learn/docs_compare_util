//! DIR-04: rules-based text equality — CRLF vs LF with identical text is
//! `Identical` when "ignore line endings" is enabled, `Modified` otherwise.

mod support;

use compare_core::models::{CompareRules, DirDiffOptions, DirRowStatus};

fn crlf_options(ignore_crlf: bool) -> DirDiffOptions {
    DirDiffOptions {
        rules: CompareRules {
            ignore_crlf,
            ignore_whitespace: false,
        },
        compare_content: true,
    }
}

fn setup_pair() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let base = tempfile::tempdir().expect("tempdir");
    let left = base.path().join("left");
    let right = base.path().join("right");
    std::fs::create_dir_all(&left).expect("mkdir left");
    std::fs::create_dir_all(&right).expect("mkdir right");
    support::write_file(&left, "script.txt", b"one\r\ntwo\r\n");
    support::write_file(&right, "script.txt", b"one\ntwo\n");
    (base, left, right)
}

#[tokio::test]
async fn crlf_vs_lf_is_identical_with_ignore_line_endings() {
    let (_base, left, right) = setup_pair();
    let out = support::run_compare(&left, &right, crlf_options(true)).await;
    assert!(out.failure.is_none(), "compare failed: {:?}", out.failure);
    assert_eq!(out.rows.len(), 1);
    assert_eq!(out.rows[0].status, DirRowStatus::Identical);
}

#[tokio::test]
async fn crlf_vs_lf_is_modified_without_rules() {
    let (_base, left, right) = setup_pair();
    let out = support::run_compare(&left, &right, crlf_options(false)).await;
    assert!(out.failure.is_none());
    assert_eq!(out.rows[0].status, DirRowStatus::Modified);
}

#[tokio::test]
async fn whitespace_rule_alone_does_not_ignore_crlf() {
    let base = tempfile::tempdir().expect("tempdir");
    let left = base.path().join("left");
    let right = base.path().join("right");
    std::fs::create_dir_all(&left).expect("mkdir left");
    std::fs::create_dir_all(&right).expect("mkdir right");
    support::write_file(&left, "ws.txt", b"a  b\r\n");
    support::write_file(&right, "ws.txt", b"a b\n");

    let options = DirDiffOptions {
        rules: CompareRules {
            ignore_crlf: false,
            ignore_whitespace: true,
        },
        compare_content: true,
    };
    let out = support::run_compare(&left, &right, options).await;
    assert!(out.failure.is_none());
    assert_eq!(out.rows[0].status, DirRowStatus::Modified);
}
