//! An agent with `scaling.idleTimeout` goes to sleep and is woken by the annotation (ANR-763), with the REAL adam-rs coder image and a
//! scripted model in kind.
//!
//! It shows: the operator reaches the coder's activity listener with the bearer; an idle coder is scaled to no replica, with the record
//! in `status.sleep`; the annotation `agents.vymalo.com/wake-at` wakes it (cause `Request`), and the operator leaves the annotation as
//! it is; a run from before the sleep is there after it, with its journal.
//!
//! It does not prove: a scheduled wake or a run that stays parked through the sleep (the scripted model returns no `nextDueAt`), a wake
//! by the activator (ANR-1068), IPv6 egress, a network plugin that enforces no policy, or an operator that restarts during the sleep
//! (ANR-1067 says that the record is read back).

use super::adam::{
    Agent, container, first_ready, from_secret, pinned_image, supported_cluster, turns, variable,
};
use super::*;

const NAMESPACE: &str = "aap-e2e-sleep";
const CODER: &str = "e2e-sleep";
const MODEL: &str = "e2e-model";
/// The Secrets that sleep.yaml and sleep.values.yaml name.
const SECRETS: &str = "e2e-secrets";
const LEDGER: &str = "e2e-db-uris";
const BEARER: &str = "e2e-activity-bearer";
/// The port of the activity listener.
const PORT: u16 = 8081;
const WAKE_AT: &str = "agents.vymalo.com/wake-at";
/// The file that the command of the run waits for.
const HOLD: &str = "/tmp/release-A";

pub fn run() -> Result<()> {
    throwaway_cluster(&["kubectl", "helm"])?;
    let run = Run::new("sleep-e2e", NAMESPACE)?;
    run.go(|| {
        let image = pinned_image("sleep.yaml")?;
        supported_cluster()?;
        let (support, bearer) = prepare(&run, &image)?;
        operator(&run)?;
        coder(&run, &image, &support)?;
        let agent = Agent {
            run: &run,
            pod: format!("{CODER}-0"),
            bearer: &bearer,
        };
        let task = parked_and_released(&agent)?;
        // The pod that sleeps takes its log away.
        let before = coder_log(&run)?;
        asleep(&run)?;
        awake(&run)?;
        intact(&agent, &task)?;
        step("7. nothing secret, and no panic, anywhere");
        let model = log_of(&run, MODEL, "run-pods-model: listening")?;
        run.holds_no_secret(&[run.only_operator_log()?, before, coder_log(&run)?, model])?;
        ok("no secret value and no panic is in an answer, in the model's journal, or in the log of the operator, of the model and of both pods of the coder");
        Ok(())
    })?;
    println!("\nSleep end-to-end passed");
    Ok(())
}

/// The CRDs, the Secrets and a Postgres. Gives the objects of the support file, and the A2A bearer.
fn prepare(run: &Run, image: &str) -> Result<(Vec<Value>, String)> {
    step("1. the CRDs, the Secrets, a Postgres");
    run.ensure_namespace(NAMESPACE)?;
    platform_api::crds(run)?;
    let home = run.home();
    let bearer = run.hide(random(24)?);
    home.secret(
        SECRETS,
        &[
            ("A2A_BEARER_TOKENS", &bearer),
            (
                "MODEL_API_KEY",
                &run.hide(format!("e2e-model-key-{}", random(16)?)),
            ),
            (
                "GITHUB_TOKEN",
                &run.hide(format!("e2e-github-token-{}", random(16)?)),
            ),
        ],
    )?;
    let ledger =
        format!("postgres://postgres:e2e-throwaway@e2e-postgres.{NAMESPACE}.svc:5432/sleep");
    home.secret(LEDGER, &[("sleep-uri", &ledger)])?;
    // One bearer for the whole deployment (ANR-Q142): the operator sends it, and the agent's pod reads it.
    home.secret(
        BEARER,
        &[("token", &run.hide(format!("{BEARER}-{}", random(16)?)))],
    )?;
    let support = run.manifest_with("sleep-support.yaml", image)?;
    home.start_part(&support, "postgres")?;
    ok("the CRDs are Established, the Secrets exist and Postgres is ready");
    Ok((support, bearer))
}

/// The operator's chart with activity on, and run pods off.
fn operator(run: &Run) -> Result<()> {
    step("2. the operator's chart with activity on");
    run.install("sleep.values.yaml", &[])?;
    let home = run.home();
    let file = run.operator_file()?;
    for line in [
        "version: 1",
        "activity:",
        "  enabled: true",
        "  agentTokensSecret:",
        "    name: \"e2e-activity-bearer\"",
        "    key: \"token\"",
        "    file: /var/run/secrets/aap/activity/token",
        "  port: 8081",
        "  timeoutSecs: 3",
    ] {
        ensure!(
            file.lines().any(|l| l == line),
            "the operator's file has no line '{line}':\n{file}"
        );
    }
    ensure!(
        file.contains(NAMESPACE),
        "the operator's file does not name the watched namespace"
    );
    ensure!(
        !file.lines().any(|line| line == "runPods:"),
        "the operator's file names run pods with run pods off"
    );
    let deployment = home.read(&format!("deployment/{RELEASE}"))?;
    ensure!(
        deployment["status"]["readyReplicas"] == 1,
        "the operator has no ready replica"
    );
    ensure!(
        mounts_the_bearer(&deployment["spec"]["template"]["spec"]),
        "the operator does not mount {BEARER}/token as a file"
    );
    let policy = home.read(&format!("networkpolicy/{RELEASE}"))?;
    ensure!(
        list(&policy["spec"]["egress"])
            .any(|rule| opens(rule) && list(&rule["to"]).any(is_namespace)),
        "the operator's NetworkPolicy opens no egress to {NAMESPACE} on {PORT}: {}",
        policy["spec"]["egress"]
    );
    for (kind, suffix) in [
        ("priorityclass", "run"),
        ("validatingadmissionpolicy", "run-pods"),
        ("validatingadmissionpolicybinding", "run-pods"),
    ] {
        let name = format!("{RELEASE}-{NAMESPACE}-{suffix}");
        ensure!(
            find(&[kind, &name])?.is_none(),
            "{kind}/{name} exists with run pods off"
        );
    }
    ok(format!(
        "the operator's file has activity on, with the bearer as a file and as {BEARER}/token for the agents; its NetworkPolicy opens {PORT} to the agents; there is no object of run pods"
    ));
    Ok(())
}

fn mounts_the_bearer(pod: &Value) -> bool {
    let volume = list(&pod["volumes"]).find(|volume| volume["name"] == "activity-token");
    let mounts: Vec<_> = list(&pod["containers"])
        .flat_map(|container| list(&container["volumeMounts"]))
        .filter(|mount| mount["name"] == "activity-token")
        .map(|mount| &mount["mountPath"])
        .collect();
    volume.is_some_and(|volume| {
        volume["secret"]["secretName"] == BEARER && volume["secret"]["items"][0]["key"] == "token"
    }) && mounts == ["/var/run/secrets/aap/activity"]
}

/// Whether a rule of a NetworkPolicy opens the activity port.
fn opens(rule: &Value) -> bool {
    list(&rule["ports"]).any(|port| port["port"] == PORT)
}

fn is_namespace(peer: &Value) -> bool {
    peer["namespaceSelector"]["matchLabels"]["kubernetes.io/metadata.name"] == NAMESPACE
}

fn admits_the_operator(policy: &Value) -> bool {
    list(&policy["spec"]["ingress"]).any(|rule| {
        opens(rule)
            && list(&rule["from"]).any(|peer| {
                is_namespace(peer)
                    && peer["podSelector"]["matchLabels"]["app.kubernetes.io/name"] == RELEASE
            })
    })
}

fn coder(run: &Run, image: &str, support: &[Value]) -> Result<()> {
    step("3. the coder, on the real image, with its activity listener");
    let home = run.home();
    // The model before the agent: the agent asks for it when it starts.
    home.script("e2e-model-script", "run-pods-model.js")?;
    let model = first_ready();
    home.start_part_in(support, "model", model)?;
    home.apply_all(run.manifest("sleep.yaml")?)?;
    let took = home.await_ready_in(CODER, first_ready())?;
    let pod = home.read(&format!("pod/{CODER}-0"))?;
    let agent = container(&pod["spec"], "agent")?;
    ensure!(
        agent["image"] == image,
        "{CODER} runs {} and not the image of sleep.yaml, {image}",
        agent["image"]
    );
    ensure!(
        variable(agent, "ACTIVITY_LISTEN_ADDR")["value"] == format!("0.0.0.0:{PORT}"),
        "the coder is not told to listen for the operator"
    );
    from_secret(agent, "ACTIVITY_BEARER_TOKENS", BEARER, "token")?;
    ensure!(
        list(&agent["ports"])
            .any(|port| port["name"] == "activity" && port["containerPort"] == PORT),
        "the coder's container has no port activity on {PORT}: {}",
        agent["ports"]
    );
    let policies = home.read("networkpolicy")?;
    let of_the_coder = |policy: &&Value| {
        policy["spec"]["podSelector"]["matchLabels"]["app.kubernetes.io/instance"] == CODER
    };
    ensure!(
        list(&policies["items"])
            .filter(of_the_coder)
            .any(admits_the_operator),
        "no NetworkPolicy of the coder admits the operator's pods to {PORT}"
    );
    ok(format!(
        "{CODER} is Ready after {}s on {image}; it listens on {PORT} with the bearer of {BEARER}, and its NetworkPolicy admits the operator's pods there",
        took.as_secs()
    ));
    Ok(())
}

fn coder_log(run: &Run) -> Result<String> {
    // The coder's line about where commands run: a log without it is not the coder's.
    let own = "commands run in this container";
    let args = ["logs", &format!("{CODER}-0"), "-c", "agent", "--tail=-1"];
    let log = plain(&run.home().kubectl(&args)?);
    ensure!(
        log.contains(own),
        "the coder's log does not hold '{own}': {}",
        head(&log, 600)
    );
    ensure!(
        !log.contains("panicked at"),
        "the coder's log holds a panic"
    );
    Ok(log)
}

/// A run whose command waits, and then does not. Gives its task.
fn parked_and_released(agent: &Agent) -> Result<String> {
    step("4. a run is parked, and released");
    let id = agent.send(&format!("[run:a] [hold:{HOLD}] Look around."))?;
    agent.task(&id)?.is("WORKING")?;
    // A busy agent does not sleep.
    agent.exec(&["touch", HOLD])?;
    agent.ended(&id)?.is("COMPLETED")?;
    ok(format!(
        "the run was WORKING while its command waited, and is COMPLETED now (task {id})"
    ));
    Ok(id)
}

/// What an AgentService says of its sleep.
fn is_sleeping(service: &Value) -> bool {
    let status = &service["status"];
    let since = status["sleep"]["since"].as_str().unwrap_or_default();
    status["runtime"]["phase"] == "Sleeping"
        && !since.is_empty()
        && list(&status["conditions"])
            .any(|c| c["type"] == "Ready" && c["status"] == "False" && c["reason"] == "Sleeping")
}

fn is_waking(service: &Value) -> bool {
    let waking = &service["status"]["sleep"]["waking"];
    service["status"]["runtime"]["phase"] == "Waking"
        && waking["since"].is_string()
        && waking["cause"] == "Request"
}

/// A limit of this test, in seconds, from its environment.
fn limit(name: &str) -> Duration {
    secs(setting(name, "300").parse().unwrap_or(300))
}

fn asleep(run: &Run) -> Result<()> {
    step("5. the idle coder goes to sleep");
    // The coder's janitor sweeps the run after 10 s (workspaceSweepSecs), then the idle clock runs for 1 m, and the operator looks every
    // 30 s and confirms once: about a minute and a half.
    let started = Instant::now();
    let service = format!("agentservice/{CODER}");
    let home = run.home();
    let slept = home.await_object(
        &service,
        limit("SLEEP_TIMEOUT_SECS"),
        "to sleep",
        is_sleeping,
    )?;
    home.await_object(
        &format!("statefulset/{CODER}"),
        secs(120),
        "to have no replica",
        |set| set["spec"]["replicas"] == 0 && set["status"]["replicas"].as_u64().unwrap_or(0) == 0,
    )?;
    ok(format!(
        "after {}s {CODER} is Sleeping with no replica, status.sleep.since is {}, and Ready is False with the reason Sleeping",
        started.elapsed().as_secs(),
        slept["status"]["sleep"]["since"]
    ));
    Ok(())
}

fn awake(run: &Run) -> Result<()> {
    step("6. the annotation wakes it, and the run from before the sleep is intact");
    let home = run.home();
    let service = format!("agentservice/{CODER}");
    let seen = home.read(&service)?["status"]["sleep"]["wakeAtSeen"].take();
    // A value that the operator has not seen is a wake.
    let wake_at = "2099-01-01T00:00:00Z";
    ensure!(seen != wake_at, "the operator has seen {wake_at} already");
    home.kubectl(&[
        "annotate",
        &service,
        &format!("{WAKE_AT}={wake_at}"),
        "--overwrite",
    ])?;
    let waking = until(
        limit("WAKE_TIMEOUT_SECS"),
        secs(1),
        "the coder to wake",
        || {
            let object = home.read(&service)?;
            ensure!(
                is_waking(&object),
                "its status is {}",
                object["status"]["sleep"]
            );
            Ok(object)
        },
    )?;
    let awake = |object: &Value| object["status"]["state"] == "Ready";
    let ready = home.await_object(&service, limit("WAKE_TIMEOUT_SECS"), "to be Ready", awake)?;
    ensure!(
        ready["metadata"]["annotations"][WAKE_AT] == wake_at,
        "the operator changed the annotation, which is not its own: {}",
        ready["metadata"]["annotations"]
    );
    let pod = format!("pod/{CODER}-0");
    home.kubectl(&["wait", &pod, "--for=condition=Ready", "--timeout=180s"])?;
    ok(format!(
        "it was Waking (cause Request, since {}) and is Ready again; the annotation is as it was set",
        waking["status"]["sleep"]["waking"]["since"]
    ));
    Ok(())
}

fn intact(agent: &Agent, task: &str) -> Result<()> {
    agent.task(task)?.is("COMPLETED")?;
    let asked = turns(&agent.journal(MODEL)?, |entry| entry["run"] == "a");
    ensure!(
        asked == [1, 2, 3],
        "the model was asked the turns {asked:?} of the run, not 1, 2 and 3"
    );
    ok(
        "the task from before the sleep is COMPLETED after it, and the model was asked each of its three turns once",
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::adam::names;
    use super::*;

    #[test]
    fn the_files_name_what_the_test_makes() {
        let name = |name: &str| format!("name: {name}");
        names(
            "sleep.yaml",
            &[
                &name(CODER),
                &name(SECRETS),
                &name(LEDGER),
                "key: sleep-uri",
                "key: A2A_BEARER_TOKENS",
                "key: MODEL_API_KEY",
                "key: GITHUB_TOKEN",
                &format!("value: http://{MODEL}:8080/v1"),
            ],
        );
        names(
            "sleep-support.yaml",
            &[
                &name(MODEL),
                &name("e2e-postgres"),
                &name("e2e-model-script"),
                "value: sleep",
            ],
        );
        names(
            "sleep.values.yaml",
            &[
                &name(BEARER),
                &format!("kubernetes.io/metadata.name: {NAMESPACE}"),
            ],
        );
    }

    #[test]
    fn an_agent_sleeps_when_every_field_says_so() {
        let asleep = json!({"status": {
            "runtime": {"phase": "Sleeping"}, "sleep": {"since": "2026-01-01T00:00:00Z"},
            "conditions": [{"type": "Ready", "status": "False", "reason": "Sleeping"}],
        }});
        assert!(is_sleeping(&asleep));
        for (at, value) in [
            ("/status/runtime/phase", "Running"),
            ("/status/sleep/since", ""),
            ("/status/conditions/0/reason", "Other"),
        ] {
            let mut other = asleep.clone();
            *other.pointer_mut(at).unwrap() = json!(value);
            assert!(!is_sleeping(&other), "{at}");
        }
    }

    #[test]
    fn a_wake_by_the_annotation_has_the_cause_request() {
        let waking = |cause: &str| json!({"status": {"runtime": {"phase": "Waking"}, "sleep": {"waking": {"since": "t", "cause": cause}}}});
        assert!(is_waking(&waking("Request")));
        assert!(!is_waking(&waking("Schedule")));
    }

    #[test]
    fn a_policy_admits_the_operator_on_the_activity_port_only_in_one_rule() {
        let peer = json!({
            "namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": NAMESPACE}},
            "podSelector": {"matchLabels": {"app.kubernetes.io/name": RELEASE}},
        });
        let policy = |rules: Value| json!({"spec": {"ingress": rules}});
        assert!(admits_the_operator(&policy(
            json!([{"from": [peer], "ports": [{"port": PORT}]}])
        )));
        assert!(!admits_the_operator(&policy(
            json!([{"from": [peer], "ports": [{"port": 8080}]}, {"from": [], "ports": [{"port": PORT}]}])
        )));
    }
}
