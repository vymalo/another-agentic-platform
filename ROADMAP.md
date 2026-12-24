# Roadmap

This is the roadmap of another-agentic-platform: the Kubernetes operator and the Platform API that run agents as
services, and their charts. It says what is built, what is left, and where you can help. Its items come from the
family's roadmap as it was on 2026-11-28, and each keeps its date.

The other repositories of the family keep their own roadmaps:
[another-agentic-system](https://github.com/vymalo/another-agentic-system/blob/main/ROADMAP.md),
[another-adam-rs](https://github.com/vymalo/another-adam-rs/blob/main/ROADMAP.md) and
[another-agentic-images](https://github.com/vymalo/another-agentic-images/blob/main/ROADMAP.md).
The milestones M1 to M11 and their epics are in another-agentic-system, which this page calls sys.

## The goal: a kagent-grade minimum

On 2026-11-14 the owner set three goals that run beside the launch milestones. This repository's is the platform at a
"kagent-grade minimum". Its plan is
[§59c](https://github.com/vymalo/another-agentic-platform/blob/75e2429/docs/architecture/10-control-plane-and-crds.md#59c-operator-increments-kagent-grade-minimum),
16 increments. *Checked 2026-12-24:* 13 of 16 are merged to `main`, 81 %, as on 2026-11-21. None of the merged pull requests
from #297 to #428 (2026-12-06 to 2026-12-23) is a K-increment. The share is a count, not effort. All of it is proven on tests and mocks, none on a live model or a real cluster.

**Merged:**

- the plan (K0), the CRDs read what adam-rs's former operator accepted (K1), status on shared objects (K2);
- metrics (K4), an OpenAPI document and an agent's events (K8), `aapctl validate` and `render` (K9);
- K9b, `aapctl` over the API, with a pasted token and with its browser sign-in;
- traces of the operator and the Platform API (K5);
- tool discovery, an MCP server's reachability and tools in a `ToolProvider`'s status (K3);
- several namespaces, one `Role` in each (K6);
- two replicas with a leader, proven in kind by killing it (K7);
- a bring-your-own A2A image as a second harness (K11);
- the tool catalogue, its Kubernetes, Prometheus and GitHub servers and its kind end-to-end (K10,
  [plat#70](https://github.com/vymalo/another-agentic-platform/pull/70)).

**Left.** In progress ([sys#344](https://github.com/vymalo/another-agentic-system/issues/344), the owner's decisions
AD-052 to AD-056): run pods and agents under gVisor (K14). The chart, the operator and the admission policy are merged;
the proof on a node with gVisor is left. Approvals per tool (K12) are built and wait for an agent image that reads
them. On hold with no cluster: the first
real agent (K13).

Client-agnostic APIs, a second goal shared with sys, are about 25% (an estimate of 2026-11-21). The Platform API's part
is about 80%: a generated OpenAPI document and the `aapctl` client.

## What is missing, incomplete and long

*Read on 2026-12-24 from `main` (`2d8ec05`).* The sources were
§59c,
[§60a](https://github.com/vymalo/another-agentic-platform/blob/75e2429/docs/architecture/10-control-plane-and-crds.md#60a-admin-dashboard-v0)
and the [status log](https://github.com/vymalo/another-agentic-platform/blob/75e2429/.agents/docs/status.md), as
they were at `75e2429`. The revamp of 2026-12-03 moved them out of `main`. The log, issues and tags of `main` are
the other sources.
Open issues that day: 1, [plat#54](https://github.com/vymalo/another-agentic-platform/issues/54). A row says what
proves it, or what has never run.

**Built and proven.** 13 of the 16 increments of §59c, each on a fake API server, a bare kube-apiserver or kind in
CI. They are the operator, the Platform API, `aapctl`, tool discovery, several namespaces and two replicas with a leader. Also
traces, metrics, the tool catalogue and a bring-your-own A2A image. The status log has the evidence per slice. Since 2026-12-05 the CRDs also carry the typed fields the adam-rs chart
has. They are worker settings, device sign-in, A2A push and the signed card
([plat#72](https://github.com/vymalo/another-agentic-platform/issues/72),
[#75](https://github.com/vymalo/another-agentic-platform/issues/75), closed by
[#285](https://github.com/vymalo/another-agentic-platform/pull/285)). They also carry MCP `when` and `files`,
repository image prefixes and `ADAM_REFERENCES_FILE`
([#73](https://github.com/vymalo/another-agentic-platform/issues/73),
[#74](https://github.com/vymalo/another-agentic-platform/issues/74),
[#76](https://github.com/vymalo/another-agentic-platform/issues/76), closed by
[#284](https://github.com/vymalo/another-agentic-platform/pull/284)). Each building
block has its own page in [section 5](docs/architecture/05-building-block-view.md). Since 2026-12-14 every TLS stack uses aws-lc-rs with the hybrid key exchange X25519MLKEM768 and `deny.toml` bans `ring`, proven by `bin/api/tests/pq_tls.rs` ([#339](https://github.com/vymalo/another-agentic-platform/pull/339)). The Platform API verifies DPoP proofs when `auth.dpop` is set ([#408](https://github.com/vymalo/another-agentic-platform/pull/408)). It refuses a token with a `cnf` claim that comes as a bearer ([#343](https://github.com/vymalo/another-agentic-platform/pull/343)). Both are proven by its tests. `chain-e2e` runs weekly with an alert. reqwest is 0.13 ([#348](https://github.com/vymalo/another-agentic-platform/pull/348)).
An agent can ask for its own database and role on one shared PostgreSQL cluster (`spec.store.postgres.shared`, [#350](https://github.com/vymalo/another-agentic-platform/pull/350)). Proof: the store's 14 flow cases, the CRD rule test and `shared-postgres-e2e` on kind. No production cluster has run it.

**Added 2026-12-18 to 2026-12-23**, proven on fake API servers or kind, never on a real cluster:

- Six kinds, for ten in all: `ToolUniverse`, `SecurityProfile`, `AgentEnvironment`, `AccessPolicy`, `AgentRoute` and
  `AgentRevision` (AD-088 to AD-091; [custom resources](docs/reference/crds.md)). The `shared-kinds-e2e` job runs them
  and a route on kind ([#403](https://github.com/vymalo/another-agentic-platform/pull/403)).
- A release channel can pin an `AgentRevision`, which is a rollback
  ([how](docs/guides/operate/roll-back-by-moving-a-channel.md), [#388](https://github.com/vymalo/another-agentic-platform/pull/388)).
- The operator can make an agent's database on a CloudNativePG cluster that someone else runs
  (AD-092, [#374](https://github.com/vymalo/another-agentic-platform/pull/374)).
- A person can make a GitHub App for a cloud agent from a manifest, tested against a mock GitHub
  ([#361](https://github.com/vymalo/another-agentic-platform/pull/361)).
- Suspend stops an agent even when its settings are refused ([#422](https://github.com/vymalo/another-agentic-platform/pull/422)).
- An A2A image that asks for audience tokens is refused ([#421](https://github.com/vymalo/another-agentic-platform/pull/421)).

| Missing: not started | What it is | Card |
|---|---|---|
| `requireApproval` per tool | Built: a list on an MCP server, a `ToolProvider` and a `ToolUniverse`, written to `APPROVAL_TOOLS`. Left: an agent image that reads it, and a run on a real cluster (K12) | [sys#344](https://github.com/vymalo/another-agentic-system/issues/344) |
| The first real agent on a real cluster, and the dashboard on it | On hold: there is no cluster to prove it on (K13, D14) | [sys#344](https://github.com/vymalo/another-agentic-system/issues/344) |
| A proof of the agents' own pods under gVisor (K14d) | The setting `agent.runtimeClassName` is built, empty by default. No agent's pod has run under gVisor | [plat#54](https://github.com/vymalo/another-agentic-platform/issues/54) |
| The drain controller of release channels | Built: the pure resolver (R2, R3a, `aap_domain::resolve_release`), one workload per live revision (R3b), `status.revisions` (R4a) and `status.channels` (R5b), the routing step (R5a), and the retirement of a `Draining` revision only on a positive "drained" from the `RevisionActivity` port (R4b, `HttpRevisionActivity` over adam-rs#962, switch `drain.enabled`, off by default). The activator also echoes `{requested, revision}` and serves the card's params ([#346](https://github.com/vymalo/another-agentic-platform/pull/346)); the contract `release-channels/v1` was accepted on 2026-12-15 ([#347](https://github.com/vymalo/another-agentic-platform/pull/347)). Every adam store answers `openRuns` since ANR-1575. Left: a real cluster, to see a revision retire | ANR-965 |
| The activator against a real cluster | Built (AD-087): the library, the Kubernetes adapters, the operator's `activator` command and the chart's templates. Never run against a real cluster or a real agent | ANR-1068 |

| Incomplete: started, or built but unproven | What proves it, or what has never run | Card |
|---|---|---|
| The whole operator | Proven on kind, never on a real cluster; a real Keycloak, a browser sign-in with a real browser, a Prometheus scrape and TLS to a collector behind a private CA have not run | [sys#344](https://github.com/vymalo/another-agentic-system/issues/344) |
| gVisor for run pods | Rendering and admission refusals proven. A start under `runsc` ran only on a container node (a local k3d, and a hosted runner), where memory and CPU limits were not enforced; a real node is unproven, and k3d is not one (K14b, closed as the admission half). The limits canary `deploy/operator/tests/limits-canary.sh` ([#342](https://github.com/vymalo/another-agentic-platform/pull/342)) and its pass line exist; the run on a real node has not happened | [plat#54](https://github.com/vymalo/another-agentic-platform/issues/54) |
| Sleep and wake | The operator stores sleep and wakes by annotation or schedule; it puts an adam agent to sleep only when the coder image has the activity listener. The `sleep-e2e` job runs it on kind; no real cluster has | ANR-1030b, ANR-1067, ANR-1200 |
| The workload-certificate listener and its revocation list | 26 socket tests; the revocation list is built (ANR-1373: `crates/auth-workload/src/crl.rs`, the fetch loop in `bin/api/src/crl.rs`, the chart's `api.workload.crlUrl` and `crlMaxAgeSecs`) and proven by the store's tests (`crates/auth-workload/tests/crl.rs`), the socket tests in `bin/api/src/mtls.rs` that revoke a leaf and an intermediate and let a list go stale, and the chart's render checks. No kind end-to-end; never run against a real OpenBao CRL endpoint or a real PKI | ANR-1011, ANR-1373 |
| The CPU guard of run pods (S6) | Built behind `runPods.cpuGuard`, off by default ([#349](https://github.com/vymalo/another-agentic-platform/pull/349)): 60 render checks and a golden. The parity case `coder-run-pods-cpuguard` and its golden (`crates/domain/tests/golden/coder-run-pods-cpuguard.json`) have the guard on. Needs metrics-server, which the chart does not ship; the `cpuguard-e2e` job (`.github/workflows/operator-image.yml`) runs the canary (S7) on a kind cluster with metrics-server, and `cpuguard-coder-e2e` (Q213) shows the real coder flagging a burning run pod. No run on a real cluster | [#295](https://github.com/vymalo/another-agentic-platform/issues/295) |
| Pod-minute metering | Built behind a flag, off by default; tested on a test logs collector, not a real one | ANR-673, ANR-1103 |
| Run pods' egress proxy and git sandbox | Need a coder image that has `adam-egress` and `adam-git-sandbox`; the operator's default agent image (`0.41.0`) has both (checked 2026-12-22 in the published image's config); an image pinned by hand may lack them: documented, not refused | no card yet |
| The coder pin and the default agent image | The operator's default agent image is `0.41.0` of the coder, the adam-rs release `v0.41.0` (`deploy/operator/values.yaml`); it moves by hand. PLAT-3 (owner's decision of 2026-12-12) moved the operator to the adam-rs coder contract: one binary, `adam-agent` with `ADAM_PROFILE=coder`. Done ([#351](https://github.com/vymalo/another-agentic-platform/pull/351)) | PLAT-3 |
| CloudNativePG | The store job runs a preview release, `1.31.0-rc2` (moved from `rc1` on 2026-12-10, owner's approval), until a GA 1.31. *Verified 2026-12-10*: nothing in its release notes touches what the store uses. *Verified 2026-12-08*, CloudNativePG's supported-releases page: 1.31.x is a preview, due about Dec 2026 | ANR-1081 |
| Reading a deployed platform from sys | The registry is read in plat's kind CI by an older sys pin; no deployed platform | [sys#344](https://github.com/vymalo/another-agentic-system/issues/344) |

| Needs more time | Why it is big | Card |
|---|---|---|
| A real cluster for K13, K14 and the chain | An unknown: a cluster with gVisor on real nodes and a real issuer; the owner's | [plat#54](https://github.com/vymalo/another-agentic-platform/issues/54) |
| Release channels and rolling upgrades | R1 to R5 are built (see the drain row above), and every store answers `openRuns` (ANR-1575, in the adam-rs release `0.41.0` the operator runs), so the work left is a real cluster for runs in flight | ANR-965 |
| Scale to zero end to end | The activator and the wake annotation's writer are built (AD-087). Still needs the coder's listener (adam) and a real cluster | ANR-1068, ANR-1200 |
| The dashboard on a real issuer (D14) | Its pages are built in the web app of sys, whose CI runs them against the published Platform API in kind ([sys#1299](https://github.com/vymalo/another-agentic-system/pull/1299)). A real issuer is left | §60a |

**Releases.** v0.2.0 was released on 2026-11-27, and the latest, v0.21.1, on 2026-12-24 (read from the releases that day). Three tags have no command-line archives, because their release run failed: v0.15.0, v0.16.0 and v0.17.2. On v0.21.1 the archives are published. Its Homebrew test on macOS was cancelled, so the tap update was not proposed. No release pull request is open.

## Where this repository's work sits in the releases

*Agreed with the owner on 2026-11-19.* The family ships in steps: layer 2 (chat in production), then R2 (agents
on the person's computer). R3 follows: agents in the cloud, safe for many people. This repository's musts are all in R3:

- **The first real agent on a real cluster (K13)**, and the operator's default agent image moved to a current coder
  (today's is `0.41.0`, of 2026-12-22). Done when the coder answers through the Platform API on a real cluster.
- **gVisor (K14b to K14d)**, part of M1: run pods start under gVisor where the cluster offers a sandboxed runtime.
  A run pod outside it is refused ([plat#54](https://github.com/vymalo/another-agentic-platform/issues/54)).
- **A repository's own environment is a run pod of its image, and Podman is gone** (with adam;
  [sys#368](https://github.com/vymalo/another-agentic-system/issues/368),
  [#370](https://github.com/vymalo/another-agentic-system/issues/370),
  [#371](https://github.com/vymalo/another-agentic-system/issues/371)).

The rest of the kagent-grade minimum ([sys#344](https://github.com/vymalo/another-agentic-system/issues/344)) has no
release gate: it was started, so it keeps going and merges as it is built. M1's ticket
[D15: run pods through the operator](https://github.com/vymalo/another-agentic-platform/issues/36) was closed by
2026-11-21.

## Gaps from Rivet's feature list

The owner had [Rivet](https://rivet.dev), a durable-actor platform, evaluated and asked for its feature list to be
used as milestones (2026-11-20). *Source: Rivet's docs, read 2026-11-20.* None is on a release's list yet. The gaps
this repository holds:

| Gap | Status | Ticket |
|---|---|---|
| Sleep when idle (M7). A parked run holds no process, and any worker resumes it from the store. The workload does not scale to zero: the operator has only `spec.suspend` (AD-023), and the lease-based design ([§21](https://github.com/vymalo/another-agentic-platform/blob/75e2429/docs/architecture/05-runtime.md), AD-010) is not built | Partial, with adam | tracked by [sys#403](https://github.com/vymalo/another-agentic-system/issues/403) |
| A sandbox per agent (M10). Run pods that see one run, the egress proxy and the git sandbox are built (plat D15a to D15d). gVisor's runtime class in the operator's chart, the operator and the admission policy are merged (K14a, [plat#64](https://github.com/vymalo/another-agentic-platform/pull/64)). Left: the proof on a node with gVisor (K14b to K14d) | Partial | [plat#54](https://github.com/vymalo/another-agentic-platform/issues/54), [sys#344](https://github.com/vymalo/another-agentic-system/issues/344) |
| Rolling upgrades with versions (M11). The orchestrator reads release channels, and the platform's activator routes and echoes them (#346). Runs in flight keep their revision until it is drained (R4b), off by default and unproven on a real cluster | Partial, with adam | tracked by [sys#407](https://github.com/vymalo/another-agentic-system/issues/407) |
| Several regions (M11) | Missing, with sys | tracked by [sys#407](https://github.com/vymalo/another-agentic-system/issues/407) |

## Next

1. Release channels: a real cluster, to see a drained revision retire.
2. Get a real cluster, and prove on it: the chain, gVisor on a real node
   ([plat#54](https://github.com/vymalo/another-agentic-platform/issues/54)).
3. Then scale to zero end to end (ANR-1068, ANR-1200).

## Good first issues

No good first issue is open in this repository today.

## Decisions waiting on the owner

Anyone may comment on these in the issue or the pull request. The owner decides. Decisions are `AD-NNN` entries. Their titles are listed in
[`docs/architecture/09-architecture-decisions.md`](docs/architecture/09-architecture-decisions.md).

- [plat#54](https://github.com/vymalo/another-agentic-platform/issues/54) (M1): gVisor for run pods: run pods only at
  first, required when set, BuildKit and Podman refused with it until proven (plat P-040). Decided 2026-12-14: canary first.

Both amendments to AD-024 are accepted: the shared PostgreSQL store (2026-12-19) and `cnpgRef` (AD-092, 2026-12-23).

## How to help

1. **Pick an issue.** Start with a [good first issue](#good-first-issues) or a `help wanted` ticket.
2. **Claim it** by commenting on the issue. If you stop, say so, so someone else can take it.
3. **Agree the approach first** on the large tickets, the security ones, and any change to a CRD.
4. **Follow the [contributing guide](CONTRIBUTING.md).** AI-assisted work is welcome and is declared in the pull request.
5. **Report a security problem privately,** never in a public issue: [SECURITY.md](SECURITY.md).

## Keeping this current

Change `ROADMAP.md` when an increment, a release step or the order changes. A pull request that finishes a row
updates this file in the same pull request.
