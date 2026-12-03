# Find why an agent is not Ready: Read the Events

This page is part of [Find why an agent is not Ready](../not-ready.md).

## Read the Events

The operator writes one Event on the `AgentService` each time its state, or the reason on `Ready`, changes. It is `Normal` for `Reconciled`, `Provisioning`, `Suspended`, `Sleeping` and `Waking` unless the agent is `Blocked`, and `Warning` for the rest (`WakeTimedOut` among them). The message is the condition's message, cut at 1,000 characters.

```sh
kubectl -n agents describe agentservice badimage     # Events are at the bottom
kubectl -n agents get events --sort-by=.lastTimestamp
```

The first command, on the same agent:

```text
Events:
  Type     Reason        Age   From          Message
  ----     ------        ----  ----          -------
  Normal   Provisioning  34s   aap-operator  a rollout is in progress
  Warning  ImagePull     33s   aap-operator  the image of container agent cannot be pulled
```

The second command also shows what the kubelet and the controllers said about the pod, which the conditions only summarise. For `badimage` it held `Failed to pull image "registry.invalid/none:1": ... no such host`, and for the missing Secret `Error: secret "absent-secret" not found`.

::: in-depth The operator's log

When the conditions and the Events say nothing, or say nothing at all, read the operator's log:

```sh
kubectl -n aap-system logs deploy/aap-operator
```

With more than one replica this reads one pod, and only the leader reconciles: if that pod is a follower, read the leader's (`kubectl -n <primary namespace> get lease aap-operator` names it).

:::
::: in-depth Through the Platform API

With the API on, `GET /v1/agents/{name}/events` gives the same Events to someone who has no `kubectl` and holds `platform:agents.read`:

```sh
curl -s -H "Authorization: Bearer $TOKEN" https://api.example/v1/agents/hello/events \
  | jq '.incomplete, (.events[] | [.lastSeen, .type, .reason, .object.name, .by])'
```

The answer is `{ "events": [...], "incomplete": false }`. Each event is `{ type, reason, message, object: { kind, name }, count, firstSeen, lastSeen, by }`.

- **Newest first, at most 100.** A message has control and bidirectional characters cleaned out and is cut at 1,024 characters. Treat it as text, never as markup: it is the cluster's own words. The API never logs it.
- **Attributed by the names the operator gives an agent's objects.** The agent's `AgentService` and `AgentConfig` are matched by `uid` (`by: "uid"`). Its workloads (`<agent>`, `<agent>-front`, `<agent>-egress`), their ReplicaSets and pods, and the store's `<agent>-db` cluster, pods, jobs and services are matched by name and shape (`by: "name"`). An event of another agent's object never appears. **An unrelated object whose name has the same shape can.** That is why each event says `by`.
- **Not covered:** volume claims, and the pods a coder makes for its runs.
- **`incomplete: true`** means the API stopped reading the namespace's Events before the end (5,000 events, or a listing that expired twice). An event of this agent may be missing.
- **An empty list does not mean healthy.** Kubernetes keeps Events for a limited time. The API server's default is one hour.
- An agent that does not exist is a `404`. The API's own `Role` has `list` on `events` and nothing wider. An API whose chart is older than its image answers `503` on this route alone: move the chart and the image together.

:::
::: in-depth Through aapctl

```sh
aapctl login --server https://api.example --issuer https://issuer.example/realms/platform   # once, in a browser
aapctl get agents                    # NAME KIND STATE MANAGED-BY SUSPENDED TITLE
aapctl get agents badimage -o json   # the whole answer: state, conditions, status
```

The state is lower case here: `saving`, `blocked`, `degraded`, `ready`, `suspended` or `deleting`. The `conditions` in the JSON are the ones above. Where a token comes from is on [Turn on the Platform API](../../deploy/platform-api.md) (`$TOKEN` in the `curl` above is one the issuer gave you, and `aapctl login` also takes `--token-stdin`). `aapctl` has no command for Events at this commit: use the route, or `kubectl`. `aapctl` ships in no image: build it from the repository (`cargo run -q -p aap-cli -- get agents`).

:::
