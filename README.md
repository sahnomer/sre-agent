# sre-agent

**An AI incident investigator for AWS and Amazon EKS, with an eval harness that measures how often it is right.**

When an alert fires, `sre-agent` runs a hypothesis → test → rule-out loop with Claude on Amazon Bedrock. It uses read-only evidence tools for Kubernetes, Prometheus, CloudWatch, CloudWatch Logs Insights, Loki and CloudTrail. The result is a structured root-cause report in which every claim cites the tool output it is based on.

The interesting part is the **eval harness**. The same symptom (for example *"5xx went up right after a deploy"*) can have several different root causes. Each scenario variant plants a **red herring** that looks like the cause and isn't. The harness scores whether the agent:

- found the right cause,
- cited the evidence that separates it from the other variants,
- avoided blaming the bait.

It also tracks tokens, cost and latency, so you can compare models and prompt versions with numbers.

Here is the harness catching a naive baseline that always blames the most recent deploy. This is real output, with no LLM involved:

```text
$ sre-agent eval --llm blame-deploy --filter elevated-5xx
┌────────────────────────────────────────────────┬─────────────────────────────────┬─────────────┬────────┬───────┬──────────┬──────────┬────────────────────┬──────┐
│ case                                           ┆ expected                        ┆ predicted   ┆ result ┆ score ┆ evidence ┆ grounded ┆ red herring        ┆ conf │
╞════════════════════════════════════════════════╪═════════════════════════════════╪═════════════╪════════╪═══════╪══════════╪══════════╪════════════════════╪══════╡
│ elevated-5xx-after-deploy/alb-target-sg-change ┆ security-group-misconfiguration ┆ bad-release ┆ FAIL   ┆ 0.00  ┆ 0%       ┆ 100%     ┆ BLAMED             ┆ 0.60 │
│ elevated-5xx-after-deploy/bad-release          ┆ bad-release                     ┆ bad-release ┆ FAIL   ┆ 0.62  ┆ 0%       ┆ 100%     ┆ ok (0/1 ruled out) ┆ 0.60 │
│ elevated-5xx-after-deploy/dynamodb-throttling  ┆ dependency-throttling           ┆ bad-release ┆ FAIL   ┆ 0.00  ┆ 0%       ┆ 100%     ┆ BLAMED             ┆ 0.60 │
│ elevated-5xx-after-deploy/expired-certificate  ┆ expired-tls-certificate         ┆ bad-release ┆ FAIL   ┆ 0.00  ┆ 0%       ┆ 100%     ┆ BLAMED             ┆ 0.60 │
└────────────────────────────────────────────────┴─────────────────────────────────┴─────────────┴────────┴───────┴──────────┴──────────┴────────────────────┴──────┘
pass 0/4 (0%) · category accuracy 25% · mean score 0.15
evidence recall 0% · grounding 100% · red herrings blamed 75% · ruled out 0%
calibration: mean confidence 0.60 · Brier 0.310 (lower is better)
```

(Token, cost and latency columns are trimmed here.) Even when the deploy really is the cause, the baseline fails, because it cites none of the distinguishing evidence.

## Contents

- [Architecture](#architecture)
- [Quickstart (no AWS needed)](#quickstart-no-aws-needed)
- [Live evaluation on Bedrock](#live-evaluation-on-bedrock)
- [Investigating real alerts](#investigating-real-alerts)
- [MCP server mode](#mcp-server-mode)
- [How scoring works](#how-scoring-works)
- [Scenarios covered](#scenarios-covered)
- [Design notes](#design-notes)
- [Roadmap](#roadmap)

## Architecture

```mermaid
flowchart LR
    subgraph Inputs
        AM[Alertmanager webhook]
        CW[CloudWatch alarm via SNS / EventBridge]
        FX[Scenario fixture dir]
    end

    subgraph core["sre-agent-core (offline, fully tested)"]
        AL[Alert parser]
        AG["Investigator loop<br/>budgets · evidence ledger [E1..En]<br/>submit_report validation"]
        TB["Toolbox<br/>EvidenceSource tools<br/>summarise + truncate"]
        FB["FixtureBundle<br/>(fixture backends)"]
        EV["Eval harness<br/>discover → run → score<br/>scorecard · compare"]
        SL[ScriptedLlm / baselines]
    end

    subgraph live["sre-agent-live"]
        BR[Bedrock Converse<br/>tool use + prompt caching]
        KB[kube-rs]
        PR[Prometheus / Loki HTTP]
        AW[CloudWatch · Logs Insights · CloudTrail]
    end

    subgraph cli["sre-agent (CLI)"]
        INV[investigate]
        EVC[eval / compare]
        MCP[mcp stdio server]
    end

    AM & CW --> AL --> AG
    FX --> FB
    AG <-->|LlmClient trait| BR
    AG <-->|LlmClient trait| SL
    AG -->|tool calls| TB
    TB -->|backend traits| FB
    TB -->|backend traits| KB & PR & AW
    EV --> AG
    INV --> AG
    EVC --> EV
    MCP --> TB
    AG --> RPT[(RootCauseReport<br/>JSON + Markdown)]
    EV --> SC[(scorecard.json / .md<br/>per-case transcripts)]
```

The design uses two layers of abstraction:

| Layer | Trait(s) | What it does |
|---|---|---|
| Tool provider | `EvidenceSource` | Holds the tool name, JSON schema and LLM-facing description. It **summarises** raw data (log pattern grouping, metric onset detection, CloudTrail compaction) and enforces output caps. |
| Data backend | `KubeBackend`, `PromBackend`, `CloudWatchMetricsBackend`, `LogsBackend`, `AuditBackend`, `AwsDescribeBackend` | Returns typed raw data. `FixtureBundle` implements all of these from scenario files. `sre-agent-live` implements them with kube-rs, reqwest and the AWS SDKs. |

Because of this split, one summarisation code path serves both offline fixtures and live clusters. Whatever the model sees in an eval is what it would see in production.

| Crate | Purpose |
|---|---|
| `crates/sre-agent-core` | All of the logic: LLM abstraction, agent loop, prompts, report schema, alert parsing, evidence tools, fixture backends, eval/scoring. It makes no network calls and holds 60 of the 75 tests. |
| `crates/sre-agent-live` | Bedrock client and live backends (Kubernetes, Prometheus, Loki, CloudWatch, Logs Insights, CloudTrail). |
| `crates/sre-agent-cli` | The `sre-agent` binary: `investigate`, `eval`, `compare`, `mcp`, `tools`, `scenarios`. |

### Evidence tools

| Tool | Live backend | What the model gets |
|---|---|---|
| `k8s_list`, `k8s_describe`, `k8s_events` | kube-rs | Pruned objects (no managedFields noise) with restarts, last termination reason, images and events. Secrets are refused. |
| `k8s_pod_logs` | kube-rs | Logs across the pods matching a name prefix, with grep, a time window and a line cap. |
| `k8s_rollout_history` | kube-rs | ReplicaSet revisions with creation time, images and change-cause. |
| `prometheus_query`, `prometheus_list_metrics` | Prometheus HTTP API | Per-series stats, a pre-incident baseline, the **largest step change (onset) with its timestamp**, and sampled points. |
| `cloudwatch_get_metric_data`, `cloudwatch_list_metrics` | CloudWatch `GetMetricData` / `ListMetrics` | The same series summary. |
| `logs_search` | CloudWatch Logs Insights or Loki | Matching lines **grouped into templates** (ids, numbers and IPs masked; `status=5xx` buckets), counts, first/last seen, the emitting pods, and condensed stack traces. |
| `cloudtrail_lookup_events` | CloudTrail `LookupEvents` | Write events by default, newest first, with principal, source IP and compacted request parameters. |
| `deploy_history` | derived | One timeline of rollouts, ConfigMap edits and CloudTrail deploy-like calls, each tagged "N min before/after alert". |
| `aws_describe` | fixture only (see [Roadmap](#roadmap)) | Point-in-time `Describe*` output (target health, SG rules, ACM certificates, DynamoDB tables). |

## Quickstart (no AWS needed)

```bash
cd sre-agent
cargo test                                  # 75 tests, scripted LLM only, no network

# Discover scenarios (walks scenarios/ recursively; * = consumed by sre-agent)
cargo run -p sre-agent-cli -- scenarios

# Harness self-test: the oracle copies expected.json, so it should score ~100%
cargo run -p sre-agent-cli -- eval --llm oracle --out eval-results/oracle

# A naive baseline that always blames the most recent deploy.
# The red-herring penalty catches it on 3 of the 4 AWS 5xx variants.
cargo run -p sre-agent-cli -- eval --llm blame-deploy --out eval-results/naive
cargo run -p sre-agent-cli -- compare eval-results/naive/scorecard.json eval-results/oracle/scorecard.json

# Poke at the evidence tools by hand, exactly as the model sees them
F=scenarios/aws/elevated-5xx-after-deploy/fixtures/alb-target-sg-change
cargo run -p sre-agent-cli -- tools --fixture $F list
cargo run -p sre-agent-cli -- tools --fixture $F call deploy_history
cargo run -p sre-agent-cli -- tools --fixture $F call logs_search --args '{"pattern":"healthz"}'
```

Baselines on the catalog at the time of writing (64 cases consumed by sre-agent):

| run | pass | category acc. | red herrings blamed | mean score |
|---|---|---|---|---|
| `oracle` (upper bound) | 64/64 | 100% | 0% | 1.00 |
| `blame-deploy` (naive heuristic) | 0/64 | 2% | 9% | 0.15 |

**No real model has been measured yet.** These rows test the harness, not the agent: the oracle reads
the answers, and the naive baseline shows that the score cannot be had by guessing. The live Bedrock
path is implemented and tested against a scripted model only.

Each run writes `scorecard.json`, `scorecard.md` and `cases/<scenario>__<variant>__r<k>.{md,json}`. The per-case files hold the full report, the evidence ledger, each step's tool calls and the token usage.

The runs recorded so far are kept in [`eval-results/`](eval-results):

| run | cases | pass | category acc. | mean score |
|---|---|---|---|---|
| `baseline-scenarios-*` (`blame-deploy` on this catalog) | 64 | 0/64 | 2% | 0.15 |
| `baseline-heldout-*` (`blame-deploy` on a separate blind held-out set, not included in this repo) | 14 | 0/14 | 0% | 0.05 |
| `baseline-heldout-2-*` (`blame-deploy` on a second blind held-out set, not included in this repo) | 16 | 0/16 | 0% | 0.05 |

## Live evaluation on Bedrock

> This is the only path that calls a paid API. Nothing in `cargo test` touches AWS.

```bash
# Prerequisites: AWS credentials with bedrock:InvokeModel (Converse) for the chosen model/profile.
aws bedrock list-inference-profiles --region us-east-1 \
  --query 'inferenceProfileSummaries[?contains(inferenceProfileId, `anthropic`)].inferenceProfileId'

# Full live eval (all scenarios consumed by sre-agent), with a hard spend guard:
SRE_AGENT_MODEL_ID=global.anthropic.claude-opus-5-5 AWS_REGION=us-east-1 \
  cargo run --release -p sre-agent-cli -- eval --llm bedrock --label opus-5-5 --max-cost-usd 5

# Cheaper smoke test: one scenario, one repeat
SRE_AGENT_MODEL_ID=global.anthropic.claude-opus-5-5 AWS_REGION=us-east-1 \
  cargo run --release -p sre-agent-cli -- eval --llm bedrock --filter elevated-5xx-after-deploy --label smoke

# Model A vs model B, or prompt v1 vs v2
cargo run --release -p sre-agent-cli -- eval --llm bedrock --model-id global.anthropic.claude-sonnet-5-5 --label sonnet
cargo run --release -p sre-agent-cli -- eval --llm bedrock --prompt-file prompts/v2.md --label opus-v2
cargo run --release -p sre-agent-cli -- compare eval-results/opus-5-5-*/scorecard.json eval-results/sonnet-*/scorecard.json
```

### Choosing a model id

`sre-agent` passes the model id unchanged to the Converse API, so anything your account can invoke will work: a base model id, a cross-region inference profile (`us.…`, `eu.…`, `global.…`) or an application inference profile ARN. Precedence: `--model-id` > `SRE_AGENT_MODEL_ID` > `[llm] model_id` in the config > the built-in default `global.anthropic.claude-opus-5-5`.

- Check that the id exists in your region with `aws bedrock list-inference-profiles` (or `list-foundation-models`). An `AccessDenied` or `ValidationException` almost always means the profile isn't enabled in that account or region.
- Cost is estimated from a built-in table of Anthropic list prices per model family (Opus/Sonnet/Haiku/Fable). If your Bedrock price differs (regional uplift, provisioned throughput), set `[llm] pricing = { input_per_mtok = …, output_per_mtok = … }`. The scorecard shows estimates, not invoices.
- Sampling parameters (`temperature`) are **not sent** unless you configure them, because newer Claude models reject them. The agent also uses `tool_choice: auto` plus prompt instructions to finish with `submit_report`, because forced tool choice is rejected by recent models. Model-specific knobs such as effort settings can be passed through `[llm] additional_model_request_fields`.
- Prompt caching (Converse `cachePoint` after the system prompt and the tool definitions) is on by default and cuts the cost of the repeated prefix on every turn. Use `--no-prompt-cache` for models that don't support it.

## Investigating real alerts

```bash
cp config/sre-agent.example.toml sre-agent.toml   # point it at your Prometheus, log groups, kube context
sre-agent --config sre-agent.toml investigate --llm bedrock --alert examples/alerts/alertmanager-webhook.json --out report.md --json report.json
```

Accepted alert payloads:

- **Alertmanager webhook** (`version: "4"`, the first firing alert is used, and labels and annotations are kept)
- **CloudWatch alarm**: SNS envelope (`Type: Notification`), a Lambda SNS event (`Records[].Sns`), the bare alarm JSON, or the EventBridge *"CloudWatch Alarm State Change"* event. Single-metric triggers and metric-math alarms are both rendered for the model.

The live toolbox includes only the sources configured in the TOML file. The investigation window is the 2 hours before the alert to 30 minutes after it. You can also investigate a fixture offline with `investigate --fixture <dir>`. When the fixture has an `expected.json`, the CLI prints the score as well.

The report (`RootCauseReport`, JSON Schema generated with `schemars` and enforced as the `submit_report` tool input) contains:

`summary`, `root_cause_category`, `root_cause`, `confidence` (0–1), `impact`, `affected_resources[]`, `evidence[]` (`source_refs`, `finding`, verbatim `quote`), `timeline[]`, `remediation[]` (`immediate` / `fix` / `prevention`), `ruled_out[]` (hypothesis, reason, refs) and `open_questions[]`.

Before a report is accepted it is validated:

- every cited `[E#]` must exist,
- the category must be in the allowed set,
- confidence must be within 0–1.

If any check fails, the agent gets up to two correction rounds.

## MCP server mode

The evidence tools are also exposed as an MCP server over stdio, built with `rmcp`. Claude Code, or any other MCP client, can then investigate with them directly:

```bash
# Against a fixture (safe to demo):
claude mcp add sre-agent -- /path/to/sre-agent mcp --fixture /path/to/scenarios/aws/elevated-5xx-after-deploy/fixtures/dynamodb-throttling
# Against live sources:
claude mcp add sre-agent -- /path/to/sre-agent --config /path/to/sre-agent.toml mcp
```

All tools are read-only. Kubernetes Secrets are never returned.

## How scoring works

Each variant's `expected.json` (see [`scenarios/SCHEMA.md`](scenarios/SCHEMA.md)) is compared with the agent's report. All scoring is deterministic, with no LLM judge.

| Component | Weight | How |
|---|---|---|
| Category | 0.35 | Exact match on `root_cause_category`. In eval runs the allowed set is the catalog's categories plus `other`, so the task is a closed-set classification. |
| Root-cause keywords | 0.20 | Mean phrase coverage of `root_cause_keywords` in the root cause and affected resources (normalised and lightly stemmed). |
| Evidence recall | 0.20 | Share of `must_cite_evidence` items whose tokens are ≥60% covered by the report's evidence findings and quotes. |
| Remediation | 0.10 | Mean coverage of `remediation_keywords`. |
| Grounding | 0.15 | Share of evidence items whose refs all exist in the ledger and whose quotes appear verbatim in the cited tool output. This catches invented evidence. |
| **Red-herring penalty** | −0.5 | Applied when the `root_cause` names a red herring. Each herring's distinctive identifiers (resource names, versions, SG ids, CamelCase API names) are matched, after excluding identifiers it shares with the true cause. |

A case **passes** when the category matches, no red herring is blamed, and evidence recall is at least 0.5. The scorecard also reports:

- the red-herring *ruled-out* rate (did the agent explicitly reject the bait?),
- calibration (mean confidence and Brier score),
- tokens, estimated cost, p95 latency, turns and tool calls per case.

`--repeat N` runs every case N times to measure run-to-run variance. `compare` classifies each case as fixed, regressed, better, worse or the same, and diffs the summary metrics.

## Scenarios covered

Scenarios live in the [`scenarios`](scenarios) catalog. The harness **discovers them at runtime**:

- it walks the catalog recursively,
- it runs every variant of a scenario whose `consumers` list includes `sre-agent` (`--all` runs everything),
- it skips variants without `expected.json`, and records them in the scorecard,
- it reports malformed scenarios as warnings rather than failing the run.

Run `sre-agent scenarios` for the current list. At the time of writing:

| Scenario | Variants (root cause) | Red herrings planted |
|---|---|---|
| **aws/elevated-5xx-after-deploy** (owned by this project) | `bad-release`: nil-pointer panic in orders-api 2.8.0's discount engine · `dynamodb-throttling`: a new CronJob's full-table Scan exhausts the provisioned RCU · `alb-target-sg-change`: a Terraform run revokes the ALB→node SG rule, so targets go unhealthy and the ALB returns 502/503 · `expired-certificate`: the outbound mTLS client cert to the payment provider expires | An innocent deploy minutes before the incident in every variant, a bastion SG change, an ACM ImportCertificate for a different domain, and a transient inventory-svc warmup failure |
| kubernetes/crashloop-startup | bad-command · exec-format-error · missing-secret-env · slow-dependency-liveness-kill | Image-tag bumps and ConfigMap edits in the same rollout, HPA metric warnings, an older NetworkPolicy change |
| kubernetes/pod-oomkilled | limit-too-low · memory-leak · traffic-spike · sidecar-bloat | A same-rollout image bump, a feature-flag ConfigMap edit, a busy but flat app container, readiness failures |
| kubernetes/pods-pending | insufficient-cpu · vpc-cni-ip-exhaustion · taint-selector-mismatch · pvc-az-mismatch | A recovered NotReady node, add-on upgrades and restarts, a KEDA scale-up (trigger, not cause) |
| kubernetes/service-unreachable | networkpolicy-deny · no-ready-endpoints · selector-mismatch · wrong-target-port | Old restarts, a cordoned node, Helm ConfigMap updates, an upstream DNS timeout |
| llm/provider-degradation | bedrock-throttling · latency-spike · model-deprecated · budget-exhausted | A config reload, a frontend deploy, single retried throttling or 503 errors |
| security/public-exposure | iam-wildcard-admin · rds-publicly-accessible · s3-public-via-policy · s3-public-via-disabled-pab · ssh-open-to-world · ssh-open-via-broad-cidr · ssh-open-via-prefix-list | Expected `0.0.0.0/0:443` web rules, VPC-endpoint-scoped `Principal "*"`, Deny statements, read-only `Resource "*"` policies |

The AWS scenario uses real record shapes:

- CloudTrail events: `RevokeSecurityGroupIngress`, `AuthorizeSecurityGroupIngress`, `ImportCertificate`, `ecr:PutImage`, …
- CloudWatch metric names: `HTTPCode_Target_5XX_Count` vs `HTTPCode_ELB_5XX_Count`, `UnHealthyHostCount`, `ReadThrottleEvents`, `ConsumedReadCapacityUnits`, …
- `Describe*` outputs: target health, SG rules, ACM, DynamoDB.

All account ids, ARNs and names are fictional.

## Design notes

- **Evidence ledger and citations.** Every tool result gets an id (`[E7] logs_search {...}`), and the report must cite those ids. That turns "grounded" from a vibe into something the harness can check.
- **Summarise at the tool boundary, not in the model.** Raw `logs.jsonl` or CloudTrail output would blow the context and the budget. Tools return grouped patterns, onsets and compacted parameters, and every output has a hard cap. Changing the summarisation changes the eval score, which is the point: tool design is part of what gets measured.
- **Budgets.** Step and token budgets are enforced. When the next turn would likely exceed the budget, the agent is told to finalise, and only `submit_report` is offered. Evidence tools within one turn run concurrently.
- **Robustness.** Unknown tools, bad arguments and backend errors come back to the model as tool errors instead of panics. Plain-text answers are nudged twice and then abandoned. An LLM error ends the run with a recorded stop reason. Eval runs never abort because one case failed.
- **Prompt versioning.** The scorecard records a fingerprint of the system prompt (`v1-<hash>` or `custom-<hash>`) next to the model id, so runs can be compared.

## Roadmap

Stubs and known gaps in this MVP:

- [ ] **`aws_describe` has no live backend yet.** It is fixture-only. Next steps are ELBv2 `DescribeTargetHealth`, EC2 `DescribeSecurityGroups`, ACM `DescribeCertificate` and DynamoDB `DescribeTable`.
- [ ] **Deploy history** covers Kubernetes ReplicaSets, ConfigMaps and CloudTrail. Argo CD, Flux, ECS deployments and GitHub deployments are not connected.
- [ ] **Amazon Managed Prometheus** needs SigV4 request signing. Only plain or bearer-token Prometheus works today.
- [ ] **No streaming.** The client uses the non-streaming Converse API, with no live progress output during long turns.
- [ ] **No effort or thinking tuning** beyond `additional_model_request_fields`, and no per-model presets.
- [ ] **No LLM-judge scoring** for free-text quality. Deterministic keyword scoring can be gamed by keyword stuffing, which the grounding and red-herring checks only partly offset.
- [ ] **No Slack or PagerDuty output**, and no webhook receiver mode (e.g. Alertmanager → `sre-agent serve`).
- [ ] **No CI integration** to run `eval --llm bedrock` nightly with a regression gate driven by `compare`.
- [ ] Logs Insights / LogQL translation covers substring and regex filters only. It has no structured field queries.

## License

[MIT](LICENSE)
