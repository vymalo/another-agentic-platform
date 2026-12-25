//! What the operator makes for a coder with run pods, and what the policy and the Roles then let the coder's account do.

use super::pod::{is_pinned, template};
use super::*;

/// The parameters of the admission policy for this agent.
const PARAMETERS: &str = "configmap/e2e-coder-run-pods-policy";

/// Starts the coder, and reads the objects of its run pods. Gives the coder's log at its start.
pub fn made(run: &Run, image: &str) -> Result<String> {
    step("4. a GitHub App coder with run pods: what the operator made");
    let took = start_agent(run, CODER)?;
    ok(format!("{CODER} is Ready after {}s", took.as_secs()));
    let home = run.home();
    for object in of_the_runs(CODER) {
        is_of_the_coder(&home.read(&object)?, &object)?;
    }
    let spec = |object: &str| -> Result<Value> { Ok(home.read(object)?["spec"].take()) };
    let quota = spec(&format!("resourcequota/{CODER}-run-pods"))?;
    same("the pods of the quota", &quota["hard"]["pods"], json!("2"))?;
    same(
        "the scope of the quota",
        &quota["scopeSelector"]["matchExpressions"],
        json!([{"operator": "In", "scopeName": "PriorityClass", "values": [CLASS]}]),
    )?;
    closed_but_for_the_proxy(&spec(&format!("networkpolicy/{CODER}-run-pods"))?)?;
    let binding = home.read(&format!("rolebinding/{CODER}-run-pods"))?;
    ensure!(
        binding["roleRef"]["kind"] == "Role" && binding["roleRef"]["name"] == ROLE,
        "the binding is of {}",
        binding["roleRef"]
    );
    same(
        "who is bound",
        &binding["subjects"],
        json!([{"kind": "ServiceAccount", "name": CODER, "namespace": NAMESPACE}]),
    )?;
    parameters(&home.read(PARAMETERS)?)?;
    let set = home.read(&format!("statefulset/{CODER}"))?;
    the_coders_pod(&set["spec"]["template"]["spec"], image)?;
    let template = template(run)?;
    ensure!(
        template["kind"] == "Pod" && is_pinned(&template["spec"]),
        "the template is not a Pod that is pinned to {NODE_TYPE:?}: {template}"
    );
    // The weight of the size class `standard`.
    same(
        "the size weight of the template",
        &template["metadata"]["annotations"]["agents.vymalo.com/size-weight"],
        json!("0.25"),
    )?;
    ok(
        "the operator made the account, the quota (2 pods of the run class), the network policy, the binding, the template and the guard's parameters, each owned by the service; the coder's pod runs as the account, with the template",
    );

    proxy(run, image)?;
    has_no_object_of_runs(run, PLAIN)?;
    ok(format!("{PLAIN} still has none of them"));
    // It read the template, and reached the API server as its account.
    let log = home.log(
        &format!("{CODER}-0"),
        "agent",
        "a run's commands run in a pod of its own",
    )?;
    ok("the coder's log says that the commands of a run run in a pod of their own");
    Ok(log)
}

fn is_of_the_coder(object: &Value, name: &str) -> Result<()> {
    let metadata = &object["metadata"];
    let owner = &metadata["ownerReferences"][0];
    let labels = &metadata["labels"];
    ensure!(
        owner["kind"] == "AgentService"
            && owner["name"] == CODER
            && labels["app.kubernetes.io/managed-by"] == RELEASE
            && labels["app.kubernetes.io/instance"] == CODER,
        "{name} is not owned by {CODER}, or not labelled as the operator's: {metadata}"
    );
    Ok(())
}

fn proxy_labels() -> Value {
    json!({
        "app.kubernetes.io/name": PROXY,
        "app.kubernetes.io/instance": CODER,
        "app.kubernetes.io/component": "egress-proxy",
    })
}

/// The NetworkPolicy of the run pods: nothing in, and DNS and the proxy out. No address is in it.
fn closed_but_for_the_proxy(policy: &Value) -> Result<()> {
    same(
        "its types",
        &policy["policyTypes"],
        json!(["Ingress", "Egress"]),
    )?;
    ensure!(
        list(&policy["ingress"]).next().is_none(),
        "it lets something in: {}",
        policy["ingress"]
    );
    let of = &policy["podSelector"]["matchLabels"];
    ensure!(
        of["app.kubernetes.io/instance"] == CODER
            && of["app.kubernetes.io/managed-by"] == "adam-agent",
        "it is about {of}"
    );
    let egress: Vec<_> = list(&policy["egress"]).collect();
    let [dns, proxy] = egress[..] else {
        bail!("it has {} rules out, and not two", egress.len())
    };
    same(
        "the ports of DNS",
        &dns["ports"],
        json!([{"protocol": "UDP", "port": 53}, {"protocol": "TCP", "port": 53}]),
    )?;
    same(
        "the way out",
        proxy,
        json!({
            "to": [{"podSelector": {"matchLabels": proxy_labels()}}],
            "ports": [{"protocol": "TCP", "port": 3128}],
        }),
    )?;
    ensure!(
        !policy.to_string().contains("ipBlock"),
        "it names an address: {policy}"
    );
    Ok(())
}

fn parameters(map: &Value) -> Result<()> {
    let data = &map["data"];
    same(
        "the mark of the parameters",
        &map["metadata"]["labels"]["agents.vymalo.com/run-pods-policy"],
        json!("true"),
    )?;
    for (key, want) in [
        (
            "serviceAccount",
            &*format!("system:serviceaccount:{NAMESPACE}:{CODER}"),
        ),
        ("priorityClass", CLASS),
        ("managedBy", "adam-agent"),
    ] {
        same(key, &data[key], json!(want))?;
    }
    ensure!(
        data.get("secretName").is_none() && data.get("secretKey").is_none(),
        "the parameters name a Secret: {data}"
    );
    Ok(())
}

fn the_coders_pod(pod: &Value, image: &str) -> Result<()> {
    let agent = container(pod, "agent")?;
    same("its image", &agent["image"], json!(image))?;
    same("its account", &pod["serviceAccountName"], json!(CODER))?;
    same(
        "whether it mounts a token by itself",
        &pod["automountServiceAccountToken"],
        json!(false),
    )?;
    for (name, want) in [
        ("RUN_ENVIRONMENT", "kubernetes"),
        ("RUN_POD_TEMPLATE_FILE", "/etc/adam/run-pod/pod.yaml"),
        ("RUN_POD_INSTANCE", CODER),
        (
            "RUN_POD_REPOSITORY_IMAGES",
            "ghcr.io/vymalo/another-agentic-images/",
        ),
    ] {
        same(name, &variable(agent, name)["value"], json!(want))?;
    }
    let template = list(&pod["volumes"]).find(|volume| volume["name"] == "run-pod");
    ensure!(
        template.is_some_and(|v| v["configMap"]["name"] == format!("{CODER}-run-pod")),
        "it does not mount the template: {template:?}"
    );
    Ok(())
}

/// The egress proxy: the one way out of a run pod, on the coder's own image.
fn proxy(run: &Run, image: &str) -> Result<()> {
    let home = run.home();
    // It is no workload of the service, so the operator does not wait for it.
    home.rolled_out(PROXY, first_ready())
        .context("the egress proxy (is adam-egress in the coder's image?)")?;
    let mut objects = Vec::new();
    for name in of_the_proxy(CODER) {
        let object = home.read(&name)?;
        is_of_the_coder(&object, &name)?;
        for (label, want) in proxy_labels().as_object().into_iter().flatten() {
            same(label, &object["metadata"]["labels"][label], want.clone())?;
        }
        objects.push(object);
    }
    let [deployment, service, _, budget, policy, allowed] = &objects[..] else {
        bail!("the proxy has not six objects")
    };
    ensure!(
        deployment["spec"]["replicas"] == 2 && deployment["status"]["readyReplicas"] == 2,
        "the proxy has not two pods that are ready: {}",
        deployment["status"]
    );
    the_proxys_pod(&deployment["spec"]["template"]["spec"], image)?;
    let service = &service["spec"];
    let ports: Vec<_> = list(&service["ports"]).map(|port| &port["port"]).collect();
    ensure!(
        service["type"] == "ClusterIP" && ports == [3128],
        "the proxy's Service is not a ClusterIP on 3128: {service}"
    );
    same("the Service's pods", &service["selector"], proxy_labels())?;
    let budget = &budget["spec"];
    ensure!(
        budget["minAvailable"] == 1
            && budget["selector"]["matchLabels"]["app.kubernetes.io/name"] == PROXY,
        "the proxy's budget is not one pod of its own: {budget}"
    );
    the_proxys_policy(&policy["spec"])?;
    let hosts = allowed["data"]["allow.txt"].as_str().unwrap_or_default();
    let has = |host: &str| hosts.lines().any(|line| line == host);
    ensure!(
        has("registry.npmjs.org") && has("github.com") && !has("storage.googleapis.com"),
        "the proxy's list of hosts is not the chart's: {hosts}"
    );
    ok(
        "the egress proxy has two pods of the coder's image with no token and a read-only root file system, a Service on 3128, an account, a budget, a policy (the run pods in; DNS and 443 out, but for private addresses) and its list of hosts",
    );
    Ok(())
}

fn the_proxys_pod(pod: &Value, image: &str) -> Result<()> {
    let proxy = &pod["containers"][0];
    same("the proxy's image", &proxy["image"], json!(image))?;
    same(
        "its command",
        &proxy["command"],
        json!(["tini", "--", "adam-egress"]),
    )?;
    ensure!(
        pod["serviceAccountName"] == PROXY
            && pod["automountServiceAccountToken"] == false
            && pod["securityContext"]["runAsUser"] == 10001
            && pod["securityContext"]["runAsNonRoot"] == true,
        "the proxy does not run as 10001 with an account of its own and no token: {pod}"
    );
    is_confined(proxy)?;
    let known = ["configMap", "emptyDir", "projected"];
    ensure!(
        list(&pod["volumes"]).all(|v| known.iter().any(|kind| v.get(kind).is_some())),
        "the proxy has a volume that it does not need: {}",
        pod["volumes"]
    );
    let names: Vec<_> = list(&proxy["env"])
        .map(|variable| &variable["name"])
        .collect();
    ensure!(
        names
            == [
                "EGRESS_LISTEN",
                "EGRESS_ALLOW_FILE",
                "EGRESS_PORTS",
                "EGRESS_DENY_CIDRS"
            ]
            && list(&proxy["env"]).all(|variable| variable.get("valueFrom").is_none()),
        "the proxy's variables are {}",
        proxy["env"]
    );
    Ok(())
}

/// A container with a read-only root file system and no privilege to gain.
pub fn is_confined(container: &Value) -> Result<()> {
    let security = &container["securityContext"];
    ensure!(
        security["readOnlyRootFilesystem"] == true
            && security["allowPrivilegeEscalation"] == false
            && security["capabilities"]["drop"] == json!(["ALL"]),
        "the container {} is not confined: {security}",
        container["name"]
    );
    Ok(())
}

fn the_proxys_policy(policy: &Value) -> Result<()> {
    same(
        "its types",
        &policy["policyTypes"],
        json!(["Ingress", "Egress"]),
    )?;
    same(
        "who may use the proxy",
        &policy["ingress"],
        json!([{
            "from": [{"podSelector": {
                "matchLabels": {
                    "app.kubernetes.io/managed-by": "adam-agent",
                    "app.kubernetes.io/instance": CODER,
                },
                "matchExpressions": [{"key": RUN_LABEL, "operator": "Exists"}],
            }}],
            "ports": [{"protocol": "TCP", "port": 3128}],
        }]),
    )?;
    let egress: Vec<_> = list(&policy["egress"]).collect();
    let [_dns, internet] = egress[..] else {
        bail!(
            "the proxy's policy has {} rules out, and not two",
            egress.len()
        )
    };
    same(
        "the proxy's ports",
        &internet["ports"],
        json!([{"protocol": "TCP", "port": 443}]),
    )?;
    let addresses = &internet["to"][0]["ipBlock"];
    let but = |range: &str| list(&addresses["except"]).any(|except| except == range);
    ensure!(
        addresses["cidr"] == "0.0.0.0/0"
            && ["10.0.0.0/8", "192.168.0.0/16", "169.254.0.0/16"]
                .into_iter()
                .all(but),
        "the proxy reaches private addresses: {addresses}"
    );
    Ok(())
}

/// What the coder's account may do: the Role under the real RBAC, and the admission policy on every pod that it could ask for.
pub fn guarded(run: &Run) -> Result<()> {
    step("4a. what the policy and the Roles let the coder's account do");
    run.account_may(
        CODER,
        &[
            (&["create", "pods"], true),
            (&["get", "pods"], true),
            (&["list", "pods"], true),
            (&["watch", "pods"], true),
            (&["delete", "pods"], true),
            (&["create", "pods", "--subresource=exec"], true),
            (&["get", "pods", "--subresource=exec"], true),
            (&["get", "secrets"], false),
            (&["list", "secrets"], false),
            (&["create", "secrets"], false),
            (&["get", "configmaps"], false),
            (&["create", "configmaps"], false),
            (&["create", "rolebindings"], false),
            (&["create", "serviceaccounts"], false),
            (&["patch", "pods"], false),
            (&["update", "pods"], false),
            (&["create", "deployments.apps"], false),
            (&["create", "pods", "-n", "kube-system"], false),
        ],
    )?;
    ok(
        "the account may make, read and delete pods and exec in them, here; it may not touch a Secret or a ConfigMap, change a pod, make a binding, or make a pod elsewhere",
    );
    let cases = admission(run)?;
    ok(format!(
        "run-pods-admission: {} cases, as expected",
        cases.len()
    ));
    without_the_node_type(run)
}

/// Runs the job that asks the API server about every pod. A job of its own: it has a cleanup of its own.
fn admission(run: &Run) -> Result<Vec<String>> {
    let xtask = std::env::current_exe().context("find xtask itself")?;
    let job = Cmd::new(xtask).args(["cluster", "run-pods-admission", run.namespace, CODER]);
    let (code, out, err) = job.capture()?;
    ensure!(code == 0, "run-pods-admission failed: {out}{err}");
    let cases: Vec<_> = out
        .lines()
        .filter_map(|line| line.strip_prefix("ok   "))
        .map(String::from)
        .collect();
    ensure!(
        cases.len() >= 40,
        "run-pods-admission ran {} cases, and not 40 or more (is the rule of the node types there?): {out}",
        cases.len()
    );
    Ok(cases)
}

/// The operator always names the node types in the parameters. The policy has a rule for parameters of an older operator, which do not,
/// and that rule is reached only when they are taken out.
fn without_the_node_type(run: &Run) -> Result<()> {
    let home = run.home();
    let keys = ["nodeTypeKey", "nodeTypeAdmitted"];
    let mut held = home.read(PARAMETERS)?["data"].take();
    ensure!(
        held[keys[0]].is_string(),
        "the parameters name no node type"
    );
    // The operator may write them back at any time.
    let absent = |when: &str| -> Result<()> {
        ensure!(
            home.read(PARAMETERS)?["data"].get(keys[0]).is_none(),
            "the operator wrote {} back {when} the cases: the rule is not proven, run this again",
            keys[0]
        );
        Ok(())
    };
    let patch = |kind: &str, patch: Value| {
        home.kubectl(&["patch", PARAMETERS, kind, "-p", &patch.to_string()])
    };
    patch(
        "--type=json",
        json!(keys.map(|key| json!({"op": "remove", "path": format!("/data/{key}")}))),
    )?;
    absent("before")?;
    let cases = admission(run)?;
    absent("during")?;
    let back: serde_json::Map<_, _> = keys
        .iter()
        .map(|key| ((*key).to_string(), held[key].take()))
        .collect();
    patch("--type=merge", json!({"data": back}))?;
    let of_the_rule = cases
        .iter()
        .filter(|case| case.contains("parameters without nodeTypeKey"))
        .count();
    ensure!(
        of_the_rule == 2,
        "{of_the_rule} cases of parameters without nodeTypeKey ran, and not 2"
    );
    ok(
        "with the node type out of the parameters, the chart's own values still refuse a pod that is pinned to none; it is put back",
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_policy_that_opens_more_than_the_proxy_is_found() {
        let policy = json!({
            "policyTypes": ["Ingress", "Egress"],
            "podSelector": {"matchLabels": {
                "app.kubernetes.io/instance": CODER, "app.kubernetes.io/managed-by": "adam-agent",
            }},
            "egress": [
                {"ports": [{"protocol": "UDP", "port": 53}, {"protocol": "TCP", "port": 53}]},
                {
                    "to": [{"podSelector": {"matchLabels": proxy_labels()}}],
                    "ports": [{"protocol": "TCP", "port": 3128}],
                },
            ],
        });
        assert!(closed_but_for_the_proxy(&policy).is_ok());
        for (at, value) in [
            ("/policyTypes", json!(["Ingress"])),
            ("/podSelector", json!({})),
            ("/egress/0/to", json!([{"ipBlock": {"cidr": "0.0.0.0/0"}}])),
            ("/egress/1/ports/0/port", json!(443)),
            ("/egress/1/to", json!([])),
        ] {
            let mut other = policy.clone();
            let (parent, key) = at.rsplit_once('/').unwrap();
            other.pointer_mut(parent).unwrap()[key] = value;
            assert!(closed_but_for_the_proxy(&other).is_err(), "{at}");
        }
        let mut open = policy;
        open["ingress"] = json!([{}]);
        assert!(closed_but_for_the_proxy(&open).is_err());
    }
}
