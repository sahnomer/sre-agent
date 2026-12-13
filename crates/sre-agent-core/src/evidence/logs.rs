//! Log search with pattern grouping.
//!
//! Raw log lines are the most token-hungry evidence there is. `logs_search` therefore groups
//! matching lines into templates (numbers, ids, IPs and quoted values masked as `<*>`), reports
//! counts with first/last seen, and only then shows the most recent raw lines.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, LazyLock};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use regex::Regex;
use serde_json::{Value, json};

use super::backend::{LogQuery, LogRecord, LogsBackend};
use super::{Args, EvidenceError, EvidenceSource, ToolContext, object_schema, time_range_props};
use crate::llm::ToolSpec;
use crate::text::clip;
use crate::time::{fmt_ts, within};

pub struct LogsTools {
    backend: Arc<dyn LogsBackend>,
}

impl LogsTools {
    pub fn new(backend: Arc<dyn LogsBackend>) -> Self {
        Self { backend }
    }
}

/// Client-side evaluation of a [`LogQuery`] (fixtures, and post-filtering for live backends).
pub struct LogMatcher<'a> {
    query: &'a LogQuery,
    pattern: Option<Regex>,
}

impl<'a> LogMatcher<'a> {
    pub fn new(query: &'a LogQuery) -> Result<Self, EvidenceError> {
        let pattern = query
            .pattern
            .as_deref()
            .map(|p| {
                regex::RegexBuilder::new(p).case_insensitive(true).build().or_else(|_| {
                    regex::RegexBuilder::new(&regex::escape(p))
                        .case_insensitive(true)
                        .build()
                })
            })
            .transpose()
            .map_err(|e| EvidenceError::InvalidArgs(format!("invalid pattern: {e}")))?;
        Ok(Self { query, pattern })
    }

    pub fn matches(&self, l: &LogRecord) -> bool {
        let q = self.query;
        self.pattern.as_ref().is_none_or(|re| re.is_match(&l.message))
            && q.source.as_deref().is_none_or(|s| l.source.starts_with(s))
            && q.level
                .as_deref()
                .is_none_or(|lvl| level_at_least(l.level.as_deref(), lvl))
            && within(l.ts, q.start, q.end)
    }
}

fn level_rank(level: &str) -> u8 {
    match level.to_ascii_lowercase().as_str() {
        "trace" => 0,
        "debug" => 1,
        "info" | "notice" => 2,
        "warn" | "warning" => 3,
        "error" | "err" => 4,
        "fatal" | "critical" | "panic" | "crit" => 5,
        _ => 2,
    }
}

fn level_at_least(actual: Option<&str>, min: &str) -> bool {
    actual.is_some_and(|a| level_rank(a) >= level_rank(min))
}

static MASKS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (r#""[^"]{0,200}""#, "\"<*>\""),
        (r"\b[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\b", "<uuid>"),
        (r"\b\d{1,3}(?:\.\d{1,3}){3}(?::\d+)?\b", "<ip>"),
        (r"\b\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z?\b", "<ts>"),
        (r"\b(?:0x)?[0-9a-fA-F]*\d[0-9a-fA-F]*[a-fA-F][0-9a-fA-F]*\b|\b[0-9a-fA-F]*[a-fA-F][0-9a-fA-F]*\d[0-9a-fA-F]*\b", "<hex>"),
        (r"\b[A-Z][A-Z_]*\d[A-Z0-9_]*\b", "<id>"),
        (r"\b\d+(?:\.\d+)?(?:ms|s|MB|KB|Mi|Gi)?\b", "<n>"),
    ]
    .into_iter()
    .map(|(p, r)| (Regex::new(p).expect("static regex"), r))
    .collect()
});

/// Masks variable parts of a log message so similar lines share a template.
pub fn template(message: &str) -> String {
    static STATUS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(status|code|status_code)=([1-5])\d\d\b").expect("static regex"));
    let mut t = STATUS.replace_all(&clip(message, 300), "${1}=${2}xx").into_owned();
    for (re, rep) in MASKS.iter() {
        t = re.replace_all(&t, *rep).into_owned();
    }
    t
}

struct Group {
    count: usize,
    first: Option<DateTime<Utc>>,
    last: Option<DateTime<Utc>>,
    sources: BTreeMap<String, usize>,
    level: Option<String>,
}

fn source_group(source: &str) -> String {
    // namespace/pod/container -> keep as is; it tells the model *which* pods are affected.
    source.to_string()
}

/// Renders matching lines as template groups plus recent raw samples.
pub fn render_grouped(lines: &[LogRecord], raw_samples: usize) -> String {
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    for l in lines {
        let g = groups.entry(template(&l.message)).or_insert(Group {
            count: 0,
            first: None,
            last: None,
            sources: BTreeMap::new(),
            level: l.level.clone(),
        });
        g.count += 1;
        g.first = match (g.first, l.ts) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        g.last = match (g.last, l.ts) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        *g.sources.entry(source_group(&l.source)).or_default() += 1;
    }
    let mut sorted: Vec<(&String, &Group)> = groups.iter().collect();
    sorted.sort_by(|a, b| b.1.count.cmp(&a.1.count).then(a.1.first.cmp(&b.1.first)));
    let ts = |t: Option<DateTime<Utc>>| t.map_or_else(|| "?".into(), |t| fmt_ts(&t));
    let mut out = format!("{} matching line(s) in {} pattern(s):\n", lines.len(), groups.len());
    for (tpl, g) in sorted.iter().take(15) {
        let srcs: Vec<String> = g.sources.iter().take(6).map(|(s, n)| format!("{s}×{n}")).collect();
        let more = if g.sources.len() > 6 {
            format!(" +{} more sources", g.sources.len() - 6)
        } else {
            String::new()
        };
        let _ = writeln!(
            out,
            "- {}× [{}] {} | first {} last {} | from: {}{}",
            g.count,
            g.level.as_deref().unwrap_or("-"),
            tpl,
            ts(g.first),
            ts(g.last),
            srcs.join(", "),
            more
        );
    }
    if sorted.len() > 15 {
        let _ = writeln!(out, "… {} more patterns", sorted.len() - 15);
    }
    if raw_samples > 0 {
        out.push_str("Most recent lines:\n");
        for l in lines
            .iter()
            .rev()
            .take(raw_samples)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            let _ = writeln!(
                out,
                "{} [{}] {} {}",
                ts(l.ts),
                l.source,
                l.level.as_deref().unwrap_or("-"),
                clip(&l.message, 400)
            );
        }
    }
    out
}

#[async_trait]
impl EvidenceSource for LogsTools {
    fn name(&self) -> &str {
        "logs"
    }

    fn tools(&self) -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "logs_search".into(),
            description: format!(
                "Search application logs across all services ({}). Matching lines are grouped into patterns with counts, first/last seen and which sources emitted them, followed by the most recent raw lines.",
                self.backend.describe()
            ),
            input_schema: object_schema(
                time_range_props(),
                json!({
                    "pattern": {"type": "string", "description": "Case-insensitive regex over the message, e.g. 'error|exception|timeout'."},
                    "source": {"type": "string", "description": "Source prefix, e.g. 'shop/orders-api' (namespace/pod prefix) or a log stream prefix."},
                    "level": {"type": "string", "description": "Minimum level: debug, info, warn, error."},
                    "limit": {"type": "integer", "description": "Max lines fetched before grouping (default 500)."},
                    "raw_samples": {"type": "integer", "description": "How many raw recent lines to show (default 8)."}
                }),
                &[],
            ),
        }]
    }

    async fn call(&self, tool: &str, args: &Value, ctx: &ToolContext) -> Result<String, EvidenceError> {
        if tool != "logs_search" {
            return Err(EvidenceError::UnknownTool(tool.to_string()));
        }
        let a = Args(args);
        let (start, end) = ctx.window.resolve(a.str("start"), a.str("end"));
        let q = LogQuery {
            pattern: a.str("pattern").map(str::to_string),
            source: a.str("source").map(str::to_string),
            level: a.str("level").map(str::to_string),
            start,
            end,
            limit: a.usize("limit", 500, 5_000),
        };
        let mut lines = self.backend.search(&q).await?;
        lines.sort_by_key(|l| l.ts);
        if lines.len() > q.limit {
            lines.drain(..lines.len() - q.limit);
        }
        if lines.is_empty() {
            return Ok("No matching log lines.".into());
        }
        let raw_samples = args
            .get("raw_samples")
            .and_then(Value::as_u64)
            .map_or(8, |n| n.min(50) as usize);
        Ok(render_grouped(&lines, raw_samples))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::parse_ts;

    fn rec(ts: &str, source: &str, level: &str, msg: &str) -> LogRecord {
        LogRecord {
            ts: parse_ts(ts),
            source: source.into(),
            level: Some(level.into()),
            message: msg.into(),
        }
    }

    #[test]
    fn templates_mask_variables() {
        let a = template("GetItem failed RequestID: 7f3a9c2e-1b2d-4c5e-8f90-123456789abc after 3 attempts in 812ms");
        let b = template("GetItem failed RequestID: 0a1b2c3d-1b2d-4c5e-8f90-abcdefabcdef after 3 attempts in 95ms");
        assert_eq!(a, b);
    }

    #[test]
    fn groups_lines_and_filters_level() {
        let lines = vec![
            rec(
                "2026-12-01T10:01:00Z",
                "shop/api-1/app",
                "error",
                "timeout after 30s calling 10.0.1.5:443",
            ),
            rec(
                "2026-12-01T10:02:00Z",
                "shop/api-2/app",
                "error",
                "timeout after 31s calling 10.0.1.6:443",
            ),
            rec("2026-12-01T10:03:00Z", "shop/api-1/app", "info", "request ok"),
        ];
        let q = LogQuery {
            level: Some("warn".into()),
            ..LogQuery::default()
        };
        let m = LogMatcher::new(&q).unwrap();
        let errors: Vec<LogRecord> = lines.into_iter().filter(|l| m.matches(l)).collect();
        assert_eq!(errors.len(), 2);
        let out = render_grouped(&errors, 1);
        assert!(out.contains("2 matching line(s) in 1 pattern(s)"), "{out}");
        assert!(out.contains("shop/api-1/app×1"), "{out}");
    }
}
