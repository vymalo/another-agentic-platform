//! The kind end-to-end of the pod-minute meter (ANR-1447): the operator, installed from its chart with `metering.enabled` and run pods on
//! with ONE admitted node type, meters a run pod's whole minutes. It sends one usage line for each minute to an OpenTelemetry Collector,
//! for the account that the orchestrator's broker names for the run. The broker and the collector are stubs on this machine
//! (tests/e2e/meter-stubs.mjs): the real broker is the system's, and the real collector is the deployment's.
//!
//! The run pod (tests/e2e/meter-run.yaml) is one that the coder would have made. It sleeps for 90 s: a whole minute and the minute of its
//! end.
//!
//! What it does NOT prove:
//!
//! - the real broker, or how a real collector handles OTLP/HTTP beyond accepting the JSON (the `debug` exporter is chain-e2e's).
//! - an agent's own pod: its account is the AgentService's (AD-073).
//! - a pod that vanishes before its minutes are acknowledged (the tombstones, ANR-1198, are in the tests of `aap-controller`).
//! - a second replica and the leader gate (K7b), a collector that is down or slow (the sink's own tests), and TLS to either peer.
//! - how a deployment enforces its NetworkPolicy. (kindnet enforces the operator's here: with a wrong rule it would not reach the stubs.)
//!
//! It needs kubectl, helm, curl, node and docker (the last for this machine's address, unless `AAP_TEST_HOST_ADDR` gives it), and a kind
//! cluster that has the operator image (`OPERATOR_IMAGE_*`, by default `operator:smoke`) and the stand-in (`aap-stub:ci`).

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

use super::{
    Background, NODE_TYPE, POLL, RELEASE, Run, checked, head, host_address, http, ok, random, secs,
    step, throwaway_cluster, until,
};
use crate::cluster::kubectl;
use crate::util::{Cmd, root};

const NAMESPACE: &str = "aap-e2e-meter";
/// The agent's service, the run and the run pod of meter-run.yaml.
const SERVICE: &str = "e2e-meter";
const RUN_ID: &str = "e2e-meter-run-1";
const POD: &str = "e2e-meter-run";
/// What the stub broker answers. It may be in that answer and in the usage lines, and in no log.
const ACCOUNT: &str = "acct-e2e";
/// The Secret of the broker's bearer (metering.broker.tokenSecret of meter.values.yaml).
const BROKER_SECRET: &str = "meter-broker-token";
/// The pod runs for 90 s, the meter's period is 5 s and the sink's batch waits 5 s.
const WAIT: Duration = secs(180);

const EVENTS: &str = "aap_meter_events_total";
const QUEUED: &str = "aap_meter_sink_queued_total";
const SENT: &str = "aap_meter_sink_sent_total";
const RETRIES: &str = "aap_meter_sink_retries_total";
/// The other series of the sink, and what a value above zero means at the end.
const TROUBLE: [(&str, &str); 6] = [
    ("aap_meter_sink_queue_depth", "the sink still holds events"),
    (
        "aap_meter_sink_retrying_secs",
        "the sink is retrying: the collector is not being reached",
    ),
    (
        "aap_meter_sink_refused_total",
        "the collector refused an event for good",
    ),
    (
        "aap_meter_sink_dropped_queue_full_total",
        "the sink dropped an event because its queue was full",
    ),
    (
        "aap_meter_sink_unsent_at_shutdown_total",
        "the sink gave up an event at a shutdown",
    ),
    (
        "aap_meter_sink_outcomes_dropped_total",
        "the meter did not drain the collector's acknowledgements",
    ),
];

pub fn run() -> Result<()> {
    step("0. what the test needs");
    let context = throwaway_cluster(&["kubectl", "helm", "curl", "node"])?;
    let host = host_address()?;
    ok(format!(
        "kubectl's context is {context}; everything lives in {NAMESPACE}, and pods reach this machine at {host}"
    ));
    let mut run = Run::new("meter-e2e", NAMESPACE)?;
    let bearer = run.hide(random(24)?);
    run.hide(ACCOUNT.into());
    run.go(|| {
        let stubs = Stubs::start(&run, &host, &bearer)?;
        let test = || {
            stubs.answer(&bearer)?;
            let file = install(&run, &stubs, &bearer)?;
            let metrics = Metrics::forward(&run)?;
            run_pod(&run, &metrics)?;
            the_line(&stubs)?;
            let last = delivered(&metrics)?;
            nothing_leaked(&run, &stubs, &[file, last])
        };
        test().inspect_err(|_| {
            let log = stubs.process.printed().unwrap_or_default();
            println!("::group::the stubs\n{}\n::endgroup::", run.redact(&log));
        })
    })?;
    println!("\nPod-minute meter end-to-end passed");
    Ok(())
}

/// The broker and the collector, one process on two ports that the kernel picks.
struct Stubs {
    process: Background,
    /// The files with the bodies that the collector received.
    bodies: std::path::PathBuf,
    /// This machine, as the pods reach it.
    host: String,
    broker: u16,
    collector: u16,
}

impl Stubs {
    fn start(run: &Run, host: &str, bearer: &str) -> Result<Self> {
        step("1. the stub broker and the stub collector, on this machine");
        let bodies = run.work.path().join("collector");
        let process = Cmd::new("node")
            .arg(root().join("deploy/operator/tests/e2e/meter-stubs.mjs"))
            .env("METER_STUB_DIR", &bodies)
            .env("METER_BROKER_TOKEN", bearer)
            .env("METER_BROKER_ACCOUNT", ACCOUNT)
            .background(&run.work.path().join("stubs.log"))?;
        let (broker, collector) = until(secs(30), secs(1), "the stubs to listen", || {
            let log = process.printed()?;
            port_of(&log, "broker")
                .zip(port_of(&log, "collector"))
                .filter(|_| log.lines().any(|line| line == "meter-stubs: ready"))
                .with_context(|| format!("they said: {log}"))
        })?;
        Ok(Self {
            process,
            bodies,
            host: host.into(),
            broker,
            collector,
        })
    }

    fn url(&self, port: u16) -> String {
        format!("http://{}:{port}", self.host)
    }

    /// The controls, from this machine: each stub answers as the real one does, and no answer holds the bearer.
    fn answer(&self, bearer: &str) -> Result<()> {
        let account = format!("{}{}", self.url(self.broker), account_path());
        let header = format!("Authorization: Bearer {bearer}");
        let (status, body) = http(&["-H", &header, &account])?;
        ensure!(
            status == 200 && serde_json::from_str::<Value>(&body)? == json!({"accountId": ACCOUNT}),
            "the stub broker answers {status} to its bearer, or not the account it was told"
        );
        for other in [&[][..], &["-H", "Authorization: Bearer not-the-token"]] {
            let (status, body) = http(&[other, &[&account]].concat())?;
            ensure!(
                status == 404 && serde_json::from_str::<Value>(&body)?["code"] == "run_not_bound",
                "the stub broker answers {status} to a caller without its bearer, not 404 run_not_bound: {body}"
            );
        }
        // The collector keeps this body like any other: no line is in it.
        let logs = format!("{}/v1/logs", self.url(self.collector));
        let (status, body) = http(&[
            "-H",
            "Content-Type: application/json",
            "--data",
            "{}",
            &logs,
        ])?;
        ensure!(
            status == 200 && body == "{}",
            "the stub collector answers {status} to POST /v1/logs, and not the empty answer: {body}"
        );
        ok(format!(
            "the stub broker is {} (a run's account with the bearer, run_not_bound without) and the stub collector is {} (POST /v1/logs, 200 {{}})",
            self.url(self.broker),
            self.url(self.collector)
        ));
        Ok(())
    }

    /// The bodies that the collector received.
    fn received(&self) -> Result<Vec<Value>> {
        let mut bodies = Vec::new();
        for entry in std::fs::read_dir(&self.bodies)? {
            let path = entry?.path();
            // The stub writes a body under a hidden name first.
            if path.extension().is_some_and(|ext| ext == "json") {
                let body = std::fs::read(&path)?;
                bodies.push(serde_json::from_slice(&body).context("a body is not JSON")?);
            }
        }
        Ok(bodies)
    }
}

/// The path at which the broker names the account of the run.
fn account_path() -> String {
    format!("/internal/runs/{RUN_ID}/account")
}

/// The port that a stub printed.
fn port_of(log: &str, stub: &str) -> Option<u16> {
    let line = format!("meter-stubs: {stub} listening on 0.0.0.0:");
    log.lines()
        .find_map(|l| l.strip_prefix(&line))?
        .parse()
        .ok()
}

/// Installs the chart, and gives the operator's file.
fn install(run: &Run, stubs: &Stubs, bearer: &str) -> Result<String> {
    step("2. the chart: the meter on, and run pods with exactly one admitted node type");
    let (node_type, admitted) = NODE_TYPE;
    run.ensure_namespace(NAMESPACE)?;
    // The meter reads the type from the node affinity of the pod, and the scheduler needs a node that has it.
    run.label_nodes()?;
    ok(format!(
        "{NAMESPACE} is this test's, and every node is labelled {node_type}={admitted} (no node had a type of somebody else)"
    ));
    run.crds(&[
        "agentconfigs",
        "agentservices",
        "modelendpoints",
        "toolproviders",
    ])?;
    run.home().secret(BROKER_SECRET, &[("token", bearer)])?;

    let address = format!("{}/32", stubs.host);
    let (broker, collector) = (stubs.url(stubs.broker), stubs.url(stubs.collector));
    let peer = json!([{"ipBlock": {"cidr": address}}]);
    run.install(
        "meter.values.yaml",
        &[
            "--set-string",
            &format!("metering.broker.url={broker}"),
            "--set-string",
            &format!("metering.collector.endpoint={collector}"),
            "--set",
            &format!("metering.broker.port={}", stubs.broker),
            "--set",
            &format!("metering.collector.port={}", stubs.collector),
            "--set-json",
            &format!("metering.broker.to={peer}"),
            "--set-json",
            &format!("metering.collector.to={peer}"),
        ],
    )?;

    let file = run.operator_file()?;
    for line in [
        "metering:",
        "  enabled: true",
        "  source: \"aap-operator\"",
        "  periodSecs: 5",
        "  broker:",
        &format!("    url: \"{broker}\""),
        "    token:",
        "      file: /var/run/secrets/aap/metering/broker-token",
        "  collector:",
        &format!("    endpoint: \"{collector}\""),
        "runPods:",
        &format!("    labelKey: {node_type}"),
    ] {
        ensure!(
            file.lines().any(|l| l == line),
            "the operator's file has no line '{line}'"
        );
    }
    ensure!(
        admitted_types(&file) == [admitted],
        "runPods.nodeType admits {:?}, not exactly {admitted}: the meter knows no node type then",
        admitted_types(&file)
    );
    let deployment = run.home().read(&format!("deployment/{RELEASE}"))?;
    ensure!(
        mounts_the_bearer(&deployment["spec"]["template"]["spec"]),
        "the operator's pod does not mount {BROKER_SECRET}/token at /var/run/secrets/aap/metering"
    );
    let policy = run.home().read(&format!("networkpolicy/{RELEASE}"))?;
    ensure!(
        admits(&policy, &address, [stubs.broker, stubs.collector]),
        "the operator's policy does not admit DNS, and {address} on exactly the ports {} and {}: {}",
        stubs.broker,
        stubs.collector,
        policy["spec"]["egress"]
    );
    ok(format!(
        "the operator's file names the broker, the file of its bearer, the collector, the period 5 and the one node type {admitted}"
    ));
    ok(format!(
        "the operator mounts {BROKER_SECRET}/token, and its policy admits DNS and {address} on {} and {}",
        stubs.broker, stubs.collector
    ));
    Ok(file)
}

/// The entries of `runPods.nodeType.admitted` of the operator's file.
fn admitted_types(file: &str) -> Vec<&str> {
    file.lines()
        .skip_while(|line| *line != "  nodeType:")
        .skip(1)
        .take_while(|line| line.starts_with("    "))
        .filter_map(|line| line.strip_prefix("    - "))
        .collect()
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn mounts_the_bearer(pod: &Value) -> bool {
    let volume = list(&pod["volumes"]).any(|volume| {
        volume["name"] == "metering-token"
            && volume["secret"]["secretName"] == BROKER_SECRET
            && list(&volume["secret"]["items"])
                .any(|item| item["key"] == "token" && item["path"] == "broker-token")
    });
    let mount = list(&pod["containers"])
        .flat_map(|container| list(&container["volumeMounts"]))
        .any(|mount| {
            mount["name"] == "metering-token"
                && mount["mountPath"] == "/var/run/secrets/aap/metering"
                && mount["readOnly"] == true
        });
    volume && mount
}

/// The policy lets the operator reach DNS, and the address on exactly these ports, each in a rule of its own.
fn admits(policy: &Value, address: &str, ports: [u16; 2]) -> bool {
    let rules = || list(&policy["spec"]["egress"]);
    let to_address: Vec<_> = rules()
        .filter(|rule| list(&rule["to"]).any(|peer| peer["ipBlock"]["cidr"] == address))
        .collect();
    let mut admitted: Vec<_> = to_address
        .iter()
        .flat_map(|rule| list(&rule["ports"]))
        .map(|port| port["port"].as_u64())
        .collect();
    let mut wanted: Vec<_> = ports.map(|port| Some(u64::from(port))).into();
    admitted.sort_unstable();
    wanted.sort_unstable();
    let dns = rules().any(|rule| {
        list(&rule["ports"]).any(|port| port["port"] == 53)
            && list(&rule["to"]).any(|peer| {
                peer.get("ipBlock").is_none()
                    && peer["podSelector"]["matchLabels"]["k8s-app"] == "kube-dns"
            })
    });
    to_address.len() == 2 && admitted == wanted && dns
}

/// The operator's `/metrics`, through a port-forward: that does not use the pod's network, whose policy admits nobody.
struct Metrics {
    url: String,
    _forward: Background,
}

impl Metrics {
    fn forward(run: &Run) -> Result<Self> {
        let deployment = format!("deployment/{RELEASE}");
        let forward = kubectl(&["-n", NAMESPACE, "port-forward", &deployment, ":9090"])
            .background(&run.work.path().join("forward.log"))?;
        let port = until(secs(30), secs(1), "kubectl port-forward to start", || {
            let log = forward.printed()?;
            forwarded(&log).with_context(|| format!("it said: {log}"))
        })?;
        Ok(Self {
            url: format!("http://127.0.0.1:{port}/metrics"),
            _forward: forward,
        })
    }

    /// The text of the page, and its series without labels.
    fn read(&self) -> Result<(String, BTreeMap<String, f64>)> {
        let (status, page) = http(&[&self.url])?;
        ensure!(status == 200, "the operator's /metrics answers {status}");
        let found = series(&page);
        for name in [QUEUED, SENT, RETRIES]
            .into_iter()
            .chain(TROUBLE.map(|(name, _)| name))
        {
            ensure!(
                found.contains_key(name),
                "the operator's /metrics has no {name} with the meter on"
            );
        }
        Ok((page, found))
    }
}

/// The local port that kubectl picked.
fn forwarded(log: &str) -> Option<u16> {
    log.lines()
        .find_map(|line| {
            line.strip_prefix("Forwarding from 127.0.0.1:")?
                .strip_suffix(" -> 9090")
        })?
        .parse()
        .ok()
}

fn series(page: &str) -> BTreeMap<String, f64> {
    page.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let (name, value) = line.split_once(' ')?;
            Some((name.to_string(), value.trim().parse().ok()?))
        })
        .collect()
}

fn run_pod(run: &Run, metrics: &Metrics) -> Result<()> {
    step("3. the run pod, and the whole minute it runs");
    let (_, before) = metrics.read()?;
    ensure!(
        !before.contains_key(EVENTS),
        "the meter had already sent an event before the run pod: something else in the namespace is metered"
    );
    ok(format!(
        "with no run pod yet, /metrics holds the nine aap_meter_sink_* series and no {EVENTS}"
    ));
    let fixture = root().join("deploy/operator/tests/e2e/meter-run.yaml");
    let read = kubectl(&["create", "--dry-run=client", "-o", "json", "-f"]).arg(fixture);
    run.home()
        .apply(serde_json::from_str(&checked(&read, None)?)?)?;
    let pod = until(WAIT, POLL, "the run pod to end", || {
        let pod = run.home().read(&format!("pod/{POD}"))?;
        let status = &pod["status"];
        ensure!(
            status["phase"] == "Succeeded",
            "it is {}: {} {}",
            status["phase"],
            status["conditions"],
            status["containerStatuses"]
        );
        Ok(pod)
    })?;
    is_the_metered_pod(&pod).with_context(|| {
        format!(
            "the pod is not the one the meter reads: {} {}",
            pod["metadata"], pod["spec"]
        )
    })?;
    let ran = ran_for(&pod).context("the container of the run pod reports no start and finish")?;
    ensure!(ran >= 60, "the run pod ran for {ran}s, not a whole minute");
    ok(format!(
        "the run pod {POD} is Succeeded after {ran}s, with the coder's labels, the run id {RUN_ID}, the size weight 1 and the admitted node type"
    ));
    // The first minute is over at 60 s, and the minute in which the pod ends counts as soon as the pod is over.
    until(WAIT, POLL, "the meter to count both minutes", || {
        let (_, now) = metrics.read()?;
        let events = now.get(EVENTS).copied().unwrap_or(0.0);
        ensure!(events >= 2.0, "{EVENTS} is {events}");
        Ok(())
    })
}

/// What the API server kept of the pod is what the meter reads: its identity, its weight and its node type.
fn is_the_metered_pod(pod: &Value) -> Result<()> {
    let labels = &pod["metadata"]["labels"];
    for (label, want) in [
        ("app.kubernetes.io/managed-by", "adam-agent"),
        ("app.kubernetes.io/component", "run"),
        ("app.kubernetes.io/instance", SERVICE),
        ("app.kubernetes.io/name", POD),
        ("adam.vymalo.com/run", "0123456789ab"),
    ] {
        ensure!(labels[label] == want, "the label {label} is not {want}");
    }
    let annotations = &pod["metadata"]["annotations"];
    ensure!(
        annotations["adam.vymalo.com/run-id"] == RUN_ID,
        "it is not of the run {RUN_ID}"
    );
    ensure!(
        annotations["agents.vymalo.com/size-weight"] == "1",
        "its size weight is not 1"
    );
    let container = &pod["spec"]["containers"][0];
    ensure!(
        container["command"] == json!(["sleep", "90"]) && container["image"] == "aap-stub:ci",
        "it does not run `sleep 90` on the stand-in"
    );
    let (key, value) = NODE_TYPE;
    let terms = &pod["spec"]["affinity"]["nodeAffinity"]["requiredDuringSchedulingIgnoredDuringExecution"]
        ["nodeSelectorTerms"];
    let in_every_term = list(terms).all(|term| {
        list(&term["matchExpressions"])
            .any(|e| *e == json!({"key": key, "operator": "In", "values": [value]}))
    });
    ensure!(
        list(terms).next().is_some() && in_every_term,
        "it does not require a node of the type {value}"
    );
    Ok(())
}

/// How many seconds the container of the run pod ran.
fn ran_for(pod: &Value) -> Option<i64> {
    let ended = list(&pod["status"]["containerStatuses"])
        .find(|container| container["name"] == "run")?["state"]["terminated"]
        .clone();
    let second_of_day = |key: &str| {
        let time = ended[key].as_str()?.split_once('T')?.1.strip_suffix('Z')?;
        time.split(':')
            .try_fold(0, |sum, part| Some(sum * 60 + part.parse::<i64>().ok()?))
    };
    // Both are in UTC, and the pod does not live for a day.
    Some((second_of_day("finishedAt")? - second_of_day("startedAt")?).rem_euclid(86400))
}

/// Whether a log record is a minute of the run pod, for the account that the broker named.
fn is_a_minute(record: &Value) -> bool {
    let attributes: BTreeMap<_, _> = list(&record["attributes"])
        .filter_map(|attribute| {
            let value = &attribute["value"];
            // OTLP writes a 64-bit integer as a JSON string.
            let text = value["stringValue"]
                .as_str()
                .or_else(|| value["intValue"].as_str())?;
            Some((attribute["key"].as_str()?, text))
        })
        .collect();
    [
        ("type", "com.vymalo.agents.pod-minute.v1"),
        ("subject", ACCOUNT),
        // The size weight 1, in quarters.
        ("weightQuarters", "4"),
        ("nodeType", NODE_TYPE.1),
        ("podKind", "run"),
        ("run", RUN_ID),
        ("agentService", SERVICE),
    ]
    .iter()
    .all(|(key, want)| attributes.get(key) == Some(want))
}

fn the_line(stubs: &Stubs) -> Result<()> {
    step("4. the line at the stub collector");
    let lines = until(
        WAIT,
        POLL,
        "a line of the run at the stub collector",
        || {
            let bodies = stubs.received()?;
            let lines = bodies
                .iter()
                .flat_map(|body| list(&body["resourceLogs"]))
                .flat_map(|resource| list(&resource["scopeLogs"]))
                .flat_map(|scope| list(&scope["logRecords"]))
                .filter(|record| is_a_minute(record))
                .count();
            ensure!(lines > 0, "none of its {} bodies holds one", bodies.len());
            Ok(lines)
        },
    )?;
    ok(format!(
        "{lines} line(s) reached the stub collector: the broker's account, weightQuarters 4, nodeType {}, podKind run, run {RUN_ID} and service {SERVICE}",
        NODE_TYPE.1
    ));
    let log = stubs.process.printed()?;
    // The first of each is the control of step 1.
    let asked = format!("meter-stubs: broker GET {} 200", account_path());
    for call in [&asked[..], "meter-stubs: collector POST /v1/logs 200"] {
        let times = log.lines().filter(|line| line.starts_with(call)).count();
        ensure!(
            times >= 2,
            "the operator never called a stub: its log has '{call}' {times} times, and one is the control"
        );
    }
    ok(
        "the broker answered at the run's own path, and the collector took the sink's POST /v1/logs",
    );
    Ok(())
}

/// The sink's series at the end, and the page they are on.
fn delivered(metrics: &Metrics) -> Result<String> {
    step("5. the operator's /metrics: the nine sink series, and the events");
    let (page, last) = until(secs(60), POLL, "the sink to deliver everything", || {
        let (page, now) = metrics.read()?;
        ensure!(now[TROUBLE[0].0] == 0.0, "{}", TROUBLE[0].1);
        Ok((page, now))
    })?;
    for (name, what) in TROUBLE {
        ensure!(last[name] == 0.0, "{what}: {name} is {}", last[name]);
    }
    let events = last.get(EVENTS).copied().unwrap_or(0.0);
    for (name, count) in [(EVENTS, events), (QUEUED, last[QUEUED]), (SENT, last[SENT])] {
        ensure!(
            count >= 2.0,
            "{name} is {count}, not the two minutes of a pod that runs for 90 s"
        );
    }
    ok(format!(
        "queued {}, sent {}, {} sent again, nothing held, refused or dropped; {EVENTS} went from nothing to {events}",
        last[QUEUED], last[SENT], last[RETRIES]
    ));
    Ok(page)
}

fn nothing_leaked(run: &Run, stubs: &Stubs, texts: &[String]) -> Result<()> {
    step("6. no bearer and no account in any log, in /metrics or in the operator's file");
    let pod_log = run.home().kubectl(&["logs", &format!("pod/{POD}")])?;
    if !pod_log.is_empty() {
        bail!(
            "`sleep 90` prints nothing, and the run pod's log holds: {}",
            head(&pod_log, 400)
        );
    }
    let logs = [run.only_operator_log()?, stubs.process.printed()?];
    for text in logs.iter().chain(texts) {
        ensure!(!text.is_empty(), "a text to scan is empty");
        ensure!(
            !run.holds_a_secret(text),
            "the broker's bearer or the account is in a log, in /metrics or in the operator's file"
        );
    }
    ok(
        "the bearer and the account are in neither the operator's log, the stubs' log, /metrics nor the operator's file; the run pod printed nothing",
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ports_are_read_from_what_was_printed() {
        let log = "meter-stubs: broker listening on 0.0.0.0:41\nmeter-stubs: collector listening on 0.0.0.0:42\n";
        assert_eq!(port_of(log, "broker"), Some(41));
        assert_eq!(port_of(log, "collector"), Some(42));
        assert_eq!(port_of("", "broker"), None);
        let log = "Forwarding from 127.0.0.1:43 -> 9090\nForwarding from [::1]:43 -> 9090\n";
        assert_eq!(forwarded(log), Some(43));
    }

    #[test]
    fn the_admitted_types_end_with_their_block() {
        let file = "runPods:\n  nodeType:\n    admitted:\n    - a\n    - b\n    labelKey: k\n  other:\n    - c\n";
        assert_eq!(admitted_types(file), ["a", "b"]);
    }

    #[test]
    fn a_series_with_labels_or_a_comment_is_not_a_plain_one() {
        let found = series("# TYPE a counter\na 2\nb{x=\"y\"} 3\n");
        assert_eq!(found.get("a"), Some(&2.0));
        assert!(!found.contains_key("b"));
    }

    #[test]
    fn a_run_over_midnight_has_its_length() {
        let pod = json!({"status": {"containerStatuses": [{"name": "run", "state": {"terminated": {
            "startedAt": "2026-12-24T23:59:30Z", "finishedAt": "2026-12-25T00:01:00Z",
        }}}]}});
        assert_eq!(ran_for(&pod), Some(90));
        assert_eq!(ran_for(&json!({})), None);
    }

    #[test]
    fn a_line_of_another_account_weight_or_pod_is_not_the_line() {
        let record = |changed: Option<usize>| {
            let mut attributes = json!([
                {"key": "type", "value": {"stringValue": "com.vymalo.agents.pod-minute.v1"}},
                {"key": "subject", "value": {"stringValue": ACCOUNT}},
                {"key": "weightQuarters", "value": {"intValue": "4"}},
                {"key": "nodeType", "value": {"stringValue": "standard"}},
                {"key": "podKind", "value": {"stringValue": "run"}},
                {"key": "run", "value": {"stringValue": RUN_ID}},
                {"key": "agentService", "value": {"stringValue": SERVICE}},
            ]);
            if let Some(at) = changed {
                attributes[at]["value"] = json!({"stringValue": "another"});
            }
            json!({"attributes": attributes})
        };
        assert!(is_a_minute(&record(None)));
        for at in 0..7 {
            assert!(!is_a_minute(&record(Some(at))), "attribute {at}");
        }
    }

    #[test]
    fn a_policy_that_admits_more_or_less_is_refused() {
        let to = |port: u16| json!({"to": [{"ipBlock": {"cidr": "10.0.0.1/32"}}], "ports": [{"port": port}]});
        let dns = json!({"to": [{"podSelector": {"matchLabels": {"k8s-app": "kube-dns"}}}], "ports": [{"port": 53}]});
        let holds =
            |rules: &[&Value]| admits(&json!({"spec": {"egress": rules}}), "10.0.0.1/32", [2, 1]);
        assert!(holds(&[&dns, &to(1), &to(2)]));
        assert!(!holds(&[&to(1), &to(2)]));
        assert!(!holds(&[&dns, &to(1)]));
        assert!(!holds(&[&dns, &to(1), &to(3)]));
        assert!(!holds(&[&dns, &to(1), &to(2), &to(3)]));
    }
}
