//! Cases of the `AgentObjects` suite, and the samples they write. The Kubernetes implementation (D5) is
//! held to exactly these.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::*;
use crate::{
    ARGO_TRACKING_ANNOTATION, Agent, AgentDraft, ETag, Kind, MANAGED_BY_DASHBOARD,
    MANAGED_BY_LABEL, ObjectsError, OfferedSecret, Owner, Precondition, SharedDraft, SharedKind,
    Stored,
};

/// A value no read of the port may carry: the cases plant it as the content of Secrets.
pub const SECRET_VALUE: &str = "aap-secret-value-never-read-2d7e90";

/// The spec of the snapshot the operator makes of revision `number` of `service` (AD-088): valid for the CRD, so that a real API
/// server takes it. Its `config` is free-form there and a stand-in here.
pub fn sample_revision(service: &str, number: u32) -> Value {
    let digest = |c: char| format!("sha256:{}", c.to_string().repeat(64));
    json!({
        "serviceRef": { "name": service },
        "number": number,
        "source": { "configRef": { "name": service }, "generation": 1 },
        "resolved": {
            "digest": digest('a'),
            "harness": { "type": "adam-rs", "binary": "adam-agent" },
            "image": "registry.example/agent:1",
            "environmentDigest": digest('b'),
            "toolsDigest": digest('c'),
            "securityDigest": digest('d'),
        },
        "config": { "harness": { "type": "adam-rs" } },
    })
}

/// The name of a Secret in the samples, with the sentinel in it.
fn secret(what: &str) -> String {
    format!("{SENTINEL}-{what}")
}

/// An agent that is only a folder, as the forms write one: it names no model and no tool server, and
/// every secret is a reference. Its audience is its use permission.
pub fn sample_agent(name: &str) -> AgentDraft {
    sample_agent_using(name, None, &[])
}

/// As [`sample_agent`], naming a `ModelEndpoint` and `ToolProvider`s.
pub fn sample_agent_using(name: &str, endpoint: Option<&str>, providers: &[&str]) -> AgentDraft {
    let model = match endpoint {
        Some(endpoint) => json!({ "model": "chat-model", "endpointRef": { "name": endpoint } }),
        None => json!({
            "model": "chat-model",
            "baseUrl": { "value": "https://gateway.example.invalid/v1" },
            "apiKeySecretRef": { "name": secret("models"), "key": "MODEL_API_KEY" },
        }),
    };
    let servers: serde_json::Map<String, Value> = providers
        .iter()
        .map(|p| ((*p).to_owned(), json!({ "providerRef": { "name": p } })))
        .collect();
    AgentDraft {
        name: name.to_owned(),
        service: json!({
            "description": "A sample agent.",
            "configRef": { "name": name },
            "interfaces": { "a2a": {
                "enabled": true,
                "bearerTokensSecretRef": { "name": secret("a2a"), "key": "A2A_BEARER_TOKENS" },
            } },
            "store": { "postgres": { "cnpg": { "instances": 1, "storage": { "size": "5Gi" } } } },
            "access": { "audience": [format!("agent.use:{name}")] },
            "registry": { "title": "Sample", "tags": ["sample"] },
        }),
        config: json!({
            "harness": { "type": "adam-rs", "adam": {
                "binary": "adam-agent",
                "agent": { "folder": { "files": { "instructions.md": "---\nname: sample\n---\nHello.\n" } } },
            } },
            "model": model,
            "tools": { "mcpServers": servers },
            "environment": {},
        }),
    }
}

/// A shared object of `kind`, as the forms write one: its secrets are references.
pub fn sample_shared(kind: SharedKind, name: &str) -> SharedDraft {
    let spec = match kind {
        SharedKind::Model => json!({
            "title": "Gateway",
            "baseUrl": { "secretRef": { "name": secret("models"), "key": "GATEWAY_BASE_URL" } },
            "apiKeySecretRef": { "name": secret("models"), "key": "GATEWAY_API_KEY" },
            "models": ["chat-model", "coding-model"],
        }),
        SharedKind::ToolServer => json!({
            "title": "Web search",
            "mcp": {
                "url": "https://search.example.invalid/mcp",
                "headers": { "Authorization": {
                    "prefix": "Bearer ",
                    "secretRef": { "name": secret("tools"), "key": "SEARCH_MCP_TOKEN" },
                } },
                "tools": [],
                "optional": true,
            },
        }),
        SharedKind::Environment => json!({
            "image": { "ref": "registry.example.invalid/agent:1.0.0" },
            "terminationGracePeriodSeconds": 30,
        }),
        SharedKind::SecurityProfile => json!({
            "title": "Strict",
            "runAsUser": 10001,
            "runAsGroup": 10001,
            "fsGroup": 10001,
            "images": { "requireDigest": false },
        }),
        SharedKind::ToolUniverse => json!({
            "mcpServers": { "search": { "providerRef": { "name": "search" } } },
        }),
        SharedKind::Policy => json!({
            "title": "Engineering agents",
            "audience": ["agent.use:coder", "agent.use:reviewer"],
        }),
        SharedKind::Route => json!({
            "agentRef": { "name": "route-target" },
            "hostnames": ["route.example.invalid"],
            "providerRef": { "name": "edge" },
        }),
    };
    SharedDraft {
        name: name.to_owned(),
        spec,
    }
}

/// Change a shared object's spec: its title, or, for a kind that has none (an `AgentEnvironment`), its grace period.
/// What was written is what a read gives back, so a case can tell that a write took.
pub fn edit(kind: SharedKind, spec: &mut Value, text: &str) {
    match kind {
        SharedKind::Environment => {
            spec["terminationGracePeriodSeconds"] = json!(30 + text.len());
        }
        // A universe has no `title`: a real API server refuses an undeclared field, so the edit is the keywords of its server.
        SharedKind::ToolUniverse => {
            spec["mcpServers"]["search"]["when"] = json!({ "keywords": [text] });
        }
        // A route has no `title` either: the edit is its one hostname, which the length of the text makes new.
        SharedKind::Route => {
            spec["hostnames"] = json!([format!("edit-{}.example.invalid", text.len())]);
        }
        SharedKind::Model
        | SharedKind::ToolServer
        | SharedKind::SecurityProfile
        | SharedKind::Policy => spec["title"] = json!(text),
    }
}

/// A status the operator might write for a shared object: a route's has no `usedBy`.
fn status_with_users(kind: SharedKind, generation: i64, users: &[&str]) -> Value {
    let mut status = json!({ "observedGeneration": generation });
    if kind.agents_name_it() {
        status["usedBy"] = json!(users);
    }
    status
}

fn remove(object: &mut Value, key: &str) {
    if let Some(map) = object.as_object_mut() {
        map.remove(key);
    }
}

/// As [`sample_agent`], naming the shared object `shared` of `kind`, the way a form writes it: a model by `endpointRef`, a
/// tool server by `providerRef`, an environment, a security profile and a tool universe by the config's own `*Ref`, and
/// an `AccessPolicy` by the service's `authorization.policyRef` (which replaces the audience).
pub fn sample_agent_naming(name: &str, kind: SharedKind, shared: &str) -> AgentDraft {
    let mut draft = match kind {
        SharedKind::Model => return sample_agent_using(name, Some(shared), &[]),
        // The same provider twice, under two names: one agent, once in the answer.
        SharedKind::ToolServer => return sample_agent_using(name, None, &[shared]),
        _ => sample_agent(name),
    };
    let name_ref = json!({ "name": shared });
    match kind {
        SharedKind::Environment => {
            remove(&mut draft.config, "environment");
            draft.config["environmentRef"] = name_ref;
        }
        SharedKind::SecurityProfile => draft.config["securityRef"] = name_ref,
        SharedKind::ToolUniverse => {
            remove(&mut draft.config, "tools");
            draft.config["toolUniverseRef"] = name_ref;
        }
        SharedKind::Policy => {
            remove(&mut draft.service, "access");
            draft.service["authorization"] = json!({ "policyRef": name_ref });
        }
        SharedKind::Model | SharedKind::ToolServer => {}
        // No agent names a route: callers skip it ([`SharedKind::agents_name_it`]).
        SharedKind::Route => unreachable!("no agent names a route"),
    }
    draft
}

/// A `Warning` about the object `object_name` of `kind`, whose last occurrence is `n` seconds into an hour (so that a bigger `n`
/// is a newer event).
pub fn event_seed(kind: &str, object_name: &str, n: u32) -> EventSeed {
    let at = |s: u32| format!("2026-11-14T10:{:02}:{:02}Z", s / 60, s % 60);
    EventSeed {
        object_kind: kind.to_owned(),
        object_name: object_name.to_owned(),
        event_type: "Warning".to_owned(),
        reason: format!("Reason{n}"),
        message: format!("message {n}"),
        count: 2,
        first_seen: at(0),
        last_seen: at(n),
        object_uid: None,
    }
}

/// An agent whose title is `title`, for a change that is easy to see.
fn retitled(draft: &AgentDraft, title: &str) -> AgentDraft {
    let mut changed = draft.clone();
    changed.service["registry"]["title"] = json!(title);
    changed
}

fn labelled_as_the_dashboards(object: &Stored) {
    assert_eq!(
        object.labels.get(MANAGED_BY_LABEL).map(String::as_str),
        Some(MANAGED_BY_DASHBOARD),
        "{} {} carries the label of the dashboard",
        object.kind,
        object.name
    );
    assert!(
        !object.annotations.contains_key(ARGO_TRACKING_ANNOTATION),
        "{} {} is not tracked by Argo CD",
        object.kind,
        object.name
    );
    assert_eq!(object.owner(), Owner::Dashboard);
}

async fn agent<O: ObjectsUnderTest>(p: &O, name: &str) -> Agent {
    p.get_agent(name).await.unwrap().unwrap()
}

fn config_of(agent: &Agent) -> &Stored {
    agent.config.as_ref().expect("the agent has its config")
}

/// The agent names of `prefix`, as `list_agents` gives them.
async fn listed<O: ObjectsUnderTest>(p: &O, prefix: &str) -> Vec<String> {
    p.list_agents()
        .await
        .unwrap()
        .iter()
        .map(|a| a.name().to_owned())
        .filter(|n| n.starts_with(prefix))
        .collect()
}

/// An agent whose model is `model`, for a change of the config that is easy to see.
fn reconfigured(draft: &AgentDraft, model: &str) -> AgentDraft {
    let mut changed = draft.clone();
    changed.config["model"]["model"] = json!(model);
    changed
}

/// An `AgentService` spec as `sample_agent(name)` writes it, that names the config `config`.
fn service_naming(name: &str, config: &str) -> Value {
    let mut service = sample_agent(name).service;
    service["configRef"]["name"] = json!(config);
    service
}

/// The error of a call that had to be refused. The panic of a call that was accepted names the call, so
/// that a test of the suite can tell which assertion of a case failed.
fn refused<T: std::fmt::Debug>(
    what: impl std::fmt::Display,
    result: Result<T, ObjectsError>,
) -> ObjectsError {
    match result {
        Err(error) => error,
        Ok(value) => {
            let shown: String = format!("{value:?}").chars().take(240).collect();
            panic!("{what}: was accepted, and gave {shown}")
        }
    }
}

/// Delete an agent on the token it has now.
async fn delete_agent_now<O: ObjectsUnderTest>(p: &O, name: &str) {
    let token = agent(p, name).await.etag();
    p.delete_agent(name, &token).await.unwrap();
}

/// Delete a shared object on the token it has now.
async fn delete_shared_now<O: ObjectsUnderTest>(p: &O, kind: SharedKind, name: &str) {
    let token = p.get_shared(kind, name).await.unwrap().unwrap().etag();
    p.delete_shared(kind, name, &token).await.unwrap();
}

/// Whether `error` says that `by` (in this order) name the config `config`.
fn is_referenced_config(error: &ObjectsError, config: &str, by: &[&str]) -> bool {
    matches!(
        error,
        ObjectsError::Referenced { kind: Kind::AgentConfig, name, by: users }
            if name == config && users.iter().map(String::as_str).eq(by.iter().copied())
    )
}

/// Whether `error` says that the object of `kind` is not the dashboard's.
fn is_not_owned(error: &ObjectsError, kind: Kind) -> bool {
    matches!(error, ObjectsError::NotOwned { kind: k, .. } if *k == kind)
}

/// Cases of the objects suite, as plain async functions for harnesses that do not use the macro.
///
/// A case that expects a refusal names the call it refuses in its panic (`refused`), so that the test of
/// the suite for each fault can require the one assertion that fault has to break.
#[allow(missing_docs)] // each case is named for what it asserts
pub mod cases {
    use super::*;

    pub async fn an_agent_is_created_and_read_back<O: ObjectsUnderTest>(p: O) {
        let name = unique("ag");
        let draft = sample_agent(&name);
        let made = p
            .put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .unwrap();
        assert_eq!(made.name(), name);
        assert_eq!(made.service.kind, Kind::AgentService);
        assert_eq!(config_of(&made).kind, Kind::AgentConfig);
        assert_eq!(made.service.name, name);
        assert_eq!(
            config_of(&made).name,
            name,
            "an agent's config has its name"
        );
        assert_eq!(
            made.service.spec, draft.service,
            "the spec is what was written"
        );
        assert_eq!(config_of(&made).spec, draft.config);
        labelled_as_the_dashboards(&made.service);
        labelled_as_the_dashboards(config_of(&made));
        assert_eq!(made.owner(), Owner::Dashboard);
        assert_eq!(
            made.service.status, None,
            "the operator has not written a status"
        );

        let read = agent(&p, &name).await;
        assert_eq!(read, made, "a read gives what the write gave");
        assert_eq!(read.etag(), made.etag());
        let in_the_list = p
            .list_agents()
            .await
            .unwrap()
            .into_iter()
            .find(|a| a.name() == name)
            .expect("the agent is listed");
        assert_eq!(in_the_list, made);
        assert_eq!(p.get_agent(&unique("none")).await.unwrap(), None);
    }

    pub async fn a_second_create_is_refused_and_changes_nothing<O: ObjectsUnderTest>(p: O) {
        let name = unique("ag");
        let draft = sample_agent(&name);
        let made = p
            .put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .unwrap();
        // Both objects would change if the create were accepted.
        let other = reconfigured(&retitled(&draft, "Other"), "another-model");
        let err = refused(
            "a second create",
            p.put_agent(&other, &Precondition::DoesNotExist).await,
        );
        assert!(
            matches!(&err, ObjectsError::AlreadyExists { kind: Kind::AgentService, name: n } if *n == name),
            "{err:?}"
        );
        assert_eq!(agent(&p, &name).await, made, "nothing was written");
    }

    pub async fn a_replace_with_the_current_token_changes_the_agent<O: ObjectsUnderTest>(p: O) {
        let name = unique("ag");
        let draft = sample_agent(&name);
        let first = p
            .put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .unwrap();
        let changed = retitled(&draft, "Renamed");
        let second = p
            .put_agent(&changed, &Precondition::Matches(first.etag()))
            .await
            .unwrap();
        assert_eq!(second.service.spec, changed.service);
        assert_ne!(second.etag(), first.etag(), "a change moves the token");
        assert!(
            second.service.generation > first.service.generation,
            "a change of the spec moves the generation: {} then {}",
            first.service.generation,
            second.service.generation
        );
        assert_eq!(agent(&p, &name).await, second);
        labelled_as_the_dashboards(&second.service);
        labelled_as_the_dashboards(config_of(&second));
    }

    pub async fn a_stale_token_is_refused_and_nothing_changes<O: ObjectsUnderTest>(p: O) {
        let name = unique("ag");
        let draft = sample_agent(&name);
        let first = p
            .put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .unwrap();
        let second = p
            .put_agent(
                &retitled(&draft, "Saved first"),
                &Precondition::Matches(first.etag()),
            )
            .await
            .unwrap();
        // The second administrator still holds the first token.
        let err = refused(
            "a replace with a stale token",
            p.put_agent(
                &retitled(&draft, "Saved second"),
                &Precondition::Matches(first.etag()),
            )
            .await,
        );
        assert!(matches!(err, ObjectsError::PreconditionFailed), "{err:?}");
        assert_eq!(
            agent(&p, &name).await,
            second,
            "the stale write changed nothing"
        );
        // A token no object ever had is as stale.
        let err = refused(
            "a replace with a token nothing ever had",
            p.put_agent(&draft, &Precondition::Matches(ETag::new("0.nothing")))
                .await,
        );
        assert!(matches!(err, ObjectsError::PreconditionFailed), "{err:?}");
    }

    pub async fn a_refused_write_changes_neither_object<O: ObjectsUnderTest>(p: O) {
        // An agent is two objects and a store may write them one after the other: a write that is refused
        // for the one must not have written the other.
        let name = unique("ag");
        let draft = sample_agent(&name);
        let first = p
            .put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .unwrap();

        // The token is stale on the service only, and the draft changes the config only.
        let by_another = retitled(&draft, "Saved by another administrator");
        let second = p
            .put_agent(&by_another, &Precondition::Matches(first.etag()))
            .await
            .unwrap();
        let config_edit = reconfigured(&by_another, "the-edit-of-the-config");
        let err = refused(
            "a replace that changes the config, on a token stale on the service",
            p.put_agent(&config_edit, &Precondition::Matches(first.etag()))
                .await,
        );
        assert!(matches!(err, ObjectsError::PreconditionFailed), "{err:?}");
        assert_eq!(
            agent(&p, &name).await,
            second,
            "the config was written by a refused replace"
        );

        // The token is stale on the config only, and the draft changes the service only.
        let by_another = reconfigured(&by_another, "the-model-of-another-administrator");
        let third = p
            .put_agent(&by_another, &Precondition::Matches(second.etag()))
            .await
            .unwrap();
        let service_edit = retitled(&by_another, "the-edit-of-the-service");
        let err = refused(
            "a replace that changes the service, on a token stale on the config",
            p.put_agent(&service_edit, &Precondition::Matches(second.etag()))
                .await,
        );
        assert!(matches!(err, ObjectsError::PreconditionFailed), "{err:?}");
        assert_eq!(
            agent(&p, &name).await,
            third,
            "the service was written by a refused replace"
        );
    }

    pub async fn a_change_of_either_object_makes_the_token_stale<O: ObjectsUnderTest>(p: O) {
        let name = unique("ag");
        let draft = sample_agent(&name);
        let first = p
            .put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .unwrap();

        // Only the config changes.
        let config_only = reconfigured(&draft, "another-model");
        let second = p
            .put_agent(&config_only, &Precondition::Matches(first.etag()))
            .await
            .unwrap();
        assert_ne!(second.etag(), first.etag(), "the config moved the token");
        assert_eq!(second.service.spec, first.service.spec);
        // The token from before is refused, by a replace and by a delete, though the service did not change.
        let err = refused(
            "a replace with the token from before a change of the config",
            p.put_agent(&config_only, &Precondition::Matches(first.etag()))
                .await,
        );
        assert!(matches!(err, ObjectsError::PreconditionFailed), "{err:?}");
        let err = refused(
            "a delete with the token from before a change of the config",
            p.delete_agent(&name, &first.etag()).await,
        );
        assert!(matches!(err, ObjectsError::PreconditionFailed), "{err:?}");
        assert_eq!(
            agent(&p, &name).await,
            second,
            "the refusals changed nothing"
        );

        // Only the service changes.
        let service_only = retitled(&config_only, "a-title-of-the-service");
        let third = p
            .put_agent(&service_only, &Precondition::Matches(second.etag()))
            .await
            .unwrap();
        assert_ne!(third.etag(), second.etag(), "the service moved the token");
        assert_eq!(config_of(&third).spec, config_of(&second).spec);
        let err = refused(
            "a replace with the token from before a change of the service",
            p.put_agent(&service_only, &Precondition::Matches(second.etag()))
                .await,
        );
        assert!(matches!(err, ObjectsError::PreconditionFailed), "{err:?}");
        let err = refused(
            "a delete with the token from before a change of the service",
            p.delete_agent(&name, &second.etag()).await,
        );
        assert!(matches!(err, ObjectsError::PreconditionFailed), "{err:?}");
        assert_eq!(
            agent(&p, &name).await,
            third,
            "the refusals changed nothing"
        );
    }

    pub async fn a_token_is_for_the_object_it_was_read_from<O: ObjectsUnderTest>(p: O) {
        let (a, b) = (unique("ag"), unique("ag"));
        let made_a = p
            .put_agent(&sample_agent(&a), &Precondition::DoesNotExist)
            .await
            .unwrap();
        let made_b = p
            .put_agent(&sample_agent(&b), &Precondition::DoesNotExist)
            .await
            .unwrap();
        assert_ne!(made_a.etag(), made_b.etag());
        let err = refused(
            "a replace of one agent with the token of another",
            p.put_agent(
                &retitled(&sample_agent(&b), "Not mine"),
                &Precondition::Matches(made_a.etag()),
            )
            .await,
        );
        assert!(matches!(err, ObjectsError::PreconditionFailed), "{err:?}");
        let err = refused(
            "a delete of one agent with the token of another",
            p.delete_agent(&b, &made_a.etag()).await,
        );
        assert!(matches!(err, ObjectsError::PreconditionFailed), "{err:?}");
        assert_eq!(agent(&p, &b).await, made_b, "nothing was changed");

        // A model and a tool server of one name are two objects, and each token is its object's.
        let name = unique("sh");
        let model = p
            .put_shared(
                SharedKind::Model,
                &sample_shared(SharedKind::Model, &name),
                &Precondition::DoesNotExist,
            )
            .await
            .unwrap();
        let tool = p
            .put_shared(
                SharedKind::ToolServer,
                &sample_shared(SharedKind::ToolServer, &name),
                &Precondition::DoesNotExist,
            )
            .await
            .unwrap();
        assert_ne!(model.etag(), tool.etag());
        let err = refused(
            "a replace of a tool server with the token of a model",
            p.put_shared(
                SharedKind::ToolServer,
                &sample_shared(SharedKind::ToolServer, &name),
                &Precondition::Matches(model.etag()),
            )
            .await,
        );
        assert!(matches!(err, ObjectsError::PreconditionFailed), "{err:?}");
        let err = refused(
            "a delete of a tool server with the token of a model",
            p.delete_shared(SharedKind::ToolServer, &name, &model.etag())
                .await,
        );
        assert!(matches!(err, ObjectsError::PreconditionFailed), "{err:?}");
        assert_eq!(
            p.get_shared(SharedKind::ToolServer, &name).await.unwrap(),
            Some(tool),
            "nothing was changed"
        );
    }

    pub async fn a_replace_of_an_agent_that_is_not_there_is_not_found<O: ObjectsUnderTest>(p: O) {
        let name = unique("ag");
        let err = refused(
            "a replace of an agent that is not there",
            p.put_agent(
                &sample_agent(&name),
                &Precondition::Matches(ETag::new("1:1.1:1")),
            )
            .await,
        );
        assert!(
            matches!(
                &err,
                ObjectsError::NotFound {
                    kind: Kind::AgentService,
                    ..
                }
            ),
            "{err:?}"
        );
        assert_eq!(p.get_agent(&name).await.unwrap(), None, "nothing was made");
    }

    pub async fn a_body_that_is_not_acceptable_is_invalid_with_fields<O: ObjectsUnderTest>(p: O) {
        let name = unique("ag");
        // The config of an agent has the agent's name.
        let mut draft = sample_agent(&name);
        draft.service["configRef"]["name"] = json!("somebody-else");
        let err = refused(
            "a create whose configRef is not the agent's name",
            p.put_agent(&draft, &Precondition::DoesNotExist).await,
        );
        let ObjectsError::Invalid(fields) = &err else {
            panic!("{err:?}")
        };
        assert!(
            fields
                .iter()
                .any(|f| f.kind == Kind::AgentService && f.path == "spec.configRef.name"),
            "{fields:?}"
        );
        assert_eq!(p.get_agent(&name).await.unwrap(), None, "nothing was made");

        // What the backend itself refuses.
        for kind in [Kind::AgentService, Kind::AgentConfig] {
            let Some((spec, path)) = p.refused_spec(kind) else {
                continue;
            };
            let mut draft = sample_agent(&name);
            match kind {
                Kind::AgentService => draft.service = spec,
                _ => draft.config = spec,
            }
            let err = refused(
                format!("a create of a {kind} the backend refuses"),
                p.put_agent(&draft, &Precondition::DoesNotExist).await,
            );
            let ObjectsError::Invalid(fields) = &err else {
                panic!("{kind}: {err:?}")
            };
            assert!(
                fields
                    .iter()
                    .any(|f| f.kind == kind && f.path.contains(&path)),
                "{kind}: a field of {kind} has {path} in its path: {fields:?}"
            );
            assert_eq!(p.get_agent(&name).await.unwrap(), None, "nothing was made");
        }
    }

    pub async fn an_agent_is_deleted_with_its_config<O: ObjectsUnderTest>(p: O) {
        let name = unique("ag");
        let draft = sample_agent(&name);
        let made = p
            .put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .unwrap();
        p.delete_agent(&name, &made.etag()).await.unwrap();
        assert_eq!(p.get_agent(&name).await.unwrap(), None);
        assert!(!listed(&p, &name).await.contains(&name));
        let err = refused(
            "a delete of an agent that is not there",
            p.delete_agent(&name, &made.etag()).await,
        );
        assert!(
            matches!(
                &err,
                ObjectsError::NotFound {
                    kind: Kind::AgentService,
                    ..
                }
            ),
            "{err:?}"
        );

        // The config went with the service: a new agent of the name starts a new config.
        let mut again = draft.clone();
        again.config["model"]["model"] = json!("a-model-the-old-config-did-not-have");
        let new = p
            .put_agent(&again, &Precondition::DoesNotExist)
            .await
            .unwrap();
        assert_eq!(
            config_of(&new).generation,
            1,
            "the old config is not what was replaced"
        );
        assert_ne!(new.etag(), made.etag());
    }

    pub async fn a_delete_holds_the_token_it_is_given<O: ObjectsUnderTest>(p: O) {
        let name = unique("ag");
        let draft = sample_agent(&name);
        let first = p
            .put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .unwrap();
        let second = p
            .put_agent(
                &retitled(&draft, "Moved on"),
                &Precondition::Matches(first.etag()),
            )
            .await
            .unwrap();
        let err = refused(
            "a delete with a stale token",
            p.delete_agent(&name, &first.etag()).await,
        );
        assert!(matches!(err, ObjectsError::PreconditionFailed), "{err:?}");
        assert_eq!(
            agent(&p, &name).await,
            second,
            "the stale delete changed nothing"
        );
        p.delete_agent(&name, &second.etag()).await.unwrap();
        assert_eq!(p.get_agent(&name).await.unwrap(), None);
    }

    pub async fn a_terminating_agent_is_listed_as_deleting<O: ObjectsUnderTest>(p: O) {
        // The operator's finalizer is releasing the compute and the store: the agent is still there, and says so.
        let (name, other) = (unique("ag"), unique("ag"));
        let draft = sample_agent(&name);
        let made = p
            .put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .unwrap();
        p.put_agent(&sample_agent(&other), &Precondition::DoesNotExist)
            .await
            .unwrap();
        assert!(!made.deleting(), "an agent is not being deleted");
        assert!(!made.service.deleting);

        p.seed_terminating(&name).await;
        let seen = agent(&p, &name).await;
        assert!(seen.service.deleting, "the service is being deleted");
        assert!(seen.deleting());
        assert!(
            !config_of(&seen).deleting,
            "the config is not: the operator reads it"
        );
        assert_eq!(seen.service.spec, draft.service, "it is read as it was");
        assert_eq!(config_of(&seen).spec, draft.config);
        let listed = p
            .list_agents()
            .await
            .unwrap()
            .into_iter()
            .find(|a| a.name() == name)
            .expect("an agent that is being deleted is listed");
        assert_eq!(listed, seen);
        assert!(listed.deleting());
        assert!(
            !agent(&p, &other).await.deleting(),
            "the other agents are not"
        );
    }

    pub async fn a_deleting_agent_refuses_a_write<O: ObjectsUnderTest>(p: O) {
        let name = unique("ag");
        let draft = sample_agent(&name);
        p.put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .unwrap();
        p.seed_terminating(&name).await;
        let before = agent(&p, &name).await;
        assert!(before.deleting());

        let is_deleting = |error: &ObjectsError| {
            matches!(
                error,
                ObjectsError::Deleting { kind: Kind::AgentService, name: n } if *n == name
            ) && error.class() == ErrorClass::Conflict
        };
        let changed = reconfigured(&retitled(&draft, "Written while it goes"), "another-model");
        let err = refused(
            "a replace of an agent that is being deleted",
            p.put_agent(&changed, &Precondition::Matches(before.etag()))
                .await,
        );
        assert!(is_deleting(&err), "{err:?}");
        let err = refused(
            "a create over an agent that is being deleted",
            p.put_agent(&changed, &Precondition::DoesNotExist).await,
        );
        assert!(is_deleting(&err), "{err:?}");
        assert_eq!(agent(&p, &name).await, before, "nothing was written");

        // Once it is gone, the name is free.
        p.run_finalizer(&name).await;
        assert_eq!(p.get_agent(&name).await.unwrap(), None);
        // (The config the operator read is left: a create over it takes it over.)
        p.put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .expect("a create of the name of an agent that is gone");
    }

    pub async fn a_delete_leaves_the_config_while_the_operator_finalizes<O: ObjectsUnderTest>(
        p: O,
    ) {
        // The operator's finalizer reads the config to honour the deletion policy: a policy changed just before the
        // delete has to be honoured, and the operator can only honour what it can still read.
        let name = unique("ag");
        let draft = sample_agent(&name);
        p.put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .unwrap();
        p.seed_finalizer(&name).await;
        let made = agent(&p, &name).await;

        p.delete_agent(&name, &made.etag())
            .await
            .expect("a delete of a service the operator is finalizing is accepted");
        let seen = agent(&p, &name).await;
        assert!(seen.service.deleting, "the service is being deleted");
        assert_eq!(
            seen.config.as_ref().map(|c| &c.spec),
            Some(&draft.config),
            "the config stays while the operator finalizes: it is what the operator reads"
        );
        assert!(
            !p.list_orphans()
                .await
                .unwrap()
                .iter()
                .any(|o| o.name == name),
            "a config that a service names is not an orphan"
        );

        // A second delete is accepted and changes nothing more.
        p.delete_agent(&name, &seen.etag())
            .await
            .expect("a delete of an agent that is being deleted is accepted");
        assert_eq!(config_of(&agent(&p, &name).await).spec, draft.config);

        // The operator is done: the agent is gone, and its config is not.
        p.run_finalizer(&name).await;
        assert_eq!(p.get_agent(&name).await.unwrap(), None, "the agent is gone");
        assert!(!listed(&p, &name).await.contains(&name));
        let orphan = p
            .list_orphans()
            .await
            .unwrap()
            .into_iter()
            .find(|o| o.name == name)
            .expect("the config the delete left is an orphan");
        assert_eq!(orphan.kind, Kind::AgentConfig);
        assert_eq!(orphan.spec, draft.config);
        labelled_as_the_dashboards(&orphan);
    }

    pub async fn an_orphan_config_is_deleted_by_a_delete_of_its_name<O: ObjectsUnderTest>(p: O) {
        let (name, other) = (unique("ag"), unique("half"));
        let draft = sample_agent(&name);
        p.put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .unwrap();
        p.seed_finalizer(&name).await;
        let made = agent(&p, &name).await;
        p.delete_agent(&name, &made.etag()).await.unwrap();
        p.run_finalizer(&name).await;
        // What a create that failed halfway leaves is one too.
        p.seed_orphan_config(&other, sample_agent(&other).config)
            .await;

        let orphans = |all: Vec<Stored>| -> Vec<String> {
            all.into_iter()
                .map(|o| o.name)
                .filter(|n| *n == name || *n == other)
                .collect()
        };
        let mut both = vec![name.clone(), other.clone()];
        both.sort();
        assert_eq!(
            orphans(p.list_orphans().await.unwrap()),
            both,
            "the orphans, ordered by name"
        );
        assert_eq!(
            p.get_agent(&name).await.unwrap(),
            None,
            "a config alone is not an agent"
        );

        // The token is the config's own: the operator's status moved it.
        let orphan = p
            .list_orphans()
            .await
            .unwrap()
            .into_iter()
            .find(|o| o.name == name)
            .unwrap();
        p.set_status(Kind::AgentConfig, &name, json!({ "observedGeneration": 1 }))
            .await;
        let err = refused(
            "a delete of an orphan config with a stale token",
            p.delete_agent(&name, &orphan.etag()).await,
        );
        assert!(matches!(err, ObjectsError::PreconditionFailed), "{err:?}");
        let err = refused(
            "a delete of an orphan config with the token of the agent it was",
            p.delete_agent(&name, &made.etag()).await,
        );
        assert!(matches!(err, ObjectsError::PreconditionFailed), "{err:?}");
        assert!(
            orphans(p.list_orphans().await.unwrap()).contains(&name),
            "the stale delete changed nothing"
        );

        let orphan = p
            .list_orphans()
            .await
            .unwrap()
            .into_iter()
            .find(|o| o.name == name)
            .unwrap();
        p.delete_agent(&name, &orphan.etag())
            .await
            .expect("a delete of an orphan config on its own token");
        assert_eq!(
            orphans(p.list_orphans().await.unwrap()),
            vec![other.clone()],
            "the config is gone, the other orphan is not"
        );
        let err = refused(
            "a delete of an agent that is not there",
            p.delete_agent(&name, &orphan.etag()).await,
        );
        assert!(
            matches!(
                &err,
                ObjectsError::NotFound {
                    kind: Kind::AgentService,
                    ..
                }
            ),
            "{err:?}"
        );
        // And the name is free.
        p.put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .unwrap();
    }

    pub async fn a_config_that_is_not_an_orphan_is_never_deleted_as_one<O: ObjectsUnderTest>(p: O) {
        let token = ETag::new("1");
        // A config that is GitOps's, with no service.
        for how in [Foreign::Unlabelled, Foreign::ArgoTracked] {
            let name = unique("gitops-config");
            let config = sample_agent(&name).config;
            p.seed_foreign(Kind::AgentConfig, &name, config.clone(), how)
                .await;
            assert!(
                !p.list_orphans()
                    .await
                    .unwrap()
                    .iter()
                    .any(|o| o.name == name),
                "{how:?}: a GitOps config is not an orphan"
            );
            let err = refused(
                format!("{how:?}: a delete of a GitOps config that no service names"),
                p.delete_agent(&name, &token).await,
            );
            assert!(is_not_owned(&err, Kind::AgentConfig), "{how:?}: {err:?}");
            // It is still there: a service that names it has it.
            let reader = unique("reader");
            p.seed_foreign(
                Kind::AgentService,
                &reader,
                service_naming(&reader, &name),
                Foreign::Unlabelled,
            )
            .await;
            assert_eq!(
                agent(&p, &reader).await.config.map(|c| c.spec),
                Some(config),
                "{how:?}: the config was not deleted"
            );
        }

        // A config of the dashboard that a service names, whoever owns that service.
        let (orphan, namer) = (unique("named"), unique("namer"));
        let config = sample_agent(&orphan).config;
        p.seed_orphan_config(&orphan, config.clone()).await;
        p.seed_foreign(
            Kind::AgentService,
            &namer,
            service_naming(&namer, &orphan),
            Foreign::Unlabelled,
        )
        .await;
        assert!(
            !p.list_orphans()
                .await
                .unwrap()
                .iter()
                .any(|o| o.name == orphan),
            "a config that a service names is not an orphan"
        );
        let err = refused(
            "a delete of a config that another service names",
            p.delete_agent(&orphan, &token).await,
        );
        assert!(is_referenced_config(&err, &orphan, &[&namer]), "{err:?}");
        assert_eq!(
            agent(&p, &namer).await.config.map(|c| c.spec),
            Some(config),
            "the config was not deleted"
        );
    }

    pub async fn a_gitops_agent_is_read_and_never_written<O: ObjectsUnderTest>(p: O) {
        for how in [Foreign::Unlabelled, Foreign::ArgoTracked] {
            let name = unique("gitops");
            let draft = sample_agent(&name);
            p.seed_foreign(Kind::AgentConfig, &name, draft.config.clone(), how)
                .await;
            p.seed_foreign(Kind::AgentService, &name, draft.service.clone(), how)
                .await;

            let seen = agent(&p, &name).await;
            assert_eq!(seen.owner(), Owner::GitOps, "{how:?}");
            assert_eq!(
                seen.service.spec, draft.service,
                "{how:?}: it is read whole"
            );
            assert_eq!(config_of(&seen).spec, draft.config);
            assert!(
                listed(&p, &name).await.contains(&name),
                "{how:?}: it is listed"
            );

            let changed = retitled(&draft, "Dashboard's edit");
            let err = refused(
                format!("{how:?}: a replace of a GitOps agent"),
                p.put_agent(&changed, &Precondition::Matches(seen.etag()))
                    .await,
            );
            assert!(
                matches!(err, ObjectsError::NotOwned { .. }),
                "{how:?}: {err:?}"
            );
            let err = refused(
                format!("{how:?}: a create over a GitOps agent"),
                p.put_agent(&changed, &Precondition::DoesNotExist).await,
            );
            assert!(
                matches!(
                    &err,
                    ObjectsError::AlreadyExists {
                        kind: Kind::AgentService,
                        ..
                    }
                ),
                "{how:?}: a create over a name that exists: {err:?}"
            );
            let err = refused(
                format!("{how:?}: a delete of a GitOps agent"),
                p.delete_agent(&name, &seen.etag()).await,
            );
            assert!(
                matches!(err, ObjectsError::NotOwned { .. }),
                "{how:?}: {err:?}"
            );
            assert_eq!(agent(&p, &name).await, seen, "{how:?}: nothing was changed");
        }
    }

    pub async fn a_gitops_config_blocks_the_create_of_its_name<O: ObjectsUnderTest>(p: O) {
        for how in [Foreign::Unlabelled, Foreign::ArgoTracked] {
            let name = unique("gitops");
            let draft = sample_agent(&name);
            p.seed_foreign(Kind::AgentConfig, &name, draft.config.clone(), how)
                .await;
            let err = refused(
                format!("{how:?}: a create over a GitOps config"),
                p.put_agent(&draft, &Precondition::DoesNotExist).await,
            );
            assert!(is_not_owned(&err, Kind::AgentConfig), "{how:?}: {err:?}");
            assert_eq!(
                p.get_agent(&name).await.unwrap(),
                None,
                "{how:?}: no service was made"
            );
        }
    }

    pub async fn a_pair_with_one_gitops_object_is_gitops<O: ObjectsUnderTest>(p: O) {
        // The dashboard wrote both; then something else took one of them (Argo CD tracks the config only,
        // or a GitOps author applies the service over it).
        for which in [Kind::AgentService, Kind::AgentConfig] {
            for how in [Foreign::Unlabelled, Foreign::ArgoTracked] {
                let name = unique("mixed");
                let draft = sample_agent(&name);
                p.put_agent(&draft, &Precondition::DoesNotExist)
                    .await
                    .unwrap();
                let spec = match which {
                    Kind::AgentService => draft.service.clone(),
                    _ => draft.config.clone(),
                };
                p.seed_foreign(which, &name, spec, how).await;

                let seen = agent(&p, &name).await;
                let (theirs, ours) = match which {
                    Kind::AgentService => (&seen.service, config_of(&seen)),
                    _ => (config_of(&seen), &seen.service),
                };
                assert_eq!(theirs.owner(), Owner::GitOps, "{which} {how:?}");
                assert_eq!(ours.owner(), Owner::Dashboard, "{which} {how:?}");
                assert_eq!(
                    seen.owner(),
                    Owner::GitOps,
                    "{which} {how:?}: one is enough"
                );

                // A draft that would change both objects.
                let changed = reconfigured(&retitled(&draft, "Dashboard's edit"), "edited-model");
                let err = refused(
                    format!("{how:?}: a replace of an agent whose {which} is GitOps's"),
                    p.put_agent(&changed, &Precondition::Matches(seen.etag()))
                        .await,
                );
                assert!(is_not_owned(&err, which), "{which} {how:?}: {err:?}");
                let err = refused(
                    format!("{how:?}: a delete of an agent whose {which} is GitOps's"),
                    p.delete_agent(&name, &seen.etag()).await,
                );
                assert!(is_not_owned(&err, which), "{which} {how:?}: {err:?}");
                assert_eq!(
                    agent(&p, &name).await,
                    seen,
                    "{which} {how:?}: neither object was changed"
                );
            }
        }
    }

    pub async fn a_create_after_a_half_failed_create_takes_the_config_over<O: ObjectsUnderTest>(
        p: O,
    ) {
        // The first write of a create (the config) went through and the second failed: the dashboard's own
        // config is there and no service. A retry of the create finishes the job.
        let name = unique("half");
        let draft = sample_agent(&name);
        p.seed_orphan_config(&name, reconfigured(&draft, "the-failed-create").config)
            .await;
        assert_eq!(
            p.get_agent(&name).await.unwrap(),
            None,
            "a config alone is not an agent"
        );
        assert!(!listed(&p, &name).await.contains(&name));

        let made = p
            .put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .expect("a create after a create that failed halfway takes the config over");
        assert_eq!(
            config_of(&made).spec,
            draft.config,
            "the config is the new create's"
        );
        labelled_as_the_dashboards(&made.service);
        labelled_as_the_dashboards(config_of(&made));
        assert_eq!(agent(&p, &name).await, made);

        // From then on it is an agent like any other.
        p.put_agent(
            &retitled(&draft, "After the retry"),
            &Precondition::Matches(made.etag()),
        )
        .await
        .unwrap();
    }

    pub async fn agents_are_listed_by_name_and_are_independent<O: ObjectsUnderTest>(p: O) {
        let prefix = unique("ls");
        let names: Vec<String> = ["c", "a", "b"]
            .iter()
            .map(|s| format!("{prefix}-{s}"))
            .collect();
        for name in &names {
            p.put_agent(&sample_agent(name), &Precondition::DoesNotExist)
                .await
                .unwrap();
        }
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(listed(&p, &prefix).await, sorted, "ordered by name");
        delete_agent_now(&p, &names[1]).await;
        let mut left: Vec<String> = names.iter().filter(|n| **n != names[1]).cloned().collect();
        left.sort();
        assert_eq!(
            listed(&p, &prefix).await,
            left,
            "deleting one leaves the others"
        );
        for name in left {
            assert!(agent(&p, &name).await.config.is_some());
        }
    }

    pub async fn an_agent_whose_config_is_missing_is_listed_and_read<O: ObjectsUnderTest>(p: O) {
        // The operator marks such a service `Blocked`, and the dashboard shows it: it is an agent.
        let name = unique("blocked");
        let service = service_naming(&name, &format!("{name}-gone"));
        p.seed_foreign(
            Kind::AgentService,
            &name,
            service.clone(),
            Foreign::Unlabelled,
        )
        .await;
        let read = p
            .get_agent(&name)
            .await
            .unwrap()
            .expect("a service whose config is missing is an agent");
        assert_eq!(read.service.spec, service);
        assert_eq!(read.config, None, "its config is not there");
        let listed = p
            .list_agents()
            .await
            .unwrap()
            .into_iter()
            .find(|a| a.name() == name)
            .expect("a service whose config is missing is listed");
        assert_eq!(listed, read);

        // The config is the one the service names, whatever its name is.
        let config = format!("{name}-config");
        p.seed_foreign(
            Kind::AgentConfig,
            &config,
            sample_agent(&name).config,
            Foreign::Unlabelled,
        )
        .await;
        let other = unique("names-another");
        p.seed_foreign(
            Kind::AgentService,
            &other,
            service_naming(&other, &config),
            Foreign::Unlabelled,
        )
        .await;
        assert_eq!(
            agent(&p, &other).await.config.map(|c| c.name),
            Some(config),
            "the config of a service is the one it names"
        );
    }

    pub async fn an_agent_whose_config_another_service_names_is_left_alone<O: ObjectsUnderTest>(
        p: O,
    ) {
        // The dashboard never shares a config between two services; a GitOps service that names the
        // config of a dashboard agent makes it shared, and the dashboard stops touching it.
        let name = unique("shared-config");
        let prefix = unique("sharer");
        let (a, b) = (format!("{prefix}-a"), format!("{prefix}-b"));
        let draft = sample_agent(&name);
        let made = p
            .put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .unwrap();
        for sharer in [&b, &a] {
            p.seed_foreign(
                Kind::AgentService,
                sharer,
                service_naming(sharer, &name),
                Foreign::Unlabelled,
            )
            .await;
        }

        let changed = reconfigured(&retitled(&draft, "Dashboard's edit"), "edited-model");
        let err = refused(
            "a replace of an agent whose config another service names",
            p.put_agent(&changed, &Precondition::Matches(made.etag()))
                .await,
        );
        assert!(is_referenced_config(&err, &name, &[&a, &b]), "{err:?}");
        let err = refused(
            "a delete of an agent whose config another service names",
            p.delete_agent(&name, &made.etag()).await,
        );
        assert!(is_referenced_config(&err, &name, &[&a, &b]), "{err:?}");
        assert_eq!(
            agent(&p, &name).await,
            made,
            "neither the service nor the config was changed or deleted"
        );
        for sharer in [&a, &b] {
            assert_eq!(
                agent(&p, sharer).await.config.map(|c| c.spec),
                Some(draft.config.clone()),
                "{sharer} still has its config"
            );
        }

        // A create of a name whose config a service already waits for is refused too: it would give that
        // service a config it did not get from its author.
        let pending = unique("pending");
        let waiting = unique("waiting");
        p.seed_foreign(
            Kind::AgentService,
            &waiting,
            service_naming(&waiting, &pending),
            Foreign::Unlabelled,
        )
        .await;
        let err = refused(
            "a create of an agent whose config another service names",
            p.put_agent(&sample_agent(&pending), &Precondition::DoesNotExist)
                .await,
        );
        assert!(is_referenced_config(&err, &pending, &[&waiting]), "{err:?}");
        assert_eq!(p.get_agent(&pending).await.unwrap(), None);

        // Nor does a create take over the config a half-failed create left, when another service names it.
        let orphan = unique("orphan");
        let namer = unique("namer");
        p.seed_orphan_config(&orphan, sample_agent(&orphan).config)
            .await;
        p.seed_foreign(
            Kind::AgentService,
            &namer,
            service_naming(&namer, &orphan),
            Foreign::Unlabelled,
        )
        .await;
        let err = refused(
            "a create over the config of a half-failed create that another service names",
            p.put_agent(&sample_agent(&orphan), &Precondition::DoesNotExist)
                .await,
        );
        assert!(is_referenced_config(&err, &orphan, &[&namer]), "{err:?}");
        assert_eq!(p.get_agent(&orphan).await.unwrap(), None);

        // It is the naming that stops the dashboard, not a mark on the config: once nobody else names it,
        // the agent is the dashboard's again.
        for sharer in [&a, &b] {
            p.seed_foreign(
                Kind::AgentService,
                sharer,
                service_naming(sharer, sharer),
                Foreign::Unlabelled,
            )
            .await;
        }
        let saved = p
            .put_agent(&changed, &Precondition::Matches(made.etag()))
            .await
            .expect("nobody else names the config any more");
        assert_eq!(config_of(&saved).spec, changed.config);
    }

    pub async fn shared_objects_have_the_same_life<O: ObjectsUnderTest>(p: O) {
        for kind in SharedKind::ALL {
            let name = unique("sh");
            let draft = sample_shared(kind, &name);
            let made = p
                .put_shared(kind, &draft, &Precondition::DoesNotExist)
                .await
                .unwrap();
            assert_eq!(made.kind, kind.kind());
            assert_eq!(made.name, name);
            assert_eq!(
                made.spec, draft.spec,
                "{kind:?}: the spec is what was written"
            );
            labelled_as_the_dashboards(&made);
            assert_eq!(p.get_shared(kind, &name).await.unwrap(), Some(made.clone()));
            assert!(p.list_shared(kind).await.unwrap().contains(&made));
            assert_eq!(p.get_shared(kind, &unique("none")).await.unwrap(), None);

            let err = refused(
                format!("{kind:?}: a second create of a shared object"),
                p.put_shared(kind, &draft, &Precondition::DoesNotExist)
                    .await,
            );
            assert!(
                matches!(&err, ObjectsError::AlreadyExists { kind: k, .. } if *k == kind.kind()),
                "{kind:?}: {err:?}"
            );

            let mut changed = draft.clone();
            edit(kind, &mut changed.spec, "Renamed");
            let second = p
                .put_shared(kind, &changed, &Precondition::Matches(made.etag()))
                .await
                .unwrap();
            assert_eq!(second.spec, changed.spec);
            assert_ne!(second.etag(), made.etag());
            assert!(second.generation > made.generation);

            // The first administrator is late.
            let err = refused(
                format!("{kind:?}: a replace of a shared object with a stale token"),
                p.put_shared(kind, &draft, &Precondition::Matches(made.etag()))
                    .await,
            );
            assert!(
                matches!(err, ObjectsError::PreconditionFailed),
                "{kind:?}: {err:?}"
            );
            assert_eq!(
                p.get_shared(kind, &name).await.unwrap(),
                Some(second.clone())
            );

            let err = refused(
                format!("{kind:?}: a replace of a shared object that is not there"),
                p.put_shared(
                    kind,
                    &sample_shared(kind, &unique("sh")),
                    &Precondition::Matches(second.etag()),
                )
                .await,
            );
            assert!(
                matches!(err, ObjectsError::NotFound { .. }),
                "{kind:?}: {err:?}"
            );

            let err = refused(
                format!("{kind:?}: a delete of a shared object with a stale token"),
                p.delete_shared(kind, &name, &made.etag()).await,
            );
            assert!(
                matches!(err, ObjectsError::PreconditionFailed),
                "{kind:?}: {err:?}"
            );
            assert_eq!(
                p.get_shared(kind, &name).await.unwrap(),
                Some(second.clone()),
                "{kind:?}: the stale delete changed nothing"
            );
            p.delete_shared(kind, &name, &second.etag()).await.unwrap();
            assert_eq!(p.get_shared(kind, &name).await.unwrap(), None);
            let err = refused(
                format!("{kind:?}: a delete of a shared object that is not there"),
                p.delete_shared(kind, &name, &second.etag()).await,
            );
            assert!(
                matches!(err, ObjectsError::NotFound { .. }),
                "{kind:?}: {err:?}"
            );
        }
    }

    pub async fn shared_objects_are_listed_by_name<O: ObjectsUnderTest>(p: O) {
        for kind in SharedKind::ALL {
            let prefix = unique("sl");
            let names: Vec<String> = ["z", "m", "a"]
                .iter()
                .map(|s| format!("{prefix}-{s}"))
                .collect();
            for name in &names {
                p.put_shared(
                    kind,
                    &sample_shared(kind, name),
                    &Precondition::DoesNotExist,
                )
                .await
                .unwrap();
            }
            let got: Vec<String> = p
                .list_shared(kind)
                .await
                .unwrap()
                .into_iter()
                .map(|o| o.name)
                .filter(|n| n.starts_with(&prefix))
                .collect();
            let mut sorted = names;
            sorted.sort();
            assert_eq!(got, sorted, "{kind:?}: ordered by name");
        }
    }

    pub async fn a_gitops_shared_object_is_read_and_never_written<O: ObjectsUnderTest>(p: O) {
        for kind in SharedKind::ALL {
            for how in [Foreign::Unlabelled, Foreign::ArgoTracked] {
                let name = unique("gitops");
                let draft = sample_shared(kind, &name);
                p.seed_foreign(kind.kind(), &name, draft.spec.clone(), how)
                    .await;
                let seen = p.get_shared(kind, &name).await.unwrap().unwrap();
                assert_eq!(seen.owner(), Owner::GitOps, "{kind:?} {how:?}");
                assert_eq!(seen.spec, draft.spec);
                assert!(p.list_shared(kind).await.unwrap().contains(&seen));

                let mut changed = draft.clone();
                edit(kind, &mut changed.spec, "Dashboard's edit");
                let err = refused(
                    format!("{kind:?} {how:?}: a replace of a GitOps shared object"),
                    p.put_shared(kind, &changed, &Precondition::Matches(seen.etag()))
                        .await,
                );
                assert!(
                    matches!(err, ObjectsError::NotOwned { .. }),
                    "{kind:?} {how:?}: {err:?}"
                );
                let err = refused(
                    format!("{kind:?} {how:?}: a create over a GitOps shared object"),
                    p.put_shared(kind, &changed, &Precondition::DoesNotExist)
                        .await,
                );
                assert!(
                    matches!(err, ObjectsError::AlreadyExists { .. }),
                    "{kind:?} {how:?}: {err:?}"
                );
                let err = refused(
                    format!("{kind:?} {how:?}: a delete of a GitOps shared object"),
                    p.delete_shared(kind, &name, &seen.etag()).await,
                );
                assert!(
                    matches!(err, ObjectsError::NotOwned { .. }),
                    "{kind:?} {how:?}: {err:?}"
                );
                assert_eq!(
                    p.get_shared(kind, &name).await.unwrap(),
                    Some(seen),
                    "{kind:?} {how:?}: nothing was changed"
                );
            }
        }
    }

    pub async fn a_shared_object_that_agents_name_is_not_deleted<O: ObjectsUnderTest>(p: O) {
        for kind in SharedKind::ALL {
            if !kind.agents_name_it() {
                continue;
            }
            let shared = unique("used");
            let prefix = unique("user");
            let (a, b, bystander, gitops) = (
                format!("{prefix}-a"),
                format!("{prefix}-b"),
                format!("{prefix}-c"),
                format!("{prefix}-d"),
            );
            p.put_shared(
                kind,
                &sample_shared(kind, &shared),
                &Precondition::DoesNotExist,
            )
            .await
            .unwrap();
            let using = |name: &str| sample_agent_naming(name, kind, &shared);
            for name in [&b, &a] {
                p.put_agent(&using(name), &Precondition::DoesNotExist)
                    .await
                    .unwrap();
            }
            p.put_agent(&sample_agent(&bystander), &Precondition::DoesNotExist)
                .await
                .unwrap();
            let theirs = using(&gitops);
            p.seed_foreign(
                Kind::AgentConfig,
                &gitops,
                theirs.config.clone(),
                Foreign::Unlabelled,
            )
            .await;
            p.seed_foreign(
                Kind::AgentService,
                &gitops,
                theirs.service.clone(),
                Foreign::Unlabelled,
            )
            .await;

            let before = p.get_shared(kind, &shared).await.unwrap().unwrap();
            let err = refused(
                format!("{kind:?}: a delete of a shared object that agents name"),
                p.delete_shared(kind, &shared, &before.etag()).await,
            );
            let ObjectsError::Referenced { by, kind: k, name } = &err else {
                panic!("{kind:?}: {err:?}")
            };
            assert_eq!(*k, kind.kind());
            assert_eq!(*name, shared);
            assert_eq!(
                *by,
                vec![a.clone(), b.clone(), gitops.clone()],
                "{kind:?}: the agents that use it, once each, in byte order, GitOps's included"
            );
            assert_eq!(
                p.get_shared(kind, &shared).await.unwrap(),
                Some(before.clone()),
                "{kind:?}: still there"
            );

            // An agent that stops naming it stops blocking the delete.
            for name in [&a, &b] {
                let current = agent(&p, name).await;
                p.put_agent(&sample_agent(name), &Precondition::Matches(current.etag()))
                    .await
                    .unwrap();
            }
            let err = refused(
                format!("{kind:?}: a delete of a shared object that a GitOps agent names"),
                p.delete_shared(kind, &shared, &before.etag()).await,
            );
            let ObjectsError::Referenced { by, .. } = &err else {
                panic!("{kind:?}: {err:?}")
            };
            assert_eq!(
                *by,
                vec![gitops.clone()],
                "{kind:?}: GitOps's agent still names it"
            );
        }
    }

    pub async fn a_shared_object_nobody_names_is_deleted<O: ObjectsUnderTest>(p: O) {
        for kind in SharedKind::ALL {
            if !kind.agents_name_it() {
                continue;
            }
            let shared = unique("free");
            let name = unique("ag");
            p.put_shared(
                kind,
                &sample_shared(kind, &shared),
                &Precondition::DoesNotExist,
            )
            .await
            .unwrap();
            let draft = sample_agent_naming(&name, kind, &shared);
            p.put_agent(&draft, &Precondition::DoesNotExist)
                .await
                .unwrap();
            let token = p.get_shared(kind, &shared).await.unwrap().unwrap().etag();
            assert!(matches!(
                p.delete_shared(kind, &shared, &token).await,
                Err(ObjectsError::Referenced { .. })
            ));
            delete_agent_now(&p, &name).await;
            delete_shared_now(&p, kind, &shared).await;
            assert_eq!(p.get_shared(kind, &shared).await.unwrap(), None);
        }
    }

    pub async fn a_write_does_not_check_what_the_agent_names<O: ObjectsUnderTest>(p: O) {
        // The operator blocks an agent whose referent is missing, naming it; the API validates before it
        // writes. The store only stores.
        let name = unique("ag");
        let draft = sample_agent_using(
            &name,
            Some(&unique("no-such-model")),
            &[&unique("no-such-tool")],
        );
        p.put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .unwrap();
    }

    pub async fn the_status_is_the_operators_and_is_read_back<O: ObjectsUnderTest>(p: O) {
        let name = unique("ag");
        let draft = sample_agent(&name);
        p.put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .unwrap();
        let status = json!({ "state": "Ready", "observedGeneration": 1 });
        p.set_status(Kind::AgentService, &name, status.clone())
            .await;
        let seen = agent(&p, &name).await;
        assert_eq!(seen.service.status, Some(status.clone()));
        assert_eq!(seen.service.spec, draft.service, "a status is not a spec");
        // A save by the dashboard leaves what the operator wrote.
        let saved = p
            .put_agent(
                &retitled(&draft, "Saved after the status"),
                &Precondition::Matches(seen.etag()),
            )
            .await
            .unwrap();
        assert_eq!(
            saved.service.status,
            Some(status),
            "the dashboard never writes the status"
        );
    }

    pub async fn the_status_of_a_shared_object_is_read_back<O: ObjectsUnderTest>(p: O) {
        // K2: the operator writes a status on a model and on a tool server (who uses it, whether it is valid); the dashboard
        // reads it with the object and never writes it.
        for (shared, kind) in SharedKind::ALL.map(|k| (k, k.kind())) {
            let name = unique("sh");
            let draft = sample_shared(shared, &name);
            let made = p
                .put_shared(shared, &draft, &Precondition::DoesNotExist)
                .await
                .unwrap();
            assert_eq!(
                made.status, None,
                "{shared:?}: no status before the operator"
            );
            let mut status = json!({
                "observedGeneration": 1,
                "conditions": [{ "type": "Accepted", "status": "True", "reason": "Valid", "message": "ok",
                                 "lastTransitionTime": "2026-11-14T00:00:00Z" }]
            });
            // A route has no `usedBy`: no agent names it, and its status schema does not declare one.
            if shared.agents_name_it() {
                status["usedBy"] = json!(["alpha", "beta"]);
            }
            p.set_status(kind, &name, status.clone()).await;
            let seen = p.get_shared(shared, &name).await.unwrap().unwrap();
            assert_eq!(seen.status, Some(status.clone()), "{shared:?}");
            assert_eq!(seen.spec, made.spec, "{shared:?}: a status is not a spec");
            assert!(
                p.list_shared(shared)
                    .await
                    .unwrap()
                    .iter()
                    .any(|o| o.name == name && o.status == Some(status.clone())),
                "{shared:?}: the list carries it too"
            );
        }
    }

    pub async fn a_status_write_does_not_invalidate_the_token_of_a_shared_object<
        O: ObjectsUnderTest,
    >(
        p: O,
    ) {
        // K2: the operator writes a status after every create and every change of the spec. The token the dashboard
        // read must survive that, and must not survive a change of the spec or an object made again.
        for (shared, kind) in SharedKind::ALL.map(|k| (k, k.kind())) {
            let name = unique("sh");
            let draft = sample_shared(shared, &name);
            let made = p
                .put_shared(shared, &draft, &Precondition::DoesNotExist)
                .await
                .unwrap();
            p.set_status(kind, &name, status_with_users(shared, 1, &["a"]))
                .await;
            let seen = p.get_shared(shared, &name).await.unwrap().unwrap();
            assert_ne!(
                seen.version, made.version,
                "{shared:?}: the status moved the version"
            );
            assert_eq!(
                seen.etag(),
                made.etag(),
                "{shared:?}: the status moved the token"
            );

            // A replace with the token read before the status is accepted ...
            let mut changed = draft.clone();
            edit(shared, &mut changed.spec, "After the status");
            let second = p
                .put_shared(shared, &changed, &Precondition::Matches(made.etag()))
                .await
                .unwrap_or_else(|e| {
                    panic!("{shared:?}: a status write made the token stale: {e:?}")
                });
            // ... and the operator's answer to the change does not make the new token stale either.
            p.set_status(kind, &name, status_with_users(shared, 2, &[]))
                .await;

            // A change of the spec by someone else still does.
            let late = p
                .put_shared(shared, &draft, &Precondition::Matches(made.etag()))
                .await;
            let err = refused(
                format!("{shared:?}: a replace with the token before a spec change"),
                late,
            );
            assert!(
                matches!(err, ObjectsError::PreconditionFailed),
                "{shared:?}: {err:?}"
            );
            let mut other = draft.clone();
            edit(shared, &mut other.spec, "Someone else's");
            let third = p
                .put_shared(shared, &other, &Precondition::Matches(second.etag()))
                .await
                .unwrap();
            p.set_status(kind, &name, json!({ "observedGeneration": 3 }))
                .await;
            let err = refused(
                format!("{shared:?}: a delete with the token before a spec change"),
                p.delete_shared(shared, &name, &second.etag()).await,
            );
            assert!(
                matches!(err, ObjectsError::PreconditionFailed),
                "{shared:?}: {err:?}"
            );

            // A delete with the token read before a status write is accepted.
            p.delete_shared(shared, &name, &third.etag())
                .await
                .unwrap_or_else(|e| {
                    panic!("{shared:?}: a status write made the delete's token stale: {e:?}")
                });

            // The same name made again is another object: the old token is not its token.
            let again = p
                .put_shared(shared, &draft, &Precondition::DoesNotExist)
                .await
                .unwrap();
            assert_ne!(
                again.etag(),
                made.etag(),
                "{shared:?}: a new object has the token of the old"
            );
            let err = refused(
                format!("{shared:?}: a replace with the token of an object that was deleted"),
                p.put_shared(shared, &changed, &Precondition::Matches(made.etag()))
                    .await,
            );
            assert!(
                matches!(err, ObjectsError::PreconditionFailed),
                "{shared:?}: {err:?}"
            );
        }
    }

    pub async fn offered_secrets_are_references_and_never_values<O: ObjectsUnderTest>(p: O) {
        let (s1, s2, s3, s4) = (unique("sec"), unique("sec"), unique("sec"), unique("sec"));
        for (secret, key, external) in [
            (&s2, "TOKEN", "es-two"),
            (&s1, "B_KEY", "es-one"),
            (&s1, "A_KEY", "es-one"),
        ] {
            p.offer(secret, key, external).await;
            p.plant_secret_value(secret, key, SECRET_VALUE).await;
        }
        // An ExternalSecret that fetches with `dataFrom`: its keys are not known, and the Secret is offered whole.
        p.offer_any_key(&s4, "es-four").await;
        p.plant_secret_value(&s4, "WHATEVER_IT_HOLDS", SECRET_VALUE)
            .await;
        // The Secret of the first has a `dataFrom` besides its listed keys.
        p.offer_any_key(&s1, "es-one").await;
        // It exists, and it is not offered.
        p.decline(&s3, "HIDDEN", "es-three").await;
        p.plant_secret_value(&s3, "HIDDEN", SECRET_VALUE).await;

        let mine: Vec<OfferedSecret> = p
            .offered_secrets()
            .await
            .unwrap()
            .into_iter()
            .filter(|o| [&s1, &s2, &s3, &s4].contains(&&o.secret))
            .collect();
        let named = |secret: &str, key: Option<&str>, external: &str| OfferedSecret {
            secret: secret.to_owned(),
            key: key.map(str::to_owned),
            external_secret: external.to_owned(),
        };
        let mut expected = vec![
            named(&s1, None, "es-one"),
            named(&s1, Some("A_KEY"), "es-one"),
            named(&s1, Some("B_KEY"), "es-one"),
            named(&s2, Some("TOKEN"), "es-two"),
            named(&s4, None, "es-four"),
        ];
        expected.sort_by(|a, b| a.secret.cmp(&b.secret).then(a.key.cmp(&b.key)));
        assert_eq!(
            mine, expected,
            "the offered keys, ordered, a Secret made with dataFrom before its listed keys, and not the one without the label"
        );

        let text = serde_json::to_string(&mine).unwrap();
        assert!(
            !text.contains(SECRET_VALUE),
            "a value is in the answer: {text}"
        );
        for item in serde_json::to_value(&mine).unwrap().as_array().unwrap() {
            let keys: BTreeSet<&str> = item
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            assert_eq!(
                keys,
                BTreeSet::from(["secret", "key", "externalSecret"]),
                "an offer has a name, a key (null for dataFrom) and the ExternalSecret, and no more"
            );
        }
    }

    pub async fn no_read_carries_a_secret_value<O: ObjectsUnderTest>(p: O) {
        // The agent names Secrets; those Secrets hold a value; no read resolves the reference.
        let name = unique("ag");
        let draft = sample_agent(&name);
        for (secret, key) in [
            (super::secret("models"), "MODEL_API_KEY"),
            (super::secret("a2a"), "A2A_BEARER_TOKENS"),
        ] {
            p.plant_secret_value(&secret, key, SECRET_VALUE).await;
            // The keys the agent names are offered, so that an offer is among the answers a value could reach.
            p.offer(&secret, key, "es-sample").await;
        }
        let shared = unique("sh");
        let model = sample_shared(SharedKind::Model, &shared);
        p.plant_secret_value(&super::secret("models"), "GATEWAY_API_KEY", SECRET_VALUE)
            .await;

        let made = p
            .put_agent(&draft, &Precondition::DoesNotExist)
            .await
            .unwrap();
        let model = p
            .put_shared(SharedKind::Model, &model, &Precondition::DoesNotExist)
            .await
            .unwrap();
        let offered = p.offered_secrets().await.unwrap();
        assert!(
            offered.iter().any(|o| o.secret == super::secret("models")),
            "the case offers a key, so that there is an offer to read: {offered:?}"
        );
        let everything = serde_json::to_string(&(
            made,
            model,
            p.get_agent(&name).await.unwrap(),
            p.list_agents().await.unwrap(),
            p.list_shared(SharedKind::Model).await.unwrap(),
            offered,
        ))
        .unwrap();
        assert!(
            !everything.contains(SECRET_VALUE),
            "a secret value reached an answer of the store"
        );
        // And the reference is still a reference.
        assert!(everything.contains(&super::secret("models")));
    }

    pub async fn the_events_of_an_agent_are_its_own_and_newest_first<O: ObjectsUnderTest>(p: O) {
        let (a, b) = (unique("ev"), unique("ev"));
        for name in [&a, &b] {
            p.put_agent(&sample_agent(name), &Precondition::DoesNotExist)
                .await
                .unwrap();
        }
        p.seed_event(&a, &event_seed("AgentService", &a, 10)).await;
        p.seed_event(&a, &event_seed("AgentConfig", &a, 30)).await;
        p.seed_event(&a, &event_seed("Deployment", &a, 20)).await;
        p.seed_event(&b, &event_seed("AgentService", &b, 40)).await;
        let got = p.agent_events(&a).await.unwrap().events;
        let seen: Vec<(&str, &str)> = got
            .iter()
            .map(|e| (e.object.kind.as_str(), e.last_seen.as_str()))
            .collect();
        assert_eq!(
            seen,
            vec![
                ("AgentConfig", "2026-11-14T10:00:30Z"),
                ("Deployment", "2026-11-14T10:00:20Z"),
                ("AgentService", "2026-11-14T10:00:10Z"),
            ],
            "the events of the agent, newest first"
        );
        assert!(
            got.iter().all(|e| e.object.name == a),
            "an event about another agent's object is in the events of this one"
        );
        assert_eq!(got[0].event_type, crate::EventType::Warning);
        assert_eq!(got[0].reason, "Reason30");
        assert_eq!(got[0].count, 2);
        assert_eq!(got[0].first_seen, "2026-11-14T10:00:00Z");
        let other = p.agent_events(&b).await.unwrap().events;
        assert_eq!(other.len(), 1, "the other agent's events are its own");
        assert_eq!(other[0].object.name, b);
    }

    pub async fn the_events_of_an_agent_are_bounded_to_the_newest<O: ObjectsUnderTest>(p: O) {
        let name = unique("ev");
        p.put_agent(&sample_agent(&name), &Precondition::DoesNotExist)
            .await
            .unwrap();
        let total = u32::try_from(crate::MAX_EVENTS).unwrap() + 5;
        for n in 0..total {
            p.seed_event(&name, &event_seed("Deployment", &name, n))
                .await;
        }
        let got = p.agent_events(&name).await.unwrap().events;
        assert_eq!(got.len(), crate::MAX_EVENTS, "at most MAX_EVENTS");
        assert_eq!(
            got[0].reason,
            format!("Reason{}", total - 1),
            "the newest first"
        );
        assert_eq!(
            got[got.len() - 1].reason,
            "Reason5",
            "the bound drops the oldest"
        );
    }

    pub async fn an_event_of_an_object_made_again_is_not_the_agents<O: ObjectsUnderTest>(p: O) {
        let name = unique("ev");
        let made = p
            .put_agent(&sample_agent(&name), &Precondition::DoesNotExist)
            .await
            .unwrap();
        let mut now = event_seed("AgentService", &name, 10);
        now.object_uid = Some(made.service.uid.clone());
        let mut old = event_seed("AgentService", &name, 20);
        old.object_uid = Some("uid-of-an-agent-that-was-deleted".to_owned());
        let mut config = event_seed("AgentConfig", &name, 30);
        config.object_uid = Some(made.config.as_ref().unwrap().uid.clone());
        let mut config_old = event_seed("AgentConfig", &name, 40);
        config_old.object_uid = Some("old-config".to_owned());
        for seed in [
            &now,
            &old,
            &config,
            &config_old,
            &event_seed("Deployment", &name, 5),
        ] {
            p.seed_event(&name, seed).await;
        }
        let got = p.agent_events(&name).await.unwrap();
        assert!(!got.incomplete, "nothing was cut");
        let seen: Vec<(&str, crate::Attribution)> = got
            .events
            .iter()
            .map(|e| (e.object.kind.as_str(), e.by))
            .collect();
        assert_eq!(
            seen,
            vec![
                ("AgentConfig", crate::Attribution::Uid),
                ("AgentService", crate::Attribution::Uid),
                ("Deployment", crate::Attribution::Name),
            ],
            "an event that names the uid of an object made again is not this agent's"
        );
    }

    pub async fn an_event_message_is_cleaned_and_cut<O: ObjectsUnderTest>(p: O) {
        let name = unique("ev");
        p.put_agent(&sample_agent(&name), &Precondition::DoesNotExist)
            .await
            .unwrap();
        let mut seed = event_seed("Deployment", &name, 1);
        seed.message = format!("first\nsecond\t\u{1b}[31mred\u{0}{}", "x".repeat(3000));
        p.seed_event(&name, &seed).await;
        let got = p.agent_events(&name).await.unwrap().events;
        assert_eq!(got.len(), 1);
        let message = &got[0].message;
        assert!(
            message.chars().all(|c| !c.is_control()),
            "a control character reaches the answer: {message:?}"
        );
        assert!(
            message.chars().count() <= crate::MAX_MESSAGE_CHARS,
            "a message is cut to MAX_MESSAGE_CHARS"
        );
        assert!(message.starts_with("first second"), "{message:?}");
    }

    pub async fn an_agent_without_events_has_none_and_one_that_is_not_there_is_not_found<
        O: ObjectsUnderTest,
    >(
        p: O,
    ) {
        let name = unique("ev");
        p.put_agent(&sample_agent(&name), &Precondition::DoesNotExist)
            .await
            .unwrap();
        assert!(p.agent_events(&name).await.unwrap().events.is_empty());
        let missing = unique("no-such-agent");
        let error = refused(
            "the events of an agent that is not there",
            p.agent_events(&missing).await,
        );
        assert!(
            matches!(&error, ObjectsError::NotFound { kind: Kind::AgentService, name: n } if *n == missing),
            "{error:?}"
        );
    }

    pub async fn the_revisions_of_a_service_are_its_own_and_newest_first<O: ObjectsUnderTest>(
        p: O,
    ) {
        let (chat, other, bare) = (unique("rv"), unique("rw"), unique("rb"));
        for name in [&chat, &other, &bare] {
            p.put_agent(&sample_agent(name), &Precondition::DoesNotExist)
                .await
                .unwrap();
        }
        // The operator makes them, once each, and a person never does: they are not the dashboard's.
        for (service, number) in [(&chat, 2), (&chat, 10), (&chat, 1), (&other, 1)] {
            p.seed_foreign(
                Kind::AgentRevision,
                &format!("{service}-r{number}"),
                sample_revision(service, number),
                Foreign::Unlabelled,
            )
            .await;
        }
        let names =
            |list: Vec<Stored>| -> Vec<String> { list.into_iter().map(|o| o.name).collect() };
        let listed = p.list_revisions(&chat).await.unwrap();
        assert!(listed.iter().all(|o| o.kind == Kind::AgentRevision));
        assert_eq!(
            names(listed),
            [
                format!("{chat}-r10"),
                format!("{chat}-r2"),
                format!("{chat}-r1")
            ],
            "newest first, by number and not by text, and none of another service's"
        );
        assert_eq!(
            names(p.list_revisions(&other).await.unwrap()),
            [format!("{other}-r1")]
        );
        assert!(
            p.list_revisions(&bare).await.unwrap().is_empty(),
            "a service with no revision has none"
        );
    }

    pub async fn a_revision_is_read_by_name_through_its_own_service_only<O: ObjectsUnderTest>(
        p: O,
    ) {
        let (chat, other) = (unique("rv"), unique("rw"));
        for name in [&chat, &other] {
            p.put_agent(&sample_agent(name), &Precondition::DoesNotExist)
                .await
                .unwrap();
        }
        let revision = format!("{chat}-r1");
        p.seed_foreign(
            Kind::AgentRevision,
            &revision,
            sample_revision(&chat, 1),
            Foreign::Unlabelled,
        )
        .await;
        let condition = json!({
            "type": "Reproducible", "status": "True", "reason": "Reproduced",
            "message": "a rebuild gives the same pods", "lastTransitionTime": "2026-12-20T10:00:00Z",
        });
        p.set_status(
            Kind::AgentRevision,
            &revision,
            json!({ "conditions": [condition] }),
        )
        .await;

        let read = p.get_revision(&chat, &revision).await.unwrap().unwrap();
        assert_eq!(read.kind, Kind::AgentRevision);
        assert_eq!(read.name, revision);
        assert_eq!(read.spec, sample_revision(&chat, 1));
        assert_eq!(
            read.status
                .as_ref()
                .and_then(|s| s.pointer("/conditions/0/type")),
            Some(&json!("Reproducible")),
            "the status the operator wrote is read back"
        );
        assert_eq!(
            p.get_revision(&chat, &revision)
                .await
                .unwrap()
                .unwrap()
                .etag(),
            read.etag()
        );
        for (service, name) in [
            (&other, revision.as_str()),
            (&chat, "no-such-revision"),
            (&chat, &format!("{chat}-r9")),
        ] {
            assert!(
                p.get_revision(service, name).await.unwrap().is_none(),
                "{service} {name}: a revision that is not there, or is another service's, is none"
            );
        }
        let missing = unique("no-such-agent");
        let error = refused(
            "the revisions of a service that is not there",
            p.list_revisions(&missing).await,
        );
        assert!(
            matches!(&error, ObjectsError::NotFound { kind: Kind::AgentService, name: n } if *n == missing),
            "{error:?}"
        );
    }

    pub async fn an_unreachable_store_is_unavailable<O: ObjectsUnderTest>(p: O) {
        let Some(off) = p.unreachable().await else {
            skipped("this object store cannot be made unreachable");
            return;
        };
        let name = unique("ag");
        let draft = sample_agent(&name);
        let is_unavailable = |e: &ObjectsError| {
            matches!(e, ObjectsError::Unavailable(_)) && e.class() == ErrorClass::Transient
        };
        assert!(is_unavailable(&off.list_agents().await.unwrap_err()));
        assert!(is_unavailable(&off.get_agent(&name).await.unwrap_err()));
        assert!(is_unavailable(
            &off.put_agent(&draft, &Precondition::DoesNotExist)
                .await
                .unwrap_err()
        ));
        assert!(is_unavailable(
            &off.delete_agent(&name, &ETag::new("1")).await.unwrap_err()
        ));
        assert!(is_unavailable(
            &off.list_shared(SharedKind::Model).await.unwrap_err()
        ));
        assert!(is_unavailable(
            &off.get_shared(SharedKind::ToolServer, &name)
                .await
                .unwrap_err()
        ));
        assert!(is_unavailable(
            &off.put_shared(
                SharedKind::Model,
                &sample_shared(SharedKind::Model, &name),
                &Precondition::DoesNotExist
            )
            .await
            .unwrap_err()
        ));
        assert!(is_unavailable(
            &off.delete_shared(SharedKind::Model, &name, &ETag::new("1"))
                .await
                .unwrap_err()
        ));
        assert!(is_unavailable(&off.offered_secrets().await.unwrap_err()));
        assert!(is_unavailable(&off.agent_events(&name).await.unwrap_err()));
        assert!(is_unavailable(
            &off.list_revisions(&name).await.unwrap_err()
        ));
        assert!(is_unavailable(
            &off.get_revision(&name, &format!("{name}-r1"))
                .await
                .unwrap_err()
        ));
    }
}

/// Hand the names of **every case of the objects suite** to a macro: `agent_objects_cases!(my_macro!(arguments))` expands
/// to `my_macro!(arguments; case, case, ...)`. The list is here once, so that what runs the whole suite in another
/// way than [`agent_objects_conformance!`] (the rights a backend needs are derived from every request of every case)
/// cannot run fewer cases than it.
#[macro_export]
macro_rules! agent_objects_cases {
    ($callback:path { $($args:tt)* }) => {
        $callback!($($args)*;
            an_agent_is_created_and_read_back,
            a_second_create_is_refused_and_changes_nothing,
            a_replace_with_the_current_token_changes_the_agent,
            a_stale_token_is_refused_and_nothing_changes,
            a_refused_write_changes_neither_object,
            a_change_of_either_object_makes_the_token_stale,
            a_token_is_for_the_object_it_was_read_from,
            a_replace_of_an_agent_that_is_not_there_is_not_found,
            a_body_that_is_not_acceptable_is_invalid_with_fields,
            an_agent_is_deleted_with_its_config,
            a_delete_holds_the_token_it_is_given,
            a_terminating_agent_is_listed_as_deleting,
            a_deleting_agent_refuses_a_write,
            a_delete_leaves_the_config_while_the_operator_finalizes,
            an_orphan_config_is_deleted_by_a_delete_of_its_name,
            a_config_that_is_not_an_orphan_is_never_deleted_as_one,
            a_gitops_agent_is_read_and_never_written,
            a_gitops_config_blocks_the_create_of_its_name,
            a_pair_with_one_gitops_object_is_gitops,
            a_create_after_a_half_failed_create_takes_the_config_over,
            agents_are_listed_by_name_and_are_independent,
            an_agent_whose_config_is_missing_is_listed_and_read,
            an_agent_whose_config_another_service_names_is_left_alone,
            shared_objects_have_the_same_life,
            shared_objects_are_listed_by_name,
            a_gitops_shared_object_is_read_and_never_written,
            a_shared_object_that_agents_name_is_not_deleted,
            a_shared_object_nobody_names_is_deleted,
            a_write_does_not_check_what_the_agent_names,
            the_status_is_the_operators_and_is_read_back,
            the_status_of_a_shared_object_is_read_back,
            a_status_write_does_not_invalidate_the_token_of_a_shared_object,
            offered_secrets_are_references_and_never_values,
            no_read_carries_a_secret_value,
            the_events_of_an_agent_are_its_own_and_newest_first,
            the_events_of_an_agent_are_bounded_to_the_newest,
            an_event_of_an_object_made_again_is_not_the_agents,
            an_event_message_is_cleaned_and_cut,
            an_agent_without_events_has_none_and_one_that_is_not_there_is_not_found,
            the_revisions_of_a_service_are_its_own_and_newest_first,
            a_revision_is_read_by_name_through_its_own_service_only,
            an_unreachable_store_is_unavailable,
        );
    };
}

/// Generate one `#[tokio::test]` per case of the objects suite. `$make` is a path to an
/// `async fn() -> Option<O>` where `O: ObjectsUnderTest`; `None` skips the suite, unless
/// `AAP_TEST_REQUIRE_BACKEND=1`, which fails it instead.
#[macro_export]
macro_rules! agent_objects_conformance {
    ($make:path) => {
        $crate::agent_objects_cases!($crate::agent_objects_conformance { @cases $make });
    };
    (@cases $make:path; $($case:ident),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $case() {
                let Some(objects) = $make().await else {
                    $crate::testkit::skipped(&format!("{}: agent objects not configured", stringify!($case)));
                    return;
                };
                $crate::testkit::objects::cases::$case(objects).await;
            }
        )*
    };
}
