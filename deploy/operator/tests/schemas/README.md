# CRD schemas for kubeconform

The chart renders two custom resources: an `ExternalSecret` (the registry's token, with `externalSecrets.enabled`) and, with the
metrics values on (K4), a `ServiceMonitor`. The
`operator-image` workflow validates the render with kubeconform against the JSON schema in this directory.

| File | Resource |
|---|---|
| `external-secrets.io/externalsecret_v1.json` | `external-secrets.io/v1` `ExternalSecret` |
| `monitoring.coreos.com/servicemonitor_v1.json` | `monitoring.coreos.com/v1` `ServiceMonitor` |
| `grafana.integreatly.org/grafanadashboard_v1beta1.json` | `grafana.integreatly.org/v1beta1` `GrafanaDashboard` (ANR-1547) |
| `grafana.integreatly.org/grafanafolder_v1beta1.json` | `grafana.integreatly.org/v1beta1` `GrafanaFolder` (ANR-1547) |

The file is a byte-for-byte copy of the one in [vymalo/another-adam-rs](https://github.com/vymalo/another-adam-rs)
`deploy/coder/tests/schemas` and in [vymalo/another-agentic-system](https://github.com/vymalo/another-agentic-system)
`deploy/chart/tests/schemas`, which are copies from [datreeio/CRDs-catalog](https://github.com/datreeio/CRDs-catalog) at commit
`ad3b08c5045129d7bb1eeffd8e61719b2c8dd1e2` (fetched 2026-09-29, per the adam-rs directory's README; copied here 2026-10-05).

It is vendored because a live catalog that answers HTTP 500 once skipped a whole image job in adam-rs's CI. The core Kubernetes
schemas are still downloaded, and the workflow retries that download.

To update, pick a newer catalog commit and fetch the same path. If the chart gains another custom resource, add its schema
here, because kubeconform fails on a kind that has no schema.

```sh
C=<catalog commit>
curl -fsSL -o deploy/operator/tests/schemas/external-secrets.io/externalsecret_v1.json \
  "https://raw.githubusercontent.com/datreeio/CRDs-catalog/$C/external-secrets.io/externalsecret_v1.json"
```

`monitoring.coreos.com/servicemonitor_v1.json` is a copy from the same catalog at the same commit, fetched 2026-11-14 (sha256
`8978f86e2a7cb281a9ca7bc30d857e0553666658dfe062078c51e99d3f20cd14`); it is not copied from the sibling repositories:

```sh
curl -fsSL -o deploy/operator/tests/schemas/monitoring.coreos.com/servicemonitor_v1.json \
  "https://raw.githubusercontent.com/datreeio/CRDs-catalog/$C/monitoring.coreos.com/servicemonitor_v1.json"
```

The two `grafana.integreatly.org` files are copies from the same catalog at the same commit, fetched 2026-11-28:

```sh
for f in grafanadashboard_v1beta1 grafanafolder_v1beta1; do
  curl -fsSL -o "deploy/operator/tests/schemas/grafana.integreatly.org/$f.json" \
    "https://raw.githubusercontent.com/datreeio/CRDs-catalog/$C/grafana.integreatly.org/$f.json"
done
```
