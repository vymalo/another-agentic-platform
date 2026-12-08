//! The owner's limit (`defaults.maxAgentsPerOwner`, and the header `Owner-Agent-Limit` that lowers it): a save that gives an
//! owner one agent more than the limit is a `409` `owner-limit` with the limit and the count; a replace of an agent the owner
//! has is never refused for it; an agent being deleted does not count; another owner's agents do not count. The positive
//! cases are here as well as the refusals, or a limit that refuses everything reads as green.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use aap_api::permission;
use aap_platform_api::CorsOrigins;
use aap_ports::memory::{MemoryAuthenticator, MemoryObjects};
use common::*;
use serde_json::json;

const OWN: &[&str] = &[permission::AGENTS_OWN, permission::AGENTS_READ_OWNER];

/// An API whose deployment allows `limit` agents per owner (none: no limit), with the model `gateway` made.
async fn api_with(limit: Option<u32>) -> (Api, String) {
    let mut defaults = defaults();
    defaults.max_agents_per_owner = limit;
    let api = Api::over(
        MemoryObjects::in_namespace(NS),
        MemoryAuthenticator::new(),
        defaults,
        CorsOrigins::none(),
    );
    offer_everything(&api.objects);
    let admin = api.admin();
    let r = api
        .put("/v1/models/gateway")
        .token(&admin)
        .create()
        .json(&model_body("gateway"))
        .send()
        .await;
    assert_eq!(r.code(), 201, "{}", r.text());
    (api, admin)
}

async fn make(api: &Api, token: &str, owner: &str, name: &str, header: Option<&str>) -> Reply {
    let mut call = api
        .put(&format!("/v1/owners/{owner}/agents/{name}"))
        .token(token)
        .create()
        .json(&folder_body(name));
    if let Some(value) = header {
        call = call.header("owner-agent-limit", value);
    }
    call.send().await
}

#[tokio::test]
async fn the_deployment_limit_refuses_the_agent_past_it_and_names_the_limit() {
    let (api, admin) = api_with(Some(2)).await;
    let orch = api.token("orchestrator", OWN);
    assert_eq!(make(&api, &orch, "alice", "a1", None).await.code(), 201);
    assert_eq!(make(&api, &orch, "alice", "a2", None).await.code(), 201);

    let r = make(&api, &orch, "alice", "a3", None).await;
    assert_eq!(r.code(), 409, "{}", r.text());
    assert!(r.is_problem("owner-limit"), "{}", r.text());
    assert_eq!(r.json()["limit"], 2);
    assert_eq!(r.json()["agentCount"], 2);
    let r = api.get("/v1/agents/a3").token(&admin).send().await;
    assert!(
        r.is_problem("not-found"),
        "nothing is written when the limit refuses"
    );

    // Another owner has a limit of their own.
    assert_eq!(make(&api, &orch, "bob", "b1", None).await.code(), 201);
}

#[tokio::test]
async fn a_replace_of_an_agent_the_owner_has_is_not_refused_at_the_limit() {
    let (api, _) = api_with(Some(1)).await;
    let orch = api.token("orchestrator", OWN);
    let r = make(&api, &orch, "alice", "a1", None).await;
    assert_eq!(r.code(), 201);
    let mut form = folder_body("a1");
    form["suspend"] = json!(true);
    let r = api
        .put("/v1/owners/alice/agents/a1")
        .token(&orch)
        .replace(&r.etag())
        .json(&form)
        .send()
        .await;
    assert_eq!(r.code(), 200, "{}", r.text());
}

#[tokio::test]
async fn the_header_lowers_the_limit_and_never_raises_it() {
    let (api, _) = api_with(Some(3)).await;
    let orch = api.token("orchestrator", OWN);
    assert_eq!(
        make(&api, &orch, "alice", "a1", Some("1")).await.code(),
        201
    );
    let r = make(&api, &orch, "alice", "a2", Some("1")).await;
    assert!(r.is_problem("owner-limit"), "{}", r.text());
    assert_eq!(r.json()["limit"], 1);

    assert_eq!(
        make(&api, &orch, "alice", "a2", Some("10")).await.code(),
        201
    );
    assert_eq!(
        make(&api, &orch, "alice", "a3", Some("10")).await.code(),
        201
    );
    let r = make(&api, &orch, "alice", "a4", Some("10")).await;
    assert!(r.is_problem("owner-limit"), "{}", r.text());
    assert_eq!(
        r.json()["limit"],
        3,
        "the deployment's limit wins over a higher header"
    );
}

#[tokio::test]
async fn with_no_deployment_limit_the_header_alone_limits() {
    let (api, _) = api_with(None).await;
    let orch = api.token("orchestrator", OWN);
    for name in ["a1", "a2", "a3"] {
        assert_eq!(make(&api, &orch, "alice", name, None).await.code(), 201);
    }
    let r = make(&api, &orch, "alice", "a4", Some("3")).await;
    assert!(r.is_problem("owner-limit"), "{}", r.text());
}

#[tokio::test]
async fn a_header_that_is_not_a_limit_is_refused() {
    let (api, _) = api_with(None).await;
    let orch = api.token("orchestrator", OWN);
    for bad in ["0", "-1", "two", ""] {
        let r = make(&api, &orch, "alice", "a1", Some(bad)).await;
        assert_eq!(r.code(), 400, "{bad:?}: {}", r.text());
    }
}

#[tokio::test]
async fn a_deleted_agent_frees_its_place() {
    let (api, _) = api_with(Some(1)).await;
    let orch = api.token("orchestrator", OWN);
    let r = make(&api, &orch, "alice", "a1", None).await;
    assert_eq!(r.code(), 201);
    let r = api
        .delete("/v1/owners/alice/agents/a1")
        .token(&orch)
        .replace(&r.etag())
        .send()
        .await;
    assert!(matches!(r.code(), 202 | 204), "{}", r.text());
    assert_eq!(make(&api, &orch, "alice", "a2", None).await.code(), 201);
}

#[tokio::test]
async fn the_admin_route_counts_an_agent_given_to_an_owner() {
    let (api, admin) = api_with(Some(1)).await;
    let orch = api.token("orchestrator", OWN);
    assert_eq!(make(&api, &orch, "alice", "a1", None).await.code(), 201);
    let mut form = folder_body("x1");
    form["owner"] = json!("alice");
    let r = api
        .put("/v1/agents/x1")
        .token(&admin)
        .create()
        .json(&form)
        .send()
        .await;
    assert!(r.is_problem("owner-limit"), "{}", r.text());
}

#[tokio::test]
async fn the_shipped_defaults_have_no_limit() {
    // The example configuration's defaults (tests/common) set no `maxAgentsPerOwner`: a deployment that says nothing has no limit.
    assert_eq!(defaults().max_agents_per_owner, None);
    let (api, _) = api_with(None).await;
    let orch = api.token("orchestrator", OWN);
    for i in 0..12 {
        let r = make(&api, &orch, "alice", &format!("a{i}"), None).await;
        assert_eq!(r.code(), 201, "{}", r.text());
    }
}
