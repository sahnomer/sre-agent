# Incident report: Pod repeatedly OOMKilled

The most recent deployment introduced the errors: 2026-12-01T14:05:01Z (38m before alert) rollout deployment/checkout-api ns=shop revision 8 (current) images=[checkout-api:1.14.3] change-cause=""

## Root cause

- **Category:** `bad-release`
- **Confidence:** 60%

The most recent deployment introduced the errors: 2026-12-01T14:05:01Z (38m before alert) rollout deployment/checkout-api ns=shop revision 8 (current) images=[checkout-api:1.14.3] change-cause=""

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
- Tokens: 8667 in / 206 out · est. cost: $0.0000
- Wall time: 0.0s

### Evidence ledger

| Id | Tool | Arguments |
|---|---|---|
| E1 | `deploy_history` | `{}` |
