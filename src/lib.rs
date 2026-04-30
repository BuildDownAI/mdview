use pulldown_cmark::{CodeBlockKind, CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use syntect::{
    easy::HighlightLines,
    highlighting::{Style as SyntectStyle, Theme, ThemeSet},
    parsing::SyntaxSet,
};
use textwrap::Options as WrapOptions;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StyledSpan {
    pub text: String,
    pub style: SpanStyle,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SpanStyle {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub dim: bool,
    pub color: Option<AnsiColor>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AnsiColor {
    Blue,
    Cyan,
    Green,
    Magenta,
    Rgb(u8, u8, u8),
    Yellow,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct StyledLine {
    pub spans: Vec<StyledSpan>,
}

impl StyledLine {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            spans: vec![StyledSpan {
                text: text.into(),
                style: SpanStyle::default(),
            }],
        }
    }

    pub fn text(&self) -> String {
        self.spans.iter().map(|span| span.text.as_str()).collect()
    }

    fn is_blank(&self) -> bool {
        self.spans.is_empty() || self.text().trim().is_empty()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RenderedDocument {
    pub lines: Vec<StyledLine>,
}

pub fn render_markdown(source: &str) -> RenderedDocument {
    let mut renderer = MarkdownRenderer::new();
    renderer.render(source)
}

pub fn wrap_lines(lines: &[StyledLine], width: u16) -> Vec<StyledLine> {
    let width = usize::from(width.max(1));
    let mut wrapped = Vec::new();

    for line in lines {
        let text = line.text();
        if text.is_empty() {
            wrapped.push(StyledLine::default());
            continue;
        }

        let options = WrapOptions::new(width).break_words(false);
        let mut line_parts = textwrap::wrap(&text, options).into_iter().peekable();
        if line_parts.peek().is_none() {
            wrapped.push(StyledLine::default());
            continue;
        }

        for part in line_parts {
            wrapped.push(restyle_fragment(line, part.as_ref()));
        }
    }

    wrapped
}

pub fn to_ratatui_line(line: &StyledLine) -> Line<'static> {
    Line::from(
        line.spans
            .iter()
            .map(|span| Span::styled(span.text.clone(), ratatui_style(span.style)))
            .collect::<Vec<_>>(),
    )
}

fn restyle_fragment(source: &StyledLine, fragment: &str) -> StyledLine {
    if fragment.is_empty() {
        return StyledLine::default();
    }

    let mut remaining = fragment.len();
    let mut skip = leading_offset(&source.text(), fragment);
    let mut spans = Vec::new();

    for span in &source.spans {
        if skip >= span.text.len() {
            skip -= span.text.len();
            continue;
        }

        let start = skip;
        let available = span.text.len() - start;
        let take = available.min(remaining);
        spans.push(StyledSpan {
            text: span.text[start..start + take].to_string(),
            style: span.style,
        });
        remaining -= take;
        skip = 0;

        if remaining == 0 {
            break;
        }
    }

    if spans.is_empty() {
        StyledLine::plain(fragment)
    } else {
        StyledLine { spans }
    }
}

fn leading_offset(source: &str, fragment: &str) -> usize {
    source.find(fragment).unwrap_or(0)
}

fn ratatui_style(style: SpanStyle) -> Style {
    let mut output = Style::default();

    if style.bold {
        output = output.add_modifier(Modifier::BOLD);
    }
    if style.italic {
        output = output.add_modifier(Modifier::ITALIC);
    }
    if style.code {
        output = output.fg(Color::Green);
    }
    if style.dim {
        output = output.add_modifier(Modifier::DIM);
    }
    if let Some(color) = style.color {
        output = output.fg(match color {
            AnsiColor::Blue => Color::Blue,
            AnsiColor::Cyan => Color::Cyan,
            AnsiColor::Green => Color::Green,
            AnsiColor::Magenta => Color::Magenta,
            AnsiColor::Rgb(red, green, blue) => Color::Rgb(red, green, blue),
            AnsiColor::Yellow => Color::Yellow,
        });
    }

    output
}

struct MarkdownRenderer {
    lines: Vec<StyledLine>,
    current: StyledLine,
    style: SpanStyle,
    list_stack: Vec<ListState>,
    table: Option<TableState>,
    pending_link: Option<String>,
    code_block: Option<CodeBlock>,
    highlighter: CodeHighlighter,
}

#[derive(Clone, Debug)]
struct ListState {
    next_number: Option<u64>,
}

#[derive(Clone, Debug, Default)]
struct TableState {
    rows: Vec<Vec<String>>,
    current_row: Vec<String>,
    current_cell: String,
    in_cell: bool,
    header_done: bool,
}

#[derive(Clone, Debug, Default)]
struct CodeBlock {
    language: Option<String>,
    content: String,
}

struct CodeHighlighter {
    syntax_set: SyntaxSet,
    theme: Theme,
}

impl MarkdownRenderer {
    fn new() -> Self {
        Self {
            lines: Vec::new(),
            current: StyledLine::default(),
            style: SpanStyle::default(),
            list_stack: Vec::new(),
            table: None,
            pending_link: None,
            code_block: None,
            highlighter: CodeHighlighter::new(),
        }
    }

    fn render(&mut self, source: &str) -> RenderedDocument {
        let mut options = Options::empty();
        options.insert(Options::ENABLE_TABLES);
        options.insert(Options::ENABLE_STRIKETHROUGH);
        options.insert(Options::ENABLE_TASKLISTS);

        for event in Parser::new_ext(source, options) {
            self.handle_event(event);
        }
        self.flush_current();
        self.trim_blank_edges();

        RenderedDocument {
            lines: self.lines.clone(),
        }
    }

    fn handle_event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => self.start_tag(tag),
            Event::End(tag) => self.end_tag(tag),
            Event::Text(text) => self.push_text(&text),
            Event::Code(text) => self.push_code(&text),
            Event::Html(text) | Event::InlineHtml(text) => self.push_text(&text),
            Event::SoftBreak => self.push_text(" "),
            Event::HardBreak => self.flush_current(),
            Event::Rule => {
                self.flush_current();
                self.lines.push(StyledLine::plain("─".repeat(40)));
                self.push_blank();
            }
            Event::FootnoteReference(text) => self.push_text(&format!("[{}]", text)),
            Event::TaskListMarker(checked) => self.push_text(if checked { "[x] " } else { "[ ] " }),
        }
    }

    fn start_tag(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph => {}
            Tag::Heading { level, .. } => {
                self.flush_current();
                self.style.bold = true;
                self.style.color = Some(heading_color(level));
                self.push_text(&"#".repeat(heading_depth(level)));
                self.push_text(" ");
            }
            Tag::BlockQuote => {
                self.flush_current();
                self.style.dim = true;
                self.push_text("> ");
            }
            Tag::CodeBlock(kind) => {
                self.flush_current();
                let language = match kind {
                    CodeBlockKind::Fenced(lang) => code_language(&lang),
                    CodeBlockKind::Indented => None,
                };
                self.code_block = Some(CodeBlock {
                    language,
                    content: String::new(),
                });
            }
            Tag::List(start) => self.list_stack.push(ListState { next_number: start }),
            Tag::Item => {
                self.flush_current();
                let depth = self.list_stack.len().saturating_sub(1);
                self.push_text(&"  ".repeat(depth));
                let marker = match self
                    .list_stack
                    .last_mut()
                    .and_then(|state| state.next_number.as_mut())
                {
                    Some(number) => {
                        let marker = format!("{}. ", number);
                        *number += 1;
                        marker
                    }
                    None => "- ".to_string(),
                };
                self.push_text(&marker);
            }
            Tag::Emphasis => self.style.italic = true,
            Tag::Strong => self.style.bold = true,
            Tag::Strikethrough => self.style.dim = true,
            Tag::Link { dest_url, .. } => {
                self.style.color = Some(AnsiColor::Blue);
                self.pending_link = Some(dest_url.to_string());
            }
            Tag::Image {
                title, dest_url, ..
            } => {
                self.push_text(&format!("[image: {}]", image_label(title, dest_url)));
            }
            Tag::Table(_) => {
                self.flush_current();
                self.table = Some(TableState::default());
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(table) = &mut self.table {
                    table.current_row.clear();
                }
            }
            Tag::TableCell => {
                if let Some(table) = &mut self.table {
                    table.in_cell = true;
                    table.current_cell.clear();
                }
            }
            Tag::FootnoteDefinition(label) => {
                self.flush_current();
                self.push_text(&format!("[{}]: ", label));
            }
            Tag::HtmlBlock | Tag::MetadataBlock(_) => {}
        }
    }

    fn end_tag(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                self.flush_current();
                self.push_blank();
            }
            TagEnd::Heading(_) => {
                self.flush_current();
                self.push_blank();
                self.style.bold = false;
                self.style.color = None;
            }
            TagEnd::BlockQuote => {
                self.flush_current();
                self.push_blank();
                self.style.dim = false;
            }
            TagEnd::CodeBlock => {
                if let Some(block) = self.code_block.take() {
                    self.lines.extend(self.highlighter.highlight(block));
                }
                self.push_blank();
            }
            TagEnd::List(_) => {
                self.flush_current();
                self.push_blank();
                self.list_stack.pop();
            }
            TagEnd::Item => self.flush_current(),
            TagEnd::Emphasis => self.style.italic = false,
            TagEnd::Strong => self.style.bold = false,
            TagEnd::Strikethrough => self.style.dim = false,
            TagEnd::Link => {
                if let Some(dest) = self.pending_link.take() {
                    self.push_styled(
                        &format!(" ({})", dest),
                        SpanStyle {
                            dim: true,
                            ..self.style
                        },
                    );
                }
                self.style.color = None;
            }
            TagEnd::Image => {}
            TagEnd::Table => {
                if let Some(table) = self.table.take() {
                    self.push_table(table);
                    self.push_blank();
                }
            }
            TagEnd::TableHead => {
                if let Some(table) = &mut self.table {
                    if !table.current_row.is_empty() {
                        table.rows.push(std::mem::take(&mut table.current_row));
                        table.header_done = true;
                    }
                }
            }
            TagEnd::TableRow => {
                if let Some(table) = &mut self.table {
                    if !table.current_row.is_empty() {
                        table.rows.push(std::mem::take(&mut table.current_row));
                    }
                }
            }
            TagEnd::TableCell => {
                if let Some(table) = &mut self.table {
                    table.in_cell = false;
                    table
                        .current_row
                        .push(table.current_cell.trim().to_string());
                    table.current_cell.clear();
                }
            }
            TagEnd::FootnoteDefinition => {
                self.flush_current();
                self.push_blank();
            }
            TagEnd::HtmlBlock | TagEnd::MetadataBlock(_) => {
                self.flush_current();
                self.push_blank();
            }
        }
    }

    fn push_text(&mut self, text: &str) {
        if let Some(block) = &mut self.code_block {
            block.content.push_str(text);
            return;
        }

        if let Some(table) = &mut self.table {
            if table.in_cell {
                table.current_cell.push_str(text);
                return;
            }
        }

        self.push_styled(text, self.style);
    }

    fn push_code(&mut self, text: &str) {
        let mut style = self.style;
        style.code = true;
        self.push_styled(text, style);
    }

    fn push_styled(&mut self, text: &str, style: SpanStyle) {
        if text.is_empty() {
            return;
        }

        self.current.spans.push(StyledSpan {
            text: text.to_string(),
            style,
        });
    }

    fn flush_current(&mut self) {
        if !self.current.spans.is_empty() {
            self.lines.push(std::mem::take(&mut self.current));
        }
    }

    fn push_blank(&mut self) {
        if self.lines.last().is_some_and(StyledLine::is_blank) {
            return;
        }
        self.lines.push(StyledLine::default());
    }

    fn push_table(&mut self, table: TableState) {
        if table.rows.is_empty() {
            return;
        }

        let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut widths = vec![0; columns];
        for row in &table.rows {
            for (index, cell) in row.iter().enumerate() {
                widths[index] = widths[index].max(cell.len());
            }
        }

        for (row_index, row) in table.rows.iter().enumerate() {
            self.lines
                .push(StyledLine::plain(format_table_row(row, &widths)));
            if row_index == 0 && table.header_done {
                self.lines
                    .push(StyledLine::plain(format_table_rule(&widths)));
            }
        }
    }

    fn trim_blank_edges(&mut self) {
        while self.lines.first().is_some_and(StyledLine::is_blank) {
            self.lines.remove(0);
        }
        while self.lines.last().is_some_and(StyledLine::is_blank) {
            self.lines.pop();
        }
    }
}

fn styled_plain(text: impl Into<String>, style: SpanStyle) -> StyledLine {
    StyledLine {
        spans: vec![StyledSpan {
            text: text.into(),
            style,
        }],
    }
}

impl CodeHighlighter {
    fn new() -> Self {
        let syntax_set = SyntaxSet::load_defaults_newlines();
        let theme_set = ThemeSet::load_defaults();
        let theme = theme_set
            .themes
            .get("base16-ocean.dark")
            .or_else(|| theme_set.themes.values().next())
            .cloned()
            .unwrap_or_default();

        Self { syntax_set, theme }
    }

    fn highlight(&self, block: CodeBlock) -> Vec<StyledLine> {
        let Some(language) = block.language.as_deref() else {
            return plain_code_lines(&block.content);
        };
        let Some(syntax) = self
            .syntax_set
            .find_syntax_by_token(language)
            .or_else(|| self.syntax_set.find_syntax_by_extension(language))
        else {
            return plain_code_lines(&block.content);
        };

        let mut highlighter = HighlightLines::new(syntax, &self.theme);
        block
            .content
            .lines()
            .map(|line| {
                let ranges = highlighter
                    .highlight_line(line, &self.syntax_set)
                    .unwrap_or_else(|_| Vec::new());
                if ranges.is_empty() {
                    styled_plain(line, code_style())
                } else {
                    StyledLine {
                        spans: ranges
                            .into_iter()
                            .map(|(style, text)| StyledSpan {
                                text: text.to_string(),
                                style: syntect_span_style(style),
                            })
                            .collect(),
                    }
                }
            })
            .collect()
    }
}

fn plain_code_lines(content: &str) -> Vec<StyledLine> {
    content
        .lines()
        .map(|line| styled_plain(line, code_style()))
        .collect()
}

fn code_style() -> SpanStyle {
    SpanStyle {
        code: true,
        ..SpanStyle::default()
    }
}

fn syntect_span_style(style: SyntectStyle) -> SpanStyle {
    SpanStyle {
        bold: style
            .font_style
            .contains(syntect::highlighting::FontStyle::BOLD),
        italic: style
            .font_style
            .contains(syntect::highlighting::FontStyle::ITALIC),
        code: true,
        dim: false,
        color: Some(AnsiColor::Rgb(
            style.foreground.r,
            style.foreground.g,
            style.foreground.b,
        )),
    }
}

fn code_language(language: &str) -> Option<String> {
    language
        .split_whitespace()
        .next()
        .filter(|token| !token.is_empty())
        .map(ToOwned::to_owned)
}

fn heading_depth(level: HeadingLevel) -> usize {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn heading_color(level: HeadingLevel) -> AnsiColor {
    match level {
        HeadingLevel::H1 => AnsiColor::Magenta,
        HeadingLevel::H2 => AnsiColor::Cyan,
        _ => AnsiColor::Yellow,
    }
}

fn image_label(title: CowStr<'_>, dest_url: CowStr<'_>) -> String {
    if title.is_empty() {
        dest_url.to_string()
    } else {
        title.to_string()
    }
}

fn format_table_row(row: &[String], widths: &[usize]) -> String {
    let cells = widths
        .iter()
        .enumerate()
        .map(|(index, width)| {
            format!(
                " {:width$} ",
                row.get(index).map_or("", String::as_str),
                width = width
            )
        })
        .collect::<Vec<_>>();
    format!("|{}|", cells.join("|"))
}

fn format_table_rule(widths: &[usize]) -> String {
    let cells = widths
        .iter()
        .map(|width| format!("{}-", "-".repeat(*width + 2)))
        .collect::<Vec<_>>();
    format!("|{}|", cells.join("|"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_basic_rich_markdown() {
        let doc = render_markdown("# Title\n\nA **bold** and *soft* [link](https://example.com).");
        let text = doc.lines.iter().map(StyledLine::text).collect::<Vec<_>>();

        assert!(text.contains(&"# Title".to_string()));
        assert!(text.iter().any(|line| line.contains("bold")));
        assert!(text.iter().any(|line| line.contains("https://example.com")));
    }

    #[test]
    fn renders_lists_code_and_tables() {
        let doc = render_markdown(
            "- one\n- two\n\n```rs\nfn main() {}\n```\n\n| A | B |\n| - | - |\n| 1 | 2 |\n",
        );
        let text = doc
            .lines
            .iter()
            .map(StyledLine::text)
            .collect::<Vec<_>>()
            .join("\n");

        assert!(text.contains("- one"));
        assert!(text.contains("fn main() {}"));
        assert!(!text.contains("```"));
        assert!(text.contains("| A | B |"));
        assert!(text.contains("| 1 | 2 |"));
    }

    #[test]
    fn highlights_known_language_code_blocks() {
        let doc = render_markdown("```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n");
        let text = doc.lines.iter().map(StyledLine::text).collect::<Vec<_>>();

        assert!(text.iter().any(|line| line.contains("fn main")));
        assert!(!text.iter().any(|line| line.contains("```")));
        assert!(doc.lines.iter().any(|line| {
            line.spans
                .iter()
                .any(|span| matches!(span.style.color, Some(AnsiColor::Rgb(_, _, _))))
        }));
    }

    #[test]
    fn renders_unknown_and_unlabeled_code_blocks_without_fences() {
        let doc = render_markdown("```madeuplang\nalpha\n```\n\n```\nbeta\n```\n");
        let text = doc
            .lines
            .iter()
            .map(StyledLine::text)
            .collect::<Vec<_>>()
            .join("\n");

        assert!(text.contains("alpha"));
        assert!(text.contains("beta"));
        assert!(!text.contains("```"));
        assert!(
            doc.lines
                .iter()
                .flat_map(|line| line.spans.iter())
                .any(|span| span.text == "alpha" && span.style.code)
        );
    }

    #[test]
    fn wraps_to_terminal_width() {
        let source = vec![StyledLine::plain("alpha beta gamma delta")];
        let wrapped = wrap_lines(&source, 10);
        let text = wrapped.iter().map(StyledLine::text).collect::<Vec<_>>();

        assert_eq!(text.join(" "), "alpha beta gamma delta");
        assert!(text.iter().all(|line| line.len() <= 10));
    }
}
