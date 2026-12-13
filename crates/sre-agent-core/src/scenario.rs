//! Scenario catalog discovery (`scenarios/**/scenario.yaml`, see `scenarios/SCHEMA.md`).
//!
//! Discovery is dynamic and tolerant: scenarios are added concurrently by other tools' authors,
//! so a malformed scenario becomes a warning, never a crash, and variants without fixtures are
//! reported as skipped.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::alert::{Alert, AlertSource};

/// Name under which this tool appears in `consumers`.
pub const CONSUMER: &str = "sre-agent";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScenarioSpec {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub severity: Option<String>,
    #[serde(default)]
    pub symptoms: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub consumers: Vec<String>,
    #[serde(default)]
    pub variants: Vec<VariantSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VariantSpec {
    pub id: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub root_cause: String,
}

/// Ground truth (`expected.json`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Expected {
    pub scenario: String,
    pub variant: String,
    pub root_cause_category: String,
    pub root_cause_keywords: Vec<String>,
    pub affected_resources: Vec<String>,
    pub must_cite_evidence: Vec<String>,
    pub red_herrings: Vec<String>,
    pub remediation_keywords: Vec<String>,
}

/// One runnable (scenario, variant) pair.
#[derive(Debug, Clone)]
pub struct Case {
    pub scenario: ScenarioSpec,
    pub scenario_dir: PathBuf,
    pub variant: String,
    pub fixture_dir: PathBuf,
    pub expected: Expected,
}

impl Case {
    pub fn key(&self) -> String {
        format!("{}/{}", self.scenario.id, self.variant)
    }
}

/// A variant that cannot be evaluated, with the reason.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Skipped {
    pub key: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub scenarios: Vec<(ScenarioSpec, PathBuf)>,
    pub cases: Vec<Case>,
    pub skipped: Vec<Skipped>,
    pub warnings: Vec<String>,
}

impl Catalog {
    /// Walks `root` recursively for `scenario.yaml` files.
    pub fn discover(root: &Path) -> anyhow::Result<Self> {
        anyhow::ensure!(root.is_dir(), "scenario directory {} does not exist", root.display());
        let mut files = Vec::new();
        find_scenario_files(root, &mut files);
        files.sort();
        let mut catalog = Catalog::default();
        for file in files {
            let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
            let spec: ScenarioSpec = match std::fs::read_to_string(&file)
                .map_err(anyhow::Error::from)
                .and_then(|raw| parse_scenario_yaml(&raw))
            {
                Ok(s) => s,
                Err(e) => {
                    catalog.warnings.push(format!("{}: {e}", file.display()));
                    continue;
                }
            };
            for v in &spec.variants {
                let key = format!("{}/{}", spec.id, v.id);
                let fixture_dir = dir.join("fixtures").join(&v.id);
                let expected_path = fixture_dir.join("expected.json");
                if !expected_path.exists() {
                    catalog.skipped.push(Skipped {
                        key,
                        reason: "no fixtures/<variant>/expected.json".into(),
                    });
                    continue;
                }
                match std::fs::read_to_string(&expected_path)
                    .map_err(anyhow::Error::from)
                    .and_then(|raw| serde_json::from_str::<Expected>(&raw).map_err(anyhow::Error::from))
                {
                    Ok(expected) => catalog.cases.push(Case {
                        scenario: spec.clone(),
                        scenario_dir: dir.clone(),
                        variant: v.id.clone(),
                        fixture_dir,
                        expected,
                    }),
                    Err(e) => catalog.skipped.push(Skipped {
                        key,
                        reason: format!("invalid expected.json: {e}"),
                    }),
                }
            }
            catalog.scenarios.push((spec, dir));
        }
        Ok(catalog)
    }

    /// Every distinct `root_cause_category` in the catalog (all scenarios, not just selected
    /// ones — other scenarios' categories act as distractors).
    pub fn categories(&self) -> Vec<String> {
        self.cases
            .iter()
            .map(|c| c.expected.root_cause_category.clone())
            .filter(|c| !c.is_empty())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// Cases selected for an eval run.
    pub fn select(&self, include_all: bool, filter: Option<&str>) -> Vec<Case> {
        self.cases
            .iter()
            .filter(|c| include_all || c.scenario.consumers.iter().any(|x| x == CONSUMER))
            .filter(|c| filter.is_none_or(|f| c.key().contains(f) || c.scenario.category == f))
            .cloned()
            .collect()
    }
}

fn find_scenario_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() {
            // Fixture/inject trees never contain scenario definitions.
            if name != "fixtures" && name != "inject" && !name.to_string_lossy().starts_with('.') {
                find_scenario_files(&path, out);
            }
        } else if name == "scenario.yaml" || name == "scenario.yml" {
            out.push(path);
        }
    }
}

/// Parses a `scenario.yaml` document.
pub fn parse_scenario_yaml(raw: &str) -> anyhow::Result<ScenarioSpec> {
    Ok(serde_yaml_ng::from_str(raw)?)
}

/// Builds an alert from a scenario's shared symptoms when the fixture has no `alert.json`.
/// Only variant-independent information is used, so it cannot leak the answer.
pub fn synthetic_alert(spec: &ScenarioSpec) -> Alert {
    Alert {
        source: AlertSource::Synthetic,
        title: if spec.title.is_empty() {
            spec.id.clone()
        } else {
            spec.title.clone()
        },
        status: "firing".into(),
        severity: spec.severity.clone(),
        description: Some(spec.symptoms.join("; ")),
        started_at: None,
        labels: Default::default(),
        details: spec.symptoms.iter().map(|s| format!("symptom: {s}")).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_and_skips() {
        let tmp = tempfile::tempdir().unwrap();
        let sdir = tmp.path().join("aws/demo");
        std::fs::create_dir_all(sdir.join("fixtures/a")).unwrap();
        std::fs::write(
            sdir.join("scenario.yaml"),
            "id: demo\ntitle: Demo\ncategory: aws\nconsumers: [sre-agent]\nsymptoms: [errors]\nvariants:\n  - id: a\n  - id: b\n",
        )
        .unwrap();
        std::fs::write(
            sdir.join("fixtures/a/expected.json"),
            r#"{"root_cause_category": "bad-release"}"#,
        )
        .unwrap();
        let bad = tmp.path().join("k8s/broken");
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::write(bad.join("scenario.yaml"), "id: [unclosed").unwrap();

        let cat = Catalog::discover(tmp.path()).unwrap();
        assert_eq!(cat.cases.len(), 1);
        assert_eq!(cat.skipped.len(), 1);
        assert_eq!(cat.warnings.len(), 1);
        assert_eq!(cat.categories(), vec!["bad-release".to_string()]);
        assert_eq!(cat.select(false, None).len(), 1);
        assert_eq!(cat.select(false, Some("nope")).len(), 0);
    }
}
