use std::{
    fs,
    io::{self, Stdout},
    path::PathBuf,
    time::Duration,
};

use anyhow::{Context, Result};
use clap::Parser;
use crossterm::{
    event::{self, Event, KeyCode, KeyEvent},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use mdview::{RenderedDocument, StyledLine, render_markdown, to_ratatui_line, wrap_lines};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, Wrap},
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

fn run_viewer(
    mut terminal: TerminalSession,
    file: &PathBuf,
    document: RenderedDocument,
) -> Result<()> {
    let mut scroll = 0usize;
    let filename = file
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("markdown")
        .to_string();

    loop {
        let viewport = terminal.terminal.size()?;
        let content_height = viewport.height.saturating_sub(3).max(1);
        let wrapped = wrap_lines(&document.lines, viewport.width.saturating_sub(2).max(1));
        clamp_scroll(&mut scroll, wrapped.len(), content_height);

        terminal.terminal.draw(|frame| {
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Min(1), Constraint::Length(1)])
                .split(frame.area());

            let visible = visible_lines(&wrapped, scroll, content_height);
            let paragraph = Paragraph::new(visible)
                .block(Block::default().borders(Borders::NONE))
                .wrap(Wrap { trim: false });
            frame.render_widget(paragraph, chunks[0]);

            let percent = progress_percent(scroll, wrapped.len(), content_height);
            let status = Line::from(vec![
                Span::styled(
                    filename.clone(),
                    Style::default().add_modifier(Modifier::BOLD),
                ),
                Span::raw(format!("  {}%  ", percent)),
                Span::raw("q quit  j/k scroll  space/b page  g/G top/bottom"),
            ]);
            frame.render_widget(
                Paragraph::new(status).block(Block::default().borders(Borders::TOP)),
                chunks[1],
            );
        })?;

        if event::poll(Duration::from_millis(250))? {
            match event::read()? {
                Event::Key(key) if handle_key(key, &mut scroll, wrapped.len(), content_height) => {
                    break;
                }
                Event::Resize(_, _) => {}
                _ => {}
            }
        }
    }

    Ok(())
}

fn visible_lines(lines: &[StyledLine], scroll: usize, height: u16) -> Vec<Line<'static>> {
    let height = usize::from(height);
    lines
        .iter()
        .skip(scroll)
        .take(height)
        .map(to_ratatui_line)
        .collect()
}

fn handle_key(key: KeyEvent, scroll: &mut usize, total_lines: usize, height: u16) -> bool {
    let page = usize::from(height).max(1);
    match key.code {
        KeyCode::Char('q') | KeyCode::Esc => return true,
        KeyCode::Char('j') | KeyCode::Down => *scroll = scroll.saturating_add(1),
        KeyCode::Char('k') | KeyCode::Up => *scroll = scroll.saturating_sub(1),
        KeyCode::Char(' ') | KeyCode::PageDown => *scroll = scroll.saturating_add(page),
        KeyCode::Char('b') | KeyCode::PageUp => *scroll = scroll.saturating_sub(page),
        KeyCode::Char('g') | KeyCode::Home => *scroll = 0,
        KeyCode::Char('G') | KeyCode::End => *scroll = total_lines.saturating_sub(page),
        _ => {}
    }
    clamp_scroll(scroll, total_lines, height);
    false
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
