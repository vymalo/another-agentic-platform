# Expose an agent on a hostname

An `AgentRoute` puts one agent on one or more hostnames. The route names the agent. `AgentService` has no `routes` field.

## Name a provider in the chart

A provider is a key of the operator's file, not an object. Without one, the operator watches no route.

```yaml
routes:
  providers:
    external:
      kind: ingress
      ingressClassName: nginx
      peers:
        - namespaceLabels: {kubernetes.io/metadata.name: ingress-nginx}
          podLabels: {app.kubernetes.io/name: ingress-nginx}
```

The other kind is `none`: it checks routes and exposes nothing. A route cannot be public unless its provider sets `allowPublic: true`. The chart then grants `get list patch create delete` on `ingresses`.

## Make the route

```yaml
apiVersion: agents.vymalo.com/v1alpha1
kind: AgentRoute
metadata: {name: coder-web}
spec:
  agentRef: {name: coder}
  hostnames: [coder.agents.example.com]
  providerRef: {name: external}
  tlsSecretRef: {name: coder-tls}
```

The provider makes an `Ingress` named `coder-web`, owned by the route. It sends `/` to the Service `coder`. Beside the agent's own `NetworkPolicy` it adds `coder-web-ingress`, which admits the `peers`. The agent's pods and digest do not change, so no pod rolls. `status.routes` of the agent lists the route.

## Make the route through the API

The Platform API serves routes at `/v1/routes`, with a list, a read, `PUT` and `DELETE`. It uses `ETag` as it does for the shared objects.

A read needs `platform:agents.read`. A write needs `platform:routes.write` and also `platform:agents.read`, so the caller can see the agent they expose. No default composite role holds `platform:routes.write`. Give it to a person on purpose.

```sh
aapctl apply -f examples/routes/coder-public.yaml
aapctl get routes
aapctl delete route coder-public
```

`apply` writes the agent first and the route after it. The form has `agent`, `hostnames`, `provider`, `public` and `tlsSecret`.

The API checks only the shape: the hostname rules and the bounds. The operator judges the rest. A route for an agent that does not exist is saved, and `Accepted` says `AgentNotFound`.

`GET` shows `Accepted` and `Programmed` in `status`, as for the other kinds. No agent names a route, so `usedBy` is always empty and a `DELETE` is never refused for that.

## Read the answer

| `Accepted: False` reason | Cause |
|---|---|
| `UnknownProvider` | The file has no provider of that name |
| `AgentNotFound` | No such agent in the namespace |
| `AgentNotServing` | The agent has no A2A interface or no bearer token |
| `HostnameClaimed` | Another route of the namespace has the hostname |
| `PublicNotAllowed` | The route is public and the provider does not allow it |

A hostname belongs to one route **per namespace**. Two namespaces may use the same name.

## Know the limits

- The route does not set `interfaces.a2a.publicUrl`. Set it yourself, or the agent card names an internal address.
- With no `NetworkPolicy` on the agent, the route makes none. A policy would close the agent to its other callers.
- With the activator in front, also add the peers to `activity.activator.allowFrom`.
- Deleting a route removes its objects through the owner reference, so the garbage collector must run.
