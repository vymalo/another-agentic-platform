# aap-operator (the chart): The workload listener (ANR-1011)

This page is part of [aap-operator (the chart)](../README.md).

## The Platform API (continued)

### The workload listener (ANR-1011)

`api.workload` is a second listener of the API, **mutual TLS**, for a service that calls it with a client certificate and not a token (the orchestrator; [AD-068](../../../docs/architecture/09-architecture-decisions.md)).
**Off by default, and then not a trace of it in any render** (the goldens are what they were). It serves **only** `/v1/owners/{owner}/agents...` (`platform:agents.own` or `platform:agents.read.owner`): every other path is a `404`.
The person's listener (`api.port`) reads a bearer token and never a certificate; this one reads a certificate and never a token; neither falls back to the other.

The **workload identity** ([AD-077](../../../docs/architecture/09-architecture-decisions.md), ANR-1482) is read through a
port: each mode reads a different SAN, and **mode 1's DNS SAN, `<serviceaccount>.<namespace>.svc`,
names the workload by a name Kubernetes already owns**, never the CN. Three modes:

| `identity.mode` | Identity | When |
|---|---|---|
| `uriSan` (default) | the certificate's **URI SAN** (a SPIFFE id) | mode 2, AD-065 / AD-068 |
| `dnsSan` | the certificate's **DNS SAN**, of the shape `<sa>.<ns>.svc`, lower-cased | mode 1, AD-077 decision 3 |
| `spiffe` | an attested SPIFFE SVID | mode 3, AD-077 — reserved, not built |

The `trustDomain` is a deployment value (AD-077 decision 4) — required for `uriSan` (the SPIFFE id
carries it), empty for `dnsSan`. The chart makes no OpenBao object; mode 1's PKI role is documented
at [§40](../../../docs/architecture/README.md).

```yaml
api:
  workload:
    enabled: true
    clients:                                   # mode-2 shape (AD-065); required while `identity` is absent, the default
      - spiffeId: spiffe://another/ns/another-agents/sa/orchestrator
        permissions: [platform:agents.own, platform:agents.read.owner]
      - spiffeId: spiffe://another/ns/another-agents/sa/staff
        permissions: [platform:agents.read.owner]
    # identity:                                # the new mode block; when present, the legacy `clients` is ignored
    #   mode: dnsSan                            # dnsSan | uriSan | spiffe (the block absent is no workload identity)
    #   trustDomain: ""                         # the deployment's trust domain; the chart names it, the binary does not read it
    #   clients:
    #     - dnsSan: orchestrator.agents.svc
    #       permissions: [platform:agents.own]
    tls:
      secretName: aap-api-workload-tls         # REQUIRED: a kubernetes.io/tls Secret you make (the chart makes none and holds no key)
    clientCa:
      configMap: aap-api-workload-ca           # REQUIRED: a ConfigMap whose `key` (default ca.crt) is the PEM bundle clients chain to
    from:                                      # REQUIRED while api.networkPolicy.enabled: the orchestrator's pods
      - namespaceSelector: {matchLabels: {kubernetes.io/metadata.name: another-agents}}
        podSelector: {matchLabels: {app.kubernetes.io/name: orchestrator}}
```

[`tests/workload.values.yaml`](../tests/workload.values.yaml) sets every value, the legacy URI-SAN
mode; its render is the golden [`tests/golden/workload.yaml`](../tests/golden/workload.yaml).
[`tests/workload-dnssan.values.yaml`](../tests/workload-dnssan.values.yaml) is the same shape in
`dnsSan` mode.

The listener adds these to the render:

- a container port `workload`, and a Service `<fullname>-api-workload` that the person's Service and the Ingress never name;
- a NetworkPolicy ingress rule from `from` on the TLS port;
- the Secret, mounted read-only at `/etc/aap-api-workload/tls` (mode 0440; the pod's `fsGroup` lets the non-root user read it);
- the CA key as `/etc/aap-api-workload/ca/ca.crt`;
- `workloadListener` and `workloadClients` in the configuration file.

`handshakeTimeoutSecs`, `maxHandshakesPerIp` and `maxConnections` bound the listener. Peers behind a NAT or a proxy that hides addresses share one
per-address allowance: raise it for them. A **PKI with an intermediate** works with the root alone in the CA ConfigMap: the client sends its leaf and its intermediates.

**A client certificate is always required.** A peer with none does not complete the handshake. There is no `clientAuth` value any more: the owner
removed it on 2026-11-27, and the chart refuses a values file that still says it.

**A renewal or a CA rotation needs no restart.** The API reads the server certificate and the CA bundle again when they change, within about a minute.
The next handshake and the next request take the new bundle together. A connection already open is not cut, and the new bundle judges its next request.
When a bundle cannot be read or holds no usable CA, the API keeps the old one and warns once.

**The revocation list (ANR-1373)** is `crlUrl`, with `crlRefreshSecs` and `crlMaxAgeSecs`. The API fetches it and checks every certificate's chain
against it: a listed leaf **or intermediate** is refused. It fails closed. A list never read, or older than `crlMaxAgeSecs` (2 h by default), refuses
every certificate as `503`, never `401`. A fetch that fails keeps the list in use, and its age decides. `crlTo` narrows the NetworkPolicy egress rule,
whose port comes from the URL. **Off, a revoked certificate is refused only when it expires: keep the leaf short.**

The chart refuses:

- a missing client, Secret or ConfigMap, and an unknown key;
- a SPIFFE id that is not `spiffe://<domain>/<path>`, an identity twice, and a permission outside the two workload ones;
- a port that clashes with `api.port`, `api.healthPort` or `api.metrics.port`;
- an empty `from` while the policy is on, and a `from` ipBlock that is every address (`api.networkPolicy.from` too, since ANR-1339);
- a `crlUrl` that is not `http(s)://`, a CRL bound out of range, and CRL bounds without a URL;
- a refresh that leaves less than two attempts before the bound;
- an `extraVolumes` or `extraVolumeMounts` that takes `workload-tls`, `workload-ca` or `/etc/aap-api-workload`.

[`tests/workload.values.yaml`](../tests/workload.values.yaml) sets every value but the CRL's. Its render is `tests/golden/workload.yaml`.
`api --check` reads its file and the one with the CRL (`cargo xtask chart api-shapes`), and `cargo xtask chart render-checks` holds the guarantees.
Four things are *unverified until a cluster has run them*. They are a kubelet mounting the Secret and a client reaching the port through the
NetworkPolicy. The others are a leaf of a real PKI and a real OpenBao CRL endpoint.

### The tool probe (K3a, K3b)

K3a and K3b (2026-11-18; AD-053). With `toolProbe.to` non-empty the operator probes each `ToolProvider`'s MCP server (`initialize` and
`tools/list`, [`aap-tool-probe`](../../../crates/tool-probe/README.md)) and writes `Reachable` and the tool names into its status; a provider
that names a header is `Reachable: Unknown`, reason `NeedsHeader`, because the operator reads no Secret (AD-024). **Off by default**:
`to` empty, and then not a rule or a variable of it is rendered and the goldens are byte for byte what they were. On, `to` lists the
peers the operator may reach (NetworkPolicyPeers: `namespaceSelector`, `podSelector`, `ipBlock`), `ports` the ports a probe may use and
`timeoutSecs` its deadline; the chart adds **one egress rule to exactly those peers on those ports and one DNS rule**, turns the probe on
(`toolProbe.enabled`) and passes the deadline (`toolProbe.timeoutSecs`). A NetworkPolicy names peers and never host names: a probe to a
server that is not covered has no route.

**The API server's own egress rule is separate.** With `networkPolicy.apiServer.cidrs` empty (the default) it already allows any address on
443 and 6443, so an https probe on 443 is bounded by `toolProbe.to` only once `apiServer.cidrs` names the API server's addresses. Narrow it
in a deployment that probes https servers; the chart cannot know the addresses.

| Value | Default | What |
|---|---|---|
| `toolProbe.to` | `[]` | The peers the operator may reach. Empty: no probe, and not a trace of it in any render. A peer needs a `namespaceSelector`, a `podSelector` or an `ipBlock`; in this and every other list of peers, an empty `namespaceSelector` selects every namespace and is refused (name `matchLabels` or `matchExpressions`); in this list and in `dns.to`, an `ipBlock` without a `cidr`, or whose CIDR has a `/0` prefix (`0.0.0.0/0`, `::/0`, `0::/0`), is refused |
| `toolProbe.ports` | `[80, 443]` | The ports a probe may use, as the provider's URL names them: 443 for an https server, 80 or the port of an in-cluster server. At least one while `to` is set |
| `toolProbe.timeoutSecs` | `5` | How long one probe may take, 1 to 60 s. A server that does not answer by then is `Reachable: False`, reason `Timeout`; the operator cuts it to five seconds under the pass's own deadline, so the pass is never dropped with no status |
| `toolProbe.dns.to`, `dns.ports` | kube-dns, `[53]` | The operator's policy has no DNS rule, so with a probe it gets one. `dns.to` is required while `to` is set and `networkPolicy.enabled`; the same `ipBlock` rule applies |

The status is the K2 `SharedStatus` with `probe.tools` and the `Reachable` condition. `probe.tools` holds at most 64 names, sorted, each
once, with `toolsMore` for the rest. `incomplete` says that the server still named a cursor after five pages. The condition's reason is
`Probed`, `NeedsHeader`, `Invalid`, `Unreachable`, `NotMcp` or `Timeout`. Its message holds no URL and no header name or value.

`cargo xtask chart render-checks` holds these guarantees:

- The default render has one egress rule, no port 80 and no probe key.
- The probe render has DNS and exactly the listed peers and ports.
- The operator's file has the two keys `toolProbe.enabled` and `toolProbe.timeoutSecs`, and the `Role` does not move.
- Traces and the probe stack: five rules.
- Every refusal names its value.

`cargo xtask cluster api-e2e` step 6a makes a provider through the deployed API and probes a stub MCP server on the runner through this egress. It reads
`Reachable: True` and the tools back. A second provider that names a header is `Unknown`, `NeedsHeader`.

`cargo xtask cluster k10-e2e` probes the catalogue's Kubernetes server through it, with the example's pods as the peers (`tests/e2e/k10.values.yaml`).
A folder agent then calls its `pods_list_in_namespace` through a `ToolProvider`. This was *verified 2026-11-21* on a throwaway kind
cluster (K10); the job `k10-e2e` is *unverified* until CI has run it.

### The rights

The `Role` `aap-operator-api` is in the primary namespace, the first of `watchNamespaces`. Its `RoleBinding` is to the API's own service account.

It is **exactly** the `Role` of [`crates/objects-kubernetes/tests/rbac.yaml`](../../../crates/objects-kubernetes/tests/rbac.yaml).
That crate's tests hold the file equal to the calls the crate makes, and run its conformance suite under it.
`cargo xtask chart render-checks` compares the file with the rendered `Role`, so the two cannot drift.

| Resources | Verbs |
|---|---|
| `agentservices`, `agentconfigs`, `modelendpoints`, `toolproviders` (`agents.vymalo.com`) | `create delete get list patch` |
| `externalsecrets` (`external-secrets.io`) | `list` |
| `events` (the core group) | `list` (K8: `GET /v1/agents/{name}/events`; nothing wider, no `get`, no `watch`) |

**No right on Secrets** (a `list` on Secrets would return their values), no `watch`, no workload, pod or ConfigMap, no `ClusterRole`. `/readyz`'s one call
(a `list` of one `ModelEndpoint`) is inside it. The operator's `Role` gains nothing, and has no right on ExternalSecrets or on Events. The goldens that render the API's `Role` (`api.yaml`, `runpods.yaml`) moved by the rule `events: list` (K8) and the others did not.

## The pod-minute meter (ANR-1103, AD-069)

`metering` is **off by default**, and then not a trace of it is in any render: every golden but `tests/golden/metering.yaml` is unmoved. On, the chart renders three things:

- the file's `metering` section;
- the broker's bearer (`metering.broker.tokenSecret`), mounted as the file `/var/run/secrets/aap/metering/broker-token`;
- in the operator's NetworkPolicy, DNS and exactly the peers of `metering.broker.to` and `metering.collector.to`, each on its own port.

`metering.collector.caFile` (ANR-1194) is a ConfigMap reference that mirrors `otel.certificate`: `configMap` and `key` together, both names, for an `https` endpoint only. The chart mounts that key read-only at `/etc/aap/metering/ca/ca.pem`, and the file's `metering.collector.caFile` becomes that path. The volume names the item `ca.pem`, so the path is fixed whatever the ConfigMap key is. Empty: the platform roots apply.

The chart refuses at render time what the binary would refuse at start:

- no run pods, or a `runPods.nodeType` that does not admit exactly one value;
- a peer list that is empty or is every address;
- a URL with credentials or a query;
- a missing Secret, or bounds out of range;
- a `caFile` with one of `configMap` or `key`, with an `http` endpoint, or whose names are not names.

[Turn on the pod-minute meter](../../../docs/guides/deploy/metering.md) describes the operator, the collector and the broker. **It may be enabled once the OpenTelemetry Collector's dedupe on `event_id` spans at least 24 h (ANR-1101).**

Since ANR-1198 the operator keeps the facts of a pod that vanished with minutes not acknowledged. They are in `ConfigMap`s `aap-meter-tombstones-<namespace>` in the operator's own namespace. The Role's existing `configmaps` verbs `get list patch create delete` there already allow it: no verb was added. The `ConfigMap`s have no owner, so on uninstall `kubectl -n <operator namespace> delete configmap -l app.kubernetes.io/component=meter-tombstones` removes them.

**Since ANR-1327 the meter attributes an agent pod by its owner chain**, never by parsing a name. It reads the `ReplicaSet`, `Deployment`, `StatefulSet` and `Job` of a pod with a `get` by name (the Role's rows above). A chain that ends nowhere bills nothing (`no-identity`).

The sink's counters and gauges (ANR-1194) appear on `/metrics` only when the meter is on:

- `aap_meter_sink_queued_total`, `aap_meter_sink_sent_total`, `aap_meter_sink_dropped_queue_full_total`, `aap_meter_sink_refused_total`
- `aap_meter_sink_retries_total`, `aap_meter_sink_unsent_at_shutdown_total`, `aap_meter_sink_outcomes_dropped_total`
- `aap_meter_sink_queue_depth` and `aap_meter_sink_retrying_secs` (alert on a rise of the last)

`tests/metering.values.yaml` is its golden render, and `cargo xtask chart render-checks` holds each guarantee, each broken once on purpose. Not proven: a kind cluster with a real broker and collector.

## The usage ingest is removed (AD-069)

The chart had a `usageIngest` component (AD-060). It is gone, with `bin/usage-ingest`, its image and its CI jobs: the platform provides OpenTelemetry only, and the OpenTelemetry Collector routes, enriches and dedupes. **The chart refuses a values file that still sets `usageIngest`** ("usageIngest was removed (AD-069) ... delete the key"), so an old file fails at render and does not silently deploy nothing. The image already pushed to ghcr stays where it is, and `cargo xtask chart bump-tag` no longer knows the component (`usage-ingest` is refused, exit 2).
