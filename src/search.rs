use crate::{SpanStyle, StyledLine, StyledSpan};

/// One match, located by byte offsets into a wrapped line's `text()`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Match {
    pub line: usize,
    pub start: usize,
    pub end: usize,
}

/// A match on a single line, flagged when it is the active (current) match.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LineHit {
    pub start: usize,
    pub end: usize,
    pub current: bool,
}

/// All non-overlapping matches, left-to-right, in document order.
/// Smart-case: case-insensitive (ASCII) unless `query` contains an uppercase
/// character. An empty query returns no matches.
/// Unicode note: matching is byte-exact (no normalization); both the text and
/// the query are expected to use the same normalization form (NFC).
pub fn find_matches(lines: &[StyledLine], query: &str) -> Vec<Match> {
    if query.is_empty() {
        return Vec::new();
    }
    // A Unicode uppercase char forces case-sensitive mode; eq_ignore_ascii_case folds ASCII only.
    let case_sensitive = query.chars().any(char::is_uppercase);
    let mut matches = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        find_in_line(&line.text(), query, case_sensitive, index, &mut matches);
    }
    matches
}

/// Next match ordinal, wrapping around. `forward = false` goes backward.
/// Returns 0 for an empty match list.
pub fn next_index(current: usize, len: usize, forward: bool) -> usize {
    if len == 0 {
        return 0;
    }
    if forward {
        (current + 1) % len
    } else {
        (current + len - 1) % len
    }
}

/// Ordinal of the first match on or after `line`; wraps to 0 if none is below.
/// Returns 0 for an empty match list.
pub fn first_match_at_or_after(matches: &[Match], line: usize) -> usize {
    matches
        .iter()
        .position(|found| found.line >= line)
        .unwrap_or(0)
}

/// Returns a copy of `line` with `hits` restyled: `match_style` for every hit,
/// `current_style` for the hit whose `current` flag is set. Other span attributes
/// (bold/italic/code) are preserved; `dim` is cleared for contrast. A line with no
/// hits is returned unchanged.
///
/// `color` and `background` come from the supplied style (replacing the span's own);
/// only bold/italic/code are preserved. `hits` must be non-overlapping and sorted by
/// ascending `start`, as produced by `find_matches`.
pub fn highlight_line(
    line: &StyledLine,
    hits: &[LineHit],
    match_style: SpanStyle,
    current_style: SpanStyle,
) -> StyledLine {
    if hits.is_empty() {
        return line.clone();
    }

    let mut spans = Vec::new();
    let mut span_start = 0;

    for span in &line.spans {
        let span_end = span_start + span.text.len();
        let mut cursor = span_start;

        while cursor < span_end {
            if let Some(hit) = hits.iter().find(|hit| hit.start <= cursor && cursor < hit.end) {
                let segment_end = hit.end.min(span_end);
                let style = highlight_span_style(span.style, hit.current, match_style, current_style);
                push_segment(&mut spans, &span.text, span_start, cursor, segment_end, style);
                cursor = segment_end;
            } else {
                let segment_end = hits
                    .iter()
                    .map(|hit| hit.start)
                    .filter(|&start| start > cursor)
                    .min()
                    .unwrap_or(span_end)
                    .min(span_end);
                push_segment(&mut spans, &span.text, span_start, cursor, segment_end, span.style);
                cursor = segment_end;
            }
        }

        span_start = span_end;
    }

    StyledLine { spans }
}

fn push_segment(
    spans: &mut Vec<StyledSpan>,
    span_text: &str,
    span_start: usize,
    from: usize,
    to: usize,
    style: SpanStyle,
) {
    if to <= from {
        return;
    }
    spans.push(StyledSpan {
        text: span_text[from - span_start..to - span_start].to_string(),
        style,
    });
}

fn highlight_span_style(
    base: SpanStyle,
    current: bool,
    match_style: SpanStyle,
    current_style: SpanStyle,
) -> SpanStyle {
    let overlay = if current { current_style } else { match_style };
    SpanStyle {
        bold: base.bold,
        italic: base.italic,
        code: base.code,
        dim: false,
        color: overlay.color,
        background: overlay.background,
    }
}

fn find_in_line(
    text: &str,
    query: &str,
    case_sensitive: bool,
    line: usize,
    out: &mut Vec<Match>,
) {
    let query_len = query.len();
    let mut next_allowed = 0;
    for (start, _) in text.char_indices() {
        if start < next_allowed {
            continue;
        }
        let end = start + query_len;
        if end > text.len() || !text.is_char_boundary(end) {
            continue;
        }
        let window = &text[start..end];
        let matched = if case_sensitive {
            window == query
        } else {
            window.eq_ignore_ascii_case(query)
        };
        if matched {
            out.push(Match { line, start, end });
            next_allowed = end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AnsiColor, SpanStyle, StyledLine, StyledSpan};

    fn line(text: &str) -> StyledLine {
        StyledLine::plain(text)
    }

    #[test]
    fn finds_single_substring() {
        let lines = vec![line("the quick brown fox")];
        assert_eq!(
            find_matches(&lines, "quick"),
            vec![Match { line: 0, start: 4, end: 9 }]
        );
    }

    #[test]
    fn finds_multiple_non_overlapping_hits_on_one_line() {
        let lines = vec![line("ababab")];
        assert_eq!(
            find_matches(&lines, "ab"),
            vec![
                Match { line: 0, start: 0, end: 2 },
                Match { line: 0, start: 2, end: 4 },
                Match { line: 0, start: 4, end: 6 },
            ]
        );
    }

    #[test]
    fn finds_hits_across_lines_in_document_order() {
        let lines = vec![line("alpha"), line("beta alpha")];
        assert_eq!(
            find_matches(&lines, "alpha"),
            vec![
                Match { line: 0, start: 0, end: 5 },
                Match { line: 1, start: 5, end: 10 },
            ]
        );
    }

    #[test]
    fn smart_case_lowercase_query_is_case_insensitive() {
        let lines = vec![line("Foo FOO foo")];
        assert_eq!(find_matches(&lines, "foo").len(), 3);
    }

    #[test]
    fn smart_case_uppercase_query_is_case_sensitive() {
        let lines = vec![line("Foo FOO foo")];
        assert_eq!(
            find_matches(&lines, "FOO"),
            vec![Match { line: 0, start: 4, end: 7 }]
        );
    }

    #[test]
    fn empty_query_finds_nothing() {
        assert!(find_matches(&[line("anything")], "").is_empty());
    }

    #[test]
    fn no_match_returns_empty() {
        assert!(find_matches(&[line("hello")], "zzz").is_empty());
    }

    #[test]
    fn offsets_are_valid_with_multibyte_characters() {
        let lines = vec![line("café résumé")];
        let matches = find_matches(&lines, "résumé");
        assert_eq!(matches.len(), 1);
        let found = matches[0];
        assert_eq!(&lines[0].text()[found.start..found.end], "résumé");
    }

    #[test]
    fn next_index_wraps_forward() {
        assert_eq!(next_index(0, 3, true), 1);
        assert_eq!(next_index(2, 3, true), 0);
    }

    #[test]
    fn next_index_wraps_backward() {
        assert_eq!(next_index(0, 3, false), 2);
        assert_eq!(next_index(2, 3, false), 1);
    }

    #[test]
    fn next_index_empty_is_zero() {
        assert_eq!(next_index(0, 0, true), 0);
    }

    #[test]
    fn first_match_at_or_after_finds_match_below_line() {
        let matches = vec![
            Match { line: 2, start: 0, end: 1 },
            Match { line: 5, start: 0, end: 1 },
        ];
        assert_eq!(first_match_at_or_after(&matches, 3), 1);
    }

    #[test]
    fn first_match_at_or_after_wraps_when_none_below() {
        let matches = vec![
            Match { line: 1, start: 0, end: 1 },
            Match { line: 2, start: 0, end: 1 },
        ];
        assert_eq!(first_match_at_or_after(&matches, 9), 0);
    }

    #[test]
    fn first_match_at_or_after_empty_list_is_zero() {
        assert_eq!(first_match_at_or_after(&[], 0), 0);
    }

    fn match_style() -> SpanStyle {
        SpanStyle {
            background: Some(AnsiColor::Yellow),
            ..SpanStyle::default()
        }
    }

    fn current_style() -> SpanStyle {
        SpanStyle {
            background: Some(AnsiColor::Green),
            ..SpanStyle::default()
        }
    }

    #[test]
    fn highlight_no_hits_returns_line_unchanged() {
        let original = StyledLine::plain("unchanged");
        let result = highlight_line(&original, &[], match_style(), current_style());
        assert_eq!(result, original);
    }

    #[test]
    fn highlight_hit_in_middle_splits_three_ways() {
        let original = StyledLine::plain("abc DEF ghi");
        let hits = vec![LineHit { start: 4, end: 7, current: true }];
        let result = highlight_line(&original, &hits, match_style(), current_style());
        let texts: Vec<&str> = result.spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(texts, vec!["abc ", "DEF", " ghi"]);
        assert_eq!(result.spans[1].style.background, Some(AnsiColor::Green));
    }

    #[test]
    fn highlight_hit_at_line_start() {
        let original = StyledLine::plain("match rest");
        let hits = vec![LineHit { start: 0, end: 5, current: false }];
        let result = highlight_line(&original, &hits, match_style(), current_style());
        let texts: Vec<&str> = result.spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(texts, vec!["match", " rest"]);
        assert_eq!(result.spans[0].style.background, Some(AnsiColor::Yellow));
    }

    #[test]
    fn highlight_hit_spanning_two_spans() {
        let original = StyledLine {
            spans: vec![
                StyledSpan { text: "foo".to_string(), style: SpanStyle::default() },
                StyledSpan { text: "bar".to_string(), style: SpanStyle::default() },
            ],
        };
        // text is "foobar"; hit "obar" spans the boundary at byte 3.
        let hits = vec![LineHit { start: 2, end: 6, current: false }];
        let result = highlight_line(&original, &hits, match_style(), current_style());
        let texts: Vec<&str> = result.spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(texts, vec!["fo", "o", "bar"]);
        assert_eq!(result.spans[1].style.background, Some(AnsiColor::Yellow));
        assert_eq!(result.spans[2].style.background, Some(AnsiColor::Yellow));
    }

    #[test]
    fn highlight_marks_current_and_other_hits_distinctly() {
        let original = StyledLine::plain("foo and foo");
        // Two hits for "foo": the second is the current one.
        let hits = vec![
            LineHit { start: 0, end: 3, current: false },
            LineHit { start: 8, end: 11, current: true },
        ];
        let result = highlight_line(&original, &hits, match_style(), current_style());
        let texts: Vec<&str> = result.spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(texts, vec!["foo", " and ", "foo"]);
        assert_eq!(result.spans[0].style.background, Some(AnsiColor::Yellow));
        assert_eq!(result.spans[1].style.background, None);
        assert_eq!(result.spans[2].style.background, Some(AnsiColor::Green));
    }

    #[test]
    fn highlight_hit_at_line_end() {
        let original = StyledLine::plain("see foo");
        let hits = vec![LineHit { start: 4, end: 7, current: false }];
        let result = highlight_line(&original, &hits, match_style(), current_style());
        let texts: Vec<&str> = result.spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(texts, vec!["see ", "foo"]);
        assert_eq!(result.spans[1].style.background, Some(AnsiColor::Yellow));
    }
}
