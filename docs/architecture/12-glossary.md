# 12. Glossary

## Glossary

| Term | What it is | Where |
|---|---|---|
| `AgentService` | The service a caller addresses: interfaces, store, access, registry entry | §59a, AD-022 |
| `AgentConfig` | What runs: harness, model, tools, environment, coder tunables | §59a, AD-022 |
| `ModelEndpoint` | One model gateway, by Secret reference, with its aliases and reasoning levels | §60a, AD-029 |
| `ToolProvider` | One MCP server, by Secret reference, with the tools an agent may use | §60a, AD-024 |
| Harness | `adam-rs` or `a2a`: what serves the agent | §59a, AD-054 |
| Registry | The `agent-registry/v1` linkset the operator serves | §12b, AD-021 |
| Run pod | A pod a coder runs one run's commands in, under a quota and an admission policy | §60a, AD-061 |
| Egress proxy | The one way out of a run pod, with the deployment's allow-list | §60a, D15c |
| Git sandbox | The sidecar that runs the coder's `git` with no secret in reach | §60a, D15d |
| Platform API | The dashboard's server over the four kinds | §60a, AD-032 |
| `aapctl` | The command line of the Platform API | §60b |
| Permission | A `platform:*` string the API checks, never a role name | §60a, AD-032 |
| Workload certificate | A service's client certificate, mapped to a permission set | AD-065, AD-068 |
