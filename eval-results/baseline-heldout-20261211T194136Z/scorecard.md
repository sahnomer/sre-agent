# sre-agent eval: baseline-heldout

- Model: `baseline: blame latest deploy`
- Prompt: `v1-757cf471`
- Cases: 14 × 1 repeat(s) · budget 16 turns / 400000 tokens
- Run: 2026-12-11 19:41:36Z → 19:41:36Z

## Summary

- pass 0/14 (0%) · category accuracy 0% · mean score 0.05
- evidence recall 0% · grounding 36% · red herrings blamed 0% · ruled out 0%
- calibration: mean confidence 0.60 · Brier 0.360 (lower is better)
- tokens 156555 in / 3597 out · est. cost $0.000 · latency mean 0.0s p95 0.0s · 2.6 turns, 1.0 tool calls per case

## Cases

| case | expected | predicted | result | score | evidence | grounded | red herring | conf | tokens | cost | time |
|---|---|---|---|---|---|---|---|---|---|---|---|
| [heldout-bill-increase/eks-extended-support](cases/heldout-bill-increase__eks-extended-support__r0.md) | eks-extended-support | other | FAIL | 0.15 | 0% | 100% | ok (0/3 ruled out) | 0.60 | 8397 | $0.000 | 0.0s |
| [heldout-bill-increase/s3-sse-kms-without-bucket-key](cases/heldout-bill-increase__s3-sse-kms-without-bucket-key__r0.md) | s3-sse-kms-without-bucket-key | other | FAIL | 0.15 | 0% | 100% | ok (0/3 ruled out) | 0.60 | 8362 | $0.000 | 0.0s |
| [heldout-credential-exposure/github-oidc-trust-without-sub](cases/heldout-credential-exposure__github-oidc-trust-without-sub__r0.md) | iam-oidc-trust-missing-subject-condition | other | FAIL | 0.15 | 0% | 100% | ok (0/4 ruled out) | 0.60 | 8087 | $0.000 | 0.0s |
| [heldout-credential-exposure/imdsv1-on-public-proxy](cases/heldout-credential-exposure__imdsv1-on-public-proxy__r0.md) | ec2-imdsv1-enabled | other | FAIL | 0.15 | 0% | 100% | ok (0/4 ruled out) | 0.60 | 8087 | $0.000 | 0.0s |
| [heldout-dependency-5xx/nat-gateway-port-exhaustion](cases/heldout-dependency-5xx__nat-gateway-port-exhaustion__r0.md) | nat-gateway-port-exhaustion | other | FAIL | 0.00 | 0% | 0% | ok (0/4 ruled out) | 0.60 | 13715 | $0.000 | 0.0s |
| [heldout-dependency-5xx/regional-dynamodb-dns-event](cases/heldout-dependency-5xx__regional-dynamodb-dns-event__r0.md) | aws-regional-service-event | other | FAIL | 0.01 | 0% | 0% | ok (0/3 ruled out) | 0.60 | 13758 | $0.000 | 0.0s |
| [heldout-latency-timeouts/cpu-cfs-throttling](cases/heldout-latency-timeouts__cpu-cfs-throttling__r0.md) | cpu-cfs-throttling | other | FAIL | 0.00 | 0% | 0% | ok (0/3 ruled out) | 0.60 | 12880 | $0.000 | 0.0s |
| [heldout-latency-timeouts/dns-ndots-resolver-throttling](cases/heldout-latency-timeouts__dns-ndots-resolver-throttling__r0.md) | dns-ndots-amplification-resolver-throttling | other | FAIL | 0.00 | 0% | 0% | ok (0/3 ruled out) | 0.60 | 12944 | $0.000 | 0.0s |
| [heldout-nodegroup-upgrade-stuck/pdb-blocks-eviction](cases/heldout-nodegroup-upgrade-stuck__pdb-blocks-eviction__r0.md) | pdb-blocks-eviction | other | FAIL | 0.15 | 0% | 100% | ok (0/4 ruled out) | 0.60 | 8363 | $0.000 | 0.0s |
| [heldout-nodegroup-upgrade-stuck/toleration-reschedules-pod](cases/heldout-nodegroup-upgrade-stuck__toleration-reschedules-pod__r0.md) | toleration-reschedules-onto-draining-node | other | FAIL | 0.00 | 0% | 0% | ok (0/3 ruled out) | 0.60 | 13125 | $0.000 | 0.0s |
| [heldout-restart-storm/liveness-probe-checks-database](cases/heldout-restart-storm__liveness-probe-checks-database__r0.md) | liveness-probe-checks-dependency | other | FAIL | 0.00 | 0% | 0% | ok (0/3 ruled out) | 0.60 | 13213 | $0.000 | 0.0s |
| [heldout-restart-storm/slow-startup-liveness-kill](cases/heldout-restart-storm__slow-startup-liveness-kill__r0.md) | liveness-probe-too-aggressive | other | FAIL | 0.00 | 0% | 0% | ok (0/3 ruled out) | 0.60 | 12914 | $0.000 | 0.0s |
| [heldout-scaleout-stuck/dockerhub-pull-rate-limit](cases/heldout-scaleout-stuck__dockerhub-pull-rate-limit__r0.md) | registry-rate-limit | other | FAIL | 0.00 | 0% | 0% | ok (0/3 ruled out) | 0.60 | 13170 | $0.000 | 0.0s |
| [heldout-scaleout-stuck/subnet-ip-exhaustion](cases/heldout-scaleout-stuck__subnet-ip-exhaustion__r0.md) | vpc-cni-ip-exhaustion | other | FAIL | 0.00 | 0% | 0% | ok (0/3 ruled out) | 0.60 | 13137 | $0.000 | 0.0s |

## Failures

- **heldout-bill-increase/eks-extended-support**: predicted `other`, evidence recall 0%
- **heldout-bill-increase/s3-sse-kms-without-bucket-key**: predicted `other`, evidence recall 0%
- **heldout-credential-exposure/github-oidc-trust-without-sub**: predicted `other`, evidence recall 0%
- **heldout-credential-exposure/imdsv1-on-public-proxy**: predicted `other`, evidence recall 0%
- **heldout-dependency-5xx/nat-gateway-port-exhaustion**: predicted `other`, evidence recall 0%
- **heldout-dependency-5xx/regional-dynamodb-dns-event**: predicted `other`, evidence recall 0%
- **heldout-latency-timeouts/cpu-cfs-throttling**: predicted `other`, evidence recall 0%
- **heldout-latency-timeouts/dns-ndots-resolver-throttling**: predicted `other`, evidence recall 0%
- **heldout-nodegroup-upgrade-stuck/pdb-blocks-eviction**: predicted `other`, evidence recall 0%
- **heldout-nodegroup-upgrade-stuck/toleration-reschedules-pod**: predicted `other`, evidence recall 0%
- **heldout-restart-storm/liveness-probe-checks-database**: predicted `other`, evidence recall 0%
- **heldout-restart-storm/slow-startup-liveness-kill**: predicted `other`, evidence recall 0%
- **heldout-scaleout-stuck/dockerhub-pull-rate-limit**: predicted `other`, evidence recall 0%
- **heldout-scaleout-stuck/subnet-ip-exhaustion**: predicted `other`, evidence recall 0%
