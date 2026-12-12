# 3. Context and scope

The platform runs agents on Kubernetes. People configure agents through the Platform API, from the dashboard or
`aapctl`. The operator turns the custom resources into running agents. It lists them in a registry that other systems
read. Every element below is named in [the building block view](05-building-block-view.md).

```mermaid
flowchart LR
  admin["Administrator<br/>[Person]<br/>Configures agents"]
  dash["Dashboard and aapctl<br/>[Clients]<br/>The /admin area of another-agentic-system, and the CLI"]
  idp["OIDC issuer<br/>[External]<br/>Signs the bearer tokens"]
  plat["another-agentic-platform<br/>[System: Rust]<br/>Operator, Platform API, registry"]
  k8s["Kubernetes API server<br/>[External]<br/>Holds the custom resources and the workloads"]
  cnpg["CloudNativePG<br/>[External]<br/>An agent's database"]
  orch["another-agentic-system<br/>[System]<br/>Orchestrator that consumes agents"]
  adam["another-adam-rs<br/>[System]<br/>The harness image the agents run"]
  mcp["MCP servers<br/>[External]<br/>Tools an agent may use"]
  otel["OTLP collector<br/>[External]<br/>Receives traces"]
  admin -->|Uses| dash
  dash -->|"Reads and writes agents, HTTPS, bearer JWT"| plat
  plat -->|"Fetches the JWKS, HTTPS"| idp
  plat -->|"Server-side apply, watch"| k8s
  plat -->|"Makes a Cluster per agent"| cnpg
  orch -->|"Lists agents, agent-registry/v1"| plat
  k8s -->|"Runs the image"| adam
  plat -->|"Probes initialize and tools/list"| mcp
  plat -->|"Exports spans, OTLP/HTTP"| otel
```

| Neighbour | What crosses the boundary |
| --- | --- |
| Dashboard and `aapctl` | The Platform API over `/v1`, with a bearer JWT; [the contract](../api/README.md) |
| OIDC issuer | Its JWKS, to check the token's signature, issuer, audience and expiry |
| Kubernetes API server | The four kinds (`AgentService`, `AgentConfig`, `ModelEndpoint`, `ToolProvider`) and the objects the operator applies |
| CloudNativePG | A `Cluster` per agent that asks for a store; the platform never reads its Secret |
| another-agentic-system | The `agent-registry/v1` document, behind one static bearer; [the contract](../extensions/agent-registry-v1.md) |
| MCP servers | `initialize` and `tools/list` over Streamable HTTP, to fill a `ToolProvider`'s status |
| OTLP collector | Spans of the operator and the Platform API, only when an endpoint is set |

## Related

- **another-agentic-system** — a protocol-agnostic orchestration layer (chat
  surface + stateless orchestrator). It consumes agents over A2A, MCP and
  webhooks like any other system. When an agent comes from this platform, it
  offers release selection through the
  [release-channels extension](../extensions/release-channels-v1.md).
- **vymalo/another-adam-rs** — the agent harness (AD-022): `adam-agent`, one binary in one image,
  with a `chat` and a `coder` profile since adam-rs v0.18. The v0 operator runs it. `adam-coder` was its earlier name. The forms write `binary: adam-agent` and still read the old name.
- **vymalo/another-agentic-images** — the toolchain image recipe (Rust, Flutter/Dart,
  Node, agent CLIs under `/opt`) coding runtimes start from.
