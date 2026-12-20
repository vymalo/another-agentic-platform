# 5b. Adapters for Kubernetes

These crates meet a port of [`aap-ports`](../../crates/ports/README.md) with the Kubernetes API. They cover the runtime of
an agent, its store, the objects of the Platform API and the leader election. Each one has a conformance suite that runs against a
real cluster in CI ([5i](05i-how-the-blocks-are-checked.md)). Back to
[the building block view](05-building-block-view.md).

| Path | What |
|---|---|
| [`crates/runtime-kubernetes`](../../crates/runtime-kubernetes/README.md) | `aap-runtime-kubernetes`: `RuntimeProvider` on native Kubernetes: a `RuntimeSpec` into StatefulSet or Deployment, Service, NetworkPolicy, ConfigMaps and claims by server-side apply, the adoption guard, `RuntimeStatus` from pods, `deletionPolicy`, `watch()`; golden YAML of the examples, a fake API server, and the conformance suite against a real cluster |
| [`crates/store-postgres`](../../crates/store-postgres/README.md) | `aap-store-postgres`: `StoreProvisioner` for a database and a role of an agent's own on one shared PostgreSQL cluster: it makes them, and the Secret that holds the connection string (it may create and delete a Secret, never read one) |
| [`crates/store-secret`](../../crates/store-secret/README.md) | `aap-store-secret`: `StoreProvisioner` for a referenced Secret: it reports the reference and never reads a Secret (the operator has no RBAC on Secrets) |
| [`crates/store-cnpg`](../../crates/store-cnpg/README.md) | `aap-store-cnpg`: `StoreProvisioner` for an operator-owned CloudNativePG `Cluster` `<service>-db`: server-side apply through the dynamic API, the reference to its `<cluster>-app` Secret (never read), readiness from its status, `deletionPolicy`, and `NotInstalled` without the CloudNativePG API |
| [`crates/objects-kubernetes`](../../crates/objects-kubernetes/README.md) | `aap-objects-kubernetes`: `AgentObjects` on the API server for the Platform API: server-side apply (`agents.vymalo.com/dashboard`, `force` off) of the dashboard's four kinds, both applies dry-run first with the version and `uid` read, GitOps objects never written, the spec as written, offers read from labelled ExternalSecrets, no Secret read; its `Role` is a file held equal to its calls |
| [`crates/leader-kubernetes`](../../crates/leader-kubernetes/README.md) | `aap-leader-kubernetes` (K7a, AD-057): the `LeaderElection` of `aap-ports` over a `coordination.k8s.io/v1` `Lease` (15, 10 and 2 seconds by default); only the holder's passes write |
| [`crates/activator-kubernetes`](../../crates/activator-kubernetes/README.md) | `aap-activator-kubernetes` (AD-087, ANR-1068): the three adapters of the activator over the API server: `Waker` (a merge patch of the `agents.vymalo.com/wake-at` annotation, then a watch until `Ready`, for the agent's own `wakeTimeout`), `Upstream` (to `<name>-direct`, the answer streamed) and `CardSource` (each agent's card in memory) |
| [`crates/route-ingress`](../../crates/route-ingress/README.md) | `aap-route-ingress` (AD-090): the `ingress` `RouteProvider`. An `Ingress` per `AgentRoute`, and beside the agent's own policy a `NetworkPolicy` that admits the ingress controller's pods. A hostname names one route of a namespace; the agent's objects are never written |
