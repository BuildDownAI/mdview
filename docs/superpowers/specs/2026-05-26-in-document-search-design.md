# In-document search for mdview

**Date:** 2026-05-26
**Status:** Approved design
**Scope:** Add `less`-style in-document search to the terminal Markdown viewer.

## Goal

Let a reader search the rendered document with `/`, see every match highlighted, and
cycle through matches with `n`/`N` — the navigation behavior people already expect from
`less` and text editors.

## Decisions

- **Matching:** literal substring with **smart-case** — case-insensitive unless the query
  contains an uppercase letter, in which case it is case-sensitive. No regex, no new
  dependencies.
- **Highlight/navigation:** **all matches stay highlighted** while a search is active;
  the current match is highlighted distinctly. `n` advances, `N` goes back, both wrapping
  around the document. `Esc` clears the search.
- **What gets searched:** the **rendered, wrapped lines** — exactly what is on screen,
  including code, table cells, and link URLs (WYSIWYG). This is the `Vec<StyledLine>` that
  `wrap_lines` already produces every frame.

## Architecture

The existing split is preserved: the library crate (`src/lib.rs`) holds pure rendering
logic with unit tests; `src/main.rs` owns terminal I/O and the event loop. Search follows
the same boundary — pure matching/highlighting/index logic in a new library module, and
the interactive state machine in `main.rs`.

### Display pipeline (unchanged)

```
render_markdown(source) -> RenderedDocument { lines }      // semantic styled lines
wrap_lines(lines, width) -> Vec<StyledLine>                // recomputed every frame
slice by `scroll` -> to_ratatui_line -> draw
```

Search runs against the per-frame `wrap_lines` output, so matches are always computed
against the current terminal width. No match state is cached across frames; only the query
string and the current-match ordinal persist.

## Component 1 — Search module (`src/search.rs`)

A new module in the library crate. Pure functions, no terminal or I/O dependencies. Public
API:

```rust
/// One match, located by byte offsets into the wrapped line's `text()`.
pub struct Match { pub line: usize, pub start: usize, pub end: usize }

/// A hit on a single line, ready for highlighting.
pub struct LineHit { pub start: usize, pub end: usize, pub current: bool }

/// All non-overlapping matches, left-to-right, in document order.
/// Empty query -> empty result.
pub fn find_matches(lines: &[StyledLine], query: &str) -> Vec<Match>;

/// Returns a copy of `line` with `hits` restyled. `match_style` applies to every hit,
/// `current_style` to the hit whose `current` flag is set. A line with no hits is
/// returned unchanged.
pub fn highlight_line(
    line: &StyledLine,
    hits: &[LineHit],
    match_style: SpanStyle,
    current_style: SpanStyle,
) -> StyledLine;

/// Next match ordinal, wrapping around. `forward = false` goes backward.
pub fn next_index(current: usize, len: usize, forward: bool) -> usize;

/// Ordinal of the first match on or after `line`; wraps to 0 if none below.
/// Returns 0 for an empty match list.
pub fn first_match_at_or_after(matches: &[Match], line: usize) -> usize;
```

**Smart-case matching.** If `query` contains any uppercase character, matching is
case-sensitive; otherwise case-insensitive. Implemented with a char-boundary-aware scan
over `line.text()` so that `start`/`end` are valid byte offsets into the *original* line
(avoiding the index drift that `to_lowercase()` can introduce). Matches are non-overlapping
and discovered left-to-right.

**Highlighting.** `highlight_line` walks the line's existing spans while tracking a running
byte offset, splitting spans at hit boundaries and applying the highlight style to the
matched segments. The highlight overrides background and foreground for contrast while
leaving other attributes intact. The palette colors are supplied by `main.rs` as
`SpanStyle` arguments, so the module stays presentation-agnostic.

## Component 2 — Interaction state machine (`src/main.rs`)

### State

```rust
enum Mode { Normal, Input { buffer: String } }  // Input = typing a query after '/'

// viewer state additions:
//   mode: Mode
//   query: Option<String>      // active, committed search
//   current_match: usize       // ordinal into the per-frame matches vec
//   status_message: Option<String>  // e.g. "Pattern not found"
```

### Per-frame loop

1. Compute viewport, `content_height`, `content_width`, `wrapped`; clamp `scroll`.
2. If `query` is `Some(q)`, compute `matches = find_matches(&wrapped, q)`; else `matches`
   is empty. Clamp `current_match` to the match count.
3. Draw content with visible matches highlighted; draw the mode-aware bottom bar.
4. Poll and handle events.

### Keybindings

**Normal mode** (existing scroll keys unchanged: `j`/`k`, Space/`b`, `g`/`G`, arrows,
PageUp/PageDown, Home/End):

| Key | Action |
| --- | --- |
| `/` | Enter Input mode with an empty buffer |
| `n` | Jump to next match (wraps), scroll it into view |
| `N` | Jump to previous match (wraps), scroll it into view |
| `Esc` | If a search is active, clear it (query + highlights + message); otherwise quit |
| `q` | Always quit |

`n`/`N` are no-ops when no search is active or the match list is empty.

**Input mode:**

| Key | Action |
| --- | --- |
| printable char | Append to buffer |
| `Backspace` | Delete last char; on an empty buffer, cancel back to Normal |
| `Enter` | Commit (see below) |
| `Esc` | Cancel input, discard buffer, leave any prior active search untouched |

**Commit (`Enter`):** if the buffer is empty, cancel back to Normal. Otherwise set
`query = Some(buffer)`, compute matches, and set `current_match =
first_match_at_or_after(&matches, scroll)` (wrapping to the top if none is at/after the
current position). If there are zero matches, set `status_message = "Pattern not found"`
and keep the pattern active. Scroll the current match into view.

**Scroll-to-match:** if the target wrapped-line index is outside `[scroll, scroll +
content_height)`, set `scroll` so the match sits a small fixed margin below the top, then
clamp. If the match is already visible, leave `scroll` unchanged.

## Component 3 — Rendering (`src/main.rs`)

- **Content area:** for each visible wrapped line, collect its `LineHit`s (flagging the one
  equal to `matches[current_match]` as `current`) and pass the line through `highlight_line`
  before `to_ratatui_line`. Two highlight colors are added to the existing palette: a match
  background and a brighter current-match background, each with a contrasting foreground.
- **Bottom bar** (the existing single status row) becomes mode-aware:
  - *Input mode:* `/<buffer>▏` — the prompt with a cursor block, replacing the key hints.
  - *Active search, matches found:* `filename · NN% · match X/Y · n/N next/prev · Esc clear`,
    where `X = current_match + 1` (1-based) and `Y` is the total match count.
  - *Active search, no matches:* `Pattern not found`.
  - *No search:* the existing hints, with `/ search` added.

## Edge cases

- Empty document, empty query, or committing an empty buffer → no-op; stay in / return to
  Normal mode.
- Resize during an active search → matches recompute against the new width; `current_match`
  is clamped to the new count; `scroll` is clamped.
- Manual scrolling during an active search → highlights persist (recomputed each frame);
  `n`/`N` resume from `current_match` in document order.
- Unicode → match offsets land on char boundaries, so span-splitting slices are always
  valid UTF-8.
- **Known limitation:** a multi-word query that straddles a soft-wrap line break will not
  match, because matching runs per wrapped line. Single words never split (`textwrap` breaks
  on whitespace). This is documented in the README.

## Testing

Unit tests live in the search module alongside the existing library tests.

- `find_matches`: single substring; multiple hits on one line; hits across multiple lines;
  smart-case (lowercase query matches mixed case; uppercase query is case-sensitive);
  empty query and no-match both return empty; results are in document order and
  non-overlapping; correct byte offsets including with multibyte characters.
- `highlight_line`: hit within a single span splits into before/hit/after; hit spanning two
  spans; hit at line start and at line end; current vs non-current styling; a line with no
  hits is returned unchanged.
- `next_index`: forward and backward wrap-around at both ends.
- `first_match_at_or_after`: match below the line, no match below (wraps to 0), and the
  empty-list case.

The `main.rs` event wiring is verified manually and via `cargo build` / `cargo test`,
consistent with the current code (there are no tests in `main.rs` today). All decision
logic that can be made pure lives in the tested search module.

## Out of scope

Table of contents, link following, mouse/half-page scrolling, regex search, and search
history. Each is a separate design.
