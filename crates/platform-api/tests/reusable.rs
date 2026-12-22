//! `/v1/environments`, `/v1/security-profiles`, `/v1/tool-universes` and `/v1/policies`: the objects many agents name (AD-023,
//! AD-089, AD-091), served as `/v1/models` and `/v1/tool-servers` are.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use aap_api::permission::{
    AGENTS_OWN, AGENTS_READ, AGENTS_READ_OWNER, ENVIRONMENTS_WRITE, MODELS_WRITE, POLICIES_WRITE,
    SECURITYPROFILES_WRITE, TOOLUNIVERSES_WRITE,
};
use aap_ports::testkit::Foreign;
use aap_ports::{AgentObjects, Kind};
use common::*;
use serde_json::{Value, json};

/// (collection, write permission, body, a body that must be refused and the field it is refused on).
fn kinds() -> Vec<(&'static str, &'static str, Value, Value, &'static str)> {
    let mut bad_env = environment_body("shared");
    bad_env["terminationGracePeriodSeconds"] = json!(-1);
    let mut bad_profile = security_profile_body("shared");
    bad_profile["privileged"] = json!(true);
    let mut bad_universe = tool_universe_body("shared");
    bad_universe["extends"] = json!(["missing"]);
    let mut bad_policy = policy_body("shared");
    bad_policy["audience"] = json!(["*", "agent.use:chat"]);
    vec![
        (
            "environments",
            ENVIRONMENTS_WRITE,
            environment_body("shared"),
            bad_env,
            "terminationGracePeriodSeconds",
        ),
        (
            "security-profiles",
            SECURITYPROFILES_WRITE,
            security_profile_body("shared"),
            bad_profile,
            "privileged",
        ),
        (
            "tool-universes",
            TOOLUNIVERSES_WRITE,
            tool_universe_body("shared"),
            bad_universe,
            "extends[0]",
        ),
        (
            "policies",
            POLICIES_WRITE,
            policy_body("shared"),
            bad_policy,
            "audience",
        ),
    ]
}

#[tokio::test]
async fn each_kind_is_created_read_listed_replaced_and_deleted_by_its_own_permission() {
    for (collection, write, body, _, _) in kinds() {
        let api = Api::new();
        let writer = api.token("w", &[write]);
        let reader = api.token("r", &[AGENTS_READ]);
        let path = format!("/v1/{collection}/shared");

        let created = api
            .put(&path)
            .token(&writer)
            .create()
            .json(&body)
            .send()
            .await;
        assert_eq!(created.code(), 201, "{collection}: {}", created.text());
        assert_eq!(created.header("location"), Some(path.as_str()));
        let detail = created.json();
        assert_eq!(detail["name"], "shared");
        assert_eq!(detail["managedBy"], "dashboard");
        assert_eq!(detail["usedBy"], json!([]));
        assert_eq!(detail["representation"]["form"]["name"], "shared");

        // A reader reads, and cannot write; a writer of another kind cannot write either.
        let got = api.get(&path).token(&reader).send().await;
        assert_eq!(got.code(), 200, "{collection}");
        assert_eq!(got.etag(), created.etag());
        let list = api
            .get(&format!("/v1/{collection}"))
            .token(&reader)
            .send()
            .await;
        assert_eq!(list.code(), 200);
        let members = list.json();
        assert_eq!(members.as_object().unwrap().len(), 1, "{collection}");
        assert_eq!(
            members
                .as_object()
                .unwrap()
                .values()
                .next()
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let denied = api
            .put(&path)
            .token(&reader)
            .replace(&created.etag())
            .json(&body)
            .send()
            .await;
        assert_eq!(denied.code(), 403, "{collection}");
        assert_eq!(denied.json()["permission"], write);
        let other = api.token("m", &[MODELS_WRITE]);
        let denied = api
            .delete(&path)
            .token(&other)
            .replace(&created.etag())
            .send()
            .await;
        assert_eq!(denied.code(), 403, "{collection}");

        // The same body again is a replace, with the token.
        let replaced = api
            .put(&path)
            .token(&writer)
            .replace(&created.etag())
            .json(&body)
            .send()
            .await;
        assert_eq!(replaced.code(), 200, "{collection}: {}", replaced.text());
        let stale = api
            .put(&path)
            .token(&writer)
            .replace("\"stale\"")
            .json(&body)
            .send()
            .await;
        assert_eq!(stale.code(), 412, "{collection}");
        let twice = api
            .put(&path)
            .token(&writer)
            .create()
            .json(&body)
            .send()
            .await;
        assert_eq!(twice.code(), 409, "{collection}");

        let gone = api
            .delete(&path)
            .token(&writer)
            .replace(&replaced.etag())
            .send()
            .await;
        assert_eq!(gone.code(), 204, "{collection}");
        assert_eq!(api.get(&path).token(&reader).send().await.code(), 404);
    }
}

#[tokio::test]
async fn a_form_the_object_would_refuse_is_a_422_on_its_field() {
    for (collection, write, _, bad, field) in kinds() {
        let api = Api::new();
        let writer = api.token("w", &[write]);
        let r = api
            .put(&format!("/v1/{collection}/shared"))
            .token(&writer)
            .create()
            .json(&bad)
            .send()
            .await;
        assert_eq!(r.code(), 422, "{collection}: {}", r.text());
        let fields: Vec<String> = r.json()["errors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["field"].as_str().unwrap().to_owned())
            .collect();
        assert!(
            fields.iter().any(|f| f == field),
            "{collection}: {fields:?}"
        );
    }
}

#[tokio::test]
async fn a_name_that_is_not_the_path_s_is_refused_and_a_secret_is_never_asked_for() {
    let api = Api::new();
    // No write here holds `platform:secrets.pick`: these forms hold no secret.
    let writer = api.token("w", &[ENVIRONMENTS_WRITE]);
    let r = api
        .put("/v1/environments/other")
        .token(&writer)
        .create()
        .json(&environment_body("shared"))
        .send()
        .await;
    assert_eq!(r.code(), 422, "{}", r.text());
    assert_eq!(r.json()["errors"][0]["field"], "name");
}

#[tokio::test]
async fn an_agent_that_names_an_object_makes_it_used_and_not_deletable() {
    let api = Api::new();
    let admin = api.admin();
    for (collection, _, body, _, _) in kinds() {
        let r = api
            .put(&format!("/v1/{collection}/shared"))
            .token(&admin)
            .create()
            .json(&body)
            .send()
            .await;
        assert_eq!(r.code(), 201, "{collection}: {}", r.text());
    }
    // A GitOps agent: its config names the environment, the profile and the universe; its service names the policy.
    api.objects.seed_foreign(
        Kind::AgentConfig,
        "namer",
        json!({
            "environmentRef": { "name": "shared" },
            "securityRef": { "name": "shared" },
            "toolUniverseRef": { "name": "shared" },
        }),
        Foreign::Unlabelled,
    );
    api.objects.seed_foreign(
        Kind::AgentService,
        "namer",
        json!({ "configRef": { "name": "namer" }, "authorization": { "policyRef": { "name": "shared" } } }),
        Foreign::Unlabelled,
    );
    for (collection, _, _, _, _) in kinds() {
        let path = format!("/v1/{collection}/shared");
        let got = api.get(&path).token(&admin).send().await;
        assert_eq!(got.json()["usedBy"], json!(["namer"]), "{collection}");
        assert_eq!(got.json()["usedByCount"], 1);
        let refused = api
            .delete(&path)
            .token(&admin)
            .replace(&got.etag())
            .send()
            .await;
        assert_eq!(refused.code(), 409, "{collection}: {}", refused.text());
        assert_eq!(refused.json()["agents"], json!(["namer"]), "{collection}");
        // A caller who may write the kind and not read agents is told how many, and no name.
    }
}

#[tokio::test]
async fn the_two_writes_that_grant_or_loosen_are_in_no_token_that_holds_the_others() {
    // `permission::ALL` holds every write; a token with every permission but one of these two is refused on its routes.
    for (collection, write, body, _, _) in kinds()
        .into_iter()
        .filter(|k| k.1 == SECURITYPROFILES_WRITE || k.1 == POLICIES_WRITE)
    {
        let api = Api::new();
        let held: Vec<&str> = aap_api::permission::ALL
            .iter()
            .copied()
            .filter(|p| *p != write)
            .collect();
        let token = api.token("all-but", &held);
        let r = api
            .put(&format!("/v1/{collection}/shared"))
            .token(&token)
            .create()
            .json(&body)
            .send()
            .await;
        assert_eq!(r.code(), 403, "{collection}");
    }
}

#[tokio::test]
async fn a_universe_that_would_loop_or_leave_a_child_invalid_is_refused() {
    let api = Api::new();
    let writer = api.token("w", &[TOOLUNIVERSES_WRITE]);
    let put = |name: &str, extends: &[&str]| {
        let mut body = tool_universe_body(name);
        body["extends"] = json!(extends);
        body
    };
    let base = api
        .put("/v1/tool-universes/base")
        .token(&writer)
        .create()
        .json(&put("base", &[]))
        .send()
        .await;
    assert_eq!(base.code(), 201, "{}", base.text());
    let child = api
        .put("/v1/tool-universes/child")
        .token(&writer)
        .create()
        .json(&put("child", &["base"]))
        .send()
        .await;
    assert_eq!(child.code(), 201, "{}", child.text());
    // base extends child: a loop.
    let looped = api
        .put("/v1/tool-universes/base")
        .token(&writer)
        .replace(&base.etag())
        .json(&put("base", &["child"]))
        .send()
        .await;
    assert_eq!(looped.code(), 422, "{}", looped.text());
    assert_eq!(looped.json()["errors"][0]["field"], "extends");
    // A server with a URL and a provider, and an include without a provider.
    let mut odd = put("odd", &[]);
    odd["mcpServers"] = json!({ "a": { "url": "https://x.example/mcp", "include": ["t"] } });
    let r = api
        .put("/v1/tool-universes/odd")
        .token(&writer)
        .create()
        .json(&odd)
        .send()
        .await;
    assert_eq!(r.code(), 422);
    assert_eq!(r.json()["errors"][0]["field"], "mcpServers[a].include");
}

#[tokio::test]
async fn a_universe_another_one_extends_is_not_deleted_until_the_child_is() {
    let api = Api::new();
    let writer = api.token("w", &[TOOLUNIVERSES_WRITE, AGENTS_READ]);
    let mut child = tool_universe_body("child");
    child["extends"] = json!(["parent"]);
    let parent = api
        .put("/v1/tool-universes/parent")
        .token(&writer)
        .create()
        .json(&tool_universe_body("parent"))
        .send()
        .await;
    assert_eq!(parent.code(), 201, "{}", parent.text());
    let child = api
        .put("/v1/tool-universes/child")
        .token(&writer)
        .create()
        .json(&child)
        .send()
        .await;
    assert_eq!(child.code(), 201, "{}", child.text());
    let refused = api
        .delete("/v1/tool-universes/parent")
        .token(&writer)
        .replace(&parent.etag())
        .send()
        .await;
    assert_eq!(refused.code(), 409, "{}", refused.text());
    assert_eq!(refused.json()["agents"], json!(["child"]));
    let gone = api
        .delete("/v1/tool-universes/child")
        .token(&writer)
        .replace(&child.etag())
        .send()
        .await;
    assert_eq!(gone.code(), 204);
    let gone = api
        .delete("/v1/tool-universes/parent")
        .token(&writer)
        .replace(&parent.etag())
        .send()
        .await;
    assert_eq!(gone.code(), 204, "{}", gone.text());
}

async fn make_agent(api: &Api, token: &str, body: &Value) -> Reply {
    let name = body["name"].as_str().unwrap().to_owned();
    api.put(&format!("/v1/agents/{name}"))
        .token(token)
        .create()
        .json(body)
        .send()
        .await
}

/// A change of a reusable object that an agent could not survive is refused as one of a model or a tool server is: `409`,
/// `breaks-agents`, with the agents it breaks and not the ones that do not name the object.
#[tokio::test]
async fn a_change_to_a_reusable_object_that_breaks_an_agent_is_refused_with_the_agent() {
    let (api, token) = Api::seeded().await;
    assert_eq!(
        make_agent(&api, &token, &folder_body("chat")).await.code(),
        201
    );
    assert_eq!(
        make_agent(&api, &token, &folder_body("other")).await.code(),
        201
    );
    // The profile starts by asking nothing of the image.
    let mut loose = security_profile_body("tight");
    loose["images"] = json!({ "requireDigest": false });
    let created = api
        .put("/v1/security-profiles/tight")
        .token(&token)
        .create()
        .json(&loose)
        .send()
        .await;
    assert_eq!(created.code(), 201, "{}", created.text());
    // A GitOps agent that names it: a copy of `chat`, whose config says `securityRef` and no inline security.
    let source = api.objects.get_agent("chat").await.unwrap().unwrap();
    let mut config = source.config.unwrap().spec;
    config.as_object_mut().unwrap().remove("security");
    config["securityRef"] = json!({ "name": "tight" });
    let mut service = source.service.spec.clone();
    service["configRef"] = json!({ "name": "chat-git" });
    api.objects
        .seed_foreign(Kind::AgentConfig, "chat-git", config, Foreign::ArgoTracked);
    api.objects.seed_foreign(
        Kind::AgentService,
        "chat-git",
        service,
        Foreign::ArgoTracked,
    );

    // Now it asks for a digest, which the agent's image has not: the agent that names it would stop being valid.
    let current = api
        .get("/v1/security-profiles/tight")
        .token(&token)
        .send()
        .await;
    let r = api
        .put("/v1/security-profiles/tight")
        .token(&token)
        .replace(&current.etag())
        .json(&security_profile_body("tight"))
        .send()
        .await;
    assert_eq!(r.code(), 409, "{}", r.text());
    assert!(r.is_problem("breaks-agents"));
    assert_eq!(r.json()["agents"], json!(["chat-git"]), "{}", r.text());

    // A change they survive is made.
    let mut titled = loose.clone();
    titled["title"] = json!("Looser");
    let r = api
        .put("/v1/security-profiles/tight")
        .token(&token)
        .replace(&current.etag())
        .json(&titled)
        .send()
        .await;
    assert_eq!(r.code(), 200, "{}", r.text());
}

/// A tool universe is named by the agents whose config names it or a universe that extends it, however far: a change to a parent
/// that an agent naming its grandchild could not survive is refused with that agent, and so is one that makes the universe the
/// agent names extend a bad parent. A change they survive is made.
#[tokio::test]
async fn a_change_to_a_universe_reaches_the_agents_that_name_one_that_extends_it() {
    let (api, token) = Api::seeded().await;
    assert_eq!(
        make_agent(&api, &token, &folder_body("chat")).await.code(),
        201
    );
    // A server at a plain address: only the universe an agent names may allow it, and this one does not.
    let mut plain = open_tool_body("plain");
    plain["url"] = json!("http://plain.elsewhere.example/mcp");
    let r = api
        .put("/v1/tool-servers/plain")
        .token(&token)
        .create()
        .json(&plain)
        .send()
        .await;
    assert_eq!(r.code(), 201, "{}", r.text());
    let universe = |name: &str, extends: &[&str], provider: &str| json!({ "name": name, "extends": extends, "mcpServers": { name: { "provider": provider } } });
    for (name, extends, provider) in [
        ("parent", vec![], "docs"),
        ("child", vec!["parent"], "docs"),
        ("grand", vec!["child"], "docs"),
        ("bad", vec![], "plain"),
    ] {
        let r = api
            .put(&format!("/v1/tool-universes/{name}"))
            .token(&token)
            .create()
            .json(&universe(name, &extends, provider))
            .send()
            .await;
        assert_eq!(r.code(), 201, "{name}: {}", r.text());
    }
    // A GitOps agent whose config names `grand`, which extends `child`, which extends `parent`.
    let source = api.objects.get_agent("chat").await.unwrap().unwrap();
    let mut config = source.config.unwrap().spec;
    config.as_object_mut().unwrap().remove("tools");
    config["toolUniverseRef"] = json!({ "name": "grand" });
    let mut service = source.service.spec.clone();
    service["configRef"] = json!({ "name": "chat-git" });
    api.objects
        .seed_foreign(Kind::AgentConfig, "chat-git", config, Foreign::ArgoTracked);
    api.objects.seed_foreign(
        Kind::AgentService,
        "chat-git",
        service,
        Foreign::ArgoTracked,
    );

    let put = |name: &'static str, body: Value| {
        let api = &api;
        let token = token.clone();
        async move {
            let path = format!("/v1/tool-universes/{name}");
            let current = api.get(&path).token(&token).send().await;
            api.put(&path)
                .token(&token)
                .replace(&current.etag())
                .json(&body)
                .send()
                .await
        }
    };
    // The grandparent's server moves to the plain provider: two hops down, the agent would be refused.
    let r = put("parent", universe("parent", &[], "plain")).await;
    assert_eq!(r.code(), 409, "{}", r.text());
    assert!(r.is_problem("breaks-agents"));
    assert_eq!(r.json()["agents"], json!(["chat-git"]), "{}", r.text());
    // The universe in the middle starts to extend the bad one.
    let r = put("child", universe("child", &["parent", "bad"], "docs")).await;
    assert_eq!(r.code(), 409, "{}", r.text());
    assert_eq!(r.json()["agents"], json!(["chat-git"]), "{}", r.text());
    // The one the agent names, the same.
    let r = put("grand", universe("grand", &["child", "bad"], "docs")).await;
    assert_eq!(r.code(), 409, "{}", r.text());
    assert_eq!(r.json()["agents"], json!(["chat-git"]), "{}", r.text());
    // A change they survive, and one of a universe no agent reaches.
    let mut titled = universe("parent", &[], "docs");
    titled["mcpServers"]["parent"]["include"] = json!(["search"]);
    assert_eq!(put("parent", titled).await.code(), 200);
    let r = put("bad", universe("bad", &[], "docs")).await;
    assert_eq!(r.code(), 200, "{}", r.text());
}

/// The members of a folder agent's form that name a shared object, each with the path of its own object.
const REFERENCES: [(&str, &str); 4] = [
    ("environment", "environments"),
    ("securityProfile", "security-profiles"),
    ("toolUniverse", "tool-universes"),
    ("policy", "policies"),
];

/// `folder_body` naming the four shared objects `name`, with no inline form of what they stand for.
fn sharing_body(agent: &str, name: &str) -> Value {
    let mut body = folder_body(agent);
    body.as_object_mut().unwrap().remove("audience");
    for (field, _) in REFERENCES {
        body[field] = json!(name);
    }
    body
}

/// A create or a replace that names a shared object which is not there is refused as one that names a missing model is:
/// `422` on the field. One that is there is written, read back as a form, and counted as a use.
#[tokio::test]
async fn an_agent_form_names_the_shared_objects_and_goes_back_inline() {
    let (api, token) = Api::seeded().await;

    let r = make_agent(&api, &token, &sharing_body("chat", "gone")).await;
    assert_eq!(r.code(), 422, "{}", r.text());
    let errors = r.json()["errors"].clone();
    for (field, _) in REFERENCES {
        assert!(
            errors
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["field"] == field),
            "{field}: {errors}"
        );
    }

    // The profile asks for a digest and the environment's image has none: the two shared objects are judged together.
    let r = make_agent(&api, &token, &sharing_body("chat", "shared")).await;
    assert_eq!(r.code(), 422, "{}", r.text());
    assert_eq!(
        r.json()["errors"][0]["field"],
        "environment",
        "{}",
        r.text()
    );
    let mut pinned = environment_body("shared");
    pinned["image"]["ref"] = json!(format!(
        "ghcr.io/example/agent:1.0.0@sha256:{}",
        "a".repeat(64)
    ));
    let current = api
        .get("/v1/environments/shared")
        .token(&token)
        .send()
        .await;
    let r = api
        .put("/v1/environments/shared")
        .token(&token)
        .replace(&current.etag())
        .json(&pinned)
        .send()
        .await;
    assert_eq!(r.code(), 200, "{}", r.text());

    let created = make_agent(&api, &token, &sharing_body("chat", "shared")).await;
    assert_eq!(created.code(), 201, "{}", created.text());
    let view = created.json()["representation"]["form"].clone();
    for (field, collection) in REFERENCES {
        assert_eq!(view["form"][field], "shared", "{field}");
        let object = api
            .get(&format!("/v1/{collection}/shared"))
            .token(&token)
            .send()
            .await;
        assert_eq!(object.json()["usedBy"], json!(["chat"]), "{collection}");
    }
    assert_eq!(view["deployment"]["security"], json!({}));

    // A replace with a missing name is refused too, and writes nothing.
    let r = api
        .put("/v1/agents/chat")
        .token(&token)
        .replace(&created.etag())
        .json(&sharing_body("chat", "gone"))
        .send()
        .await;
    assert_eq!(r.code(), 422, "{}", r.text());

    // Back inline: what stopped being shared is the deployment's default again, not nothing.
    let r = api
        .put("/v1/agents/chat")
        .token(&token)
        .replace(&created.etag())
        .json(&folder_body("chat"))
        .send()
        .await;
    assert_eq!(r.code(), 200, "{}", r.text());
    let view = r.json()["representation"]["form"].clone();
    assert_eq!(
        view["deployment"]["security"],
        json!({ "runAsUser": 10001, "runAsGroup": 10001, "fsGroup": 10001 })
    );
    for (field, _) in REFERENCES {
        assert_eq!(view["form"].get(field), None, "{field}");
    }
}

/// (member, collection, the inline member of `folder_body` it cannot stand beside, the body of one of its objects).
fn owner_cases() -> [(&'static str, &'static str, Option<&'static str>, Value); 4] {
    let mut profile = security_profile_body("first");
    profile["images"] = json!({ "requireDigest": false });
    [
        (
            "environment",
            "environments",
            None,
            environment_body("first"),
        ),
        ("securityProfile", "security-profiles", None, profile),
        (
            "toolUniverse",
            "tool-universes",
            None,
            tool_universe_body("first"),
        ),
        ("policy", "policies", Some("audience"), policy_body("first")),
    ]
}

/// The owner-scoped route chooses no shared object: adding or changing one is `422` on the member. What an administrator
/// set is read there, and is kept by a save that sends it back or leaves it out.
#[tokio::test]
async fn an_owner_neither_adds_nor_changes_a_shared_object_and_never_drops_one() {
    for (field, collection, inline, object) in owner_cases() {
        let (api, admin) = Api::seeded().await;
        let orch = api.token("orchestrator", &[AGENTS_OWN, AGENTS_READ_OWNER]);
        for name in ["first", "second"] {
            let mut object = object.clone();
            object["name"] = json!(name);
            let r = api
                .put(&format!("/v1/{collection}/{name}"))
                .token(&admin)
                .create()
                .json(&object)
                .send()
                .await;
            assert_eq!(r.code(), 201, "{field}: {}", r.text());
        }
        let mine = "/v1/owners/alice/agents/mine";
        let mut plain = folder_body("mine");
        plain["owner"] = json!("alice");
        let mut named = plain.clone();
        if let Some(inline) = inline {
            named.as_object_mut().unwrap().remove(inline);
        }
        named[field] = json!("first");
        let refused = |r: &Reply| {
            assert_eq!(r.code(), 422, "{field}: {}", r.text());
            assert_eq!(r.json()["errors"][0]["field"], field, "{}", r.text());
            assert_eq!(r.json()["errors"].as_array().unwrap().len(), 1);
        };

        // Added: on a create and on a replace.
        let r = api
            .put(mine)
            .token(&orch)
            .create()
            .json(&named)
            .send()
            .await;
        refused(&r);
        let created = api
            .put(mine)
            .token(&orch)
            .create()
            .json(&plain)
            .send()
            .await;
        assert_eq!(created.code(), 201, "{field}: {}", created.text());
        let r = api
            .put(mine)
            .token(&orch)
            .replace(&created.etag())
            .json(&named)
            .send()
            .await;
        refused(&r);

        // The administrator sets it, and the owner reads it.
        let set = api
            .put("/v1/agents/mine")
            .token(&admin)
            .replace(&created.etag())
            .json(&named)
            .send()
            .await;
        assert_eq!(set.code(), 200, "{field}: {}", set.text());
        let read = api.get(mine).token(&orch).send().await;
        assert_eq!(
            read.json()["representation"]["form"]["form"][field],
            "first"
        );

        // Changed.
        let mut changed = named.clone();
        changed[field] = json!("second");
        let r = api
            .put(mine)
            .token(&orch)
            .replace(&read.etag())
            .json(&changed)
            .send()
            .await;
        refused(&r);

        // The same name, then left out: kept both times.
        let mut omitted = named.clone();
        omitted.as_object_mut().unwrap().remove(field);
        let mut tag = read.etag();
        for body in [&named, &omitted] {
            let mut body = body.clone();
            body["suspend"] = json!(true);
            let r = api
                .put(mine)
                .token(&orch)
                .replace(&tag)
                .json(&body)
                .send()
                .await;
            assert_eq!(r.code(), 200, "{field}: {}", r.text());
            assert_eq!(r.json()["representation"]["form"]["form"][field], "first");
            tag = r.etag();
        }

        // Left out with the inline member it stands for: refused, not dropped.
        if inline.is_some() {
            let r = api
                .put(mine)
                .token(&orch)
                .replace(&tag)
                .json(&plain)
                .send()
                .await;
            refused(&r);
        }
    }
}
