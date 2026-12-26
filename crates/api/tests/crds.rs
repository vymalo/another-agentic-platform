//! The generated CRDs: identity, every CEL rule §59a and §60a list, and the schema bounds those rules need.

#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may

use aap_api::{
    AccessPolicy, AgentConfig, AgentEnvironment, AgentRevision, AgentRoute, AgentService, GROUP,
    ModelEndpoint, SecurityProfile, ToolProvider, ToolUniverse, VERSION, crds,
};
use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition;
use kube::core::CustomResourceExt;
use serde_json::Value;

fn schema_of(crd: &CustomResourceDefinition) -> Value {
    let schema = crd.spec.versions[0]
        .schema
        .as_ref()
        .and_then(|s| s.open_api_v3_schema.as_ref())
        .expect("a derived CRD has a schema");
    serde_json::to_value(schema).expect("a schema serialises")
}

/// Every `(rule, message)` of `x-kubernetes-validations` in a schema, at any depth.
fn validations(v: &Value, out: &mut Vec<(String, String)>) {
    match v {
        Value::Object(map) => {
            if let Some(Value::Array(rules)) = map.get("x-kubernetes-validations") {
                for r in rules {
                    out.push((
                        r["rule"].as_str().unwrap_or_default().to_owned(),
                        r["message"].as_str().unwrap_or_default().to_owned(),
                    ));
                }
            }
            map.values().for_each(|c| validations(c, out));
        }
        Value::Array(items) => items.iter().for_each(|c| validations(c, out)),
        _ => {}
    }
}

fn all_rules() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for crd in crds() {
        validations(&schema_of(&crd), &mut out);
    }
    out
}

#[test]
fn every_kind_is_namespaced_v1alpha1_of_the_platform_group() {
    let all = crds();
    let names: Vec<_> = all
        .iter()
        .filter_map(|c| c.metadata.name.as_deref())
        .collect();
    assert_eq!(
        names,
        [
            "agentconfigs.agents.vymalo.com",
            "agentservices.agents.vymalo.com",
            "modelendpoints.agents.vymalo.com",
            "toolproviders.agents.vymalo.com",
            "agentroutes.agents.vymalo.com",
            "tooluniverses.agents.vymalo.com",
            "accesspolicies.agents.vymalo.com",
            "securityprofiles.agents.vymalo.com",
            "agentenvironments.agents.vymalo.com",
            "agentrevisions.agents.vymalo.com"
        ]
    );
    for crd in &all {
        assert_eq!(crd.spec.group, GROUP);
        assert_eq!(crd.spec.group, "agents.vymalo.com");
        assert_eq!(crd.spec.scope, "Namespaced");
        assert_eq!(crd.spec.versions.len(), 1);
        let v = &crd.spec.versions[0];
        assert_eq!(v.name, VERSION);
        assert_eq!(v.name, "v1alpha1");
        assert!(v.served && v.storage);
        // Every kind has a status the controller writes: the two of §59a, and (K2) the two of §60a, whose status says
        // who uses them, whether they are valid and whether their agents are Ready.
        let has_status = v.subresources.as_ref().is_some_and(|s| s.status.is_some());
        assert!(has_status, "status subresource of {}", crd.spec.names.kind);
    }
    assert_eq!(AgentService::crd().spec.names.kind, "AgentService");
    assert_eq!(AgentConfig::crd().spec.names.kind, "AgentConfig");
    assert_eq!(ModelEndpoint::crd().spec.names.plural, "modelendpoints");
    assert_eq!(ToolProvider::crd().spec.names.plural, "toolproviders");
    assert_eq!(AgentRoute::crd().spec.names.plural, "agentroutes");
    assert_eq!(ToolUniverse::crd().spec.names.plural, "tooluniverses");
    assert_eq!(AccessPolicy::crd().spec.names.plural, "accesspolicies");
    assert_eq!(SecurityProfile::crd().spec.names.plural, "securityprofiles");
    assert_eq!(
        AgentEnvironment::crd().spec.names.plural,
        "agentenvironments"
    );
}

/// The rules §59a, "Validation", lists for the CRD. `(rule, message)`.
const SPEC_RULES: &[(&str, &str)] = &[
    // K1, adam-rs's rule: an enabled A2A surface has a token (no token, no server)
    (
        "(has(self.enabled) && !self.enabled) || has(self.bearerTokensSecretRef)",
        "interfaces.a2a needs bearerTokensSecretRef: no token, no server",
    ),
    // interfaces.responses.enabled and interfaces.mcp.enabled must be false (one field type, used twice)
    (
        "self == false",
        "v0 serves A2A only: this interface cannot be enabled",
    ),
    // exactly one of store.postgres.secretRef, store.postgres.cnpg, store.postgres.shared and store.postgres.cnpgRef
    (
        "[has(self.secretRef), has(self.cnpg), has(self.shared), has(self.cnpgRef)].filter(x, x).size() == 1",
        "exactly one of store.postgres.secretRef, store.postgres.cnpg, store.postgres.shared and store.postgres.cnpgRef",
    ),
    // a cnpgRef names a Database and a secretRef together, or neither (AD-092)
    (
        "has(self.database) == has(self.secretRef)",
        "secretRef is required with database, and only then",
    ),
    // exactly one of github.app, github.token, github.identity and github.none
    (
        "[has(self.app), has(self.token), has(self.identity), has(self.none)].filter(x, x).size() == 1",
        "exactly one of github.app, github.token, github.identity and github.none",
    ),
    // exactly one of references.configMapKeyRef and references.secretKeyRef (#76)
    (
        "has(self.configMapKeyRef) != has(self.secretKeyRef)",
        "exactly one of references.configMapKeyRef and references.secretKeyRef",
    ),
    // exactly one of app.installationId and app.owners
    (
        "has(self.installationId) != has(self.owners)",
        "exactly one of github.app.installationId and github.app.owners",
    ),
    // exactly one of agent.folder.files and agent.folder.configMapRef
    (
        "has(self.files) != has(self.configMapRef)",
        "exactly one of agent.folder.files and agent.folder.configMapRef",
    ),
    // exactly one of folder and embedded
    (
        "has(self.folder) != has(self.embedded)",
        "exactly one of agent.folder and agent.embedded",
    ),
    // binary: adam-agent is a folder agent, or the coder profile (embedded and the coder block)
    (
        "self.binary != 'adam-agent' || (has(self.agent.folder) && !has(self.coder)) || (has(self.agent.embedded) && has(self.coder))",
        "binary adam-agent needs agent.folder and no coder block (a folder agent), or agent.embedded and the coder block (the coder profile)",
    ),
    // maxAccessTier of an agent folder is not the coder's
    (
        "!has(self.maxAccessTier) || (self.binary == 'adam-agent' && has(self.agent.folder))",
        "maxAccessTier is for an agent folder; the coder has coder.maxAccessTier",
    ),
    // scaling.front only with topology: split
    (
        "!has(self.front) || self.topology == 'split'",
        "scaling.front is only allowed with topology: split",
    ),
    // AD-058, sleep when idle: the three durations and their dependence on idleTimeout
    (
        "self.matches('^[1-9][0-9]*[smh]$') && duration(self) >= duration('1m') && duration(self) <= duration('24h')",
        "scaling.idleTimeout is a duration from 1m to 24h, such as 15m",
    ),
    (
        "self.matches('^[1-9][0-9]*[smh]$') && duration(self) >= duration('10s') && duration(self) <= duration('1h')",
        "scaling.wakeAhead is a duration from 10s to 1h, such as 2m",
    ),
    (
        "self.matches('^[1-9][0-9]*[smh]$') && duration(self) >= duration('5s') && duration(self) <= duration('5m')",
        "scaling.wakeTimeout is a duration from 5s to 5m, such as 60s",
    ),
    (
        "has(self.idleTimeout) || (!has(self.wakeAhead) && !has(self.wakeTimeout))",
        "scaling.wakeAhead and scaling.wakeTimeout need scaling.idleTimeout",
    ),
    // AD-075: a probe is the way to ask whether the agent holds work, which only matters when it may sleep
    (
        "has(self.idleTimeout) || !has(self.activityProbe)",
        "scaling.activityProbe needs scaling.idleTimeout",
    ),
    // AD-075: the probe's path is a path
    (
        "self.startsWith('/')",
        "scaling.activityProbe.httpGet.path is an absolute path: it starts with `/`",
    ),
    // beyond the list, same shape: a model endpoint is a value or a Secret key (an AgentConfig's
    // model.baseUrl and a ModelEndpoint's baseUrl)
    (
        "has(self.value) != has(self.secretRef)",
        "exactly one of baseUrl.value and baseUrl.secretRef",
    ),
    // §60a, AD-029: a model is an endpointRef, or the inline address and key, never both
    (
        "!has(self.endpointRef) || (!has(self.baseUrl) && !has(self.apiKeySecretRef))",
        "model.endpointRef is exclusive with model.baseUrl and model.apiKeySecretRef",
    ),
    // ... and the inline form stays complete: the schema used to require both fields
    (
        "has(self.endpointRef) || (has(self.baseUrl) && (has(self.apiKeySecretRef) != (has(self.auth) && (self.auth == 'injector' || self.auth == 'device'))))",
        "model needs an endpointRef, or a baseUrl with an apiKeySecretRef (a baseUrl alone, with no key, when auth is injector or device)",
    ),
    // #72: the sign-in of `auth: device` is `model.oauth`, and only that mode takes one; the model reads text
    (
        "(has(self.auth) && self.auth == 'device') == has(self.oauth)",
        "model.oauth goes with model.auth device, and model.auth device needs model.oauth",
    ),
    (
        "!has(self.inputModalities) || self.inputModalities.exists(m, m == 'text')",
        "model.inputModalities includes text",
    ),
    // #72: adam exits 78 when more sessions work at once than may be open (`maxOpen` is 16 unless it is set)
    (
        "!has(self.maxWorking) || self.maxWorking <= (has(self.maxOpen) ? self.maxOpen : 16)",
        "sessions.maxWorking is at most sessions.maxOpen (16 when maxOpen is not set): adam exits 78 on a conflict",
    ),
    // #75: push and the card's signature settle the A2A server, so they need it on; push is https only
    (
        "(has(self.enabled) && self.enabled) || (!has(self.push) && !has(self.cardSigning))",
        "interfaces.a2a.push and interfaces.a2a.cardSigning need interfaces.a2a.enabled: they settle how the A2A server behaves",
    ),
    (
        "self.allowedUrls.all(u, !u.startsWith('http://'))",
        "push.allowedUrls: plain http is refused (push webhooks are https; http is for a loopback webhook in development only)",
    ),
    // §60a, AD-029: an MCP server is a providerRef, or the inline url and headers, never both
    (
        "!has(self.providerRef) || (!has(self.url) && (!has(self.headers) || self.headers.size() == 0))",
        "mcpServers.providerRef is exclusive with url and headers",
    ),
    // ... and the inline form stays complete: the schema used to require the url
    (
        "has(self.providerRef) || has(self.url)",
        "an MCP server needs a url, or a providerRef",
    ),
    // AD-054: an adam-rs agent needs a model; an a2a image brings its own
    (
        "self.harness.type != 'adam-rs' || has(self.model)",
        "harness.type adam-rs needs spec.model",
    ),
    // AD-054: one harness, never both
    (
        "self.type != 'adam-rs' || (has(self.adam) && !has(self.a2a))",
        "harness.type adam-rs needs harness.adam and no harness.a2a",
    ),
    (
        "self.type != 'a2a' || (has(self.a2a) && !has(self.adam))",
        "harness.type a2a needs harness.a2a and no harness.adam",
    ),
    // AD-054: the paths an a2a image serves are paths
    (
        "self.cardPath.startsWith('/')",
        "harness.a2a.cardPath is an absolute path: it starts with `/`",
    ),
    (
        "self.healthPath.startsWith('/')",
        "harness.a2a.healthPath is an absolute path: it starts with `/`",
    ),
    // AD-054: a variable of an a2a image is a plain value or a Secret key, never both
    (
        "has(self.value) != has(self.secretKeyRef)",
        "an a2a environment variable has exactly one of value and secretKeyRef",
    ),
    // §60a, AD-028: access.audience, whose count and lengths are bounds of the schema (below)
    (
        "!self.exists(a, a == '*') || self.size() == 1",
        "access.audience: the value * is only allowed alone",
    ),
    (
        "self.all(a, a.matches('^[!-~]+$'))",
        "access.audience: a value is visible ASCII characters, with no space or control character",
    ),
    // AD-091: the audience of an AccessPolicy, the grammar of access.audience, whose bounds are in the schema (below)
    (
        "!self.exists(a, a == '*') || self.size() == 1",
        "AccessPolicy audience: the value * is only allowed alone",
    ),
    (
        "self.all(a, a.matches('^[!-~]+$'))",
        "AccessPolicy audience: a value is visible ASCII characters, with no space or control character",
    ),
    // AD-089: a SecurityProfile restates the operator's fixed hardening at its safe value only; its bounds are in the schema (below)
    (
        "self == true",
        "SecurityProfile runAsNonRoot can only be true: the operator always runs agents as a non-root user",
    ),
    (
        "self == false",
        "SecurityProfile privileged can only be false: an agent never runs privileged",
    ),
    (
        "self == false",
        "SecurityProfile hostNetwork can only be false: an agent never shares the host network",
    ),
    (
        "self == false",
        "SecurityProfile hostPID can only be false: an agent never shares the host process namespace",
    ),
    (
        "self.all(c, c == 'ALL')",
        "SecurityProfile capabilities.drop can only be [ALL]",
    ),
    (
        "self.size() == 0",
        "SecurityProfile capabilities.add must be empty: an agent never gains a capability",
    ),
    (
        "self == false",
        "SecurityProfile filesystem.allowHostPath can only be false: an agent never mounts the node's files",
    ),
    (
        "self == 'allow'",
        "SecurityProfile networking.defaultEgress deny is refused: egress allow-lists are not built yet",
    ),
    // AD-059, §10a: the release channels (R1), whose count and length are bounds of the schema (below)
    (
        "self.channels.all(k, k.size() <= 32 && k.matches('^[a-z0-9]([a-z0-9-]*[a-z0-9])?$'))",
        "release.channels: a channel name is at most 32 characters of lower-case letters, digits and -, starting and ending with a letter or a digit",
    ),
    (
        "self.defaultChannel in self.channels",
        "release.defaultChannel names one of release.channels",
    ),
    // AD-088: a channel names a config or a revision, never both and never neither
    (
        "has(self.configRef) != has(self.revisionRef)",
        "a channel names exactly one of configRef and revisionRef",
    ),
    // AD-090: the hostnames of an AgentRoute
    (
        "self.all(h, size(h) <= 253 && h.matches('^([a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?[.])+[a-z0-9]([-a-z0-9]{0,61}[a-z0-9])?$'))",
        "hostnames: each is a lowercase DNS name of two or more labels, at most 253 characters",
    ),
    (
        "self.all(h, !h.contains('*'))",
        "hostnames: a wildcard is not allowed",
    ),
    (
        "self.all(h, self.exists_one(x, x == h))",
        "hostnames: each is listed once",
    ),
    // AD-089: a provider is visible to external MCP clients only once the MCP interface is served
    (
        "!has(self.externalMcp) || !self.externalMcp",
        "visibility.externalMcp is false while the MCP interface is refused (interfaces.mcp.enabled must be false)",
    ),
    // AD-088 to AD-091: a shared kind is named by a `*Ref` or written inline, never both
    (
        "(!has(self.environmentRef) || !has(self.environment) || (!has(self.environment.image) && !has(self.environment.resources) && !has(self.environment.cache) && !has(self.environment.terminationGracePeriodSeconds) && (!has(self.environment.volumes) || self.environment.volumes.size() == 0) && (!has(self.environment.audienceTokens) || self.environment.audienceTokens.size() == 0)))",
        "environmentRef is exclusive with environment",
    ),
    (
        "(!has(self.securityRef) || !has(self.security) || (!has(self.security.runAsUser) && !has(self.security.runAsGroup) && !has(self.security.fsGroup) && !has(self.security.fsGroupChangePolicy)))",
        "securityRef is exclusive with security",
    ),
    (
        "(!has(self.toolUniverseRef) || !has(self.tools) || (!has(self.tools.githubMcp) && (!has(self.tools.mcpServers) || self.tools.mcpServers.size() == 0) && (!has(self.tools.allowInsecureHttp) || !self.tools.allowInsecureHttp)))",
        "toolUniverseRef is exclusive with tools",
    ),
    (
        "!(has(self.authorization) && has(self.access) && has(self.access.audience))",
        "authorization.policyRef is exclusive with access.audience",
    ),
    // AD-089: a ToolUniverse
    (
        "!has(self.extends) || self.extends.all(e, self.extends.exists_one(x, x.name == e.name))",
        "extends: each universe is listed once",
    ),
    (
        "!has(self.providerRef) || (!has(self.url) && (!has(self.headers) || self.headers.size() == 0))",
        "a universe's mcpServers entry: providerRef is exclusive with url and headers",
    ),
    (
        "has(self.providerRef) || has(self.url)",
        "a universe's mcpServers entry needs a url, or a providerRef",
    ),
    (
        "!has(self.include) || self.include.size() == 0 || has(self.providerRef)",
        "a universe's mcpServers entry: include needs a providerRef",
    ),
    // AD-023, AD-029: an AgentEnvironment, whose lists are bounded (below) so these rules can be priced
    (
        "!has(self.volumes) || self.volumes.all(v, self.volumes.filter(w, w.name == v.name).size() == 1)",
        "two volumes have the same name",
    ),
    (
        "!has(self.audienceTokens) || self.audienceTokens.all(t, self.audienceTokens.filter(u, u.name == t.name).size() == 1)",
        "two audience tokens have the same name",
    ),
    (
        "!has(self.audienceTokens) || !has(self.volumes) || self.audienceTokens.all(t, !self.volumes.exists(v, v.name == t.name))",
        "an audience token has the name of a volume",
    ),
    (
        "!has(self.volumes) || self.volumes.all(v, v.mountPath.startsWith('/'))",
        "a volume's mountPath is an absolute path: it starts with `/`",
    ),
    (
        "!has(self.audienceTokens) || self.audienceTokens.all(t, t.mountPath.startsWith('/'))",
        "an audience token's mountPath is an absolute path: it starts with `/`",
    ),
    // AD-088: an AgentRevision is immutable, and named for its service and number (this one is at the root of the schema)
    (
        "self == oldSelf",
        "an AgentRevision is immutable: its spec cannot change",
    ),
    (
        "self.metadata.name.startsWith(self.spec.serviceRef.name + '-r') && self.metadata.name.substring(self.spec.serviceRef.name.size() + 2) == string(self.spec.number)",
        "an AgentRevision is named <serviceRef.name>-r<number>",
    ),
];

#[test]
fn the_generated_crds_contain_every_cel_rule_of_the_spec() {
    let found = all_rules();
    for (rule, message) in SPEC_RULES {
        assert!(
            found.iter().any(|(r, m)| r == rule && m == message),
            "missing rule {rule:?} with message {message:?}; the CRDs have {found:#?}"
        );
    }
}

#[test]
fn the_crds_contain_no_cel_rule_the_tests_do_not_know() {
    let known: Vec<_> = SPEC_RULES.iter().map(|(r, _)| *r).collect();
    for (rule, _) in all_rules() {
        assert!(
            known.contains(&rule.as_str()),
            "a CEL rule with no test: {rule:?}"
        );
    }
}

#[test]
fn a_secret_is_never_a_value() {
    // No string field of either schema is named like a secret value: a secret is a `secretRef`
    // object (a name and a key), or the object that holds one (`github.token`).
    fn leaks(v: &Value, path: &str, out: &mut Vec<String>) {
        match v {
            Value::Object(map) => {
                if let Some(Value::Object(props)) = map.get("properties") {
                    for (name, schema) in props {
                        let l = name.to_lowercase();
                        let secretish = ["token", "password", "apikey", "privatekey", "bearer"]
                            .iter()
                            .any(|w| l.contains(w));
                        let is_string =
                            schema.get("type").and_then(Value::as_str) == Some("string");
                        if secretish && is_string {
                            out.push(format!("{path}.{name}"));
                        }
                    }
                }
                map.iter()
                    .for_each(|(k, c)| leaks(c, &format!("{path}.{k}"), out));
            }
            Value::Array(items) => items.iter().for_each(|c| leaks(c, path, out)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    for crd in crds() {
        leaks(&schema_of(&crd), "", &mut found);
    }
    assert!(
        found.is_empty(),
        "string fields that look like secret values: {found:?}"
    );
}

fn property<'a>(schema: &'a Value, path: &[&str]) -> &'a Value {
    path.iter().fold(schema, |at, name| {
        at.get("properties")
            .and_then(|p| p.get(*name))
            .unwrap_or_else(|| panic!("no property {name} on the way to {path:?}"))
    })
}

#[test]
fn the_audience_is_at_most_32_values_of_1_to_64_characters() {
    // Bounds of the schema, not CEL rules: an API server prices a rule that walks a list by the
    // list's `maxItems` and the strings' `maxLength`, and refuses the CRD without them.
    let schema = schema_of(&AgentService::crd());
    let audience = property(&schema, &["spec", "access", "audience"]);
    assert_eq!(audience["type"], "array");
    assert_eq!(audience["maxItems"], 32);
    assert_eq!(audience["items"]["type"], "string");
    assert_eq!(audience["items"]["minLength"], 1);
    assert_eq!(audience["items"]["maxLength"], 64);
    // optional: absent and `[]` both mean administrators only, so it is not required, and the
    // CRD fills nothing in.
    let access = property(&schema, &["spec", "access"]);
    assert!(access.get("required").is_none(), "{access}");
    assert!(audience.get("default").is_none(), "{audience}");
}

#[test]
fn the_extra_mcp_servers_are_bounded_so_their_cel_rules_can_be_priced() {
    // The rules of one server run once per entry of this map: without `maxProperties` an API
    // server estimates the map at its largest and refuses the CRD (seen on kube-apiserver v1.35.8).
    let schema = schema_of(&AgentConfig::crd());
    let servers = property(&schema, &["spec", "tools", "mcpServers"]);
    assert_eq!(servers["maxProperties"], 32);
}

#[test]
fn the_references_and_the_image_are_optional_in_the_schema() {
    let schema = schema_of(&AgentConfig::crd());
    let required = |path: &[&str]| -> Vec<String> {
        property(&schema, path)["required"]
            .as_array()
            .map(|r| {
                r.iter()
                    .filter_map(|n| n.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    // model: only the alias is required; the address and key are the inline form's, or the endpoint's
    assert_eq!(required(&["spec", "model"]), ["model"]);
    // environment.image is optional (AD-029: the operator's default coder image)
    assert!(!required(&["spec", "environment"]).contains(&"image".to_owned()));
    // an MCP server: neither url nor providerRef is required by the schema; the CEL rules say one is
    let server = &property(&schema, &["spec", "tools", "mcpServers"])["additionalProperties"];
    assert!(server.get("required").is_none(), "{server}");
    // a reference names its object
    let provider_ref = &server["properties"]["providerRef"];
    for reference in [
        property(&schema, &["spec", "model", "endpointRef"]),
        provider_ref,
    ] {
        assert_eq!(reference["required"], serde_json::json!(["name"]));
        assert_eq!(reference["properties"]["name"]["minLength"], 1);
    }
}

/// A schema without the words around it: what a field accepts, not how it is described or
/// whether `null` is.
fn shape(v: &Value) -> Value {
    match v {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| !["description", "nullable"].contains(&k.as_str()))
                .map(|(k, c)| (k.clone(), shape(c)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(shape).collect()),
        other => other.clone(),
    }
}

#[test]
fn model_endpoint_and_tool_provider_have_the_shape_of_the_inline_forms() {
    // The same shapes as the inline forms, so a reference resolves into the entry the inline form
    // gives.
    let config = schema_of(&AgentConfig::crd());

    let endpoint = schema_of(&ModelEndpoint::crd());
    let spec = &endpoint["properties"]["spec"];
    let mut required: Vec<_> = spec["required"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    required.sort_unstable();
    assert_eq!(required, ["baseUrl", "title"]);
    let model = property(&config, &["spec", "model"]);
    for field in ["baseUrl", "apiKeySecretRef"] {
        assert_eq!(
            shape(&spec["properties"][field]),
            shape(&model["properties"][field]),
            "ModelEndpoint.spec.{field}"
        );
    }

    let provider = schema_of(&ToolProvider::crd());
    let mcp = &provider["properties"]["spec"]["properties"]["mcp"];
    assert_eq!(mcp["required"], serde_json::json!(["url"]));
    let servers = property(&config, &["spec", "tools", "mcpServers"]);
    let inline = &servers["additionalProperties"]["properties"];
    // The provider's map of headers has a bound the inline one does not (an inline server keeps
    // the schema it had, so an object stored before D1 stays as valid as it was).
    let mut headers = mcp["properties"]["headers"].clone();
    assert_eq!(headers["maxProperties"], 32);
    headers.as_object_mut().unwrap().remove("maxProperties");
    assert_eq!(shape(&headers), shape(&inline["headers"]), "headers");
    assert_eq!(
        shape(&mcp["properties"]["optional"]),
        shape(&inline["optional"]),
        "optional"
    );
}

#[test]
fn the_new_kinds_are_bounded_and_the_inline_forms_are_not_tightened() {
    // Sizes the dashboard's forms and the API server's cost estimate can rely on (the values are
    // in the README of this crate). Only the new kinds carry them.
    let endpoint = schema_of(&ModelEndpoint::crd());
    let spec = property(&endpoint, &["spec"]);
    assert_eq!(spec["properties"]["title"]["minLength"], 1);
    assert_eq!(spec["properties"]["title"]["maxLength"], 128);
    assert_eq!(spec["properties"]["models"]["maxItems"], 32);

    let provider = schema_of(&ToolProvider::crd());
    let spec = property(&provider, &["spec"]);
    assert_eq!(spec["properties"]["title"]["minLength"], 1);
    assert_eq!(spec["properties"]["title"]["maxLength"], 128);
    let mcp = &spec["properties"]["mcp"]["properties"];
    assert_eq!(mcp["url"]["minLength"], 1);
    assert_eq!(mcp["url"]["maxLength"], 2048);
    assert_eq!(mcp["headers"]["maxProperties"], 32);
    assert_eq!(mcp["tools"]["maxItems"], 32);

    let environment = schema_of(&AgentEnvironment::crd());
    let spec = property(&environment, &["spec"]);
    assert_eq!(spec["properties"]["volumes"]["maxItems"], 16);
    assert_eq!(spec["properties"]["audienceTokens"]["maxItems"], 8);

    // An object written before D1 is as valid as it was: no inline field got a bound.
    let config = schema_of(&AgentConfig::crd());
    let server = &property(&config, &["spec", "tools", "mcpServers"])["additionalProperties"];
    for bound in ["maxLength", "maxProperties", "maxItems"] {
        assert!(
            server["properties"]["url"].get(bound).is_none(),
            "url {bound}"
        );
        assert!(
            server["properties"]["headers"].get(bound).is_none(),
            "headers {bound}"
        );
        let base_url = property(&config, &["spec", "model", "baseUrl", "value"]);
        assert!(base_url.get(bound).is_none(), "baseUrl.value {bound}");
    }
}

#[test]
fn an_a2a_written_without_enabled_stays_disabled_and_the_default_agrees() {
    // K1: adam-rs's former operator (removed, its ADR 0046) read it as enabled; here a manifest that writes `a2a` with a token alone must not turn a
    // disabled agent on at the next apply, as before K1. The derived default and the serde default are one value.
    let written: aap_api::A2aInterface = serde_json::from_value(serde_json::json!({
        "bearerTokensSecretRef": { "name": "s", "key": "k" }
    }))
    .unwrap();
    assert!(!written.enabled);
    assert_eq!(written.enabled, aap_api::A2aInterface::default().enabled);
    let empty: aap_api::A2aInterface = serde_json::from_value(serde_json::json!({})).unwrap();
    assert!(!empty.enabled);
}

#[test]
fn an_audience_token_is_bounded_by_the_schema_as_the_validator_bounds_it() {
    // What `validate` refuses (`audienceTokens`), so the API server refuses it at admission too.
    let schema = schema_of(&AgentConfig::crd());
    let token = property(&schema, &["spec", "environment", "audienceTokens"]);
    let item = &token["items"]["properties"];
    assert_eq!(item["expirationSeconds"]["minimum"], 600.0);
    assert_eq!(item["expirationSeconds"]["maximum"], 86400.0);
    assert_eq!(item["audience"]["minLength"], 1);
    assert_eq!(item["audience"]["maxLength"], 256);
    let pattern = item["audience"]["pattern"].as_str().expect("a pattern");
    // No white space at either end, any inside: the first and last character are not white space.
    assert!(pattern.starts_with("^[^ \\t\\n"), "{pattern}");
    assert!(pattern.ends_with(")?$"), "{pattern}");
}

#[test]
fn a_tool_provider_serves_only_the_type_and_the_transport_of_today() {
    // AD-089: closed enums, so a value the platform does not serve is a schema error, and an object
    // written before the fields existed (none of them set) is as valid as it was.
    let provider = schema_of(&ToolProvider::crd());
    let spec = property(&provider, &["spec"]);
    assert_eq!(
        spec["properties"]["type"]["enum"],
        serde_json::json!(["mcp"])
    );
    let mcp = &spec["properties"]["mcp"];
    assert_eq!(
        mcp["properties"]["transport"]["enum"],
        serde_json::json!(["streamable-http"])
    );
    assert_eq!(mcp["required"], serde_json::json!(["url"]));
    assert_eq!(spec["required"], serde_json::json!(["mcp", "title"]));
}

#[test]
fn a_tool_provider_reads_the_new_fields_and_an_old_object_is_unchanged() {
    use aap_api::{ProviderTransport, ProviderType, ToolProviderSpec};
    let old = serde_json::json!({"title": "t", "mcp": {"url": "https://x.example.invalid/mcp"}});
    let spec: ToolProviderSpec = serde_json::from_value(old.clone()).unwrap();
    assert!(spec.provider_type.is_none() && spec.visibility.is_none());
    assert!(spec.mcp.transport.is_none());
    // nothing is added on the way out: an old object stays byte-identical
    assert_eq!(
        serde_json::to_value(&spec).unwrap()["mcp"].get("transport"),
        None
    );
    assert_eq!(serde_json::to_value(&spec).unwrap().get("type"), None);

    let new = serde_json::json!({
        "title": "t",
        "type": "mcp",
        "visibility": {"agent": false},
        "mcp": {"url": "https://x.example.invalid/mcp", "transport": "streamable-http"},
    });
    let spec: ToolProviderSpec = serde_json::from_value(new.clone()).unwrap();
    assert_eq!(spec.provider_type, Some(ProviderType::Mcp));
    assert_eq!(spec.mcp.transport, Some(ProviderTransport::StreamableHttp));
    let visibility = spec.visibility.clone().unwrap();
    assert!(!visibility.agent && !visibility.external_mcp);
    assert_eq!(
        serde_json::to_value(&spec).unwrap()["visibility"]["agent"],
        false
    );

    // the default of `visibility.agent` is true
    let spec: ToolProviderSpec = serde_json::from_value(
        serde_json::json!({"title": "t", "visibility": {}, "mcp": {"url": "https://x.example.invalid/mcp"}}),
    )
    .unwrap();
    assert!(spec.visibility.unwrap().agent);
}

#[test]
fn a_tool_provider_refuses_a_type_or_transport_the_platform_does_not_serve() {
    use aap_api::ToolProviderSpec;
    for (field, value) in [
        ("type", "openapi"),
        ("type", "native"),
        ("type", "a2a"),
        ("type", "function"),
    ] {
        let spec = serde_json::json!({"title": "t", field: value, "mcp": {"url": "https://x.example.invalid/mcp"}});
        assert!(
            serde_json::from_value::<ToolProviderSpec>(spec).is_err(),
            "{field} {value}"
        );
    }
    for value in ["stdio", "sse", "websocket"] {
        let spec = serde_json::json!({"title": "t", "mcp": {"url": "https://x.example.invalid/mcp", "transport": value}});
        assert!(
            serde_json::from_value::<ToolProviderSpec>(spec).is_err(),
            "transport {value}"
        );
    }
}

#[test]
fn an_agent_revision_is_immutable_and_its_name_rule_is_at_the_root() {
    let crd = AgentRevision::crd();
    assert_eq!(crd.spec.names.plural, "agentrevisions");
    let derived = schema_of(&crd);
    // The immutability rules are on the bounded fields of the spec, never on the spec: `config` is free-form, so a rule
    // that compares it has no cost bound and the API server refuses the CRD. The name rule is added at the root, the
    // one place a rule reads `metadata.name`, by `crds()`.
    let mut spec_rules = Vec::new();
    validations(&derived["properties"]["spec"], &mut spec_rules);
    for field in ["serviceRef", "number", "source", "resolved"] {
        let mut rules = Vec::new();
        validations(
            &derived["properties"]["spec"]["properties"][field],
            &mut rules,
        );
        assert!(
            rules.iter().any(|(rule, _)| rule == "self == oldSelf"),
            "{field}: {rules:?}"
        );
    }
    let mut config_rules = Vec::new();
    validations(
        &derived["properties"]["spec"]["properties"]["config"],
        &mut config_rules,
    );
    assert!(config_rules.is_empty(), "{config_rules:?}");
    let all = crds();
    let served = all
        .iter()
        .find(|c| c.spec.names.kind == "AgentRevision")
        .expect("AgentRevision is served");
    let schema = schema_of(served);
    let root: Vec<_> = schema["x-kubernetes-validations"]
        .as_array()
        .expect("rules at the root")
        .iter()
        .filter_map(|r| r["rule"].as_str())
        .collect();
    assert_eq!(
        root,
        [
            "self.metadata.name.startsWith(self.spec.serviceRef.name + '-r') && self.metadata.name.substring(self.spec.serviceRef.name.size() + 2) == string(self.spec.number)"
        ]
    );
    // The snapshot's config is free-form here: the operator reads it as an AgentConfig spec, so this CRD copies none of
    // that kind's rules.
    assert_eq!(
        schema["properties"]["spec"]["properties"]["config"]["x-kubernetes-preserve-unknown-fields"],
        true
    );
    assert_eq!(
        schema["properties"]["spec"]["properties"]["number"]["minimum"].as_f64(),
        Some(1.0)
    );
    let status = served.spec.versions[0]
        .subresources
        .as_ref()
        .and_then(|s| s.status.as_ref());
    assert!(
        status.is_some(),
        "the Reproducible condition has a subresource"
    );
}
