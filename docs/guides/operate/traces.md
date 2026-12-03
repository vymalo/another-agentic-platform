# Send traces to a collector

The operator and the Platform API can each send OpenTelemetry traces to a collector. The operator makes one trace per reconcile pass. The API makes one trace per request. The wire format is OTLP over HTTP with a JSON body, and nothing else.

Tracing is **off by default**. With it off, nothing of it is rendered: no key in the operator's file, no variable, no volume, no egress rule. This page turns it on.

The two binaries also log, and that is a third signal with its own path: [Send logs to a collector](logs.md).

Install the operator first: [Install the CRDs and the operator](../deploy/install.md). The API part needs [Turn on the Platform API](../deploy/platform-api.md).

## What you need first

- **A collector that takes OTLP/HTTP JSON.** The exporter does not speak gRPC or protobuf. A backend that wants those sits behind a collector, which converts.
- **The collector's pods, as network peers.** The chart refuses an empty `to` only while the `NetworkPolicy` is enabled (it is by default). With the policy off, `to` may be empty.
- **For headers or a private CA:** an existing Secret and an existing ConfigMap in the release namespace. The chart renders neither.

## The smallest setting

A collector inside the cluster, over plain `http`, with no header:

```yaml
otel:
  enabled: true
  endpoint: http://otel-collector.observability.svc:4318/v1/traces
  to:                                  # the collector's pods: required while the policy is on
    - namespaceSelector:
        matchLabels:
          kubernetes.io/metadata.name: observability
      podSelector:
        matchLabels:
          app.kubernetes.io/name: opentelemetry-collector
api:
  otel:
    enabled: true
    endpoint: http://otel-collector.observability.svc:4318/v1/traces
    to:
      - namespaceSelector:
          matchLabels:
            kubernetes.io/metadata.name: observability
        podSelector:
          matchLabels:
            app.kubernetes.io/name: opentelemetry-collector
```

`otel` is the operator's block. `api.otel` is the API's, and it does nothing unless `api.enabled` is true. Add them to the file you used to install, or keep them in a second file and pass both. **Do not paste a second top-level `api:` block into one file.** YAML keeps the last one and drops the first without a warning: with the `api:` block already in your file, the pasted `api:` replaces it, `helm template` still exits 0, and the render has no `aap-operator-api` object. Merge the keys under your existing `api:`, or use the second-file form:

```sh
helm upgrade --install aap-operator deploy/operator --namespace aap-system \
  -f values.yaml -f traces.values.yaml --wait
```

`endpoint` is the full URL, used as written. It must be `http` or `https`, with a host, and with no user name, password, query or fragment.

### What the chart does with it

- **The operator.** It writes a `telemetry.otlp` section into the operator's configuration file, the ConfigMap `aap-operator`. The operator reads that file. It does not read any `OTEL_*` variable.
- **The API.** It writes the same section into the API's configuration file, the ConfigMap `aap-operator-api`, and gives the container `POD_NAME` and `POD_NAMESPACE` from the downward API for the resource's identity. It sets no `OTEL_*` variable, and the API reads none (ANR-970).
- **The network.** Each component's `NetworkPolicy` gets one egress rule to the peers in `to`, on `ports` (4318 by default). The rule always has a `to`. The chart never renders a rule that has ports and no peer, and it refuses `0.0.0.0/0`. The operator's policy also gets a DNS rule (`otel.dns`), because it had none.
- **The rights.** The operator's `Role` gains nothing. The kubelet resolves the Secret and the ConfigMap.

The collector rule is narrow, but the policy as a whole is not: the operator's rule for the Kubernetes API server is on ports 443 and 6443 with no `to` until you set `networkPolicy.apiServer.cidrs`.

::: in-depth Headers and a private CA

Headers need an `https` endpoint. A token is never sent in clear. They come from a **Secret mounted as a file** at `/var/run/secrets/aap/otel`, never from a variable. **Both components read the key the same way** (ANR-970): it holds **the value of one header alone** — `Bearer <token>` — and the header's name is `headersSecret.header`, `authorization` by default. The chart names one header, so a list of several cannot be expressed; put the one the collector wants.

```yaml
otel:
  enabled: true
  endpoint: https://otel-collector.observability.svc:4318/v1/traces
  sampler: traceidratio
  samplerRatio: "0.25"
  resourceAttributes:
    deployment.environment.name: prod
  headersSecret:                       # an existing Secret; the key holds the value of one header
    name: otel-operator-headers
    key: authorization
    header: authorization
  certificate:                         # an existing ConfigMap holding the PEM bundle of a private CA
    configMap: otel-ca
    key: ca.pem
  to:
    - namespaceSelector:
        matchLabels:
          kubernetes.io/metadata.name: observability
      podSelector:
        matchLabels:
          app.kubernetes.io/name: opentelemetry-collector
api:
  otel:
    enabled: true
    endpoint: https://otel-collector.observability.svc:4318/v1/traces
    sampler: traceidratio
    samplerRatio: "0.05"               # the API faces the internet: keep the ratio small
    headersSecret:                     # the key holds one header's value alone: Bearer <token>
      name: otel-api-headers
      key: headers
      header: authorization
    certificate:
      configMap: otel-ca
      key: ca.pem
    to:
      - namespaceSelector:
          matchLabels:
            kubernetes.io/metadata.name: observability
        podSelector:
          matchLabels:
            app.kubernetes.io/name: opentelemetry-collector
```

Make the Secrets and the ConfigMap **before the `helm upgrade` that turns tracing on**. The values above name them and the chart does not make them. Until they exist, the pod shows `ContainerCreating`, because the kubelet cannot mount a volume from an object that is not there. `$TOKEN` and `ca.pem` are values you supply: the token your collector expects, and the PEM file of your CA.

```sh
kubectl -n aap-system create secret generic otel-operator-headers --from-literal=authorization="Bearer $TOKEN"
kubectl -n aap-system create secret generic otel-api-headers --from-literal=headers="Bearer $TOKEN"
kubectl -n aap-system create configmap otel-ca --from-file=ca.pem
```

The certificate is the exporter's **only** trust, not an addition to the system's. A proxy is not used (`HTTPS_PROXY` is not read) and a redirect is not followed.

`sampler` is `always_on`, `always_off` or `traceidratio` in the chart, with `samplerRatio` from 0 to 1. The binaries also take the `parentbased_*` forms of those three (no parent is ever read, so each behaves as its base). `resourceAttributes` accepts only `deployment.environment.name`, `k8s.cluster.name` and `service.namespace`, with values of letters, digits, `.`, `_` and `-`.

**Upgrading an old install.** Before the settings moved into the configuration files, both keys held `name=value,...` (the operator's before AD-064, the API's before ANR-970). Each now holds the value alone, and the chart names the header. A key whose value starts with the **configured** header's name and `=` (the default `authorization`) turns that component's tracing off with one warning, and the component keeps running. **A pair for any other header is accepted as a value and is sent as one**: set `headersSecret.header` to the old pair's name and keep only the value. Rewrite the Secret's key before you upgrade ([the chart's README](../../../deploy/operator/docs/platform-api-traces.md#traces-k5)). **Upgrade the image with the chart**: an older image refuses a file with `version` or `log` in it (`deny_unknown_fields`), so a chart newer than the image leaves the old pods serving and the rollout stalled.

:::
::: in-depth The settings the binaries accept

Both binaries read the same settings from their file, as a strict subset of the standard variables' meaning. These are refused:

| Setting | Why |
|---|---|
| `OTEL_EXPORTER_OTLP_PROTOCOL` other than `http/json` | `grpc` and `http/protobuf` are not spoken. A collector converts. BuildKit injects `grpc` into its `RUN` steps |
| `OTEL_EXPORTER_OTLP_HEADERS` | A header is a file, not a variable |
| A header with an `http` endpoint | A token would travel in clear |
| A sampler other than the three above, or (for the binaries only) their `parentbased_` forms. The chart refuses `parentbased_*` | |

**A refused setting never stops a running process.** That is a rule of the code: a tracing setting must not take the service down. What a process does depends on which one it is:

- **The API at start.** It logs one warning and runs with tracing off. `api --check` is stricter: it exits 1.
- **The operator at start.** A `telemetry.otlp` section that the exporter cannot use is refused **with the file**: `operator run` exits 78, and `--check` says so. A file the section names that cannot be read (a header file) is the soft case: one warning, tracing off, and the operator goes on.

:::
::: in-depth What the chart refuses

Each row was run with `helm template`. The checks are in `_validate.tpl`; every refusal prints the location of the template that includes it, not the check's — the exact line it prints is in [the agent page](../../../.agents/docs/guides/operate/traces.md).

| Change | Exit | The chart says |
|---|---|---|
| `otel.enabled` with no `endpoint` | 1 | `otel.endpoint is required when otel.enabled is true: the full URL of the collector's OTLP/HTTP traces endpoint (http://host:4318/v1/traces), an http(s) URL with no user name, password, query or fragment` |
| an endpoint and no `otel.to`, with the policy on | 1 | `otel.to is required while otel.enabled is true and the NetworkPolicy is enabled: the peers of the collector (a rule with ports and no `to` would let the pod reach any address on them), or disable the NetworkPolicy` |
| `otel.to` with `0.0.0.0/0` | 1 | `otel.to: an ipBlock of 0.0.0.0/0 is every address: name the peers` |
| `headersSecret` with an `http` endpoint | 1 | `otel.headersSecret needs an https endpoint: the headers (a token) would be sent in clear to otel.endpoint` |
| `headersSecret.name` and no `key` | 1 | `otel.headersSecret needs both name and key, or neither` |
| `samplerRatio: 2` | 1 | `otel.samplerRatio must be a number from 0 to 1, got "2"` |
| `api.extraEnv` sets `OTEL_EXPORTER_OTLP_HEADERS` | 1 | `api.extraEnv: OTEL_EXPORTER_OTLP_HEADERS is the chart's: the tracing variables are api.otel (OTEL_*, AAP_OTEL_*, and POD_NAME and POD_NAMESPACE while api.otel.enabled)` |
| `api.extraEnv` sets `RUST_LOG` | 1 | `api.extraEnv: RUST_LOG is read by nothing since ANR-970: …` (the API takes everything from its file) |

Each has a control: the smallest setting above renders, exit 0. With `api.enabled` false, `api.otel` is neither rendered nor checked.

The binaries refuse more than the chart can see. Both checks need no cluster and no collector, and neither reads the files a setting names. **Since ANR-970 the API reads its traces from its file, not from `OTEL_*` variables** (the chart renders `telemetry.otlp` into it), so a variable of that name is ignored and the refusals are the section's.

| Change | Binary | Exit | It says |
|---|---|---|---|
| `api.otel.endpoint` changed to `http://` beside a header | `api --check` | 1 | `telemetry.otlp.headers: the headers would be sent in clear: the endpoint must be https` |
| `api.otel.sampler: sometimes` | `api --check` | 1 | `telemetry.otlp.sampler: must be always_on, always_off or traceidratio (or their parentbased_ forms)` |
| an unknown key in the API's `telemetry` section | `api --check` | 1 | the key, named |
| the operator's file with `endpoint` changed to `http://` beside a header | `operator run --check` | 78 | `telemetry.otlp.headers: the headers would be sent in clear: the endpoint must be https` |
| the operator's file with `sampler: sometimes` | `operator run --check` | 78 | `telemetry.otlp.sampler: must be always_on, always_off or traceidratio (or their parentbased_ forms)` |

Their controls: the file and the variables the chart renders for the full setting above pass both checks, exit 0. The binaries are the ones in the published images at the chart's pin (`sha-2c16326` when this was written), taken out with `docker create` and `docker cp`.

:::

## Further sections

These sections are on pages of their own:

- [Is it working?](traces/is-it-working.md#is-it-working)
- [What a span holds, and never holds](traces/is-it-working.md#what-a-span-holds-and-never-holds)
- [What proves it](traces/is-it-working.md#what-proves-it)
