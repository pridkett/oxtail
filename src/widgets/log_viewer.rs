use ansi_parser::{AnsiParser, AnsiSequence, Output};
use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{block::Title, Block, Borders, Paragraph, Widget},
};

use regex::Regex;

use crate::log_entry::LogEntry;
use crate::log_meta::Level;
use crate::log_storage::LogStorage;
use crate::settings::LogSettings;

/// Shows log entries and tracks which one is selected.
///
/// While following, the selection stays on the newest entry. Otherwise it stays
/// on the same entry even as others are added or filtered out around it.
pub struct LogViewer {
    /// Position of the selected entry in the storage's view
    selected: usize,
    /// Identifies the selected entry when positions change
    anchor: Option<usize>,
    /// Position of the first entry on screen
    top: usize,
    /// Rows available for entries, as of the last render
    height: usize,
    following: bool,
}

impl LogViewer {
    pub fn new() -> Self {
        Self {
            selected: 0,
            anchor: None,
            top: 0,
            height: 1,
            following: true,
        }
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Update positions after entries were added or the filter changed
    pub fn sync(&mut self, logs: &LogStorage) {
        if self.following {
            self.selected = logs.len().saturating_sub(1);
        } else if let Some(anchor) = self.anchor {
            // Keep the selected entry on the same row of the screen
            let row = self.selected.saturating_sub(self.top);
            self.selected = logs.position_of(anchor);
            self.top = self.selected.saturating_sub(row);
        }
    }

    fn select(&mut self, position: usize, logs: &LogStorage) {
        self.selected = position.min(logs.len().saturating_sub(1));
        self.anchor = logs.id_at(self.selected);
        self.following = false;
    }

    /// Follow new entries again once the selection reaches the end
    fn follow_if_at_end(&mut self, logs: &LogStorage) {
        if self.selected + 1 >= logs.len() {
            self.follow();
        }
    }

    fn follow(&mut self) {
        self.following = true;
        self.anchor = None;
    }

    pub fn move_up(&mut self, amount: usize, logs: &LogStorage) {
        self.select(self.selected.saturating_sub(amount), logs);
    }

    pub fn move_down(&mut self, amount: usize, logs: &LogStorage) {
        self.select(self.selected + amount, logs);
        self.follow_if_at_end(logs);
    }

    pub fn page_up(&mut self, logs: &LogStorage) {
        self.top = self.top.saturating_sub(self.height);
        self.move_up(self.height, logs);
    }

    pub fn page_down(&mut self, logs: &LogStorage) {
        self.top += self.height;
        self.move_down(self.height, logs);
    }

    /// Scroll the screen, moving the selection only if it would go out of sight
    pub fn scroll_up(&mut self, amount: usize, logs: &LogStorage) {
        self.top = self.top.saturating_sub(amount);
        self.select(self.selected.min(self.top + self.height - 1), logs);
    }

    pub fn scroll_down(&mut self, amount: usize, logs: &LogStorage) {
        let last_top = logs.len().saturating_sub(self.height);
        if self.top + amount >= last_top {
            self.jump_to_end(logs);
        } else {
            self.top += amount;
            self.select(self.selected.max(self.top), logs);
        }
    }

    /// Select an entry and show it with some context around it
    pub fn jump_to(&mut self, position: usize, logs: &LogStorage) {
        self.select(position, logs);
        let on_screen = self.top..self.top + self.height;
        if !on_screen.contains(&self.selected) {
            self.top = self.selected.saturating_sub(self.height / 2);
        }
    }

    pub fn jump_to_end(&mut self, logs: &LogStorage) {
        self.follow();
        self.sync(logs);
    }

    pub fn toggle_paused(&mut self, logs: &LogStorage) {
        if self.following {
            self.select(self.selected, logs);
        } else {
            self.jump_to_end(logs);
        }
    }

    pub fn render(
        &mut self,
        area: Rect,
        buf: &mut Buffer,
        logs: &LogStorage,
        settings: &LogSettings,
        status: &str,
    ) {
        let paused = if self.following { "" } else { " [PAUSED]" };
        let line = (self.selected + 1).min(logs.len());
        let title_style = Style::default()
            .fg(Color::Magenta)
            .add_modifier(Modifier::BOLD);
        let block = Block::default().borders(Borders::ALL).title(Span::styled(
            format!("Oxtail - {line}/{}{paused}{}", logs.len(), filter_summary(settings)),
            title_style,
        ));
        let block = block.title(
            Title::from(Span::styled(status.to_string(), title_style)).alignment(Alignment::Right),
        );
        let inner = block.inner(area);

        // Make sure the selected entry is on screen
        self.height = (inner.height as usize).max(1);
        let last_top = logs.len().saturating_sub(self.height);
        self.top = self
            .top
            .max((self.selected + 1).saturating_sub(self.height))
            .min(self.selected)
            .min(last_top);

        let lines: Vec<Line> = (self.top..self.top + self.height)
            .filter_map(|position| logs.get(position))
            .map(|entry| entry_line(entry, settings))
            .collect();
        Paragraph::new(lines).block(block).render(area, buf);

        if !self.following && inner.height > 0 && logs.len() > 0 {
            let row = Rect {
                y: inner.y + (self.selected - self.top) as u16,
                height: 1,
                ..inner
            };
            buf.set_style(row, Style::default().add_modifier(Modifier::REVERSED));
        }
    }
}

fn entry_line(entry: &LogEntry, settings: &LogSettings) -> Line<'static> {
    let base = Style::default().fg(match (entry.level, &*entry.source) {
        (Some(Level::Error | Level::Fatal), _) => Color::Red,
        (Some(Level::Warn), _) => Color::Yellow,
        (Some(Level::Info), _) => Color::White,
        (Some(Level::Debug | Level::Trace), _) => Color::DarkGray,
        (None, "stderr") => Color::Red,
        (None, "stdout") => Color::Yellow,
        (None, _) => Color::White,
    });
    let mut spans = vec![Span::styled(entry.prefix(settings), base)];
    let content = if settings.show_raw {
        ansi_spans(&entry.content, base)
    } else {
        vec![Span::styled(entry.plain().to_string(), base)]
    };
    match &settings.search {
        Some(regex) => spans.extend(highlight_matches(content, regex)),
        None => spans.extend(content),
    }
    Line::from(spans)
}

fn filter_summary(settings: &LogSettings) -> String {
    let mut summary = String::new();
    if let Some(level) = settings.min_level {
        summary.push_str(&format!(" [{level:?} and above]"));
    }
    if let Some(regex) = &settings.filter_in {
        summary.push_str(&format!(" [only: {regex}]"));
    }
    if let Some(regex) = &settings.filter_out {
        summary.push_str(&format!(" [without: {regex}]"));
    }
    summary
}

/// Restyle the parts that match, splitting spans where a match starts or ends
fn highlight_matches(spans: Vec<Span<'static>>, regex: &Regex) -> Vec<Span<'static>> {
    let text: String = spans.iter().map(|span| span.content.as_ref()).collect();
    let matches: Vec<_> = regex.find_iter(&text).map(|found| found.range()).collect();
    if matches.is_empty() {
        return spans;
    }

    let mut result = Vec::new();
    let mut start = 0;
    for span in spans {
        let end = start + span.content.len();
        let mut edges = vec![start, end];
        edges.extend(
            matches
                .iter()
                .flat_map(|found| [found.start, found.end])
                .filter(|edge| (start..end).contains(edge)),
        );
        edges.sort_unstable();
        edges.dedup();
        for edge in edges.windows(2) {
            let matched = matches.iter().any(|found| found.contains(&edge[0]));
            let style = if matched {
                span.style.fg(Color::Black).bg(Color::Yellow)
            } else {
                span.style
            };
            result.push(Span::styled(text[edge[0]..edge[1]].to_string(), style));
        }
        start = end;
    }
    result
}

/// Turn ANSI colour codes into styles, dropping every other escape sequence
fn ansi_spans(text: &str, base: Style) -> Vec<Span<'static>> {
    let mut style = base;
    let mut spans = Vec::new();
    for piece in text.ansi_parse() {
        match piece {
            Output::TextBlock(text) => spans.push(Span::styled(text.to_string(), style)),
            Output::Escape(AnsiSequence::SetGraphicsMode(codes)) => {
                style = apply_sgr(style, base, &codes);
            }
            Output::Escape(_) => {}
        }
    }
    spans
}

fn apply_sgr(mut style: Style, base: Style, codes: &[u8]) -> Style {
    let reset_fg = |style: Style| Style { fg: base.fg, ..style };
    let mut codes = codes.iter().copied();
    if codes.len() == 0 {
        return base;
    }
    while let Some(code) = codes.next() {
        style = match code {
            0 => base,
            1 => style.add_modifier(Modifier::BOLD),
            2 => style.add_modifier(Modifier::DIM),
            3 => style.add_modifier(Modifier::ITALIC),
            4 => style.add_modifier(Modifier::UNDERLINED),
            7 => style.add_modifier(Modifier::REVERSED),
            22 => style.remove_modifier(Modifier::BOLD | Modifier::DIM),
            23 => style.remove_modifier(Modifier::ITALIC),
            24 => style.remove_modifier(Modifier::UNDERLINED),
            27 => style.remove_modifier(Modifier::REVERSED),
            30..=37 => style.fg(Color::Indexed(code - 30)),
            90..=97 => style.fg(Color::Indexed(code - 90 + 8)),
            40..=47 => style.bg(Color::Indexed(code - 40)),
            100..=107 => style.bg(Color::Indexed(code - 100 + 8)),
            39 => reset_fg(style),
            49 => Style { bg: base.bg, ..style },
            38 | 48 => {
                let color = match codes.next() {
                    Some(5) => codes.next().map(Color::Indexed),
                    Some(2) => match (codes.next(), codes.next(), codes.next()) {
                        (Some(r), Some(g), Some(b)) => Some(Color::Rgb(r, g, b)),
                        _ => None,
                    },
                    _ => None,
                };
                match color {
                    Some(color) if code == 38 => style.fg(color),
                    Some(color) => style.bg(color),
                    None => style,
                }
            }
            _ => style,
        };
    }
    style
}

#[cfg(test)]
mod tests {
    use super::*;

    fn storage(count: usize) -> LogStorage {
        let mut logs = LogStorage::new();
        for i in 1..=count {
            logs.add_entry(LogEntry::new("a.log", format!("line {i}")));
        }
        logs.commit();
        logs
    }

    /// Render into a box with room for five entries. Returns the rows and
    /// the index of the highlighted one.
    fn render(viewer: &mut LogViewer, logs: &LogStorage) -> (Vec<String>, Option<usize>) {
        let settings = LogSettings {
            show_time: false,
            show_source_labels: false,
            ..Default::default()
        };
        let area = Rect::new(0, 0, 30, 7);
        let mut buf = Buffer::empty(area);
        viewer.render(area, &mut buf, logs, &settings, "");
        let rows = (1..6)
            .map(|y| {
                let row: String = (1..29).map(|x| buf.get(x, y).symbol.clone()).collect();
                row.trim().to_string()
            })
            .collect();
        let highlighted = (1..6)
            .position(|y| buf.get(28, y).modifier.contains(Modifier::REVERSED));
        (rows, highlighted)
    }

    fn following(logs: &LogStorage) -> LogViewer {
        let mut viewer = LogViewer::new();
        viewer.sync(logs);
        render(&mut viewer, logs);
        viewer
    }

    #[test]
    fn follows_the_end_without_a_highlight() {
        let logs = storage(20);
        let (rows, highlighted) = render(&mut following(&logs), &logs);
        assert_eq!(rows[4], "line 20");
        assert_eq!(highlighted, None);
    }

    #[test]
    fn highlights_the_current_line_and_scrolls_at_the_edge() {
        let logs = storage(20);
        let mut viewer = following(&logs);
        viewer.move_up(1, &logs);
        let (rows, highlighted) = render(&mut viewer, &logs);
        assert_eq!((rows[3].as_str(), highlighted), ("line 19", Some(3)));
        viewer.move_up(5, &logs);
        let (rows, highlighted) = render(&mut viewer, &logs);
        assert_eq!((rows[0].as_str(), highlighted), ("line 14", Some(0)));
        viewer.move_down(100, &logs);
        assert!(viewer.following);
    }

    #[test]
    fn stays_put_when_entries_arrive() {
        let mut logs = storage(20);
        let mut viewer = following(&logs);
        viewer.jump_to(9, &logs);
        let before = render(&mut viewer, &logs);
        logs.add_entry(LogEntry::new("a.log", "new"));
        logs.commit();
        viewer.sync(&logs);
        assert_eq!(render(&mut viewer, &logs), before);
    }

    #[test]
    fn copes_with_everything_being_hidden() {
        let mut logs = storage(20);
        let mut viewer = following(&logs);
        viewer.jump_to(9, &logs);
        let mut settings = LogSettings::default();
        settings.sources.set_all(false);
        logs.update_filter_from_settings(&settings);
        viewer.sync(&logs);
        assert_eq!(render(&mut viewer, &logs).0, [""; 5]);

        settings.sources.set_all(true);
        logs.update_filter_from_settings(&settings);
        viewer.sync(&logs);
        assert_eq!(viewer.selected(), 9);
    }

    #[test]
    fn wheel_scrolls_the_screen() {
        let logs = storage(20);
        let mut viewer = following(&logs);
        viewer.scroll_up(3, &logs);
        assert_eq!(render(&mut viewer, &logs).0[0], "line 13");
        viewer.scroll_down(3, &logs);
        assert!(viewer.following);
    }

    #[test]
    fn highlights_matches_across_spans() {
        let base = Style::default();
        let red = base.fg(Color::Red);
        let spans = vec![Span::styled("an er", base), Span::styled("ror here", red)];
        let result = highlight_matches(spans, &Regex::new("error").unwrap());
        let found: Vec<_> = result
            .iter()
            .map(|s| (s.content.as_ref(), s.style.bg.is_some()))
            .collect();
        assert_eq!(found, [("an ", false), ("er", true), ("ror", true), (" here", false)]);
    }

    #[test]
    fn converts_ansi_colours() {
        let base = Style::default().fg(Color::White);
        let spans = ansi_spans("a\x1b[1;31mb\x1b[0mc\x1b[38;5;200md", base);
        let styles: Vec<_> = spans.iter().map(|s| (s.content.as_ref(), s.style)).collect();
        assert_eq!(
            styles,
            [
                ("a", base),
                ("b", base.fg(Color::Indexed(1)).add_modifier(Modifier::BOLD)),
                ("c", base),
                ("d", base.fg(Color::Indexed(200))),
            ]
        );
    }
}
