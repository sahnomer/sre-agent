//! Comparing two scorecards (model A vs model B, prompt v1 vs v2). Cases are joined on
//! `scenario/variant`; repeats are averaged.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use comfy_table::{Table, presets::UTF8_FULL_CONDENSED};
use serde::{Deserialize, Serialize};

use super::scorecard::{CaseResult, Scorecard, Summary};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Fixed,
    Regressed,
    Better,
    Worse,
    Same,
    OnlyInA,
    OnlyInB,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompareRow {
    pub key: String,
    pub a_score: Option<f64>,
    pub b_score: Option<f64>,
    pub a_pass_rate: Option<f64>,
    pub b_pass_rate: Option<f64>,
    pub change: Change,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Comparison {
    pub a_label: String,
    pub b_label: String,
    pub a_model: String,
    pub b_model: String,
    pub a_prompt: String,
    pub b_prompt: String,
    pub a: Summary,
    pub b: Summary,
    pub rows: Vec<CompareRow>,
}

#[derive(Default)]
struct Agg {
    score: f64,
    passed: usize,
    n: usize,
}

fn aggregate(cases: &[CaseResult]) -> BTreeMap<String, Agg> {
    let mut m: BTreeMap<String, Agg> = BTreeMap::new();
    for c in cases {
        let a = m.entry(c.key()).or_default();
        a.score += c.score.composite;
        a.passed += usize::from(c.score.passed);
        a.n += 1;
    }
    m
}

/// Compares run `a` (baseline) with run `b` (candidate).
pub fn compare(a: &Scorecard, b: &Scorecard) -> Comparison {
    let (aa, bb) = (aggregate(&a.cases), aggregate(&b.cases));
    let mut keys: Vec<&String> = aa.keys().chain(bb.keys()).collect();
    keys.sort();
    keys.dedup();
    let rows = keys
        .into_iter()
        .map(|k| {
            let ra = aa.get(k).map(|x| (x.score / x.n as f64, x.passed as f64 / x.n as f64));
            let rb = bb.get(k).map(|x| (x.score / x.n as f64, x.passed as f64 / x.n as f64));
            let change = match (ra, rb) {
                (Some(_), None) => Change::OnlyInA,
                (None, Some(_)) => Change::OnlyInB,
                (Some((sa, pa)), Some((sb, pb))) => {
                    if pb > pa && pa < 0.5 && pb >= 0.5 {
                        Change::Fixed
                    } else if pb < pa && pa >= 0.5 && pb < 0.5 {
                        Change::Regressed
                    } else if sb - sa > 0.05 {
                        Change::Better
                    } else if sa - sb > 0.05 {
                        Change::Worse
                    } else {
                        Change::Same
                    }
                }
                (None, None) => Change::Same,
            };
            CompareRow {
                key: k.clone(),
                a_score: ra.map(|x| x.0),
                b_score: rb.map(|x| x.0),
                a_pass_rate: ra.map(|x| x.1),
                b_pass_rate: rb.map(|x| x.1),
                change,
            }
        })
        .collect();
    Comparison {
        a_label: a.meta.label.clone(),
        b_label: b.meta.label.clone(),
        a_model: a.meta.model_id.clone(),
        b_model: b.meta.model_id.clone(),
        a_prompt: a.meta.prompt_id.clone(),
        b_prompt: b.meta.prompt_id.clone(),
        a: a.summary.clone(),
        b: b.summary.clone(),
        rows,
    }
}

fn opt(x: Option<f64>) -> String {
    x.map_or_else(|| "—".into(), |v| format!("{v:.2}"))
}

impl Comparison {
    fn metric_rows(&self) -> Vec<[String; 4]> {
        let (a, b) = (&self.a, &self.b);
        let f = |name: &str, x: f64, y: f64, prec: usize| {
            [
                name.to_string(),
                format!("{x:.prec$}"),
                format!("{y:.prec$}"),
                format!("{:+.prec$}", y - x),
            ]
        };
        vec![
            f("pass rate", a.pass_rate, b.pass_rate, 2),
            f("category accuracy", a.category_accuracy, b.category_accuracy, 2),
            f("mean score", a.mean_composite, b.mean_composite, 2),
            f("evidence recall", a.mean_evidence_recall, b.mean_evidence_recall, 2),
            f("grounding", a.mean_grounding, b.mean_grounding, 2),
            f(
                "red-herring blame rate (lower is better)",
                a.red_herring_blame_rate,
                b.red_herring_blame_rate,
                2,
            ),
            f("Brier (lower is better)", a.brier, b.brier, 3),
            f("cost USD", a.total_cost_usd, b.total_cost_usd, 3),
            f(
                "mean latency s",
                a.mean_latency_ms / 1000.0,
                b.mean_latency_ms / 1000.0,
                1,
            ),
            f(
                "tokens (in+out)",
                (a.total_input_tokens + a.total_output_tokens) as f64,
                (b.total_input_tokens + b.total_output_tokens) as f64,
                0,
            ),
        ]
    }

    pub fn render_terminal(&self) -> String {
        let mut summary = Table::new();
        summary.load_style(UTF8_FULL_CONDENSED).set_header(vec![
            "metric".to_string(),
            format!("A: {}", self.a_label),
            format!("B: {}", self.b_label),
            "Δ (B−A)".to_string(),
        ]);
        for r in self.metric_rows() {
            summary.add_row(r.to_vec());
        }
        let mut cases = Table::new();
        cases
            .load_style(UTF8_FULL_CONDENSED)
            .set_header(vec!["case", "A score", "B score", "A pass", "B pass", "change"]);
        for r in &self.rows {
            cases.add_row(vec![
                r.key.clone(),
                opt(r.a_score),
                opt(r.b_score),
                opt(r.a_pass_rate),
                opt(r.b_pass_rate),
                format!("{:?}", r.change),
            ]);
        }
        format!(
            "A = {} (model {}, prompt {})\nB = {} (model {}, prompt {})\n{summary}\n{cases}",
            self.a_label, self.a_model, self.a_prompt, self.b_label, self.b_model, self.b_prompt
        )
    }

    pub fn to_markdown(&self) -> String {
        let mut md = format!("# sre-agent eval comparison: {} vs {}\n\n", self.a_label, self.b_label);
        let _ = writeln!(
            md,
            "- **A** `{}`: model `{}`, prompt `{}`",
            self.a_label, self.a_model, self.a_prompt
        );
        let _ = writeln!(
            md,
            "- **B** `{}`: model `{}`, prompt `{}`\n",
            self.b_label, self.b_model, self.b_prompt
        );
        md.push_str("| Metric | A | B | Δ (B−A) |\n|---|---|---|---|\n");
        for r in self.metric_rows() {
            let _ = writeln!(md, "| {} |", r.join(" | "));
        }
        md.push_str("\n| Case | A score | B score | A pass | B pass | Change |\n|---|---|---|---|---|---|\n");
        for r in &self.rows {
            let _ = writeln!(
                md,
                "| {} | {} | {} | {} | {} | {:?} |",
                r.key,
                opt(r.a_score),
                opt(r.b_score),
                opt(r.a_pass_rate),
                opt(r.b_pass_rate),
                r.change
            );
        }
        md
    }
}
