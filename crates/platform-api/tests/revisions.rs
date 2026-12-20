//! `GET /v1/agents/{name}/revisions` and `/{revision}` (AD-088): the snapshots the operator wrote, read only. The operator's objects
//! are planted with `seed_foreign` and `set_status`, as nothing in the API writes one.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use aap_api::permission;
use aap_ports::Kind;
use aap_ports::testkit::{Foreign, sample_revision};
use common::*;
use serde_json::{Value, json};

async fn agent(api: &Api, token: &str, name: &str) {
    let r = api
        .put(&format!("/v1/agents/{name}"))
        .token(token)
        .create()
        .json(&folder_body(name))
        .send()
        .await;
    assert_eq!(r.code(), 201, "{}", r.text());
}

fn revision(api: &Api, service: &str, number: u32) {
    api.objects.seed_foreign(
        Kind::AgentRevision,
        &format!("{service}-r{number}"),
        sample_revision(service, number),
        Foreign::Unlabelled,
    );
}

fn reproducible(status: &str, reason: &str) -> Value {
    json!({ "conditions": [{
        "type": "Reproducible", "status": status, "reason": reason,
        "message": "m", "lastTransitionTime": "2026-12-20T10:00:00Z",
    }] })
}

#[tokio::test]
async fn the_revisions_of_an_agent_are_listed_newest_first_by_number_and_are_its_own() {
    let (api, admin) = Api::seeded().await;
    agent(&api, &admin, "chat").await;
    agent(&api, &admin, "coder").await;
    for n in [2, 10, 1] {
        revision(&api, "chat", n);
    }
    revision(&api, "coder", 1);

    let r = api
        .get("/v1/agents/chat/revisions")
        .token(&admin)
        .send()
        .await;
    assert_eq!(r.code(), 200, "{}", r.text());
    let rows = r.json()["revisions"].as_array().unwrap().clone();
    let names: Vec<&str> = rows.iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["chat-r10", "chat-r2", "chat-r1"]);
    let row = &rows[1];
    assert_eq!(row["service"], "chat");
    assert_eq!(row["number"], 2);
    assert_eq!(row["configRef"], "chat");
    assert_eq!(row["harness"], "adam-rs");
    assert_eq!(row["image"], "registry.example/agent:1");
    assert_eq!(row["digest"], format!("sha256:{}", "a".repeat(64)));
    assert_eq!(
        row["conditions"],
        json!([]),
        "none before the operator judged it"
    );
    assert!(
        row.get("config").is_none() && row.get("resolved").is_none(),
        "a row has no config: {row}"
    );

    let r = api
        .get("/v1/agents/coder/revisions")
        .token(&admin)
        .send()
        .await;
    assert_eq!(r.json()["revisions"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn an_agent_with_no_revision_has_an_empty_list_and_one_that_is_not_there_is_404_like_its_detail()
 {
    let (api, admin) = Api::seeded().await;
    agent(&api, &admin, "chat").await;
    let r = api
        .get("/v1/agents/chat/revisions")
        .token(&admin)
        .send()
        .await;
    assert_eq!(r.code(), 200);
    assert_eq!(r.json(), json!({ "revisions": [] }));

    let detail = api.get("/v1/agents/nope").token(&admin).send().await;
    let list = api
        .get("/v1/agents/nope/revisions")
        .token(&admin)
        .send()
        .await;
    assert_eq!(list.code(), 404);
    assert!(list.is_problem("not-found"));
    assert_eq!(detail.body, list.body, "byte for byte");
}

#[tokio::test]
async fn one_revision_has_its_spec_its_config_and_the_status_the_operator_wrote() {
    let (api, admin) = Api::seeded().await;
    agent(&api, &admin, "chat").await;
    revision(&api, "chat", 1);
    api.objects.set_status(
        Kind::AgentRevision,
        "chat-r1",
        reproducible("False", "DigestDiffers"),
    );
    let r = api
        .get("/v1/agents/chat/revisions/chat-r1")
        .token(&admin)
        .send()
        .await;
    assert_eq!(r.code(), 200, "{}", r.text());
    let body = r.json();
    let spec = sample_revision("chat", 1);
    assert_eq!(body["name"], "chat-r1");
    assert_eq!(body["number"], 1);
    assert_eq!(body["source"], spec["source"]);
    assert_eq!(body["resolved"], spec["resolved"]);
    assert_eq!(body["config"], spec["config"]);
    assert_eq!(body["conditions"][0]["type"], "Reproducible");
    assert_eq!(body["conditions"][0]["status"], "False");
    assert_eq!(body["status"], reproducible("False", "DigestDiffers"));
}

#[tokio::test]
async fn a_revision_is_404_unless_it_is_this_agents() {
    let (api, admin) = Api::seeded().await;
    agent(&api, &admin, "chat").await;
    agent(&api, &admin, "coder").await;
    revision(&api, "chat", 1);
    let absent = api
        .get("/v1/agents/chat/revisions/chat-r9")
        .token(&admin)
        .send()
        .await;
    assert_eq!(absent.code(), 404);
    assert!(absent.is_problem("not-found"));
    // Another agent's revision, and a name that is no revision at all, are answered as one that is not there.
    for path in [
        "/v1/agents/coder/revisions/chat-r1",
        "/v1/agents/chat/revisions/chat",
        "/v1/agents/nope/revisions/chat-r1",
    ] {
        let r = api.get(path).token(&admin).send().await;
        assert_eq!(r.code(), 404, "{path}: {}", r.text());
        assert!(r.is_problem("not-found"), "{path}");
        assert!(
            !r.text().contains("sha256"),
            "{path}: nothing of the revision"
        );
    }
}

#[tokio::test]
async fn the_revisions_need_platform_agents_read_and_nothing_else_opens_them() {
    let (api, admin) = Api::seeded().await;
    agent(&api, &admin, "chat").await;
    revision(&api, "chat", 1);
    let paths = [
        "/v1/agents/chat/revisions",
        "/v1/agents/chat/revisions/chat-r1",
    ];
    let reader = api.token("reader", &[permission::AGENTS_READ]);
    for path in paths {
        let r = api.get(path).token(&reader).send().await;
        assert_eq!(r.code(), 200, "{path}");
    }
    // The writes, the owner's reads and the secret picker do not open them.
    let others = api.token(
        "others",
        &[
            permission::AGENTS_WRITE,
            permission::AGENTS_OWN,
            permission::AGENTS_READ_OWNER,
            permission::SECRETS_PICK,
            permission::ROUTES_WRITE,
        ],
    );
    for path in paths {
        let r = api.get(path).token(&others).send().await;
        assert_eq!(r.code(), 403, "{path}");
        assert!(r.is_problem("forbidden"), "{path}");
        assert!(r.text().contains(permission::AGENTS_READ), "{path}");
        let r = api.get(path).send().await;
        assert_eq!(r.code(), 401, "{path}");
    }
}

#[tokio::test]
async fn no_write_reaches_a_revision_even_with_every_permission() {
    let (api, admin) = Api::seeded().await;
    agent(&api, &admin, "chat").await;
    revision(&api, "chat", 1);
    let before = api
        .get("/v1/agents/chat/revisions/chat-r1")
        .token(&admin)
        .send()
        .await
        .body;
    for (verb, path) in [
        ("PUT", "/v1/agents/chat/revisions/chat-r1"),
        ("DELETE", "/v1/agents/chat/revisions/chat-r1"),
        ("PUT", "/v1/agents/chat/revisions"),
        ("POST", "/v1/agents/chat/revisions"),
        ("PATCH", "/v1/agents/chat/revisions/chat-r1"),
    ] {
        let r = api
            .request(verb.parse().unwrap(), path)
            .token(&admin)
            .send()
            .await;
        assert_eq!(r.code(), 405, "{verb} {path}: {}", r.text());
        assert_eq!(r.header("allow"), Some("GET, HEAD"), "{verb} {path}");
    }
    let after = api
        .get("/v1/agents/chat/revisions/chat-r1")
        .token(&admin)
        .send()
        .await
        .body;
    assert_eq!(before, after);
}

#[tokio::test]
async fn the_cluster_being_out_is_503_and_not_an_empty_list() {
    let (api, admin) = Api::seeded().await;
    agent(&api, &admin, "chat").await;
    revision(&api, "chat", 1);
    api.objects.set_unavailable(true);
    for path in [
        "/v1/agents/chat/revisions",
        "/v1/agents/chat/revisions/chat-r1",
    ] {
        let r = api.get(path).token(&admin).send().await;
        assert_eq!(r.code(), 503, "{path}: {}", r.text());
        assert!(r.is_problem("unavailable"), "{path}");
    }
}
