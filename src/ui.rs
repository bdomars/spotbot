use crate::grouping::{GroupEvent, SpotGroup};
use crate::output::{
    GROUP_DX_WIDTH, GROUP_FREQUENCY_WIDTH, GROUP_SPOTS_WIDTH, GROUP_WPM_WIDTH, format_spot_row,
    frequency_summary, wpm_summary,
};
use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
};
use std::io::{self, Stdout};
use std::time::Duration;

#[derive(Debug, Clone)]
struct FeedGroup {
    group: SpotGroup,
    expired: bool,
}

pub(crate) struct TerminalFeed {
    groups: Vec<FeedGroup>,
    timeout_ms: u128,
    terminal: Terminal<CrosstermBackend<Stdout>>,
    scroll_from_bottom: u16,
    follow_bottom: bool,
    show_details: bool,
    show_completed: bool,
    restored: bool,
}

impl TerminalFeed {
    pub(crate) fn new(timeout_ms: u128) -> io::Result<Self> {
        let mut stdout = io::stdout();
        enable_raw_mode()?;
        execute!(stdout, EnterAlternateScreen)?;
        let mut terminal = Terminal::new(CrosstermBackend::new(stdout))?;
        terminal.hide_cursor()?;
        terminal.clear()?;

        Ok(Self {
            groups: Vec::new(),
            timeout_ms,
            terminal,
            scroll_from_bottom: 0,
            follow_bottom: true,
            show_details: true,
            show_completed: true,
            restored: false,
        })
    }

    pub(crate) fn apply(&mut self, event: GroupEvent) {
        match event {
            GroupEvent::Created(group) => self.groups.push(FeedGroup {
                group,
                expired: false,
            }),
            GroupEvent::Updated(group) => {
                if let Some(feed_group) = self
                    .groups
                    .iter_mut()
                    .find(|item| item.group.id == group.id)
                {
                    feed_group.group = group;
                }
            }
            GroupEvent::Expired(group) => {
                if let Some(feed_group) = self
                    .groups
                    .iter_mut()
                    .find(|item| item.group.id == group.id)
                {
                    feed_group.group = group;
                    feed_group.expired = true;
                } else {
                    self.groups.push(FeedGroup {
                        group,
                        expired: true,
                    });
                }
            }
        }

        if self.follow_bottom {
            self.scroll_from_bottom = 0;
        }
    }

    pub(crate) fn handle_input(&mut self) -> io::Result<bool> {
        while event::poll(Duration::from_millis(0))? {
            let Event::Key(key) = event::read()? else {
                continue;
            };

            if key.kind != KeyEventKind::Press {
                continue;
            }

            match key.code {
                KeyCode::Char('q') | KeyCode::Esc => return Ok(true),
                KeyCode::Char('d') => {
                    self.show_details = !self.show_details;
                }
                KeyCode::Char('D') => {
                    self.show_completed = !self.show_completed;
                }
                KeyCode::End => {
                    self.follow_bottom = true;
                    self.scroll_from_bottom = 0;
                }
                KeyCode::Up => {
                    self.follow_bottom = false;
                    self.scroll_from_bottom = self.scroll_from_bottom.saturating_add(1);
                }
                KeyCode::PageUp => {
                    self.follow_bottom = false;
                    self.scroll_from_bottom = self.scroll_from_bottom.saturating_add(10);
                }
                KeyCode::Down => {
                    self.scroll_from_bottom = self.scroll_from_bottom.saturating_sub(1);
                    self.follow_bottom = self.scroll_from_bottom == 0;
                }
                KeyCode::PageDown => {
                    self.scroll_from_bottom = self.scroll_from_bottom.saturating_sub(10);
                    self.follow_bottom = self.scroll_from_bottom == 0;
                }
                _ => {}
            }
        }

        Ok(false)
    }

    pub(crate) fn render(&mut self, now_ms: u128) -> io::Result<()> {
        let active_count = self.groups.iter().filter(|group| !group.expired).count();
        let total_count = self.groups.len();
        let timeout_secs = self.timeout_ms / 1000;
        let detail_mode = if self.show_details {
            "details"
        } else {
            "summary"
        };
        let completed_mode = if self.show_completed {
            "completed"
        } else {
            "active only"
        };
        let mut feed_lines = Vec::new();

        for feed_group in self
            .groups
            .iter()
            .filter(|feed_group| self.show_completed || !feed_group.expired)
        {
            feed_lines.extend(feed_group.render_lines(now_ms, self.timeout_ms, self.show_details));
            if self.show_details {
                feed_lines.push(Line::raw(""));
            }
        }

        let scroll_from_bottom = self.scroll_from_bottom;
        let follow_bottom = self.follow_bottom;

        self.terminal.draw(|frame| {
            let area = frame.area();
            let layout = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(1), Constraint::Min(1)])
                .split(area);

            let visible_feed_lines = layout[1].height.saturating_sub(1);
            let max_scroll = feed_lines.len().saturating_sub(visible_feed_lines as usize) as u16;
            let scroll = if follow_bottom {
                max_scroll
            } else {
                max_scroll.saturating_sub(scroll_from_bottom.min(max_scroll))
            };
            let mode = if follow_bottom { "follow" } else { "scroll" };

            let header = Line::from(vec![
                Span::styled("Spotbot", Style::default().add_modifier(Modifier::BOLD)),
                Span::raw(format!(
                    " live feed | {active_count} active | {total_count} total | {timeout_secs}s groups | {detail_mode} | {completed_mode} | {mode} | q quit"
                )),
            ]);
            frame.render_widget(Paragraph::new(header), layout[0]);

            let feed = if feed_lines.is_empty() {
                Paragraph::new(Line::styled(
                    "Waiting for matching spots...",
                    Style::default().fg(Color::DarkGray),
                ))
            } else {
                Paragraph::new(feed_lines)
            }
            .block(Block::default().borders(Borders::TOP))
            .scroll((scroll, 0));
            frame.render_widget(feed, layout[1]);
        })?;

        Ok(())
    }

    pub(crate) fn finish(&mut self) -> io::Result<()> {
        if self.restored {
            return Ok(());
        }

        disable_raw_mode()?;
        self.terminal.show_cursor()?;
        execute!(self.terminal.backend_mut(), LeaveAlternateScreen)?;
        self.restored = true;
        Ok(())
    }
}

impl Drop for TerminalFeed {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

impl FeedGroup {
    fn render_lines(
        &self,
        now_ms: u128,
        timeout_ms: u128,
        show_details: bool,
    ) -> Vec<Line<'static>> {
        let status = if self.expired {
            "complete".to_string()
        } else {
            let elapsed_ms = now_ms.saturating_sub(self.group.first_received_at_ms);
            let remaining_secs = timeout_ms.saturating_sub(elapsed_ms) / 1000;
            format!("{:02}:{:02} left", remaining_secs / 60, remaining_secs % 60)
        };
        let status_color = if self.expired {
            Color::DarkGray
        } else {
            Color::Green
        };

        let mut lines = vec![Line::from(vec![
            Span::styled(
                format!("{:<GROUP_DX_WIDTH$}", self.group.dx),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(format!(
                "  {:>GROUP_SPOTS_WIDTH$}  {:<GROUP_FREQUENCY_WIDTH$}  {:<GROUP_WPM_WIDTH$}  ",
                format!("{} spots", self.group.spots.len()),
                frequency_summary(&self.group),
                wpm_summary(&self.group)
            )),
            Span::styled(status, Style::default().fg(status_color)),
        ])];

        if show_details {
            for spot in &self.group.spots {
                lines.push(Line::raw(format_spot_row(spot)));
            }
        }

        lines
    }
}
