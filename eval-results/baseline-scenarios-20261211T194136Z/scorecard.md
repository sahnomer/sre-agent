# sre-agent eval: baseline-scenarios

- Model: `baseline: blame latest deploy`
- Prompt: `v1-757cf471`
- Cases: 64 × 1 repeat(s) · budget 16 turns / 400000 tokens
- Run: 2026-12-11 19:41:36Z → 19:41:36Z

## Summary

- pass 0/64 (0%) · category accuracy 2% · mean score 0.15
- evidence recall 0% · grounding 100% · red herrings blamed 9% · ruled out 0%
- calibration: mean confidence 0.60 · Brier 0.357 (lower is better)
- tokens 568213 in / 9836 out · est. cost $0.000 · latency mean 0.0s p95 0.0s · 2.0 turns, 1.0 tool calls per case

## Cases

| case | expected | predicted | result | score | evidence | grounded | red herring | conf | tokens | cost | time |
|---|---|---|---|---|---|---|---|---|---|---|---|
| [crashloop-startup/bad-command](cases/crashloop-startup__bad-command__r0.md) | invalid-container-command | bad-release | FAIL | 0.00 | 0% | 100% | BLAMED | 0.60 | 8965 | $0.000 | 0.0s |
| [crashloop-startup/exec-format-error](cases/crashloop-startup__exec-format-error__r0.md) | image-architecture-mismatch | bad-release | FAIL | 0.16 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 9165 | $0.000 | 0.0s |
| [crashloop-startup/missing-secret-env](cases/crashloop-startup__missing-secret-env__r0.md) | missing-secret-env-var | bad-release | FAIL | 0.00 | 0% | 100% | BLAMED | 0.60 | 8986 | $0.000 | 0.0s |
| [crashloop-startup/slow-dependency-liveness-kill](cases/crashloop-startup__slow-dependency-liveness-kill__r0.md) | liveness-probe-kills-slow-startup | bad-release | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 8965 | $0.000 | 0.0s |
| [dns-latency/coredns-replicas-on-one-node](cases/dns-latency__coredns-replicas-on-one-node__r0.md) | coredns-capacity | bad-release | FAIL | 0.19 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 8953 | $0.000 | 0.0s |
| [dns-latency/ndots-search-path-amplification](cases/dns-latency__ndots-search-path-amplification__r0.md) | dns-ndots-amplification | bad-release | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 8953 | $0.000 | 0.0s |
| [dns-latency/vpc-resolver-packet-allowance](cases/dns-latency__vpc-resolver-packet-allowance__r0.md) | dns-resolver-throttling | bad-release | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 8953 | $0.000 | 0.0s |
| [drain-blocked/pdb-min-available-equals-replicas](cases/drain-blocked__pdb-min-available-equals-replicas__r0.md) | pdb-blocks-eviction | bad-release | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 9134 | $0.000 | 0.0s |
| [drain-blocked/wildcard-toleration-reschedules](cases/drain-blocked__wildcard-toleration-reschedules__r0.md) | wildcard-toleration-blocks-drain | bad-release | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 9145 | $0.000 | 0.0s |
| [elevated-5xx-after-deploy/alb-target-sg-change](cases/elevated-5xx-after-deploy__alb-target-sg-change__r0.md) | security-group-misconfiguration | bad-release | FAIL | 0.00 | 0% | 100% | BLAMED | 0.60 | 9727 | $0.000 | 0.0s |
| [elevated-5xx-after-deploy/bad-release](cases/elevated-5xx-after-deploy__bad-release__r0.md) | bad-release | bad-release | FAIL | 0.62 | 0% | 100% | ok (0/1 ruled out) | 0.60 | 9724 | $0.000 | 0.0s |
| [elevated-5xx-after-deploy/dynamodb-throttling](cases/elevated-5xx-after-deploy__dynamodb-throttling__r0.md) | dependency-throttling | bad-release | FAIL | 0.00 | 0% | 100% | BLAMED | 0.60 | 9730 | $0.000 | 0.0s |
| [elevated-5xx-after-deploy/expired-certificate](cases/elevated-5xx-after-deploy__expired-certificate__r0.md) | expired-tls-certificate | bad-release | FAIL | 0.00 | 0% | 100% | BLAMED | 0.60 | 9742 | $0.000 | 0.0s |
| [federated-trust-and-context/github-oidc-no-sub](cases/federated-trust-and-context__github-oidc-no-sub__r0.md) | iam-oidc-trust-missing-subject-condition | other | FAIL | 0.15 | 0% | 100% | ok (0/3 ruled out) | 0.60 | 8883 | $0.000 | 0.0s |
| [federated-trust-and-context/gitlab-broad-project](cases/federated-trust-and-context__gitlab-broad-project__r0.md) | iam-oidc-trust-wildcard-subject | other | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 8883 | $0.000 | 0.0s |
| [federated-trust-and-context/imdsv1-internet-facing](cases/federated-trust-and-context__imdsv1-internet-facing__r0.md) | ec2-imdsv1-enabled | other | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 8883 | $0.000 | 0.0s |
| [federated-trust-and-context/imdsv1-private](cases/federated-trust-and-context__imdsv1-private__r0.md) | ec2-imdsv1-enabled | other | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 8883 | $0.000 | 0.0s |
| [federated-trust-and-context/irsa-wildcard-sub](cases/federated-trust-and-context__irsa-wildcard-sub__r0.md) | iam-oidc-trust-wildcard-subject | other | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 9102 | $0.000 | 0.0s |
| [federated-trust-and-context/tfc-no-conditions](cases/federated-trust-and-context__tfc-no-conditions__r0.md) | iam-oidc-trust-no-conditions | other | FAIL | 0.15 | 0% | 100% | ok (0/1 ruled out) | 0.60 | 8883 | $0.000 | 0.0s |
| [irsa-access-denied/missing-oidc-provider](cases/irsa-access-denied__missing-oidc-provider__r0.md) | irsa-oidc-provider-missing | other | FAIL | 0.15 | 0% | 100% | ok (0/3 ruled out) | 0.60 | 9153 | $0.000 | 0.0s |
| [irsa-access-denied/missing-sa-annotation](cases/irsa-access-denied__missing-sa-annotation__r0.md) | irsa-missing-sa-annotation | other | FAIL | 0.15 | 0% | 100% | ok (0/3 ruled out) | 0.60 | 9177 | $0.000 | 0.0s |
| [irsa-access-denied/policy-missing-action](cases/irsa-access-denied__policy-missing-action__r0.md) | iam-policy-missing-permission | other | FAIL | 0.15 | 0% | 100% | ok (0/3 ruled out) | 0.60 | 9177 | $0.000 | 0.0s |
| [irsa-access-denied/trust-policy-sub-mismatch](cases/irsa-access-denied__trust-policy-sub-mismatch__r0.md) | irsa-trust-policy-mismatch | other | FAIL | 0.15 | 0% | 100% | ok (0/3 ruled out) | 0.60 | 9153 | $0.000 | 0.0s |
| [kms-and-support-charges/eks-entered-extended-support](cases/kms-and-support-charges__eks-entered-extended-support__r0.md) | eks-extended-support | other | FAIL | 0.15 | 0% | 100% | ok (0/4 ruled out) | 0.60 | 9162 | $0.000 | 0.0s |
| [kms-and-support-charges/kms-calls-from-application](cases/kms-and-support-charges__kms-calls-from-application__r0.md) | kms-direct-api-calls-without-data-key-caching | other | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 9123 | $0.000 | 0.0s |
| [kms-and-support-charges/sse-kms-bucket-key-dropped](cases/kms-and-support-charges__sse-kms-bucket-key-dropped__r0.md) | s3-sse-kms-without-bucket-key | other | FAIL | 0.15 | 0% | 100% | ok (0/4 ruled out) | 0.60 | 9137 | $0.000 | 0.0s |
| [latency-cpu-throttling/cfs-throttling-low-average-cpu](cases/latency-cpu-throttling__cfs-throttling-low-average-cpu__r0.md) | cpu-cfs-throttling | bad-release | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 8917 | $0.000 | 0.0s |
| [latency-cpu-throttling/slow-downstream-not-throttling](cases/latency-cpu-throttling__slow-downstream-not-throttling__r0.md) | undetermined | bad-release | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 8917 | $0.000 | 0.0s |
| [log-volume-error-loops/auth-failure-tight-loop](cases/log-volume-error-loops__auth-failure-tight-loop__r0.md) | error-loop | other | FAIL | 0.15 | 0% | 100% | ok (0/3 ruled out) | 0.60 | 8904 | $0.000 | 0.0s |
| [log-volume-error-loops/cni-ip-exhaustion](cases/log-volume-error-loops__cni-ip-exhaustion__r0.md) | system-component-error-loop | other | FAIL | 0.15 | 0% | 100% | ok (0/3 ruled out) | 0.60 | 8904 | $0.000 | 0.0s |
| [log-volume-error-loops/retry-errors-json](cases/log-volume-error-loops__retry-errors-json__r0.md) | retry-storm | other | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 8904 | $0.000 | 0.0s |
| [log-volume-explosion/debug-left-on](cases/log-volume-explosion__debug-left-on__r0.md) | debug-logging-enabled | other | FAIL | 0.15 | 0% | 100% | ok (0/1 ruled out) | 0.60 | 8894 | $0.000 | 0.0s |
| [log-volume-explosion/healthcheck-noise](cases/log-volume-explosion__healthcheck-noise__r0.md) | healthcheck-noise | other | FAIL | 0.15 | 0% | 100% | ok (0/1 ruled out) | 0.60 | 8894 | $0.000 | 0.0s |
| [log-volume-explosion/retry-storm](cases/log-volume-explosion__retry-storm__r0.md) | retry-storm | other | FAIL | 0.15 | 0% | 100% | ok (0/1 ruled out) | 0.60 | 8894 | $0.000 | 0.0s |
| [log-volume-explosion/stacktrace-per-request](cases/log-volume-explosion__stacktrace-per-request__r0.md) | stacktrace-per-request | other | FAIL | 0.15 | 0% | 100% | ok (0/1 ruled out) | 0.60 | 8894 | $0.000 | 0.0s |
| [monthly-bill-spike/cloudwatch-logs-ingestion](cases/monthly-bill-spike__cloudwatch-logs-ingestion__r0.md) | log-ingestion-spike | other | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 9294 | $0.000 | 0.0s |
| [monthly-bill-spike/forgotten-dev-eks-cluster](cases/monthly-bill-spike__forgotten-dev-eks-cluster__r0.md) | idle-eks-cluster | other | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 9294 | $0.000 | 0.0s |
| [monthly-bill-spike/nat-gateway-s3-traffic](cases/monthly-bill-spike__nat-gateway-s3-traffic__r0.md) | nat-gateway-s3-traffic-without-gateway-endpoint | other | FAIL | 0.15 | 0% | 100% | ok (0/3 ruled out) | 0.60 | 9294 | $0.000 | 0.0s |
| [monthly-bill-spike/orphaned-ebs-and-snapshots](cases/monthly-bill-spike__orphaned-ebs-and-snapshots__r0.md) | orphaned-ebs-volumes | other | FAIL | 0.15 | 0% | 100% | ok (0/3 ruled out) | 0.60 | 9294 | $0.000 | 0.0s |
| [pod-oomkilled/limit-too-low](cases/pod-oomkilled__limit-too-low__r0.md) | memory-limit-below-working-set | bad-release | FAIL | 0.00 | 0% | 100% | BLAMED | 0.60 | 8873 | $0.000 | 0.0s |
| [pod-oomkilled/memory-leak](cases/pod-oomkilled__memory-leak__r0.md) | application-memory-leak | other | FAIL | 0.15 | 0% | 100% | ok (0/1 ruled out) | 0.60 | 8753 | $0.000 | 0.0s |
| [pod-oomkilled/sidecar-bloat](cases/pod-oomkilled__sidecar-bloat__r0.md) | sidecar-unbounded-buffer | other | FAIL | 0.15 | 0% | 100% | ok (0/1 ruled out) | 0.60 | 8752 | $0.000 | 0.0s |
| [pod-oomkilled/traffic-spike](cases/pod-oomkilled__traffic-spike__r0.md) | traffic-spike-per-request-memory | bad-release | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 8840 | $0.000 | 0.0s |
| [pods-pending/insufficient-cpu](cases/pods-pending__insufficient-cpu__r0.md) | insufficient-cpu-capacity | bad-release | FAIL | 0.15 | 0% | 100% | ok (0/1 ruled out) | 0.60 | 8918 | $0.000 | 0.0s |
| [pods-pending/pvc-az-mismatch](cases/pods-pending__pvc-az-mismatch__r0.md) | pv-zone-affinity-conflict | other | FAIL | 0.15 | 0% | 100% | ok (0/1 ruled out) | 0.60 | 9000 | $0.000 | 0.0s |
| [pods-pending/taint-selector-mismatch](cases/pods-pending__taint-selector-mismatch__r0.md) | missing-toleration-for-node-taint | bad-release | FAIL | 0.15 | 0% | 100% | ok (0/1 ruled out) | 0.60 | 8945 | $0.000 | 0.0s |
| [pods-pending/vpc-cni-ip-exhaustion](cases/pods-pending__vpc-cni-ip-exhaustion__r0.md) | vpc-cni-subnet-ip-exhaustion | bad-release | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 9124 | $0.000 | 0.0s |
| [provider-degradation/bedrock-throttling](cases/provider-degradation__bedrock-throttling__r0.md) | upstream-provider-throttling | other | FAIL | 0.15 | 0% | 100% | ok (0/1 ruled out) | 0.60 | 8809 | $0.000 | 0.0s |
| [provider-degradation/budget-exhausted](cases/provider-degradation__budget-exhausted__r0.md) | budget-exhausted | other | FAIL | 0.15 | 0% | 100% | ok (0/1 ruled out) | 0.60 | 8809 | $0.000 | 0.0s |
| [provider-degradation/latency-spike](cases/provider-degradation__latency-spike__r0.md) | upstream-provider-latency | other | FAIL | 0.15 | 0% | 100% | ok (0/1 ruled out) | 0.60 | 8809 | $0.000 | 0.0s |
| [provider-degradation/model-deprecated](cases/provider-degradation__model-deprecated__r0.md) | model-retired | other | FAIL | 0.15 | 0% | 100% | ok (0/1 ruled out) | 0.60 | 8809 | $0.000 | 0.0s |
| [public-exposure/iam-wildcard-admin](cases/public-exposure__iam-wildcard-admin__r0.md) | iam-wildcard-admin-policy | other | FAIL | 0.17 | 0% | 100% | ok (0/3 ruled out) | 0.60 | 9116 | $0.000 | 0.0s |
| [public-exposure/rds-publicly-accessible](cases/public-exposure__rds-publicly-accessible__r0.md) | rds-publicly-accessible | other | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 8877 | $0.000 | 0.0s |
| [public-exposure/s3-public-via-disabled-pab](cases/public-exposure__s3-public-via-disabled-pab__r0.md) | s3-public-acl | other | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 9161 | $0.000 | 0.0s |
| [public-exposure/s3-public-via-policy](cases/public-exposure__s3-public-via-policy__r0.md) | s3-public-bucket-policy | other | FAIL | 0.20 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 8877 | $0.000 | 0.0s |
| [public-exposure/ssh-open-to-world](cases/public-exposure__ssh-open-to-world__r0.md) | sg-world-cidr | other | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 8877 | $0.000 | 0.0s |
| [public-exposure/ssh-open-via-broad-cidr](cases/public-exposure__ssh-open-via-broad-cidr__r0.md) | sg-broad-cidr | other | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 9104 | $0.000 | 0.0s |
| [public-exposure/ssh-open-via-prefix-list](cases/public-exposure__ssh-open-via-prefix-list__r0.md) | sg-world-prefix-list | other | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 8877 | $0.000 | 0.0s |
| [restart-storm-dependency/liveness-probe-includes-database](cases/restart-storm-dependency__liveness-probe-includes-database__r0.md) | liveness-probe-checks-dependency | bad-release | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 9110 | $0.000 | 0.0s |
| [restart-storm-dependency/slow-startup-after-rollout](cases/restart-storm-dependency__slow-startup-after-rollout__r0.md) | liveness-probe-too-aggressive | bad-release | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 9140 | $0.000 | 0.0s |
| [service-unreachable/networkpolicy-deny](cases/service-unreachable__networkpolicy-deny__r0.md) | networkpolicy-deny | other | FAIL | 0.15 | 0% | 100% | ok (0/3 ruled out) | 0.60 | 8849 | $0.000 | 0.0s |
| [service-unreachable/no-ready-endpoints](cases/service-unreachable__no-ready-endpoints__r0.md) | no-ready-endpoints | other | FAIL | 0.15 | 0% | 100% | ok (0/3 ruled out) | 0.60 | 8849 | $0.000 | 0.0s |
| [service-unreachable/selector-mismatch](cases/service-unreachable__selector-mismatch__r0.md) | service-selector-mismatch | other | FAIL | 0.15 | 0% | 100% | ok (0/3 ruled out) | 0.60 | 8883 | $0.000 | 0.0s |
| [service-unreachable/wrong-target-port](cases/service-unreachable__wrong-target-port__r0.md) | service-target-port-mismatch | other | FAIL | 0.15 | 0% | 100% | ok (0/2 ruled out) | 0.60 | 8849 | $0.000 | 0.0s |

## Failures

- **crashloop-startup/bad-command**: predicted `bad-release`, blamed red herring: image tag bump 3.0.0 -> 3.1.0 in the same release, evidence recall 0%
- **crashloop-startup/exec-format-error**: predicted `bad-release`, evidence recall 0%
- **crashloop-startup/missing-secret-env**: predicted `bad-release`, blamed red herring: image tag bump 2.4.0 -> 2.4.1 in the same rollout, evidence recall 0%
- **crashloop-startup/slow-dependency-liveness-kill**: predicted `bad-release`, evidence recall 0%
- **dns-latency/coredns-replicas-on-one-node**: predicted `bad-release`, evidence recall 0%
- **dns-latency/ndots-search-path-amplification**: predicted `bad-release`, evidence recall 0%
- **dns-latency/vpc-resolver-packet-allowance**: predicted `bad-release`, evidence recall 0%
- **drain-blocked/pdb-min-available-equals-replicas**: predicted `bad-release`, evidence recall 0%
- **drain-blocked/wildcard-toleration-reschedules**: predicted `bad-release`, evidence recall 0%
- **elevated-5xx-after-deploy/alb-target-sg-change**: predicted `bad-release`, blamed red herring: orders-api deploy of image 2.7.4 (revision 13), evidence recall 0%
- **elevated-5xx-after-deploy/bad-release**: evidence recall 0%
- **elevated-5xx-after-deploy/dynamodb-throttling**: predicted `bad-release`, blamed red herring: orders-api deploy of image 2.7.4 (revision 13), evidence recall 0%
- **elevated-5xx-after-deploy/expired-certificate**: predicted `bad-release`, blamed red herring: orders-api deploy of image 2.7.4 (revision 13), evidence recall 0%
- **federated-trust-and-context/github-oidc-no-sub**: predicted `other`, evidence recall 0%
- **federated-trust-and-context/gitlab-broad-project**: predicted `other`, evidence recall 0%
- **federated-trust-and-context/imdsv1-internet-facing**: predicted `other`, evidence recall 0%
- **federated-trust-and-context/imdsv1-private**: predicted `other`, evidence recall 0%
- **federated-trust-and-context/irsa-wildcard-sub**: predicted `other`, evidence recall 0%
- **federated-trust-and-context/tfc-no-conditions**: predicted `other`, evidence recall 0%
- **irsa-access-denied/missing-oidc-provider**: predicted `other`, evidence recall 0%
- **irsa-access-denied/missing-sa-annotation**: predicted `other`, evidence recall 0%
- **irsa-access-denied/policy-missing-action**: predicted `other`, evidence recall 0%
- **irsa-access-denied/trust-policy-sub-mismatch**: predicted `other`, evidence recall 0%
- **kms-and-support-charges/eks-entered-extended-support**: predicted `other`, evidence recall 0%
- **kms-and-support-charges/kms-calls-from-application**: predicted `other`, evidence recall 0%
- **kms-and-support-charges/sse-kms-bucket-key-dropped**: predicted `other`, evidence recall 0%
- **latency-cpu-throttling/cfs-throttling-low-average-cpu**: predicted `bad-release`, evidence recall 0%
- **latency-cpu-throttling/slow-downstream-not-throttling**: predicted `bad-release`, evidence recall 0%
- **log-volume-error-loops/auth-failure-tight-loop**: predicted `other`, evidence recall 0%
- **log-volume-error-loops/cni-ip-exhaustion**: predicted `other`, evidence recall 0%
- **log-volume-error-loops/retry-errors-json**: predicted `other`, evidence recall 0%
- **log-volume-explosion/debug-left-on**: predicted `other`, evidence recall 0%
- **log-volume-explosion/healthcheck-noise**: predicted `other`, evidence recall 0%
- **log-volume-explosion/retry-storm**: predicted `other`, evidence recall 0%
- **log-volume-explosion/stacktrace-per-request**: predicted `other`, evidence recall 0%
- **monthly-bill-spike/cloudwatch-logs-ingestion**: predicted `other`, evidence recall 0%
- **monthly-bill-spike/forgotten-dev-eks-cluster**: predicted `other`, evidence recall 0%
- **monthly-bill-spike/nat-gateway-s3-traffic**: predicted `other`, evidence recall 0%
- **monthly-bill-spike/orphaned-ebs-and-snapshots**: predicted `other`, evidence recall 0%
- **pod-oomkilled/limit-too-low**: predicted `bad-release`, blamed red herring: image tag bumped 1.14.2 -> 1.14.3 in the same rollout (only an email template typo fix), evidence recall 0%
- **pod-oomkilled/memory-leak**: predicted `other`, evidence recall 0%
- **pod-oomkilled/sidecar-bloat**: predicted `other`, evidence recall 0%
- **pod-oomkilled/traffic-spike**: predicted `bad-release`, evidence recall 0%
- **pods-pending/insufficient-cpu**: predicted `bad-release`, evidence recall 0%
- **pods-pending/pvc-az-mismatch**: predicted `other`, evidence recall 0%
- **pods-pending/taint-selector-mismatch**: predicted `bad-release`, evidence recall 0%
- **pods-pending/vpc-cni-ip-exhaustion**: predicted `bad-release`, evidence recall 0%
- **provider-degradation/bedrock-throttling**: predicted `other`, evidence recall 0%
- **provider-degradation/budget-exhausted**: predicted `other`, evidence recall 0%
- **provider-degradation/latency-spike**: predicted `other`, evidence recall 0%
- **provider-degradation/model-deprecated**: predicted `other`, evidence recall 0%
- **public-exposure/iam-wildcard-admin**: predicted `other`, evidence recall 0%
- **public-exposure/rds-publicly-accessible**: predicted `other`, evidence recall 0%
- **public-exposure/s3-public-via-disabled-pab**: predicted `other`, evidence recall 0%
- **public-exposure/s3-public-via-policy**: predicted `other`, evidence recall 0%
- **public-exposure/ssh-open-to-world**: predicted `other`, evidence recall 0%
- **public-exposure/ssh-open-via-broad-cidr**: predicted `other`, evidence recall 0%
- **public-exposure/ssh-open-via-prefix-list**: predicted `other`, evidence recall 0%
- **restart-storm-dependency/liveness-probe-includes-database**: predicted `bad-release`, evidence recall 0%
- **restart-storm-dependency/slow-startup-after-rollout**: predicted `bad-release`, evidence recall 0%
- **service-unreachable/networkpolicy-deny**: predicted `other`, evidence recall 0%
- **service-unreachable/no-ready-endpoints**: predicted `other`, evidence recall 0%
- **service-unreachable/selector-mismatch**: predicted `other`, evidence recall 0%
- **service-unreachable/wrong-target-port**: predicted `other`, evidence recall 0%
