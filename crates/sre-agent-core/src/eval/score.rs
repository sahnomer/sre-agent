//! Scoring one report against ground truth.
//!
//! | Metric | How |
//! |---|---|
//! | `category_match` | exact `root_cause_category` slug match |
//! | `root_cause_recall` | mean coverage of `root_cause_keywords` in root cause + affected resources |
//! | `evidence_recall` | share of `must_cite_evidence` items covered (≥60% of their tokens) by evidence findings/quotes |
//! | `remediation_recall` | mean coverage of `remediation_keywords` in remediation actions |
//! | `grounding` | share of evidence items whose refs exist in the ledger and whose quotes appear verbatim in the cited tool output |
//! | `red_herring_blamed` | the root cause names a planted red herring (identifier match) |
//! | `brier` | (confidence − correct)², correct = category match and no red herring blamed |
//!
//! `composite = 0.35·category + 0.20·root_cause + 0.20·evidence + 0.10·remediation + 0.15·grounding`,
//! minus 0.5 if a red herring was blamed (floored at 0). A case **passes** when the category
//! matches, no red herring is blamed and at least half the required evidence is cited.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::agent::EvidenceRecord;
use crate::report::RootCauseReport;
use crate::scenario::Expected;
use crate::text::{distinctive_tokens, mean_phrase_coverage, normalize_ws, phrase_coverage, token_set};

pub const EVIDENCE_ITEM_THRESHOLD: f64 = 0.6;
pub const RED_HERRING_PENALTY: f64 = 0.5;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseScore {
    pub expected_category: String,
    pub predicted_category: Option<String>,
    pub category_match: bool,
    pub root_cause_recall: f64,
    pub evidence_recall: f64,
    pub remediation_recall: f64,
    pub grounding: f64,
    pub red_herrings_blamed: Vec<String>,
    pub red_herrings_ruled_out: usize,
    pub red_herrings_total: usize,
    pub confidence: Option<f64>,
    pub brier: f64,
    pub composite: f64,
    pub passed: bool,
}

impl CaseScore {
    pub fn red_herring_blamed(&self) -> bool {
        !self.red_herrings_blamed.is_empty()
    }
}

/// Scores a report (or its absence) against `expected`.
pub fn score(report: Option<&RootCauseReport>, ledger: &[EvidenceRecord], expected: &Expected) -> CaseScore {
    let Some(r) = report else {
        return CaseScore {
            expected_category: expected.root_cause_category.clone(),
            predicted_category: None,
            category_match: false,
            root_cause_recall: 0.0,
            evidence_recall: 0.0,
            remediation_recall: 0.0,
            grounding: 0.0,
            red_herrings_blamed: vec![],
            red_herrings_ruled_out: 0,
            red_herrings_total: expected.red_herrings.len(),
            confidence: None,
            brier: 1.0,
            composite: 0.0,
            passed: false,
        };
    };
    let category_match = r.root_cause_category == expected.root_cause_category;
    let rc_text = format!(
        "{} {} {}",
        r.root_cause_category,
        r.root_cause,
        r.affected_resources.join(" ")
    );
    let root_cause_recall =
        mean_phrase_coverage(&expected.root_cause_keywords, &rc_text).unwrap_or(if category_match { 1.0 } else { 0.0 });
    let remediation_recall = mean_phrase_coverage(&expected.remediation_keywords, &r.remediation_text()).unwrap_or(1.0);
    let evidence_recall = evidence_recall(&expected.must_cite_evidence, &r.evidence_text());
    let grounding = grounding(r, ledger);

    let exclude = shared_identifiers(expected);
    let blamed: Vec<String> = expected
        .red_herrings
        .iter()
        .filter(|rh| mentions(&r.root_cause, rh, &exclude, 0.6))
        .cloned()
        .collect();
    let ruled_out_text: String = r
        .ruled_out
        .iter()
        .map(|h| format!("{} {}", h.hypothesis, h.reason))
        .collect::<Vec<_>>()
        .join("\n");
    let ruled_out = expected
        .red_herrings
        .iter()
        .filter(|rh| mentions(&ruled_out_text, rh, &exclude, 0.5))
        .count();

    let correct = category_match && blamed.is_empty();
    let confidence = r.confidence.clamp(0.0, 1.0);
    let brier = (confidence - if correct { 1.0 } else { 0.0 }).powi(2);
    let mut composite = 0.35 * f64::from(u8::from(category_match))
        + 0.20 * root_cause_recall
        + 0.20 * evidence_recall
        + 0.10 * remediation_recall
        + 0.15 * grounding;
    if !blamed.is_empty() {
        composite = (composite - RED_HERRING_PENALTY).max(0.0);
    }
    CaseScore {
        expected_category: expected.root_cause_category.clone(),
        predicted_category: Some(r.root_cause_category.clone()),
        category_match,
        root_cause_recall,
        evidence_recall,
        remediation_recall,
        grounding,
        passed: correct && evidence_recall >= 0.5,
        red_herrings_blamed: blamed,
        red_herrings_ruled_out: ruled_out,
        red_herrings_total: expected.red_herrings.len(),
        confidence: Some(confidence),
        brier,
        composite,
    }
}

fn evidence_recall(must_cite: &[String], evidence_text: &str) -> f64 {
    if must_cite.is_empty() {
        return 1.0;
    }
    let hay = token_set(evidence_text);
    let cited = must_cite
        .iter()
        .filter(|m| phrase_coverage(m, &hay) >= EVIDENCE_ITEM_THRESHOLD)
        .count();
    cited as f64 / must_cite.len() as f64
}

/// Share of evidence items that are traceable: every ref exists in the ledger, and a quote (if
/// given) occurs verbatim (whitespace/case-normalised) in one of the cited outputs.
pub fn grounding(r: &RootCauseReport, ledger: &[EvidenceRecord]) -> f64 {
    if r.evidence.is_empty() {
        return 0.0;
    }
    let ok = r
        .evidence
        .iter()
        .filter(|e| {
            let outputs: Vec<&EvidenceRecord> = e
                .source_refs
                .iter()
                .filter_map(|id| ledger.iter().find(|l| &l.id == id))
                .collect();
            if outputs.is_empty() || outputs.len() != e.source_refs.len() {
                return false;
            }
            match e.quote.as_deref().map(normalize_ws).filter(|q| !q.is_empty()) {
                None => true,
                Some(q) => outputs.iter().any(|o| normalize_ws(&o.output).contains(&q)),
            }
        })
        .count();
    ok as f64 / r.evidence.len() as f64
}

/// Identifiers that legitimately appear in both the true cause and a red herring (e.g. the
/// service name) — they must not count as "blaming the red herring".
fn shared_identifiers(expected: &Expected) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for s in expected
        .root_cause_keywords
        .iter()
        .chain(&expected.affected_resources)
        .chain(&expected.must_cite_evidence)
    {
        for t in distinctive_tokens(s) {
            // ARNs and kind/name refs: `arn:aws:s3:::bucket`, `deployment/orders-api`.
            for part in t.split(['/', ':']).filter(|p| !p.is_empty()) {
                out.insert(part.to_string());
            }
            out.insert(t);
        }
    }
    out
}

fn contains_token(hay: &str, token: &str) -> bool {
    let hay = hay.to_lowercase();
    let mut start = 0;
    while let Some(pos) = hay[start..].find(token) {
        let abs = start + pos;
        let before = hay[..abs].chars().next_back();
        let after = hay[abs + token.len()..].chars().next();
        let boundary = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
        if boundary(before) && boundary(after) {
            return true;
        }
        start = abs + token.len().max(1);
    }
    false
}

/// Does `text` refer to the thing described by `herring`? Identifier match first; plain token
/// overlap only when the description has no distinctive identifiers left.
fn mentions(text: &str, herring: &str, exclude: &BTreeSet<String>, overlap_threshold: f64) -> bool {
    let ids: Vec<String> = distinctive_tokens(herring)
        .into_iter()
        .filter(|t| !exclude.contains(t))
        .collect();
    if !ids.is_empty() {
        return ids.iter().any(|t| contains_token(text, t));
    }
    phrase_coverage(herring, &token_set(text)) >= overlap_threshold
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::{EvidenceItem, RuledOutHypothesis};

    fn expected() -> Expected {
        Expected {
            scenario: "s".into(),
            variant: "v".into(),
            root_cause_category: "dependency-throttling".into(),
            root_cause_keywords: vec![
                "ProvisionedThroughputExceededException".into(),
                "orders-reindex".into(),
                "Scan".into(),
            ],
            affected_resources: vec!["dynamodb-table/orders".into(), "deployment/orders-api".into()],
            must_cite_evidence: vec![
                "ProvisionedThroughputExceededException in orders-api logs".into(),
                "ReadThrottleEvents spike on orders table".into(),
            ],
            red_herrings: vec!["orders-api deploy of image 2.7.4 (revision 13)".into()],
            remediation_keywords: vec!["rate-limit Scan".into(), "on-demand".into()],
        }
    }

    fn ledger() -> Vec<EvidenceRecord> {
        vec![EvidenceRecord {
            id: "E1".into(),
            tool: "logs_search".into(),
            args: serde_json::json!({}),
            output: "ProvisionedThroughputExceededException: The level of configured provisioned throughput for the table was exceeded".into(),
            is_error: false,
            elapsed_ms: 1,
        }]
    }

    fn good_report() -> RootCauseReport {
        let mut r = crate::report::tests::sample();
        r.root_cause_category = "dependency-throttling".into();
        r.root_cause = "The orders-reindex CronJob's full Scan consumed the orders table's provisioned RCU; GetItem calls got ProvisionedThroughputExceededException.".into();
        r.affected_resources = vec!["dynamodb-table/orders".into()];
        r.evidence = vec![
            EvidenceItem {
                source_refs: vec!["E1".into()],
                finding: "orders-api logs show ProvisionedThroughputExceededException".into(),
                quote: Some("configured provisioned   throughput".into()),
            },
            EvidenceItem {
                source_refs: vec!["E1".into()],
                finding: "ReadThrottleEvents spike on the orders table at 10:01".into(),
                quote: None,
            },
        ];
        r.remediation = vec![crate::report::RemediationStep {
            action: "Rate-limit the Scan or switch the table to on-demand".into(),
            horizon: crate::report::Horizon::Fix,
        }];
        r.ruled_out = vec![RuledOutHypothesis {
            hypothesis: "Deploy of 2.7.4".into(),
            reason: "errors started 9 minutes later and hit all pods".into(),
            source_refs: vec![],
        }];
        r
    }

    #[test]
    fn perfect_report_passes() {
        let s = score(Some(&good_report()), &ledger(), &expected());
        assert!(s.category_match);
        assert!(s.passed, "{s:?}");
        assert_eq!(s.evidence_recall, 1.0);
        assert_eq!(s.grounding, 1.0);
        assert!(s.red_herrings_blamed.is_empty());
        assert_eq!(s.red_herrings_ruled_out, 1);
        assert!(s.composite > 0.9, "{s:?}");
    }

    #[test]
    fn blaming_the_red_herring_is_penalised() {
        let mut r = good_report();
        r.root_cause_category = "bad-release".into();
        r.root_cause = "The orders-api 2.7.4 release introduced a regression.".into();
        let s = score(Some(&r), &ledger(), &expected());
        assert!(!s.passed);
        assert_eq!(s.red_herrings_blamed.len(), 1);
        assert!(s.composite < 0.2, "{s:?}");
        assert!(s.brier > 0.4);
    }

    #[test]
    fn shared_service_name_is_not_blame() {
        // Mentions orders-api (shared with the red herring) but not the deploy itself.
        let mut r = good_report();
        r.root_cause = "orders-api requests to DynamoDB were throttled by the orders-reindex Scan".into();
        let s = score(Some(&r), &ledger(), &expected());
        assert!(s.red_herrings_blamed.is_empty(), "{s:?}");
    }

    #[test]
    fn hallucinated_refs_and_quotes_reduce_grounding() {
        let mut r = good_report();
        r.evidence[0].quote = Some("this text never appeared".into());
        r.evidence[1].source_refs = vec!["E9".into()];
        let s = score(Some(&r), &ledger(), &expected());
        assert_eq!(s.grounding, 0.0);
    }

    #[test]
    fn missing_report_scores_zero() {
        let s = score(None, &[], &expected());
        assert_eq!(s.composite, 0.0);
        assert!(!s.passed);
        assert_eq!(s.brier, 1.0);
    }

    #[test]
    fn culprit_named_in_a_herring_via_arn_is_not_blame() {
        let mut e = expected();
        e.affected_resources = vec!["arn:aws:s3:::acme-legacy-exports".into()];
        e.red_herrings = vec!["acme-legacy-exports has a bucket policy with Principal \"*\", but it is a Deny (DenyInsecureTransport) statement".into()];
        let exclude = shared_identifiers(&e);
        assert!(exclude.contains("acme-legacy-exports"));
        assert!(!mentions(
            "Public ACL grant on acme-legacy-exports",
            &e.red_herrings[0],
            &exclude,
            0.6
        ));
        assert!(mentions(
            "The DenyInsecureTransport policy exposes acme-legacy-exports",
            &e.red_herrings[0],
            &exclude,
            0.6
        ));
    }
}
