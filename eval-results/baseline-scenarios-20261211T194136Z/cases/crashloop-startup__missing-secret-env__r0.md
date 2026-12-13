# Incident report: Pod stuck in CrashLoopBackOff right after a deploy

The most recent deployment introduced the errors: 2026-12-01T10:12:03Z (14m before alert) rollout deployment/orders-api ns=orders revision 12 (current) images=[orders-api:2.4.1] change-cause=""

## Root cause

- **Category:** `bad-release`
- **Confidence:** 60%

The most recent deployment introduced the errors: 2026-12-01T10:12:03Z (14m before alert) rollout deployment/orders-api ns=orders revision 12 (current) images=[orders-api:2.4.1] change-cause=""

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
- Tokens: 8781 in / 205 out · est. cost: $0.0000
- Wall time: 0.0s

### Evidence ledger

| Id | Tool | Arguments |
|---|---|---|
| E1 | `deploy_history` | `{}` |
