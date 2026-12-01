//! TXT-03: encoding fallback & binary detection — UTF-8 and UTF-16LE decode
//! cleanly, NUL-byte files route to the binary path, no UTF-8 panics.

mod support;

use compare_core::models::{CompareRules, DirDiffOptions, DirRowStatus};
use compare_core::{detect_encoding, Encoding};

fn utf16le(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE]; // BOM
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

fn crlf_options() -> DirDiffOptions {
    DirDiffOptions {
        rules: CompareRules {
            ignore_crlf: true,
            ignore_whitespace: false,
        },
        compare_content: true,
    }
}

fn setup_trees() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let base = tempfile::tempdir().expect("tempdir");
    let left = base.path().join("left");
    let right = base.path().join("right");
    std::fs::create_dir_all(&left).expect("mkdir left");
    std::fs::create_dir_all(&right).expect("mkdir right");

    // UTF-8 text with multi-byte characters — identical on both sides.
    support::write_file(&left, "utf8.txt", "héllo wörld\n".as_bytes());
    support::write_file(&right, "utf8.txt", "héllo wörld\n".as_bytes());

    // UTF-16LE text — same content but CRLF vs LF (rules must normalize).
    support::write_file(&left, "utf16.txt", &utf16le("first\r\nsecond\r\n"));
    support::write_file(&right, "utf16.txt", &utf16le("first\nsecond\n"));

    // Binary (.bin) files with NUL bytes — same size, one byte differs.
    support::write_file(&left, "data.bin", &[0x00, 0x01, 0x02, 0x00, 0xFF, 0x7F]);
    support::write_file(&right, "data.bin", &[0x00, 0x01, 0x02, 0x00, 0xFE, 0x7F]);

    (base, left, right)
}

#[test]
fn detect_encoding_recognizes_all_families() {
    assert_eq!(detect_encoding(b"plain ascii"), Encoding::Utf8);
    assert_eq!(detect_encoding(&[0xEF, 0xBB, 0xBF, b'a']), Encoding::Utf8);
    assert_eq!(detect_encoding(&utf16le("hello")), Encoding::Utf16Le);
    assert_eq!(
        detect_encoding(&[0xFE, 0xFF, 0x00, b'h', 0x00, b'i']),
        Encoding::Utf16Be
    );
    assert_eq!(
        detect_encoding(&[0x00, 0x01, 0x02, 0x00, 0xFF, 0x7F]),
        Encoding::Binary
    );
}

#[tokio::test]
async fn encodings_route_correctly_without_panics() {
    let (_base, left, right) = setup_trees();

    // With CRLF normalization: UTF-8 identical, UTF-16 identical (decoded +
    // normalized), binary differ (routed to raw comparison).
    let out = support::run_compare(&left, &right, crlf_options()).await;
    assert!(out.failure.is_none(), "compare failed: {:?}", out.failure);
    assert_eq!(out.rows.len(), 3);

    let by_path = |rel: &str| {
        out.rows
            .iter()
            .find(|r| r.relative_path == rel)
            .unwrap_or_else(|| panic!("missing row {rel}"))
            .status
    };
    assert_eq!(by_path("utf8.txt"), DirRowStatus::Identical);
    assert_eq!(by_path("utf16.txt"), DirRowStatus::Identical);
    assert_eq!(by_path("data.bin"), DirRowStatus::Modified);
}

#[tokio::test]
async fn identical_binary_files_are_identical() {
    let base = tempfile::tempdir().expect("tempdir");
    let left = base.path().join("left");
    let right = base.path().join("right");
    std::fs::create_dir_all(&left).expect("mkdir left");
    std::fs::create_dir_all(&right).expect("mkdir right");
    let bytes: Vec<u8> = vec![0x00, 0x01, 0x02, 0x00, 0xFF, 0x7F, 0x00];
    support::write_file(&left, "data.bin", &bytes);
    support::write_file(&right, "data.bin", &bytes);

    let out = support::run_compare(&left, &right, crlf_options()).await;
    assert!(out.failure.is_none());
    assert_eq!(out.rows[0].status, DirRowStatus::Identical);
}
