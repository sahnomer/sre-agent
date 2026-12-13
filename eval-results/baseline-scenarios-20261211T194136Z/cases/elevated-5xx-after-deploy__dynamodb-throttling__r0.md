# Incident report: orders-api-alb-5xx-rate

The most recent deployment introduced the errors: 2026-12-01T09:51:30Z (13m before alert) rollout deployment/orders-api ns=shop revision 13 (current) images=[orders-api:2.7.4] change-cause="bump aws-sdk-go-v2 patch version / logging tweak"

## Root cause

- **Category:** `bad-release`
- **Confidence:** 60%

The most recent deployment introduced the errors: 2026-12-01T09:51:30Z (13m before alert) rollout deployment/orders-api ns=shop revision 13 (current) images=[orders-api:2.7.4] change-cause="bump aws-sdk-go-v2 patch version / logging tweak"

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
- Tokens: 9502 in / 228 out · est. cost: $0.0000
- Wall time: 0.0s

### Evidence ledger

| Id | Tool | Arguments |
|---|---|---|
| E1 | `deploy_history` | `{}` |
