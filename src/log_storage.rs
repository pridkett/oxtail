use std::collections::HashMap;
use std::sync::Arc;

use chrono::{DateTime, Local};
use regex::Regex;

use crate::log_entry::LogEntry;
use crate::log_meta::Level;
use crate::settings::{LogSettings, SortBy, SourceVisibility};

/// How many lines at the start of a source to keep track of while waiting for
/// the first one with a time
const MAX_LEADING_LINES: usize = 1000;

/// Encapsulates filtering logic for log entries
#[derive(Default)]
struct Filter {
    sources: SourceVisibility,
    filter_in: Option<Regex>,
    filter_out: Option<Regex>,
    min_level: Option<Level>,
}

impl Filter {
    /// Check everything except source visibility, which is cached per source
    fn matches(&self, entry: &LogEntry) -> bool {
        let included = |regex: &Regex| regex.is_match(entry.plain());
        self.filter_in.as_ref().map_or(true, included)
            && !self.filter_out.as_ref().is_some_and(included)
            && self.min_level.map_or(true, |min| entry.level >= Some(min))
    }
}

struct Source {
    name: Arc<str>,
    lines: usize,
    visible: bool,
    /// Time and level of the latest line that had them, for lines that don't
    last_time: Option<DateTime<Local>>,
    last_level: Option<Level>,
    /// Entries from before the first line with a time
    leading: Vec<usize>,
}

/// Holds every log entry, plus an ordered view of the ones that pass the filter.
///
/// The view is kept up to date as entries arrive, so drawing and scrolling
/// don't depend on how many entries there are.
#[derive(Default)]
pub struct LogStorage {
    /// Every entry in order of arrival. An entry's index is its id.
    entries: Vec<LogEntry>,
    /// Ids of entries that pass the filter, ordered by time once committed
    view: Vec<usize>,
    /// How much of the view is known to be in order
    committed: usize,
    sources: HashMap<Arc<str>, Source>,
    filter: Filter,
    sort_by: SortBy,
}

impl LogStorage {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add an entry. Call `commit` after a batch to put the view in order.
    pub fn add_entry(&mut self, mut entry: LogEntry) {
        if !self.sources.contains_key(&entry.source) {
            let source = Source {
                name: entry.source.clone(),
                lines: 0,
                last_time: None,
                last_level: None,
                leading: Vec::new(),
                visible: self.filter.sources.is_visible(&entry.source),
            };
            self.sources.insert(entry.source.clone(), source);
        }
        let source = self.sources.get_mut(&entry.source).unwrap();
        source.lines += 1;
        entry.line_number = source.lines;
        entry.source = source.name.clone(); // Share one copy of the name

        let id = self.entries.len();
        if entry.is_continuation() && entry.level.is_none() {
            entry.level = source.last_level;
        } else {
            source.last_level = entry.level;
        }
        match (entry.logged, source.last_time) {
            (Some(time), previous) => {
                if previous.is_none() && !source.leading.is_empty() {
                    // Now it's clear where the lines before this one belong
                    for id in std::mem::take(&mut source.leading) {
                        self.entries[id].timestamp = time;
                    }
                    self.committed = 0;
                }
                source.last_time = Some(time);
            }
            (None, Some(previous)) => entry.timestamp = previous,
            (None, None) if source.lines <= MAX_LEADING_LINES => source.leading.push(id),
            (None, None) => source.leading.clear(),
        }

        if source.visible && self.filter.matches(&entry) {
            self.view.push(id);
        }
        self.entries.push(entry);
    }

    /// What entries are ordered by, with ties going to the first to arrive
    fn key(&self, id: usize) -> (DateTime<Local>, usize) {
        let entry = &self.entries[id];
        match self.sort_by {
            SortBy::Time => self.time_key(id),
            SortBy::Arrival => (entry.arrived, id),
        }
    }

    /// Put newly added entries in their place in the view
    pub fn commit(&mut self) {
        let mut view = std::mem::take(&mut self.view);
        let key = |id: usize| self.key(id);
        let (sorted, added) = view.split_at(self.committed);
        if let Some(earliest) = added.iter().map(|&id| key(id)).min() {
            // Usually everything new belongs at the end, leaving little to sort
            let start = sorted.partition_point(|&id| key(id) < earliest);
            view[start..].sort_by_key(|&id| key(id));
        }
        self.view = view;
        self.committed = self.view.len();
    }

    /// Number of entries, including hidden ones
    pub fn total(&self) -> usize {
        self.entries.len()
    }

    pub fn entry(&self, id: usize) -> Option<&LogEntry> {
        self.entries.get(id)
    }

    /// An entry's place in time, whatever the view is sorted by
    pub fn time_key(&self, id: usize) -> (DateTime<Local>, usize) {
        (self.entries[id].timestamp, id)
    }

    /// Whether an entry passes the filter
    pub fn is_visible(&self, id: usize) -> bool {
        id < self.total() && self.id_at(self.position_of(id)) == Some(id)
    }

    /// Number of entries that pass the filter
    pub fn len(&self) -> usize {
        self.view.len()
    }

    /// The entry at a position in the view
    pub fn get(&self, position: usize) -> Option<&LogEntry> {
        self.view.get(position).map(|&id| &self.entries[id])
    }

    pub fn id_at(&self, position: usize) -> Option<usize> {
        self.view.get(position).copied()
    }

    /// Position of an entry, or of its nearest neighbour if it's hidden
    pub fn position_of(&self, id: usize) -> usize {
        let key = self.key(id);
        self.view
            .partition_point(|&id| self.key(id) < key)
            .min(self.len().saturating_sub(1))
    }

    /// Closest match at or after a position
    pub fn find_forward(&self, regex: &Regex, from: usize) -> Option<usize> {
        (from..self.len()).find(|&i| self.get(i).is_some_and(|e| regex.is_match(e.plain())))
    }

    /// Closest match before a position
    pub fn find_backward(&self, regex: &Regex, before: usize) -> Option<usize> {
        (0..before.min(self.len()))
            .rev()
            .find(|&i| self.get(i).is_some_and(|e| regex.is_match(e.plain())))
    }

    pub fn update_filter_from_settings(&mut self, settings: &LogSettings) {
        self.filter.sources = settings.sources.clone();
        self.filter.filter_in = settings.filter_in.clone();
        self.filter.filter_out = settings.filter_out.clone();
        self.filter.min_level = settings.min_level;
        self.sort_by = settings.sort_by;
        self.rebuild();
    }

    fn rebuild(&mut self) {
        for source in self.sources.values_mut() {
            source.visible = self.filter.sources.is_visible(&source.name);
        }
        let (sources, filter) = (&self.sources, &self.filter);
        self.view.clear();
        self.view.extend(
            self.entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| sources[&entry.source].visible && filter.matches(entry))
                .map(|(id, _)| id),
        );
        self.committed = 0;
        self.commit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn contents(storage: &LogStorage) -> Vec<&str> {
        (0..storage.len())
            .map(|i| storage.get(i).unwrap().plain())
            .collect()
    }

    fn at(seconds: i64, source: &str, content: &str) -> LogEntry {
        let mut entry = LogEntry::new(source, content);
        entry.logged = Some(DateTime::UNIX_EPOCH.with_timezone(&Local) + Duration::seconds(seconds));
        entry.timestamp = entry.logged.unwrap();
        entry
    }

    #[test]
    fn hides_sources_with_capitals_in_their_name() {
        let mut storage = LogStorage::new();
        storage.add_entry(LogEntry::new("App.log", "one"));
        storage.add_entry(LogEntry::new("b.log", "two"));
        let mut settings = LogSettings::default();
        settings.sources.set("App.log", false);
        storage.update_filter_from_settings(&settings);
        assert_eq!(contents(&storage), ["two"]);

        // New entries respect it too
        storage.add_entry(LogEntry::new("App.log", "three"));
        storage.add_entry(LogEntry::new("b.log", "four"));
        storage.commit();
        assert_eq!(contents(&storage), ["two", "four"]);
    }

    #[test]
    fn merges_late_entries_by_time() {
        let mut storage = LogStorage::new();
        for (time, text) in [(1, "a1"), (3, "a3"), (5, "a5")] {
            storage.add_entry(at(time, "a", text));
        }
        storage.commit();
        for (time, text) in [(4, "b4"), (2, "b2"), (3, "b3"), (6, "b6")] {
            storage.add_entry(at(time, "b", text));
        }
        storage.commit();
        assert_eq!(contents(&storage), ["a1", "b2", "a3", "b3", "b4", "a5", "b6"]);
    }

    #[test]
    fn filters_and_finds_by_regex() {
        let mut storage = LogStorage::new();
        for (time, text) in ["GET /a", "GET /health", "POST /b", "GET /c"].iter().enumerate() {
            storage.add_entry(at(time as i64, "a", text));
        }
        storage.commit();
        let get = Regex::new("GET").unwrap();
        assert_eq!(storage.find_forward(&get, 2), Some(3));
        assert_eq!(storage.find_backward(&get, 1), Some(0));
        assert_eq!(storage.find_backward(&get, 0), None);

        let mut settings = LogSettings::default();
        settings.filter_in = Some(get);
        settings.filter_out = Some(Regex::new("health").unwrap());
        storage.update_filter_from_settings(&settings);
        assert_eq!(contents(&storage), ["GET /a", "GET /c"]);
    }

    fn load(lines: &[(&str, &str)]) -> LogStorage {
        let mut storage = LogStorage::new();
        for (source, line) in lines {
            storage.add_entry(LogEntry::new(*source, *line));
            storage.commit();
        }
        storage
    }

    #[test]
    fn keeps_lines_without_a_time_next_to_their_neighbours() {
        let mut storage = load(&[
            ("a", "header"),
            ("a", "2025-01-01 10:00:00 ERROR a1"),
            ("a", "  at trace"),
            ("a", "2025-01-01 10:00:02 INFO a2"),
            ("b", "2025-01-01 10:00:01 INFO b1"),
        ]);
        let starts = |storage: &LogStorage| -> Vec<String> {
            contents(storage)
                .iter()
                .map(|line| line.split(' ').next_back().unwrap().to_string())
                .collect()
        };
        assert_eq!(starts(&storage), ["header", "a1", "trace", "b1", "a2"]);

        // The trace belongs to the error, so it passes the level filter too
        let mut settings = LogSettings::default();
        settings.min_level = Some(Level::Warn);
        storage.update_filter_from_settings(&settings);
        assert_eq!(starts(&storage), ["a1", "trace"]);

        settings.min_level = None;
        settings.sort_by = SortBy::Arrival;
        storage.update_filter_from_settings(&settings);
        assert_eq!(starts(&storage), ["header", "a1", "trace", "a2", "b1"]);
    }

    #[test]
    fn numbers_lines_per_source() {
        let mut storage = LogStorage::new();
        for (time, source) in [(1, "a"), (2, "b"), (3, "a")] {
            storage.add_entry(at(time, source, "x"));
        }
        storage.commit();
        let numbers: Vec<_> = (0..3).map(|i| storage.get(i).unwrap().line_number).collect();
        assert_eq!(numbers, [1, 1, 2]);
    }
}
