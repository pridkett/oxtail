use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Widget},
};

use unicode_width::UnicodeWidthStr;

use crate::docs;

/// Shows help over the log
pub struct HelpScreen {
    markdown: String,
    scroll: usize,
    /// Rows on screen and in total, as of the last render
    height: usize,
    total: usize,
}

impl HelpScreen {
    pub fn new(markdown: String) -> Self {
        Self {
            markdown,
            scroll: 0,
            height: 1,
            total: usize::MAX,
        }
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn scroll_up(&mut self, amount: usize) {
        self.scroll = self.scroll.saturating_sub(amount);
    }

    pub fn scroll_down(&mut self, amount: usize) {
        let last = self.total.saturating_sub(self.height);
        self.scroll = self.scroll.saturating_add(amount).min(last);
    }

    pub fn render(&mut self, area: Rect, buf: &mut Buffer) {
        let accent = Style::default().fg(Color::Magenta).add_modifier(Modifier::BOLD);
        let block = Block::default()
            .borders(Borders::ALL)
            .title(Span::styled("Help - q to close, j/k to scroll", accent));
        let inner = block.inner(area);

        let mut lines = Vec::new();
        for line in docs::plain(&self.markdown).lines() {
            match line.strip_prefix("## ") {
                Some(title) => lines.push(Line::from(Span::styled(title.to_string(), accent))),
                None => lines.extend(wrap_words(line, inner.width as usize).into_iter().map(Line::from)),
            }
        }

        self.height = (inner.height as usize).max(1);
        self.total = lines.len();
        self.scroll_down(0);

        Clear.render(area, buf);
        block.render(area, buf);
        let visible: Vec<Line> = lines.into_iter().skip(self.scroll).collect();
        Paragraph::new(visible).render(inner, buf);
    }
}

/// Break a line between words, indenting the rest of list items
fn wrap_words(line: &str, width: usize) -> Vec<String> {
    let indent = if line.starts_with("- ") { "  " } else { "" };
    let mut rows = vec![String::new()];
    for word in line.split(' ') {
        let row = rows.last_mut().unwrap();
        if !row.trim().is_empty() && row.width() + 1 + word.width() > width {
            rows.push(format!("{indent}{word}"));
        } else {
            if !row.is_empty() {
                row.push(' ');
            }
            row.push_str(word);
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_between_words() {
        assert_eq!(wrap_words("- one two three", 9), ["- one two", "  three"]);
        assert_eq!(wrap_words("", 9), [""]);
        assert_eq!(wrap_words("unbreakable", 4), ["unbreakable"]);
    }
}
