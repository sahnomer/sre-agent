# Incident report: Held-out 2: ImagePullBackOff for images that exist and credentials that work elsewhere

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
|  | A deployment happened shortly before the alert. |  |

## Remediation

- **Immediate:** Roll back the latest deployment

## Open questions (what the agent is unsure about)

- Was the deploy actually related?

## Investigation

- Model: `baseline: blame latest deploy` · prompt `v1-757cf471`
- Turns: 3 · tool calls: 1 · stop: Submitted
- Tokens: 12798 in / 341 out · est. cost: $0.0000
- Wall time: 0.0s

### Evidence ledger

| Id | Tool | Arguments |
|---|---|---|
| E1 | `deploy_history` | `{}` |
