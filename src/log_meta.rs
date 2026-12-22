//! Finds the time and level a log line was written with.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;

use jiff::civil::DateTime;
use jiff::tz::{Offset, TimeZone};
use jiff::{SignedDuration, Timestamp, ZonedDateTime};
use regex::{Captures, Regex};
use serde::de::IgnoredAny;
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

impl Level {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name.to_lowercase().as_str() {
            "trace" => Level::Trace,
            "debug" => Level::Debug,
            "info" | "notice" => Level::Info,
            "warn" | "warning" => Level::Warn,
            "error" | "err" => Level::Error,
            "fatal" | "critical" | "crit" | "alert" | "emerg" | "panic" => Level::Fatal,
            _ => return None,
        })
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct LineMeta {
    pub time: Option<Timestamp>,
    pub level: Option<Level>,
    pub is_json: bool,
}

/// Times and levels come early in a line, so there's no need to search all of it
const SEARCH_LENGTH: usize = 160;

impl LineMeta {
    pub fn parse(line: &str) -> Self {
        let trimmed = line.trim_start();
        if trimmed.starts_with('{') {
            if let Ok(fields) = serde_json::from_str::<JsonFields>(trimmed) {
                return fields.into_meta();
            }
        }

        let mut end = line.len().min(SEARCH_LENGTH);
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        let start = &line[..end];
        Self {
            time: parse_time(start),
            level: parse_level(start),
            is_json: trimmed.starts_with('[') && serde_json::from_str::<IgnoredAny>(trimmed).is_ok(),
        }
    }
}

/// The names that common structured loggers use
#[derive(Deserialize)]
struct JsonFields {
    timestamp: Option<Value>,
    #[serde(rename = "@timestamp")]
    at_timestamp: Option<Value>,
    time: Option<Value>,
    ts: Option<Value>,
    level: Option<Value>,
    severity: Option<Value>,
    lvl: Option<Value>,
}

impl JsonFields {
    fn into_meta(self) -> LineMeta {
        let times = [self.timestamp, self.at_timestamp, self.time, self.ts];
        let levels = [self.level, self.severity, self.lvl];
        LineMeta {
            time: times.iter().flatten().find_map(json_time),
            level: levels.iter().flatten().find_map(json_level),
            is_json: true,
        }
    }
}

fn json_time(value: &Value) -> Option<Timestamp> {
    match value {
        Value::String(text) => parse_time(text),
        Value::Number(number) => {
            // Tell the unit from the size: any date since 1973 fits one range
            let number = number.as_f64()?;
            let seconds = match number {
                n if n >= 1e17 => n / 1e9,
                n if n >= 1e14 => n / 1e6,
                n if n >= 1e11 => n / 1e3,
                n if n >= 1e8 => n,
                _ => return None,
            };
            Timestamp::from_microsecond((seconds * 1e6) as i64).ok()
        }
        _ => None,
    }
}

fn json_level(value: &Value) -> Option<Level> {
    match value {
        Value::String(name) => Level::parse(name),
        // Used by pino and bunyan
        Value::Number(number) => Some(match number.as_u64()? {
            10 => Level::Trace,
            20 => Level::Debug,
            30 => Level::Info,
            40 => Level::Warn,
            50 => Level::Error,
            60 => Level::Fatal,
            _ => return None,
        }),
        _ => None,
    }
}

static LEVEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?-u:\b)(TRACE|DEBUG|INFO|NOTICE|WARN|WARNING|ERROR|ERR|FATAL|CRITICAL|PANIC)(?-u:\b)",
        r#"|(?-u:\b)(?:level|lvl|severity)="?([a-zA-Z]+)"#,
        r"|\[(?:[a-z_]+:)?(trace|debug|info|notice|warn|warning|error|crit|alert|emerg)\]",
    ))
    .unwrap()
});

fn parse_level(text: &str) -> Option<Level> {
    let captures = LEVEL.captures(text)?;
    let name = captures.iter().skip(1).flatten().next()?;
    Level::parse(name.as_str())
}

/// 2025-03-24T15:16:16.123Z, 2025-03-24 15:16:16,123 and 2025/03/24 15:16:16
static ISO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"([0-9]{4})[-/]([0-9]{2})[-/]([0-9]{2})[T ]([0-9]{2}):([0-9]{2}):([0-9]{2})",
        r"(?:[.,]([0-9]{1,9}))?(?: ?(Z|[+-][0-9]{2}:?[0-9]{2}))?",
    ))
    .unwrap()
});

/// 24/Mar/2025:15:16:16 +0000, used by web servers
static ACCESS_LOG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"([0-9]{2})/([A-Z][a-z]{2})/([0-9]{4}):([0-9]{2}):([0-9]{2}):([0-9]{2}) ([+-][0-9]{4})",
    )
    .unwrap()
});

/// Mar 24 15:16:16, used by syslog
static SYSLOG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:<[0-9]+>)?([A-Z][a-z]{2}) +([0-9]{1,2}) ([0-9]{2}):([0-9]{2}):([0-9]{2})")
        .unwrap()
});

pub fn parse_time(text: &str) -> Option<Timestamp> {
    // Every format has a colon, so this quickly rules out most other lines
    if !text.contains(':') {
        return None;
    }
    if let Some(found) = ISO.captures(text) {
        let nanos = found.get(7).map_or(0, |fraction| {
            format!("{:0<9}", fraction.as_str()).parse().unwrap_or(0)
        });
        let [year, month, day, hour, minute, second] = [1, 2, 3, 4, 5, 6].map(|i| number(&found, i));
        let time = civil(year, month, day, hour, minute, second, nanos)?;
        return in_zone(time, found.get(8).map(|zone| zone.as_str()));
    }
    if let Some(found) = ACCESS_LOG.captures(text) {
        let [day, year, hour, minute, second] = [1, 3, 4, 5, 6].map(|i| number(&found, i));
        let time = civil(year, month(&found[2])?, day, hour, minute, second, 0)?;
        return in_zone(time, Some(&found[7]));
    }
    let found = SYSLOG.captures(text)?;
    let [day, hour, minute, second] = [2, 3, 4, 5].map(|i| number(&found, i));
    let month = month(&found[1])?;
    let in_year = |year| in_zone(civil(year, month, day, hour, minute, second, 0)?, None);
    // There's no year, so assume the most recent one that isn't in the future
    let now = ZonedDateTime::now();
    let tomorrow = now.timestamp() + SignedDuration::from_hours(24);
    in_year(now.year())
        .filter(|time| *time <= tomorrow)
        .or_else(|| in_year(now.year() - 1))
}

/// None if there's no such date or time
fn civil(year: i16, month: i16, day: i16, hour: i16, minute: i16, second: i16, nanos: i32) -> Option<DateTime> {
    let [month, day, hour, minute, second] = [month, day, hour, minute, second].map(|n| n as i8);
    DateTime::new(year, month, day, hour, minute, second, nanos).ok()
}

fn number(captures: &Captures, group: usize) -> i16 {
    captures[group].parse().unwrap_or(0)
}

fn month(name: &str) -> Option<i16> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let index = MONTHS.iter().position(|month| *month == name)?;
    Some(index as i16 + 1)
}

/// The zone the user is in
pub static LOCAL: LazyLock<TimeZone> = LazyLock::new(TimeZone::system);

static ASSUME_UTC: AtomicBool = AtomicBool::new(false);

/// Take times without a zone to be UTC. Set this before reading any lines.
pub fn assume_utc() {
    ASSUME_UTC.store(true, Ordering::Relaxed);
}

/// Times without a zone are taken to be local, unless `assume_utc` was called
fn in_zone(time: DateTime, zone: Option<&str>) -> Option<Timestamp> {
    let offset = match zone {
        None if ASSUME_UTC.load(Ordering::Relaxed) => 0,
        None => return LOCAL.to_timestamp(time).ok(),
        Some("Z") => 0,
        Some(zone) => {
            let digits: i32 = zone[1..].replace(':', "").parse().ok()?;
            let seconds = (digits / 100 * 60 + digits % 100) * 60;
            if zone.starts_with('-') { -seconds } else { seconds }
        }
    };
    Offset::from_seconds(offset).ok()?.to_timestamp(time).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(line: &str) -> Option<String> {
        let time = LineMeta::parse(line).time?;
        Some(time.strftime("%F %T%.3f").to_string())
    }

    fn local(line: &str) -> Option<String> {
        let time = LineMeta::parse(line).time?;
        Some(LOCAL.to_datetime(time).strftime("%F %T%.3f").to_string())
    }

    #[test]
    fn parses_common_time_formats() {
        let expected = Some("2025-03-24 15:16:16.000".to_string());
        for line in [
            "2025-03-24T15:16:16Z started",
            "[2025-03-24 17:16:16 +0200] started",
            r#"1.2.3.4 - - [24/Mar/2025:10:16:16 -0500] "GET / HTTP/1.1" 200"#,
            r#"{"time":"2025-03-24T15:16:16Z"}"#,
            r#"{"ts":1742829376,"msg":"x"}"#,
            r#"{"time":1742829376000}"#,
        ] {
            assert_eq!(utc(line), expected, "{line}");
        }
        let expected = Some("2025-03-24 15:16:16.120".to_string());
        assert_eq!(local("2025-03-24 15:16:16,12 INFO x"), expected);
        assert_eq!(local("2025/03/24 15:16:16.120 x"), expected);
    }

    #[test]
    fn syslog_times_are_never_in_the_future() {
        let time = LineMeta::parse("Mar  4 05:06:07 host app[1]: x").time.unwrap();
        assert_eq!(LOCAL.to_datetime(time).strftime("%m-%d %T").to_string(), "03-04 05:06:07");
        assert!(time <= Timestamp::now() + SignedDuration::from_hours(24));
    }

    #[test]
    fn copes_with_clocks_changing() {
        // Local times that are skipped or repeated in some zones still parse
        for line in ["2025-03-09 02:30:00 x", "2025-11-02 01:30:00 x", "2025-03-30 01:30:00 x"] {
            assert!(LineMeta::parse(line).time.is_some(), "{line}");
        }
    }

    #[test]
    fn rejects_things_that_are_not_times() {
        for line in ["", "é: hello", "2025-13-45 99:99:99", "at 10:30 we met", r#"{"ts":5}"#] {
            assert_eq!(LineMeta::parse(line).time, None, "{line}");
        }
    }

    #[test]
    fn parses_levels() {
        let level = |line| LineMeta::parse(line).level;
        assert_eq!(level("2025-03-24 15:16:16 WARN x"), Some(Level::Warn));
        assert_eq!(level("time=x level=error msg=y"), Some(Level::Error));
        assert_eq!(level("[core:error] x"), Some(Level::Error));
        assert_eq!(level(r#"{"level":"fatal"}"#), Some(Level::Fatal));
        assert_eq!(level(r#"{"level":30}"#), Some(Level::Info));
        assert_eq!(level("finished with no error"), None);
        assert_eq!(level("INFORMATION"), None);
    }
}
