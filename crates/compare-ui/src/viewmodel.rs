//! Pure view-model helpers for the comparison views — changed-group
//! arithmetic, tab expansion and the copy-merge text operations behind the
//! gutter arrows (UI-04). No `egui` dependency.

use compare_core::{AlignedLine, ChangeType, InlineSpan, LineView, TextDiffOptions};

/// Contiguous run of non-`Equal` visual rows (`start..end`, row indices).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedGroup {
    pub rows: std::ops::Range<usize>,
    /// Dominant classification of the group (first non-equal row).
    pub change: ChangeType,
}

/// Precomputed render model of one file comparison.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileDiffModel {
    /// Ghost-aligned 1:1 lines (`lines[i]` = visual row i on BOTH panes).
    pub lines: Vec<AlignedLine>,
    /// Contiguous changed-row groups (gutter arrows / next-prev targets).
    pub groups: Vec<std::ops::Range<usize>>,
}

impl FileDiffModel {
    pub fn compute(left: &str, right: &str, options: &TextDiffOptions) -> Self {
        let lines = compare_core::aligned_line_diff(left, right, options);
        let groups = changed_group_ranges(&lines);
        Self { lines, groups }
    }

    pub fn group_count(&self) -> usize {
        self.groups.len()
    }
}

/// Collects contiguous ranges of non-`Equal` rows.
pub fn changed_group_ranges(lines: &[AlignedLine]) -> Vec<std::ops::Range<usize>> {
    let mut groups = Vec::new();
    let mut start: Option<usize> = None;
    for (i, line) in lines.iter().enumerate() {
        if line.change == ChangeType::Equal {
            if let Some(s) = start.take() {
                groups.push(s..i);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        groups.push(s..lines.len());
    }
    groups
}

/// Splits text into lines WITHOUT terminators, remembering whether the text
/// used CRLF and whether it ended with a newline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitText {
    pub lines: Vec<String>,
    pub crlf: bool,
    pub trailing_newline: bool,
}

pub fn split_text(text: &str) -> SplitText {
    let crlf = text.contains("\r\n");
    let trailing_newline = text.ends_with('\n');
    let lines: Vec<String> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .map(str::to_string)
        // "a\n" splits into ["a", ""] — drop the phantom last empty piece
        // only when the file ended with a newline.
        .collect();
    let lines = if trailing_newline {
        lines[..lines.len() - 1].to_vec()
    } else {
        lines
    };
    SplitText {
        lines,
        crlf,
        trailing_newline,
    }
}

pub fn join_text(split: &SplitText) -> String {
    let term = if split.crlf { "\r\n" } else { "\n" };
    let mut out = split.lines.join(term);
    if split.trailing_newline && !out.is_empty() {
        out.push_str(term);
    }
    out
}

/// View of one side of an aligned row (`left == true` → the left pane).
fn view_of(row: &AlignedLine, left: bool) -> Option<&LineView> {
    if left {
        row.left.as_ref()
    } else {
        row.right.as_ref()
    }
}

/// Applies a gutter copy of changed `group` (row range in `lines`).
///
/// The TARGET text is reconstructed from the aligned rows: the contiguous
/// span of target rows covered by the group is replaced by the source
/// rows' content (deletion rows vanish; mixed insert/delete groups come
/// out in source order). A group with no target rows at all is a pure
/// insertion spliced after the nearest existing target line above it.
///
/// `to_right == true` copies left → right, otherwise right → left.
/// Returns `(new_left_text, new_right_text)` — only the target side
/// differs from the input; `None` when the group carries nothing to copy.
pub fn copy_group(
    lines: &[AlignedLine],
    group: std::ops::Range<usize>,
    to_right: bool,
    left_text: &str,
    right_text: &str,
) -> Option<(String, String)> {
    if group.start >= group.end || group.end > lines.len() {
        return None;
    }
    let dst_text = if to_right { right_text } else { left_text };

    let source: Vec<&str> = lines[group.clone()]
        .iter()
        .filter_map(|row| view_of(row, to_right).map(|view| view.text.as_str()))
        .collect();
    let target_rows: Vec<Option<usize>> = lines[group.clone()]
        .iter()
        .map(|row| view_of(row, !to_right).map(|view| view.line_number))
        .collect();

    let mut split = split_text(dst_text);
    let first = target_rows.iter().flatten().copied().min().map(|n| n - 1);
    let last = target_rows.iter().flatten().copied().max().map(|n| n - 1);

    if let (Some(first), Some(last)) = (first, last) {
        let tail = split.lines.split_off(last + 1);
        split.lines.truncate(first);
        split
            .lines
            .extend(source.iter().map(|text| (*text).to_string()));
        split.lines.extend(tail);
    } else {
        let after = nearest_target_line_above(lines, group.start, to_right);
        splice_insert(&mut split.lines, after, &source);
    }

    let new_dst = join_text(&split);
    Some(if to_right {
        (left_text.to_string(), new_dst)
    } else {
        (new_dst, right_text.to_string())
    })
}

/// 0-based index of the nearest existing target line above visual `row`
/// (pure insertions splice right after it); `None` when there is none,
/// i.e. the insertion belongs at the very top.
fn nearest_target_line_above(lines: &[AlignedLine], row: usize, to_right: bool) -> Option<usize> {
    (0..row.min(lines.len())).rev().find_map(|i| {
        let view = if to_right {
            lines[i].right.as_ref()
        } else {
            lines[i].left.as_ref()
        };
        view.map(|v| v.line_number.saturating_sub(1))
    })
}

fn splice_insert(lines: &mut Vec<String>, after_index: Option<usize>, source: &[&str]) {
    let at = after_index.map_or(0, |index| index + 1).min(lines.len());
    for (offset, text) in source.iter().enumerate() {
        lines.insert(at + offset, (*text).to_string());
    }
}

/// Rebuilds the tab-expansion-aware view of `text` and remaps inline
/// highlight spans from BYTE offsets in the original text to CHAR offsets
/// in the expanded text (CJK/multibyte safe).
pub fn expand_tabs_with_spans(
    text: &str,
    spans: &[InlineSpan],
    tabstop: usize,
) -> (String, Vec<InlineSpan>) {
    let mut expanded = String::with_capacity(text.len());
    let mut cols: Vec<usize> = Vec::with_capacity(text.chars().count() + 1);
    let mut col = 0usize;
    for c in text.chars() {
        cols.push(col);
        if c == '\t' {
            let next = (col / tabstop + 1) * tabstop;
            while col < next {
                expanded.push(' ');
                col += 1;
            }
        } else {
            expanded.push(c);
            col += 1;
        }
    }
    cols.push(col);
    let mapped = spans
        .iter()
        .map(|span| InlineSpan {
            start: cols[byte_index_to_char_index(text, span.start).min(cols.len() - 1)],
            end: cols[byte_index_to_char_index(text, span.end).min(cols.len() - 1)],
        })
        .filter(|span| span.end > span.start)
        .collect();
    (expanded, mapped)
}

/// Converts a BYTE offset in `text` to a CHAR index (clamped).
pub fn byte_index_to_char_index(text: &str, byte: usize) -> usize {
    match text.get(..byte) {
        Some(prefix) => prefix.chars().count(),
        None => text.chars().count(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use compare_core::{ChangeType, LineView};

    fn row(left: Option<&str>, right: Option<&str>, n_left: usize, n_right: usize) -> AlignedLine {
        AlignedLine {
            left: left.map(|t| LineView {
                line_number: n_left,
                text: t.to_string(),
            }),
            right: right.map(|t| LineView {
                line_number: n_right,
                text: t.to_string(),
            }),
            change: match (left.is_some(), right.is_some()) {
                (true, true) => ChangeType::Modified,
                (true, false) => ChangeType::Deleted,
                (false, true) => ChangeType::Inserted,
                (false, false) => ChangeType::Equal,
            },
            left_inline: Vec::new(),
            right_inline: Vec::new(),
        }
    }

    #[test]
    fn copy_to_right_replaces_span() {
        let lines = vec![
            row(Some("old"), Some("new"), 1, 1),
            row(Some("same"), Some("same"), 2, 2),
        ];
        let (l, r) = copy_group(&lines, 0..1, true, "old\nsame\n", "new\nsame\n").unwrap();
        assert_eq!(r, "old\nsame\n");
        assert_eq!(l, "old\nsame\n");
    }

    #[test]
    fn copy_pure_insertion_splices_after_nearest_target_line() {
        // Visual: [same][left-only a][left-only b][same]
        let lines = vec![
            row(Some("same"), Some("same"), 1, 1),
            row(Some("a"), None, 2, 0),
            row(Some("b"), None, 3, 0),
            row(Some("tail"), Some("tail"), 4, 2),
        ];
        let (l, r) = copy_group(&lines, 1..3, true, "same\na\nb\ntail\n", "same\ntail\n").unwrap();
        assert_eq!(r, "same\na\nb\ntail\n");
        assert_eq!(l, "same\na\nb\ntail\n");
    }

    #[test]
    fn copy_to_left_is_mirror() {
        let lines = vec![row(Some("new"), Some("old"), 1, 1)];
        let (l, r) = copy_group(&lines, 0..1, false, "new\n", "old\n").unwrap();
        assert_eq!(l, "old\n");
        assert_eq!(r, "old\n");
    }

    #[test]
    fn copy_preserves_target_crlf_and_trailing_newline() {
        let lines = vec![row(Some("x"), Some("y"), 1, 1)];
        let (_, r) = copy_group(&lines, 0..1, true, "x\n", "y\r\n").unwrap();
        assert_eq!(r, "x\r\n");
    }

    #[test]
    fn copy_deletion_removes_target_rows() {
        // Left has 2 lines where right has 1 (visual rows 1,2): copying
        // left→right replaces right's row with BOTH lines.
        let lines = vec![
            row(Some("l1"), Some("r1"), 1, 1),
            row(Some("l2"), None, 2, 0),
        ];
        let (_, r) = copy_group(&lines, 0..2, true, "l1\nl2\n", "r1\n").unwrap();
        assert_eq!(r, "l1\nl2\n");
    }

    #[test]
    fn expand_tabs_maps_spans_and_pads_columns() {
        let text = "\tabc";
        let spans = vec![InlineSpan { start: 1, end: 4 }];
        let (expanded, mapped) = expand_tabs_with_spans(text, &spans, 4);
        assert_eq!(expanded, "    abc");
        assert_eq!(mapped, vec![InlineSpan { start: 4, end: 7 }]);
        let (expanded, mapped) =
            expand_tabs_with_spans("a\tb", &[InlineSpan { start: 2, end: 3 }], 4);
        assert_eq!(expanded, "a   b");
        assert_eq!(mapped, vec![InlineSpan { start: 4, end: 5 }]);
    }

    #[test]
    fn byte_index_handles_multibyte_and_clamps() {
        let text = "한글abc";
        assert_eq!(byte_index_to_char_index(text, 0), 0);
        assert_eq!(byte_index_to_char_index(text, 3), 1);
        assert_eq!(byte_index_to_char_index(text, 6), 2);
        assert_eq!(byte_index_to_char_index(text, 9), 5);
        assert_eq!(byte_index_to_char_index(text, 999), 5);
    }
}
