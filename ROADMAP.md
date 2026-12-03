# Roadmap

This is the roadmap of another-agentic-platform: the Kubernetes operator and the Platform API that run agents as
services, and their charts. It says what is built, what is left, and where you can help. Its items come from the
family's roadmap as it was on 2026-11-28, and each keeps its date.

The other repositories of the family keep their own roadmaps:
[another-agentic-system](https://github.com/vymalo/another-agentic-system/blob/main/ROADMAP.md),
[another-adam-rs](https://github.com/vymalo/another-adam-rs/blob/main/docs/reference/roadmap.md) and
[another-agentic-images](https://github.com/vymalo/another-agentic-images/blob/main/ROADMAP.md).
The milestones M1 to M11 and their epics are in another-agentic-system, which this page calls sys.

## The goal: a kagent-grade minimum

On 2026-11-14 the owner set three goals that run beside the launch milestones. This repository's is the platform at a
"kagent-grade minimum". Its plan is
[§59c](https://github.com/vymalo/another-agentic-platform/blob/75e2429/docs/architecture/10-control-plane-and-crds.md#59c-operator-increments-kagent-grade-minimum),
16 increments. *Checked 2026-11-21:* 13 of 16 are merged to `main`, 81 %. The share is a count, not a measure of
effort. All of it is proven on tests and mocks, none on a live model or a real cluster.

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
the proof on a node with gVisor is left. Wait for adam: approvals per tool (K12). On hold with no cluster: the first
real agent (K13).

Client-agnostic APIs, a second goal shared with sys, are about 25% (an estimate of 2026-11-21). The Platform API's part
is about 80%: a generated OpenAPI document and the `aapctl` client.

## What is missing, incomplete and long

*Read on 2026-11-28 from `main`.* The sources were
§59c,
[§60a](https://github.com/vymalo/another-agentic-platform/blob/75e2429/docs/architecture/10-control-plane-and-crds.md#60a-admin-dashboard-v0)
and the [status log](https://github.com/vymalo/another-agentic-platform/blob/75e2429/.agents/docs/status.md). Open
issues that day: 7. A row says what proves it, or what has never run.

**Built and proven.** 13 of the 16 increments of §59c, each on a fake API server, a bare kube-apiserver or kind in
CI. They are the operator, the Platform API, `aapctl`, tool discovery, several namespaces and two replicas with a leader. Also
traces, metrics, the tool catalogue and a bring-your-own A2A image. The status log has the evidence per slice.

| Missing: not started | What it is | Card |
|---|---|---|
| `requireApproval` per tool | Waits for an adam-rs decision on approvals and the system's (K12) | [sys#344](https://github.com/vymalo/another-agentic-system/issues/344) |
| The first real agent on a real cluster, and the dashboard on it | On hold: there is no cluster to prove it on (K13, D14) | [sys#344](https://github.com/vymalo/another-agentic-system/issues/344) |
| The agents' own pods under gVisor | Planned after run pods (K14c, K14d) | [plat#54](https://github.com/vymalo/another-agentic-platform/issues/54) |
| A revocation list for workload certificates | The workload-certificate decision asks for one; it is not built | ANR-1011 |
| The drain controller of release channels | The CRD shape is in an open pull request; the controller that computes `status.revisions` is not started | [plat#198](https://github.com/vymalo/another-agentic-platform/pull/198), ANR-965 |
| The activator's binary, image, chart and Kubernetes adapters | The library exists; nothing wakes a real agent. Nothing writes the wake annotation | ANR-1068 |
| Typed fields the adam-rs chart has and the CRDs do not | Worker settings, MCP `when` and `files`, a repository's own image, A2A push and signed cards, `ADAM_REFERENCES_FILE` | [plat#72](https://github.com/vymalo/another-agentic-platform/issues/72) to [#76](https://github.com/vymalo/another-agentic-platform/issues/76) |

| Incomplete: started, or built but unproven | What proves it, or what has never run | Card |
|---|---|---|
| The whole operator | Proven on kind, never on a real cluster; a real Keycloak, a browser sign-in with a real browser, a Prometheus scrape and TLS to a collector behind a private CA have not run | [sys#344](https://github.com/vymalo/another-agentic-system/issues/344) |
| gVisor for run pods | Rendering and admission refusals proven. A start under `runsc` ran only on a container node (a local k3d, and a hosted runner), where memory and CPU limits were not enforced; a real node is unproven (K14b, closed as the admission half) | [plat#54](https://github.com/vymalo/another-agentic-platform/issues/54) |
| Sleep and wake | The operator stores sleep and wakes by annotation or schedule; it puts an adam agent to sleep only once a coder image has the activity listener, and no real cluster has run it | ANR-1030b, ANR-1067, ANR-1200 |
| The workload-certificate listener | 26 socket tests; no kind end-to-end and no real PKI | ANR-1011 |
| Pod-minute metering | Built behind a flag, off by default; tested on a test logs collector, not a real one | ANR-673, ANR-1103 |
| Run pods' egress proxy and git sandbox | Need a coder image that has `adam-egress` and `adam-git-sandbox`; the operator's default agent image lacks them: documented, not refused | no card yet |
| The coder pin and the default agent image | The operator's default agent image is of 2026-10-05 | no card yet |
| CloudNativePG | The store job runs a preview release, `1.31.0-rc1`, until a GA 1.31 | ANR-1081 |
| Reading a deployed platform from sys | The registry is read in plat's kind CI by an older sys pin; no deployed platform | [sys#344](https://github.com/vymalo/another-agentic-system/issues/344) |

| Needs more time | Why it is big | Card |
|---|---|---|
| A real cluster for K13, K14 and the chain | An unknown: a cluster with gVisor on real nodes and a real issuer; the owner's | [plat#54](https://github.com/vymalo/another-agentic-platform/issues/54) |
| Release channels and rolling upgrades | Four slices (R1 to R4) over the CRDs, the controller and runs in flight | ANR-965 |
| Scale to zero end to end | Needs the activator, the coder's listener (adam), a writer of the wake annotation and a real cluster | ANR-1068, ANR-1200 |
| The dashboard's remaining slices | Design only apart from those built; depends on a real issuer (D14) | §60a |

**Releases.** v0.2.0 was released on 2026-11-27. Since then, v0.3.0 to v0.6.0 were tagged, the last on 2026-12-01
(read from the tags on 2026-12-03).

## Where this repository's work sits in the releases

*Agreed with the owner on 2026-11-19.* The family ships in steps: layer 2 (chat in production), then R2 (agents
on the person's computer). R3 follows: agents in the cloud, safe for many people. This repository's musts are all in R3:

- **The first real agent on a real cluster (K13)**, and the operator's default agent image moved to a current coder
  (today's is of 2026-10-05). Done when the coder answers through the Platform API on a real cluster.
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
| Rolling upgrades with versions (M11). The orchestrator reads release channels. Missing: an agent that serves them (the platform's v0 has none), and a run kept on the version that started it | Partial, with adam | tracked by [sys#407](https://github.com/vymalo/another-agentic-system/issues/407) |
| Several regions (M11) | Missing, with sys | tracked by [sys#407](https://github.com/vymalo/another-agentic-system/issues/407) |

## Next

1. Release channels R1 ([plat#198](https://github.com/vymalo/another-agentic-platform/pull/198)). It merged after this
   page's reading date, as commit `f8638a9`.
2. Get a real cluster, and prove on it: the chain, gVisor on a real node
   ([plat#54](https://github.com/vymalo/another-agentic-platform/issues/54)).
3. Then scale to zero end to end (ANR-1068, ANR-1200) and release channels R2 to R4.

## Good first issues

| Issue | Size | What it takes |
|---|---|---|
| [Move GitHub Actions off Node 20](https://github.com/vymalo/another-agentic-platform/issues/37) | S | Update the `actions/*` majors |

## Decisions waiting on the owner

Anyone may comment on these in the issue or the pull request. The owner decides. Decisions are `AD-NNN` entries in
[`docs/architecture/11-decisions.md`](https://github.com/vymalo/another-agentic-platform/blob/75e2429/docs/architecture/11-decisions.md)
as it was on 2026-12-03.

- [plat#54](https://github.com/vymalo/another-agentic-platform/issues/54) (M1): gVisor for run pods: run pods only at
  first, required when set, BuildKit and Podman refused with it until proven (plat P-040).
- §60a, the admin dashboard v0: each slice lists its decisions "for the owner to confirm" in the section.

## How to help

1. **Pick an issue.** Start with a [good first issue](#good-first-issues) or a `help wanted` ticket.
2. **Claim it** by commenting on the issue. If you stop, say so, so someone else can take it.
3. **Agree the approach first** on the large tickets, the security ones, and any change to a CRD.
4. **Follow the [contributing guide](CONTRIBUTING.md).** AI-assisted work is welcome and is declared in the pull request.
5. **Report a security problem privately,** never in a public issue: [SECURITY.md](SECURITY.md).

## Keeping this current

Change `ROADMAP.md` when an increment, a release step or the order changes. A pull request that finishes a row
updates this file in the same pull request.
