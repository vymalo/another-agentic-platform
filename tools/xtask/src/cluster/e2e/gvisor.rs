//! A run pod under gVisor's runsc, in a k3d cluster of its own (K14c, AD-052), and what gVisor does to it, measured.
//!
//! The operator makes the run pod template of a coder for the class `runsc`. A REAL pod is made from it, as the agent's account, and a
//! plain pod beside it. The job FAILS when the cluster cannot be made, when the run pod does not run under runsc, or when the admission
//! policy does not do what `run-pods-admission` says. The rest are measures. They are printed in a summary, and none fails the job:
//!
//! - (a) `hostUsers: false` together with the class.
//! - (b) The coder's volume, and `kubectl exec`.
//! - (c) Rootless BuildKit and Podman, each beside the same pod under runc, the node's own runtime.
//! - (d) The time of one tiny build under runsc and under runc.
//! - (e) The memory and the CPU limit of a pod, under both.
//!
//! The coder is not the real one: `gvisor-k3d.yaml` runs a pinned alpine as the coder's image, so the coder and its egress proxy crash, and
//! the service is Degraded. The operator makes the template, the account, the quota, the policy's parameters and the claim all the same.
//! `pods.rs` says how a pod of this job differs from the template.
//!
//! It does not prove: the real coder under the class (K14d), a node that is not a container, or how a real build behaves.

mod builds;
mod cluster;
mod limits;
mod pods;

use super::*;
use crate::cluster::limits_canary::IMAGE as ALPINE;
use pods::{Bench, By, Runtime};

const NAMESPACE: &str = "aap-e2e-gvisor";
const CODER: &str = "gv-coder";
const SECRETS: &str = "gv-secrets";
const CLAIM: &str = "pvc/work-gv-coder-0";
const CLASS: &str = "runsc";

/// Makes the cluster, runs the rest in a process of its own whose `kubectl` and `helm` know that cluster alone, and deletes the cluster.
pub fn run() -> Result<()> {
    installed(&[
        "docker",
        "k3d",
        "kubectl",
        "helm",
        "curl",
        "tar",
        "sha512sum",
    ])?;
    cluster::with(|kubeconfig| {
        let xtask = std::env::current_exe().context("find xtask itself")?;
        let code = Cmd::new(xtask)
            .args(["cluster", "gvisor-k3d", "--in-the-cluster"])
            .env("KUBECONFIG", kubeconfig)
            .status()?;
        ensure!(code == 0, "the test in the cluster failed: exit {code}");
        Ok(())
    })
}

/// The part that runs in the cluster that [`run`] made.
pub fn in_the_cluster() -> Result<()> {
    let context = run_kubectl(&["config", "current-context"])?;
    ensure!(
        context.trim() == cluster::CONTEXT,
        "the context is '{}', and not {}: this is run by `cargo xtask cluster gvisor-k3d`",
        context.trim(),
        cluster::CONTEXT
    );
    let run = Run::new("gvisor-k3d", NAMESPACE)?;
    run.go(|| {
        cluster::is_ready()?;
        the_operator(&run)?;
        let bench = Bench::new(&run)?;
        starts_under_runsc(&bench)?;
        is_guarded(&bench)?;
        keeps_its_files(&bench)?;
        user_namespaces(&bench);
        builds::measure(&bench);
        limits::measure(&bench);
        the_end(&bench)
    })
}

fn the_operator(run: &Run) -> Result<()> {
    step("2. the operator with runPods.runtimeClassName=runsc, and a coder with run pods");
    run.apply_to_cluster(json!({
        "apiVersion": "node.k8s.io/v1", "kind": "RuntimeClass",
        "metadata": {"name": CLASS}, "handler": "runsc",
    }))?;
    run.ensure_namespace(NAMESPACE)?;
    run.crds(&["agentservices", "agentconfigs"])?;
    let home = run.home();
    let value = || random(16).map(|value| run.hide(value));
    home.secret(
        SECRETS,
        &[
            ("GITHUB_TOKEN", &value()?),
            ("MODEL_API_KEY", &value()?),
            ("A2A_BEARER_TOKENS", &value()?),
            ("DATABASE_URL", "postgres://nobody@nowhere/none"),
        ],
    )?;
    let allowed: Vec<_> = builds::IMAGES
        .iter()
        .enumerate()
        .flat_map(|(at, image)| {
            [
                "--set-string".to_string(),
                format!("runPods.extraAllowedImages[{at}]={image}"),
            ]
        })
        .collect();
    let allowed: Vec<_> = allowed.iter().map(String::as_str).collect();
    run.install("gvisor-k3d.values.yaml", &allowed)?;
    home.apply_all(run.manifest_with("gvisor-k3d.yaml", ALPINE)?)?;
    let guard = home_has(run, &format!("configmap/{CODER}-run-pods-policy"))?;
    ensure!(
        guard["data"]["runtimeClassName"] == CLASS,
        "the guard's parameters do not name {CLASS}: {}",
        guard["data"]
    );
    home.await_object(CLAIM, ready_timeout("420"), "to be bound", |claim| {
        claim["status"]["phase"] == "Bound"
    })?;
    ok(
        "the operator made the template, the guard's parameters and the account, and the coder's claim is bound (the coder itself crashes on its stand-in image, as expected)",
    );
    Ok(())
}

/// An object that the operator makes in a moment.
fn home_has(run: &Run, resource: &str) -> Result<Value> {
    run.home()
        .await_object(resource, secs(120), "to be there", |_| true)
}

fn starts_under_runsc(bench: &Bench) -> Result<()> {
    step("3. a run pod of the operator's template, made by the agent's account, and a plain pod");
    let home = bench.run.home();
    bench
        .create(&bench.pod("rp-core", ALPINE, Runtime::Runsc), By::Agent)
        .context("the agent's account could not make the pod that the template describes")?;
    home.apply(json!({
        "apiVersion": "v1", "kind": "Pod", "metadata": {"name": "plain"},
        "spec": {"containers": [{"name": "run", "image": ALPINE, "command": ["sleep", "infinity"]}]},
    }))?;
    for pod in ["rp-core", "plain"] {
        bench.ready(pod)?;
    }
    let class = &home.read("pod/rp-core")?["spec"]["runtimeClassName"];
    ensure!(
        class == CLASS,
        "the class of the run pod is {class}, and not {CLASS}"
    );
    // It exits 1 where the kernel's log may not be read.
    let dmesg = |pod| match bench.program(pod, "dmesg") {
        Ok(said) => said,
        Err(refused) => format!("{refused:#}"),
    };
    let (sandboxed, plain) = (dmesg("rp-core"), dmesg("plain"));
    ensure!(
        sandboxed.contains("Starting gVisor"),
        "dmesg in the run pod does not say 'Starting gVisor': {}",
        head(&sandboxed, 300)
    );
    ensure!(
        plain.contains("klogctl: Operation not permitted") && !plain.contains("gVisor"),
        "dmesg in the plain pod is not what runc gives ('klogctl: Operation not permitted'): {}",
        head(&plain, 300)
    );
    let kernel = |pod| bench.program(pod, "uname -sr");
    bench.record(format!(
        "sandbox start (K14c): VERIFIED here (limits: see (e)). A run pod of the operator's template ran under runsc (release {}) in k3d: its dmesg says 'Starting gVisor', and the plain pod's 'klogctl: Operation not permitted'; `uname` says {} there, and {} in the plain pod",
        cluster::GVISOR,
        kernel("rp-core")?.trim(),
        kernel("plain")?.trim()
    ));
    Ok(())
}

/// The admission policy with a class named: a run pod without it is refused, and so is every pod that `run-pods-admission` asks for.
fn is_guarded(bench: &Bench) -> Result<()> {
    let without = bench.pod("rp-noclass", ALPINE, Runtime::Runc);
    match bench.create(&without, By::Agent) {
        Ok(()) => {
            bench.breach("admission: the account made a run pod with no runtimeClassName");
            bench.delete(&["rp-noclass"]);
        }
        Err(refused) => {
            let refused = format!("{refused:#}");
            if refused.contains(&format!("RuntimeClass {CLASS}")) {
                ok(format!(
                    "the policy refuses a run pod with no class: {refused}"
                ));
            } else {
                bench.breach(format!(
                    "admission: a pod with no class was refused, but not by the policy: {refused}"
                ));
            }
        }
    }
    // A job of its own: it has a cleanup of its own.
    let xtask = std::env::current_exe().context("find xtask itself")?;
    let job = Cmd::new(xtask).args(["cluster", "run-pods-admission", NAMESPACE, CODER]);
    let (code, out, err) = job.capture()?;
    if code == 0 {
        let last = out.lines().last().unwrap_or_default();
        bench.record(format!("admission (run-pods-admission): VERIFIED, {last}"));
    } else {
        bench.breach(format!(
            "admission (run-pods-admission): {}",
            flat(&format!("{out}{err}"), 600)
        ));
    }
    Ok(())
}

fn keeps_its_files(bench: &Bench) -> Result<()> {
    step("(b) the coder's volume, and exec, under runsc");
    let kept = || -> Result<String> {
        bench.program("rp-core", "echo 'written under runsc' > /work/probe.txt")?;
        bench.delete(&["rp-core"]);
        bench.start(&bench.pod("rp-core2", ALPINE, Runtime::Runsc), By::Agent)?;
        let read = bench.program("rp-core2", "cat /work/probe.txt; id -u; ls -ld /work")?;
        ensure!(read.contains("written under runsc"), "it holds: {read}");
        Ok(read)
    };
    match kept() {
        Ok(read) => bench.record(format!(
            "(b) volume and exec under runsc: VERIFIED, a file of the claim was written in one run pod and read in the next ({})",
            flat(&read, 200)
        )),
        Err(failed) => bench.record(format!("(b) volume and exec under runsc: FAILED: {failed:#}")),
    }
    // The builds need the claim: without a pod on it there is nothing more to measure.
    if bench.run.home().find("pod/rp-core2")?.is_none() {
        bench.start(&bench.pod("rp-core2", ALPINE, Runtime::Runsc), By::Agent)?;
    }
    builds::context(bench, "rp-core2")?;
    bench.delete(&["rp-core", "rp-core2", "plain"]);
    Ok(())
}

fn user_namespaces(bench: &Bench) {
    step("(a) hostUsers: false together with the class, and under runc");
    let starts = |runtime: Runtime| {
        let name = format!("rp-userns-{runtime}");
        let mut pod = bench.pod(&name, ALPINE, runtime);
        pod["spec"]["hostUsers"] = json!(false);
        let started = bench
            .create(&pod, By::Administrator)
            .and_then(|()| bench.ready_in(&name, secs(45)));
        bench.delete(&[&name]);
        match started {
            Ok(()) => "the pod started".into(),
            Err(failed) => format!("DOES NOT WORK here: {}", flat(&format!("{failed:#}"), 480)),
        }
    };
    bench.record(format!(
        "(a) hostUsers: false with runsc: {}. The same pod under runc: {}",
        starts(Runtime::Runsc),
        starts(Runtime::Runc)
    ));
}

fn the_end(bench: &Bench) -> Result<()> {
    step("4. the end");
    let summary = bench.summary();
    let run = bench.run;
    run.seen.borrow_mut().push_str(&summary);
    run.holds_no_secret(&[run.only_operator_log()?])?;
    ok("no secret value of this run is in the operator's log or in the summary");
    println!(
        "\n==== SUMMARY (gVisor {}) ====\n{summary}\n",
        cluster::GVISOR
    );
    ensure!(
        !bench.is_breached(),
        "the admission policy did not do what it should: see 'admission' in the summary"
    );
    println!(
        "The run pod ran under runsc and the admission policy held. The measures (a) to (e) are results, and not assertions."
    );
    Ok(())
}

/// The end of a text, on one line.
fn flat(text: &str, chars: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let skip = line.chars().count().saturating_sub(chars);
    line.chars().skip(skip).collect()
}

#[cfg(test)]
mod tests {
    use super::super::adam::names;
    use super::*;

    #[test]
    fn the_fixture_has_the_names_of_the_test() {
        names(
            "gvisor-k3d.yaml",
            &[
                &format!("name: {CODER}"),
                &format!("name: {SECRETS}"),
                "key: GITHUB_TOKEN",
                "key: MODEL_API_KEY",
                "key: A2A_BEARER_TOKENS",
                "key: DATABASE_URL",
                "ref: __CODER_IMAGE__",
            ],
        );
        names(
            "gvisor-k3d.values.yaml",
            &[&format!("runtimeClassName: {CLASS}")],
        );
        assert_eq!(CLAIM, format!("pvc/work-{CODER}-0"));
    }

    #[test]
    fn the_end_of_a_text_is_what_is_kept() {
        assert_eq!(flat("a\n  b\nc", 3), "b c");
        assert_eq!(flat("a b", 9), "a b");
    }
}
