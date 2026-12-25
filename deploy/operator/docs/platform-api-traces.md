# aap-operator (the chart): Traces (K5)

This page is part of [aap-operator (the chart)](../README.md).

## The Platform API (continued)

### Traces (K5)

K5 (2026-11-15). The operator (`otel.*`) and the Platform API (`api.otel.*`) can send **traces** as OTLP/HTTP JSON to a collector. Two blocks of the same shape, **off by default and then not a trace**: the five goldens that existed are
byte for byte what they were (no variable, volume, mount, `POD_NAMESPACE` or rule on a collector port). What a span is, what it may and may not hold, and how a collector that is down
costs nothing: [§48a](../../../docs/architecture/README.md), [`aap-trace`](../../../crates/trace/README.md), [`aap-trace-otlp`](../../../crates/trace-otlp/README.md).

| Value (`otel.`, and `api.otel.` for the API) | Default | What |
|---|---|---|
| `enabled` | `false` | |
| `endpoint` | none | **Required when on.** The full URL of the collector's traces endpoint (`http://otel-collector.observability.svc:4318/v1/traces`), written into the component's configuration file as `telemetry.otlp.endpoint` for the API and as the file's `telemetry.otlp.endpoint` for the operator (was `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT`), and used as written. An http(s) URL with no user name, password, query or fragment; **`https` when `headersSecret` is set** (a token is never sent in clear) |
| `sampler`, `samplerRatio` | `always_on`, `"1"` | `always_on`, `always_off` or `traceidratio` with a ratio from 0 to 1 |
| `resourceAttributes` | `{}` | Only `deployment.environment.name`, `k8s.cluster.name`, `service.namespace`; values `[A-Za-z0-9._-]{1,128}` |
| `headersSecret.name`, `.key`, `.header` | none | An **existing Secret** whose key holds **the value of one header alone** (`Bearer <token>`), for the operator **and, since ANR-970, the API**: each file names the mounted file under `telemetry.otlp.headers`, and the header is `headersSecret.header` (`authorization` by default). Mounted read-only at `/var/run/secrets/aap/otel` (mode `0440`; the API pod gets `fsGroup: 65532` for it, only then). **Upgrading: rewrite the key from `name=value` to the value alone** (the API's used to be a `name=value,…` list named by `AAP_OTEL_HEADERS_FILE`). A value of the old shape (it starts with the header's own name and `=`, case-insensitively, as `authorization=Bearer x`; or it holds `,` followed by `name=`) turns the operator's tracing off with one warning that says it "looks like the old name=value format", which of the two it saw, and never prints the value (`ApiKey=abc` for a header named `x-api-key`, or padded base64, is a legitimate value and is accepted); the operator keeps running. **Headers are never an environment variable** (`OTEL_EXPORTER_OTLP_HEADERS` is refused by the binaries), and the chart renders no Secret. Both keys, or neither |
| `certificate.configMap`, `.key` | none | An existing ConfigMap whose key holds a PEM bundle that is the exporter's **only** trust (a private CA): mounted at `/etc/aap/otel/ca/ca.pem`, `OTEL_EXPORTER_OTLP_CERTIFICATE`. Both, or neither |
| `to`, `ports` | `[]`, `[4318]` | The collector's peers (NetworkPolicyPeers) and port. **Required while the component's NetworkPolicy is enabled**: its policy gets one egress rule to these peers on these ports, and **there is never a rule with ports and no `to`**. An `ipBlock` without a `cidr`, or whose CIDR has a `/0` prefix, is refused (for `to` and, on the operator's block, `dns.to`) |
| `dns.to`, `dns.ports` (the operator's only) | kube-dns, `[53]` | The operator's policy has no DNS rule (it reaches the API server by address), so with tracing on it gets one. The API's policy has its own |

**Both binaries read their traces from their own configuration file** (the operator's since AD-064, the API's since ANR-970), and **no `OTEL_*` variable is read by either**: the section's keys are the standard settings in camelCase (`endpoint`, `sampler`, `samplerRatio`, `headers`, `certificate`, `resourceAttributes`), and **there is no key for a protocol**: it is `http/json` and nothing else (the standard's default is `http/protobuf`; a collector in front of a backend that
wants protobuf or gRPC does that), a proxy is not used (`HTTPS_PROXY` is not read: the collector is in the cluster), a redirect is not followed. The chart also sets `POD_NAMESPACE` from the downward API
(and `POD_NAME`, which the operator already had) for `k8s.namespace.name`, `k8s.pod.name` and `service.instance.id`, and nothing else. The operator's `Role` is what it was: the kubelet resolves the Secret and the ConfigMap.

The chart refuses these, by name:

- a block that is not a map, or has a key that is not a setting (`dns` is the operator's);
- tracing on with no usable endpoint, or with a bad sampler or ratio;
- no `to` while the policy is on, a `to` that is every address, and no or bad ports;
- a `headersSecret` with a plain `http` endpoint, and half of `headersSecret` or `certificate`;
- a resource attribute outside the list;
- in `api.extraEnv`, any `OTEL_*` or `AAP_OTEL_*` name, and `POD_NAME` and `POD_NAMESPACE` while `api.otel` is on;
- a volume named `otel-headers` or `otel-ca`, and a mount under `/etc/aap/otel` or `/var/run/secrets/aap/otel`.

With `api.enabled` off, `api.otel` is neither rendered nor checked.

`tests/otel.values.yaml` sets every value, a different one for each block, and renders to `tests/golden/otel.yaml`. CI validates it with kubeconform.
CI also runs `api --check` on the `telemetry.otlp` section of the shapes `otel` and `otel-ratio` (`cargo xtask chart api-shapes`). The second one has its ratio rendered as a number.
CI then proves that a reference the pod does not have stops nothing. Neither binary reads an `OTEL_*` variable, so BuildKit's and `grpc` change nothing.
The binary refuses a `telemetry.otlp` section it cannot use when it loads the file.

The API's spans are made before the guard, so a request that is refused for want of a token is a root span too. A flood of them can
push good spans out of the 2048-span queue (bounded, and counted under `queue_full`). **For an API that faces the internet set
`api.otel.sampler: traceidratio` with a small `samplerRatio`.**

`cargo xtask cluster chain-e2e` proves the way to a collector in its step 6b. A kind kubelet starts a pinned OpenTelemetry Collector
with this configuration. The collector receives the spans of the operator and of the Platform API, through the egress rule of each
policy. The test reads them in the layout of the `debug` exporter. It passed in CI as a shell script: run 43732918179, job
`chain-e2e` 132871058839, at `cd225d2` (*verified 2026-11-15* in the job's log). Two checks came after that run: the
`DELETE /v1/agents/{name}` span, and that no subject is in the collector's log.

The operator of a test build overflowed its stack on its first apply against a real API server (job `operator-e2e`, run 43729018894,
at `e1311b7`). Boxing the traced futures fixed it (`cf3c794`). `operator-e2e` passed at `cd225d2` (run 43732918096, job
132869222804, *verified 2026-11-15*). *Unverified*: a backend other than the OpenTelemetry Collector, a private CA (TLS to the
collector).

### The NetworkPolicy

The operator's policy lets the API server in and nothing else out (it reaches the API server by its address and calls no other service). The API's is
different in two ways, and says so: **ingress** is the peers of `api.networkPolicy.from`, on the API port only (the kubelet's probes of the health port come
from the node, which a NetworkPolicy never blocks, as in the operator's policy; §60a's "NetworkPolicy of D7, which let only the web's pods in, is replaced by the
edge's"), and **egress** is three rules, not one: the API server (`apiServer.ports`, `.cidrs`), the cluster's DNS (`dns.to` and `.ports`, UDP and TCP), and the
issuer's keys (`issuer.to`, `.ports`), because the API resolves the issuer's name and fetches its keys. Enforcement is the cluster's
CNI's. kind's kindnet **enforces** them (*verified 2026-10-16*, `operator-coder-e2e` of run 38892472909 on `main` (kind v0.33.0, node v1.35.8): `ok   a pod the registry's NetworkPolicy does not name cannot read it (status 000)`), and the kind end-to-end of D7b2 installs this policy under it: a pod the policy names reaches the API through its Service, and one it does not name, which reaches the issuer, is refused (its connection is dropped; anything else fails the job, unless `AAP_E2E_CNI_MAY_IGNORE_POLICIES=1` says the cluster has no policy support). *Verified 2026-10-16*, in the log of the job `api-e2e` of run 38896792093 (head `ef0b86f`): the API's pod was Ready under enforcement, so the rules below were enough, and the other pod was refused (`status 000`); the same in run 38970194294 (*verified 2026-10-17*).

**The defaults are wider than they look, and you should narrow them.** A rule with `ports` and no `to` allows **any address** on those ports, so with the
defaults (`apiServer.cidrs: []`, `issuer.to: []`) the pod may reach **every address of the cluster and of the internet on 443 and 6443** (the API server's
rule) **and on 443** (the issuer's), not only the API server and the issuer. The chart keeps those defaults because it cannot know the addresses; they
are what makes it work on any cluster, not a restriction. A policy that is wide on the two ports a compromised pod would use is little of a barrier, so:

* **`api.networkPolicy.apiServer.cidrs`**: the API server's endpoint addresses, `kubectl get endpoints kubernetes -o jsonpath='{.subsets[*].addresses[*].ip}'`,
  one `/32` each (the policy is applied after the Service's address is translated, so it is the endpoints that count, not the Service's `10.x` address; the
  ports are then the endpoint's, usually 6443).
* **`api.networkPolicy.issuer.to`**: for an issuer on the internet, its address range as an `ipBlock` (or the egress gateway's); for an issuer inside the
  cluster, a `namespaceSelector` and a `podSelector` for its pods, with that pod's port in `issuer.ports`.

The DNS rule is narrow by default (`kube-dns` in `kube-system`, port 53) and wide only if you empty `dns.to`. `helm install` prints a reminder while either
list is empty (`templates/NOTES.txt`).
