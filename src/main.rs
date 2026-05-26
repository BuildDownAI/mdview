use std::{
    fs,
    io::{self, Stdout},
    path::PathBuf,
    time::Duration,
};

use anyhow::{Context, Result};
use clap::Parser;
use crossterm::{
    event::{self, Event, KeyCode},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use mdview::{
    AnsiColor, RenderedDocument, SpanStyle, StyledLine, render_markdown,
    search::{LineHit, Match, find_matches, first_match_at_or_after, highlight_line, next_index},
    to_ratatui_line, wrap_lines,
};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Wrap},
};

#[derive(Parser, Debug)]
#[command(version, about = "View Markdown files in a rich terminal pager")]
struct Args {
    /// Markdown file to open.
    file: PathBuf,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let source = fs::read_to_string(&args.file)
        .with_context(|| format!("failed to read {}", args.file.display()))?;
    let document = render_markdown(&source);

    let terminal = TerminalSession::start()?;
    run_viewer(terminal, &args.file, document)
}

enum Mode {
    Normal,
    Input(String),
}

fn run_viewer(
    mut terminal: TerminalSession,
    file: &PathBuf,
    document: RenderedDocument,
) -> Result<()> {
    let mut scroll = 0usize;
    let mut mode = Mode::Normal;
    let mut query: Option<String> = None;
    let mut current_match = 0usize;
    let mut status_message: Option<String> = None;

    let filename = file
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("markdown")
        .to_string();

    loop {
        let viewport = terminal.terminal.size()?;
        let content_height = viewport.height.saturating_sub(2).max(1);
        let page = usize::from(content_height).max(1);
        let horizontal_margin = reading_margin(viewport.width);
        let content_width = viewport
            .width
            .saturating_sub(horizontal_margin.saturating_mul(2))
            .max(1);
        let wrapped = wrap_lines(&document.lines, content_width);
        clamp_scroll(&mut scroll, wrapped.len(), content_height);

        let matches = match &query {
            Some(text) => find_matches(&wrapped, text),
            None => Vec::new(),
        };
        if !matches.is_empty() && current_match >= matches.len() {
            current_match = matches.len() - 1;
        }

        terminal.terminal.draw(|frame| {
            frame.render_widget(Clear, frame.area());
            frame.render_widget(
                Block::default().style(Style::default().bg(page_background())),
                frame.area(),
            );
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Min(1), Constraint::Length(1)])
                .split(frame.area());
            let content_area = inset_horizontal(chunks[0], horizontal_margin);

            let visible = visible_lines(
                &wrapped,
                scroll,
                content_height,
                &matches,
                current_match,
                match_highlight_style(),
                current_highlight_style(),
            );
            let paragraph = Paragraph::new(visible)
                .block(Block::default().borders(Borders::NONE))
                .style(
                    Style::default()
                        .fg(Color::Rgb(196, 205, 211))
                        .bg(page_background()),
                )
                .wrap(Wrap { trim: false });
            frame.render_widget(paragraph, content_area);

            let percent = progress_percent(scroll, wrapped.len(), content_height);
            let status = status_bar(
                &mode,
                &filename,
                percent,
                &matches,
                current_match,
                &query,
                &status_message,
            );
            frame.render_widget(
                Paragraph::new(status)
                    .block(Block::default().borders(Borders::NONE))
                    .style(Style::default().bg(status_background())),
                chunks[1],
            );
        })?;

        if event::poll(Duration::from_millis(250))? {
            match event::read()? {
                Event::Key(key) => match std::mem::replace(&mut mode, Mode::Normal) {
                    Mode::Input(mut buffer) => match key.code {
                        KeyCode::Char(character) => {
                            buffer.push(character);
                            mode = Mode::Input(buffer);
                        }
                        KeyCode::Backspace => {
                            if !buffer.is_empty() {
                                buffer.pop();
                                mode = Mode::Input(buffer);
                            }
                        }
                        KeyCode::Enter => {
                            if !buffer.is_empty() {
                                let found = find_matches(&wrapped, &buffer);
                                if found.is_empty() {
                                    status_message = Some("Pattern not found".to_string());
                                } else {
                                    status_message = None;
                                    current_match = first_match_at_or_after(&found, scroll);
                                    scroll_to_match(&mut scroll, &found, current_match, content_height);
                                }
                                query = Some(buffer);
                            }
                        }
                        KeyCode::Esc => {}
                        _ => mode = Mode::Input(buffer),
                    },
                    Mode::Normal => {
                        match key.code {
                            KeyCode::Char('q') => break,
                            KeyCode::Esc => {
                                if query.is_some() {
                                    query = None;
                                    status_message = None;
                                    current_match = 0;
                                } else {
                                    break;
                                }
                            }
                            KeyCode::Char('/') => {
                                mode = Mode::Input(String::new());
                                status_message = None;
                            }
                            KeyCode::Char('n') | KeyCode::Char('N') => {
                                if !matches.is_empty() {
                                    let forward = key.code == KeyCode::Char('n');
                                    current_match = next_index(current_match, matches.len(), forward);
                                    scroll_to_match(&mut scroll, &matches, current_match, content_height);
                                }
                            }
                            KeyCode::Char('j') | KeyCode::Down => scroll = scroll.saturating_add(1),
                            KeyCode::Char('k') | KeyCode::Up => scroll = scroll.saturating_sub(1),
                            KeyCode::Char(' ') | KeyCode::PageDown => scroll = scroll.saturating_add(page),
                            KeyCode::Char('b') | KeyCode::PageUp => scroll = scroll.saturating_sub(page),
                            KeyCode::Char('g') | KeyCode::Home => scroll = 0,
                            KeyCode::Char('G') | KeyCode::End => {
                                scroll = wrapped.len().saturating_sub(page)
                            }
                            _ => {}
                        }
                        clamp_scroll(&mut scroll, wrapped.len(), content_height);
                    }
                },
                Event::Resize(_, _) => {}
                _ => {}
            }
        }
    }

    Ok(())
}

fn reading_margin(width: u16) -> u16 {
    match width {
        0..=72 => 1,
        73..=118 => 2,
        _ => 4,
    }
}

fn inset_horizontal(area: Rect, margin: u16) -> Rect {
    Rect {
        x: area.x.saturating_add(margin),
        width: area.width.saturating_sub(margin.saturating_mul(2)),
        ..area
    }
}

fn page_background() -> Color {
    Color::Rgb(9, 28, 35)
}

fn status_background() -> Color {
    Color::Rgb(31, 38, 43)
}

fn match_highlight_style() -> SpanStyle {
    SpanStyle {
        color: Some(AnsiColor::Rgb(20, 24, 28)),
        background: Some(AnsiColor::Rgb(120, 120, 60)),
        ..SpanStyle::default()
    }
}

fn current_highlight_style() -> SpanStyle {
    SpanStyle {
        color: Some(AnsiColor::Rgb(20, 24, 28)),
        background: Some(AnsiColor::Rgb(245, 214, 112)),
        ..SpanStyle::default()
    }
}

fn scroll_to_match(scroll: &mut usize, matches: &[Match], current: usize, content_height: u16) {
    let Some(found) = matches.get(current) else {
        return;
    };
    let height = usize::from(content_height).max(1);
    if found.line < *scroll || found.line >= *scroll + height {
        let margin = (height / 4).min(3);
        *scroll = found.line.saturating_sub(margin);
    }
}

fn status_bar(
    mode: &Mode,
    filename: &str,
    percent: usize,
    matches: &[Match],
    current_match: usize,
    query: &Option<String>,
    status_message: &Option<String>,
) -> Line<'static> {
    if let Mode::Input(buffer) = mode {
        return Line::from(Span::styled(
            format!("/{}\u{258f}", buffer),
            Style::default()
                .fg(Color::Rgb(245, 214, 112))
                .bg(status_background()),
        ));
    }

    let mut spans = vec![
        Span::styled(
            format!(" {} ", filename),
            Style::default()
                .fg(Color::Rgb(245, 214, 112))
                .bg(Color::Rgb(94, 55, 179))
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("  {:>3}%  ", percent),
            Style::default()
                .fg(Color::Rgb(166, 176, 184))
                .bg(status_background()),
        ),
    ];

    if let Some(message) = status_message {
        spans.push(Span::styled(
            format!("{}  ", message),
            Style::default()
                .fg(Color::Rgb(225, 150, 140))
                .bg(status_background()),
        ));
    } else if query.is_some() && !matches.is_empty() {
        spans.push(Span::styled(
            format!("match {}/{}  ", current_match + 1, matches.len()),
            Style::default()
                .fg(Color::Rgb(166, 176, 184))
                .bg(status_background()),
        ));
        spans.push(Span::styled(
            "n/N next/prev  Esc clear",
            Style::default()
                .fg(Color::Rgb(126, 137, 145))
                .bg(status_background()),
        ));
    } else {
        spans.push(Span::styled(
            "q quit  / search  j/k scroll  space/b page  g/G top/bottom",
            Style::default()
                .fg(Color::Rgb(126, 137, 145))
                .bg(status_background()),
        ));
    }

    Line::from(spans)
}

fn visible_lines(
    lines: &[StyledLine],
    scroll: usize,
    height: u16,
    matches: &[Match],
    current_match: usize,
    match_style: SpanStyle,
    current_style: SpanStyle,
) -> Vec<Line<'static>> {
    let height = usize::from(height);
    lines
        .iter()
        .enumerate()
        .skip(scroll)
        .take(height)
        .map(|(index, line)| {
            let hits: Vec<LineHit> = matches
                .iter()
                .enumerate()
                .filter(|(_, found)| found.line == index)
                .map(|(ordinal, found)| LineHit {
                    start: found.start,
                    end: found.end,
                    current: ordinal == current_match,
                })
                .collect();
            if hits.is_empty() {
                to_ratatui_line(line)
            } else {
                to_ratatui_line(&highlight_line(line, &hits, match_style, current_style))
            }
        })
        .collect()
}

fn clamp_scroll(scroll: &mut usize, total_lines: usize, height: u16) {
    let max_scroll = total_lines.saturating_sub(usize::from(height).max(1));
    *scroll = (*scroll).min(max_scroll);
}

fn progress_percent(scroll: usize, total_lines: usize, height: u16) -> usize {
    if total_lines == 0 {
        return 100;
    }
    let bottom = (scroll + usize::from(height)).min(total_lines);
    bottom * 100 / total_lines
}

struct TerminalSession {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl TerminalSession {
    fn start() -> Result<Self> {
        terminal::enable_raw_mode()?;
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen)?;
        let backend = CrosstermBackend::new(stdout);
        let terminal = Terminal::new(backend)?;

        Ok(Self { terminal })
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        let _ = terminal::disable_raw_mode();
        let _ = execute!(self.terminal.backend_mut(), LeaveAlternateScreen);
        let _ = self.terminal.show_cursor();
    }
}
