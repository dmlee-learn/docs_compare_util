//! TXT-02: inline character diff highlighting — `Modified` rows carry spans
//! isolating the exact differing characters (e.g. `10` vs `20`).

use compare_core::aligned_line_diff;
use compare_core::models::{ChangeType, TextDiffOptions};

fn covered_text(text: &str, spans: &[compare_core::models::InlineSpan]) -> String {
    spans
        .iter()
        .map(|s| &text[s.start..s.end])
        .collect::<Vec<_>>()
        .join("")
}

#[test]
fn modified_line_highlights_exactly_the_changed_characters() {
    let lines = aligned_line_diff(
        "let x = 10;\n",
        "let x = 20;\n",
        &TextDiffOptions::default(),
    );
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].change, ChangeType::Modified);

    let left_text = lines[0].left.as_ref().expect("left line").text.clone();
    let right_text = lines[0].right.as_ref().expect("right line").text.clone();
    assert_eq!(left_text, "let x = 10;");
    assert_eq!(right_text, "let x = 20;");

    assert!(!lines[0].left_inline.is_empty());
    assert!(!lines[0].right_inline.is_empty());
    assert_eq!(covered_text(&left_text, &lines[0].left_inline), "1");
    assert_eq!(covered_text(&right_text, &lines[0].right_inline), "2");

    // Spans are within bounds of their texts.
    for span in &lines[0].left_inline {
        assert!(span.end <= left_text.len());
        assert!(span.start < span.end);
    }
    for span in &lines[0].right_inline {
        assert!(span.end <= right_text.len());
        assert!(span.start < span.end);
    }
}

#[test]
fn equal_lines_have_no_inline_spans() {
    let lines = aligned_line_diff("same\n", "same\n", &TextDiffOptions::default());
    assert_eq!(lines[0].change, ChangeType::Equal);
    assert!(lines[0].left_inline.is_empty());
    assert!(lines[0].right_inline.is_empty());
}

#[test]
fn inline_computation_can_be_disabled() {
    let options = TextDiffOptions {
        inline: false,
        ..TextDiffOptions::default()
    };
    let lines = aligned_line_diff("let x = 10;\n", "let x = 20;\n", &options);
    assert_eq!(lines[0].change, ChangeType::Modified);
    assert!(lines[0].left_inline.is_empty());
    assert!(lines[0].right_inline.is_empty());
}

#[test]
fn ghost_rows_never_carry_inline_spans() {
    let lines = aligned_line_diff("a\n", "a\nnew line here\n", &TextDiffOptions::default());
    let inserted = lines
        .iter()
        .find(|l| l.change == ChangeType::Inserted)
        .expect("inserted");
    assert!(inserted.left.is_none());
    assert!(inserted.left_inline.is_empty());
    assert!(inserted.right_inline.is_empty());
}
