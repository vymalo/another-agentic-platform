//! The kind end-to-end of leader election (K7b): TWO replicas of the operator, installed from its chart with `replicas: 2`, campaign for
//! one `coordination.k8s.io/v1` Lease in the watched namespace. Only its holder reconciles; the other keeps its caches, is Ready, and
//! serves the registry. A new agent made while the holder is dead is NOT reconciled by the survivor and waits for the takeover. A killed
//! holder is replaced only after the lease expires and not before; a stopped one releases the lease at once.
//!
//! What it does NOT prove:
//!
//! - that two writers never overlap. The Lease is the mechanism, and the crate's conformance suite and its cluster suite in operator-e2e
//!   hold that. This test holds the timing: no takeover inside the lease, and a release at once.
//! - the operator's per-pass leadership decision, which is not logged. The test infers it from the Lease and from a write that only a
//!   holder makes. A follower whose controllers were dead would look the same.
//! - who wins the takeover: a race between the survivor and the Deployment's replacement, both followers until the lease expires.
//! - a network partition between the replicas and the API server (a killed pod is not one), or the budget under a real node drain.
//! - a real agent (every pod is the stand-in: it answers /healthz and a card and reads nothing), a model, a task, a store, the Platform
//!   API, run pods, traces, CloudNativePG, or more than two replicas.
//!
//! It needs kubectl, helm and docker (the last to SIGKILL the holder's process through the kind node's crictl), and a kind cluster that
//! has the operator image (`OPERATOR_IMAGE_*`, by default `operator:smoke`) and the stand-in (`AGENT_IMAGE`, by default `aap-stub:ci`,
//! bin/operator/tests/stub).

use std::time::Instant;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

use super::{POLL, checked, ready_timeout};
use super::{RELEASE, Run, find, items, ok, random, secs, setting, step, throwaway_cluster, until};
use crate::util::Cmd;

/// The release's namespace, the watched one, and where the Lease lives; leader.values.yaml names it.
const NAMESPACE: &str = "aap-e2e-leader";
/// The A2A bearer and the model's key of the agents.
const AGENT_SECRET: &str = "leader-secrets";
/// The ledger's URI: nothing opens it.
const LEDGER_SECRET: &str = "leader-db-app";

pub fn run() -> Result<()> {
    step("1. a throwaway cluster, the tools, and the namespace this test works in");
    let context = throwaway_cluster(&["kubectl", "helm", "docker"])?;
    ok(format!(
        "kubectl's context is {context}; the release and the two replicas live in {NAMESPACE}, which is also the watched namespace"
    ));
    let mut run = Run::new("leader-e2e", NAMESPACE)?;
    let model_key = run.hide(format!("e2e-model-key-{}", random(16)?));
    let bearer = run.hide(random(24)?);
    let ledger = run.hide(format!(
        "postgres://e2e:{}@postgres.invalid:5432/e2e",
        random(8)?
    ));
    run.go(|| {
        prepare(&run, &model_key, &bearer, &ledger)?;
        install(&run)?;
        rights(&run)?;
        both_serve(&run)?;
        killed(&run)?;
        stopped(&run)?;
        nothing_leaked(&run)
    })?;
    println!("\nLeader-election end-to-end passed");
    Ok(())
}

fn prepare(run: &Run, model_key: &str, bearer: &str, ledger: &str) -> Result<()> {
    step("2. the namespace, with this test's label");
    run.ensure_namespace(NAMESPACE)?;
    ok(format!(
        "{NAMESPACE} exists and is this test's; a namespace of that name without the label is refused"
    ));

    step("3. the CRDs, server-side");
    run.crds(&[
        "agentconfigs",
        "agentservices",
        "modelendpoints",
        "toolproviders",
    ])?;
    ok("the CRDs of the platform the run uses are installed and Established");

    step(
        "4. the registry's token, the agent's Secrets, and the curl pod the registry's policy admits",
    );
    run.secret("e2e-registry-token", &[("token", &run.registry_token)])?;
    run.secret(
        AGENT_SECRET,
        &[("A2A_BEARER_TOKENS", bearer), ("MODEL_API_KEY", model_key)],
    )?;
    run.secret(LEDGER_SECRET, &[("uri", ledger)])?;
    run.start_reader()?;
    ok(format!(
        "the Secrets hold this run's values, and the curl pod {} is Ready",
        run.reader
    ));
    Ok(())
}

/// The Lease, read once: "nobody holds it" and "it could not be read" are not the same.
struct Lease {
    holder: String,
    transitions: i64,
    /// The mark of the last renewal by whoever holds it. A killed holder stops moving it.
    renewed: String,
    seconds: i64,
}

impl Lease {
    fn read(run: &Run) -> Result<Self> {
        let lease = run.read(&format!("lease/{RELEASE}"))?;
        let spec = &lease["spec"];
        let text = |key: &str| spec[key].as_str().unwrap_or_default().to_string();
        Ok(Self {
            holder: text("holderIdentity"),
            transitions: spec["leaseTransitions"].as_i64().unwrap_or(0),
            renewed: text("renewTime"),
            seconds: spec["leaseDurationSeconds"].as_i64().unwrap_or(0),
        })
    }
}

fn install(run: &Run) -> Result<()> {
    step(
        "5. the chart with two replicas: a rolling update, a budget, and one Lease whose holder is one of the two pods",
    );
    run.install("leader.values.yaml")?;
    let deployment = run.read(&format!("deployment/{RELEASE}"))?;
    let strategy =
        json!({"type": "RollingUpdate", "rollingUpdate": {"maxSurge": 1, "maxUnavailable": 0}});
    ensure!(
        deployment["spec"]["replicas"] == 2 && deployment["spec"]["strategy"] == strategy,
        "the Deployment is not two replicas in a rolling update of maxSurge 1 / maxUnavailable 0: {}",
        deployment["spec"]["strategy"]
    );
    let status = &deployment["status"];
    ensure!(
        status["readyReplicas"] == 2 && status["updatedReplicas"] == 2,
        "the Deployment is not two Ready replicas: {status}"
    );
    let budget = run.read(&format!("poddisruptionbudget/{RELEASE}"))?;
    ensure!(
        budget["spec"]["maxUnavailable"] == 1 && budget["spec"]["minAvailable"].is_null(),
        "the budget does not allow exactly one replica to go at a time: {}",
        budget["spec"]
    );
    // The election's keys and the pass cap, which is below lease - renew, are in the operator's file.
    let file = run.operator_file()?;
    for want in [
        "leaderElection:",
        "  enabled: true",
        &format!("  name: \"{RELEASE}\""),
        &format!("  namespace: \"{NAMESPACE}\""),
        "  leaseSecs: 15",
        "  renewSecs: 10",
        "  retrySecs: 2",
        "  timeoutSecs: 4",
    ] {
        ensure!(
            file.lines().any(|line| line == want),
            "the operator's file lacks the line '{want}'"
        );
    }
    let pods = run.ready_pods()?;
    ensure!(pods.len() == 2, "want two Ready pods, got {pods:?}");
    for name in &pods {
        let pod = run.read(&format!("pod/{name}"))?;
        let restarts = pod["status"]["containerStatuses"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["name"] == "operator")
            .map(|c| c["restartCount"].clone());
        ensure!(
            restarts == Some(json!(0)),
            "{name} did not start cleanly: restarts {restarts:?}"
        );
    }
    // `helm --wait` returns when the pods are Ready, which is not ordered against the campaign's first create.
    let lease = until(secs(30), POLL, "the Lease to exist", || Lease::read(run))?;
    ensure!(
        lease.seconds == 15 && pods.contains(&lease.holder),
        "the Lease is not 15 s with one of the two pods as its holder: {} s, '{}'",
        lease.seconds,
        lease.holder
    );
    ok(format!(
        "two Ready replicas that did not restart, a rolling update of maxSurge 1 / maxUnavailable 0, a budget of maxUnavailable 1, the election's settings (15/10/2) and a 4 s pass cap, and the Lease {RELEASE} is held by {}",
        lease.holder
    ));
    Ok(())
}

fn rights(run: &Run) -> Result<()> {
    step(
        "6. what the operator's account may do with the Lease, asked of the API server (kubectl auth can-i --as)",
    );
    let any = "leases.coordination.k8s.io";
    let own = &format!("{any}/{RELEASE}");
    let other = &format!("{any}/somebody-else");
    run.may(&[
        (&["create", any], true),
        (&["get", own], true),
        (&["update", own], true),
        // `get` and `update` are narrowed by resourceNames, so an unnamed request is denied.
        (&["get", any], false),
        (&["list", any], false),
        (&["update", other], false),
        // A released Lease stays, with its holder cleared.
        (&["delete", own], false),
        (&["create", any, "--all-namespaces"], false),
        (&["get", "secrets"], false),
    ])?;
    ok(
        "create a Lease and get/update the named one; not get or list them unnamed, not update another name, not delete it, not in every namespace; and no Secret",
    );
    Ok(())
}

/// Applies a folder agent on the stand-in image: its AgentService and its AgentConfig. Every secret is a reference.
fn agent(run: &Run, name: &str, title: &str) -> Result<()> {
    let about = "A folder agent of the kind end-to-end of leader election (K7b).";
    let instructions = format!(
        "---\nname: {name}\ndescription: {about}\ncard:\n  name: {title}\n---\nYou are {title}.\n"
    );
    run.apply(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1",
        "kind": "AgentService",
        "metadata": {"name": name},
        "spec": {
            "description": about,
            "configRef": {"name": name},
            "interfaces": {"a2a": {
                "enabled": true,
                "bearerTokensSecretRef": {"name": AGENT_SECRET, "key": "A2A_BEARER_TOKENS"},
            }},
            "scaling": {"topology": "combined", "workers": 1},
            "store": {"postgres": {"secretRef": {"name": LEDGER_SECRET, "key": "uri"}}},
            "access": {"allowFrom": [{"namespaceSelector": {
                "matchLabels": {"kubernetes.io/metadata.name": NAMESPACE},
            }}]},
            "registry": {"title": title, "tags": ["e2e", "k7b"]},
        },
    }))?;
    run.apply(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1",
        "kind": "AgentConfig",
        "metadata": {"name": name},
        "spec": {
            "harness": {"type": "adam-rs", "adam": {
                "binary": "adam-agent",
                "agent": {"folder": {"files": {"instructions.md": instructions}}},
            }},
            "model": {
                "model": "e2e-model",
                "baseUrl": {"value": "https://model.invalid/v1"},
                "apiKeySecretRef": {"name": AGENT_SECRET, "key": "MODEL_API_KEY"},
            },
            "environment": {
                "image": {"ref": setting("AGENT_IMAGE", "aap-stub:ci")},
                "resources": {
                    "requests": {"cpu": "10m", "memory": "32Mi"},
                    "limits": {"memory": "64Mi"},
                },
            },
        },
    }))
}

fn both_serve(run: &Run) -> Result<()> {
    step("7. solo is Ready, and the registry lists it from the Service and from EACH pod's IP");
    let status = run.registry_without_a_token()?;
    ensure!(
        status == 401,
        "the registry answered a request with no token {status}, not 401"
    );
    agent(run, "solo", "Solo")?;
    let took = run.await_ready("solo")?;
    ok(format!("solo is Ready after {}s", took.as_secs()));
    let url = run.registry_url();
    let document = until(secs(120), POLL, "the registry to list solo", || {
        run.lists_at(&url, &["solo"])
    })?;
    let card = format!("http://solo.{NAMESPACE}.svc:8080/.well-known/agent-card.json");
    ensure!(
        items(&document).all(|item| item["href"] == card.as_str()),
        "the registry lists solo with another card URL than {card}: {document}"
    );
    let pods = run.ready_pods()?;
    for pod in &pods {
        until(
            secs(60),
            POLL,
            "the registry of a replica to list solo",
            || run.pod_lists(pod, &["solo"]),
        )?;
    }
    ok(format!(
        "the registry answers 401 without the token, lists solo with it, and each of the replicas {pods:?} lists solo from its own IP: the follower serves the registry too"
    ));
    Ok(())
}

/// A command on the kind node of a pod. The node is a container of docker.
fn on_node(node: &str, args: &[&str]) -> Result<String> {
    let command = Cmd::new("timeout")
        .args(["30", "docker", "exec", node])
        .args(args);
    checked(&command, None).with_context(|| format!("ask the node {node}"))
}

/// The containers of a pod that run on its node, all or those of one name, each with its process.
fn processes(node: &str, pod: &str, name: Option<&str>) -> Result<Vec<(String, u64)>> {
    let list: Value = serde_json::from_str(&on_node(node, &["crictl", "ps", "-o", "json"])?)?;
    let containers = list["containers"].as_array().into_iter().flatten();
    let ids = containers
        .filter(|c| c["labels"]["io.kubernetes.pod.name"] == pod)
        .filter(|c| name.is_none_or(|name| c["metadata"]["name"] == name))
        .filter_map(|c| c["id"].as_str());
    ids.map(|id| {
        // It prints JSON by itself (its -o is a template flag, not a format): `.info.pid` is the container's first process.
        let container: Value = serde_json::from_str(&on_node(node, &["crictl", "inspect", id])?)?;
        Ok((
            id.to_string(),
            container["info"]["pid"].as_u64().unwrap_or(0),
        ))
    })
    .collect()
}

fn kill(node: &str, pid: u64) -> Result<()> {
    on_node(node, &["sh", "-c", &format!("kill -9 {pid}")]).map(drop)
}

/// SIGKILLs the operator process of a pod, as a crash, a panic or a lost node would (no SIGTERM, so it releases nothing), and deletes the
/// pod with force, so that the kubelet does not restart the container in place. A restart in place would renew the Lease under the same
/// pod name: safe, since the old process is dead, but no failover. The Deployment makes a NEW pod, which must win the Lease by election.
fn crash(run: &Run, pod: &str) -> Result<()> {
    let found = run.read(&format!("pod/{pod}"))?;
    let node = found["spec"]["nodeName"]
        .as_str()
        .with_context(|| format!("the pod {pod} is on no node"))?;
    let operator = processes(node, pod, Some("operator"))?;
    let [(id, pid)] = &operator[..] else {
        bail!("{pod} does not have one operator container on {node}: {operator:?}");
    };
    ensure!(*pid > 0, "the container {id} of {pod} has no process");
    kill(node, *pid)?;
    run.kubectl(&[
        "delete",
        "pod",
        pod,
        "--grace-period=0",
        "--force",
        "--wait=false",
    ])?;
    // The deletion is not instant, and the kubelet may restart the container in between. Wait until none is left, killing any that comes
    // back, so that the process that could renew is gone before the clock starts.
    until(
        secs(30),
        secs(1),
        "the containers of the killed pod to be gone",
        || {
            // A container can go between the list and the look at it: the next turn sees that.
            let left = processes(node, pod, None)?;
            for (_, pid) in left.iter().filter(|(_, pid)| *pid > 0) {
                let _ = kill(node, *pid);
            }
            ensure!(left.is_empty(), "still running: {left:?}");
            Ok(())
        },
    )
}

fn two_ready(run: &Run) -> Result<()> {
    until(ready_timeout(), POLL, "two Ready replicas again", || {
        let pods = run.ready_pods()?;
        ensure!(pods.len() == 2, "want two Ready pods, got {pods:?}");
        Ok(())
    })
}

fn killed(run: &Run) -> Result<()> {
    step(
        "8. the holder SIGKILLed: late is not reconciled by the survivor, the registry keeps answering, and the Lease moves only after it expires",
    );
    let dead = Lease::read(run)?.holder;
    let pods = run.ready_pods()?;
    ensure!(
        pods.contains(&dead),
        "the holder '{dead}' is not one of the pods {pods:?}"
    );
    let survivor = pods
        .iter()
        .find(|pod| **pod != dead)
        .context("there is no second replica")?;
    // Not a delete: a deleted pod still gets its SIGTERM, and the operator would release the Lease at once (that is step 10).
    crash(run, &dead)?;
    let killed_at = Instant::now();
    // Read AFTER the crash: the holder renews every 2 s, so a mark read before it can be one renewal old, and the next one, by the
    // process that is about to die, would look like a takeover at 0 s. The process is gone now, so the next change is a living replica's.
    let before = Lease::read(run)?;
    ensure!(
        !before.renewed.is_empty(),
        "the Lease names no renewTime after the kill"
    );
    ok(format!(
        "the holder {dead} was killed with SIGKILL (no release); {survivor} survives"
    ));

    // The same watch event reaches the survivor, which is a follower: it must write nothing. Were it reconciling, a Deployment would
    // appear within seconds. For 8 s of WALL CLOCK, inside the 15 s lease, whose earliest possible expiry is 13 s after the kill.
    agent(run, "late", "Late")?;
    while killed_at.elapsed() < secs(8) {
        ensure!(
            run.find("deployment/late")?.is_none(),
            "the follower made a Deployment for late {}s after the holder was killed, inside the lease: a replica that is not the holder wrote",
            killed_at.elapsed().as_secs()
        );
        run.pod_lists(survivor, &["solo"])
            .context("the failover blanked the registry of the survivor")?;
        std::thread::sleep(secs(1));
    }
    ok(
        "for 8 s after the kill late has no Deployment (the follower wrote nothing) and the survivor's own registry still lists solo",
    );

    // The dead process cannot move the renewTime, so its first change is a renewal by a living replica.
    let after = until(
        secs(45),
        secs(1),
        "a living replica to renew the Lease",
        || {
            let lease = Lease::read(run)?;
            ensure!(
                !lease.renewed.is_empty() && lease.renewed != before.renewed,
                "renewTime is still '{}', holder '{}'",
                lease.renewed,
                lease.holder
            );
            Ok(lease)
        },
    )?;
    let elapsed = killed_at.elapsed().as_secs();
    ensure!(
        !after.holder.is_empty(),
        "the Lease was renewed with no holder"
    );
    // The floor is the lease minus one renewal, 13 s; 10 s is the safe lower bound. It is also the control of the crash: a holder that is
    // STOPPED releases the Lease, and the other takes it at once (step 10).
    ensure!(
        elapsed >= 10,
        "the Lease was renewed by {} {elapsed}s after the kill, inside the 15 s lease: a takeover that early is a second writer",
        after.holder
    );
    if after.holder != *survivor {
        println!(
            "     the takeover went to {} (the Deployment replaced the killed pod; the survivor {survivor} did not win the race)",
            after.holder
        );
    }
    ensure!(
        after.transitions == before.transitions + 1,
        "leaseTransitions went from {} to {}: want one takeover, counted once",
        before.transitions,
        after.transitions
    );
    two_ready(run)?;
    ok(format!(
        "the Lease moved to {} {elapsed}s after the kill (not before 10 s, and leaseTransitions {} -> {}), and two replicas are Ready again",
        after.holder, before.transitions, after.transitions
    ));

    step("9. late becomes Ready: the new holder re-passes what the follower parked");
    // The follower parked it for its 30 s requeue: 60 s are that, a pod to start and a pass.
    let took = run.await_ready("late")?.as_secs();
    ensure!(
        took <= 60,
        "late, applied while nobody was writing, took {took}s to become Ready: more than 60 s"
    );
    ok(format!(
        "late, applied while nobody was writing, is Ready {took}s after the takeover (the follower parked it for its 30 s requeue)"
    ));
    let url = run.registry_url();
    until(
        secs(120),
        POLL,
        "the registry to list late and solo",
        || run.lists_at(&url, &["late", "solo"]),
    )?;
    Ok(())
}

fn stopped(run: &Run) -> Result<()> {
    step(
        "10. the new holder stopped gracefully: the Lease passes to another pod within 10 s, well inside the 15 s lease",
    );
    let before = Lease::read(run)?;
    ensure!(
        !before.holder.is_empty(),
        "nobody holds the Lease before the graceful stop"
    );
    // SIGTERM lets the operator drain, release the Lease and exit. Another pod takes a free Lease at once, well before the 13 s that a
    // dead holder's expiry takes at the earliest: the release moved it, not the expiry.
    run.kubectl(&["delete", "pod", &before.holder, "--wait=false"])?;
    let stopped_at = Instant::now();
    let after = until(
        secs(10),
        secs(1),
        "the stopped holder to release the Lease",
        || {
            let lease = Lease::read(run)?;
            ensure!(
                !lease.holder.is_empty() && lease.holder != before.holder,
                "the Lease names '{}'",
                lease.holder
            );
            Ok(lease)
        },
    )?;
    let took = stopped_at.elapsed().as_secs();
    two_ready(run)?;
    ok(format!(
        "the stopped holder's Lease passed to {} {took}s after the SIGTERM (leaseTransitions {} -> {}), well inside the 15 s expiry, and two replicas are Ready again",
        after.holder, before.transitions, after.transitions
    ));
    Ok(())
}

fn nothing_leaked(run: &Run) -> Result<()> {
    step("11. no secret value and no token in any answer or log");
    // A pod that is Terminating may still be Ready while its replacement becomes Ready: every one is read, and one that goes meanwhile
    // is not.
    let mut logs = Vec::new();
    for pod in run.ready_pods()? {
        match run.operator_log(&pod)? {
            Some(log) => logs.push(log),
            None => println!("     {pod} is gone, so its log is not read"),
        }
    }
    ensure!(
        logs.len() >= 2,
        "only {} replica log(s) were read: the scan would pass on nothing",
        logs.len()
    );
    run.holds_no_secret(&logs)?;
    ok(format!(
        "none of the four secret values is in the {} replica logs ({} bytes) or in the {} bytes of registry answers; no log holds a panic",
        logs.len(),
        logs.iter().map(String::len).sum::<usize>(),
        run.seen.borrow().len()
    ));

    step("12. the cleanup, which undoes only what this run made");
    let left = find(&["namespace", NAMESPACE])?.is_some_and(|namespace| run.is_ours(&namespace));
    ensure!(
        left,
        "{NAMESPACE} lost this test's label, so the cleanup would leave it"
    );
    ok(format!(
        "the agents, the release in {NAMESPACE} and the labelled namespace go; the CRDs stay"
    ));
    Ok(())
}
