# 9. Architecture decisions

The platform records each decision as an `AD-NNN` entry. The decisions, the proposals (`P-NNN`) and the open questions
are kept in the private context repository, in `adr/another-agentic-platform/`, with the long form of the
architecture. This page is the public index of their titles.

87 decisions, read from the decisions file at commit `cb0a61f` on 2026-12-03, with AD-086 added on 2026-12-07 and AD-087 on 2026-12-09. The private context repository also holds 42 proposals and the open
questions.

| Decision | Title |
| --- | --- |
| AD-001 | Stable service identity |
| AD-002 | Config/revision split |
| AD-003 | Production is explicit |
| AD-004 | Responses is optional |
| AD-005 | No Chat Completions shim |
| AD-006 | Per-agent APIs |
| AD-007 | API discovery |
| AD-008 | ToolUniverse is reusable |
| AD-009 | Workflows and infrastructure are separate |
| AD-010 | Scale-to-zero uses leases |
| AD-011 | Persistent storage is optional |
| AD-012 | Volumes are explicit lists |
| AD-013 | Shared project state is allowed |
| AD-014 | Multi-tenancy exists from day one |
| AD-015 | Observability is mandatory |
| AD-016 | Runs and leases are application records |
| AD-017 | Workflow engine behind a provider boundary |
| AD-018 | Gateways are replaceable OpenAI-compatible endpoints |
| AD-019 | Release channels are projected onto A2A |
| AD-020 | Swappable implementations, selected at build time |
| AD-021 | The fleet's agents are listed as a linkset of agent cards |
| AD-022 | The harness is adam-rs |
| AD-023 | The first operator runs adam-rs agents from AgentService + AgentConfig |
| AD-024 | Secrets are references |
| AD-025 | Agents are configured from a dashboard over a Platform API |
| AD-026 | The dashboard is an `/admin` area of the system's chat web |
| AD-027 | The Platform API is its own binary |
| AD-028 | Who may use an agent is on its `AgentService`, and RBAC answers it |
| AD-029 | Shared settings are named objects or operator defaults, never copies |
| AD-030 | Secrets are picked, never written, in dashboard v0 |
| AD-031 | One owner per object, and the dashboard takes over `coder` and `chat` |
| AD-032 | Permissions are Keycloak client roles; roles are composites |
| AD-033 | One coder per GitHub owner, one GitHub App each |
| AD-034 | The operator, not the coder, creates and owns the pods where work runs |
| AD-035 | Everything about a run pool is configurable on the `RunEnvironment` |
| AD-036 | Pods are pooled per environment and a slot is a `RunLease` |
| AD-037 | Never share a pod across owners; within an owner, only with strict file isolation |
| AD-038 | Storage is one shared RWX volume plus a git clone on lease |
| AD-039 | The run pool is behind traits, and per-run pods stay the default |
| AD-040 | An agent's MCP servers are fixed; users add their own, per user |
| AD-041 | Code hosts are connections: GitHub App, GitLab and Bitbucket |
| AD-042 | A credential broker holds the secrets and hands out short-lived scoped grants |
| AD-043 | Run environments may offer containers: `None`, `Build` or `Engine` |
| AD-044 | Every client is a public OAuth client with PKCE (RFC 8252) |
| AD-045 | Run pods may use a replicated RWO volume of their own instead of the shared RWX claim |
| AD-046 | Under a pod volume, files and git cross `pods/exec`; credentials stay in the coder |
| AD-047 | Pods with a container daemon run in a namespace of their own |
| AD-048 | Run pods run in a user namespace of their own by default |
| AD-049 | A package cache is a claim the deployment lists, and never one the operator makes |
| AD-050 | The access tier has a ceiling the deployment sets |
| AD-051 | `VolumeSource::ExistingClaim` is a new variant of a closed enum |
| AD-052 | gVisor: a sandboxed runtime class for run pods and for the agents' own pods |
| AD-053 | The operator may reach listed MCP servers to discover their tools |
| AD-054 | A bring-your-own A2A image is a harness type of its own |
| AD-055 | One operator may watch several namespaces, with one `Role` in each |
| AD-056 | A catalogue of read-only tool servers, each licence accepted by the owner first |
| AD-057 | Two replicas elect a leader through a `Lease`, and only its holder reconciles |
| AD-058 | An agent sleeps when the agent says it is idle, and an activator wakes it |
| AD-059 | A revision is a workload of its own, and an old one stays until its runs end |
| AD-060 | Pod-minutes are taken in by an ingest of our own, once, and carry no rate |
| AD-061 | A run pod's containers all carry memory, CPU and ephemeral-storage limits, and the admission policy requires them |
| AD-062 | The Platform API speaks CBOR as a second media type of the same schemas; JSON stays the default |
| AD-063 | The operator renders a run's signer: a sidecar or the agent itself, a token for the issuer's audience, and no certificate of its own |
| AD-064 | The operator reads one configuration file and no setting is an environment variable |
| AD-065 | The Platform API gains a second authenticator seam for workload certificates, and reads the URI SAN with `x509-parser` |
| AD-066 | A run pod size class has a size weight on a fixed grid, and run pods can be pinned to the node types the deployment admits |
| AD-067 | Helm 4 only and Kubernetes 1.37 minimum, a hard cutover |
| AD-068 | The Platform API serves workloads on a second, mutual-TLS listener that mounts only the owner routes |
| AD-069 | The platform provides OpenTelemetry only: the pod-minute meter is a sink, and the usage ingest is removed |
| AD-070 | Releases: release-please cuts `vX.Y.Z`, the tested `sha-<7>` images are copied by digest, and the charts are published with the release's pins |
| AD-071 | A release also publishes `aapctl`: four signed binaries, and the formula in the tap |
| AD-072 | A read-only owner permission for the staff service, and a second workload identity |
| AD-073 | An agent's pod-minutes are for the account recorded on its `AgentService`, and only the orchestrator may name it |
| AD-074 | The docs for people and the docs for agents live apart |
| AD-075 | Workingness: an agent is asked whether it holds work over `activity/v1`, and unknown is busy |
| AD-076 | The operator and API images are static musl on `distroless/static` |
| AD-077 | Workload identity is OpenBao's, with SPIFFE and SPIRE each optional |
| AD-078 | Metrics are scraped, not exported over OTLP |
| AD-079 | Logs are read by a collector, not exported by the platform |
| AD-080 | The leader's transitions and the run pods' quota are the operator's own gauges, not a component's |
| AD-081 | No `std::sync` primitive anywhere: state is `tokio::sync`, an atomic, or a task's own |
| AD-082 | The agent guide holds pointers only; the layout and the long rules move to reference pages |
| AD-083 | The operator renders `adam.yaml` for each adam agent, and `model.wire` is its first key |
| AD-084 | `model.auth` selects the injector mode, and an injector agent holds no key |
| AD-085 | The Platform API serves a public API catalogue at `/.well-known/api-catalog` |
| AD-086 | Every route with a body takes JSON, CBOR and the compact signed wire; a first-party client never sends JSON and reads CBOR |
| AD-087 | A person's agent sleeps after 10 idle minutes: the activator ships in the operator's binary, the form carries `idleTimeout`, and an agent's own pods carry a size weight |
