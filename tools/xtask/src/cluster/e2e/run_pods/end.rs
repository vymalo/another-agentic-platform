//! What is left when an agent stops asking for run pods, and when a coder is deleted while a run holds a pod.

use super::pod::{Probe, none_left, output_of};
use super::*;

/// Waits for another pod of an agent than the one with this uid, and for it to be Ready.
fn replaced(run: &Run, agent: &str, uid: &Value) -> Result<Value> {
    let pod = format!("pod/{agent}-0");
    until(secs(600), POLL, "the agent's pod to be replaced", || {
        let object = run.home().read(&pod)?;
        ensure!(object["metadata"]["uid"] != *uid, "it is still the old one");
        ensure!(condition(&object, "Ready"), "the new one is not Ready");
        Ok(object)
    })
}

fn no_proxy_pods(run: &Run, agent: &str) -> Result<()> {
    let selector =
        format!("app.kubernetes.io/component=egress-proxy,app.kubernetes.io/instance={agent}");
    until(secs(120), POLL, "the pods of the proxy to be gone", || {
        let left = run
            .home()
            .kubectl(&["get", "pods", "-l", &selector, "-o", "name"])?;
        ensure!(left.is_empty(), "still there: {left}");
        Ok(())
    })
}

pub fn plain_turns_run_pods_on_and_off(agent: &Agent, before: &Standing) -> Result<()> {
    step("9. the coder with no run pods works as it did; then it asks for them, and stops asking");
    let (run, home) = (agent.run, agent.run.home());
    before.still("at the end, minutes after the upgrade", run)?;
    let task = agent.send("[run:plain] Look around.")?;
    let ended = agent.ended(&task)?;
    ended.is("COMPLETED")?;
    let probe = Probe(output_of("plain", &ended.answer)?.into());
    probe.is("host", &agent.pod)?;
    probe.is("pwd", &format!("/work/workspaces/{task}/iso-plain"))?;
    ensure!(run_pods(run, PLAIN)?.is_empty(), "{PLAIN} has a run pod");
    ok(format!(
        "the command of {PLAIN} ran in its own container, and no run pod was made"
    ));

    let config = format!("agentconfig/{PLAIN}");
    let on =
        json!({"spec": {"harness": {"adam": {"coder": {"runPods": {"sizeClass": "standard"}}}}}});
    home.kubectl(&["patch", &config, "--type=merge", "-p", &on.to_string()])?;
    until(
        secs(120),
        POLL,
        "the operator to make the objects of run pods",
        || {
            for object in of_the_runs(PLAIN).into_iter().chain(of_the_proxy(PLAIN)) {
                home.read(&object)?;
            }
            Ok(())
        },
    )?;
    let pod = replaced(run, PLAIN, &before.pod)?;
    let spec = &pod["spec"];
    let environment = |spec: &Value| -> Result<Value> {
        Ok(variable(container(spec, "agent")?, "RUN_ENVIRONMENT")["value"].clone())
    };
    same("RUN_ENVIRONMENT", &environment(spec)?, json!("kubernetes"))?;
    same("its account", &spec["serviceAccountName"], json!(PLAIN))?;
    let sandbox = list(&pod["status"]["initContainerStatuses"])
        .find(|status| status["name"] == "git-sandbox");
    let with_the_token: Vec<_> = list(&spec["containers"])
        .chain(list(&spec["initContainers"]))
        .filter(|c| list(&c["volumeMounts"]).any(|mount| mount["name"] == "kube-api-access"))
        .map(|c| &c["name"])
        .collect();
    ensure!(
        spec["automountServiceAccountToken"] == false
            && sandbox.is_some_and(|status| status["ready"] == true)
            && with_the_token == ["agent"],
        "the new pod has no git sandbox that is ready, or gives its token to {with_the_token:?}"
    );
    ok(format!(
        "{PLAIN} asks for run pods: their objects and the proxy's appear, and its new pod has the git sandbox, and its token in the coder's container alone"
    ));

    let off = json!([{"op": "remove", "path": "/spec/harness/adam/coder/runPods"}]);
    home.kubectl(&["patch", &config, "--type=json", "-p", &off.to_string()])?;
    until(
        secs(120),
        POLL,
        "the operator to remove the objects of run pods",
        || {
            let now = owned(run, PLAIN)?;
            ensure!(now == before.objects, "it has {now:?}");
            Ok(())
        },
    )?;
    has_no_object_of_runs(run, PLAIN)?;
    no_proxy_pods(run, PLAIN)?;
    let pod = replaced(run, PLAIN, &pod["metadata"]["uid"])?;
    same("RUN_ENVIRONMENT", &environment(&pod["spec"])?, Value::Null)?;
    has_no_sandbox(run)?;
    ok(format!(
        "{PLAIN} stops asking: it has the objects from before the upgrade and no other, and its commands run in its own container again"
    ));
    Ok(())
}

pub fn deleted_with_a_run(agent: &Agent) -> Result<()> {
    step("10. the coder is deleted while run D holds a pod: nothing is left of it");
    let (run, home) = (agent.run, agent.run.home());
    let task = agent.send("[run:d] [hold:/tmp/release-d] Look around.")?;
    let pod = RunPod::ready(run, CODER, &task)?;
    let service = format!("agentservice/{CODER}");
    home.kubectl(&["delete", &service, "--wait=true", "--timeout=300s"])?;
    none_left(run, CODER)?;
    gone(home, &format!("pod/{}", agent.pod))?;
    no_proxy_pods(run, CODER)?;
    has_no_object_of_runs(run, CODER)?;
    let left = owned(run, CODER)?;
    let claim = format!("persistentvolumeclaim/work-{CODER}-0");
    ensure!(
        left == [claim],
        "{CODER} is deleted, and these are left: {left:?}"
    );
    for object in of_the_chart() {
        home.read(&object).context("the chart's own objects stay")?;
    }
    ok(format!(
        "the pod of run D ({}), the coder and all that the operator made for it are gone; its claim stays (Retain), and so do the chart's own objects",
        pod.name
    ));
    Ok(())
}
