# 5h. From ports to binaries

Every infrastructure seam is a Rust trait in a library crate, with a testkit. An adapter is another crate that meets the
trait. A binary only composes adapters, so a different implementation is a different build, never a runtime plugin
(AD-020). Back to [the building block view](05-building-block-view.md).

The two diagrams read left to right: a port, the adapters that meet it, and the binary that composes them. A feature of
the operator turns some adapters on: `runtime-kubernetes`, `store-cnpg` and `registry`.

## The operator

The operator composes 18 library crates. Two of them are only types and logic: `aap-api` and `aap-domain` sit with
`aap-ports` in one box below. `aap-tool-probe` is not composed by the binary: the controller uses it.

```mermaid
flowchart LR
  accTitle: C4 component view of the operator binary by crate
  accDescr: The ports and types, the adapters that meet each port, and the operator binary that composes them. Eighteen crates in all.
  subgraph ports["Ports and types"]
    direction TB
    core["aap-api, aap-domain, aap-ports<br/>[Libraries]<br/>The kinds, resolve, the traits"]
    usage["aap-usage<br/>[Library]<br/>UsageSink and AccountSource"]
    trace["aap-trace<br/>[Library]<br/>Span API and SpanExporter"]
    ctl["aap-controller<br/>[Library]<br/>Reconcilers and loops"]
  end
  subgraph adapters["Adapters"]
    direction TB
    rt["aap-runtime-kubernetes<br/>[Adapter]<br/>RuntimeProvider"]
    cnpg["aap-store-cnpg<br/>[Adapter]<br/>StoreProvisioner, CloudNativePG"]
    sec["aap-store-secret<br/>[Adapter]<br/>StoreProvisioner, a referenced Secret"]
    lead["aap-leader-kubernetes<br/>[Adapter]<br/>LeaderElection, a Lease"]
    wake["aap-activator and aap-activator-kubernetes<br/>[Library and adapter]<br/>Waker, Upstream and CardSource"]
    act["aap-activity-http<br/>[Adapter]<br/>ActivitySource<br/>RevisionActivity"]
    reg["aap-registry<br/>[Adapter]<br/>Serves the agent registry"]
    uotlp["aap-usage-otlp<br/>[Adapter]<br/>UsageSink over OTLP"]
    ubroker["aap-usage-broker and aap-usage-kubernetes<br/>[Adapters]<br/>AccountSource for run pods and agent pods"]
    totlp["aap-trace-otlp<br/>[Adapter]<br/>SpanExporter over OTLP"]
  end
  op["Operator<br/>[Container: Rust, bin/operator]<br/>Composes all of them, serves health, metrics and registry"]
  rt -->|"Meets"| core
  cnpg -->|"Meets"| core
  sec -->|"Meets"| core
  lead -->|"Meets"| core
  act -->|"Meets"| core
  wake -->|"Wakes the agents of"| core
  reg -->|"Reads AgentDirectory of"| core
  uotlp -->|"Meets"| usage
  ubroker -->|"Meets"| usage
  totlp -->|"Meets"| trace
  ctl -->|"Is generic over"| core
  op -->|"Composes"| adapters
  op -->|"Runs"| ctl
```

## The Platform API server

The server composes 9 library crates. The router is generic over `AgentObjects` and `Authenticator`, so the
Kubernetes store and the OIDC check are plugged in only here.

```mermaid
flowchart LR
  accTitle: C4 component view of the Platform API server by crate
  accDescr: The ports, the adapters that meet them, the router and the api binary that composes them. Nine crates in all.
  subgraph lib["Libraries"]
    direction TB
    core["aap-api, aap-ports<br/>[Libraries]<br/>The kinds, AgentObjects, Authenticator, ClientAuthenticator"]
    forms["aap-forms<br/>[Library]<br/>The dashboard's forms to and from the kinds"]
    router["aap-platform-api<br/>[Library: axum]<br/>The router over /v1, one table of routes"]
    trace["aap-trace<br/>[Library]<br/>Span API"]
  end
  subgraph adapters["Adapters"]
    direction TB
    objs["aap-objects-kubernetes<br/>[Adapter]<br/>AgentObjects on the API server"]
    oidc["aap-auth-oidc<br/>[Adapter]<br/>Authenticator, bearer JWT"]
    wl["aap-auth-workload<br/>[Adapter]<br/>ClientAuthenticator, client certificate"]
    totlp["aap-trace-otlp<br/>[Adapter]<br/>SpanExporter over OTLP"]
  end
  api["Platform API<br/>[Container: Rust, bin/api]<br/>One YAML file, composes the router and the adapters"]
  objs -->|"Meets"| core
  oidc -->|"Meets"| core
  wl -->|"Meets"| core
  totlp -->|"Meets"| trace
  router -->|"Is generic over"| core
  router -->|"Uses the forms of"| forms
  api -->|"Composes"| adapters
  api -->|"Runs"| router
```

`aapctl` composes `aap-api`, `aap-domain`, `aap-forms`, `aap-platform-client`, `aap-ports` and `aap-runtime-kubernetes`. It
uses the last one only to render the objects, offline, and ships in no image.
