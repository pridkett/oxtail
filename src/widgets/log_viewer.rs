use std::sync::LazyLock;

use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{block::Title, Block, Borders, Paragraph, Widget},
};

use regex::Regex;
use unicode_width::UnicodeWidthChar;

use crate::log_entry::LogEntry;
use crate::log_meta::Level;
use crate::log_storage::LogStorage;
use crate::settings::LogSettings;

/// What the viewer shows, and how
#[derive(Clone, Copy)]
pub struct Content<'a> {
    pub logs: &'a LogStorage,
    pub settings: &'a LogSettings,
}

impl Content<'_> {
    fn len(&self) -> usize {
        self.logs.len()
    }

    fn last(&self) -> usize {
        self.len().saturating_sub(1)
    }

    /// The rows an entry takes up on screen
    fn rows(&self, position: usize, width: usize) -> Vec<Line<'static>> {
        let Some(entry) = self.logs.get(position) else {
            return Vec::new();
        };
        let line = entry_line(entry, self.settings);
        if self.settings.wrap {
            wrap_line(line, width)
        } else {
            vec![line]
        }
    }

    fn row_count(&self, position: usize, width: usize) -> usize {
        if self.settings.wrap {
            self.rows(position, width).len().max(1)
        } else {
            1
        }
    }
}

/// Where the screen starts: an entry, and how many of its rows are above the top
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Top {
    position: usize,
    skipped: usize,
}

/// Shows log entries and tracks which one is selected.
///
/// While following, the selection stays on the newest entry. Otherwise it stays
/// on the same entry even as others are added or filtered out around it.
///
/// Entries can take up several rows. Only the ones close to the screen are ever
/// measured, so the cost doesn't depend on how many there are.
pub struct LogViewer {
    /// Position of the selected entry in the storage's view
    selected: usize,
    /// Identifies the selected entry when positions change
    anchor: Option<usize>,
    top: Top,
    /// Columns scrolled past when not wrapping
    left: usize,
    /// Space for entries, as of the last render
    width: usize,
    height: usize,
    following: bool,
}

impl LogViewer {
    pub fn new() -> Self {
        Self {
            selected: 0,
            anchor: None,
            top: Top::default(),
            left: 0,
            width: 80,
            height: 1,
            following: true,
        }
    }

    pub fn is_following(&self) -> bool {
        self.following
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Update positions after entries were added or the filter changed
    pub fn sync(&mut self, logs: &LogStorage) {
        if self.following {
            self.selected = logs.len().saturating_sub(1);
        } else if let Some(anchor) = self.anchor {
            // Keep the selected entry about where it was on the screen
            let above = self.selected.saturating_sub(self.top.position);
            self.selected = logs.position_of(anchor);
            self.top.position = self.selected.saturating_sub(above);
        }
    }

    fn select(&mut self, position: usize, content: Content) {
        self.selected = position.min(content.last());
        self.anchor = content.logs.id_at(self.selected);
        self.following = false;
    }

    fn follow(&mut self) {
        self.following = true;
        self.anchor = None;
    }

    /// The top that puts the end of an entry on the last row
    fn top_ending_at(&self, position: usize, content: Content) -> Top {
        let mut rows = 0;
        for position in (0..=position).rev() {
            rows += content.row_count(position, self.width);
            if rows >= self.height {
                let skipped = rows - self.height;
                return Top { position, skipped };
            }
        }
        Top::default()
    }

    /// The last entry on screen, and how many of its rows are below the bottom
    fn bottom(&self, content: Content) -> (usize, usize) {
        let mut rows = 0;
        for position in self.top.position..content.len() {
            rows += content.row_count(position, self.width);
            if rows >= self.height + self.top.skipped {
                return (position, rows - self.height - self.top.skipped);
            }
        }
        (content.last(), 0)
    }

    /// Scroll just enough to show an entry from its first row
    fn reveal(&mut self, position: usize, content: Content) {
        let start = Top { position, skipped: 0 };
        let (last, hidden) = self.bottom(content);
        if start < self.top {
            self.top = start;
        } else if position > last || (position == last && hidden > 0) {
            self.top = self.top_ending_at(position, content).min(start);
        }
    }

    /// Returns whether this reached the end
    fn scroll_rows_down(&mut self, amount: usize, content: Content) -> bool {
        let end = self.top_ending_at(content.last(), content);
        self.top.skipped += amount;
        while self.top < end {
            let rows = content.row_count(self.top.position, self.width);
            if self.top.skipped < rows {
                return false;
            }
            self.top.skipped -= rows;
            self.top.position += 1;
        }
        self.top = end;
        true
    }

    fn scroll_rows_up(&mut self, mut amount: usize, content: Content) {
        while amount > self.top.skipped {
            if self.top.position == 0 {
                self.top.skipped = 0;
                return;
            }
            amount -= self.top.skipped;
            self.top.position -= 1;
            self.top.skipped = content.row_count(self.top.position, self.width);
        }
        self.top.skipped -= amount;
    }

    pub fn move_up(&mut self, content: Content) {
        if self.selected == self.top.position && self.top.skipped > 0 {
            // The start of a tall entry is out of sight, so go through it first
            self.scroll_rows_up(1, content);
            self.select(self.selected, content);
        } else {
            self.select(self.selected.saturating_sub(1), content);
            self.reveal(self.selected, content);
        }
    }

    pub fn move_down(&mut self, content: Content) {
        let (last, hidden) = self.bottom(content);
        if self.selected == last && hidden > 0 {
            self.scroll_rows_down(1, content);
        } else if self.selected + 1 >= content.last() {
            self.jump_to_end(content);
        } else {
            self.select(self.selected + 1, content);
            self.reveal(self.selected, content);
        }
    }

    /// Scroll the screen, moving the selection only if it would go out of sight
    pub fn scroll_up(&mut self, amount: usize, content: Content) {
        let before = self.top;
        self.scroll_rows_up(amount, content);
        let last_visible = self.bottom(content).0;
        self.select(self.selected.min(last_visible), content);
        if self.top == before && amount >= self.height {
            // A page up from the top of the log goes to the first entry
            self.select(0, content);
        }
    }

    pub fn scroll_down(&mut self, amount: usize, content: Content) {
        if self.scroll_rows_down(amount, content) {
            self.jump_to_end(content);
        } else {
            self.select(self.selected.max(self.top.position), content);
        }
    }

    pub fn page_up(&mut self, content: Content) {
        self.scroll_up(self.height, content);
    }

    pub fn page_down(&mut self, content: Content) {
        self.scroll_down(self.height, content);
    }

    pub fn scroll_left(&mut self, amount: usize) {
        self.left = self.left.saturating_sub(amount);
    }

    /// Rendering limits this to the longest line on screen
    pub fn scroll_right(&mut self, amount: usize) {
        self.left += amount;
    }

    /// Select an entry and show it with some context around it
    pub fn jump_to(&mut self, position: usize, content: Content) {
        self.select(position, content);
        let start = Top { position: self.selected, skipped: 0 };
        if start < self.top || self.selected > self.bottom(content).0 {
            self.top = start;
            self.scroll_rows_up(self.height / 2, content);
        }
        self.reveal(self.selected, content);
    }

    pub fn jump_to_end(&mut self, content: Content) {
        self.follow();
        self.sync(content.logs);
    }

    pub fn toggle_paused(&mut self, content: Content) {
        if self.following {
            self.select(self.selected, content);
        } else {
            self.jump_to_end(content);
        }
    }

    pub fn render(&mut self, area: Rect, buf: &mut Buffer, content: Content, status: &str) {
        let Content { logs, settings } = content;
        let inner = Block::default().borders(Borders::ALL).inner(area);
        self.width = (inner.width as usize).max(1);
        self.height = (inner.height as usize).max(1);

        // The size, wrapping or entries may have changed since the last render
        let end = self.top_ending_at(content.last(), content);
        if self.following {
            self.top = end;
        } else {
            let rows = content.row_count(self.top.position, self.width);
            self.top.skipped = self.top.skipped.min(rows - 1);
            self.top = self.top.min(end);
            if self.selected < self.top.position || self.selected > self.bottom(content).0 {
                self.reveal(self.selected, content);
            }
        }

        let mut lines = Vec::new();
        let mut selected_rows = 0..0;
        for position in self.top.position..logs.len() {
            let skipped = if position == self.top.position { self.top.skipped } else { 0 };
            let start = lines.len();
            lines.extend(content.rows(position, self.width).into_iter().skip(skipped));
            lines.truncate(self.height);
            if position == self.selected {
                selected_rows = start..lines.len();
            }
            if lines.len() >= self.height {
                break;
            }
        }

        if settings.wrap {
            self.left = 0;
        } else {
            let longest = lines.iter().map(Line::width).max().unwrap_or(0);
            self.left = self.left.min(longest.saturating_sub(self.width));
            lines = lines
                .into_iter()
                .map(|line| skip_columns(line, self.left))
                .collect();
        }

        let paused = if self.following { "" } else { " [PAUSED]" };
        let sideways = match self.left {
            0 => String::new(),
            left => format!(" [+{left} columns]"),
        };
        let line = (self.selected + 1).min(logs.len());
        let title = format!(
            "Oxtail - {line}/{}{paused}{sideways}{}",
            logs.len(),
            filter_summary(settings)
        );
        let title_style = Style::default()
            .fg(Color::Magenta)
            .add_modifier(Modifier::BOLD);
        let block = Block::default()
            .borders(Borders::ALL)
            .title(Span::styled(title, title_style))
            .title(
                Title::from(Span::styled(status.to_string(), title_style))
                    .alignment(Alignment::Right),
            );
        Paragraph::new(lines).block(block).render(area, buf);

        if !self.following && inner.height > 0 {
            let rows = Rect {
                y: inner.y + selected_rows.start as u16,
                height: selected_rows.len() as u16,
                ..inner
            };
            buf.set_style(rows, Style::default().add_modifier(Modifier::REVERSED));
        }
    }
}

/// Break a line into rows that fit. Breaks between any two characters, since
/// the longest log lines are often JSON or URLs without spaces.
fn wrap_line(line: Line<'static>, width: usize) -> Vec<Line<'static>> {
    if line.width() <= width {
        return vec![line];
    }
    let mut rows = vec![Vec::new()];
    let mut used = 0;
    for span in line.spans {
        let mut start = 0;
        for (index, c) in span.content.char_indices() {
            let char_width = c.width().unwrap_or(0);
            if used + char_width > width && used > 0 {
                let piece = span.content[start..index].to_string();
                rows.last_mut().unwrap().push(Span::styled(piece, span.style));
                rows.push(Vec::new());
                start = index;
                used = 0;
            }
            used += char_width;
        }
        let piece = span.content[start..].to_string();
        rows.last_mut().unwrap().push(Span::styled(piece, span.style));
    }
    rows.into_iter().map(Line::from).collect()
}

/// Drop columns from the start of a line
fn skip_columns(line: Line<'static>, mut columns: usize) -> Line<'static> {
    let mut spans = Vec::new();
    for span in line.spans {
        let mut start = 0;
        for c in span.content.chars() {
            if columns == 0 {
                break;
            }
            columns = columns.saturating_sub(c.width().unwrap_or(0));
            start += c.len_utf8();
        }
        spans.push(Span::styled(span.content[start..].to_string(), span.style));
    }
    Line::from(spans)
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

/// A color code, such as ESC[1;31m
static SGR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[([0-9;]*)m").unwrap());

/// Turn ANSI color codes into styles, dropping every other escape sequence
fn ansi_spans(text: &str, base: Style) -> Vec<Span<'static>> {
    let mut style = base;
    let mut spans = Vec::new();
    let mut push = |piece: &str, style| {
        let piece = strip_ansi_escapes::strip_str(piece);
        if !piece.is_empty() {
            spans.push(Span::styled(piece, style));
        }
    };
    let mut start = 0;
    for found in SGR.captures_iter(text) {
        let code = found.get(0).unwrap();
        push(&text[start..code.start()], style);
        // An empty code means 0, and so does one too big to be valid
        let codes: Vec<u8> = found[1].split(';').map(|code| code.parse().unwrap_or(0)).collect();
        style = apply_sgr(style, base, &codes);
        start = code.end();
    }
    push(&text[start..], style);
    spans
}

fn apply_sgr(mut style: Style, base: Style, codes: &[u8]) -> Style {
    let reset_fg = |style: Style| Style { fg: base.fg, ..style };
    let mut codes = codes.iter().copied();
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
        render_with(viewer, logs, &bare(true))
    }

    fn bare(wrap: bool) -> LogSettings {
        LogSettings {
            show_time: false,
            show_source_labels: false,
            wrap,
            ..Default::default()
        }
    }

    fn render_with(
        viewer: &mut LogViewer,
        logs: &LogStorage,
        settings: &LogSettings,
    ) -> (Vec<String>, Option<usize>) {
        let area = Rect::new(0, 0, 30, 7);
        let mut buf = Buffer::empty(area);
        viewer.render(area, &mut buf, Content { logs, settings }, "");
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

    fn show(logs: &LogStorage) -> Content<'_> {
        static SETTINGS: std::sync::LazyLock<LogSettings> = std::sync::LazyLock::new(|| bare(true));
        Content { logs, settings: &SETTINGS }
    }

    fn long_lines(lines: &[String]) -> LogStorage {
        let mut logs = LogStorage::new();
        for line in lines {
            logs.add_entry(LogEntry::new("a.log", line.as_str()));
        }
        logs.commit();
        logs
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
        viewer.move_up(show(&logs));
        let (rows, highlighted) = render(&mut viewer, &logs);
        assert_eq!((rows[3].as_str(), highlighted), ("line 19", Some(3)));
        for _ in 0..5 {
            viewer.move_up(show(&logs));
        }
        let (rows, highlighted) = render(&mut viewer, &logs);
        assert_eq!((rows[0].as_str(), highlighted), ("line 14", Some(0)));
        for _ in 0..6 {
            viewer.move_down(show(&logs));
        }
        assert!(viewer.following);
    }

    #[test]
    fn stays_put_when_entries_arrive() {
        let mut logs = storage(20);
        let mut viewer = following(&logs);
        viewer.jump_to(9, show(&logs));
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
        viewer.jump_to(9, show(&logs));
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
        viewer.scroll_up(3, show(&logs));
        assert_eq!(render(&mut viewer, &logs).0[0], "line 13");
        viewer.scroll_down(3, show(&logs));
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
    fn drops_escapes_that_are_not_colors() {
        let text = "a\x1b]52;c;SEFDS0VE\x07b\x1b[2Jc\x1b]0;title\x1b\\d\x1b[me\x1b]52;c;";
        let joined: String = ansi_spans(text, Style::default())
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert_eq!(joined, "abcde");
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

    #[test]
    fn wraps_long_lines() {
        let logs = long_lines(&["one".into(), "x".repeat(60), "two".into()]);
        let mut viewer = following(&logs);
        let (rows, _) = render(&mut viewer, &logs);
        assert_eq!(rows, ["one", &"x".repeat(28), &"x".repeat(28), "xxxx", "two"]);

        // Every row of the entry is highlighted, starting with its first
        viewer.move_up(show(&logs));
        assert_eq!(render(&mut viewer, &logs).1, Some(1));
    }

    #[test]
    fn steps_through_entries_taller_than_the_screen() {
        let tall: String = ('a'..='j').map(|c| c.to_string().repeat(28)).collect();
        let logs = long_lines(&["first".into(), tall, "last".into()]);
        let mut viewer = following(&logs);
        let first_row = |viewer: &mut LogViewer| render(viewer, &logs).0[0].chars().next();
        assert_eq!(first_row(&mut viewer), Some('g'));

        viewer.jump_to(0, show(&logs));
        assert_eq!(first_row(&mut viewer), Some('f'));
        viewer.move_down(show(&logs));
        assert_eq!((viewer.selected(), first_row(&mut viewer)), (1, Some('a')));
        for _ in 0..5 {
            viewer.move_down(show(&logs));
        }
        assert_eq!((viewer.selected(), first_row(&mut viewer)), (1, Some('f')));
        viewer.move_up(show(&logs));
        assert_eq!((viewer.selected(), first_row(&mut viewer)), (1, Some('e')));
        for _ in 0..2 {
            viewer.move_down(show(&logs));
        }
        assert!(viewer.following);
        assert_eq!(first_row(&mut viewer), Some('g'));
    }

    #[test]
    fn pages_through_everything_in_both_directions() {
        let lines: Vec<String> = (0..30).map(|i| format!("{i:02}{}", "-".repeat(i * 7 % 90))).collect();
        let logs = long_lines(&lines);
        let mut viewer = following(&logs);
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..40 {
            seen.extend(render(&mut viewer, &logs).0);
            viewer.page_up(show(&logs));
        }
        assert_eq!((viewer.selected(), viewer.top), (0, Top::default()));
        let mut seen_down = std::collections::BTreeSet::new();
        for _ in 0..40 {
            seen_down.extend(render(&mut viewer, &logs).0);
            viewer.page_down(show(&logs));
        }
        assert!(viewer.following);
        assert_eq!(seen, seen_down);
        let starts = seen.iter().filter(|row| row.starts_with(|c: char| c.is_ascii_digit()));
        assert_eq!(starts.count(), 30);
    }

    #[test]
    fn scrolls_sideways_without_wrapping() {
        let long: String = (0..10).map(|i| format!("{i}.........")).collect();
        let logs = long_lines(&["short".into(), long]);
        let mut viewer = following(&logs);
        let settings = bare(false);
        viewer.scroll_right(10);
        let (rows, _) = render_with(&mut viewer, &logs, &settings);
        assert_eq!(rows[0], "");
        assert!(rows[1].starts_with("1........."));
        viewer.scroll_right(1000);
        assert!(render_with(&mut viewer, &logs, &settings).0[1].ends_with("9........."));
        viewer.scroll_left(1000);
        assert_eq!(render_with(&mut viewer, &logs, &settings).0[0], "short");
    }

    #[test]
    fn wrapping_keeps_wide_characters_whole() {
        let rows = wrap_line(Line::from("a日本é"), 3);
        let rows: Vec<String> = rows
            .iter()
            .map(|row| row.spans.iter().map(|span| span.content.as_ref()).collect())
            .collect();
        assert_eq!(rows, ["a日", "本é"]);
    }
}
