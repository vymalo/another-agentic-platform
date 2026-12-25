# aap-operator (the chart): The pod

This page is part of [aap-operator (the chart)](../README.md).

## The Platform API (continued)

### The pod

`runAsNonRoot` (65532, the image's user), `RuntimeDefault` seccomp, no privilege escalation, every capability dropped, a read-only root file
system; the file is a ConfigMap mounted read-only at `/etc/aap-api/config.yaml`, given by `args: ["--config", …]` (a checksum of it is a pod
annotation, so a change rolls the pods). **It mounts no Secret and reads none**: there is none to give it (`api.extraEnv` and `api.extraVolumes` can add one, as a
proxy URL with credentials, and then the kubelet reads it; the API's `Role` still has no right on Secrets). It mounts the service account token,
which is how it reaches the cluster. `RollingUpdate` with `maxSurge: 1, maxUnavailable: 0`. Probes are the operator's: `/healthz` (startup,
liveness) and `/readyz` (readiness) on the health port; `/readyz` needs the issuer's keys **and** a call that needs the API's own rights, so a
`Role` that lacks a verb shows as *not ready*.

Its pods carry `app.kubernetes.io/name: aap-operator-api` (and `component: api`), **not** the operator's `name`, so the operator's Deployment
selector, Services and NetworkPolicy, which select on `name` and `instance`, never match them (a test holds it).

#### An issuer behind a private CA or a proxy

The API fetches the issuer's keys with `reqwest`. The file has no key for trusted certificates or for a proxy. Both come from the environment, so
the chart passes one through (`api.extraEnv`, `api.extraVolumes`, `api.extraVolumeMounts`). **What the binary reads** (*verified 2026-12-15* by reading the
sources at the versions in `Cargo.lock`, **not by running it**):

| | |
|---|---|
| **Roots** | `reqwest` 0.13.5, built with `rustls-no-provider` only (no `webpki-roots` in the build), verifies with `rustls-platform-verifier` 0.7.1, which on Linux fills its root store from `rustls_native_certs::load_native_certs()` (`src/verification/others.rs`). `rustls-native-certs` 0.8.5 (`src/lib.rs`): **if `SSL_CERT_FILE` or `SSL_CERT_DIR` is set, certificates are loaded only from there, not from the platform store**; otherwise from the platform store (on Linux, where `openssl-probe` finds `ca-certificates.crt`). So the bundle must hold every CA the issuer's certificate chain needs |
| **A wrong path** | loads no certificate. With reqwest 0.13 that is an error when the client is built (`No CA certificates were loaded from the system`, `rustls-platform-verifier` `others.rs`), not at the first fetch, because the verifier is made with the client. If some certificates load and none is valid for the issuer, every fetch fails with a certificate error. Either way `/readyz` stays *not ready* |
| **Proxy** | `Tuning::default()` has `use_system_proxy: true`, so `reqwest` reads `ALL_PROXY`, `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY`, and their lower-case names (`hyper-util` 0.1.21, `client/proxy/matcher.rs`) |
| **What they do not reach** | The cluster client of the API (`kube` 4.0.0, `Client::try_default`) trusts the service account's CA, and its in-cluster configuration has no proxy (`proxy_url: None`; `HTTPS_PROXY` is read only when a kubeconfig file is loaded, which the pod has none of). So `SSL_CERT_FILE` and a proxy affect the issuer's keys and nothing else |

The image's base is `gcr.io/distroless/static-debian13`, which ships `/etc/ssl/certs/ca-certificates.crt`. An issuer with a public certificate needs a bundle that `openssl-probe` finds when
`SSL_CERT_FILE` is not set. That it finds this one is *unverified*: no image could be pulled where this was written. The recipe for a private CA is *unverified* too: nobody tried it on a cluster, and
`cargo xtask chart render-checks` holds only that these values render:

```yaml
# kubectl create configmap aap-api-ca --from-file=ca-bundle.crt=./bundle.pem -n <release namespace>
#   bundle.pem: the private CA, and the public CAs the issuer's chain also needs; the API makes no other TLS call with reqwest
api:
  extraVolumes:
    - name: ca
      configMap:
        name: aap-api-ca
  extraVolumeMounts:
    - name: ca
      mountPath: /etc/aap-api-ca          # not under /etc/aap-api: the chart refuses that
      readOnly: true
  extraEnv:
    - name: SSL_CERT_FILE
      value: /etc/aap-api-ca/ca-bundle.crt
```

Behind a proxy, add `HTTPS_PROXY` and `NO_PROXY` (for an issuer in the cluster, `.svc,.cluster.local`) to `extraEnv`, take a proxy URL with credentials from a
Secret (`valueFrom.secretKeyRef`), and **point the NetworkPolicy at the proxy, not at the issuer**: `api.networkPolicy.issuer.to` and `.ports` are the proxy's
address and port, because that is what the pod connects to.

#### A pod that leaves

The API's listener closes at SIGTERM, the requests in flight finish for at most 25 s (`DRAIN` in [`bin/api/src/run.rs`](../../../bin/api/src/run.rs)), and
the Service takes a moment to drop the endpoint. The chart therefore holds the pod for `api.preStopSleepSeconds` (5) **before** the signal, with
`lifecycle.preStop.sleep`, the kubelet's own action: the image is distroless and has no `sleep` to run. The sleep **counts against**
`terminationGracePeriodSeconds` (*verified 2026-10-16*, [container lifecycle hooks](https://kubernetes.io/docs/concepts/containers/container-lifecycle-hooks/)),
so the grace period must hold the sleep, the drain, the 2 s the binary then gives its health endpoints to stop (`run.rs`) and 5 s of margin, and **the chart
refuses less than the sleep plus 32** (25 + 2 + 5); the default, 40 with a sleep of 5, leaves 8 s.

**Kubernetes versions** (*verified 2026-10-16*, [feature gates](https://kubernetes.io/docs/reference/command-line-tools-reference/feature-gates/)): the
gate `PodLifecycleSleepAction` was alpha and off in 1.29, beta and on from 1.30, GA in 1.34; the chart's `kubeVersion` is `>=1.37.0-0` (AD-067), so the gate is
on wherever the chart installs. `api.preStopSleepSeconds: 0` renders no hook (the pod then leaves the Service and drains at the same moment, and a request may be
sent to a pod that has closed its listener).

### The edge

§60a puts the API **on the edge, at a path or host the deployment names**: it is called with a bearer token by the web (a single-page app), the desktop
app and the mobile shells, with no web server of ours in between. **Rate limits, TLS and, if wanted, a first check of the JWT are the edge's**; the
API does not implement a limiter (a bearer API is open to any script that holds a token, and to any script that merely sends one). What the chart does for it:

* `api.ingress` makes an `Ingress` for `host` and `path` (`/v1` by default: every route of the API is under it) to the Service's port `http`. `className` and
  `annotations` are passed through, and **`annotations` is where the edge's policy is attached**. The API answers its own CORS preflights (`OPTIONS`,
  with no `Authorization`), so the edge must let an `OPTIONS` request through to it and not count it against a token.
* With a Traefik edge (the Ingress controller the system's chart is routed by), a rate limit per token is a `Middleware` that groups requests by the `Authorization` header,
  attached by the Ingress annotation. The Middleware's fields `rateLimit.average`, `.period`, `.burst` and `.sourceCriterion.requestHeaderName`, and the
  annotation `traefik.ingress.kubernetes.io/router.middlewares` with the value `<namespace>-<name>@kubernetescrd`, are as the Traefik documentation has them
  (*verified 2026-10-16*, doc.traefik.io, *RateLimit* and *Kubernetes Ingress*); **that grouping by the `Authorization` header gives a limit per token was not
  tried** (*unverified*), and the numbers are the deployment's:

  ```yaml
  # a Middleware, in the API's namespace (not part of this chart)
  apiVersion: traefik.io/v1alpha1
  kind: Middleware
  metadata: { name: api-ratelimit }
  spec:
    rateLimit:
      average: 20
      period: 1s
      burst: 40
      sourceCriterion: { requestHeaderName: Authorization }
  ---
  # and in the values of this chart
  api:
    ingress:
      enabled: true
      className: traefik
      host: api.agents.example.com
      annotations:
        traefik.ingress.kubernetes.io/router.middlewares: another-agentic-system-api-ratelimit@kubernetescrd
      tls: { secretName: api-agents-tls }
  ```

  **This example limits nothing per attacker by itself.** The `Authorization` header the Middleware groups by is not a checked token: whoever sends the request
  chooses it, so a script that sends a different forged `Bearer` value with each request gets a fresh bucket each time and is never limited (the API refuses
  every one of those requests, but only after the edge let it through and the API spent a token check on it). The Middleware limits a client that reuses one token,
  a leaked or abusive real one included, and no more. **A per-address limit is needed as well** (a second Middleware whose `sourceCriterion` is the client's
  address, `ipStrategy`, which needs the edge to see the real address behind a load balancer; its fields were not re-read here, *unverified*), **or the edge must verify the JWT**
  before it counts (a forward authentication, as below), so that the bucket is a person's and not a string an attacker invents.
  NGINX's `limit-rps` annotations limit per client address, not per token; per token on NGINX needs configuration this chart does not make.
* A check of the JWT at the edge (the system's oauth2-proxy runs with `--skip-jwt-bearer-tokens`) is optional for correctness: the API checks every token itself, so
  the edge can only add a first line. It is what makes a limit **per token or per person** mean something, and then the limit should be keyed by a claim of the
  verified token and not by the raw header. Whatever the edge does must pass `Authorization` through unchanged.
* The origins that may call from a browser are `api.config.cors.allowedOrigins`, **in the API's file**, not the edge's.

### Metrics and ServiceMonitors

K4 (2026-11-14). Both are **off by default and then not a trace**: the four goldens that existed are byte for byte what they were, and the chart renders no
`ServiceMonitor` (a cluster without the Prometheus Operator CRDs installs as before). The two components are alike:

| | Operator | Platform API |
|---|---|---|
| The endpoint | `/metrics` on 9090, the `aap_*` counters of the controllers | `/metrics` on `api.metrics.port` (9090), `aap_api_requests_total{route,method,status}` and `aap_api_auth_failures_total{reason}` ([the crate](../../../crates/platform-api/README.md#metrics)): no authentication, a listener of its own, never the API's port |
| The Service | `<fullname>-metrics`, which always exists; it carries the label `aap.vymalo.com/scrape: metrics` only while the `ServiceMonitor` is on | `<fullname>-api-metrics`, made only while the port is exposed (a peer in `api.metrics.allowFrom`, or the `ServiceMonitor`), always with that label |
| Who may scrape | `networkPolicy.metrics.allowFrom` (as before) | `api.metrics.allowFrom`: one more ingress rule of the API's policy, on the metrics port, for those peers and nobody else. Exposed, the container port `metrics` is opened, the file says `metricsListen: 0.0.0.0:<port>` and the Service exists: reachable by those peers while `api.networkPolicy` is enabled and **enforced by the cluster**, and by any pod that can reach the API's pod when it is off or not enforced. Not exposed, the file says nothing and the binary's default is the loopback (`127.0.0.1:9090`): reachable from inside the pod only |
| The `ServiceMonitor` | `metrics.serviceMonitor.{enabled, interval, labels}`: selects the Service by its name labels and the scrape label, on the port `metrics`, in the release's namespace; `labels` is what the Prometheus selects ServiceMonitors by | `api.metrics.serviceMonitor.{enabled, interval, labels}`, the same |
| Refused, by name | `metrics.serviceMonitor.enabled` with an empty `networkPolicy.metrics.allowFrom` while `networkPolicy.enabled` (the policy would drop the scrape) | `api.metrics.serviceMonitor.enabled` with an empty `api.metrics.allowFrom` while `api.networkPolicy.enabled` |

`/metrics` has no authentication. A scraper learns route templates (never a path), status counts and the reasons of authentication failures, and no name, subject or token. Peers of `api.metrics.allowFrom` follow the same rule as the operator's: a `podSelector` alone means the pods of the API's own namespace, so a Prometheus elsewhere needs a `namespaceSelector`.

Also refused: an interval that is not a duration (`30s`, `1m`), `api.metrics.port` that is not a port or equals `api.port` or `api.healthPort`, a peer with no selector, and
`METRICS_ADDR` in `api.extraEnv` (the binary reads none of them since ANR-970: the port is `api.metrics.port` in the file, which the Service and the policy follow). `tests/metrics.values.yaml` sets every one of
these values: CI validates its render with kubeconform against the vendored ServiceMonitor schema (`tests/schemas/monitoring.coreos.com/`) and feeds its file, which carries
`metricsListen: 0.0.0.0:9191`, to the image's `api --check`. *Unverified*: a scrape by a real Prometheus (the renders and the schema are what is checked).

### Grafana dashboards (ANR-1547)

The chart ships the two dashboards of [`dashboards/`](../dashboards/README.md) — `operator.json` and `api.json`, which
`tools/dashboards` writes — and, with `dashboards.enabled`, renders them as objects of the
[Grafana operator](https://grafana.github.io/grafana-operator/): one `GrafanaFolder` and one `GrafanaDashboard` per file, in the
release's namespace. **Off by default and then not a trace**: no object is rendered and the Grafana CRDs need not be installed.

```yaml
dashboards:
  enabled: true
  instanceSelector:          # the labels of your Grafana object; the CRD refuses an empty one
    matchLabels:
      dashboards: grafana
  folder: another-platform   # the folder's title in Grafana
  labels: {}                 # beside the chart's, for the operator's watch (e.g. release: kube-prometheus-stack)
```

The objects are `grafana.integreatly.org/v1beta1`: `spec.json` is the file's content, byte for byte, and `spec.folderRef` names
the folder. Two things a deployment must know:

- **The dashboards' `uid` is in the JSON** (`aap-operator`, `aap-platform-api`), so two releases in one Grafana overwrite each
  other's dashboards. A deployment that runs several installs of the platform should give each its own Grafana, or edit the
  generator.
- **The queries do not filter by namespace or job** either, so two installs scraped by one Prometheus are added together.

The chart refuses `dashboards.enabled` with an empty `instanceSelector` or an empty `folder`. It also refuses an unknown
`dashboards` key, and `labels` that is not a map. It names the value. `tests/dashboards.values.yaml` sets every value. CI validates its render with
kubeconform against the vendored schemas (`tests/schemas/grafana.integreatly.org/`). `cargo xtask chart render-checks` holds that each
`json:` block is the file. *Unverified*: a Grafana operator that applies these objects to a real Grafana.
