//! The rules of `validate`: each one refused with the field it is about, on the examples with one
//! thing changed; and the examples themselves are accepted.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use aap_domain::{ConfigIssue, Externals, validate};
use common::{
    assert_issue, documents, example, issues, must_resolve, remove, repo_root, resolved, set,
    shared_objects, typed,
};
use serde_json::{Value, json};

type Change = fn(&mut Value, &mut Value);

const CODER: &str = "/spec/harness/adam/coder";

#[test]
fn a_reasoning_effort_is_one_the_endpoint_declares() {
    // ADR 0063: the endpoint declares the levels per model (`coder-me.yaml`: coding-model [none, low]), the
    // agent picks one of them, and a model with no entry takes none.
    let ext = shared_objects("coder-me").with_default_image("registry.invalid/agent:tag");
    let (s, c) = example("coder-me");
    let (s, c) = typed(&s, &c);
    validate(&s, &c, &ext).unwrap();
    let (raw_s, raw_c) = example("coder-me");
    let mut c = raw_c;
    set(&mut c, "/spec/model/reasoningEffort", json!("max"));
    let (s, c) = typed(&raw_s, &c);
    assert_issue(
        &validate(&s, &c, &ext).unwrap_err(),
        "spec.model.reasoningEffort",
        "declares no such level",
    );
    // The `chat-model` has no entry: any level is refused.
    let mut c = example("coder-me").1;
    set(&mut c, "/spec/model/model", json!("chat-model"));
    let (s, c) = typed(&example("coder-me").0, &c);
    assert_issue(
        &validate(&s, &c, &ext).unwrap_err(),
        "spec.model.reasoningEffort",
        "declares none",
    );
}

#[test]
fn an_endpoint_refuses_a_reasoning_level_twice() {
    let endpoint: aap_api::ModelEndpoint = serde_json::from_value(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1", "kind": "ModelEndpoint",
        "metadata": { "name": "gateway", "namespace": "another-agentic-system" },
        "spec": {
            "title": "Gateway",
            "baseUrl": { "value": "https://x.invalid/v1" },
            "apiKeySecretRef": { "name": "s", "key": "K" },
            "models": ["coding-model"],
            "reasoning": { "coding-model": { "efforts": ["low", "low"] } },
        },
    }))
    .unwrap();
    let issues = aap_domain::validate_endpoint(&endpoint).unwrap_err();
    assert_issue(
        &issues,
        "spec.reasoning[coding-model].efforts[1]",
        "listed twice",
    );
}

#[test]
fn the_examples_are_valid() {
    for name in ["coder", "chat", "a2a"] {
        let (s, c) = example(name);
        let (s, c) = typed(&s, &c);
        validate(&s, &c, &Externals::default()).unwrap_or_else(|i| panic!("{name}: {i:?}"));
    }
}

/// Each case: a name, a change to the coder example, the field the issue is about, and a word it
/// says.
#[test]
fn the_coder_rules() {
    let cases: Vec<(&str, Change, &str, &str)> = vec![
        // the chart's placements
        (
            "a2a-only",
            |_, c| set(c, &format!("{CODER}/workspacePlacement"), json!("a2a-only")),
            "workspacePlacement",
            "a2a-only is refused",
        ),
        (
            "nonsense",
            |_, c| set(c, &format!("{CODER}/workspacePlacement"), json!("sideways")),
            "workspacePlacement",
            "one of shared, affinity or isolated",
        ),
        (
            "many workers without placement",
            |s, _| set(s, "/spec/scaling/workers", json!(2)),
            "spec.scaling.workers",
            "need AgentConfig spec.harness.adam.coder.workspacePlacement",
        ),
        (
            "shared needs a shared claim",
            |s, c| {
                set(s, "/spec/scaling/workers", json!(2));
                set(c, &format!("{CODER}/workspacePlacement"), json!("shared"));
            },
            "volumes[work]",
            "perReplica: false",
        ),
        (
            "affinity needs a shared claim",
            |_, c| set(c, &format!("{CODER}/workspacePlacement"), json!("affinity")),
            "volumes[work]",
            "perReplica: false",
        ),
        (
            "isolated needs a claim per worker",
            |_, c| {
                set(c, &format!("{CODER}/workspacePlacement"), json!("isolated"));
                set(
                    c,
                    "/spec/environment/volumes/0/source/persistent/perReplica",
                    json!(false),
                );
            },
            "volumes[work]",
            "perReplica: true",
        ),
        (
            "isolated needs the work volume",
            |_, c| {
                set(c, &format!("{CODER}/workspacePlacement"), json!("isolated"));
                set(c, "/spec/environment/volumes", json!([]));
            },
            "spec.environment.volumes",
            "needs a volume named `work`",
        ),
        // githubMcp
        (
            "port 0",
            |_, c| set(c, "/spec/tools/githubMcp/port", json!(0)),
            "githubMcp.port",
            "1 to 65535",
        ),
        (
            "port too large",
            |_, c| set(c, "/spec/tools/githubMcp/port", json!(65536)),
            "githubMcp.port",
            "1 to 65535",
        ),
        // MCP servers
        (
            "url with a user name",
            |_, c| {
                set(
                    c,
                    "/spec/tools/mcpServers/context7/url",
                    json!("https://user:pw@mcp.example.com/"),
                )
            },
            "mcpServers[context7].url",
            "user name or password",
        ),
        (
            "url with a variable",
            |_, c| {
                set(
                    c,
                    "/spec/tools/mcpServers/context7/url",
                    json!("https://mcp.example.com/${KEY}"),
                )
            },
            "mcpServers[context7].url",
            "${VAR}",
        ),
        (
            "url that is not http",
            |_, c| {
                set(
                    c,
                    "/spec/tools/mcpServers/context7/url",
                    json!("ftp://mcp.example.com/"),
                )
            },
            "mcpServers[context7].url",
            "not an http or https URL",
        ),
        (
            "plain http to another machine",
            |_, c| set(c, "/spec/tools/allowInsecureHttp", json!(false)),
            "mcpServers[websearch].url",
            "allowInsecureHttp",
        ),
        (
            "header name",
            |_, c| {
                set(
                    c,
                    "/spec/tools/mcpServers/context7/headers/Bad Header",
                    json!({"secretRef": {"name": "s", "key": "K"}}),
                )
            },
            "headers[Bad Header]",
            "not an HTTP header name",
        ),
        (
            "prefix with a variable",
            |_, c| {
                set(
                    c,
                    "/spec/tools/mcpServers/context7/headers/Authorization/prefix",
                    json!("Bearer ${X}"),
                )
            },
            "prefix",
            "plain text",
        ),
        (
            "server name",
            |_, c| {
                set(
                    c,
                    "/spec/tools/mcpServers/bad name",
                    json!({"url": "https://x.example.com/"}),
                )
            },
            "mcpServers[bad name]",
            "letters, digits",
        ),
        (
            "header key that is not a variable name",
            |_, c| {
                set(
                    c,
                    "/spec/tools/mcpServers/context7/headers/Authorization/secretRef/key",
                    json!("api-key.txt"),
                )
            },
            "header Secret key",
            "must be a variable name",
        ),
        (
            "header key the operator sets",
            |_, c| {
                set(
                    c,
                    "/spec/tools/mcpServers/context7/headers/Authorization/secretRef/key",
                    json!("MODEL_API_KEY"),
                )
            },
            "header Secret key",
            "operator sets",
        ),
        (
            "one variable, two secrets",
            |_, c| {
                set(
                    c,
                    "/spec/tools/mcpServers/context7/headers/Authorization/secretRef",
                    json!({"name": "other", "key": "SEARCH_MCP_TOKEN"}),
                )
            },
            "header Secret key",
            "different Secrets",
        ),
        // extraEnv
        (
            "extraEnv names an operator variable",
            |_, c| set(c, "/spec/extraEnv/MODEL", json!("x")),
            "extraEnv.MODEL",
            "operator sets",
        ),
        (
            "extraEnv names a variable the operator sets only sometimes",
            |_, c| set(c, "/spec/extraEnv/GITHUB_TOKEN", json!("x")),
            "extraEnv.GITHUB_TOKEN",
            "operator sets",
        ),
        (
            "extraEnv names a header variable",
            |_, c| set(c, "/spec/extraEnv/SEARCH_MCP_TOKEN", json!("x")),
            "extraEnv.SEARCH_MCP_TOKEN",
            "operator sets",
        ),
        (
            "extraEnv names a non-variable",
            |_, c| set(c, "/spec/extraEnv/not a name", json!("x")),
            "extraEnv.not a name",
            "not a variable name",
        ),
        // GitHub
        (
            "installation id 0",
            |_, c| {
                let app = format!("{CODER}/github/app");
                remove(c, &format!("{app}/owners"));
                set(c, &format!("{app}/installationId"), json!(0));
            },
            "installationId",
            "positive",
        ),
        (
            "owner `*` beside another",
            |_, c| {
                set(
                    c,
                    &format!("{CODER}/github/app/owners"),
                    json!(["*", "vymalo"]),
                )
            },
            "github.app.owners",
            "`*`",
        ),
        (
            "owner with a comma",
            |_, c| set(c, &format!("{CODER}/github/app/owners"), json!(["a,b"])),
            "github.app.owners",
            "no comma or space",
        ),
        (
            "no owners",
            |_, c| set(c, &format!("{CODER}/github/app/owners"), json!([])),
            "github.app.owners",
            "at least one",
        ),
        (
            "api url",
            |_, c| set(c, &format!("{CODER}/githubApiUrl"), json!("api.github.com")),
            "githubApiUrl",
            "not an http or https URL",
        ),
        (
            "a host with a comma",
            |_, c| {
                set(
                    c,
                    &format!("{CODER}/allowedRepoHosts"),
                    json!(["a.com,b.com"]),
                )
            },
            "allowedRepoHosts[0]",
            "no comma or space",
        ),
        (
            "author without email",
            |_, c| {
                set(
                    c,
                    &format!("{CODER}/gitAuthor"),
                    json!({"name": "x", "email": ""}),
                )
            },
            "gitAuthor",
            "both needed",
        ),
        // the model
        (
            "model url with a password",
            |_, c| {
                set(
                    c,
                    "/spec/model/baseUrl",
                    json!({"value": "https://u:p@gw.example.com/v1"}),
                )
            },
            "model.baseUrl.value",
            "user name or password",
        ),
        (
            "empty model",
            |_, c| set(c, "/spec/model/model", json!(" ")),
            "model.model",
            "empty",
        ),
        (
            "empty secret key",
            |_, c| set(c, "/spec/model/apiKeySecretRef/key", json!("")),
            "apiKeySecretRef",
            "name and a key",
        ),
        // the environment
        (
            "image with a space",
            |_, c| set(c, "/spec/environment/image/ref", json!("a b")),
            "image.ref",
            "no space",
        ),
        (
            "bad quantity",
            |_, c| set(c, "/spec/environment/resources/requests/cpu", json!("lots")),
            "resources.requests.cpu",
            "not a quantity",
        ),
        (
            "volume name",
            |_, c| set(c, "/spec/environment/volumes/0/name", json!("Work_Dir")),
            "volumes[Work_Dir]",
            "DNS label",
        ),
        (
            "reserved volume name",
            |_, c| {
                set(
                    c,
                    "/spec/environment/volumes/1",
                    json!({"name": "extra-mcp", "scope": "agent", "mountPath": "/x", "source": {"persistent": {"size": "1Gi"}}}),
                )
            },
            "volumes[extra-mcp]",
            "uses this volume name itself",
        ),
        (
            "duplicate volume name",
            |_, c| {
                set(
                    c,
                    "/spec/environment/volumes/1",
                    json!({"name": "work", "scope": "agent", "mountPath": "/other", "source": {"persistent": {"size": "1Gi"}}}),
                )
            },
            "volumes[work]",
            "two volumes",
        ),
        (
            "volume scope",
            |_, c| set(c, "/spec/environment/volumes/0/scope", json!("project")),
            ".scope",
            "v0 uses `agent`",
        ),
        (
            "relative mount path",
            |_, c| set(c, "/spec/environment/volumes/0/mountPath", json!("work")),
            "mountPath",
            "absolute path",
        ),
        (
            "mount over the operator's",
            |_, c| {
                set(
                    c,
                    "/spec/environment/volumes/0/mountPath",
                    json!("/etc/adam"),
                )
            },
            "mountPath",
            "overlaps /etc/adam/agent",
        ),
        (
            "mounts that overlap",
            |_, c| {
                set(
                    c,
                    "/spec/environment/volumes/1",
                    json!({"name": "more", "scope": "agent", "mountPath": "/work/more", "source": {"persistent": {"size": "1Gi"}}}),
                )
            },
            "volumes[more].mountPath",
            "overlaps the mount /work",
        ),
        (
            "volume size",
            |_, c| {
                set(
                    c,
                    "/spec/environment/volumes/0/source/persistent/size",
                    json!("big"),
                )
            },
            "persistent.size",
            "not a size",
        ),
        // the service
        (
            "config name",
            |s, _| set(s, "/spec/configRef/name", json!("other")),
            "configRef.name",
            "\"other\"",
        ),
        (
            "service name",
            |s, _| set(s, "/metadata/name", json!("Coder_1")),
            "metadata.name",
            "DNS label",
        ),
        (
            "service name too long",
            |s, _| set(s, "/metadata/name", json!("x".repeat(53))),
            "metadata.name",
            "52",
        ),
        (
            "a2a off",
            |s, _| set(s, "/spec/interfaces/a2a/enabled", json!(false)),
            "a2a.enabled",
            "fail closed",
        ),
        (
            "no token",
            |s, _| remove(s, "/spec/interfaces/a2a/bearerTokensSecretRef"),
            "bearerTokensSecretRef",
            "no token, no server",
        ),
        (
            "public url",
            |s, _| {
                set(
                    s,
                    "/spec/interfaces/a2a/publicUrl",
                    json!("coder.example.com"),
                )
            },
            "publicUrl",
            "not an http or https URL",
        ),
        (
            "a surface v0 does not serve",
            |s, _| set(s, "/spec/interfaces/mcp/enabled", json!(true)),
            "spec.interfaces",
            "A2A only",
        ),
        (
            "front without split",
            |s, _| set(s, "/spec/scaling/front", json!({"replicas": 2})),
            "scaling.front",
            "split",
        ),
        (
            "cnpg size",
            |s, _| {
                remove(s, "/spec/store/postgres/secretRef");
                set(
                    s,
                    "/spec/store/postgres/cnpg",
                    json!({"instances": 1, "storage": {"size": "x"}}),
                );
            },
            "cnpg.storage.size",
            "not a size",
        ),
        (
            "a shared database beside a Secret",
            |s, _| set(s, "/spec/store/postgres/shared", json!({})),
            "spec.store.postgres",
            "exactly one of secretRef, cnpg, shared and cnpgRef",
        ),
        (
            "a referenced database without its Secret",
            |s, _| {
                remove(s, "/spec/store/postgres/secretRef");
                set(
                    s,
                    "/spec/store/postgres/cnpgRef",
                    json!({"cluster": "pg", "database": "orders"}),
                );
            },
            "spec.store.postgres.cnpgRef",
            "secretRef is required with database, and only then",
        ),
        (
            "allowFrom with an empty peer",
            |s, _| set(s, "/spec/access/allowFrom", json!([{}])),
            "allowFrom[0]",
            "needs a namespaceSelector",
        ),
        (
            "allowFrom with a range and a selector",
            |s, _| {
                set(
                    s,
                    "/spec/access/allowFrom",
                    json!([{"ipBlock": {"cidr": "10.0.0.0/8"}, "podSelector": {}}]),
                )
            },
            "allowFrom[0]",
            "cannot be combined",
        ),
        (
            "allowFrom with a bad operator",
            |s, _| {
                set(
                    s,
                    "/spec/access/allowFrom",
                    json!([{"podSelector": {"matchExpressions": [{"key": "a", "operator": "Maybe"}]}}]),
                )
            },
            "operator",
            "not In, NotIn",
        ),
        (
            "allowFrom In without values",
            |s, _| {
                set(
                    s,
                    "/spec/access/allowFrom",
                    json!([{"podSelector": {"matchExpressions": [{"key": "a", "operator": "In"}]}}]),
                )
            },
            "values",
            "at least one value",
        ),
    ];
    for (what, change, field, message) in cases {
        println!("case: {what}");
        let got = issues("coder", change);
        assert_issue(&got, field, message);
    }
}

#[test]
fn a_wide_range_is_still_the_deployments_choice_for_the_agent_itself() {
    // ANR-1353 scopes the run-pods `/0` refusal to `networkPolicy.extraEgress`. `access.allowFrom` is the agent's own
    // ingress: a deployment that publishes an agent may name `0.0.0.0/0` on purpose, and that stays accepted.
    let ext = shared_objects("coder-me").with_default_image("registry.invalid/agent:tag");
    let (raw_s, raw_c) = example("coder-me");
    let mut s = raw_s;
    set(
        &mut s,
        "/spec/access/allowFrom",
        json!([{"ipBlock": {"cidr": "0.0.0.0/0"}}]),
    );
    let (s, c) = typed(&s, &raw_c);
    validate(&s, &c, &ext).expect("the agent's own ingress may be open");
}

#[test]
fn the_folder_rules() {
    let cases: Vec<(Change, &str, &str)> = vec![
        (
            |_, c| set(c, "/spec/harness/adam/agent/folder/files/..~1x", json!("a")),
            "files[../x]",
            "relative path",
        ),
        (
            |_, c| set(c, "/spec/harness/adam/agent/folder/files/~1abs", json!("a")),
            "files[",
            "relative path",
        ),
        (
            |_, c| {
                set(
                    c,
                    "/spec/harness/adam/agent/folder/files/skills~1..~1x",
                    json!("a"),
                )
            },
            "files[skills/../x]",
            "relative path",
        ),
        (
            |_, c| {
                set(
                    c,
                    "/spec/harness/adam/agent/folder/files",
                    json!({"README.md": "x"}),
                )
            },
            "folder.files",
            "no instructions.md",
        ),
        (
            |_, c| {
                set(
                    c,
                    "/spec/harness/adam/agent/folder/files/big.md",
                    json!("x".repeat(1024 * 1024)),
                )
            },
            "folder.files",
            "1 MiB",
        ),
        (
            |_, c| {
                remove(c, "/spec/harness/adam/agent/folder/files");
                set(
                    c,
                    "/spec/harness/adam/agent/folder/configMapRef",
                    json!({"name": " "}),
                );
            },
            "configMapRef.name",
            "empty",
        ),
    ];
    for (change, field, message) in cases {
        assert_issue(&issues("chat", change), field, message);
    }
}

#[test]
fn a_folder_may_hold_its_agent_in_agent_or_agents() {
    for path in [
        "agent/instructions.md",
        "agents/reviewer/instructions.md",
        "instructions.md",
    ] {
        must_resolve("chat", |_, c| {
            set(
                c,
                "/spec/harness/adam/agent/folder/files",
                json!({ path: "x" }),
            );
        });
    }
}

#[test]
fn every_problem_is_reported_not_only_the_first() {
    let got: Vec<ConfigIssue> = issues("coder", |s, c| {
        set(s, "/spec/scaling/workers", json!(2));
        set(c, "/spec/tools/githubMcp/port", json!(0));
        set(c, "/spec/extraEnv/MODEL", json!("x"));
    });
    assert!(got.len() >= 3, "{got:?}");
}

#[test]
fn issues_are_in_a_fixed_order_and_say_which_object() {
    let change: Change = |s, c| {
        set(c, "/spec/model/model", json!(""));
        set(s, "/spec/interfaces/a2a/publicUrl", json!("nope"));
    };
    let first = issues("coder", change);
    assert_eq!(first, issues("coder", change));
    assert!(
        first[0].field.starts_with("AgentService"),
        "the service first: {first:?}"
    );
    assert!(first.last().unwrap().field.starts_with("AgentConfig"));
    assert!(first[0].to_string().contains(": "));
}

#[test]
fn a_service_and_a_config_of_different_namespaces_are_refused() {
    let got = issues("coder", |_, c| {
        set(c, "/metadata/namespace", json!("elsewhere"))
    });
    assert_issue(&got, "configRef", "same namespace");
}

#[test]
fn a_service_with_channels_leaves_room_for_its_revision_suffix() {
    // The helper hands in the example's second config.
    let named = |len: usize, release: bool| {
        resolved("release", |s, _| {
            set(s, "/metadata/name", json!("a".repeat(len)));
            set(s, "/spec/configRef/name", json!("chat-r51"));
            if !release {
                remove(s, "/spec/release");
            }
        })
    };
    assert!(named(40, true).is_ok(), "40 characters fit");
    assert_issue(&named(41, true).unwrap_err(), "metadata.name", "at most 40");
    // The same name is fine for a service without channels: only the limit of 52 applies.
    assert!(named(52, false).is_ok());
    assert_issue(
        &named(53, false).unwrap_err(),
        "metadata.name",
        "at most 52",
    );
}

#[test]
fn an_object_without_a_namespace_is_refused() {
    assert_issue(
        &issues("coder", |s, _| remove(s, "/metadata/namespace")),
        "metadata.namespace",
        "no namespace",
    );
}

#[test]
fn placements_are_accepted_when_the_volumes_fit() {
    for (placement, per_replica, workers) in [
        ("", true, 1),
        ("shared", false, 2),
        ("affinity", false, 3),
        ("isolated", true, 2),
        ("ISOLATED ", true, 2),
    ] {
        must_resolve("coder", |s, c| {
            set(s, "/spec/scaling/workers", json!(workers));
            set(c, &format!("{CODER}/workspacePlacement"), json!(placement));
            set(
                c,
                "/spec/environment/volumes/0/source/persistent/perReplica",
                json!(per_replica),
            );
        });
    }
}

#[test]
fn a_folder_agent_with_many_workers_needs_no_placement() {
    // adam-agent runs are not pinned: any worker steps any run (adam-agent README, "Roles").
    must_resolve("chat", |s, _| set(s, "/spec/scaling/workers", json!(3)));
}

/// The invalid examples `validate` has nothing to say about, and why. The audience reaches no pod and
/// the registry lists an item with a malformed one for administrators only (§60a, AD-028); the release channels
/// (AD-059, §10a) are a shape the operator reads in R3 and R4 and nothing resolves yet; and what is a
/// bound of the schema alone costs the operator nothing to resolve and it does not enforce: the number
/// of extra MCP servers, the length of a title or of a provider's URL, and how many aliases, tools or
/// headers a shared object lists, and the sleep durations of `scaling` (AD-058), whose bounds are CEL
/// the API server judges and nothing reads until the idle controller. What the operator *does* check of a `ModelEndpoint` and a
/// `ToolProvider` (an address, the Secret references, the exclusive forms, the URL) is asked of it.
fn outside_validate(file_name: &str) -> bool {
    file_name.starts_with("audience-")
        // AD-090: a route is checked by the schema, and by the route controller when it lands; `validate` reads no route.
        || file_name.starts_with("agent-route-")
        // AD-089: a tool universe is checked by the schema, and read by `flatten` when `toolUniverseRef` lands; `validate` reads no universe.
        || (file_name.starts_with("tool-universe-") && file_name != "tool-universe-ref-and-inline.yaml")
        // ANR-1100's bound (`spec.account` is at most 128 bytes): a schema bound, like the audience's.
        || file_name == "account-too-long.yaml"
        || file_name.starts_with("release-")
        || file_name == "extra-body-too-many.yaml"
        // AD-083: a closed enum. The schema refuses `anthropic`, and the types cannot even read it.
        || file_name == "model-wire-anthropic.yaml"
        || file_name == "model-auth-unknown.yaml"
        // The tier is a closed enum: the types cannot read `root`.
        || file_name == "max-access-tier-unknown.yaml"
        || file_name == "mcp-servers-too-many.yaml"
        // A provider's `type` and `transport` are closed enums (the types cannot read `openapi` or
        // `stdio`); `visibility.externalMcp` is a CEL rule of the schema alone.
        || file_name == "tool-provider-type-openapi.yaml"
        || file_name == "tool-provider-transport-stdio.yaml"
        || file_name == "tool-provider-external-mcp.yaml"
        || file_name.starts_with("scaling-")
        || [
            "endpoint-reasoning-efforts-too-many.yaml",
            "endpoint-reasoning-too-many.yaml",
            "environment-tokens-too-many.yaml",
            "environment-volumes-too-many.yaml",
            "model-endpoint-models-too-many.yaml",
            "model-endpoint-title-empty.yaml",
            "model-endpoint-title-too-long.yaml",
            "tool-provider-headers-too-many.yaml",
            "tool-provider-title-empty.yaml",
            "tool-provider-title-too-long.yaml",
            "tool-provider-tools-too-many.yaml",
            "tool-provider-url-too-long.yaml",
        ]
        .contains(&file_name)
}

#[test]
fn the_shape_rules_of_the_crd_hold_without_an_api_server() {
    // The invalid examples are refused by the CEL rules of the CRD; `validate` repeats the shape
    // rules `resolve` relies on, so an object that never met an API server is refused too. The
    // example is paired with the valid object of the other kind; a shared object is paired with a
    // coder that names it.
    let (coder_service, coder_config) = example("coder");
    let mut covered = 0;
    let mut skipped = Vec::new();
    let mut dir: Vec<_> = std::fs::read_dir(repo_root().join("examples/invalid"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    dir.sort();
    for path in dir {
        let doc = documents(&path).remove(0);
        let file_name = path.file_name().unwrap().to_string_lossy().into_owned();
        let kind = doc["kind"].as_str().unwrap();
        // A `SecurityProfile` (AD-089) is read by `resolve_security` once `securityRef` exists, and an `AccessPolicy` (AD-091) is the registry's: nothing here resolves either.
        if kind == "SecurityProfile" || kind == "AccessPolicy" {
            continue;
        }
        if outside_validate(&file_name) {
            skipped.push(file_name);
            continue;
        }
        if kind == "AgentEnvironment" {
            // judged on its own, as the controller's `Accepted` condition is
            let environment = serde_json::from_value(doc.clone()).unwrap();
            assert!(
                aap_domain::validate_environment(&environment).is_err(),
                "{} was accepted by validate_environment",
                path.display()
            );
            covered += 1;
            continue;
        }
        let (mut s, mut c) = (coder_service.clone(), coder_config.clone());
        let mut externals = Externals::default();
        match kind {
            "AgentService" => {
                s = doc.clone();
                set(&mut s, "/metadata/name", json!("coder"));
                set(
                    &mut s,
                    "/metadata/namespace",
                    json!("another-agentic-system"),
                );
                set(&mut s, "/spec/configRef/name", json!("coder"));
            }
            "AgentConfig" => {
                c = doc.clone();
                set(&mut c, "/metadata/name", json!("coder"));
                set(
                    &mut c,
                    "/metadata/namespace",
                    json!("another-agentic-system"),
                );
            }
            "ModelEndpoint" => {
                let mut endpoint = doc.clone();
                set(&mut endpoint, "/metadata/name", json!("invalid"));
                externals =
                    externals.with_model_endpoint(serde_json::from_value(endpoint).unwrap());
                remove(&mut c, "/spec/model/baseUrl");
                remove(&mut c, "/spec/model/apiKeySecretRef");
                set(
                    &mut c,
                    "/spec/model/endpointRef",
                    json!({"name": "invalid"}),
                );
            }
            "ToolProvider" => {
                let mut provider = doc.clone();
                set(&mut provider, "/metadata/name", json!("invalid"));
                externals = externals.with_tool_provider(serde_json::from_value(provider).unwrap());
                set(
                    &mut c,
                    "/spec/tools/mcpServers",
                    json!({"search": {"providerRef": {"name": "invalid"}}}),
                );
            }
            other => panic!("{}: a kind the test does not know: {other}", path.display()),
        }
        let (s, c) = typed(&s, &c);
        let expect = std::fs::read_to_string(&path).unwrap();
        let Err(found) = validate(&s, &c, &externals) else {
            panic!("{} was accepted by validate:\n{expect}", path.display());
        };
        // An object of a shared kind is refused *naming it*, not as an issue of the config that
        // references it: what a person has to edit is `ToolProvider invalid spec.mcp.…`.
        if matches!(kind, "ModelEndpoint" | "ToolProvider") {
            let who = format!("{kind} invalid ");
            assert!(
                found.iter().any(|i| i.field.starts_with(&who)),
                "{}: no issue names the referent ({who:?}) in:\n{found:#?}\n{expect}",
                path.display()
            );
        }
        covered += 1;
    }
    assert!(
        covered >= 34,
        "the invalid examples are all there: {covered}"
    );
    assert_eq!(
        skipped,
        [
            "account-too-long.yaml",
            "agent-route-hostname-malformed.yaml",
            "agent-route-hostname-too-long.yaml",
            "agent-route-hostname-twice.yaml",
            "agent-route-hostname-wildcard.yaml",
            "agent-route-hostnames-too-many.yaml",
            "audience-star-with-others.yaml",
            "audience-too-many.yaml",
            "audience-value-empty.yaml",
            "audience-value-too-long.yaml",
            "audience-value-with-space.yaml",
            "endpoint-reasoning-efforts-too-many.yaml",
            "endpoint-reasoning-too-many.yaml",
            "environment-tokens-too-many.yaml",
            "environment-volumes-too-many.yaml",
            "extra-body-too-many.yaml",
            "max-access-tier-unknown.yaml",
            "mcp-servers-too-many.yaml",
            "model-auth-unknown.yaml",
            "model-endpoint-models-too-many.yaml",
            "model-endpoint-title-empty.yaml",
            "model-endpoint-title-too-long.yaml",
            "model-wire-anthropic.yaml",
            "release-channel-name.yaml",
            "release-channel-names-config-and-revision.yaml",
            "release-channel-names-nothing.yaml",
            "release-channels-too-many.yaml",
            "release-default-channel-not-a-channel.yaml",
            "release-default-channel-too-long.yaml",
            "scaling-activity-probe-path-relative.yaml",
            "scaling-activity-probe-period-too-long.yaml",
            "scaling-activity-probe-period-zero.yaml",
            "scaling-activity-probe-port-too-high.yaml",
            "scaling-activity-probe-port-zero.yaml",
            "scaling-activity-probe-timeout-too-long.yaml",
            "scaling-activity-probe-timeout-zero.yaml",
            "scaling-activity-probe-without-idle-timeout.yaml",
            "scaling-idle-timeout-malformed.yaml",
            "scaling-idle-timeout-too-long.yaml",
            "scaling-idle-timeout-too-short.yaml",
            "scaling-wake-ahead-out-of-range.yaml",
            "scaling-wake-timeout-out-of-range.yaml",
            "scaling-wake-without-idle-timeout.yaml",
            "tool-provider-external-mcp.yaml",
            "tool-provider-headers-too-many.yaml",
            "tool-provider-title-empty.yaml",
            "tool-provider-title-too-long.yaml",
            "tool-provider-tools-too-many.yaml",
            "tool-provider-transport-stdio.yaml",
            "tool-provider-type-openapi.yaml",
            "tool-provider-url-too-long.yaml",
            "tool-universe-extends-name-too-long.yaml",
            "tool-universe-extends-too-many.yaml",
            "tool-universe-extends-twice.yaml",
            "tool-universe-include-name-too-long.yaml",
            "tool-universe-include-too-many.yaml",
            "tool-universe-require-approval-name-too-long.yaml",
            "tool-universe-require-approval-too-many.yaml",
            "tool-universe-server-include-without-provider.yaml",
            "tool-universe-server-neither.yaml",
            "tool-universe-server-provider-ref-and-url.yaml",
            "tool-universe-servers-too-many.yaml",
            "tool-universe-when-keyword-too-long.yaml",
            "tool-universe-when-keywords-too-many.yaml",
        ],
        "an invalid example `validate` is not asked about must be named, with its reason"
    );
}

// ------------------------------------------- the references of the admin dashboard (§60a, AD-029)

#[test]
fn the_exclusive_forms_are_checked_again_without_an_api_server() {
    // The CEL rules of the CRD say these; an object that never met an API server is refused too, and
    // with the exclusivity named, not the missing slice.
    let found = issues("chat", |_, c| {
        set(c, "/spec/model/endpointRef", json!({"name": "gateway"}));
    });
    assert_issue(
        &found,
        "spec.model",
        "endpointRef is exclusive with baseUrl and apiKeySecretRef",
    );
    let found = issues("chat", |_, c| {
        remove(c, "/spec/model/apiKeySecretRef");
    });
    assert_issue(
        &found,
        "spec.model.apiKeySecretRef",
        "no key: model.auth is key",
    );
    let found = issues("chat", |_, c| {
        remove(c, "/spec/model/baseUrl");
    });
    assert_issue(
        &found,
        "spec.model",
        "needs an endpointRef, or a baseUrl with an apiKeySecretRef",
    );

    let server = |extra: Value| {
        move |_: &mut Value, c: &mut Value| {
            let mut s = json!({"url": "https://search.example.invalid/mcp"});
            s.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            set(c, "/spec/tools/mcpServers", json!({"search": s}));
        }
    };
    let found = issues(
        "chat",
        server(json!({"providerRef": {"name": "websearch"}})),
    );
    assert_issue(
        &found,
        "mcpServers[search]",
        "providerRef is exclusive with url and headers",
    );
    let found = issues("chat", |_, c| {
        set(
            c,
            "/spec/tools/mcpServers",
            json!({"search": {"providerRef": {"name": "p"}, "headers": {"X-Key": {"secretRef": {"name": "s", "key": "K"}}}}}),
        )
    });
    assert_issue(
        &found,
        "mcpServers[search].headers",
        "providerRef is exclusive with url and headers",
    );
    let found = issues("chat", |_, c| {
        set(
            c,
            "/spec/tools/mcpServers",
            json!({"search": {"optional": true}}),
        )
    });
    assert_issue(
        &found,
        "mcpServers[search]",
        "needs a url, or a providerRef",
    );
}

#[test]
fn an_inline_object_is_not_touched_by_the_references() {
    // The parity goldens hold the same thing for the env contract; this holds it for validation: the
    // two examples and a server with a url are as valid as they were.
    for name in ["coder", "chat"] {
        must_resolve(name, |_, _| {});
    }
    must_resolve("chat", |_, c| {
        set(
            c,
            "/spec/tools/mcpServers",
            json!({"search": {"url": "https://search.example.invalid/mcp"}}),
        );
    });
}

#[test]
fn a_config_is_checked_by_itself() {
    let (s, c) = example("coder");
    let (_, config) = typed(&s, &c);
    aap_domain::validate_config(&config).unwrap();

    // A rule of the config alone is found without a service...
    let (s, mut c) = example("coder");
    set(
        &mut c,
        &format!("{CODER}/workspacePlacement"),
        json!("sideways"),
    );
    let (_, config) = typed(&s, &c);
    let found = aap_domain::validate_config(&config).unwrap_err();
    assert!(
        found.iter().any(|i| i.field.contains("workspacePlacement")),
        "{found:?}"
    );

    // ... and one of the service's (the name of the config it references) is not its business.
    let (mut s, c) = example("coder");
    set(&mut s, "/spec/configRef/name", json!("another"));
    let (service, config) = typed(&s, &c);
    aap_domain::validate_config(&config).unwrap();
    assert!(validate(&service, &config, &Externals::default()).is_err());
}

// ------------------------------------------------------------------ a refused URL is not echoed whole

const PASSWORD: &str = "s3cr3t-password";

fn endpoint_with(url: &str) -> aap_api::ModelEndpoint {
    serde_json::from_value(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1", "kind": "ModelEndpoint",
        "metadata": {"name": "gateway", "namespace": "another-agentic-system"},
        "spec": {"title": "Gateway", "baseUrl": {"value": url},
                 "apiKeySecretRef": {"name": "agent-models", "key": "GATEWAY_API_KEY"}},
    }))
    .unwrap()
}

fn provider_with(url: &str) -> aap_api::ToolProvider {
    serde_json::from_value(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1", "kind": "ToolProvider",
        "metadata": {"name": "search", "namespace": "another-agentic-system"},
        "spec": {"title": "Search", "mcp": {"url": url, "headers": {}, "tools": [], "optional": false}},
    }))
    .unwrap()
}

/// The issues of `name` with a change and some externals; none when the example is accepted.
fn found_with(
    name: &str,
    externals: &Externals,
    change: impl FnOnce(&mut Value, &mut Value),
) -> Vec<ConfigIssue> {
    common::resolved_with(name, externals, change)
        .err()
        .unwrap_or_default()
}

/// Every place that takes a URL and echoes it when it refuses it, with `url` in it: the issues of each
/// (none when that field accepts the URL).
fn url_in_every_field(url: &str) -> Vec<(&'static str, Vec<ConfigIssue>)> {
    let none = Externals::default();
    vec![
        (
            "inline model address",
            found_with("chat", &none, |_, c| {
                set(c, "/spec/model/baseUrl", json!({ "value": url }));
            }),
        ),
        (
            "inline MCP server",
            found_with("chat", &none, |_, c| {
                set(c, "/spec/tools/mcpServers", json!({"search": {"url": url}}));
            }),
        ),
        (
            "the service's public URL",
            found_with("chat", &none, |s, _| {
                set(s, "/spec/interfaces/a2a/publicUrl", json!(url));
            }),
        ),
        (
            "the coder's GitHub API URL",
            found_with("coder", &none, |_, c| {
                set(c, &format!("{CODER}/githubApiUrl"), json!(url));
            }),
        ),
        (
            "a ModelEndpoint",
            found_with(
                "chat",
                &Externals::default().with_model_endpoint(endpoint_with(url)),
                |_, c| {
                    remove(c, "/spec/model/baseUrl");
                    remove(c, "/spec/model/apiKeySecretRef");
                    set(c, "/spec/model/endpointRef", json!({"name": "gateway"}));
                },
            ),
        ),
        (
            "a ToolProvider",
            found_with(
                "chat",
                &Externals::default().with_tool_provider(provider_with(url)),
                |_, c| {
                    set(
                        c,
                        "/spec/tools/mcpServers",
                        json!({"search": {"providerRef": {"name": "search"}}}),
                    );
                },
            ),
        ),
    ]
}

/// A URL that is refused can carry a secret (a user name and password, a token in the query or the
/// path), and the issue goes to the `ConfigResolved` condition and the Events of every service that uses
/// the object. No issue says it, in any field that takes a URL, inline or by reference, and each still
/// says what is wrong.
#[test]
fn a_secret_in_a_refused_url_is_in_no_issue() {
    // (the URL, a word of the reason every field that refuses it must say, whether every field refuses it)
    let cases = [
        (
            format!("https://bot:{PASSWORD}@search.example.com/mcp"),
            "user name or password",
            true,
        ),
        (
            format!("https://bot:{PASSWORD}@search.example.com"),
            "user name or password",
            true,
        ),
        // `$` is refused in an MCP URL only (strict), a missing scheme everywhere.
        (
            format!("https://search.example.com/mcp?api_key={PASSWORD}$"),
            "`$`",
            false,
        ),
        (
            format!("https://search.example.com/{PASSWORD}/${{TOKEN}}"),
            "`$`",
            false,
        ),
        (
            format!("{PASSWORD}@search.example.com/mcp"),
            "not an http or https URL",
            true,
        ),
        (
            format!("search.example.com/mcp?api_key={PASSWORD}"),
            "not an http or https URL",
            true,
        ),
        (
            format!("https://search.example.com/mcp?api_key={PASSWORD} x"),
            "whitespace",
            true,
        ),
    ];
    for (url, reason, everywhere) in cases {
        let found = url_in_every_field(&url);
        assert!(
            found.iter().any(|(_, issues)| !issues.is_empty()),
            "{url} was accepted everywhere"
        );
        for (field, issues) in found {
            if everywhere {
                assert!(!issues.is_empty(), "{field}: {url} was accepted");
            }
            for issue in &issues {
                // Rendered as the controller does (`field: message`), which is what reaches the status.
                let shown = issue.to_string();
                assert!(
                    !shown.contains(PASSWORD),
                    "{field}: the issue echoes the secret of {url:?}: {shown}"
                );
            }
            if !issues.is_empty() {
                assert!(
                    issues.iter().any(|i| i.message.contains(reason)),
                    "{field}: no issue says {reason:?} for {url:?} in {issues:#?}"
                );
            }
        }
    }
}

// -------------------------------------- a bring-your-own A2A image (K11a, AD-054)

#[test]
fn the_harnesses_are_exclusive_without_an_api_server() {
    let found = issues("a2a", |_, c| {
        set(
            c,
            "/spec/harness/adam",
            json!({"binary": "adam-agent", "agent": {"folder": {"files": {"instructions.md": "x"}}}}),
        )
    });
    assert_issue(
        &found,
        "spec.harness",
        "type a2a needs the a2a block and no adam block",
    );
    let found = issues("coder", |_, c| {
        set(c, "/spec/harness/a2a", json!({"image": {"ref": "x:1"}}))
    });
    assert_issue(
        &found,
        "spec.harness",
        "type adam-rs needs the adam block and no a2a block",
    );
    // The model: required of adam-rs, refused for an a2a image, which brings its own.
    let found = issues("coder", |_, c| remove(c, "/spec/model"));
    assert_issue(&found, "spec.model", "an adam-rs agent needs a model");
    let found = issues("a2a", |_, c| {
        set(
            c,
            "/spec/model",
            json!({"model": "m", "baseUrl": {"value": "https://gateway.example.invalid/v1"}, "apiKeySecretRef": {"name": "s", "key": "k"}}),
        )
    });
    assert_issue(&found, "spec.model", "gets no model from the platform");
}

#[test]
fn an_a2a_config_refuses_the_adam_fields_it_cannot_use() {
    for (change, field, message) in [
        (
            (|_: &mut Value, c: &mut Value| {
                set(c, "/spec/environment/image", json!({"ref": "x:1"}))
            }) as Change,
            "spec.environment.image",
            "one image, one source",
        ),
        (
            |_, c| set(c, "/spec/environment/cache", json!({"existingClaim": "c"})),
            "spec.environment.cache",
            "no package cache",
        ),
        (
            |_, c| {
                set(
                    c,
                    "/spec/environment/volumes",
                    json!([{"name": "work", "scope": "agent", "mountPath": "/work", "source": {"persistent": {"size": "1Gi"}}}]),
                )
            },
            "spec.environment.volumes",
            "no work volume",
        ),
        (
            |_, c| {
                set(
                    c,
                    "/spec/environment/audienceTokens",
                    json!([{"name": "issuer", "audience": "pki.example", "expirationSeconds": 3600, "mountPath": "/var/run/pki"}]),
                )
            },
            "spec.environment.audienceTokens",
            "no audience token",
        ),
        (
            |_, c| set(c, "/spec/tools/githubMcp", json!({"sidecar": true})),
            "spec.tools",
            "gets no tools from the platform",
        ),
        (
            |_, c| set(c, "/spec/extraEnv", json!({"LOG_LEVEL": "debug"})),
            "spec.extraEnv",
            "one way to set a variable",
        ),
        (
            |s, _| set(s, "/spec/scaling/topology", json!("split")),
            "spec.scaling.topology",
            "an a2a image is one server",
        ),
    ] {
        let found = issues("a2a", change);
        assert_issue(&found, field, message);
    }
}

#[test]
fn an_a2a_variables_and_paths_are_checked_again_without_an_api_server() {
    let found = issues("a2a", |_, c| {
        set(c, "/spec/harness/a2a/env/0/name", json!("1BAD"))
    });
    assert_issue(&found, "env[0].name", "not a variable name");
    let found = issues("a2a", |_, c| {
        set(c, "/spec/harness/a2a/env/1/name", json!("LOG_LEVEL"))
    });
    assert_issue(&found, "env[1].name", "two variables");
    let found = issues("a2a", |_, c| {
        set(c, "/spec/harness/a2a/env/0", json!({"name": "ONLY_A_NAME"}))
    });
    assert_issue(&found, "env[0]", "exactly one of value and secretKeyRef");
    let found = issues("a2a", |_, c| {
        set(
            c,
            "/spec/harness/a2a/env/0",
            json!({"name": "BOTH", "value": "x", "secretKeyRef": {"name": "s", "key": "k"}}),
        )
    });
    assert_issue(&found, "env[0]", "exactly one of value and secretKeyRef");
    let found = issues("a2a", |_, c| set(c, "/spec/harness/a2a/port", json!(0)));
    assert_issue(&found, "port", "1 to 65535");
    let found = issues("a2a", |_, c| {
        set(c, "/spec/harness/a2a/cardPath", json!("card.json"))
    });
    assert_issue(&found, "cardPath", "starts with `/`");
    let found = issues("a2a", |_, c| {
        set(c, "/spec/harness/a2a/healthPath", json!("healthz"))
    });
    assert_issue(&found, "healthPath", "starts with `/`");
    let found = issues("a2a", |_, c| {
        set(c, "/spec/harness/a2a/image/ref", json!(""))
    });
    assert_issue(&found, "image.ref", "no space");
    let many: Vec<Value> = (0..65)
        .map(|i| json!({"name": format!("VAR_{i}"), "value": "x"}))
        .collect();
    let found = issues("a2a", |_, c| set(c, "/spec/harness/a2a/env", json!(many)));
    assert_issue(&found, "env", "at most 64");
}

// ------------------------------------------------------------------ the names of MCP servers

/// adam-rs refuses, at every start, an extra MCP file with a server whose name fails `server_name_ok`
/// (`crates/adam-agent-fs/src/load/mcp.rs`, *verified 2026-10-15* at `0391809`, read with `git show`):
/// the pod would restart for ever. The operator refuses the name before it makes the pod.
#[test]
fn a_server_name_adam_would_refuse_is_refused_here() {
    let long = "s".repeat(65);
    for bad in [
        "a__b",
        "__a",
        "a__",
        "a_",
        "_",
        long.as_str(),
        "bad name",
        "a.b",
    ] {
        let found = issues("chat", |_, c| {
            set(
                c,
                "/spec/tools/mcpServers",
                json!({ bad: {"url": "https://search.example.com/mcp"} }),
            );
        });
        assert!(
            found
                .iter()
                .any(|i| i.field.contains("mcpServers[") && i.message.contains("`__`")),
            "{bad:?}: {found:#?}"
        );
        // The same name from a ToolProvider is refused in the same words, since it is the config's own
        // name for the server.
        assert_eq!(
            found
                .iter()
                .filter(|i| i.message.contains("the server's name"))
                .count(),
            1,
            "{bad:?}: {found:#?}"
        );
    }
    // And the ones adam takes are accepted, up to 64 characters.
    let longest = "s".repeat(64);
    for ok in ["search", "a_b", "a-b", "_a", "S1", longest.as_str()] {
        let resolved = must_resolve("chat", |_, c| {
            set(
                c,
                "/spec/tools/mcpServers",
                json!({ ok: {"url": "https://search.example.com/mcp"} }),
            );
        });
        assert!(
            resolved
                .runtime
                .file_sets
                .iter()
                .any(|f| f.name.ends_with("-mcp")),
            "{ok}"
        );
    }
}

// ------------------------------------------------------------------ an MCP server loaded on demand (`when`)

fn provider_object(name: &str, mcp: Value) -> aap_api::ToolProvider {
    serde_json::from_value(json!({
        "apiVersion": "agents.vymalo.com/v1alpha1", "kind": "ToolProvider",
        "metadata": {"name": name, "namespace": "another-agentic-system"},
        "spec": {"title": "Search", "mcp": mcp},
    }))
    .unwrap()
}

#[test]
fn a_when_server_is_named_as_a_group_and_its_keywords_are_words() {
    let with = |id: &str, when: Value| {
        issues("chat", |_, c| {
            set(
                c,
                "/spec/tools/mcpServers",
                json!({ id: {"url": "https://search.example.invalid/mcp", "when": when}}),
            );
        })
    };
    // The name becomes the group's name (adam-rs ADR 0066): a hyphen, an upper-case letter or `__` is refused, and the
    // issue says which name and what to do.
    for bad in ["web-search", "WebSearch", "web__search", "_web"] {
        assert_issue(
            &with(bad, json!({"keywords": ["web"]})),
            &format!("mcpServers[{bad}].when"),
            "becomes its group's name",
        );
    }
    let long = "a".repeat(41);
    assert_issue(
        &with(&long, json!({"keywords": ["web"]})),
        "when",
        "at most 40 characters",
    );
    // The keywords: none, too many, an empty word, a long word, a control character.
    let found = with("web_search", json!({"keywords": []}));
    assert_issue(&found, "mcpServers[web_search].when.keywords", "never load");
    let found = with(
        "web_search",
        json!({"keywords": (0..17).map(|i| format!("w{i}")).collect::<Vec<_>>()}),
    );
    assert_issue(&found, "when.keywords", "17 keywords: at most 16");
    let found = with(
        "web_search",
        json!({"keywords": ["ok", "  ", &"k".repeat(65), "a\u{200b}b"]}),
    );
    assert_issue(&found, "when.keywords[1]", "is empty");
    assert_issue(&found, "when.keywords[2]", "longer than 64");
    assert_issue(&found, "when.keywords[3]", "control or format character");
    assert_eq!(found.len(), 3, "{found:?}");
}

#[test]
fn a_when_server_with_a_group_name_is_accepted_and_a_keyword_is_never_echoed() {
    // `web_search`, digits and single underscores are a group name; an accepted `when` has no issue at all.
    must_resolve("chat", |_, c| {
        set(
            c,
            "/spec/tools/mcpServers",
            json!({"web_search2": {"url": "https://search.example.invalid/mcp",
                                    "when": {"keywords": ["web", " Search "]}}}),
        );
    });
    let found = issues("chat", |_, c| {
        set(
            c,
            "/spec/tools/mcpServers",
            json!({"web_search": {"url": "https://search.example.invalid/mcp",
                                   "when": {"keywords": ["s3cr3t-word\u{0007}"]}}}),
        );
    });
    assert!(
        found.iter().all(|i| !i.message.contains("s3cr3t-word")),
        "{found:?}"
    );
}

#[test]
fn a_providers_when_is_judged_on_its_own_and_on_the_name_the_agent_gives_it() {
    // On its own: the keywords.
    let provider = provider_object(
        "search",
        json!({"url": "https://search.example.invalid/mcp", "when": {"keywords": [" "]}}),
    );
    let found = aap_domain::validate_provider(&provider).unwrap_err();
    assert_issue(
        &found,
        "ToolProvider search spec.mcp.when.keywords[0]",
        "is empty",
    );
    // Through an agent that names it under a name that is not a group name: the issue is about the provider's `when`,
    // where the keywords are, and its message says which name to change (the agent's key for the server).
    let provider = provider_object(
        "search",
        json!({"url": "https://search.example.invalid/mcp", "when": {"keywords": ["web"]}}),
    );
    let ext = Externals::default().with_tool_provider(provider);
    let found = issues_with_externals(&ext, "web-search");
    assert_issue(
        &found,
        "ToolProvider search spec.mcp.when",
        "rename the server",
    );
    // The agent's own `when` beside the reference wins, so the issue is the agent's.
    let found = issues_with_own_when(&ext);
    assert_issue(
        &found,
        "AgentConfig spec.tools.mcpServers[web-search].when",
        "rename the server",
    );
}

fn issues_with_externals(ext: &Externals, key: &str) -> Vec<ConfigIssue> {
    common::issues_with("chat", ext, |_, c| {
        set(
            c,
            "/spec/tools/mcpServers",
            json!({ key: {"providerRef": {"name": "search"}}}),
        );
    })
}

fn issues_with_own_when(ext: &Externals) -> Vec<ConfigIssue> {
    common::issues_with("chat", ext, |_, c| {
        set(
            c,
            "/spec/tools/mcpServers",
            json!({"web-search": {"providerRef": {"name": "search"}, "when": {"keywords": ["docs"]}}}),
        );
    })
}
