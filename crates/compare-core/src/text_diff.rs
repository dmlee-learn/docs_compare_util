//! Text diffing: line-level 1:1 ghost-line alignment, inline character
//! highlighting, encoding detection and rule-based normalization (Tier 3).
//!
//! The alignment output ([`AlignedLine`]) always has the same total visual
//! height on both sides: rows missing on one side carry `None` there so the
//! UI can render a ghost/phantom blank line at the same Y coordinate.

use std::ops::Range;

use similar::{capture_diff_slices, Algorithm, DiffTag, TextDiff};

use crate::models::{
    AlignedLine, ChangeType, CompareRules, DiffAlgorithm, DiffHunk, InlineSpan, LineView,
    TextDiffOptions,
};

/// Maximum byte count used by the encoding detection heuristics.
pub const DETECT_SAMPLE: usize = 4096;

/// Encodings recognized by [`detect_encoding`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// UTF-8 (with or without BOM).
    Utf8,
    /// UTF-16 little endian (with or without BOM).
    Utf16Le,
    /// UTF-16 big endian (with or without BOM).
    Utf16Be,
    /// Not decodable as text with confidence — route to binary diff.
    Binary,
}

impl From<DiffAlgorithm> for Algorithm {
    fn from(value: DiffAlgorithm) -> Self {
        match value {
            DiffAlgorithm::Myers => Algorithm::Myers,
            DiffAlgorithm::Patience => Algorithm::Patience,
            DiffAlgorithm::Histogram => Algorithm::Histogram,
        }
    }
}

/// One input line: display text + normalized comparison key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineEntry {
    /// Original line content with the line terminator stripped
    /// (a trailing `\r` of a `\r\n` terminator is stripped for display).
    pub text: String,
    /// Key used for diffing. With rules off this preserves the raw bytes
    /// (including a `\r`); with rules active it is normalized. A `\n` is
    /// appended when the line was terminated so "no final newline" compares
    /// as a difference.
    pub key: String,
}

/// Splits text into [`LineEntry`]s.
///
/// * `"a\nb\n"` → `["a" (terminated), "b" (terminated)]`
/// * `"a\nb"`   → `["a" (terminated), "b" (unterminated)]`
/// * `""`       → `[]` (empty file has no lines)
pub fn split_line_entries(text: &str, rules: &CompareRules) -> Vec<LineEntry> {
    if text.is_empty() {
        return Vec::new();
    }
    let ends_with_nl = text.ends_with('\n');
    let mut pieces: Vec<&str> = text.split('\n').collect();
    if ends_with_nl {
        // The final empty piece produced by a trailing terminator is an
        // artifact, not an empty last line.
        pieces.pop();
    }
    let mut out = Vec::with_capacity(pieces.len());
    for (index, piece) in pieces.iter().enumerate() {
        let has_nl = index + 1 < pieces.len() || ends_with_nl;
        let display = piece.strip_suffix('\r').unwrap_or(piece);
        let key = format!(
            "{}{}",
            rules.normalize_line(piece),
            if has_nl { "\n" } else { "" }
        );
        out.push(LineEntry {
            text: display.to_string(),
            key,
        });
    }
    out
}

/// Detects the text encoding of `bytes` (BOM first, then a NUL-byte parity
/// heuristic over a sample; anything not confidently text is
/// [`Encoding::Binary`]).
pub fn detect_encoding(bytes: &[u8]) -> Encoding {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Encoding::Utf8;
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return Encoding::Utf16Le;
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return Encoding::Utf16Be;
    }
    let sample = &bytes[..bytes.len().min(DETECT_SAMPLE)];
    let mut nul_even = 0usize;
    let mut nul_odd = 0usize;
    for (index, byte) in sample.iter().enumerate() {
        if *byte == 0 {
            if index % 2 == 0 {
                nul_even += 1;
            } else {
                nul_odd += 1;
            }
        }
    }
    if nul_even + nul_odd == 0 {
        return Encoding::Utf8;
    }
    if nul_odd >= nul_even && nul_odd > 0 && printable_ratio_utf16(sample, true) {
        return Encoding::Utf16Le;
    }
    if nul_even >= nul_odd && nul_even > 0 && printable_ratio_utf16(sample, false) {
        return Encoding::Utf16Be;
    }
    Encoding::Binary
}

/// Checks whether `sample` decodes as UTF-16 (given endianness) into
/// mostly-printable text (≥ 90% non-control characters).
fn printable_ratio_utf16(sample: &[u8], little: bool) -> bool {
    let even_len = sample.len() - (sample.len() & 1);
    if even_len == 0 {
        return false;
    }
    let units = sample[..even_len].as_chunks::<2>().0.iter().map(|pair| {
        if little {
            u16::from_le_bytes(*pair)
        } else {
            u16::from_be_bytes(*pair)
        }
    });
    let mut total = 0usize;
    let mut printable = 0usize;
    for decoded in char::decode_utf16(units) {
        let c = decoded.unwrap_or('\u{FFFD}');
        total += 1;
        if !c.is_control() || c == '\n' || c == '\r' || c == '\t' {
            printable += 1;
        }
    }
    total > 0 && printable * 10 >= total * 9
}

/// Detects the encoding and decodes the whole buffer lossily (BOM stripped).
/// Binary input yields an empty string — callers must check the returned
/// [`Encoding`] and route binary data to [`crate::binary_diff`] instead.
pub fn decode_lossy(bytes: &[u8]) -> (Encoding, String) {
    let encoding = detect_encoding(bytes);
    if encoding == Encoding::Binary {
        return (encoding, String::new());
    }
    let skip = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        2
    } else {
        0
    };
    let body = &bytes[skip..];
    let text = match encoding {
        Encoding::Utf8 => String::from_utf8_lossy(body).into_owned(),
        Encoding::Utf16Le => decode_utf16_lossy(body, true),
        Encoding::Utf16Be => decode_utf16_lossy(body, false),
        Encoding::Binary => String::new(),
    };
    (encoding, text)
}

fn decode_utf16_lossy(bytes: &[u8], little: bool) -> String {
    let even_len = bytes.len() - (bytes.len() & 1);
    let units = bytes[..even_len].as_chunks::<2>().0.iter().map(|pair| {
        if little {
            u16::from_le_bytes(*pair)
        } else {
            u16::from_be_bytes(*pair)
        }
    });
    let mut out = String::with_capacity(even_len / 2);
    for decoded in char::decode_utf16(units) {
        out.push(decoded.unwrap_or('\u{FFFD}'));
    }
    out
}

/// Computes the full 1:1 aligned line sequence between `left` and `right`.
///
/// Every returned [`AlignedLine`] occupies exactly one visual row on each
/// side; the side without content carries `None` (ghost line).
pub fn aligned_line_diff(left: &str, right: &str, options: &TextDiffOptions) -> Vec<AlignedLine> {
    let left_entries = split_line_entries(left, &options.rules);
    let right_entries = split_line_entries(right, &options.rules);
    let left_keys: Vec<&str> = left_entries.iter().map(|e| e.key.as_str()).collect();
    let right_keys: Vec<&str> = right_entries.iter().map(|e| e.key.as_str()).collect();
    let ops = capture_diff_slices(options.algorithm.into(), &left_keys, &right_keys);

    let mut out = Vec::new();
    for op in ops {
        let old = op.old_range();
        let new = op.new_range();
        match op.tag() {
            DiffTag::Equal => {
                for i in 0..old.len() {
                    out.push(AlignedLine {
                        left: Some(line_view(&left_entries[old.start + i], old.start + i)),
                        right: Some(line_view(&right_entries[new.start + i], new.start + i)),
                        change: ChangeType::Equal,
                        left_inline: Vec::new(),
                        right_inline: Vec::new(),
                    });
                }
            }
            DiffTag::Delete => {
                for i in old.clone() {
                    out.push(AlignedLine {
                        left: Some(line_view(&left_entries[i], i)),
                        right: None,
                        change: ChangeType::Deleted,
                        left_inline: Vec::new(),
                        right_inline: Vec::new(),
                    });
                }
            }
            DiffTag::Insert => {
                for i in new.clone() {
                    out.push(AlignedLine {
                        left: None,
                        right: Some(line_view(&right_entries[i], i)),
                        change: ChangeType::Inserted,
                        left_inline: Vec::new(),
                        right_inline: Vec::new(),
                    });
                }
            }
            DiffTag::Replace => {
                let paired = old.len().min(new.len());
                for i in 0..paired {
                    let li = old.start + i;
                    let ri = new.start + i;
                    let (left_inline, right_inline) = if options.inline {
                        inline_spans(&left_entries[li].text, &right_entries[ri].text)
                    } else {
                        (Vec::new(), Vec::new())
                    };
                    out.push(AlignedLine {
                        left: Some(line_view(&left_entries[li], li)),
                        right: Some(line_view(&right_entries[ri], ri)),
                        change: ChangeType::Modified,
                        left_inline,
                        right_inline,
                    });
                }
                for (i, entry) in left_entries
                    .iter()
                    .enumerate()
                    .take(old.end)
                    .skip(old.start + paired)
                {
                    out.push(AlignedLine {
                        left: Some(line_view(entry, i)),
                        right: None,
                        change: ChangeType::Deleted,
                        left_inline: Vec::new(),
                        right_inline: Vec::new(),
                    });
                }
                for (i, entry) in right_entries
                    .iter()
                    .enumerate()
                    .take(new.end)
                    .skip(new.start + paired)
                {
                    out.push(AlignedLine {
                        left: None,
                        right: Some(line_view(entry, i)),
                        change: ChangeType::Inserted,
                        left_inline: Vec::new(),
                        right_inline: Vec::new(),
                    });
                }
            }
        }
    }
    out
}

fn line_view(entry: &LineEntry, index: usize) -> LineView {
    LineView {
        line_number: index + 1,
        text: entry.text.clone(),
    }
}

/// Computes inline character-level highlight spans for one `Modified` pair.
fn inline_spans(left_text: &str, right_text: &str) -> (Vec<InlineSpan>, Vec<InlineSpan>) {
    let diff = TextDiff::from_chars(left_text, right_text);
    let mut left_spans = Vec::new();
    let mut right_spans = Vec::new();
    for op in diff.ops() {
        let (tag, old, new) = op.as_tag_tuple();
        match tag {
            DiffTag::Equal => {}
            DiffTag::Delete => left_spans.push(InlineSpan {
                start: old.start,
                end: old.end,
            }),
            DiffTag::Insert => right_spans.push(InlineSpan {
                start: new.start,
                end: new.end,
            }),
            DiffTag::Replace => {
                left_spans.push(InlineSpan {
                    start: old.start,
                    end: old.end,
                });
                right_spans.push(InlineSpan {
                    start: new.start,
                    end: new.end,
                });
            }
        }
    }
    (left_spans, right_spans)
}

/// Groups changed lines into [`DiffHunk`]s with `context` lines of padding
/// (like unified diff hunks).
pub fn diff_hunks(
    left: &str,
    right: &str,
    options: &TextDiffOptions,
    context: usize,
) -> Vec<DiffHunk> {
    let left_entries = split_line_entries(left, &options.rules);
    let right_entries = split_line_entries(right, &options.rules);
    let left_keys: Vec<&str> = left_entries.iter().map(|e| e.key.as_str()).collect();
    let right_keys: Vec<&str> = right_entries.iter().map(|e| e.key.as_str()).collect();
    let ops = capture_diff_slices(options.algorithm.into(), &left_keys, &right_keys);

    // Collect non-equal ops, merging nearby ones into groups.
    let mut groups: Vec<(Range<usize>, Range<usize>)> = Vec::new();
    for op in &ops {
        if op.tag() == DiffTag::Equal {
            continue;
        }
        let old = op.old_range();
        let new = op.new_range();
        match groups.last_mut() {
            Some((po, pn))
                if old.start.saturating_sub(po.end) <= context * 2
                    && new.start.saturating_sub(pn.end) <= context * 2 =>
            {
                po.end = po.end.max(old.end);
                pn.end = pn.end.max(new.end);
            }
            _ => groups.push((old, new)),
        }
    }

    let mut hunks = Vec::new();
    for (old_group, new_group) in groups {
        let lstart = old_group.start.saturating_sub(context);
        let lend = (old_group.end + context).min(left_entries.len());
        let rstart = new_group.start.saturating_sub(context);
        let rend = (new_group.end + context).min(right_entries.len());
        let left_lines: Vec<String> = left_entries[lstart..lend]
            .iter()
            .map(|e| e.text.clone())
            .collect();
        let right_lines: Vec<String> = right_entries[rstart..rend]
            .iter()
            .map(|e| e.text.clone())
            .collect();
        let change = if old_group.is_empty() {
            ChangeType::Inserted
        } else if new_group.is_empty() {
            ChangeType::Deleted
        } else {
            ChangeType::Modified
        };
        let (left_inline, right_inline) = if options.inline && change == ChangeType::Modified {
            hunk_inline_spans(
                &left_entries[old_group.clone()],
                &right_entries[new_group.clone()],
            )
        } else {
            (Vec::new(), Vec::new())
        };
        hunks.push(DiffHunk {
            left_start: if left_lines.is_empty() {
                None
            } else {
                Some(lstart + 1)
            },
            left_lines,
            right_start: if right_lines.is_empty() {
                None
            } else {
                Some(rstart + 1)
            },
            right_lines,
            change,
            left_inline,
            right_inline,
        });
    }
    hunks
}

/// Flattens per-line inline spans of a `Modified` group into offsets relative
/// to the lines joined by `\n`.
fn hunk_inline_spans(
    left: &[LineEntry],
    right: &[LineEntry],
) -> (Vec<InlineSpan>, Vec<InlineSpan>) {
    let paired = left.len().min(right.len());
    let (mut left_offset, mut right_offset) = (0usize, 0usize);
    let (mut left_spans, mut right_spans) = (Vec::new(), Vec::new());
    for i in 0..paired {
        let (lspans, rspans) = inline_spans(&left[i].text, &right[i].text);
        for s in lspans {
            left_spans.push(InlineSpan {
                start: s.start + left_offset,
                end: s.end + left_offset,
            });
        }
        for s in rspans {
            right_spans.push(InlineSpan {
                start: s.start + right_offset,
                end: s.end + right_offset,
            });
        }
        // +1 accounts for the join separator.
        left_offset += left[i].text.len() + 1;
        right_offset += right[i].text.len() + 1;
    }
    (left_spans, right_spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> TextDiffOptions {
        TextDiffOptions::default()
    }

    #[test]
    fn split_handles_terminators_and_empty_input() {
        let rules = CompareRules::default();
        let entries = split_line_entries("a\nb\n", &rules);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].text, "a");
        assert_eq!(entries[1].text, "b");
        assert!(entries[0].key.ends_with('\n'));
        assert!(entries[1].key.ends_with('\n'));

        let entries = split_line_entries("a\nb", &rules);
        assert_eq!(entries.len(), 2);
        assert!(entries[0].key.ends_with('\n'));
        assert!(!entries[1].key.ends_with('\n'));

        assert!(split_line_entries("", &rules).is_empty());
        assert_eq!(split_line_entries("\n", &rules).len(), 1);
    }

    #[test]
    fn identical_inputs_produce_all_equal_rows() {
        let lines = aligned_line_diff("a\nb\nc\n", "a\nb\nc\n", &opts());
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().all(|l| l.change == ChangeType::Equal));
        assert!(lines.iter().all(|l| l.left.is_some() && l.right.is_some()));
    }

    #[test]
    fn insert_block_produces_ghost_rows_on_left() {
        let lines = aligned_line_diff("a\n", "a\nx\ny\nz\n", &opts());
        assert_eq!(lines.len(), 4);
        let ghosts: Vec<&AlignedLine> = lines.iter().filter(|l| l.left.is_none()).collect();
        assert_eq!(ghosts.len(), 3);
        assert!(ghosts.iter().all(|l| l.change == ChangeType::Inserted));
        assert!(ghosts.iter().all(|l| l.right.is_some()));
    }

    #[test]
    fn delete_block_produces_ghost_rows_on_right() {
        let lines = aligned_line_diff("a\nb\nc\n", "a\n", &opts());
        assert_eq!(lines.len(), 3);
        let ghosts: Vec<&AlignedLine> = lines.iter().filter(|l| l.right.is_none()).collect();
        assert_eq!(ghosts.len(), 2);
        assert!(ghosts.iter().all(|l| l.change == ChangeType::Deleted));
    }

    #[test]
    fn replace_pairs_modified_then_ghosts() {
        // 2 left lines replaced by 5 right lines → 2 Modified + 3 Inserted.
        let lines = aligned_line_diff("h1\nh2\n", "n1\nn2\nn3\nn4\nn5\n", &opts());
        assert_eq!(lines.len(), 5);
        assert_eq!(
            lines
                .iter()
                .filter(|l| l.change == ChangeType::Modified)
                .count(),
            2
        );
        assert_eq!(
            lines
                .iter()
                .filter(|l| l.change == ChangeType::Inserted)
                .count(),
            3
        );
    }

    #[test]
    fn missing_trailing_newline_is_a_difference() {
        let lines = aligned_line_diff("same", "same\n", &opts());
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].change, ChangeType::Modified);
    }

    #[test]
    fn crlf_difference_detected_only_without_rules() {
        let without = aligned_line_diff("a\r\nb\r\n", "a\nb\n", &opts());
        assert_eq!(without[0].change, ChangeType::Modified);

        let rules = CompareRules {
            ignore_crlf: true,
            ignore_whitespace: false,
        };
        let with = aligned_line_diff(
            "a\r\nb\r\n",
            "a\nb\n",
            &TextDiffOptions {
                rules,
                ..TextDiffOptions::default()
            },
        );
        assert_eq!(with.len(), 2);
        assert!(with.iter().all(|l| l.change == ChangeType::Equal));
    }

    #[test]
    fn inline_spans_only_on_modified_rows() {
        let lines = aligned_line_diff("keep\nlet x = 10;\n", "keep\nlet x = 20;\n", &opts());
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].change, ChangeType::Equal);
        assert!(lines[0].left_inline.is_empty() && lines[0].right_inline.is_empty());
        assert_eq!(lines[1].change, ChangeType::Modified);
        let left_covered: String = lines[1]
            .left_inline
            .iter()
            .map(|s| &lines[1].left.as_ref().expect("left").text[s.start..s.end])
            .collect();
        let right_covered: String = lines[1]
            .right_inline
            .iter()
            .map(|s| &lines[1].right.as_ref().expect("right").text[s.start..s.end])
            .collect();
        assert_eq!(left_covered, "1");
        assert_eq!(right_covered, "2");
    }

    #[test]
    fn hunks_carry_context_and_classification() {
        let left = "l1\nl2\nl3\nOLD\nl5\nl6\nl7\n";
        let right = "l1\nl2\nl3\nNEW\nl5\nl6\nl7\n";
        let hunks = diff_hunks(left, right, &opts(), 1);
        assert_eq!(hunks.len(), 1);
        let hunk = &hunks[0];
        assert_eq!(hunk.change, ChangeType::Modified);
        assert_eq!(hunk.left_start, Some(3));
        assert_eq!(hunk.left_lines, vec!["l3", "OLD", "l5"]);
        assert_eq!(hunk.right_lines, vec!["l3", "NEW", "l5"]);
    }

    #[test]
    fn hunks_empty_for_identical_text() {
        assert!(diff_hunks("a\nb\n", "a\nb\n", &opts(), 3).is_empty());
    }
}
