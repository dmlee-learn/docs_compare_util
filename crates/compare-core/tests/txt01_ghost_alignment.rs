//! TXT-01: ghost-line 1:1 alignment invariant — the aligned left and right
//! visual line arrays always have the exact same total length.

use compare_core::aligned_line_diff;
use compare_core::models::{ChangeType, TextDiffOptions};

fn count(lines: &[compare_core::AlignedLine], side_left: bool) -> usize {
    lines
        .iter()
        .filter(|l| {
            if side_left {
                l.left.is_some()
            } else {
                l.right.is_some()
            }
        })
        .count()
}

#[test]
fn insert_in_middle_and_delete_at_end_stay_aligned() {
    // Left: 10 lines. Right: 3 inserted after L5, last 2 deleted.
    let left: String = (1..=10).map(|i| format!("L{i}\n")).collect();
    let mut right_lines: Vec<String> = Vec::new();
    for i in 1..=5 {
        right_lines.push(format!("L{i}"));
    }
    for x in 1..=3 {
        right_lines.push(format!("X{x}"));
    }
    for i in 6..=8 {
        right_lines.push(format!("L{i}"));
    }
    let right = right_lines.join("\n") + "\n";

    let lines = aligned_line_diff(&left, &right, &TextDiffOptions::default());

    // Core invariant: identical total visual length on both sides
    // (10 real left lines + 3 ghosts = 13 rows = 11 real right lines + 2
    // ghosts). Deleted L9/L10 still render on the left; the right side gets
    // ghost rows for them.
    assert_eq!(lines.len(), 13);
    assert_eq!(count(&lines, true), 10);
    assert_eq!(count(&lines, false), 11);
    assert_eq!(count(&lines, false) - count(&lines, true), 1); // 3 inserted, 2 deleted

    // Ghost placeholders always carry content on the opposite side.
    for line in &lines {
        assert!(line.left.is_some() || line.right.is_some());
        match line.change {
            ChangeType::Inserted => {
                assert!(line.left.is_none() && line.right.is_some());
            }
            ChangeType::Deleted => {
                assert!(line.right.is_none() && line.left.is_some());
            }
            _ => {}
        }
    }
    // The 3 right-only rows are exactly the inserted X lines.
    let inserted: Vec<String> = lines
        .iter()
        .filter(|l| l.change == ChangeType::Inserted)
        .map(|l| l.right.as_ref().map(|v| v.text.clone()).unwrap_or_default())
        .collect();
    assert_eq!(inserted, vec!["X1", "X2", "X3"]);
    // Deleted L9/L10 appear as ghost rows.
    let deleted: Vec<String> = lines
        .iter()
        .filter(|l| l.change == ChangeType::Deleted)
        .map(|l| l.left.as_ref().map(|v| v.text.clone()).unwrap_or_default())
        .collect();
    assert_eq!(deleted, vec!["L9", "L10"]);
}

#[test]
fn empty_versus_content_produces_full_ghost_block() {
    let lines = aligned_line_diff("", "a\nb\n", &TextDiffOptions::default());
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|l| l.left.is_none() && l.right.is_some()));
}

#[test]
fn identical_files_have_no_ghosts() {
    let lines = aligned_line_diff("a\nb\n", "a\nb\n", &TextDiffOptions::default());
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|l| l.left.is_some() && l.right.is_some()));
}

#[test]
fn whitespace_rules_still_align_lengths() {
    let options = TextDiffOptions {
        rules: compare_core::models::CompareRules {
            ignore_crlf: true,
            ignore_whitespace: true,
        },
        ..TextDiffOptions::default()
    };
    let lines = aligned_line_diff("a  b\r\nc\r\n", "a b\nc\n", &options);
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|l| l.change == ChangeType::Equal));
}
