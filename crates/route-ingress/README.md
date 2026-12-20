# aap-route-ingress

The `ingress` route provider (AD-090, AD-020): an `Ingress` for each `AgentRoute`, and a `NetworkPolicy` beside the agent's own. It
implements `RouteProvider` of [`aap-ports`](../ports/README.md) over core `networking.k8s.io/v1`, so it needs no CRD of its own.

```rust,ignore
let provider = IngressRouteProvider::new(client, IngressConfig { ingress_class: Some("nginx".into()), ..IngressConfig::default() })?;
provider.ensure(&route_spec).await?;   // RouteState::Programmed, or Refused(HostnameClaimed | PublicNotAllowed)
```

| Item | What |
|---|---|
| `IngressRouteProvider::new(client, IngressConfig)`, `allows_public()` | the provider; `new` runs `IngressConfig::check` |
| `IngressConfig { ingress_class, annotations, allow_public, peers }`, `Peer { namespace_labels, pod_labels }`, `check()` | one provider's entry of the operator's file. `allow_public` is **false** by default. An annotation whose key has `snippet` in it is refused: it carries configuration into the controller. A peer that selects nothing is refused: it would admit every pod |
| `MANAGED_BY`, `ROUTE_ANNOTATION`, `policy_name(route)` | `app.kubernetes.io/managed-by: aap-route` and `agents.vymalo.com/route: <route>` on what it makes; the policy is `<route>-ingress` |

## What it makes

For the route `r` that names the agent `a` in namespace `n`:

* the `Ingress` `r`. It has a rule per hostname: `/` (`Prefix`) to the Service `a` on its port `http`. It carries the provider's class and
  annotations, and a `tls` entry for `tlsSecretRef`.
* the `NetworkPolicy` `r-ingress`, **only if the provider names peers and the agent already has a policy named `a`**. It lets the peers reach
  the agent's pods on port `http`. A pod no policy selects is open already, and the first policy that selects it would close it to every other caller.
  The policy goes again when the agent's own does.

Both carry an owner reference to the **route** when the API server has it (read by name), so deleting the route removes them. Neither carries
the runtime provider's `managed-by` value, which that provider lists and prunes by. An object of the same name that this provider did not make is
never taken, overwritten or deleted: the route is `Invalid`. The agent's own objects are never written, so a route rolls no pod.

## Claims

A hostname names one route **of a namespace**. `ensure` lists the namespace's Ingresses it made, under one lock, and refuses the route before any write.
A refusal changes nothing, so an update that is refused leaves the route as it was.

## What the cluster must grant

In each watched namespace: `get`, `list`, `patch`, `create` and `delete` on `ingresses` and `networkpolicies`, and `get` on `agentroutes`. Nothing on Secrets.

## Tests

`tests/api.rs` runs the conformance suite (`route_provider_conformance!`) twice, with and without `allowPublic`, against a fake API server.
The fake (`tests/support`) is a `tower` service behind a real `kube::Client`; it does no garbage collection and has no field ownership.
The file also tests what the suite cannot see. It checks the shape of both objects and the names the provider refuses. It also checks that
the agent's own objects are never written.
