//! Time parsing helpers and the investigation time window.

use chrono::{DateTime, Duration, NaiveDateTime, TimeZone, Utc};
use serde_json::Value;

/// Parses the timestamp formats found in alerts, Kubernetes objects, CloudTrail records and
/// logs: RFC 3339, CloudWatch's `2026-12-01T10:07:00.000+0000`, and unix seconds/millis.
pub fn parse_ts(s: &str) -> Option<DateTime<Utc>> {
    let s = s.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc));
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M:%S%z",
        "%Y-%m-%d %H:%M:%S%.f%z",
    ] {
        if let Ok(dt) = DateTime::parse_from_str(s, fmt) {
            return Some(dt.with_timezone(&Utc));
        }
    }
    for fmt in ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(Utc.from_utc_datetime(&naive));
        }
    }
    s.parse::<f64>().ok().and_then(from_unix_guess)
}

/// Interprets a JSON value (string or number) as a timestamp.
pub fn value_ts(v: &Value) -> Option<DateTime<Utc>> {
    match v {
        Value::String(s) => parse_ts(s),
        Value::Number(n) => n.as_f64().and_then(from_unix_guess),
        _ => None,
    }
}

fn from_unix_guess(x: f64) -> Option<DateTime<Utc>> {
    // Heuristic: values above 1e12 are milliseconds.
    let secs = if x > 1e12 { x / 1000.0 } else { x };
    Utc.timestamp_opt(secs.trunc() as i64, 0).single()
}

/// Parses a relative duration like `90m`, `2h`, `30s`, `1d`.
pub fn parse_duration(s: &str) -> Option<Duration> {
    let s = s.trim().trim_start_matches('-');
    let (num, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit())?);
    let n: i64 = num.parse().ok()?;
    match unit {
        "s" => Some(Duration::seconds(n)),
        "m" => Some(Duration::minutes(n)),
        "h" => Some(Duration::hours(n)),
        "d" => Some(Duration::days(n)),
        _ => None,
    }
}

/// Formats a timestamp compactly for tool output (`2026-12-01T10:02:11Z`).
pub fn fmt_ts(ts: &DateTime<Utc>) -> String {
    ts.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// The time frame an investigation looks at. Tools use it to default `start`/`end`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeWindow {
    /// When the incident was detected (alert time). Relative durations are measured from here.
    pub anchor: DateTime<Utc>,
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
}

impl TimeWindow {
    /// A bounded window around an incident: `lookback` before and `lookahead` after the anchor.
    pub fn around(anchor: DateTime<Utc>, lookback: Duration, lookahead: Duration) -> Self {
        Self {
            anchor,
            start: Some(anchor - lookback),
            end: Some(anchor + lookahead),
        }
    }

    /// An unbounded window (used for fixtures: the snapshot *is* the window).
    pub fn unbounded(anchor: DateTime<Utc>) -> Self {
        Self {
            anchor,
            start: None,
            end: None,
        }
    }

    /// Resolves optional `start`/`end` tool arguments. Each may be an absolute timestamp or a
    /// relative duration measured back from the anchor (`"45m"` = 45 minutes before the alert).
    pub fn resolve(&self, start: Option<&str>, end: Option<&str>) -> (Option<DateTime<Utc>>, Option<DateTime<Utc>>) {
        let parse = |s: &str| parse_ts(s).or_else(|| parse_duration(s).map(|d| self.anchor - d));
        (start.and_then(parse).or(self.start), end.and_then(parse).or(self.end))
    }

    /// Resolves to a concrete range (needed by live APIs that require bounds).
    pub fn resolve_bounded(&self, start: Option<&str>, end: Option<&str>) -> (DateTime<Utc>, DateTime<Utc>) {
        let (s, e) = self.resolve(start, end);
        let s = s.unwrap_or(self.anchor - Duration::hours(2));
        let e = e
            .unwrap_or(self.anchor + Duration::minutes(30))
            .max(s + Duration::minutes(1));
        (s, e)
    }
}

/// `true` when `ts` lies within the optional bounds. Unknown timestamps are kept.
pub fn within(ts: Option<DateTime<Utc>>, start: Option<DateTime<Utc>>, end: Option<DateTime<Utc>>) -> bool {
    match ts {
        None => true,
        Some(t) => start.is_none_or(|s| t >= s) && end.is_none_or(|e| t <= e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cloudwatch_and_rfc3339() {
        let a = parse_ts("2026-12-01T10:07:00.000+0000").unwrap();
        let b = parse_ts("2026-12-01T10:07:00Z").unwrap();
        assert_eq!(a, b);
        assert_eq!(
            parse_ts("1796119200").unwrap(),
            parse_ts("2026-12-01T10:00:00Z").unwrap()
        );
    }

    #[test]
    fn resolves_relative_window() {
        let anchor = parse_ts("2026-12-01T10:00:00Z").unwrap();
        let w = TimeWindow::unbounded(anchor);
        let (s, e) = w.resolve(Some("30m"), None);
        assert_eq!(s.unwrap(), parse_ts("2026-12-01T09:30:00Z").unwrap());
        assert!(e.is_none());
    }
}
