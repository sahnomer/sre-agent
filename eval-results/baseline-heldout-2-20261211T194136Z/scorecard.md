# sre-agent eval: baseline-heldout-2

- Model: `baseline: blame latest deploy`
- Prompt: `v1-757cf471`
- Cases: 16 × 1 repeat(s) · budget 16 turns / 400000 tokens
- Run: 2026-12-11 19:41:36Z → 19:41:36Z

## Summary

- pass 0/16 (0%) · category accuracy 0% · mean score 0.05
- evidence recall 0% · grounding 31% · red herrings blamed 0% · ruled out 0%
- calibration: mean confidence 0.60 · Brier 0.360 (lower is better)
- tokens 181153 in / 4428 out · est. cost $0.000 · latency mean 0.0s p95 0.0s · 2.7 turns, 1.0 tool calls per case

## Cases

| case | expected | predicted | result | score | evidence | grounded | red herring | conf | tokens | cost | time |
|---|---|---|---|---|---|---|---|---|---|---|---|
| [heldout2-api-errors/rds-gp2-burst-depleted](cases/heldout2-api-errors__rds-gp2-burst-depleted__r0.md) | dependency-throttling | other | FAIL | 0.00 | 0% | 0% | ok (0/4 ruled out) | 0.60 | 13513 | $0.000 | 0.0s |
| [heldout2-api-errors/secrets-rotation-stale-credentials](cases/heldout2-api-errors__secrets-rotation-stale-credentials__r0.md) | stale-credentials-after-rotation | other | FAIL | 0.00 | 0% | 0% | ok (0/4 ruled out) | 0.60 | 13596 | $0.000 | 0.0s |
| [heldout2-bill-increase/cloudwatch-metric-cardinality](cases/heldout2-bill-increase__cloudwatch-metric-cardinality__r0.md) | custom-metric-cardinality-explosion | other | FAIL | 0.15 | 0% | 100% | ok (0/3 ruled out) | 0.60 | 8365 | $0.000 | 0.0s |
| [heldout2-bill-increase/public-ipv4-in-use](cases/heldout2-bill-increase__public-ipv4-in-use__r0.md) | public-ipv4-in-use-charges | other | FAIL | 0.15 | 0% | 100% | ok (0/3 ruled out) | 0.60 | 8392 | $0.000 | 0.0s |
| [heldout2-external-traffic-failing/cert-renewal-dns01-denied](cases/heldout2-external-traffic-failing__cert-renewal-dns01-denied__r0.md) | certificate-renewal-failed | other | FAIL | 0.15 | 0% | 100% | ok (0/4 ruled out) | 0.60 | 8334 | $0.000 | 0.0s |
| [heldout2-external-traffic-failing/nlb-healthcheck-nodeport-blocked](cases/heldout2-external-traffic-failing__nlb-healthcheck-nodeport-blocked__r0.md) | lb-health-check-port-blocked | other | FAIL | 0.00 | 0% | 0% | ok (0/4 ruled out) | 0.60 | 13354 | $0.000 | 0.0s |
| [heldout2-iac-review/cross-account-trust-without-external-id](cases/heldout2-iac-review__cross-account-trust-without-external-id__r0.md) | cross-account-trust-without-external-id | other | FAIL | 0.15 | 0% | 100% | ok (0/4 ruled out) | 0.60 | 8098 | $0.000 | 0.0s |
| [heldout2-iac-review/s3-policy-forallvalues-orgid](cases/heldout2-iac-review__s3-policy-forallvalues-orgid__r0.md) | s3-public-bucket-policy | other | FAIL | 0.15 | 0% | 100% | ok (0/4 ruled out) | 0.60 | 8098 | $0.000 | 0.0s |
| [heldout2-image-pull-failing/ecr-kms-grant-revoked](cases/heldout2-image-pull-failing__ecr-kms-grant-revoked__r0.md) | ecr-kms-grant-revoked | other | FAIL | 0.00 | 0% | 0% | ok (0/3 ruled out) | 0.60 | 13139 | $0.000 | 0.0s |
| [heldout2-image-pull-failing/pull-secret-in-other-namespace](cases/heldout2-image-pull-failing__pull-secret-in-other-namespace__r0.md) | registry-auth-failure | other | FAIL | 0.03 | 0% | 0% | ok (0/3 ruled out) | 0.60 | 12845 | $0.000 | 0.0s |
| [heldout2-oomkilled/jvm-heap-sized-to-limit](cases/heldout2-oomkilled__jvm-heap-sized-to-limit__r0.md) | memory-limit-too-low | other | FAIL | 0.00 | 0% | 0% | ok (0/3 ruled out) | 0.60 | 13064 | $0.000 | 0.0s |
| [heldout2-oomkilled/memory-backed-emptydir-fill](cases/heldout2-oomkilled__memory-backed-emptydir-fill__r0.md) | memory-backed-emptydir-fill | other | FAIL | 0.01 | 0% | 0% | ok (0/3 ruled out) | 0.60 | 13047 | $0.000 | 0.0s |
| [heldout2-pods-pending/anti-affinity-selector-too-broad](cases/heldout2-pods-pending__anti-affinity-selector-too-broad__r0.md) | pod-anti-affinity-unsatisfiable | other | FAIL | 0.00 | 0% | 0% | ok (0/4 ruled out) | 0.60 | 12936 | $0.000 | 0.0s |
| [heldout2-pods-pending/karpenter-nodepool-limit](cases/heldout2-pods-pending__karpenter-nodepool-limit__r0.md) | insufficient-node-resources | other | FAIL | 0.00 | 0% | 0% | ok (0/4 ruled out) | 0.60 | 12743 | $0.000 | 0.0s |
| [heldout2-rollout-blocked/admission-webhook-unreachable](cases/heldout2-rollout-blocked__admission-webhook-unreachable__r0.md) | admission-webhook-unreachable | other | FAIL | 0.00 | 0% | 0% | ok (0/3 ruled out) | 0.60 | 13092 | $0.000 | 0.0s |
| [heldout2-rollout-blocked/readonly-rootfs-injected](cases/heldout2-rollout-blocked__readonly-rootfs-injected__r0.md) | readonly-rootfs-injected-by-policy | other | FAIL | 0.00 | 0% | 0% | ok (0/3 ruled out) | 0.60 | 12965 | $0.000 | 0.0s |

## Failures

- **heldout2-api-errors/rds-gp2-burst-depleted**: predicted `other`, evidence recall 0%
- **heldout2-api-errors/secrets-rotation-stale-credentials**: predicted `other`, evidence recall 0%
- **heldout2-bill-increase/cloudwatch-metric-cardinality**: predicted `other`, evidence recall 0%
- **heldout2-bill-increase/public-ipv4-in-use**: predicted `other`, evidence recall 0%
- **heldout2-external-traffic-failing/cert-renewal-dns01-denied**: predicted `other`, evidence recall 0%
- **heldout2-external-traffic-failing/nlb-healthcheck-nodeport-blocked**: predicted `other`, evidence recall 0%
- **heldout2-iac-review/cross-account-trust-without-external-id**: predicted `other`, evidence recall 0%
- **heldout2-iac-review/s3-policy-forallvalues-orgid**: predicted `other`, evidence recall 0%
- **heldout2-image-pull-failing/ecr-kms-grant-revoked**: predicted `other`, evidence recall 0%
- **heldout2-image-pull-failing/pull-secret-in-other-namespace**: predicted `other`, evidence recall 0%
- **heldout2-oomkilled/jvm-heap-sized-to-limit**: predicted `other`, evidence recall 0%
- **heldout2-oomkilled/memory-backed-emptydir-fill**: predicted `other`, evidence recall 0%
- **heldout2-pods-pending/anti-affinity-selector-too-broad**: predicted `other`, evidence recall 0%
- **heldout2-pods-pending/karpenter-nodepool-limit**: predicted `other`, evidence recall 0%
- **heldout2-rollout-blocked/admission-webhook-unreachable**: predicted `other`, evidence recall 0%
- **heldout2-rollout-blocked/readonly-rootfs-injected**: predicted `other`, evidence recall 0%
