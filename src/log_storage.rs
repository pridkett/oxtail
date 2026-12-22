use std::collections::HashMap;
use std::sync::Arc;

use chrono::{DateTime, Local};
use regex::Regex;

use crate::log_entry::LogEntry;
use crate::settings::{LogSettings, SourceVisibility};

/// Encapsulates filtering logic for log entries
#[derive(Default)]
struct Filter {
    sources: SourceVisibility,
    filter_in: Option<Regex>,
    filter_out: Option<Regex>,
}

impl Filter {
    /// Check everything except source visibility, which is cached per source
    fn matches(&self, entry: &LogEntry) -> bool {
        let included = |regex: &Regex| regex.is_match(entry.plain());
        self.filter_in.as_ref().map_or(true, included)
            && !self.filter_out.as_ref().is_some_and(included)
    }
}

/// Identifies an entry by its place in the ordering
pub type EntryKey = (DateTime<Local>, usize);

struct Source {
    name: Arc<str>,
    lines: usize,
    visible: bool,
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
                visible: self.filter.sources.is_visible(&entry.source),
            };
            self.sources.insert(entry.source.clone(), source);
        }
        let source = self.sources.get_mut(&entry.source).unwrap();
        source.lines += 1;
        entry.line_number = source.lines;
        entry.source = source.name.clone(); // Share one copy of the name

        if source.visible && self.filter.matches(&entry) {
            self.view.push(self.entries.len());
        }
        self.entries.push(entry);
    }

    /// Entries are ordered by time, then by arrival
    fn key(entries: &[LogEntry], id: usize) -> EntryKey {
        (entries[id].timestamp, id)
    }

    /// Put newly added entries in their place in the view
    pub fn commit(&mut self) {
        let entries = &self.entries;
        let key = |id: usize| Self::key(entries, id);
        let (sorted, added) = self.view.split_at(self.committed);
        if let Some(earliest) = added.iter().map(|&id| key(id)).min() {
            // Usually everything new belongs at the end, leaving little to sort
            let start = sorted.partition_point(|&id| key(id) < earliest);
            self.view[start..].sort_by_key(|&id| key(id));
        }
        self.committed = self.view.len();
    }

    /// Number of entries that pass the filter
    pub fn len(&self) -> usize {
        self.view.len()
    }

    /// The entry at a position in the view
    pub fn get(&self, position: usize) -> Option<&LogEntry> {
        self.view.get(position).map(|&id| &self.entries[id])
    }

    pub fn key_at(&self, position: usize) -> Option<EntryKey> {
        self.view.get(position).map(|&id| Self::key(&self.entries, id))
    }

    /// Position of an entry, or of its nearest neighbour if it's hidden
    pub fn position_of(&self, key: EntryKey) -> usize {
        self.view
            .partition_point(|&id| Self::key(&self.entries, id) < key)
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
        entry.timestamp = DateTime::UNIX_EPOCH.with_timezone(&Local) + Duration::seconds(seconds);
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
