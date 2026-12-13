# Incident report: Pods stuck in Pending

The most recent deployment introduced the errors: 2026-11-29T10:00:00Z (2990m before alert) rollout deployment/report-worker ns=reports revision 3 (current) images=[report-worker:4.2.0] change-cause=""

## Root cause

- **Category:** `bad-release`
- **Confidence:** 60%

The most recent deployment introduced the errors: 2026-11-29T10:00:00Z (2990m before alert) rollout deployment/report-worker ns=reports revision 3 (current) images=[report-worker:4.2.0] change-cause=""

## Impact

Elevated error rate.

## Evidence

| Ref | Finding | Quote |
|---|---|---|
| E1 | A deployment happened shortly before the alert. |  |

## Remediation

- **Immediate:** Roll back the latest deployment

## Open questions (what the agent is unsure about)

- Was the deploy actually related?

## Investigation

- Model: `baseline: blame latest deploy` · prompt `v1-757cf471`
- Turns: 2 · tool calls: 1 · stop: Submitted
- Tokens: 8709 in / 209 out · est. cost: $0.0000
- Wall time: 0.0s

### Evidence ledger

| Id | Tool | Arguments |
|---|---|---|
| E1 | `deploy_history` | `{}` |
