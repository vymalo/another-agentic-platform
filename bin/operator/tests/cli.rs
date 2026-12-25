//! The binary's contract: `crdgen` prints exactly the checked-in CRDs, and `run` reads one configuration file (ANR-962).
//!
//! `operator run --check` and `operator run` exit **78** (`EX_CONFIG`) when the file is refused (it does not parse, names a key the
//! operator does not have, fails a check, or names a reference the start cannot use), naming the setting, and **1** when the file cannot
//! be read or for anything else. No secret is ever quoted: a value that could be a token never appears in a message.

#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may

use std::path::{Path, PathBuf};
use std::process::Command;

fn operator() -> Command {
    Command::new(env!("CARGO_BIN_EXE_operator"))
}

/// `deploy/operator-crds` reads its own copy (a Helm chart reads only its directory); it is the checked-in file, byte for byte
/// (`cargo xtask chart render-checks` checks it too, with helm).
#[test]
fn the_crds_chart_holds_the_checked_in_crds() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let checked_in =
        std::fs::read_to_string(root.join("deploy/crds/agents.vymalo.com.yaml")).unwrap();
    let copy =
        std::fs::read_to_string(root.join("deploy/operator-crds/files/agents.vymalo.com.yaml"))
            .unwrap_or_default();
    assert!(
        copy == checked_in,
        "deploy/operator-crds/files/agents.vymalo.com.yaml differs from deploy/crds/agents.vymalo.com.yaml. Copy it:\n  cp deploy/crds/agents.vymalo.com.yaml deploy/operator-crds/files/"
    );
}

#[test]
fn crdgen_matches_the_checked_in_crds() {
    let out = operator()
        .arg("crdgen")
        .output()
        .expect("runs the operator");
    assert!(
        out.status.success(),
        "crdgen failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let generated = String::from_utf8(out.stdout).expect("utf-8");

    let golden =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/crds/agents.vymalo.com.yaml");
    let checked_in = std::fs::read_to_string(&golden).unwrap_or_default();
    assert!(
        generated == checked_in,
        "{} differs from the output of `crdgen`. Regenerate it:\n  cargo run -q -p aap-operator -- crdgen > deploy/crds/agents.vymalo.com.yaml",
        golden.display()
    );
}

#[test]
fn schema_matches_the_checked_in_schema() {
    let out = operator()
        .arg("schema")
        .output()
        .expect("runs the operator");
    assert!(
        out.status.success(),
        "schema failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let generated = String::from_utf8(out.stdout).expect("utf-8");

    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("config.schema.json");
    let checked_in = std::fs::read_to_string(&golden).unwrap_or_default();
    assert!(
        generated == checked_in,
        "{} differs from the output of `schema`. Regenerate it:\n  cargo run -q -p aap-operator -- schema > bin/operator/config.schema.json",
        golden.display()
    );
}

/// Every object the file names its keys of refuses any other key (`deny_unknown_fields`), so the schema refuses a typo as the
/// binary does; the count guards against a schema that has no objects at all.
#[test]
fn schema_refuses_unknown_keys_at_every_object_with_properties() {
    fn walk(value: &serde_json::Value, path: &str, with_properties: &mut usize) {
        match value {
            serde_json::Value::Object(map) => {
                if map.contains_key("properties") {
                    *with_properties += 1;
                    assert_eq!(
                        map.get("additionalProperties"),
                        Some(&serde_json::Value::Bool(false)),
                        "{path} accepts unknown keys"
                    );
                }
                for (key, child) in map {
                    walk(child, &format!("{path}/{key}"), with_properties);
                }
            }
            serde_json::Value::Array(items) => {
                for (i, child) in items.iter().enumerate() {
                    walk(child, &format!("{path}/{i}"), with_properties);
                }
            }
            _ => {}
        }
    }
    let text =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("config.schema.json"))
            .expect("the schema is checked in");
    let schema: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let mut with_properties = 0;
    walk(&schema, "#", &mut with_properties);
    assert!(with_properties >= 10, "only {with_properties} objects");
}

#[test]
fn crdgen_prints_one_document_per_kind() {
    let out = operator()
        .arg("crdgen")
        .output()
        .expect("runs the operator");
    let text = String::from_utf8(out.stdout).expect("utf-8");
    assert_eq!(
        text.matches("\n---\n").count(),
        10,
        "one `---` before each of the ten CRDs"
    );
    for name in [
        "agentconfigs",
        "agentservices",
        "modelendpoints",
        "toolproviders",
        "agentroutes",
        "tooluniverses",
        "accesspolicies",
        "securityprofiles",
        "agentenvironments",
        "agentrevisions",
    ] {
        assert!(text.contains(&format!("name: {name}.agents.vymalo.com")));
    }
}

/// A directory of files this test made.
fn dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aap-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    dir
}

/// A configuration file with this text.
fn file(name: &str, text: &str) -> PathBuf {
    let path = dir().join(name);
    std::fs::write(&path, text).expect("writes");
    path
}

/// `run` on a file, with no cluster to reach: `KUBERNETES_SERVICE_HOST` unset and a kubeconfig that is not there, so it
/// stops at `connecting to the cluster` unless something before that stopped it.
fn run(config: &Path) -> (Option<i32>, String, String) {
    let out = operator()
        .arg("run")
        .arg("--config")
        .arg(config)
        .env_remove("KUBERNETES_SERVICE_HOST")
        .env("KUBECONFIG", "/nonexistent/kubeconfig")
        .env("HOME", "/nonexistent")
        .output()
        .expect("runs the operator");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// `run --check` on a file.
fn check(config: &Path) -> (Option<i32>, String, String) {
    let out = operator()
        .arg("run")
        .arg("--check")
        .arg("--config")
        .arg(config)
        .output()
        .expect("runs the operator");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// The least a deployment must say: a version, and nothing else.
const MINIMAL: &str = "version: 1\n";

#[test]
fn run_lists_its_two_settings() {
    let out = operator()
        .args(["run", "--help"])
        .output()
        .expect("runs the operator");
    assert!(out.status.success());
    let help = String::from_utf8_lossy(&out.stdout);
    for setting in ["--config", "--check", "/etc/aap-operator/config.yaml"] {
        assert!(help.contains(setting), "{setting} is not in:\n{help}");
    }
    // No setting is an environment variable any more: the file is the only way in.
    assert!(!help.contains("env:"), "{help}");
}

#[test]
fn the_example_is_a_file_the_operator_accepts() {
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("config.example.yaml");
    let (code, stdout, stderr) = check(&example);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stdout.contains(": ok"), "{stdout}");
    // At start the references are read: the example's token is a Secret mounted in a pod, so it is refused here (AD-064)...
    let (code, _, stderr) = run(&example);
    assert_eq!(code, Some(78), "{stderr}");
    assert!(stderr.contains("registry.token"), "{stderr}");
    // ... and with a token that is there, `run` takes the file too and goes on to look for the cluster it does not have.
    let token = file("example-registry-token", "a-bearer\n");
    let text = std::fs::read_to_string(&example).expect("the example");
    let from = "file: /var/run/secrets/aap/registry/token";
    assert!(text.contains(from), "the example's registry token moved");
    let with_token = file(
        "example-with-token.yaml",
        &text.replace(from, &format!("file: {}", token.display())),
    );
    let (code, _, stderr) = run(&with_token);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("connecting to the cluster"), "{stderr}");
}

#[test]
fn a_file_that_is_not_there_stops_the_operator_with_exit_1() {
    let absent = dir().join("absent.yaml");
    for (code, _, stderr) in [
        run(&absent),
        check(&absent),
        // The default path is the chart's, and nothing is mounted here.
        {
            let out = operator()
                .arg("run")
                .env_remove("KUBERNETES_SERVICE_HOST")
                .output()
                .expect("runs the operator");
            (
                out.status.code(),
                String::new(),
                String::from_utf8_lossy(&out.stderr).into_owned(),
            )
        },
    ] {
        // Cannot be read is 1 (the pod's mount), not 78 (the author's file): the card's two codes.
        assert_eq!(code, Some(1), "{stderr}");
        assert!(stderr.contains("cannot be read"), "{stderr}");
        assert!(!stderr.contains("connecting to the cluster"), "{stderr}");
    }
}

#[test]
fn a_key_the_file_does_not_have_is_refused_by_both_with_ex_config() {
    for text in [
        format!("{MINIMAL}typo: x\n"),
        format!("{MINIMAL}runPods: {{ typo: 1 }}\n"),
        format!("{MINIMAL}watch: {{ namespaces: [], typo: x }}\n"),
        format!("{MINIMAL}telemetry: {{ otlp: {{ typo: x }} }}\n"),
    ] {
        let path = file("typo.yaml", &text);
        for (code, _, stderr) in [run(&path), check(&path)] {
            assert_eq!(code, Some(78), "{text}: {stderr}");
            assert!(stderr.contains("typo"), "{text}: {stderr}");
            assert!(!stderr.contains("connecting to the cluster"), "{stderr}");
        }
    }
}

#[test]
fn a_directory_is_unreadable_and_exits_1_while_invalid_yaml_is_refused_with_78() {
    let directory = dir();
    for (code, _, stderr) in [run(&directory), check(&directory)] {
        assert_eq!(code, Some(1), "{stderr}");
        assert!(stderr.contains("cannot be read"), "{stderr}");
    }
    let binary = dir().join("binary.yaml");
    std::fs::write(&binary, b"version: 1\n# \xff\xfe\n").expect("writes");
    for (code, _, stderr) in [run(&binary), check(&binary)] {
        assert_eq!(code, Some(78), "{stderr}");
        assert!(stderr.contains("UTF-8"), "{stderr}");
    }
    let path = file("invalid.yaml", "version: [1\n");
    for (code, _, stderr) in [run(&path), check(&path)] {
        assert_eq!(code, Some(78), "{stderr}");
    }
}

/// AD-064: a `registry.token` the file names and the start cannot use refuses the file, before any cluster is asked. `--check`
/// reads no reference, so it passes the same file. No token at all is still no registry (and the operator goes on).
#[test]
fn a_registry_token_that_is_configured_and_unusable_exits_78_at_start_and_passes_check() {
    let missing = dir().join("no-such-registry-token");
    let empty = file("empty-registry-token", "\n");
    for reference in [
        format!("{{ file: {} }}", missing.display()),
        format!("{{ file: {} }}", empty.display()),
        "{ env: AAP_TEST_UNSET_REGISTRY_TOKEN }".to_owned(),
    ] {
        let path = file(
            "registry.yaml",
            &format!("{MINIMAL}registry: {{ token: {reference} }}\n"),
        );
        let (code, _, stderr) = run(&path);
        assert_eq!(code, Some(78), "{reference}: {stderr}");
        assert!(stderr.contains("registry.token"), "{reference}: {stderr}");
        assert!(!stderr.contains("connecting to the cluster"), "{stderr}");
        let (code, stdout, stderr) = check(&path);
        assert_eq!(code, Some(0), "{reference}: {stderr}");
        assert!(stdout.contains(": ok"), "{stdout}");
    }
    // Nothing configured: the operator starts, and goes on to the cluster (which is not there).
    let (code, _, stderr) = run(&file("no-token.yaml", MINIMAL));
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("connecting to the cluster"), "{stderr}");
}

#[test]
fn a_secret_that_is_a_value_and_not_a_reference_is_refused_without_quoting_it() {
    let path = file(
        "token.yaml",
        &format!("{MINIMAL}registry: {{ token: s3cret-token-value }}\n"),
    );
    let (code, _, stderr) = check(&path);
    assert_eq!(code, Some(78), "{stderr}");
    assert!(stderr.contains("token"), "{stderr}");
    assert!(
        !stderr.contains("s3cret-token-value"),
        "a value that may be the token is in the message: {stderr}"
    );
}

#[test]
fn a_version_that_is_not_one_is_refused() {
    for text in [
        "listen: { health: 0.0.0.0:1 }\n".to_owned(),
        "version: 2\n".to_owned(),
    ] {
        let path = file("version.yaml", &text);
        let (code, _, stderr) = check(&path);
        assert_eq!(code, Some(78), "{text}: {stderr}");
        assert!(stderr.contains("version"), "{text}: {stderr}");
    }
}

#[test]
fn the_settings_the_file_refuses_stop_the_operator_before_it_looks_for_a_cluster() {
    // Each is a file the operator could not work with, and the message names the setting.
    for (text, named) in [
        (
            "version: 1\ndefaults: { agentImage: 'ghcr.io/x/y:tag with space' }\n",
            "defaults.agentImage",
        ),
        (
            "version: 1\ndefaults: { agentRuntimeClass: 'Not A Class' }\n",
            "defaults.agentRuntimeClass",
        ),
        (
            "version: 1\nwatch: { namespaces: [Bad_Name] }\n",
            "watch.namespaces",
        ),
        ("version: 1\nwatch: { namespaces: [a, a] }\n", "twice"),
        (
            "version: 1\nreconcile: { concurrency: 0 }\n",
            "reconcile.concurrency",
        ),
        (
            "version: 1\nlisten: { health: 0.0.0.0:9090 }\n",
            "listen.metrics",
        ),
        (
            "version: 1\ntoolProbe: { timeoutSecs: 61 }\n",
            "toolProbe.timeoutSecs",
        ),
        (
            "version: 1\nleaderElection: { enabled: true }\n",
            "leaderElection.namespace",
        ),
        (
            "version: 1\nwatch: { namespaces: [agents] }\nleaderElection: { enabled: true, renewSecs: 15 }\n",
            "retry < renew < lease",
        ),
        ("version: 1\nlog: { filter: '=' }\n", "log.filter"),
        (
            "version: 1\ntelemetry: { otlp: { endpoint: 'unix:///tmp/x' } }\n",
            "telemetry.otlp.endpoint",
        ),
        (
            "version: 1\ntelemetry: { otlp: { endpoint: 'http://c:4318/v1/traces', headers: { authorization: { file: /h } } } }\n",
            "telemetry.otlp.headers",
        ),
    ] {
        let path = file("refused.yaml", text);
        for (code, _, stderr) in [run(&path), check(&path)] {
            assert_eq!(code, Some(78), "{text}: {stderr}");
            assert!(stderr.contains(named), "{text}: {stderr}");
            assert!(!stderr.contains("connecting to the cluster"), "{stderr}");
        }
    }
}

#[test]
fn the_run_pods_settings_of_the_chart_are_the_files_and_their_checks_are_named() {
    // The chart's `runPods` and `runPodClasses`, as the chart renders them, are a block this file takes.
    let values: serde_json::Value = serde_yaml::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../deploy/operator/values.yaml"
        ))
        .expect("the chart's values"),
    )
    .expect("YAML");
    let mut run_pods = values["runPods"].clone();
    let object = run_pods.as_object_mut().expect("a map");
    object.remove("enabled");
    object.remove("priorityClassName");
    object.insert("classes".into(), values["runPodClasses"].clone());
    object.insert(
        "priorityClass".into(),
        serde_json::json!("aap-operator-ns-run"),
    );
    object.insert("role".into(), serde_json::json!("aap-operator-run-pods"));

    let mut document: serde_json::Value = serde_yaml::from_str(MINIMAL).expect("YAML");
    document["runPods"] = run_pods.clone();
    let valid = file("run-pods.yaml", &serde_yaml::to_string(&document).unwrap());
    let (code, _, stderr) = run(&valid);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("connecting to the cluster"), "{stderr}");

    // A mistake in them names the key: the operator does not start with half the guard.
    let mut broken = run_pods;
    broken["quota"]["pods"] = serde_json::json!(0);
    document["runPods"] = broken;
    let path = file(
        "run-pods-broken.yaml",
        &serde_yaml::to_string(&document).unwrap(),
    );
    let (code, _, stderr) = run(&path);
    assert_eq!(code, Some(78), "{stderr}");
    assert!(stderr.contains("runPods.quota.pods"), "{stderr}");
    assert!(!stderr.contains("connecting to the cluster"), "{stderr}");
}

/// The variables `run` used to read. The file is the only way in now: a shell cannot change what the operator does, and a
/// chart cannot either.
#[test]
fn the_environment_variables_of_the_old_settings_are_not_read() {
    let path = file("minimal.yaml", MINIMAL);
    let out = operator()
        .arg("run")
        .arg("--config")
        .arg(&path)
        .env_remove("KUBERNETES_SERVICE_HOST")
        .env("KUBECONFIG", "/nonexistent/kubeconfig")
        .env("HOME", "/nonexistent")
        // Each was a setting, and each is a value the file would refuse.
        .env("DEFAULT_AGENT_IMAGE", "ghcr.io/x/y:tag with space")
        .env("WATCH_NAMESPACE", "Bad_Name")
        .env("WATCH_NAMESPACES", "Bad_Name")
        .env("RUN_PODS_FILE", "/nonexistent/run-pods.yaml")
        .env("HEALTH_ADDR", "not-an-address")
        .env("AGENT_MAX_ACCESS_TIER", "root")
        .env("TOOL_PROBE_TIMEOUT_SECS", "0")
        .env("LEADER_ELECTION_ENABLED", "true")
        .env("RUST_LOG", "=")
        .output()
        .expect("runs the operator");
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("connecting to the cluster"),
        "an old variable changed what the operator did: {stderr}"
    );
}

#[cfg(not(feature = "runtime-kubernetes"))]
#[test]
fn run_without_a_runtime_provider_says_what_to_rebuild_with() {
    let path = file("no-runtime.yaml", MINIMAL);
    let (code, _, stderr) = run(&path);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("no runtime provider"), "{stderr}");
}

// ---- ANR-1564: `HOST` and `PORT` fill the registry's listener, and the file's `listen.registry` wins when it says one.

/// A file of its own, and `run --check` on it with the given environment (and no inherited `HOST`/`PORT`).
fn check_with_env(name: &str, config: &str, env: &[(&str, &str)]) -> (Option<i32>, String, String) {
    let dir = std::env::temp_dir().join(format!("anr1564-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.yaml");
    std::fs::write(&path, config).unwrap();
    let mut command = operator();
    command
        .arg("run")
        .arg("--check")
        .arg("--config")
        .arg(&path)
        .env_remove("HOST")
        .env_remove("PORT");
    for (key, value) in env {
        command.env(key, value);
    }
    let out = command.output().expect("runs the operator");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn host_and_port_fill_the_registry_listener_when_the_file_leaves_it_out() {
    let (code, stdout, stderr) =
        check_with_env("fills", MINIMAL, &[("HOST", "0.0.0.0"), ("PORT", "9000")]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    assert!(
        stdout.contains("the registry on 0.0.0.0:9000")
            && stdout.lines().next().is_some_and(|l| l.ends_with(": ok")),
        "--check does not report the resolved address: {stdout}"
    );
}

#[test]
fn without_them_the_registry_default_stands() {
    let (code, stdout, stderr) = check_with_env("default", MINIMAL, &[]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    assert!(
        stdout.contains("the registry on 0.0.0.0:8080")
            && stdout.lines().next().is_some_and(|l| l.ends_with(": ok")),
        "--check does not report the default: {stdout}"
    );
}

#[test]
fn a_file_that_names_the_registry_listener_wins_over_the_environment() {
    let (code, stdout, stderr) = check_with_env(
        "file-wins",
        "version: 1\nlisten:\n  registry: 127.0.0.1:7000\n",
        &[("HOST", "0.0.0.0"), ("PORT", "9000")],
    );
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    assert!(
        stdout.contains("the registry on 127.0.0.1:7000"),
        "the file's `listen.registry` did not win: {stdout}"
    );
}

#[test]
fn a_port_that_is_not_a_port_is_refused_with_the_file() {
    let (code, stdout, stderr) = check_with_env(
        "refused",
        MINIMAL,
        &[("HOST", "0.0.0.0"), ("PORT", "not-a-port")],
    );
    assert_eq!(
        code,
        Some(78),
        "a refused file is EX_CONFIG: {stdout}{stderr}"
    );
    assert!(
        stderr.contains("HOST and PORT are set but do not make a listen address"),
        "the refusal does not name the pair: {stderr}"
    );
}

// ---------------------------------------------------------------------------------------------------------------- activator

/// The `activator` command (AD-087): one file of its own, read as the operator's is, with the same exit codes.
fn activator_check(config: &Path) -> (Option<i32>, String, String) {
    let out = operator()
        .args(["activator", "--check", "--config"])
        .arg(config)
        .output()
        .expect("runs the operator");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn activator_lists_its_two_settings_and_the_path_the_chart_mounts() {
    let out = operator()
        .args(["activator", "--help"])
        .output()
        .expect("runs the operator");
    assert!(out.status.success());
    let help = String::from_utf8_lossy(&out.stdout);
    for setting in ["--config", "--check", "/etc/aap-activator/config.yaml"] {
        assert!(help.contains(setting), "{setting} is not in:\n{help}");
    }
}

#[test]
fn activator_schema_matches_the_checked_in_schema() {
    let out = operator()
        .arg("activator-schema")
        .output()
        .expect("runs the operator");
    assert!(
        out.status.success(),
        "activator-schema failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let generated = String::from_utf8(out.stdout).expect("utf-8");
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("activator.config.schema.json");
    let checked_in = std::fs::read_to_string(&golden).unwrap_or_default();
    assert!(
        generated == checked_in,
        "{} differs from the output of `activator-schema`. Regenerate it:\n  cargo run -q -p aap-operator -- activator-schema > bin/operator/activator.config.schema.json",
        golden.display()
    );
}

#[test]
fn the_activator_schema_refuses_unknown_keys_at_every_object_with_properties() {
    fn walk(value: &serde_json::Value, path: &str, with_properties: &mut usize) {
        match value {
            serde_json::Value::Object(map) => {
                if map.contains_key("properties") {
                    *with_properties += 1;
                    assert_eq!(
                        map.get("additionalProperties"),
                        Some(&serde_json::Value::Bool(false)),
                        "{path} accepts unknown keys"
                    );
                }
                for (key, child) in map {
                    walk(child, &format!("{path}/{key}"), with_properties);
                }
            }
            serde_json::Value::Array(items) => {
                for (i, child) in items.iter().enumerate() {
                    walk(child, &format!("{path}/{i}"), with_properties);
                }
            }
            _ => {}
        }
    }
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("activator.config.schema.json"),
    )
    .expect("the schema is checked in");
    let schema: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let mut with_properties = 0;
    walk(&schema, "#", &mut with_properties);
    // The file, `listen`, `hosts`, `router`, `cards` and `log`.
    assert!(with_properties >= 6, "only {with_properties} objects");
    assert_eq!(
        schema["required"],
        serde_json::json!(["version", "namespace"])
    );
}

#[test]
fn the_activator_example_is_a_file_the_activator_accepts_and_run_goes_on_to_the_cluster() {
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("activator.config.example.yaml");
    let (code, stdout, stderr) = activator_check(&example);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(
        stdout.starts_with(&format!("{}: ok", example.display())),
        "{stdout}"
    );
    assert!(
        stdout.contains("namespace agents on 0.0.0.0:8080"),
        "{stdout}"
    );
    // Without a cluster it stops where the operator's `run` does.
    let out = operator()
        .args(["activator", "--config"])
        .arg(&example)
        .env_remove("KUBERNETES_SERVICE_HOST")
        .env("KUBECONFIG", "/nonexistent/kubeconfig")
        .env("HOME", "/nonexistent")
        .output()
        .expect("runs the operator");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("connecting to the cluster"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn the_activator_defaults_are_the_ports_and_suffixes_the_chart_assumes() {
    let (code, stdout, stderr) = activator_check(&file(
        "activator-minimal.yaml",
        "version: 1\nnamespace: team-a\n",
    ));
    assert_eq!(code, Some(0), "{stderr}");
    assert!(
        stdout.contains("namespace team-a on 0.0.0.0:8080"),
        "{stdout}"
    );
}

#[test]
fn an_activator_file_that_is_refused_is_78_naming_the_setting_and_one_that_is_not_there_is_1() {
    for (text, setting) in [
        ("version: 1\n", "namespace"),
        ("version: 2\nnamespace: a\n", "version"),
        ("version: 1\nnamespace: Not_A_Label\n", "namespace"),
        (
            "version: 1\nnamespace: a\nlisten: { port: 8080, metricsPort: 8080 }\n",
            "listen.port",
        ),
        (
            "version: 1\nnamespace: a\nlisten: { port: 0 }\n",
            "listen.port",
        ),
        (
            "version: 1\nnamespace: a\nhosts: { hostSuffix: 'a b' }\n",
            "hosts.hostSuffix",
        ),
        (
            "version: 1\nnamespace: a\nhosts: { clusterSuffix: '..' }\n",
            "hosts.clusterSuffix",
        ),
        (
            "version: 1\nnamespace: a\nrouter: { maxInFlight: 0 }\n",
            "router.maxInFlight",
        ),
        (
            "version: 1\nnamespace: a\nrouter: { maxStreamDurationSecs: 0 }\n",
            "router.maxStreamDurationSecs",
        ),
        (
            "version: 1\nnamespace: a\ncards: { refreshSecs: 0 }\n",
            "cards.refreshSecs",
        ),
        (
            "version: 1\nnamespace: a\nlog: { filter: '[' }\n",
            "log.filter",
        ),
        ("version: 1\nnamespace: a\nlistn: {}\n", "listn"),
        (
            "version: 1\nnamespace: a\nrouter: { maxBody: 1 }\n",
            "maxBody",
        ),
    ] {
        let (code, _, stderr) = activator_check(&file("activator-bad.yaml", text));
        assert_eq!(code, Some(78), "{text}: {stderr}");
        assert!(stderr.contains(setting), "{setting} is not in: {stderr}");
    }
    let (code, _, stderr) = activator_check(&dir().join("no-such-activator-file.yaml"));
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("cannot be read"), "{stderr}");
}

#[test]
fn the_operator_refuses_sleep_without_an_activator_before_it_looks_for_a_cluster() {
    let activity = "version: 1\nactivity:\n  enabled: true\n  token: { file: /t }\n  agentTokensSecret: { name: s, key: k }\n  operatorPod: { namespace: aap, labels: { app: op } }\n";
    let without = file("sleep-without-activator.yaml", activity);
    for (code, _, stderr) in [check(&without), run(&without)] {
        assert_eq!(code, Some(78), "{stderr}");
        assert!(
            stderr.contains("activity.enabled") && stderr.contains("activator.labels"),
            "{stderr}"
        );
    }
    let with = file(
        "sleep-with-activator.yaml",
        &format!("{activity}activator:\n  labels: {{ app: act }}\n"),
    );
    let (code, _, stderr) = check(&with);
    assert_eq!(code, Some(0), "{stderr}");
    let empty = file(
        "activator-empty-labels.yaml",
        "version: 1\nactivator:\n  labels: {}\n",
    );
    let (code, _, stderr) = check(&empty);
    assert_eq!(code, Some(78), "{stderr}");
    assert!(stderr.contains("activator.labels"), "{stderr}");
}
