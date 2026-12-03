# Dashboards

The repository ships two Grafana dashboards: one for the operator and one for the Platform API. They read the counters of [Scrape metrics](metrics.md), so set up the scrape first.

| Dashboard | Look at it when you ask |
|---|---|
| Agent platform: operator | Are reconcile passes succeeding? What is failing, and how? Is there a leader, and how many times has the lease changed hands? Are the run pods within their quota? Is the pod-minute meter getting its lines to the collector? |
| Agent platform: Platform API | Which routes are busy? Is the API answering with errors? Why are callers refused at authentication? |

## Import them

Two ways: let the chart make them, or import the JSON by hand. The chart is the one that keeps them current.

### Let the chart make them

With the [Grafana operator](https://grafana.github.io/grafana-operator/) installed, the chart renders a `GrafanaFolder` and one
`GrafanaDashboard` per file, so the operator loads them into Grafana for you. It is **off by default**; turn it on in the values you
install with:

```yaml
dashboards:
  enabled: true
  instanceSelector:          # the labels of your Grafana object (the CRD refuses an empty one)
    matchLabels:
      dashboards: grafana
  folder: another-platform   # the folder's title in Grafana
  labels: {}                 # beside the chart's, for the operator's watch
```

The charts README has the details and the refusals: [Grafana dashboards](../../../deploy/operator/docs/platform-api-the-pod.md#grafana-dashboards-anr-1547).
The dashboards' `uid` is fixed in the JSON (`aap-operator`, `aap-platform-api`), so two installs in one Grafana overwrite each
other's dashboards; give each its own Grafana, or edit the generator.

### Import by hand


The files are in `deploy/operator/dashboards/` — inside the chart, so it can ship them as Grafana objects. The [dashboards README](../../../deploy/operator/dashboards/README.md) says how to import them, how to read each panel, and which counters have no panel.

A panel that says **No data** is usually normal: a series appears only the first time it is counted.

There are **two panels for the operator's own gauges** (AD-080, ANR-1551). **Leader lease transitions** draws `aap_leader_lease_transitions`, the API server's `leaseTransitions` on the `Lease` the election holds; only the leader publishes it, so a gap means no leader (or a deployment with leader election off, which has no `Lease`). **Run pods against their quota** draws the run pods in use and the quota's hard count, summed over the watched namespaces. Both come from the operator rather than from kube-state-metrics, a component the platform does not ship.

## Change one

The JSON files are generated, so an edit made to them, or saved back from Grafana, is lost. Change the dashboard's script, `operator_dashboard.py` or `api_dashboard.py` in `tools/dashboards/`, and regenerate the file, as the [README](../../../deploy/operator/dashboards/README.md#generated-do-not-edit-the-json) shows. A check in CI refuses a file that differs from its script, and a panel that queries a metric no service emits.

The dashboards have no alerts, and no threshold is suggested: what is normal depends on your install.
