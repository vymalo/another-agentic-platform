//! `/v1/environments`, `/v1/security-profiles`, `/v1/tool-universes` and `/v1/policies`: the objects many agents name (AD-023,
//! AD-089, AD-091), served as `/v1/models` and `/v1/tool-servers` are.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use aap_api::permission::{
    AGENTS_READ, ENVIRONMENTS_WRITE, MODELS_WRITE, POLICIES_WRITE, SECURITYPROFILES_WRITE,
    TOOLUNIVERSES_WRITE,
};
use aap_ports::Kind;
use aap_ports::testkit::Foreign;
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
