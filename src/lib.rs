use pulldown_cmark::{CodeBlockKind, CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use textwrap::Options as WrapOptions;

pub mod search;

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
    pub background: Option<AnsiColor>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AnsiColor {
    Blue,
    Cyan,
    Green,
    Magenta,
    Red,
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
    let mut index = 0;

    while index < lines.len() {
        if let Some((table, next_index)) = collect_table(lines, index) {
            wrapped.extend(wrap_table(table, width));
            index = next_index;
            continue;
        }

        let line = &lines[index];
        let text = line.text();
        if text.is_empty() {
            wrapped.push(StyledLine::default());
            index += 1;
            continue;
        }

        let indent = continuation_indent(&text);
        let options = WrapOptions::new(width)
            .break_words(false)
            .subsequent_indent(&indent);
        let mut line_parts = textwrap::wrap(&text, options).into_iter().peekable();
        if line_parts.peek().is_none() {
            wrapped.push(StyledLine::default());
            continue;
        }

        for part in line_parts {
            wrapped.push(restyle_wrapped_fragment(line, part.as_ref(), &indent));
        }

        index += 1;
    }

    wrapped
}

#[derive(Clone, Debug)]
enum TableRenderLine {
    Row(Vec<StyledLine>),
    Rule,
}

fn collect_table(lines: &[StyledLine], start: usize) -> Option<(Vec<TableRenderLine>, usize)> {
    let mut table = Vec::new();
    let mut index = start;

    while let Some(line) = lines.get(index) {
        if let Some(cells) = split_table_row(line) {
            table.push(TableRenderLine::Row(cells));
            index += 1;
            continue;
        }

        if is_table_rule(line) && !table.is_empty() {
            table.push(TableRenderLine::Rule);
            index += 1;
            continue;
        }

        break;
    }

    if table.is_empty() {
        None
    } else {
        Some((table, index))
    }
}

fn split_table_row(line: &StyledLine) -> Option<Vec<StyledLine>> {
    let mut cells = vec![StyledLine::default()];
    let mut saw_separator = false;

    for span in &line.spans {
        if span.text == " │ " {
            saw_separator = true;
            cells.push(StyledLine::default());
        } else if let Some(cell) = cells.last_mut() {
            cell.spans.push(span.clone());
        }
    }

    saw_separator.then_some(cells)
}

fn is_table_rule(line: &StyledLine) -> bool {
    let text = line.text();
    text.contains('┼') && text.chars().all(|character| matches!(character, '─' | '┼'))
}

fn wrap_table(table: Vec<TableRenderLine>, width: usize) -> Vec<StyledLine> {
    let column_count = table
        .iter()
        .filter_map(|line| match line {
            TableRenderLine::Row(cells) => Some(cells.len()),
            TableRenderLine::Rule => None,
        })
        .max()
        .unwrap_or(0);
    if column_count == 0 {
        return Vec::new();
    }

    let widths = table_column_widths(&table, column_count, width);
    let mut output = Vec::new();
    let mut body_row_index = 0usize;
    let mut in_body = false;
    for line in table {
        match line {
            TableRenderLine::Row(cells) => {
                let striped = in_body && body_row_index % 2 == 0;
                output.extend(wrap_table_row(&cells, &widths, striped));
                if in_body {
                    body_row_index += 1;
                }
            }
            TableRenderLine::Rule => {
                in_body = true;
                output.push(styled_plain(format_table_rule(&widths), subtle_style()))
            }
        }
    }
    output
}

fn table_column_widths(table: &[TableRenderLine], column_count: usize, width: usize) -> Vec<usize> {
    let separator_width = 3usize.saturating_mul(column_count.saturating_sub(1));
    let available = width.saturating_sub(separator_width).max(column_count);
    let mut widths = vec![1; column_count];

    for line in table {
        if let TableRenderLine::Row(cells) = line {
            for (index, cell) in cells.iter().enumerate() {
                widths[index] = widths[index].max(cell.text().len());
            }
        }
    }

    let min_width = (available / column_count).clamp(1, 8);
    while widths.iter().sum::<usize>() > available {
        if let Some((index, _)) = widths
            .iter()
            .enumerate()
            .filter(|(_, width)| **width > min_width)
            .max_by_key(|(_, width)| **width)
        {
            widths[index] -= 1;
        } else if let Some((index, _)) = widths
            .iter()
            .enumerate()
            .filter(|(_, width)| **width > 1)
            .max_by_key(|(_, width)| **width)
        {
            widths[index] -= 1;
        } else {
            break;
        }
    }

    widths
}

fn wrap_table_row(cells: &[StyledLine], widths: &[usize], striped: bool) -> Vec<StyledLine> {
    let wrapped_cells = widths
        .iter()
        .enumerate()
        .map(|(index, width)| {
            cells
                .get(index)
                .map(|cell| wrap_table_cell(cell, *width))
                .unwrap_or_else(|| vec![StyledLine::default()])
        })
        .collect::<Vec<_>>();
    let row_height = wrapped_cells.iter().map(Vec::len).max().unwrap_or(1);

    (0..row_height)
        .map(|row_index| {
            let mut spans = Vec::new();
            for (column_index, width) in widths.iter().enumerate() {
                if column_index > 0 {
                    spans.push(StyledSpan {
                        text: " │ ".to_string(),
                        style: subtle_style(),
                    });
                }

                if let Some(line) = wrapped_cells[column_index].get(row_index) {
                    let line_width = line.text().len();
                    spans.extend(line.spans.clone());
                    if *width > line_width {
                        spans.push(StyledSpan {
                            text: " ".repeat(*width - line_width),
                            style: SpanStyle::default(),
                        });
                    }
                } else {
                    spans.push(StyledSpan {
                        text: " ".repeat(*width),
                        style: SpanStyle::default(),
                    });
                }
            }
            let line = StyledLine { spans };
            if striped {
                stripe_table_line(line)
            } else {
                line
            }
        })
        .collect()
}

fn stripe_table_line(mut line: StyledLine) -> StyledLine {
    for span in &mut line.spans {
        span.style.background = span.style.background.or(Some(table_stripe_color()));
    }
    line
}

fn wrap_table_cell(cell: &StyledLine, width: usize) -> Vec<StyledLine> {
    if width == 0 {
        return vec![StyledLine::default()];
    }

    let text = cell.text();
    if text.is_empty() {
        return vec![StyledLine::default()];
    }

    let options = WrapOptions::new(width).break_words(true);
    let parts = textwrap::wrap(&text, options);
    if parts.is_empty() {
        vec![StyledLine::default()]
    } else {
        parts
            .into_iter()
            .map(|part| restyle_fragment(cell, part.as_ref()))
            .collect()
    }
}

pub fn to_ratatui_line(line: &StyledLine) -> Line<'static> {
    Line::from(
        line.spans
            .iter()
            .map(|span| Span::styled(span.text.clone(), ratatui_style(span.style)))
            .collect::<Vec<_>>(),
    )
}

fn restyle_wrapped_fragment(source: &StyledLine, fragment: &str, indent: &str) -> StyledLine {
    if !indent.is_empty() && fragment.starts_with(indent) {
        let mut line = restyle_fragment(source, &fragment[indent.len()..]);
        line.spans.insert(
            0,
            StyledSpan {
                text: indent.to_string(),
                style: subtle_style(),
            },
        );
        return line;
    }

    restyle_fragment(source, fragment)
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

fn continuation_indent(text: &str) -> String {
    let leading = text.len() - text.trim_start().len();
    let trimmed = &text[leading..];
    if trimmed.starts_with("• ")
        || trimmed.starts_with("- ")
        || trimmed.starts_with("> ")
        || trimmed.starts_with("┃ ")
    {
        return " ".repeat(leading + 2);
    }

    let marker_width = trimmed
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .count();
    if marker_width > 0 && trimmed[marker_width..].starts_with(". ") {
        return " ".repeat(leading + marker_width + 2);
    }

    " ".repeat(leading)
}

fn ratatui_style(style: SpanStyle) -> Style {
    let mut output = Style::default();

    if style.bold {
        output = output.add_modifier(Modifier::BOLD);
    }
    if style.italic {
        output = output.add_modifier(Modifier::ITALIC);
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
            AnsiColor::Red => Color::Red,
            AnsiColor::Rgb(red, green, blue) => Color::Rgb(red, green, blue),
            AnsiColor::Yellow => Color::Yellow,
        });
    }
    if let Some(color) = style.background {
        output = output.bg(match color {
            AnsiColor::Blue => Color::Blue,
            AnsiColor::Cyan => Color::Cyan,
            AnsiColor::Green => Color::Green,
            AnsiColor::Magenta => Color::Magenta,
            AnsiColor::Red => Color::Red,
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
    rows: Vec<Vec<TableCell>>,
    current_row: Vec<TableCell>,
    current_cell: TableCell,
    in_cell: bool,
    header_done: bool,
}

#[derive(Clone, Debug, Default)]
struct TableCell {
    spans: Vec<StyledSpan>,
}

impl TableCell {
    fn text(&self) -> String {
        self.spans.iter().map(|span| span.text.as_str()).collect()
    }
}

#[derive(Clone, Debug, Default)]
struct CodeBlock {
    language: Option<String>,
    content: String,
}

struct CodeHighlighter;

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
                self.lines.push(styled_plain(
                    format!("{}{}", " ".repeat(2), "─".repeat(46)),
                    subtle_style(),
                ));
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
                self.push_text(&" ".repeat(heading_indent(level)));
                self.push_text(&"#".repeat(heading_depth(level)));
                self.push_text(" ");
            }
            Tag::BlockQuote => {
                self.flush_current();
                self.style.dim = true;
                self.style.color = Some(AnsiColor::Rgb(136, 151, 160));
                self.push_text("┃ ");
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
                    None => "• ".to_string(),
                };
                self.push_styled(
                    &marker,
                    SpanStyle {
                        bold: true,
                        color: Some(AnsiColor::Rgb(111, 187, 214)),
                        ..self.style
                    },
                );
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
                    table.current_cell = TableCell::default();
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
                self.style.color = None;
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
                        .push(trim_table_cell(std::mem::take(&mut table.current_cell)));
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

        self.push_styled(text, self.style);
    }

    fn push_code(&mut self, text: &str) {
        let mut style = self.style;
        style.code = true;
        style.color = Some(AnsiColor::Rgb(225, 111, 100));
        style.background = Some(AnsiColor::Rgb(42, 52, 58));
        self.push_styled(text, style);
    }

    fn push_styled(&mut self, text: &str, style: SpanStyle) {
        if text.is_empty() {
            return;
        }

        if let Some(table) = &mut self.table {
            if table.in_cell {
                table.current_cell.spans.push(StyledSpan {
                    text: text.to_string(),
                    style,
                });
                return;
            }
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
                widths[index] = widths[index].max(cell.text().len());
            }
        }

        for (row_index, row) in table.rows.iter().enumerate() {
            self.lines
                .push(format_table_row(row, &widths, row_index == 0));
            if row_index == 0 && table.header_done {
                self.lines
                    .push(styled_plain(format_table_rule(&widths), subtle_style()));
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
        Self
    }

    fn highlight(&self, block: CodeBlock) -> Vec<StyledLine> {
        let _language = block.language.as_deref();
        plain_code_lines(&block.content)
    }
}

fn plain_code_lines(content: &str) -> Vec<StyledLine> {
    content
        .lines()
        .map(|line| indent_code_line(styled_plain(line, code_style())))
        .collect()
}

fn code_style() -> SpanStyle {
    SpanStyle {
        code: true,
        ..SpanStyle::default()
    }
}

fn indent_code_line(mut line: StyledLine) -> StyledLine {
    line.spans.insert(
        0,
        StyledSpan {
            text: "  ".to_string(),
            style: subtle_style(),
        },
    );
    line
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
        HeadingLevel::H1 => AnsiColor::Rgb(146, 196, 255),
        HeadingLevel::H2 => AnsiColor::Rgb(111, 187, 214),
        _ => AnsiColor::Rgb(234, 192, 115),
    }
}

fn heading_indent(level: HeadingLevel) -> usize {
    match level {
        HeadingLevel::H1 | HeadingLevel::H2 => 0,
        HeadingLevel::H3 => 1,
        _ => 2,
    }
}

fn subtle_style() -> SpanStyle {
    SpanStyle {
        dim: true,
        color: Some(AnsiColor::Rgb(111, 123, 130)),
        ..SpanStyle::default()
    }
}

fn table_style(header: bool) -> SpanStyle {
    SpanStyle {
        bold: header,
        color: Some(if header {
            AnsiColor::Rgb(220, 226, 232)
        } else {
            AnsiColor::Rgb(181, 192, 199)
        }),
        ..SpanStyle::default()
    }
}

fn table_stripe_color() -> AnsiColor {
    AnsiColor::Rgb(14, 35, 42)
}

fn image_label(title: CowStr<'_>, dest_url: CowStr<'_>) -> String {
    if title.is_empty() {
        dest_url.to_string()
    } else {
        title.to_string()
    }
}

fn trim_table_cell(cell: TableCell) -> TableCell {
    let text = cell.text();
    let trimmed = text.trim();
    if trimmed == text {
        return cell;
    }

    let Some(style) = cell.spans.first().map(|span| span.style) else {
        return cell;
    };

    TableCell {
        spans: vec![StyledSpan {
            text: trimmed.to_string(),
            style,
        }],
    }
}

fn format_table_row(row: &[TableCell], widths: &[usize], header: bool) -> StyledLine {
    let mut spans = Vec::new();

    for (index, width) in widths.iter().enumerate() {
        if index > 0 {
            spans.push(StyledSpan {
                text: " │ ".to_string(),
                style: subtle_style(),
            });
        }

        let cell = row.get(index);
        let cell_width = cell.map_or(0, |cell| cell.text().len());
        if let Some(cell) = cell {
            for span in &cell.spans {
                let mut style = span.style;
                if header {
                    style.bold = true;
                    style.color = style.color.or(Some(AnsiColor::Rgb(220, 226, 232)));
                }
                spans.push(StyledSpan {
                    text: span.text.clone(),
                    style,
                });
            }
        }

        if *width > cell_width {
            spans.push(StyledSpan {
                text: " ".repeat(*width - cell_width),
                style: table_style(header),
            });
        }
    }

    StyledLine { spans }
}

fn format_table_rule(widths: &[usize]) -> String {
    let cells = widths
        .iter()
        .map(|width| "─".repeat(*width))
        .collect::<Vec<_>>();
    cells.join("─┼─")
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

        assert!(text.contains("• one"));
        assert!(text.contains("fn main() {}"));
        assert!(!text.contains("```"));
        assert!(text.contains("A │ B"));
        assert!(text.contains("1 │ 2"));
    }

    #[test]
    fn keeps_inline_code_inside_table_cells() {
        let doc = render_markdown(
            "| Action | Path |\n| - | - |\n| Modify | `.git/config` (via `git remote add`) |\n| Create | `src/admin-ui/auth.ts` |\n",
        );
        let text = doc
            .lines
            .iter()
            .map(StyledLine::text)
            .collect::<Vec<_>>()
            .join("\n");

        assert!(text.contains("Modify │ .git/config (via git remote add)"));
        assert!(text.contains("Create │ src/admin-ui/auth.ts"));
        assert!(!text.contains(".git/configsrc/admin-ui/auth.ts"));
        assert!(
            doc.lines
                .iter()
                .flat_map(|line| line.spans.iter())
                .any(|span| span.text == ".git/config" && span.style.code)
        );
    }

    #[test]
    fn wraps_table_cells_to_available_width() {
        let doc = render_markdown(
            "| Area | Local state | Upstream state | Resolution |\n| - | - | - | - |\n| `admin-html.ts` | 1,144-line monolithic UI | 1-line re-export to admin-ui/ | Replace with re-export; port features to admin-ui/ |\n",
        );
        let wrapped = wrap_lines(&doc.lines, 64);
        let text = wrapped.iter().map(StyledLine::text).collect::<Vec<_>>();

        assert!(text.iter().all(|line| line.chars().count() <= 64));
        assert!(
            text.iter()
                .any(|line| line.contains("Replace with") && line.contains('│'))
        );
        assert!(text.iter().any(|line| line.contains("port features")));
        assert!(text.iter().any(|line| line.contains("to admin-ui/")));
        assert!(
            wrapped
                .iter()
                .flat_map(|line| line.spans.iter())
                .any(|span| span.text == "admin-html.ts" && span.style.code)
        );
    }

    #[test]
    fn stripes_alternating_wrapped_table_rows() {
        let doc = render_markdown(
            "| A | B |\n| - | - |\n| first | wraps across several words |\n| second | plain |\n",
        );
        let wrapped = wrap_lines(&doc.lines, 24);
        let first_row = wrapped
            .iter()
            .find(|line| line.text().contains("first"))
            .expect("first row should render");
        let second_row = wrapped
            .iter()
            .find(|line| line.text().contains("second"))
            .expect("second row should render");

        assert!(
            first_row
                .spans
                .iter()
                .any(|span| span.style.background == Some(table_stripe_color()))
        );
        assert!(
            second_row
                .spans
                .iter()
                .all(|span| span.style.background != Some(table_stripe_color()))
        );
    }

    #[test]
    fn indents_known_language_code_blocks_without_block_colors() {
        let doc = render_markdown("```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n");
        let text = doc.lines.iter().map(StyledLine::text).collect::<Vec<_>>();

        assert!(text.iter().any(|line| line.starts_with("  fn main")));
        assert!(!text.iter().any(|line| line.contains("```")));
        assert_code_block_has_no_block_colors(&doc);
    }

    #[test]
    fn keeps_comment_styling_on_comment_line_only() {
        let doc = render_markdown("```python\n# comment\nassert True\n```\n");
        let comment = doc
            .lines
            .iter()
            .find(|line| line.text().contains("# comment"))
            .expect("comment line should render");
        let assertion = doc
            .lines
            .iter()
            .find(|line| line.text().contains("assert True"))
            .expect("assertion line should render");

        assert_eq!(comment.text(), "  # comment");
        assert_eq!(assertion.text(), "  assert True");
        assert_code_block_has_no_block_colors(&doc);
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
                .any(|span| span.text == "alpha" && span.style.code && span.style.color.is_none())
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

    fn assert_code_block_has_no_block_colors(doc: &RenderedDocument) {
        assert!(
            doc.lines
                .iter()
                .flat_map(|line| line.spans.iter())
                .all(|span| {
                    span.text.trim().is_empty()
                        || (span.style.background.is_none() && span.style.color.is_none())
                })
        );
    }
}
