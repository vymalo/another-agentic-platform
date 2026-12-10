# 5a. Types, ports and pure logic

The base of every binary: the custom resource types, the traits that every implementation meets, and the pure code that
judges an object. Nothing here talks to a cluster. Back to [the building block view](05-building-block-view.md).

An implementation is swapped at build time by another crate that meets the same trait and the same testkit. No trait
signature names a Kubernetes type or a driver type. The adapters of these ports are in
[5b](05b-kubernetes-adapters.md), [5c](05c-platform-api-and-clients.md), [5d](05d-controller-and-registry.md) and
[5f](05f-usage-and-traces.md).

| Path | What |
|---|---|
| [`crates/api`](../../crates/api/README.md) | `aap-api`: the `AgentService`, `AgentConfig`, `ModelEndpoint` and `ToolProvider` types, their CEL rules, `crds()`, and the dashboard's permissions as constants |
| [`crates/ports`](../../crates/ports/README.md) | `aap-ports`: the traits `RuntimeProvider`, `StoreProvisioner` and `AgentDirectory`, and for the Platform API `AgentObjects` and `Authenticator`, their neutral types (`RuntimeSpec`, `EnvValue`, `SecretRef`, `RuntimeStatus`, …), and with the feature `testkit` the conformance macros and `Memory` implementations |
| [`crates/forms`](../../crates/forms/README.md) | `aap-forms`: the dashboard's agent (coder or folder agent), model endpoint and tool server forms to and from the custom resources, with the deployment's defaults; a secret is a reference and no type holds a value; validation with a form field on every error; YAML only for an object a form cannot say; the YAML export |
| [`crates/domain`](../../crates/domain/README.md) | `aap-domain`: pure `validate` and `resolve` into a `RuntimeSpec` with a sha256 digest, and `resolve_release`, which turns a service's release channels into named revisions, each with the workload it runs as (R2 and R3a, AD-059; the controller applies each revision's workload, R3b); **the env contract of `adam-coder` and `adam-agent` lives only here**, held equal to the adam-rs chart by [parity goldens](../../crates/domain/tests/golden/README.md) |
