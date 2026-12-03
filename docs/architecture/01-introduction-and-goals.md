# 1. Introduction and goals

another-agentic-platform runs durable, versioned, independently addressable AI agent services on disposable compute,
on Kubernetes.

An agent is a stable logical service — not a Pod, a model, a workspace or a
process. It has a stable identity, immutable revisions selected through
release channels, explicitly enabled protocol surfaces (A2A, MCP, Responses),
reusable tools and environments, and compute that exists only while a lease
needs it.

```mermaid
flowchart TB
    Config[AgentConfig] -->|publish| Revision[AgentRevision]
    Service[AgentService] -->|production / staging| Revision
    Run[AgentRun] --> Service
    Run --> Revision
    Run --> Lease[AgentLease]
    Lease --> Runtime[RuntimeProvider]
    Runtime --> Agent[Agent Runtime]
    Workflow[WorkflowProvider] --> Run
```

## Goals

The primary goals of `another-agentic-platform` are:

1. Define agents declaratively.
2. Expose every agent as an independently addressable service.
3. Support multiple agent protocols without coupling the platform to one framework.
4. Allow agents to communicate with other agents.
5. Support durable, long-running workflows.
6. Support scale-to-zero.
7. Make agent execution reproducible using immutable revisions.
8. Allow reuse of environments, tools, security policies, and project state.
9. Support multi-tenancy from the beginning.
10. Provide strong observability across the complete execution chain.
11. Allow beginner administrators to operate the platform entirely through a UI.
12. Preserve the ability to change runtime implementations later.
13. Avoid coupling the platform architecture to OpenCode, Coder, one LLM vendor, one gateway implementation, or one orchestration framework.
14. Support fleets of specialized agents, including agents powered by relatively small models.
15. Treat security, identity, credentials, and isolation as first-class architecture concerns.

---

## Non-goals

`another-agentic-platform` is not intended to:

- replace Kubernetes;
- become an LLM provider;
- implement its own coding model;
- implement a new agent protocol when existing protocols are sufficient;
- expose model chain-of-thought;
- require every agent to be a coding agent;
- require every agent to use OpenCode;
- require every agent to use ACP;
- require persistent storage;
- require Coder;
- require a particular Gateway API implementation;
- require a service mesh;
- require a particular LLM/AI gateway (EAIG / Agent Router, AISIX, … are interchangeable OpenAI-compatible endpoints);
- make `/v1/chat/completions` compatibility a platform requirement.

In particular:

> `/v1/chat/completions` is intentionally not supported.

If an agent exposes an OpenAI-compatible interface, it exposes the **Responses API** surface selected by the platform.
