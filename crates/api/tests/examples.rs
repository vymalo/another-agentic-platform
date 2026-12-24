//! The examples: the valid ones are accepted, each invalid one is refused for the reason it
//! states, every CEL rule has an invalid example, and so has every bound of the fields the admin
//! dashboard's first slice (D1) added.
//!
//! The rules are evaluated with `kube-cel`, a client-side CEL implementation. It is a proxy for an
//! API server, not one: the `kind` job of `.github/workflows/operator.yml` is the real check. It
//! does not check the OpenAPI schema either; `bounds` below does the four keywords the examples use.

#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may

use std::fs;
use std::path::{Path, PathBuf};

use aap_api::{
    AccessPolicy, AgentConfig, AgentEnvironment, AgentRevision, AgentRoute, AgentService,
    ModelEndpoint, SecurityProfile, ToolProvider, ToolUniverse, crds,
};
use kube::core::cel::Validator;
use serde::Deserialize;
use serde_json::Value;

fn examples_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

/// The directories of valid examples: the ones a person writes, and the one the operator writes (`AgentRevision`, which
/// `aapctl` does not read, so its examples are kept apart from `examples/invalid`, which `aapctl validate` must refuse in full).
fn valid_dirs() -> [PathBuf; 2] {
    [examples_dir(), examples_dir().join("operator-written")]
}

/// The directories of invalid examples, the same two.
fn invalid_dirs() -> [PathBuf; 2] {
    [
        examples_dir().join("invalid"),
        examples_dir().join("operator-written/invalid"),
    ]
}

fn yaml_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("reading {}: {e}", dir.display()))
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "yaml"))
        .collect();
    files.sort();
    files
}

/// The documents of a (multi-document) YAML file, as JSON.
fn documents(path: &Path) -> Vec<Value> {
    let text =
        fs::read_to_string(path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
    serde_yaml::Deserializer::from_str(&text)
        .map(|d| Value::deserialize(d).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
        .collect()
}

/// Parse a document into its kind, and serialise it back: defaults are filled in as an API server
/// would, a field the types do not know is dropped.
fn through_the_types(doc: &Value) -> Value {
    match doc["kind"].as_str() {
        Some("AgentService") => {
            let typed: AgentService = serde_json::from_value(doc.clone()).expect("an AgentService");
            serde_json::to_value(&typed).expect("serialises")
        }
        Some("AgentConfig") => {
            let typed: AgentConfig = serde_json::from_value(doc.clone()).expect("an AgentConfig");
            serde_json::to_value(&typed).expect("serialises")
        }
        Some("ModelEndpoint") => {
            let typed: ModelEndpoint =
                serde_json::from_value(doc.clone()).expect("a ModelEndpoint");
            serde_json::to_value(&typed).expect("serialises")
        }
        Some("AccessPolicy") => {
            let typed: AccessPolicy = serde_json::from_value(doc.clone()).expect("an AccessPolicy");
            serde_json::to_value(&typed).expect("serialises")
        }
        Some("AgentEnvironment") => {
            let typed: AgentEnvironment =
                serde_json::from_value(doc.clone()).expect("an AgentEnvironment");
            serde_json::to_value(&typed).expect("serialises")
        }
        Some("ToolProvider") => {
            let typed: ToolProvider = serde_json::from_value(doc.clone()).expect("a ToolProvider");
            serde_json::to_value(&typed).expect("serialises")
        }
        Some("AgentRoute") => {
            let typed: AgentRoute = serde_json::from_value(doc.clone()).expect("an AgentRoute");
            serde_json::to_value(&typed).expect("serialises")
        }
        Some("ToolUniverse") => {
            let typed: ToolUniverse = serde_json::from_value(doc.clone()).expect("a ToolUniverse");
            serde_json::to_value(&typed).expect("serialises")
        }
        Some("SecurityProfile") => {
            let typed: SecurityProfile =
                serde_json::from_value(doc.clone()).expect("a SecurityProfile");
            serde_json::to_value(&typed).expect("serialises")
        }
        Some("AgentRevision") => {
            let typed: AgentRevision =
                serde_json::from_value(doc.clone()).expect("an AgentRevision");
            serde_json::to_value(&typed).expect("serialises")
        }
        other => panic!("unexpected kind {other:?}"),
    }
}

fn schema_for(kind: &str) -> Value {
    let crd = crds()
        .into_iter()
        .find(|c| c.spec.names.kind == kind)
        .unwrap_or_else(|| panic!("no CRD of kind {kind}"));
    let schema = crd.spec.versions[0]
        .schema
        .as_ref()
        .and_then(|s| s.open_api_v3_schema.as_ref());
    serde_json::to_value(schema.expect("schema")).expect("serialises")
}

/// Every key and value of `a` is in `b`: nothing the author wrote was lost by the types.
fn subset(a: &Value, b: &Value, path: &str) -> Result<(), String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, v) in x {
                let Some(w) = y.get(k) else {
                    return Err(format!("{path}.{k} is not in the typed form"));
                };
                subset(v, w, &format!("{path}.{k}"))?;
            }
            Ok(())
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x
            .iter()
            .zip(y)
            .enumerate()
            .try_for_each(|(i, (v, w))| subset(v, w, &format!("{path}[{i}]"))),
        _ if a == b => Ok(()),
        _ => Err(format!("{path}: {a} became {b}")),
    }
}

/// The bounds of the OpenAPI schema `kube-cel` does not check, worded as kube-apiserver words them
/// (*verified 2026-10-15*, v1.35.8): `maxItems`, `maxProperties` (the same words, for a map),
/// `maxLength`, `minLength`, `minimum` and `maximum`, and (AD-083) a string outside a closed `enum`. Lengths count characters, as the server does.
/// Not a schema validator: a keyword the examples do not use is not read.
fn bounds(schema: &Value, value: &Value, path: &str, out: &mut Vec<String>) {
    match value {
        Value::Number(n) => {
            if let Some(min) = schema["minimum"]
                .as_f64()
                .filter(|m| n.as_f64().is_some_and(|v| v < *m))
            {
                out.push(format!(
                    "Invalid value: {n}: {path} in body should be greater than or equal to {min}"
                ));
            }
            if let Some(max) = schema["maximum"]
                .as_f64()
                .filter(|m| n.as_f64().is_some_and(|v| v > *m))
            {
                out.push(format!(
                    "Invalid value: {n}: {path} in body should be less than or equal to {max}"
                ));
            }
        }
        Value::Array(items) => {
            if let Some(max) = schema["maxItems"]
                .as_u64()
                .filter(|m| items.len() as u64 > *m)
            {
                // The API server writes "item" for a bound of 1 (seen on Kubernetes 1.37, 2026-12-20).
                let noun = if max == 1 { "item" } else { "items" };
                out.push(format!(
                    "Too many: {}: must have at most {max} {noun}",
                    items.len()
                ));
            }
            for (i, item) in items.iter().enumerate() {
                bounds(&schema["items"], item, &format!("{path}[{i}]"), out);
            }
        }
        Value::String(text) => {
            if let Some(allowed) = schema["enum"]
                .as_array()
                .filter(|a| !a.iter().any(|v| v == value))
            {
                let allowed: Vec<String> = allowed
                    .iter()
                    .filter_map(|v| v.as_str().map(|s| format!("{s:?}")))
                    .collect();
                out.push(format!(
                    "{path}: Unsupported value: {text:?}: supported values: {}",
                    allowed.join(", ")
                ));
            }
            if let Some(max) = schema["maxLength"]
                .as_u64()
                .filter(|m| (text.chars().count() as u64) > *m)
            {
                out.push(format!("Too long: may not be more than {max} bytes"));
            }
            if let Some(min) = schema["minLength"]
                .as_u64()
                .filter(|m| (text.chars().count() as u64) < *m)
            {
                out.push(format!(
                    "{path} in body should be at least {min} chars long"
                ));
            }
        }
        Value::Object(map) => {
            if let Some(max) = schema["maxProperties"]
                .as_u64()
                .filter(|m| map.len() as u64 > *m)
            {
                // The API server writes "item" for a bound of 1 (seen on Kubernetes 1.37, 2026-12-20).
                let noun = if max == 1 { "item" } else { "items" };
                out.push(format!(
                    "Too many: {}: must have at most {max} {noun}",
                    map.len()
                ));
            }
            for (key, child) in map {
                let at = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                let declared = &schema["properties"][key.as_str()];
                let of = if declared.is_null() {
                    &schema["additionalProperties"]
                } else {
                    declared
                };
                bounds(of, child, &at, out);
            }
        }
        _ => {}
    }
}

/// The object against a schema: its bounds, then its CEL rules.
fn validate_with(schema: &Value, doc: &Value) -> Result<(), Vec<String>> {
    validate_update_with(schema, doc, None)
}

/// The same for an update: `old` is the stored object, which the transition rules (`oldSelf`) compare with.
fn validate_update_with(
    schema: &Value,
    doc: &Value,
    old: Option<&Value>,
) -> Result<(), Vec<String>> {
    // A value outside a closed enum is refused by the schema before any type reads it (the types would not
    // read it at all): so the enums are judged on the document as written.
    let mut unsupported = Vec::new();
    bounds(schema, doc, "", &mut unsupported);
    unsupported.retain(|m| m.contains("Unsupported value"));
    if !unsupported.is_empty() {
        return Err(unsupported);
    }
    let typed = through_the_types(doc);
    let mut found = Vec::new();
    bounds(schema, &typed, "", &mut found);
    if let Err(errors) =
        Validator::new().validate(schema, &typed, old.map(through_the_types).as_ref())
    {
        found.extend(errors.iter().map(|e| e.message.clone()));
    }
    if found.is_empty() { Ok(()) } else { Err(found) }
}

fn validate(doc: &Value) -> Result<(), Vec<String>> {
    let kind = doc["kind"].as_str().expect("kind");
    validate_with(&schema_for(kind), doc)
}

#[test]
fn examples_round_trip_through_the_types_and_lose_nothing() {
    let files: Vec<PathBuf> = valid_dirs().iter().flat_map(|d| yaml_files(d)).collect();
    assert!(
        files.iter().any(|f| f.ends_with("coder.yaml"))
            && files.iter().any(|f| f.ends_with("chat.yaml"))
            && files.iter().any(|f| f.ends_with("agent-revision.yaml"))
    );
    for file in files {
        for doc in documents(&file) {
            let typed = through_the_types(&doc);
            if let Err(why) = subset(&doc, &typed, "") {
                panic!("{}: {why}", file.display());
            }
            // and the typed form is a fixed point
            assert_eq!(through_the_types(&typed), typed, "{}", file.display());
        }
    }
}

#[test]
fn each_example_is_an_agent_service_and_its_agent_config() {
    for name in ["coder.yaml", "chat.yaml", "a2a.yaml"] {
        let docs = documents(&examples_dir().join(name));
        let kinds: Vec<_> = docs
            .iter()
            .map(|d| d["kind"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(kinds, ["AgentService", "AgentConfig"], "{name}");
        // the service names the config
        assert_eq!(
            docs[0]["spec"]["configRef"]["name"], docs[1]["metadata"]["name"],
            "{name}"
        );
    }
}

#[test]
fn the_dashboard_example_names_what_it_references() {
    let docs = documents(&examples_dir().join("coder-me.yaml"));
    let kinds: Vec<_> = docs
        .iter()
        .map(|d| d["kind"].as_str().unwrap_or_default())
        .collect();
    // the referents first, then the config, then the service that names it
    assert_eq!(
        kinds,
        [
            "ModelEndpoint",
            "ToolProvider",
            "AgentConfig",
            "AgentService"
        ]
    );
    let (endpoint, provider, config, service) = (&docs[0], &docs[1], &docs[2], &docs[3]);
    assert_eq!(
        config["spec"]["model"]["endpointRef"]["name"],
        endpoint["metadata"]["name"]
    );
    assert_eq!(
        config["spec"]["tools"]["mcpServers"]["websearch"]["providerRef"]["name"],
        provider["metadata"]["name"]
    );
    assert_eq!(
        service["spec"]["configRef"]["name"],
        config["metadata"]["name"]
    );
    // the reference replaces what the inline form says, and so does the default image
    assert!(config["spec"]["model"].get("baseUrl").is_none());
    assert!(config["spec"]["model"].get("apiKeySecretRef").is_none());
    assert!(config["spec"]["environment"].get("image").is_none());
    assert_eq!(
        service["spec"]["access"]["audience"],
        serde_json::json!(["agent.use:coder-me"])
    );
}

/// The `chat` example with another `access.audience`, validated like any example.
fn audience_validates(audience: Option<Value>) -> Result<(), Vec<String>> {
    let mut service = documents(&examples_dir().join("chat.yaml")).remove(0);
    match audience {
        Some(a) => service["spec"]["access"] = serde_json::json!({ "audience": a }),
        None => service["spec"]["access"] = serde_json::json!({}),
    }
    validate(&service)
}

#[test]
fn an_audience_is_absent_empty_a_star_alone_or_up_to_32_visible_values() {
    let many = |n: usize, len: usize| -> Value {
        Value::Array(
            (0..n)
                .map(|i| Value::String(format!("{i:0>len$}")))
                .collect(),
        )
    };
    for (what, audience) in [
        ("absent", None),
        ("empty", Some(serde_json::json!([]))),
        ("a star alone", Some(serde_json::json!(["*"]))),
        (
            "a use permission",
            Some(serde_json::json!(["agent.use:coder-me"])),
        ),
        (
            "two values",
            Some(serde_json::json!([
                "agent.use:chat",
                "agent.use:researcher"
            ])),
        ),
        ("32 values", Some(many(32, 3))),
        ("a value of 64 characters", Some(many(1, 64))),
        (
            "a star in a longer value",
            Some(serde_json::json!(["agent.*", "*.use"])),
        ),
    ] {
        if let Err(errors) = audience_validates(audience) {
            panic!("{what} was refused: {errors:#?}");
        }
    }
    // The refusals the examples pin one by one, and the ones they share a rule with.
    for (what, audience, reason) in [
        (
            "a star beside a value",
            serde_json::json!(["*", "agent.use:chat"]),
            "access.audience: the value * is only allowed alone",
        ),
        (
            "a star twice",
            serde_json::json!(["*", "*"]),
            "access.audience: the value * is only allowed alone",
        ),
        (
            "a space",
            serde_json::json!(["agent use"]),
            "access.audience: a value is visible ASCII characters, with no space or control character",
        ),
        (
            "a tab",
            serde_json::json!(["agent\tuse"]),
            "access.audience: a value is visible ASCII characters, with no space or control character",
        ),
        (
            "a non-ASCII character",
            serde_json::json!(["agent.use:é"]),
            "access.audience: a value is visible ASCII characters, with no space or control character",
        ),
        (
            "33 values",
            many(33, 3),
            "Too many: 33: must have at most 32 items",
        ),
        (
            "65 characters",
            many(1, 65),
            "Too long: may not be more than 64 bytes",
        ),
    ] {
        match audience_validates(Some(audience)) {
            Ok(()) => panic!("{what} was accepted"),
            Err(errors) => assert!(errors.contains(&reason.to_owned()), "{what}: {errors:#?}"),
        }
    }
}

#[test]
fn valid_examples_pass_every_cel_rule() {
    for file in valid_dirs().iter().flat_map(|d| yaml_files(d)) {
        for doc in documents(&file) {
            if let Err(errors) = validate(&doc) {
                panic!("{} was refused: {errors:#?}", file.display());
            }
        }
    }
}

fn expectation(path: &Path) -> String {
    let text = fs::read_to_string(path).expect("readable");
    text.lines()
        .find_map(|l| l.strip_prefix("# expect: "))
        .unwrap_or_else(|| panic!("{} has no `# expect:` line", path.display()))
        .trim()
        .to_owned()
}

/// The stored object an invalid example updates: its `# old: <path>` line names a file, relative to the example's directory.
/// An example with no such line is a creation. A transition rule (`oldSelf`) is judged only against an old object.
fn stored_object(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).expect("readable");
    let old = text.lines().find_map(|l| l.strip_prefix("# old: "))?;
    let file = path.parent().expect("a directory").join(old.trim());
    Some(documents(&file).remove(0))
}

#[test]
fn each_invalid_example_is_refused_for_the_reason_it_states() {
    let files: Vec<PathBuf> = invalid_dirs().iter().flat_map(|d| yaml_files(d)).collect();
    assert!(!files.is_empty());
    for file in files {
        let docs = documents(&file);
        assert_eq!(
            docs.len(),
            1,
            "{}: one document, so the whole file is refused",
            file.display()
        );
        let expected = expectation(&file);
        let kind = docs[0]["kind"].as_str().expect("kind");
        match validate_update_with(&schema_for(kind), &docs[0], stored_object(&file).as_ref()) {
            Ok(()) => panic!("{} was accepted", file.display()),
            Err(errors) => assert!(
                errors.contains(&expected),
                "{}: expected {expected:?}, got {errors:#?}",
                file.display()
            ),
        }
    }
}

#[test]
fn every_cel_rule_has_an_invalid_example() {
    let expected: Vec<String> = invalid_dirs()
        .iter()
        .flat_map(|d| yaml_files(d))
        .map(|f| expectation(&f))
        .collect();
    let mut messages = Vec::new();
    for crd in crds() {
        let v = serde_json::to_value(&crd).expect("serialises");
        collect_messages(&v, &mut messages);
    }
    assert!(!messages.is_empty());
    for m in messages {
        assert!(
            expected.contains(&m),
            "no examples/invalid file expects {m:?}"
        );
    }
}

fn collect_messages(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(map) => {
            if let Some(Value::Array(rules)) = map.get("x-kubernetes-validations") {
                out.extend(
                    rules
                        .iter()
                        .filter_map(|r| r["message"].as_str().map(str::to_owned)),
                );
            }
            map.values().for_each(|c| collect_messages(c, out));
        }
        Value::Array(items) => items.iter().for_each(|c| collect_messages(c, out)),
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------------
// The bounds of the schema. A CEL rule has a message the test above looks up; a bound has none, so
// each bound is named here with the example that exercises it, and the test below proves the example
// states the message of that bound: with the keyword taken out of the schema the message is gone.

/// `(kind, path, keyword, example)`. The path starts at the object: `[]` is an item of a list and
/// `{}` the value of a map. The example is a file of `examples/invalid`, without `.yaml`.
const BOUND_EXAMPLES: &[(&str, &str, &str, &str)] = &[
    // the tools that wait for a yes (K12)
    (
        "AgentConfig",
        "spec.tools.mcpServers{}.requireApproval",
        "maxItems",
        "mcp-server-require-approval-too-many",
    ),
    (
        "AgentConfig",
        "spec.tools.mcpServers{}.requireApproval[]",
        "maxLength",
        "mcp-server-require-approval-name-too-long",
    ),
    (
        "ToolProvider",
        "spec.mcp.requireApproval",
        "maxItems",
        "tool-provider-require-approval-too-many",
    ),
    (
        "ToolProvider",
        "spec.mcp.requireApproval[]",
        "maxLength",
        "tool-provider-require-approval-name-too-long",
    ),
    (
        "ToolUniverse",
        "spec.mcpServers{}.requireApproval",
        "maxItems",
        "tool-universe-require-approval-too-many",
    ),
    (
        "ToolUniverse",
        "spec.mcpServers{}.requireApproval[]",
        "maxLength",
        "tool-universe-require-approval-name-too-long",
    ),
    (
        "ToolProvider",
        "spec.mcp.requireApproval[]",
        "minLength",
        "tool-provider-require-approval-name-empty",
    ),
    // audienceTokens: the bounds the platform's validator already enforces
    (
        "AgentConfig",
        "spec.environment.audienceTokens[].audience",
        "maxLength",
        "token-projected-audience-too-long",
    ),
    // the shared environment (AD-023): its lists are bounded because its CEL rules iterate them
    (
        "AgentEnvironment",
        "spec.volumes",
        "maxItems",
        "environment-volumes-too-many",
    ),
    (
        "AgentEnvironment",
        "spec.audienceTokens",
        "maxItems",
        "environment-tokens-too-many",
    ),
    (
        "AgentEnvironment",
        "spec.audienceTokens[].audience",
        "maxLength",
        "environment-token-audience-too-long",
    ),
    (
        "AgentEnvironment",
        "spec.audienceTokens[].name",
        "maxLength",
        "environment-token-name-too-long",
    ),
    (
        "AgentEnvironment",
        "spec.volumes[].name",
        "maxLength",
        "environment-volume-name-too-long",
    ),
    // access.audience (AD-028)
    (
        "AgentService",
        "spec.access.audience",
        "maxItems",
        "audience-too-many",
    ),
    ("AgentService", "spec.owner", "maxLength", "owner-too-long"),
    (
        "AgentService",
        "spec.account",
        "maxLength",
        "account-too-long",
    ),
    (
        "AgentService",
        "spec.access.audience[]",
        "maxLength",
        "audience-value-too-long",
    ),
    (
        "AgentService",
        "spec.access.audience[]",
        "minLength",
        "audience-value-empty",
    ),
    // the release channels (AD-059, §10a): at most 8 channels, and a `defaultChannel` of at most 32
    (
        "AgentService",
        "spec.release.channels",
        "maxProperties",
        "release-channels-too-many",
    ),
    (
        "AgentService",
        "spec.release.defaultChannel",
        "maxLength",
        "release-default-channel-too-long",
    ),
    // the reasoning levels of a ModelEndpoint (ADR 0063)
    (
        "ModelEndpoint",
        "spec.reasoning",
        "maxProperties",
        "endpoint-reasoning-too-many",
    ),
    (
        "ModelEndpoint",
        "spec.reasoning{}.efforts",
        "maxItems",
        "endpoint-reasoning-efforts-too-many",
    ),
    // the references (AD-029) and the map of servers their rules are priced by
    (
        "AgentConfig",
        "spec.model.endpointRef.name",
        "minLength",
        "model-ref-name-empty",
    ),
    (
        "AgentConfig",
        "spec.tools.mcpServers",
        "maxProperties",
        "mcp-servers-too-many",
    ),
    // `when` of an MCP server (adam-rs ADR 0066): at most 16 keywords of at most 64 characters
    (
        "AgentConfig",
        "spec.tools.mcpServers{}.when.keywords",
        "maxItems",
        "mcp-server-when-keywords-too-many",
    ),
    (
        "AgentConfig",
        "spec.tools.mcpServers{}.when.keywords[]",
        "maxLength",
        "mcp-server-when-keyword-too-long",
    ),
    // AD-054: the variables of an a2a image
    (
        "AgentConfig",
        "spec.harness.a2a.env",
        "maxItems",
        "a2a-env-too-many",
    ),
    (
        "AgentConfig",
        "spec.model.extraBody",
        "maxProperties",
        "extra-body-too-many",
    ),
    (
        "AgentConfig",
        "spec.tools.mcpServers{}.providerRef.name",
        "minLength",
        "mcp-server-provider-ref-name-empty",
    ),
    // #72: the sign-in of `auth: device` and what the model reads
    (
        "AgentConfig",
        "spec.model.inputModalities",
        "maxItems",
        "model-input-modalities-too-many",
    ),
    (
        "AgentConfig",
        "spec.model.oauth.issuer",
        "maxLength",
        "model-oauth-issuer-too-long",
    ),
    (
        "AgentConfig",
        "spec.model.oauth.clientId",
        "maxLength",
        "model-oauth-client-id-too-long",
    ),
    (
        "AgentConfig",
        "spec.model.oauth.scope",
        "maxLength",
        "model-oauth-scope-too-long",
    ),
    // #75: push notifications and the card's signature
    (
        "AgentService",
        "spec.interfaces.a2a.push.allowedUrls",
        "maxItems",
        "a2a-push-urls-too-many",
    ),
    (
        "AgentService",
        "spec.interfaces.a2a.push.allowedUrls[]",
        "maxLength",
        "a2a-push-url-too-long",
    ),
    (
        "AgentService",
        "spec.interfaces.a2a.cardSigning.keyId",
        "maxLength",
        "a2a-card-signing-key-id-too-long",
    ),
    (
        "AgentService",
        "spec.interfaces.a2a.cardSigning.jku",
        "maxLength",
        "a2a-card-signing-jku-too-long",
    ),
    // AccessPolicy (AD-091): the audience has the bounds of access.audience
    (
        "AccessPolicy",
        "spec.title",
        "minLength",
        "access-policy-title-empty",
    ),
    (
        "AccessPolicy",
        "spec.title",
        "maxLength",
        "access-policy-title-too-long",
    ),
    (
        "AccessPolicy",
        "spec.audience",
        "maxItems",
        "access-policy-audience-too-many",
    ),
    (
        "AccessPolicy",
        "spec.audience[]",
        "minLength",
        "access-policy-audience-value-empty",
    ),
    (
        "AccessPolicy",
        "spec.audience[]",
        "maxLength",
        "access-policy-audience-value-too-long",
    ),
    // ModelEndpoint
    (
        "ModelEndpoint",
        "spec.title",
        "minLength",
        "model-endpoint-title-empty",
    ),
    (
        "ModelEndpoint",
        "spec.title",
        "maxLength",
        "model-endpoint-title-too-long",
    ),
    (
        "ModelEndpoint",
        "spec.baseUrl.secretRef.name",
        "minLength",
        "model-endpoint-base-url-secret-name-empty",
    ),
    (
        "ModelEndpoint",
        "spec.baseUrl.secretRef.key",
        "minLength",
        "model-endpoint-base-url-secret-key-empty",
    ),
    (
        "ModelEndpoint",
        "spec.apiKeySecretRef.name",
        "minLength",
        "model-endpoint-api-key-name-empty",
    ),
    (
        "ModelEndpoint",
        "spec.apiKeySecretRef.key",
        "minLength",
        "model-endpoint-api-key-key-empty",
    ),
    (
        "ModelEndpoint",
        "spec.models",
        "maxItems",
        "model-endpoint-models-too-many",
    ),
    // AgentRoute (AD-090)
    (
        "AgentRoute",
        "spec.hostnames",
        "maxItems",
        "agent-route-hostnames-too-many",
    ),
    (
        "AgentRoute",
        "spec.hostnames[]",
        "maxLength",
        "agent-route-hostname-too-long",
    ),
    // ToolUniverse (AD-089)
    (
        "ToolUniverse",
        "spec.extends",
        "maxItems",
        "tool-universe-extends-too-many",
    ),
    (
        "ToolUniverse",
        "spec.extends[].name",
        "maxLength",
        "tool-universe-extends-name-too-long",
    ),
    (
        "ToolUniverse",
        "spec.mcpServers",
        "maxProperties",
        "tool-universe-servers-too-many",
    ),
    (
        "ToolUniverse",
        "spec.mcpServers{}.include",
        "maxItems",
        "tool-universe-include-too-many",
    ),
    (
        "ToolUniverse",
        "spec.mcpServers{}.include[]",
        "maxLength",
        "tool-universe-include-name-too-long",
    ),
    (
        "ToolUniverse",
        "spec.mcpServers{}.when.keywords",
        "maxItems",
        "tool-universe-when-keywords-too-many",
    ),
    (
        "ToolUniverse",
        "spec.mcpServers{}.when.keywords[]",
        "maxLength",
        "tool-universe-when-keyword-too-long",
    ),
    // SecurityProfile (AD-089)
    (
        "SecurityProfile",
        "spec.title",
        "minLength",
        "security-profile-title-empty",
    ),
    (
        "SecurityProfile",
        "spec.title",
        "maxLength",
        "security-profile-title-too-long",
    ),
    (
        "SecurityProfile",
        "spec.capabilities.drop",
        "maxItems",
        "security-profile-capabilities-drop-too-many",
    ),
    (
        "SecurityProfile",
        "spec.capabilities.add",
        "maxItems",
        "security-profile-capabilities-add-too-many",
    ),
    // ToolProvider
    (
        "ToolProvider",
        "spec.title",
        "minLength",
        "tool-provider-title-empty",
    ),
    (
        "ToolProvider",
        "spec.title",
        "maxLength",
        "tool-provider-title-too-long",
    ),
    (
        "ToolProvider",
        "spec.mcp.url",
        "minLength",
        "tool-provider-url-empty",
    ),
    (
        "ToolProvider",
        "spec.mcp.url",
        "maxLength",
        "tool-provider-url-too-long",
    ),
    (
        "ToolProvider",
        "spec.mcp.headers",
        "maxProperties",
        "tool-provider-headers-too-many",
    ),
    (
        "ToolProvider",
        "spec.mcp.headers{}.secretRef.name",
        "minLength",
        "tool-provider-header-secret-name-empty",
    ),
    (
        "ToolProvider",
        "spec.mcp.headers{}.secretRef.key",
        "minLength",
        "tool-provider-header-secret-key-empty",
    ),
    (
        "ToolProvider",
        "spec.mcp.tools",
        "maxItems",
        "tool-provider-tools-too-many",
    ),
    (
        "ToolProvider",
        "spec.mcp.when.keywords",
        "maxItems",
        "tool-provider-when-keywords-too-many",
    ),
    (
        "ToolProvider",
        "spec.mcp.when.keywords[]",
        "maxLength",
        "tool-provider-when-keyword-too-long",
    ),
    (
        "ToolProvider",
        "spec.mcp.when.keywords[]",
        "minLength",
        "tool-provider-when-keyword-empty",
    ),
    // the snapshot of a revision (AD-088): every string, list and map the immutability rules read is bounded
    (
        "AgentRevision",
        "spec.serviceRef.name",
        "maxLength",
        "revision-service-name-too-long",
    ),
    (
        "AgentRevision",
        "spec.source.configRef.name",
        "maxLength",
        "revision-config-name-too-long",
    ),
    (
        "AgentRevision",
        "spec.resolved.digest",
        "maxLength",
        "revision-digest-too-long",
    ),
    (
        "AgentRevision",
        "spec.resolved.environmentDigest",
        "maxLength",
        "revision-environment-digest-too-long",
    ),
    (
        "AgentRevision",
        "spec.resolved.toolsDigest",
        "maxLength",
        "revision-tools-digest-too-long",
    ),
    (
        "AgentRevision",
        "spec.resolved.securityDigest",
        "maxLength",
        "revision-security-digest-too-long",
    ),
    (
        "AgentRevision",
        "spec.resolved.image",
        "maxLength",
        "revision-image-too-long",
    ),
    (
        "AgentRevision",
        "spec.resolved.providerTools",
        "maxProperties",
        "revision-provider-tools-too-many",
    ),
    (
        "AgentRevision",
        "spec.resolved.providerTools{}",
        "maxItems",
        "revision-provider-tools-tools-too-many",
    ),
    (
        "AgentRevision",
        "spec.resolved.providerTools{}[]",
        "maxLength",
        "revision-provider-tool-name-too-long",
    ),
    (
        "AgentRevision",
        "spec.resolved.modelProfiles",
        "maxLength",
        "revision-model-profiles-too-long",
    ),
    (
        "AgentRevision",
        "metadata.name",
        "maxLength",
        "revision-name-too-long",
    ),
];

const BOUND_KEYWORDS: [&str; 4] = ["minLength", "maxLength", "maxItems", "maxProperties"];

type Site = (String, String, &'static str);

/// Every bound of a schema, with the path it is at.
fn sites(schema: &Value, kind: &str, path: &str, out: &mut Vec<Site>) {
    for keyword in BOUND_KEYWORDS {
        if schema.get(keyword).is_some() {
            out.push((kind.to_owned(), path.to_owned(), keyword));
        }
    }
    if let Some(properties) = schema["properties"].as_object() {
        for (name, child) in properties {
            let at = if path.is_empty() {
                name.clone()
            } else {
                format!("{path}.{name}")
            };
            sites(child, kind, &at, out);
        }
    }
    if schema["items"].is_object() {
        sites(&schema["items"], kind, &format!("{path}[]"), out);
    }
    if schema["additionalProperties"].is_object() {
        sites(
            &schema["additionalProperties"],
            kind,
            &format!("{path}{{}}"),
            out,
        );
    }
}

/// The JSON pointer into a schema of a path as `sites` writes it.
fn pointer_of(path: &str) -> String {
    let mut pointer = String::new();
    for segment in path.split('.') {
        let name = segment.trim_end_matches(['[', ']', '{', '}']);
        pointer.push_str(&format!("/properties/{name}"));
        let mut rest = &segment[name.len()..];
        while !rest.is_empty() {
            if let Some(more) = rest.strip_prefix("[]") {
                pointer.push_str("/items");
                rest = more;
            } else if let Some(more) = rest.strip_prefix("{}") {
                pointer.push_str("/additionalProperties");
                rest = more;
            } else {
                panic!("{segment}: unexpected {rest:?}");
            }
        }
    }
    pointer
}

/// Every size bound of the four CRDs, and every bound of the two kinds of the dashboard, must be
/// in the table: a new one fails here until it has an example.
///
/// **A bound of a `status` is exempt** (`status.sleep.wakeAtSeen`, ANR-1067): only the operator writes a status, through
/// the subresource, and an API server drops the `status` of an object that is created, so no invalid example could
/// be refused (the `kind` job would find it admitted). The operator's own tests hold such a bound
/// (`wake::seen_of`).
fn needs_an_example(site: &Site) -> bool {
    !site.1.starts_with("status.")
        && (site.2 != "minLength"
            || [
                "ModelEndpoint",
                "ToolProvider",
                "SecurityProfile",
                "AccessPolicy",
            ]
            .contains(&site.0.as_str()))
}

#[test]
fn every_bound_of_the_fields_d1_added_has_an_invalid_example_that_exercises_it() {
    let mut found = Vec::new();
    for crd in crds() {
        let kind = crd.spec.names.kind.clone();
        sites(&schema_for(&kind), &kind, "", &mut found);
    }
    let table: Vec<Site> = BOUND_EXAMPLES
        .iter()
        .map(|(kind, path, keyword, _)| ((*kind).to_owned(), (*path).to_owned(), *keyword))
        .collect();
    for site in found.iter().filter(|s| needs_an_example(s)) {
        assert!(
            table.contains(site),
            "the bound {site:?} has no invalid example: add the file to examples/invalid and a row to BOUND_EXAMPLES"
        );
    }
    for (site, (_, _, _, file)) in table.iter().zip(BOUND_EXAMPLES) {
        assert!(
            found.contains(site),
            "{site:?} is not a bound of the schema any more: a stale row of BOUND_EXAMPLES"
        );
        let path = invalid_dirs()
            .iter()
            .map(|d| d.join(format!("{file}.yaml")))
            .find(|p| p.exists())
            .unwrap_or_else(|| panic!("no example {file}.yaml in an invalid directory"));
        let doc = documents(&path).remove(0);
        assert_eq!(doc["kind"], site.0.as_str(), "{}", path.display());
        let expected = expectation(&path);
        let errors = validate(&doc).expect_err(&format!("{} was accepted", path.display()));
        assert!(
            errors.contains(&expected),
            "{}: expected {expected:?}, got {errors:#?}",
            path.display()
        );
        // and the message is this bound's: without the keyword the object is no longer refused with
        // it (it may still be refused by a rule: an empty audience value is not visible ASCII either)
        let mut schema = schema_for(&site.0);
        let at = pointer_of(&site.1);
        let removed = schema
            .pointer_mut(&at)
            .and_then(Value::as_object_mut)
            .and_then(|bound| bound.remove(site.2));
        assert!(removed.is_some(), "{site:?}: nothing at {at}");
        if let Err(errors) = validate_with(&schema, &doc) {
            assert!(
                !errors.contains(&expected),
                "{}: still refused with {expected:?} without {site:?}: {errors:#?}",
                path.display()
            );
        }
    }
}
