# Turn on the Platform API: The workload listener, and its certificates

This page is part of [Turn on the Platform API](../platform-api.md).

## The workload listener, and its certificates

A service can call the API with a **certificate** instead of a token: the workload listener, on a port of its own, mutual TLS, serving **only** the owner routes. It is off unless `api.workload.enabled` is true and at least one workload is named.

The API checks a certificate in this order, and each failure has its own word: it chains to `api.workload.clientCa`; it carries the **client-authentication** extended key usage (required, not "if present"); it is inside its validity window; and it names **exactly one** URI SAN that is one of `api.workload.clients` — that SAN is the whole identity, and what it may do is the entry's `permissions`.

**A workload certificate should live about 24 h**, and the CRL is what ends one early. Set `api.workload.crlUrl` to OpenBao's PKI CRL endpoint (for example `https://openbao.example.com/v1/pki/crl`), and the API checks every certificate's chain against it: a listed leaf **or intermediate** is refused, and a list that was never read or is older than `api.workload.crlMaxAgeSecs` (2 h by default) refuses **every** certificate with `503`, never `401`. A fetch that fails keeps the list in use, and its age decides; `api.workload.crlRefreshSecs` (10 min by default) must leave room for at least two attempts before the bound. **Plain `http://` is accepted only for a loopback or a cluster-internal `*.svc` host** (an in-cluster OpenBao); an external endpoint must be `https://`, because a network path that can rewrite the list before its signature is checked is not a trust path. **Raising `crlMaxAgeSecs` admits a revoked certificate for that long**, so change it on purpose. With no `crlUrl`, a revoked certificate is refused only when it expires: keep the leaf short. The chart issues no certificate, and the orchestrator's is the orchestrator's to obtain. The shape that fits OpenBao:

| Piece | What it is |
|---|---|
| Kubernetes auth | The orchestrator's ServiceAccount token logs in to OpenBao (`auth/kubernetes/login`, a role bound to its namespace and name), and a policy gives it **`update` on `<mount>/issue/<role>`** — reading the role is not issuing |
| A PKI role with `ttl: 24h` | `ttl` is the **default** lifetime; `max_ttl: 24h` is what limits it. `client_flag: true` and `server_flag: false` (OpenBao defaults to a server certificate), `allowed_uri_sans` = the workload's exact `spiffe://...`, `require_cn: false`; the request names `uri_sans` for the same value. **One role per workload**, so a login cannot ask for another's SAN |
| A sidecar that renews | The orchestrator reads its certificate from files; a small sidecar in its pod (log in, issue, **swap a directory or a symlink** — a certificate and a key written one after the other are never a pair — and sleep until two thirds of the lifetime) keeps them fresh, and the orchestrator re-reads them when they change. **If it does not re-read them, a renewal only takes effect at the next restart**: that is the system's side of the contract |

**When the renewal fails, the API fails closed.** At expiry a **new** connection fails the TLS handshake, and a request on a connection that was already open gets `401` with the word `expired`. After a renewal the caller must load the new files **and open a new connection**: a kept-alive one still carries the old certificate.

*Unverified:* none of the OpenBao setup above was run against an OpenBao here, and neither was whether the orchestrator re-reads its files; the API's own check is what the tests and the kind end-to-end hold.

**A warning, if you want one.** `api.workload.maxLeafLifetimeSecs` (absent: off) makes the API log **one** warning — the lifetime, never the identity — the first time an **accepted** leaf lives longer than that. It never refuses a certificate: the lifetime is your issuer's, and a deployment whose PKI is not this one's has to keep working. **Leave room for the issuer's backdating:** OpenBao sets `notBefore` 30 s before the issue (its `not_before_duration` default), so a `ttl: 24h` role gives a lifetime of 86 430 s and a maximum of 86 400 would warn about every correctly issued leaf. 90 000 (25 h) is the suggested value.

## The API pod is not ready until it can reach the issuer

::: in-depth The checks behind it

`/readyz` answers `503` until the API has fetched the issuer's keys, and it also makes one call that needs the API's own rights on the cluster. So with a placeholder issuer, or when `issuer.to` or the NetworkPolicy blocks the issuer, the pod runs but never becomes ready, and `helm upgrade --wait` times out. Check:

```sh
kubectl -n aap-system logs deploy/aap-operator-api     # the chart sets fullnameOverride: aap-operator, so the Deployment is aap-operator-api
kubectl -n <release-namespace> get serviceaccount   # if you changed the name, find yours
```

then `api.networkPolicy.issuer.to` and `.ports`, `api.networkPolicy.dns`, and the issuer's URL. With `maxUnavailable: 0`, old pods keep serving during a failed rollout. The chart's `/readyz` behaviour is described in [The pod](../../../../deploy/operator/docs/platform-api-the-pod.md#the-pod).

:::
## Check the file before you deploy it

The chart cannot check everything the binary checks. Run the API's own `--check` on the configuration your values render. It needs no cluster and no issuer.

```sh
# the tag is api.image.tag in values.yaml
cid=$(docker create ghcr.io/vymalo/another-agentic-platform/api:sha-<7 hex>)
docker cp "$cid:/api" ./api && docker rm "$cid"

sh deploy/operator/tests/api-config.sh config.yaml -f values.yaml
./api --config config.yaml --check
```

The extracted binary is **static** (`ldd` says "not a dynamic executable"), so it needs no libc; the image's base is `distroless/static-debian13` (ANR-1174). `api-config.sh` renders the chart with `api.enabled=true` and writes the `config.yaml` of the API's ConfigMap to a file. The binary refuses an unknown key at every level. Then install:

```sh
helm upgrade --install aap-operator deploy/operator --namespace aap-system -f values.yaml --wait
```

## What the chart and the binary refuse

Each row was run, with the values above and one change. The checks live in `_validate.tpl`, which `templates/servicemonitor.yaml` includes, and every chart refusal prints that template's location — ignore it, the message after it is the one that matters; the exact line it prints is in [the agent page](../../../../.agents/docs/guides/deploy/platform-api.md).

| Change | Who refuses | Message |
|---|---|---|
| no `audiences` | the chart | `api.config.oidc.audiences is required: at least one audience` |
| no `allowedImageRegistries` | the chart | `api.config.defaults.allowedImageRegistries is required, at least one registry host` |
| no `networkPolicy.from` | the chart | `api.networkPolicy.from is required while api.networkPolicy.enabled` |
| `ingress.enabled` with no `host` | the chart | `api.ingress.host is required with api.ingress.enabled` |
| `allowedOrigins: ["*"]` | the chart | `a wildcard is refused: name each origin` |
| run pods on with no `api.config.defaults.coder.workVolume` | the chart | `api.config.defaults.coder.workVolume is required while runPods.enabled` |
| a misspelt key in the **file** (`oidcc`) | the binary, `--check` | excerpt: `unknown field oidcc, expected one of listen, healthListen, metricsListen, oidc, cors, defaults`, exit 1 |

A misspelt key under `api.config` in your **values** is refused first by the chart (`api.config.<key> is not a setting of the chart`); the binary's refusal is for a file you edited by hand. The chart cannot check the types below `defaults` (`coder`, `folder`, `security`). The binary refuses what is wrong in them at start: the new pod exits and never becomes ready, and with `maxUnavailable: 0` the old pods keep serving.
