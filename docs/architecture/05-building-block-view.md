# 5. Building block view

Three binaries run the platform: the operator, the Platform API and `aapctl`. Each is a composition of library crates
behind Rust traits (the ports), so an implementation is swapped at build time. One Cargo workspace holds them
([§59a](README.md), "Workspace layout"), and its crates are prefixed `aap-`.

```mermaid
flowchart LR
  accTitle: C4 container view of the platform
  accDescr: The aapctl client calls the Platform API over HTTPS with a bearer token. The Platform API and the operator both work on the Kubernetes API server, where the four CRDs are installed.
  cli["aapctl<br/>[Container: Rust CLI, bin/cli]<br/>Validates, renders and applies agents"]
  api["Platform API<br/>[Container: Rust, axum, bin/api]<br/>Reads and writes the four kinds over /v1"]
  op["Operator<br/>[Container: Rust, kube-rs, bin/operator]<br/>Reconciles agents, serves the registry"]
  crds["CRDs<br/>[deploy/crds]<br/>AgentService, AgentConfig, ModelEndpoint, ToolProvider"]
  k8s["Kubernetes API server<br/>[External]"]
  cli -->|"HTTPS, bearer JWT"| api
  api -->|"Server-side apply"| k8s
  op -->|"Watches and applies"| k8s
  crds -->|"Installed in"| k8s
```

## The block groups

The crates, the binaries and the files that ship them are in nine pages, one per group.

| Page | Group | Holds |
|---|---|---|
| [5a](05a-types-and-ports.md) | Types, ports and pure logic | `aap-api`, `aap-ports`, `aap-forms`, `aap-domain` |
| [5b](05b-kubernetes-adapters.md) | Adapters for Kubernetes | `aap-runtime-kubernetes`, `aap-store-secret`, `aap-store-cnpg`, `aap-store-postgres`, `aap-objects-kubernetes`, `aap-leader-kubernetes`, `aap-activator-kubernetes`, `aap-route-ingress` |
| [5c](05c-platform-api-and-clients.md) | The Platform API and its clients | `aap-platform-api`, `aap-auth-oidc`, `aap-auth-workload`, `aap-platform-client` |
| [5d](05d-controller-and-registry.md) | The controller, the registry and the agent front | `aap-controller` and its components, `aap-registry`, `aap-tool-probe`, `aap-activity-http`, `aap-activator` |
| [5e](05e-sleep-wake-and-meter.md) | Sleep, wake and the pod-minute meter | Two processes of the controller, each as a sequence and state pair |
| [5f](05f-usage-and-traces.md) | Usage and traces | `aap-meter`, `aap-usage`, `aap-usage-otlp`, `aap-usage-kubernetes`, `aap-usage-broker`, `aap-trace`, `aap-trace-otlp` |
| [5g](05g-binaries-images-and-deploy.md) | Binaries, images, charts and examples | `bin/operator`, `bin/api`, `bin/cli`, the CRDs, the images, the charts, the end-to-end scripts, the examples |
| [5h](05h-crates-to-binaries.md) | From ports to binaries | Component diagrams: which crates the operator (16) and the Platform API server (9) compose |
| [5i](05i-how-the-blocks-are-checked.md) | How the blocks are checked | The commands and the jobs of the two workflows |
