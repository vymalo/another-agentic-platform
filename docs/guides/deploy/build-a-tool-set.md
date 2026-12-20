# Build a tool set from other tool sets

A `ToolUniverse` is a named set of tools. It has the shape of `AgentConfig.spec.tools`, plus `extends` and a per-server `include` (AD-089). An `AgentConfig` names one with `spec.toolUniverseRef`, in the same namespace, and leaves `spec.tools` empty. The operator folds the chain first, then reads the providers, so a `providerRef` in a set is read as one in the config. The agent gets the same pods and the same digest as the same tools written inline.

## Build on another set

```yaml
kind: ToolUniverse
metadata: {name: review}
spec:
  extends: [{name: base}]
  mcpServers:
    github:
      providerRef: {name: github}
      include: [issue_read, pull_request_read]
```

## What wins

- Parents come first, in the order listed. A later parent wins over an earlier one. The set itself wins over all of them.
- A server is replaced whole, by name. No field of the replaced entry is kept.
- The chain is at most 4 sets deep, 16 sets in all, and at most 8 sets in one `extends`. A loop is refused and the message names it.

## `include` and `allowInsecureHttp`

- `include` narrows a provider's tool list. An empty result is refused, because an empty list would mean every tool. A name the provider does not list is left out of the result, and nothing says so.
- `include` needs a `providerRef`.
- `allowInsecureHttp` counts only on the set an agent names. A parent cannot widen it.

## When something is missing

A missing set, a missing parent, a loop and a set of another namespace each make the agent `Blocked`. The message names the set. An edit of any set in the chain rolls the agents that use it, and each set's status lists them in `usedBy`.
