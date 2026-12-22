//! Answers questions about the logs without changing what's on screen.

use jiff::{SignedDuration, Timestamp};
use regex::Regex;

use crate::log_entry::LogEntry;
use crate::log_meta::{parse_time, Level, LOCAL};
use crate::log_storage::LogStorage;
use crate::session::{Line, Lines, Query};
use crate::settings::parse_pattern;

const DEFAULT_LIMIT: usize = 100;
const MAX_LIMIT: usize = 1000;

/// Limits that keep a reply from flooding whoever asked
const MAX_LINE_CHARS: usize = 4_000;
const MAX_TOTAL_CHARS: usize = 60_000;

pub fn read(logs: &LogStorage, query: &Query) -> Result<Lines, String> {
    let pattern = parse_optional(&query.pattern)?;
    let exclude = parse_optional(&query.exclude)?;
    let min_level = match &query.min_level {
        Some(name) => Some(Level::parse(name).ok_or(format!("Unknown level: {name}"))?),
        None => None,
    };
    let since = query.since.as_deref().map(parse_when).transpose()?;
    let until = query.until.as_deref().map(parse_when).transpose()?;
    if let Some(id) = query.before {
        logs.entry(id).ok_or(format!("No line has id {id}"))?;
    }
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);

    let matches = |id: usize, entry: &LogEntry| {
        let source = query.source.as_ref();
        source.is_none_or(|source| source.to_lowercase() == entry.source.to_lowercase())
            && min_level.is_none_or(|min| entry.level >= Some(min))
            && since.is_none_or(|since| entry.timestamp >= since)
            && until.is_none_or(|until| entry.timestamp <= until)
            && query.before.is_none_or(|before| logs.time_key(id) < logs.time_key(before))
            && pattern.as_ref().is_none_or(|regex| regex.is_match(entry.plain()))
            && !exclude.as_ref().is_some_and(|regex| regex.is_match(entry.plain()))
    };
    let first = query.after.map_or(0, |after| after.saturating_add(1));
    let mut ids: Vec<usize> = (first..logs.total())
        .filter(|&id| logs.entry(id).is_some_and(|entry| matches(id, entry)))
        .collect();
    let matched = ids.len();
    let newest = logs.total().checked_sub(1);

    if query.after.is_some() {
        // In order of arrival, so that nothing is skipped between calls
        let kept = fit(logs, ids.iter().copied(), limit);
        let cursor = if kept < matched { Some(ids[kept - 1]) } else { newest };
        ids.truncate(kept);
        ids.sort_by_key(|&id| logs.time_key(id));
        Ok(Lines { lines: lines(logs, &ids), matched, cursor })
    } else {
        ids.sort_by_key(|&id| logs.time_key(id));
        let kept = fit(logs, ids.iter().rev().copied(), limit);
        let ids = &ids[matched - kept..];
        Ok(Lines { lines: lines(logs, ids), matched, cursor: newest })
    }
}

/// The lines around one, from every source
pub fn context(logs: &LogStorage, id: usize, count: usize) -> Result<Lines, String> {
    logs.entry(id).ok_or(format!("No line has id {id}"))?;
    let count = count.min(MAX_LIMIT / 2);
    let mut ids: Vec<usize> = (0..logs.total()).collect();
    ids.sort_by_key(|&id| logs.time_key(id));
    let position = ids.partition_point(|&other| logs.time_key(other) < logs.time_key(id));
    let before = fit(logs, ids[..position].iter().rev().copied(), count);
    let after = fit(logs, ids[position + 1..].iter().copied(), count);
    let ids = &ids[position - before..=position + after];
    Ok(Lines {
        lines: lines(logs, ids),
        matched: ids.len(),
        cursor: logs.total().checked_sub(1),
    })
}

/// How many of these can be returned within the limits. At least one, if there are any.
fn fit(logs: &LogStorage, ids: impl Iterator<Item = usize>, limit: usize) -> usize {
    let mut total = 0;
    ids.take(limit)
        .enumerate()
        .take_while(|(index, id)| {
            let length = logs.entry(*id).map_or(0, |entry| entry.plain().len());
            total += length.min(MAX_LINE_CHARS);
            *index == 0 || total <= MAX_TOTAL_CHARS
        })
        .count()
}

fn lines(logs: &LogStorage, ids: &[usize]) -> Vec<Line> {
    let line = |&id: &usize| {
        let entry = logs.entry(id)?;
        let text: String = entry.plain().chars().take(MAX_LINE_CHARS).collect();
        Some(Line {
            id,
            time: entry.timestamp.display_with_offset(LOCAL.to_offset(entry.timestamp)).to_string(),
            source: entry.source.to_string(),
            line_number: entry.line_number,
            level: entry.level,
            shortened: text.len() < entry.plain().len(),
            text,
        })
    };
    ids.iter().filter_map(line).collect()
}

fn parse_optional(pattern: &Option<String>) -> Result<Option<Regex>, String> {
    pattern
        .as_deref()
        .map(|pattern| parse_pattern(pattern).map_err(|err| format!("{err}: {pattern}")))
        .transpose()
}

/// A time, or how long ago
fn parse_when(text: &str) -> Result<Timestamp, String> {
    let ago = || {
        let (number, unit) = text.split_at_checked(text.len().checked_sub(1)?)?;
        let number: i64 = number.parse().ok().filter(|number| *number >= 0)?;
        let seconds = match unit {
            "s" => 1,
            "m" => 60,
            "h" => 60 * 60,
            "d" => 24 * 60 * 60,
            _ => return None,
        };
        let duration = SignedDuration::from_secs(number.checked_mul(seconds)?);
        Timestamp::now().checked_sub(duration).ok()
    };
    ago()
        .or_else(|| parse_time(text))
        .ok_or(format!("Can't read the time {text}. Use something like 10m or 2025-03-24T15:16:16Z"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logs() -> LogStorage {
        let mut logs = LogStorage::new();
        for (source, line) in [
            ("a.log", "2025-01-01T10:00:00Z INFO one"),
            ("a.log", "2025-01-01T10:00:02Z ERROR two"),
            ("a.log", "  at trace"),
            ("b.log", "2025-01-01T10:00:01Z WARN three"),
            ("b.log", "2025-01-01T10:00:03Z INFO four"),
        ] {
            logs.add_entry(LogEntry::new(source, line));
        }
        logs.commit();
        logs
    }

    fn ids(result: &Lines) -> Vec<usize> {
        result.lines.iter().map(|line| line.id).collect()
    }

    #[test]
    fn reads_the_latest_lines_in_time_order() {
        let logs = logs();
        let query = Query { limit: Some(4), ..Default::default() };
        let result = read(&logs, &query).unwrap();
        assert_eq!(ids(&result), [3, 1, 2, 4]);
        assert_eq!((result.matched, result.cursor), (5, Some(4)));

        let query = Query { before: Some(3), ..Default::default() };
        assert_eq!(ids(&read(&logs, &query).unwrap()), [0]);
    }

    #[test]
    fn narrows_by_every_criterion() {
        let logs = logs();
        let found = |query: Query| ids(&read(&logs, &query).unwrap());
        let text = |text: &str| Some(text.to_string());
        assert_eq!(found(Query { source: text("B.LOG"), ..Default::default() }), [3, 4]);
        assert_eq!(found(Query { min_level: text("error"), ..Default::default() }), [1, 2]);
        assert_eq!(found(Query { pattern: text("t(wo|hree)"), ..Default::default() }), [3, 1]);
        assert_eq!(found(Query { exclude: text("info"), ..Default::default() }), [3, 1, 2]);
        let since = text("2025-01-01T10:00:02Z");
        assert_eq!(found(Query { since, ..Default::default() }), [1, 2, 4]);
        assert!(found(Query { since: text("10m"), ..Default::default() }).is_empty());
        assert!(read(&logs, &Query { pattern: text("("), ..Default::default() }).is_err());
        assert!(read(&logs, &Query { since: text("é"), ..Default::default() }).is_err());
    }

    #[test]
    fn cursor_never_skips_lines() {
        let logs = logs();
        let mut query = Query { after: Some(0), limit: Some(2), ..Default::default() };
        let mut seen = Vec::new();
        loop {
            let result = read(&logs, &query).unwrap();
            if result.lines.is_empty() {
                break;
            }
            seen.extend(ids(&result));
            query.after = result.cursor;
        }
        seen.sort();
        assert_eq!(seen, [1, 2, 3, 4]);
    }

    #[test]
    fn shows_lines_around_one() {
        let logs = logs();
        assert_eq!(ids(&context(&logs, 1, 1).unwrap()), [3, 1, 2]);
        assert_eq!(ids(&context(&logs, 0, 1).unwrap()), [0, 3]);
        assert!(context(&logs, 99, 1).is_err());
    }

    #[test]
    fn keeps_replies_to_a_reasonable_size() {
        let mut logs = LogStorage::new();
        for _ in 0..100 {
            logs.add_entry(LogEntry::new("a.log", "x".repeat(10_000)));
        }
        logs.commit();
        let result = read(&logs, &Query::default()).unwrap();
        assert_eq!((result.lines.len(), result.matched), (15, 100));
        assert!(result.lines[0].shortened);
    }
}
