# Incident report: Bill up on a line that is not compute (KMS requests, EKS extended support)

No recent deployment found; cause unknown.

## Root cause

- **Category:** `other`
- **Confidence:** 60%

No recent deployment found; cause unknown.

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
- Tokens: 8996 in / 127 out · est. cost: $0.0000
- Wall time: 0.0s

### Evidence ledger

| Id | Tool | Arguments |
|---|---|---|
| E1 | `deploy_history` | `{}` |
