//! Run pods, with the REAL adam-rs coder image and a scripted model in kind: the commands of a run run in a pod of its own.
//!
//! It shows, in this order:
//!
//! - The chart without run pods makes no object of them, and gives the operator none of their rights. An agent that asks for no run pods is
//!   not touched by the upgrade that turns them on: the same objects, the same pod, the same digest.
//! - What the operator makes for a coder with run pods, and what the policy and the Roles then let its account do.
//! - The git sandbox: the coder's own git runs in a container that can read no secret, also when the repository names a program.
//! - Two runs have a pod each and see only their own files. A third waits for a slot of the quota and gets the one that is freed.
//! - The network of a run pod is closed, but for DNS and the egress proxy, which lets the hosts of its list through.
//! - An agent may stop asking for run pods, and a coder may be deleted while a run holds a pod: nothing is left.
//!
//! It does not prove: a real model or GitHub, a task that opens a pull request, OpenCode, that EVERY git command of the coder goes through
//! the sandbox (its log shows one), IPv6 egress (kind has none: no rule names a range of it), a run pod on another node than the coder's,
//! or Pod Security admission. The network checks need a network plugin that enforces NetworkPolicies, as kind's does.
//! `AAP_E2E_CNI_MAY_IGNORE_POLICIES=1` says that the cluster's does not: a connection that is not refused is a warning then.

mod end;
mod network;
mod objects;
mod pod;
mod runs;
mod sandbox;

use super::adam::{
    Agent, container, first_ready, pinned_image, supported_cluster, turns, variable,
};
use super::*;
pub(super) use pod::{RunPod, run_pods};

const NAMESPACE: &str = "aap-e2e-runpods";
const VALUES: &str = "run-pods.values.yaml";
const AGENTS: &str = "run-pods.yaml";
/// The agent with no run pods, and the one with them.
const PLAIN: &str = "e2e-plain";
pub(super) const CODER: &str = "e2e-coder";
pub(super) const MODEL: &str = "e2e-model";
/// The Secrets that run-pods.yaml names.
const SECRETS: &str = "e2e-secrets";
const APP: &str = "e2e-github-app";
const LEDGER: &str = "e2e-db-uris";
/// The PriorityClass of run pods, and the admission policy with its binding: the chart's, and the cluster's.
const CLASS: &str = "aap-operator-aap-e2e-runpods-run";
const POLICY: &str = "aap-operator-aap-e2e-runpods-run-pods";
/// The Role that the operator binds each agent's account to.
const ROLE: &str = "aap-operator-run-pods";
/// The egress proxy of the coder's run pods.
const PROXY: &str = "e2e-coder-egress";
const PROXY_URL: &str = "http://e2e-coder-egress.aap-e2e-runpods.svc:3128";
const RUN_LABEL: &str = "adam.vymalo.com/run";

pub fn run() -> Result<()> {
    throwaway_cluster(&["kubectl", "helm", "openssl"])?;
    let run = Run::new("run-pods-e2e", NAMESPACE)?;
    let test = || {
        step("0. the cluster");
        let image = pinned_image(AGENTS)?;
        supported_cluster()?;
        let keys = prepare(&run)?;
        without_run_pods(&run)?;
        let before = plain(&run, &image)?;
        upgrade(&run)?;
        // Long enough for the new operator to look at every agent once. It is asked again at the end, minutes later.
        std::thread::sleep(secs(20));
        before.still("after the upgrade", &run)?;

        let started = objects::made(&run, &image)?;
        objects::guarded(&run)?;
        let coder = coder(&run, &keys);
        sandbox::holds(&coder, &image, &keys)?;
        let waiting = {
            let a = runs::alone(&coder)?;
            runs::Waiting::start(&coder, a)?
        };
        let proxy_log = network::closed(&coder, &waiting.a.pod)?;
        waiting.finish(&coder)?;
        let sandbox_log = sandbox::log_of_the_runs(&run)?;

        let agent = Agent {
            run: &run,
            pod: format!("{PLAIN}-0"),
            bearer: &keys.bearer,
        };
        end::plain_turns_run_pods_on_and_off(&agent, &before)?;
        end::deleted_with_a_run(&coder)?;
        step("11. nothing secret, and no panic, anywhere");
        agent.journal(MODEL)?;
        run.holds_no_secret(&[
            run.only_operator_log()?,
            run.home()
                .log(&agent.pod, "agent", "commands run in this container")?,
            log_of(&run, MODEL, "run-pods-model: listening")?,
            started,
            proxy_log,
            sandbox_log,
        ])?;
        ok(
            "no secret value and no panic is in an answer, in the model's journal, or in the log of the operator, of both agents, of the model, of the egress proxy or of the git sandbox",
        );
        Ok(())
    };
    run.go(|| test().inspect_err(|_| diagnostics(&run)))?;
    println!("\nRun pods end-to-end passed");
    Ok(())
}

pub(super) fn coder<'a>(run: &'a Run, keys: &'a Keys) -> Agent<'a> {
    Agent {
        run,
        pod: format!("{CODER}-0"),
        bearer: &keys.bearer,
    }
}

/// A part of an object is what it has to be.
fn same(what: &str, found: &Value, want: Value) -> Result<()> {
    ensure!(*found == want, "{what} is {found}, and not {want}");
    Ok(())
}

/// The values of the Secrets that a test looks for later.
pub(super) struct Keys {
    pub bearer: String,
    model: String,
    /// The key of the GitHub App, in PEM.
    app: String,
}

impl Keys {
    /// The lines of the App's key that are its own.
    fn app_lines(&self) -> impl Iterator<Item = &str> {
        self.app
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with("-----"))
    }
}

fn database(namespace: &str, name: &str) -> String {
    format!("postgres://postgres:e2e-throwaway@e2e-postgres.{namespace}.svc:5432/{name}")
}

/// The CRDs, the Secrets that run-pods.yaml names, and a Postgres.
pub(super) fn prepare(run: &Run) -> Result<Keys> {
    step("1. the CRDs, the Secrets and a Postgres");
    run.ensure_namespace(run.namespace)?;
    platform_api::crds(run)?;
    let genrsa = Cmd::new("openssl").args(["genrsa", "2048"]);
    let keys = Keys {
        bearer: run.hide(random(24)?),
        model: run.hide(format!("e2e-model-key-{}", random(16)?)),
        // The coder reads it when it starts, and never uses it.
        app: checked(&genrsa, None).context("make the key of the GitHub App")?,
    };
    keys.app_lines().for_each(|line| {
        run.hide(line.into());
    });
    let home = run.home();
    let github = run.hide(format!("e2e-github-token-{}", random(16)?));
    home.secret(
        SECRETS,
        &[
            ("A2A_BEARER_TOKENS", &keys.bearer),
            ("MODEL_API_KEY", &keys.model),
            ("GITHUB_TOKEN", &github),
        ],
    )?;
    home.secret(APP, &[("private-key.pem", &keys.app)])?;
    home.secret(
        LEDGER,
        &[
            ("coder-uri", &database(run.namespace, "coder")),
            ("plain-uri", &database(run.namespace, "plain")),
        ],
    )?;
    home.start_part(&run.manifest("run-pods-support.yaml")?, "postgres")?;
    ok("the CRDs are Established, the Secrets exist and Postgres is ready");
    Ok(keys)
}

/// The scripted model, on the coder's own image: the first pull of the cluster.
pub(super) fn start_model(run: &Run, image: &str) -> Result<()> {
    let home = run.home();
    home.script("e2e-model-script", "run-pods-model.js")?;
    let support = run.manifest_with("run-pods-support.yaml", image)?;
    home.start_part_in(&support, "model", first_ready())
}

/// Applies one of the two agents, and waits until it is Ready.
pub(super) fn start_agent(run: &Run, name: &str) -> Result<Duration> {
    let objects = run.manifest(AGENTS)?;
    let of_the_agent = |object: &Value| object["metadata"]["name"] == name;
    run.home()
        .apply_all(objects.into_iter().filter(of_the_agent))?;
    run.home().await_ready_in(name, first_ready())
}

/// The objects of run pods that the chart makes.
fn of_the_chart() -> [String; 4] {
    [
        format!("priorityclass/{CLASS}"),
        format!("validatingadmissionpolicy/{POLICY}"),
        format!("validatingadmissionpolicybinding/{POLICY}"),
        format!("role/{ROLE}"),
    ]
}

/// The objects of the egress proxy of an agent.
fn of_the_proxy(agent: &str) -> [String; 6] {
    [
        format!("deployment/{agent}-egress"),
        format!("service/{agent}-egress"),
        format!("serviceaccount/{agent}-egress"),
        format!("poddisruptionbudget/{agent}-egress"),
        format!("networkpolicy/{agent}-egress"),
        format!("configmap/{agent}-egress-allow"),
    ]
}

/// The other objects that the operator makes for an agent with run pods.
fn of_the_runs(agent: &str) -> [String; 6] {
    [
        format!("serviceaccount/{agent}"),
        format!("resourcequota/{agent}-run-pods"),
        format!("networkpolicy/{agent}-run-pods"),
        format!("rolebinding/{agent}-run-pods"),
        format!("configmap/{agent}-run-pod"),
        format!("configmap/{agent}-run-pods-policy"),
    ]
}

fn has_none(run: &Run, objects: impl IntoIterator<Item = String>) -> Result<()> {
    for object in objects {
        ensure!(run.home().find(&object)?.is_none(), "{object} is there");
    }
    Ok(())
}

fn has_no_object_of_runs(run: &Run, agent: &str) -> Result<()> {
    has_none(run, of_the_runs(agent))?;
    has_none(run, of_the_proxy(agent))
}

/// The operator's file, and whether it names run pods.
fn names_run_pods(run: &Run) -> Result<bool> {
    let file = run.operator_file()?;
    ensure!(
        file.lines().any(|line| line == "version: 1"),
        "the operator's file has no line 'version: 1'"
    );
    Ok(file.lines().any(|line| line == "runPods:"))
}

pub(super) fn operator_is_ready(run: &Run) -> Result<()> {
    let deployment = run.home().read(&format!("deployment/{RELEASE}"))?;
    ensure!(
        deployment["status"]["readyReplicas"] == 1,
        "the operator has no ready replica"
    );
    Ok(())
}

fn without_run_pods(run: &Run) -> Result<()> {
    step("1b. the operator's chart WITHOUT run pods");
    run.install(VALUES, &["--set", "runPods.enabled=false"])?;
    operator_is_ready(run)?;
    has_none(run, of_the_chart()).context("with run pods off")?;
    ensure!(
        !names_run_pods(run)?,
        "the operator's file names run pods with run pods off"
    );
    run.may(&[
        (&["create", "serviceaccounts"], false),
        (&["create", "resourcequotas"], false),
        (&["create", "rolebindings"], false),
        (&["delete", "pods"], false),
        (&["create", "pods"], false),
        (&["get", "secrets"], false),
    ])?;
    ok(
        "with run pods off there is no PriorityClass, policy or Role of them, the operator's file does not name them, and the operator may not make an account, a quota, a binding or a pod, delete a pod or read a Secret",
    );
    Ok(())
}

/// What an agent is, as far as an upgrade could change it.
#[derive(Debug, PartialEq)]
struct Standing {
    objects: Vec<String>,
    pod: Value,
    started: Value,
    restarts: Value,
    generation: Value,
    digest: Value,
}

const DIGEST: &str = "agents.vymalo.com/config-digest";

impl Standing {
    /// Of the agent without run pods.
    fn read(run: &Run) -> Result<Self> {
        let pod = run.home().read(&format!("pod/{PLAIN}-0"))?;
        let set = run.home().read(&format!("statefulset/{PLAIN}"))?;
        let agent = list(&pod["status"]["containerStatuses"])
            .find(|container| container["name"] == "agent")
            .context("the pod says nothing of its container")?;
        let standing = Self {
            objects: owned(run, PLAIN)?,
            pod: pod["metadata"]["uid"].clone(),
            started: pod["status"]["startTime"].clone(),
            restarts: agent["restartCount"].clone(),
            generation: set["metadata"]["generation"].clone(),
            digest: set["metadata"]["annotations"][DIGEST].clone(),
        };
        ensure!(
            standing.digest.is_string()
                && pod["metadata"]["annotations"][DIGEST] == standing.digest,
            "the config digest of {PLAIN}'s pod is not that of its StatefulSet, {}",
            standing.digest
        );
        Ok(standing)
    }

    fn still(&self, when: &str, run: &Run) -> Result<()> {
        let now = Self::read(run)?;
        ensure!(
            now == *self,
            "{PLAIN} is not what it was before the upgrade ({when}): it was {self:?}, and is {now:?}"
        );
        let service = run.home().read(&format!("agentservice/{PLAIN}"))?;
        ensure!(
            service["status"]["state"] == "Ready",
            "{PLAIN} is not Ready ({when})"
        );
        ok(format!(
            "{PLAIN} is what it was before the upgrade ({when}): its objects, its pod, its StatefulSet and its config digest"
        ));
        Ok(())
    }
}

/// The objects with the label of an agent, but for its pods.
fn owned(run: &Run, agent: &str) -> Result<Vec<String>> {
    const KINDS: &str = "configmaps,serviceaccounts,services,statefulsets,deployments,resourcequotas,networkpolicies,rolebindings,persistentvolumeclaims,poddisruptionbudgets";
    let selector = format!("app.kubernetes.io/instance={agent}");
    let names = run
        .home()
        .kubectl(&["get", KINDS, "-l", &selector, "-o", "name"])?;
    let mut names: Vec<_> = names.lines().map(String::from).collect();
    names.sort_unstable();
    Ok(names)
}

/// The pod template of an agent with no run pods has nothing of the git sandbox: no socket, no scratch directory and no token.
fn has_no_sandbox(run: &Run) -> Result<()> {
    let set = run.home().read(&format!("statefulset/{PLAIN}"))?;
    let pod = &set["spec"]["template"]["spec"];
    let containers = || list(&pod["containers"]).chain(list(&pod["initContainers"]));
    let nothing = pod["automountServiceAccountToken"] == false
        && pod["serviceAccountName"]
            .as_str()
            .unwrap_or_default()
            .is_empty()
        && !containers().any(|c| c["name"] == "git-sandbox")
        && !containers().any(|c| c["securityContext"]["readOnlyRootFilesystem"] == true)
        && !containers()
            .flat_map(|c| list(&c["env"]))
            .filter_map(|variable| variable["name"].as_str())
            .any(|name| name.starts_with("GIT_SANDBOX"))
        && !list(&pod["volumes"])
            .any(|volume| volume["projected"].is_object() || volume["emptyDir"].is_object());
    ensure!(
        nothing,
        "{PLAIN} has no run pods, and has a git sandbox, its socket, an account's credentials or a scratch directory: {pod}"
    );
    Ok(())
}

fn plain(run: &Run, image: &str) -> Result<Standing> {
    step("2. the scripted model, and a coder with no run pods on the real image");
    start_model(run, image)?;
    let took = start_agent(run, PLAIN)?;
    let set = run.home().read(&format!("statefulset/{PLAIN}"))?;
    let agent = container(&set["spec"]["template"]["spec"], "agent")?;
    same("the image of the agent", &agent["image"], json!(image))?;
    has_no_object_of_runs(run, PLAIN)?;
    has_no_sandbox(run)?;
    let standing = Standing::read(run)?;
    ensure!(!standing.objects.is_empty(), "{PLAIN} owns no object");
    ok(format!(
        "{PLAIN} is Ready after {}s on {image}; it has no object of run pods, no git sandbox and no token, and owns {}",
        took.as_secs(),
        standing.objects.join(" ")
    ));
    Ok(standing)
}

fn upgrade(run: &Run) -> Result<()> {
    step("3. the upgrade: the same chart with run pods on");
    // First the nodes: a pod that is pinned to a type which no node has is never scheduled.
    run.label_nodes()?;
    run.install(VALUES, &[])?;
    operator_is_ready(run)?;
    ensure!(
        names_run_pods(run)?,
        "the operator's file does not name run pods with run pods on"
    );
    let home = run.home();
    let [class, policy, binding, role] = of_the_chart();
    let class = home.read(&class)?;
    same("the value of the class", &class["value"], json!(0))?;
    same("its preemption", &class["preemptionPolicy"], json!("Never"))?;
    let binding = home.read(&binding)?["spec"].take();
    same(
        "the policy of the binding",
        &binding["policyName"],
        json!(POLICY),
    )?;
    same(
        "its actions",
        &binding["validationActions"],
        json!(["Deny"]),
    )?;
    same(
        "what it does with no parameters",
        &binding["paramRef"]["parameterNotFoundAction"],
        json!("Allow"),
    )?;
    same(
        "the namespaces of the binding",
        &binding["matchResources"]["namespaceSelector"]["matchExpressions"],
        json!([{"key": "kubernetes.io/metadata.name", "operator": "In", "values": [NAMESPACE]}]),
    )?;
    type_checked(home, &policy)?;
    let mut rules: Vec<_> = list(&home.read(&role)?["rules"])
        .map(|rule| (words(&rule["resources"]), words(&rule["verbs"])))
        .collect();
    rules.sort_unstable();
    ensure!(
        rules
            == [
                ("pods".into(), "create delete get list watch".into()),
                ("pods/exec".into(), "create get".to_string()),
            ],
        "the Role of run pods holds {rules:?}"
    );
    ok(
        "the PriorityClass (0, never preempting), the admission policy, its binding (Deny, here alone) and the Role (pods and pods/exec, nothing else) exist",
    );

    let role = format!("roles.rbac.authorization.k8s.io/{ROLE}");
    let own = format!("roles.rbac.authorization.k8s.io/{RELEASE}");
    run.may(&[
        (&["create", "serviceaccounts"], true),
        (&["patch", "serviceaccounts"], true),
        (&["create", "resourcequotas"], true),
        (&["create", "rolebindings"], true),
        (&["delete", "pods"], true),
        (&["bind", &role], true),
        (&["create", "pods"], false),
        (&["create", "pods", "--subresource=exec"], false),
        (&["get", "pods", "--subresource=exec"], false),
        (&["get", "secrets"], false),
        (&["list", "secrets"], false),
        (&["create", "secrets"], false),
        (&["create", "roles"], false),
        (&["escalate", "roles"], false),
        (&["bind", &own], false),
        (
            &[
                "create",
                "validatingadmissionpolicies.admissionregistration.k8s.io",
            ],
            false,
        ),
        (&["create", "priorityclasses.scheduling.k8s.io"], false),
    ])?;
    ok(format!(
        "the operator may make an account, a quota and a binding, delete pods and bind {ROLE}; it may not make a pod, exec, touch a Secret, make a Role, escalate or bind another"
    ));
    Ok(())
}

/// Words of a list, in the order of the alphabet.
fn words(value: &Value) -> String {
    let mut words: Vec<_> = list(value).filter_map(Value::as_str).collect();
    words.sort_unstable();
    words.join(" ")
}

/// The API server checks the types of the policy's CEL after it is made: a warning is a mistake of the chart.
fn type_checked(home: Place, policy: &str) -> Result<()> {
    let looked = until(secs(60), POLL, "the policy to be type-checked", || {
        let policy = home.read(policy)?;
        ensure!(
            policy["status"]["observedGeneration"].is_number(),
            "its status says nothing yet"
        );
        Ok(policy)
    });
    match looked {
        Ok(policy) => {
            let warnings = &policy["status"]["typeChecking"]["expressionWarnings"];
            ensure!(
                list(warnings).next().is_none(),
                "the admission policy has type-checking warnings: {warnings}"
            );
            ok("the API server type-checked the policy and warns of nothing");
        }
        Err(err) => println!("::warning::{err:#}: 'no warning' is not shown"),
    }
    Ok(())
}

/// For whoever reads a failure: the agents, the run pods, the proxy and the model.
pub(super) fn diagnostics(run: &Run) {
    let agent = |name: &str, container: &str| {
        let pod = format!("{name}-0");
        ["logs", &pod, "-c", container, "--tail=100"].map(String::from)
    };
    let of = |selector: String, what: &str| [what, "-l", &selector].map(String::from).to_vec();
    let mut shown = vec![
        agent(CODER, "agent").to_vec(),
        agent(CODER, "git-sandbox").to_vec(),
        agent(PLAIN, "agent").to_vec(),
        ["logs", "deployment/e2e-model", "--tail=30"]
            .map(String::from)
            .to_vec(),
        ["describe", "pod", &format!("{CODER}-0")]
            .map(String::from)
            .to_vec(),
        ["describe", "resourcequotas,networkpolicies"]
            .map(String::from)
            .to_vec(),
        of(RUN_LABEL.into(), "describe pods"),
        of(
            "app.kubernetes.io/component=egress-proxy".into(),
            "logs --prefix --tail=60",
        ),
    ];
    for args in &mut shown {
        let args: Vec<_> = args.iter().flat_map(|arg| arg.split(' ')).collect();
        let said = kubectl(&[&["-n", run.namespace], &args[..]].concat()).capture();
        let said = said.map_or_else(|err| format!("{err:#}"), |(_, out, err)| out + &err);
        println!(
            "::group::{}\n{}\n::endgroup::",
            args.join(" "),
            run.redact(&said)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::adam::{fixture, names};
    use super::*;

    #[test]
    fn the_files_name_what_the_test_makes() {
        let name = |name: &str| format!("name: {name}");
        names(
            AGENTS,
            &[
                &name(PLAIN),
                &name(CODER),
                &name(SECRETS),
                &name(APP),
                &name(LEDGER),
                "key: coder-uri",
                "key: plain-uri",
                "key: A2A_BEARER_TOKENS",
                "key: MODEL_API_KEY",
                "key: GITHUB_TOKEN",
                "key: private-key.pem",
            ],
        );
        assert!(fixture(AGENTS).contains(&format!("value: http://{MODEL}:8080/v1")));
        names(
            "run-pods-support.yaml",
            &[
                &name(MODEL),
                &name("e2e-postgres"),
                &name("e2e-model-script"),
                "value: coder",
                "CREATE DATABASE plain;",
                "image: __CODER_IMAGE__",
            ],
        );
        names(
            VALUES,
            &[
                &format!("labelKey: {}", NODE_TYPE.0),
                &format!("admitted: [{}]", NODE_TYPE.1),
                "pods: 2",
            ],
        );
    }

    #[test]
    fn the_names_of_the_cluster_follow_the_namespace() {
        assert_eq!(CLASS, format!("{RELEASE}-{NAMESPACE}-run"));
        assert_eq!(POLICY, format!("{RELEASE}-{NAMESPACE}-run-pods"));
        assert_eq!(ROLE, format!("{RELEASE}-run-pods"));
        assert_eq!(PROXY, format!("{CODER}-egress"));
        assert_eq!(PROXY_URL, format!("http://{PROXY}.{NAMESPACE}.svc:3128"));
    }

    #[test]
    fn the_words_of_a_list_are_sorted() {
        assert_eq!(words(&json!(["get", "create"])), "create get");
        assert_eq!(words(&Value::Null), "");
    }
}
