//! Parity goldens: `resolve` of the examples agrees with what the adam-rs chart `deploy/coder`
//! renders for the same inputs (§59a, "Testing").
//!
//! The goldens in `tests/golden/*.json` are projections of `helm template` (see
//! `cargo xtask golden adam-parity` and `tests/golden/README.md`). Here `RuntimeSpec` is projected the
//! way a Kubernetes provider would make the pods, onto the same shape, and the two are compared
//! section by section: the environment of the agent container (names and where each value comes
//! from), its command, mounts, probes and resources, the native sidecars, the volumes and claims, the
//! extra MCP file, the pod security context, what the Service selects, the budget of the front.
//!
//! What differs on purpose is normalised below, and `the_normalisations_are_the_documented_ones`
//! fails if a normalisation starts hiding something the README does not list.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;

use aap_domain::{Externals, contract};
use aap_ports::{
    Container, EnvValue, FsGroupChangePolicy, ProbeAction, RuntimeSpec, Sharing, VolumeSource,
};
use common::{
    must_resolve, must_resolve_with, parity_case_values, remove, repo_root, run_pod_settings_of,
    set,
};
use serde_json::{Value, json};

fn golden(name: &str) -> Value {
    let path: PathBuf = repo_root()
        .join("crates/domain/tests/golden")
        .join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

// ------------------------------------------------- RuntimeSpec -> projection

fn env_source(v: &EnvValue) -> Value {
    match v {
        EnvValue::Literal(s) => json!({ "literal": s }),
        EnvValue::Secret(r) => json!({ "secret": { "name": r.name, "key": r.key } }),
        EnvValue::PodName => json!({ "field": "metadata.name" }),
        EnvValue::PodNamespace => json!({ "field": "metadata.namespace" }),
    }
}

fn probe(p: &Option<aap_ports::Probe>) -> Value {
    let Some(p) = p else { return Value::Null };
    let mut v = json!({
        "period": p.period_secs,
        "timeout": p.timeout_secs,
        "failureThreshold": p.failure_threshold,
    });
    match &p.action {
        ProbeAction::Http { path } => v["http"] = json!(path),
        ProbeAction::Exec { command } => v["exec"] = json!(command),
    }
    v
}

fn container(c: &Container) -> Value {
    let mut out = json!({
        "image": c.image,
        "command": c.command,
        "args": c.args,
        "env": c.env.iter().map(|e| {
            let mut v = env_source(&e.value);
            v["name"] = json!(e.name);
            v
        }).collect::<Vec<_>>(),
        "mounts": c.mounts.iter().map(|m| json!({"name": m.volume, "path": m.path, "readOnly": m.read_only})).collect::<Vec<_>>(),
        "probes": {
            "startup": probe(&c.probes.startup),
            "liveness": probe(&c.probes.liveness),
            "readiness": probe(&c.probes.readiness),
        },
        "resources": { "requests": c.resources.requests, "limits": c.resources.limits },
        "port": c.port,
    });
    // Only when on, as the projection of the chart has it.
    if c.read_only_root_filesystem {
        out["readOnlyRootFilesystem"] = json!(true);
    }
    out
}

/// The `kube-api-access` volume as a Kubernetes provider makes it for `VolumeSource::AccountToken`: what the kubelet's own
/// volume holds, which is what an in-cluster client reads. The chart writes the same sources by hand (the golden holds them as
/// the chart renders them), and `aap-runtime-kubernetes`' `tests/run_pods_parity.rs` holds the provider's real render equal to
/// the golden's.
fn account_token_volume(name: &str) -> Value {
    json!({
        "name": name,
        "kind": "projected",
        "mode": 420,
        "sources": [
            { "serviceAccountToken": { "expirationSeconds": 3607, "path": "token" } },
            { "configMap": { "name": "kube-root-ca.crt", "items": [{ "key": "ca.crt", "path": "ca.crt" }] } },
            { "downwardAPI": { "items": [{
                "path": "namespace",
                "fieldRef": { "apiVersion": "v1", "fieldPath": "metadata.namespace" },
            }] } },
        ],
    })
}

/// What a Kubernetes provider makes of a `RuntimeSpec`, in the shape of the goldens. The rules are
/// the ones §59a states: a StatefulSet when pods need a stable identity, a `volumeClaimTemplate` for
/// a per-replica volume, one ReadWriteMany claim `<svc>-<volume>` for a shared one.
fn project(spec: &RuntimeSpec, svc: &str) -> Value {
    let mut workloads = serde_json::Map::new();
    let mut claims = serde_json::Map::new();
    let mut pdbs = serde_json::Map::new();
    for w in &spec.workloads {
        let mut volumes = Vec::new();
        let mut templates = Vec::new();
        for v in &w.volumes {
            match &v.source {
                VolumeSource::Persistent(p) => match p.sharing {
                    Sharing::PerReplica => templates.push(json!({
                        "name": v.name,
                        "accessModes": ["ReadWriteOnce"],
                        "storage": p.size,
                        "storageClass": p.storage_class,
                    })),
                    Sharing::Shared => {
                        let claim = format!("{svc}-{}", v.name);
                        claims.insert(claim.clone(), json!({
                            "accessModes": ["ReadWriteMany"],
                            "storage": p.size,
                            "storageClass": p.storage_class,
                        }));
                        volumes.push(json!({"name": v.name, "kind": "persistentVolumeClaim", "claim": claim}));
                    }
                },
                VolumeSource::Files { file_set, mode } => volumes.push(
                    json!({"name": v.name, "kind": "configMap", "configMap": file_set, "mode": mode}),
                ),
                VolumeSource::ExternalFiles { name, mode } => {
                    volumes.push(json!({"name": v.name, "kind": "configMap", "configMap": name, "mode": mode}));
                }
                VolumeSource::ExternalFile { name, key, file, mode } => volumes.push(json!({
                    "name": v.name, "kind": "configMap", "configMap": name, "mode": mode,
                    "items": [{"key": key, "path": file}],
                })),
                VolumeSource::SecretFile { secret, file, mode } => volumes.push(json!({
                    "name": v.name, "kind": "secret", "secret": secret.name, "mode": mode,
                    "items": [{"key": secret.key, "path": file}],
                })),
                VolumeSource::Scratch(scratch) => volumes.push(json!({
                    "name": v.name, "kind": "emptyDir",
                    "medium": scratch.in_memory.then_some("Memory"),
                    "sizeLimit": scratch.size_limit,
                })),
                VolumeSource::AccountToken => volumes.push(account_token_volume(&v.name)),
                // AD-063: one projected token for the deployment's PKI audience, and no certificate authority or
                // namespace beside it. The chart renders no such volume yet (the signing block is not there), so this
                // mirror is the reference the render is held to when it is.
                VolumeSource::AudienceToken(t) => volumes.push(json!({
                    "name": v.name, "kind": "projectedToken",
                    "audience": t.audience, "expirationSeconds": t.expiration_secs,
                    "path": "token", "mode": 288,
                })),
                // The user's own claim: mounted by name, and no claim of the service's is made for it.
                VolumeSource::ExistingClaim { name } => volumes
                    .push(json!({"name": v.name, "kind": "persistentVolumeClaim", "claim": name})),
            }
        }
        let stateful = w.stable_identity || !templates.is_empty();
        let sec = &w.security;
        workloads.insert(
            w.name.clone(),
            json!({
                "kind": if stateful { "StatefulSet" } else { "Deployment" },
                "replicas": w.replicas,
                "serviceAccount": w.service_account,
                // No pod automounts a token; the account's is a volume that the agent container alone mounts.
                "automountServiceAccountToken": false,
                "terminationGracePeriodSeconds": w.termination_grace_secs,
                "securityContext": {
                    "runAsUser": sec.run_as_user,
                    "runAsGroup": sec.run_as_group,
                    "fsGroup": sec.fs_group,
                    "fsGroupChangePolicy": sec.fs_group_change_policy.map(|p| match p {
                        FsGroupChangePolicy::OnRootMismatch => "OnRootMismatch",
                        FsGroupChangePolicy::Always => "Always",
                    }),
                },
                "agent": container(&w.container),
                "sidecars": w.sidecars.iter().map(|c| (c.name.clone(), container(c))).collect::<BTreeMap<_, _>>(),
                "volumes": volumes,
                "claimTemplates": templates,
            }),
        );
        if let Some(n) = w.min_available {
            pdbs.insert(w.name.clone(), json!({ "minAvailable": n }));
        }
    }
    let mut config_maps = serde_json::Map::new();
    for f in spec.file_sets.iter().filter(|f| f.name.ends_with("-mcp")) {
        let files: serde_json::Map<String, Value> = f
            .files
            .iter()
            .map(|(k, v)| (k.clone(), serde_json::from_str(v).unwrap()))
            .collect();
        config_maps.insert(f.name.clone(), Value::Object(files));
    }
    let mut out = json!({
        "workloads": workloads,
        "claims": claims,
        "configMaps": config_maps,
        "podDisruptionBudgets": pdbs,
        "service": { "name": svc, "port": spec.network.port, "selects": spec.network.selects },
    });
    // The pod template of run pods, which adam reads: a file set of the spec, parsed as the chart's is.
    if let Some(f) = spec.file_sets.iter().find(|f| f.name.ends_with("-run-pod")) {
        out["runPods"] = json!({ "template": {
            "name": f.name,
            "pod": serde_json::from_str::<Value>(&f.files["pod.yaml"]).unwrap(),
        } });
    }
    out
}

// --------------------------------------------------------- normalisations

/// What the chart does differently on purpose, applied to the golden. Each use is recorded, and the
/// test below holds the record to the README.
#[derive(Default)]
struct Applied(std::collections::BTreeSet<&'static str>);

/// The chart's `PUBLIC_URL` default names the Service as `<name>.<ns>.svc.cluster.local`; §59a says
/// `<name>.<ns>.svc` (the status example). Both resolve in a cluster.
const PUBLIC_URL_DIFFERENCE: &str = "PUBLIC_URL host: svc.cluster.local";
/// The chart pins an image by tag; the operator's examples pin tag and digest.
const IMAGE_DIFFERENCE: &str = "image: the digest the chart cannot express";

fn normalise_chart(golden: &mut Value, applied: &mut Applied) {
    let Some(workloads) = golden["workloads"].as_object_mut() else {
        return;
    };
    for w in workloads.values_mut() {
        let Some(env) = w["agent"]["env"].as_array_mut() else {
            continue;
        };
        for e in env.iter_mut() {
            if e["name"] == "PUBLIC_URL"
                && let Some(url) = e["literal"].as_str()
                && url.contains(".svc.cluster.local")
            {
                e["literal"] = json!(url.replace(".svc.cluster.local", ".svc"));
                applied.0.insert(PUBLIC_URL_DIFFERENCE);
            }
        }
    }
}

/// The operator's image carries `@sha256:…` after the tag; the chart's has none. That holds for the init container
/// of the run pod template too, which is the coder's image.
fn strip_digest(projection: &mut Value) {
    if let Some(Value::String(s)) =
        projection.pointer_mut("/runPods/template/pod/spec/initContainers/0/image")
        && let Some((tag, _)) = s.split_once('@')
    {
        *s = tag.to_owned();
    }
    let Some(workloads) = projection["workloads"].as_object_mut() else {
        return;
    };
    for w in workloads.values_mut() {
        if let Some(Value::String(s)) = w.pointer_mut("/agent/image")
            && let Some((tag, _)) = s.split_once('@')
        {
            *s = tag.to_owned();
        }
        if let Some(sidecars) = w["sidecars"].as_object_mut() {
            for c in sidecars.values_mut() {
                if let Some(Value::String(s)) = c.get_mut("image")
                    && let Some((tag, _)) = s.split_once('@')
                {
                    *s = tag.to_owned();
                }
            }
        }
    }
}

/// Env as a map, so order does not count and a repeated name is a failure.
fn env_map(env: &Value) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    for e in env.as_array().unwrap() {
        let mut e = e.clone();
        let name = e.as_object_mut().unwrap().remove("name").unwrap();
        let name = name.as_str().unwrap().to_owned();
        assert!(out.insert(name.clone(), e).is_none(), "{name} is set twice");
    }
    out
}

/// Sort a list of objects by `name`.
fn by_name(list: &Value) -> Value {
    let mut items = list.as_array().unwrap().clone();
    items.sort_by_key(|i| i["name"].as_str().unwrap_or_default().to_owned());
    Value::Array(items)
}

fn compare_container(case: &str, who: &str, chart: &Value, mine: &Value) {
    let (c, m) = (env_map(&chart["env"]), env_map(&mine["env"]));
    let names: std::collections::BTreeSet<&String> = c.keys().chain(m.keys()).collect();
    let differences: Vec<String> = names
        .into_iter()
        .filter(|n| c.get(*n) != m.get(*n))
        .map(|n| {
            format!(
                "  {n}: the chart has {:?}, the operator has {:?}",
                c.get(n),
                m.get(n)
            )
        })
        .collect();
    assert!(
        differences.is_empty(),
        "{case}: {who}: environment (name -> source) differs:\n{}",
        differences.join("\n")
    );
    for key in [
        "image",
        "command",
        "args",
        "probes",
        "resources",
        "port",
        "readOnlyRootFilesystem",
    ] {
        assert_eq!(chart[key], mine[key], "{case}: {who}: {key}");
    }
    assert_eq!(
        by_name(&chart["mounts"]),
        by_name(&mine["mounts"]),
        "{case}: {who}: mounts"
    );
}

/// AD-061, the one difference of the run pod template: every container of a run pod carries the CPU and ephemeral-storage limits the
/// run pods' admission policy requires (the coder chart's policy asks none, so its template has none). The operator chart's default
/// class has them and so has the init container that copies the tools. They are asserted present and taken out of ours, so that the
/// rest of the template is compared as it was. The tuned case is the coder chart's own numbers (memory and CPU only): no extra keys.
fn without_the_limits_of_ad_061(case: &str, mut template: Value) -> Value {
    if template.is_null() {
        return template;
    }
    for at in ["/pod/spec/initContainers/0", "/pod/spec/containers/0"] {
        let container = template.pointer_mut(at).expect("a container");
        let run = at.contains("/containers/");
        if run && case == "coder-run-pods-tuned" {
            continue;
        }
        let resources = container["resources"].as_object_mut().expect("resources");
        for (kind, key) in [
            ("limits", "cpu"),
            ("limits", "ephemeral-storage"),
            ("requests", "ephemeral-storage"),
        ] {
            let removed = resources
                .get_mut(kind)
                .and_then(Value::as_object_mut)
                .and_then(|m| m.remove(key));
            assert!(removed.is_some(), "{case}: {at} has {kind}.{key} (AD-061)");
        }
    }
    // ANR-660 (AD-066), the second difference: the template carries the class's size weight as an annotation (the coder chart's has
    // none). It is asserted present and on the grid, and taken out, so the rest of the metadata is compared as it was.
    let annotations = template
        .pointer_mut("/pod/metadata")
        .and_then(Value::as_object_mut)
        .and_then(|m| m.remove("annotations"))
        .unwrap_or_else(|| panic!("{case}: the template carries the size weight (ANR-660)"));
    let weight = annotations["agents.vymalo.com/size-weight"]
        .as_str()
        .unwrap_or_else(|| panic!("{case}: the size weight annotation"));
    assert!(
        ["0.25", "0.5", "1", "2", "4", "8"].contains(&weight),
        "{case}: {weight} is on the grid"
    );
    assert_eq!(
        annotations.as_object().unwrap().len(),
        1,
        "{case}: the size weight is the only annotation"
    );
    template
}

fn compare(case: &str, chart: &Value, mine: &Value) {
    assert_eq!(chart["service"], mine["service"], "{case}: service");
    assert_eq!(
        chart["claims"], mine["claims"],
        "{case}: claims the chart makes outside the pods"
    );
    assert_eq!(
        chart["configMaps"], mine["configMaps"],
        "{case}: the extra MCP file"
    );
    assert_eq!(
        chart["podDisruptionBudgets"], mine["podDisruptionBudgets"],
        "{case}: budgets"
    );
    // The pod run pods are made from: the chart's ConfigMap and ours, parsed. Absent for a case without run pods.
    assert_eq!(
        chart["runPods"]["template"],
        without_the_limits_of_ad_061(case, mine["runPods"]["template"].clone()),
        "{case}: the run pod template"
    );
    let cw = chart["workloads"].as_object().unwrap();
    let mw = mine["workloads"].as_object().unwrap();
    assert_eq!(
        cw.keys().collect::<Vec<_>>(),
        mw.keys().collect::<Vec<_>>(),
        "{case}: the workloads"
    );
    for (name, c) in cw {
        let m = &mw[name];
        let at = format!("{case}/{name}");
        for key in [
            "kind",
            "replicas",
            "serviceAccount",
            "automountServiceAccountToken",
            "terminationGracePeriodSeconds",
            "securityContext",
            "claimTemplates",
        ] {
            assert_eq!(c[key], m[key], "{at}: {key}");
        }
        assert_eq!(
            by_name(&c["volumes"]),
            by_name(&m["volumes"]),
            "{at}: volumes"
        );
        compare_container(&at, "agent container", &c["agent"], &m["agent"]);
        assert_eq!(
            c["sidecars"]
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>(),
            m["sidecars"]
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>(),
            "{at}: sidecars"
        );
        for (sname, sc) in c["sidecars"].as_object().unwrap() {
            compare_container(&at, sname, sc, &m["sidecars"][sname]);
        }
    }
}

/// The operator mounts the user's package cache claim at `/cache` in the coder pod and in every run pod (K1, `environment.cache`).
/// The chart mounts none since adam-rs ADR 0040 as amended on 2026-11-26: it only lists the claims a run pod may mount
/// (`cache.allowedClaims`, which the golden's admission policy holds), and leaves the mount to the platform.
const CACHE_DIFFERENCE: &str =
    "cache: the claim's volume and mount, which the chart no longer makes";

/// Drop the cache's volume and mounts from the operator's side of a case that has a cache.
fn without_the_cache(projection: &mut Value) {
    fn drop_named(list: &mut Value) {
        if let Some(items) = list.as_array_mut() {
            items.retain(|i| i["name"] != "cache");
        }
    }
    if let Some(workloads) = projection["workloads"].as_object_mut() {
        for w in workloads.values_mut() {
            drop_named(&mut w["volumes"]);
            drop_named(&mut w["agent"]["mounts"]);
        }
    }
    if let Some(pod) = projection.pointer_mut("/runPods/template/pod/spec") {
        drop_named(&mut pod["volumes"]);
        if let Some(containers) = pod["containers"].as_array_mut() {
            for c in containers {
                drop_named(&mut c["volumeMounts"]);
            }
        }
    }
}

fn parity(case: &str, mine: &Value, applied: &mut Applied) {
    let mut chart = golden(case);
    normalise_chart(&mut chart, applied);
    let mut mine = mine.clone();
    strip_digest(&mut mine);
    if case.ends_with("-cache") {
        without_the_cache(&mut mine);
        applied.0.insert(CACHE_DIFFERENCE);
    }
    compare(case, &chart, &mine);
}

// ------------------------------------------------------------------ cases

/// `examples/coder.yaml` changed to say what `cases/coder-split.yaml` says.
fn split(_service: &mut Value, _config: &mut Value) {
    let (service, config) = (_service, _config);
    set(service, "/spec/scaling/topology", json!("split"));
    set(service, "/spec/scaling/workers", json!(2));
    set(service, "/spec/scaling/front", json!({"replicas": 2}));
    set(
        config,
        "/spec/harness/adam/coder/workspacePlacement",
        json!("isolated"),
    );
}

/// …and `cases/coder-affinity-token.yaml`.
fn affinity_token(service: &mut Value, config: &mut Value) {
    set(service, "/spec/scaling/workers", json!(2));
    set(
        service,
        "/spec/interfaces/a2a/publicUrl",
        json!("https://coder.example.com/"),
    );
    let coder = "/spec/harness/adam/coder";
    set(
        config,
        &format!("{coder}/workspacePlacement"),
        json!("affinity"),
    );
    remove(config, &format!("{coder}/github/app"));
    set(
        config,
        &format!("{coder}/github/token"),
        json!({"secretRef": {"name": "coder-secrets", "key": "GITHUB_TOKEN"}}),
    );
    set(
        config,
        &format!("{coder}/createRepoOwners"),
        json!(["vymalo", "acme"]),
    );
    set(
        config,
        &format!("{coder}/allowedRepoHosts"),
        json!(["github.com", "ghe.example.com"]),
    );
    set(
        config,
        &format!("{coder}/githubApiUrl"),
        json!("https://ghe.example.com/api/v3"),
    );
    set(config, &format!("{coder}/prDraft"), json!(false));
    set(
        config,
        "/spec/environment/volumes/0/source/persistent/perReplica",
        json!(false),
    );
    set(
        config,
        "/spec/environment/volumes/0/source/persistent/storageClass",
        json!("longhorn-rwx"),
    );
    set(
        config,
        "/spec/tools/githubMcp",
        json!({"sidecar": true, "port": 9090, "host": "ghe.example.com"}),
    );
    set(config, "/spec/tools/mcpServers", json!({}));
    set(config, "/spec/tools/allowInsecureHttp", json!(false));
    set(
        config,
        "/spec/model/baseUrl",
        json!({"value": "https://gateway.example.com/v1"}),
    );
    set(
        config,
        "/spec/extraEnv",
        json!({"FOO": "bar", "RUST_LOG": "debug"}),
    );
}

#[test]
fn the_netcup_coder_renders_what_the_chart_renders() {
    let r = must_resolve("coder", |_, _| {});
    let mut applied = Applied::default();
    parity("coder", &project(&r.runtime, "coder"), &mut applied);
}

#[test]
fn a_split_coder_with_isolated_workers_renders_what_the_chart_renders() {
    let r = must_resolve("coder", split);
    let mut applied = Applied::default();
    parity("coder-split", &project(&r.runtime, "coder"), &mut applied);
}

#[test]
fn an_affinity_coder_on_a_token_renders_what_the_chart_renders() {
    let r = must_resolve("coder", affinity_token);
    let mut applied = Applied::default();
    parity(
        "coder-affinity-token",
        &project(&r.runtime, "coder"),
        &mut applied,
    );
}

// ---------------------------------------------------------------- run pods (slice D15a)

/// `cases/coder-run-pods-split.yaml`: the split case on one shared ReadWriteMany volume, which run pods need with several workers.
fn split_shared(service: &mut Value, config: &mut Value) {
    split(service, config);
    set(
        config,
        "/spec/harness/adam/coder/workspacePlacement",
        json!("shared"),
    );
    set(
        config,
        "/spec/environment/volumes/0/source/persistent/perReplica",
        json!(false),
    );
    set(
        config,
        "/spec/environment/volumes/0/source/persistent/storageClass",
        json!("longhorn-rwx"),
    );
}

/// The case's operator side: the example changed by `change`, with run pods on and the settings and the size class the case's
/// values for the chart say, and the coder container sized as the chart sizes it with run pods on (`runPods.coderResources`:
/// the operator does not swap it for the config's own).
fn run_pods_case(case: &str, change: Change) -> aap_domain::ResolvedAgent {
    let (settings, class) = run_pod_settings_of(case);
    let coder_resources = parity_case_values(case)["runPods"]["coderResources"].clone();
    assert!(
        coder_resources.is_object(),
        "{case} names its coderResources"
    );
    must_resolve_with(
        "coder",
        &Externals::default()
            .with_run_pods(settings)
            .with_cache_claims(["package-cache"]),
        |service, config| {
            change(service, config);
            set(
                config,
                "/spec/harness/adam/coder/runPods",
                json!({ "sizeClass": class }),
            );
            set(config, "/spec/environment/resources", coder_resources);
        },
    )
}

/// A change a case makes to the example (the service, then the config) before it is resolved.
type Change = fn(&mut Value, &mut Value);

/// `cases/coder-cache.yaml`, and the cache of `coder-run-pods-cache.yaml`: the user's claim at `/cache`.
fn cache(_service: &mut Value, config: &mut Value) {
    set(
        config,
        "/spec/environment/cache",
        json!({ "existingClaim": "package-cache" }),
    );
}

/// `cases/coder-tiers.yaml`: the model's three optional variables and the access tier cap.
fn tiers(_service: &mut Value, config: &mut Value) {
    set(
        config,
        "/spec/model/extraBody",
        json!({ "reasoning_effort": "medium", "chat_template_kwargs": { "thinking": true } }),
    );
    set(
        config,
        "/spec/model/echoReasoning",
        json!("reasoning_content"),
    );
    set(config, "/spec/model/contextWindow", json!(128_000));
    set(
        config,
        "/spec/harness/adam/coder/maxAccessTier",
        json!("edits"),
    );
}

#[test]
fn a_coder_with_a_package_cache_renders_what_the_chart_renders() {
    let r = must_resolve_with(
        "coder",
        &Externals::default().with_cache_claims(["package-cache"]),
        cache,
    );
    let mut applied = Applied::default();
    parity("coder-cache", &project(&r.runtime, "coder"), &mut applied);
}

#[test]
fn a_coder_with_the_models_optional_variables_and_a_tier_cap_renders_what_the_chart_renders() {
    let r = must_resolve("coder", tiers);
    let mut applied = Applied::default();
    parity("coder-tiers", &project(&r.runtime, "coder"), &mut applied);
}

/// `cases/coder-worker-settings.yaml`: the worker settings of #72 (MAX_PARALLEL_TOOL_CALLS, SESSION_*, the prompt cache key, the input
/// modalities, the language servers).
fn worker_settings(_service: &mut Value, config: &mut Value) {
    set(config, "/spec/harness/adam/maxParallelToolCalls", json!(6));
    set(
        config,
        "/spec/harness/adam/sessions",
        json!({ "maxOpen": 20, "maxWorking": 5, "maxRounds": 30, "idleDays": 14 }),
    );
    set(config, "/spec/model/promptCacheKey", json!("conversation"));
    set(
        config,
        "/spec/model/inputModalities",
        json!(["text", "image"]),
    );
    set(
        config,
        "/spec/harness/adam/coder/languageServers",
        json!(false),
    );
}

#[test]
fn a_coder_with_the_worker_settings_renders_what_the_chart_renders() {
    let r = must_resolve("coder", worker_settings);
    let mut applied = Applied::default();
    parity(
        "coder-worker-settings",
        &project(&r.runtime, "coder"),
        &mut applied,
    );
}

/// `cases/coder-uploads.yaml`: the uploads limit (adam-rs#274, `uploads.inlineMaxBytes`).
fn uploads(_service: &mut Value, config: &mut Value) {
    set(
        config,
        "/spec/harness/adam/uploadsInlineMaxBytes",
        json!(1_048_576),
    );
}

#[test]
fn a_coder_with_the_uploads_limit_renders_what_the_chart_renders() {
    let r = must_resolve("coder", uploads);
    let mut applied = Applied::default();
    parity("coder-uploads", &project(&r.runtime, "coder"), &mut applied);
}

/// `cases/coder-a2a.yaml`: push notifications and the signed card (#75, adam-rs ADR 0030).
fn a2a_server(service: &mut Value, _config: &mut Value) {
    set(
        service,
        "/spec/interfaces/a2a/push",
        json!({
            "allowedUrls": ["https://hooks.example.com/a2a/", "*.example.org"],
            "giveUpAfterSecs": 7200,
            "requestTimeoutSecs": 30,
        }),
    );
    set(
        service,
        "/spec/interfaces/a2a/cardSigning",
        json!({
            "privateKeySecretRef": { "name": "card-signing-key", "key": "private-key.pem" },
            "keyId": "coder-2026",
            "jku": "https://coder.example.com/.well-known/jwks.json",
        }),
    );
}

#[test]
fn a_coder_with_push_and_a_signed_card_renders_what_the_chart_renders() {
    let r = must_resolve("coder", a2a_server);
    let mut applied = Applied::default();
    parity("coder-a2a", &project(&r.runtime, "coder"), &mut applied);
}

const RUN_POD_CASES: [(&str, Change); 7] = [
    ("coder-run-pods", |_, _| {}),
    ("coder-run-pods-shared", affinity_token),
    ("coder-run-pods-split", split_shared),
    ("coder-run-pods-tuned", |_, _| {}),
    ("coder-run-pods-cache", cache),
    ("coder-run-pods-repository-images", |_, _| {}),
    ("coder-run-pods-cpuguard", |_, _| {}),
];

#[test]
fn a_coder_with_run_pods_makes_the_pods_the_chart_makes() {
    for (case, change) in RUN_POD_CASES {
        let r = run_pods_case(case, change);
        let mut applied = Applied::default();
        parity(case, &project(&r.runtime, "coder"), &mut applied);
    }
}

#[test]
fn the_run_pod_goldens_have_run_pods_and_the_others_have_none() {
    for (case, _) in RUN_POD_CASES {
        let g = golden(case);
        for key in [
            "template",
            "quota",
            "networkPolicy",
            "serviceAccount",
            "role",
            "roleBinding",
            "admissionPolicy",
            "admissionBinding",
        ] {
            assert!(
                g["runPods"][key].is_object(),
                "{case}: the chart renders no {key} for run pods"
            );
        }
    }
    for case in ["coder", "coder-split", "coder-affinity-token"] {
        assert!(golden(case).get("runPods").is_none(), "{case}");
    }
}

#[test]
fn run_pods_set_the_variables_the_chart_sets_and_the_workers_alone() {
    let r = run_pods_case("coder-run-pods-split", split_shared);
    let [workers, front] = &r.runtime.workloads[..] else {
        panic!("a split coder has two workloads");
    };
    for name in contract::run_pods::SET {
        // Set only when the deployment names image prefixes (the case `coder-run-pods-repository-images`), or turns the CPU guard
        // on (the case `coder-run-pods-cpuguard`; the other cases have it off, and `tests/run_pods.rs` holds the guard's bounds).
        if *name != contract::run_pods::RUN_POD_REPOSITORY_IMAGES
            && !name.starts_with("RUN_POD_CPU_GUARD")
        {
            assert!(
                workers.container.env.iter().any(|e| e.name == *name),
                "{name} is not set on the workers"
            );
        }
        assert!(
            front.container.env.iter().all(|e| e.name != *name),
            "{name} is set on the control plane, which starts no command"
        );
    }
    assert_eq!(workers.service_account.as_deref(), Some("coder"));
    assert_eq!(front.service_account, None, "the front holds no token");
    assert!(
        front.volumes.iter().all(|v| v.name != "run-pod"),
        "the front does not read the template"
    );
}

/// What makes the git sandbox a sandbox, asked of a workload in the shape of the goldens: it mounts the work volume, its
/// socket's directory and its own `/tmp` and nothing else, has no variable from a Secret, a read-only root file system, and
/// the coder container alone mounts the account's credentials. The same function is asked of the chart's render and of the
/// operator's, so a property that moves in one and not in the other fails here and not only as a difference.
fn assert_git_sandbox_holds_nothing(at: &str, workload: &Value) {
    // A per-replica claim is a `volumeClaimTemplate` of the set and not an entry of the pod's volumes.
    let volumes: BTreeMap<&str, &str> = workload["volumes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| (v["name"].as_str().unwrap(), v["kind"].as_str().unwrap()))
        .chain(
            workload["claimTemplates"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| (t["name"].as_str().unwrap(), "persistentVolumeClaim")),
        )
        .collect();
    let sandbox = &workload["sidecars"]["git-sandbox"];
    assert!(sandbox.is_object(), "{at}: no git-sandbox sidecar");
    assert_eq!(
        sandbox["readOnlyRootFilesystem"], true,
        "{at}: the sandbox's root file system"
    );
    for e in sandbox["env"].as_array().unwrap() {
        assert!(
            e.get("secret").is_none() && e.get("field").is_none(),
            "{at}: the sandbox's variable {} comes from {e}",
            e["name"]
        );
    }
    let mut mounted: Vec<(&str, &str)> = sandbox["mounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["name"].as_str().unwrap(),
                volumes[m["name"].as_str().unwrap()],
            )
        })
        .collect();
    mounted.sort_unstable();
    assert_eq!(
        mounted,
        vec![
            ("git-sandbox", "emptyDir"),
            ("git-sandbox-tmp", "emptyDir"),
            ("work", "persistentVolumeClaim"),
        ],
        "{at}: the sandbox mounts the work volume, its socket and its /tmp, and nothing else"
    );
    assert_eq!(
        workload["automountServiceAccountToken"], false,
        "{at}: the pod would put the token in every container"
    );
    let token_volumes: Vec<&str> = volumes
        .iter()
        .filter(|(_, kind)| **kind == "projected")
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(token_volumes, vec!["kube-api-access"], "{at}");
    let holders: Vec<String> = std::iter::once(("coder container", &workload["agent"]))
        .chain(
            workload["sidecars"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(n, c)| (n.as_str(), c)),
        )
        .filter(|(_, c)| {
            c["mounts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["name"] == "kube-api-access")
        })
        .map(|(n, _)| n.to_owned())
        .collect();
    assert_eq!(
        holders,
        vec!["coder container"],
        "{at}: who mounts the account's credentials"
    );
}

#[test]
fn the_git_sandbox_holds_nothing_secret_in_the_chart_and_in_the_operator() {
    for (case, change) in RUN_POD_CASES {
        let chart = golden(case);
        let r = run_pods_case(case, change);
        let mine = project(&r.runtime, "coder");
        for (who, doc) in [("chart", &chart), ("operator", &mine)] {
            for (name, w) in doc["workloads"].as_object().unwrap() {
                let sidecars = w["sidecars"].as_object().unwrap();
                if w["serviceAccount"].is_null() {
                    // The control plane of `split`: it starts no command, runs no git and holds no credential.
                    assert!(
                        !sidecars.contains_key("git-sandbox"),
                        "{case}/{name} ({who}): a front with a sandbox"
                    );
                    assert!(
                        w["volumes"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .all(|v| v["kind"] != "projected" && v["kind"] != "emptyDir"),
                        "{case}/{name} ({who}): a front with the account's credentials or a socket"
                    );
                    assert!(
                        w["agent"]["env"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .all(|e| e["name"] != "GIT_SANDBOX_SOCKET"),
                        "{case}/{name} ({who}): a front told of a sandbox"
                    );
                } else {
                    assert_git_sandbox_holds_nothing(&format!("{case}/{name} ({who})"), w);
                }
            }
        }
    }
    // Without run pods nothing of it exists: no sidecar of that name, no volume of those kinds, the pod as it was.
    for case in ["coder", "coder-split", "coder-affinity-token"] {
        for (name, w) in golden(case)["workloads"].as_object().unwrap() {
            assert!(
                !w["sidecars"]
                    .as_object()
                    .unwrap()
                    .contains_key("git-sandbox"),
                "{case}/{name}"
            );
            assert_eq!(w["automountServiceAccountToken"], false, "{case}/{name}");
        }
    }
}

#[test]
fn the_git_sandbox_follows_the_settings_and_the_work_volumes_path() {
    // The tuned case changes the sandbox's resources, size and number of commands (the chart's `runPods.gitSandbox`): the
    // operator's reading of its own chart's values must produce what the coder chart renders for the same.
    let tuned = golden("coder-run-pods-tuned");
    let sandbox = &tuned["workloads"]["coder"]["sidecars"]["git-sandbox"];
    assert_eq!(sandbox["resources"]["limits"]["memory"], "2Gi");
    assert_eq!(sandbox["resources"]["requests"]["cpu"], "250m");
    let tmp = tuned["workloads"]["coder"]["volumes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == "git-sandbox-tmp")
        .unwrap();
    assert_eq!(tmp["sizeLimit"], "128Mi");
    let max = sandbox["env"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "GIT_SANDBOX_MAX_COMMANDS")
        .unwrap();
    assert_eq!(max["literal"], "16");
    let r = run_pods_case("coder-run-pods-tuned", |_, _| {});
    let mut mine = project(&r.runtime, "coder");
    strip_digest(&mut mine);
    assert_eq!(
        mine["workloads"]["coder"]["sidecars"]["git-sandbox"],
        *sandbox
    );

    // The chart's work volume is at `/work`; the operator's is wherever the config puts it, and the sandbox, its root, its probe
    // and the coder's WORKSPACE_ROOT follow it, so that the paths the coder sends the sandbox are the paths the sandbox has.
    let moved = must_resolve_with(
        "coder",
        &Externals::default().with_run_pods(run_pod_settings_of("coder-run-pods").0),
        |_, config| {
            set(
                config,
                "/spec/harness/adam/coder/runPods",
                json!({ "sizeClass": "standard" }),
            );
            set(
                config,
                "/spec/environment/volumes/0/mountPath",
                json!("/srv/the work"),
            );
        },
    );
    let mine = project(&moved.runtime, "coder");
    let w = &mine["workloads"]["coder"];
    let sandbox = &w["sidecars"]["git-sandbox"];
    let env = env_map(&sandbox["env"]);
    assert_eq!(env["GIT_SANDBOX_ROOT"], json!({"literal": "/srv/the work"}));
    assert_eq!(
        env_map(&w["agent"]["env"])["WORKSPACE_ROOT"],
        json!({"literal": "/srv/the work"})
    );
    let work_mount = sandbox["mounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "work")
        .unwrap();
    assert_eq!(work_mount["path"], "/srv/the work");
    let probe = sandbox["probes"]["startup"]["exec"][2].as_str().unwrap();
    assert!(
        probe.starts_with("cd '/srv/the work' && exec env GIT_SANDBOX_SOCKET="),
        "the probe quotes the path: {probe}"
    );
}

#[test]
fn the_normalisations_are_the_documented_ones() {
    let mut applied = Applied::default();
    for (case, change) in [
        (
            "coder",
            (|_: &mut Value, _: &mut Value| {}) as fn(&mut Value, &mut Value),
        ),
        ("coder-split", split),
        ("coder-affinity-token", affinity_token),
    ] {
        let r = must_resolve("coder", change);
        let mut chart = golden(case);
        normalise_chart(&mut chart, &mut applied);
        // The image: the operator's carries a digest the chart cannot express.
        let mine = project(&r.runtime, "coder");
        let digest = mine["workloads"]["coder"]["agent"]["image"]
            .as_str()
            .unwrap()
            .contains("@sha256:");
        let tag_only = !chart["workloads"]["coder"]["agent"]["image"]
            .as_str()
            .unwrap()
            .contains('@');
        if digest && tag_only {
            applied.0.insert(IMAGE_DIFFERENCE);
        }
    }
    assert_eq!(
        applied.0.into_iter().collect::<Vec<_>>(),
        vec![PUBLIC_URL_DIFFERENCE, IMAGE_DIFFERENCE],
        "tests/golden/README.md lists the intended differences: update it with this list"
    );
}

#[test]
fn the_goldens_say_where_they_came_from() {
    for case in [
        "coder",
        "coder-split",
        "coder-affinity-token",
        "coder-run-pods",
        "coder-run-pods-shared",
        "coder-run-pods-split",
        "coder-run-pods-tuned",
        "coder-run-pods-cache",
        "coder-run-pods-repository-images",
        "coder-run-pods-cpuguard",
        "coder-cache",
        "coder-tiers",
        "coder-worker-settings",
        "coder-a2a",
        "coder-uploads",
    ] {
        let g = golden(case);
        let s = &g["source"];
        assert_eq!(s["repository"], "https://github.com/vymalo/another-adam-rs");
        assert_eq!(s["revision"], "aa03090746b593a212cf79ceed5b325458417d7e");
        assert_eq!(s["chart"], "deploy/coder");
        assert!(
            repo_root().join(s["values"].as_str().unwrap()).is_file(),
            "{case}: its values file"
        );
    }
}

// ----------------------------------------------------------------- chat

/// `adam-agent` has no chart render: its golden is written from the binary's README (see its
/// `source`), so this test holds the operator to a document, not to a render.
#[test]
fn a_folder_agent_matches_the_hand_written_golden() {
    let g = golden("chat-env");
    assert!(
        g["source"]["kind"]
            .as_str()
            .unwrap()
            .contains("not rendered")
    );
    let r = must_resolve("chat", |_, _| {});
    let mine = project(&r.runtime, "chat");
    let agent = &mine["workloads"]["chat"]["agent"];
    assert_eq!(
        mine["workloads"]["chat"]["kind"], "Deployment",
        "no volume, no pinned identity"
    );
    assert_eq!(agent["command"], g["agent"]["command"]);
    assert_eq!(env_map(&agent["env"]), env_map(&g["agent"]["env"]));
    assert_eq!(by_name(&agent["mounts"]), by_name(&g["agent"]["mounts"]));
    let names: Vec<String> = env_map(&agent["env"]).into_keys().collect();
    for absent in g["absent"].as_array().unwrap() {
        assert!(
            !names.contains(&absent.as_str().unwrap().to_owned()),
            "{absent} must not be set for adam-agent"
        );
    }
    // No sidecar: nothing in the example asks for one, and a folder agent has no GitHub.
    assert!(
        mine["workloads"]["chat"]["sidecars"]
            .as_object()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn every_variable_of_the_contract_is_covered_by_a_golden_or_a_test() {
    // The names the operator can set (contract::env::OPERATOR_SET) that no coder golden sets are the
    // ones this crate's other tests cover (GITHUB_APP_INSTALLATION_ID, MCP_ALLOW_INSECURE off, …).
    // This lists them, so a new variable added to the contract cannot be forgotten silently.
    let mut seen = std::collections::BTreeSet::new();
    for case in [
        "coder",
        "coder-split",
        "coder-affinity-token",
        "coder-run-pods",
        "coder-cache",
        "coder-tiers",
        "coder-worker-settings",
        "coder-a2a",
        "coder-uploads",
    ] {
        for w in golden(case)["workloads"].as_object().unwrap().values() {
            for e in w["agent"]["env"].as_array().unwrap() {
                seen.insert(e["name"].as_str().unwrap().to_owned());
            }
        }
    }
    let unseen: Vec<&&str> = contract::env::OPERATOR_SET
        .iter()
        .filter(|n| !seen.contains(**n))
        .collect();
    assert_eq!(
        unseen,
        // ADAM_REFERENCES_FILE is a file of the deployment's the coder chart renders from adam-rs `main` on (`config.references`), newer than
        // the pin: tests/examples.rs covers it.
        // GITHUB_AUTH is adam-rs's `github.auth: none`, newer than the goldens: tests/github_identity.rs covers it.
        // The two ACTIVITY_* names are adam-rs's ADR 0083, newer than the revision the goldens are at: tests/activity.rs sets them.
        // Remove them from this list when the parity goldens move to adam-rs 707d597 or later (ANR-1200).
        vec![
            &"ADAM_REFERENCES_FILE",
            &"ADAM_AGENT_DIR",
            // The model profile file: the chart makes it from `config.modelProfiles`, the operator from a `ModelEndpoint`, and the
            // two are held apart in tests/uploads_tiers_profiles.rs (the operator's file set is content-named, the chart's is not).
            &"MODEL_ALIASES_FILE",
            &"GITHUB_AUTH",
            &"GITHUB_APP_INSTALLATION_ID",
            &"ACTIVITY_LISTEN_ADDR",
            &"ACTIVITY_BEARER_TOKENS",
            // The tools that wait for a yes are newer than the pin too: tests/require_approval.rs sets them.
            &"APPROVAL_TOOLS",
        ],
        "the contract names a variable no golden sets: cover it in tests/examples.rs"
    );
}
