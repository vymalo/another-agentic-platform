# 12. Glossary

## Glossary

| Term | What it is | Where |
|---|---|---|
| `AgentService` | The service a caller addresses: interfaces, store, access, registry entry | [§59a](architecture/10-control-plane-and-crds.md#59a-operator-v0-adam-rs-agents), AD-022 |
| `AgentConfig` | What runs: harness, model, tools, environment, coder tunables | [§59a](architecture/10-control-plane-and-crds.md#59a-operator-v0-adam-rs-agents), AD-022 |
| `ModelEndpoint` | One model gateway, by Secret reference, with its aliases and reasoning levels | [§60a](architecture/10-control-plane-and-crds.md#60a-admin-dashboard-v0), AD-029 |
| `ToolProvider` | One MCP server, by Secret reference, with the tools an agent may use | [§60a](architecture/10-control-plane-and-crds.md#60a-admin-dashboard-v0), AD-024 |
| Harness | `adam-rs` or `a2a`: what serves the agent | [§59a](architecture/10-control-plane-and-crds.md#59a-operator-v0-adam-rs-agents), AD-054 |
| Registry | The `agent-registry/v1` linkset the operator serves | [§12b](architecture/03-interfaces.md#12b-agent-registry), AD-021 |
| Run pod | A pod a coder runs one run's commands in, under a quota and an admission policy | [§60a](architecture/10-control-plane-and-crds.md#60a-admin-dashboard-v0), AD-061 |
| Egress proxy | The one way out of a run pod, with the deployment's allow-list | [§60a](architecture/10-control-plane-and-crds.md#60a-admin-dashboard-v0), D15c |
| Git sandbox | The sidecar that runs the coder's `git` with no secret in reach | [§60a](architecture/10-control-plane-and-crds.md#60a-admin-dashboard-v0), D15d |
| Platform API | The dashboard's server over the four kinds | [§60a](architecture/10-control-plane-and-crds.md#60a-admin-dashboard-v0), AD-032 |
| `aapctl` | The command line of the Platform API | [§60b](architecture/10-control-plane-and-crds.md#60b-cli) |
| Permission | A `platform:*` string the API checks, never a role name | [§60a](architecture/10-control-plane-and-crds.md#60a-admin-dashboard-v0), AD-032 |
| Workload certificate | A service's client certificate, mapped to a permission set | [AD-065](architecture/11-decisions.md#ad-065--the-platform-api-gains-a-second-authenticator-seam-for-workload-certificates-and-reads-the-uri-san-with-x509-parser), AD-068 |
