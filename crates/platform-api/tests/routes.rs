//! `/v1/routes`: an `AgentRoute` puts one agent on hostnames (AD-090). Served as the shared kinds are, with two differences: no
//! agent names a route, and a write needs `platform:agents.read` too, so the caller can see the agent they expose.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use aap_api::permission::{AGENTS_READ, AGENTS_WRITE, MODELS_WRITE, ROUTES_WRITE};
use aap_ports::Kind;
use aap_ports::testkit::Foreign;
use common::*;
use serde_json::json;

#[tokio::test]
async fn a_route_is_created_read_listed_replaced_and_deleted() {
    let api = Api::new();
    let writer = api.token("w", &[ROUTES_WRITE, AGENTS_READ]);
    let reader = api.token("r", &[AGENTS_READ]);
    let body = route_body("web");

    let created = api
        .put("/v1/routes/web")
        .token(&writer)
        .create()
        .json(&body)
        .send()
        .await;
    assert_eq!(created.code(), 201, "{}", created.text());
    assert_eq!(created.header("location"), Some("/v1/routes/web"));
    let detail = created.json();
    assert_eq!(detail["managedBy"], "dashboard");
    // No agent names a route.
    assert_eq!(detail["usedBy"], json!([]));
    assert_eq!(detail["usedByCount"], 0);
    let form = &detail["representation"]["form"];
    assert_eq!(form["agent"], "chat");
    assert_eq!(form["provider"], "internal");
    assert_eq!(form["public"], false);

    let got = api.get("/v1/routes/web").token(&reader).send().await;
    assert_eq!(got.code(), 200);
    assert_eq!(got.etag(), created.etag());
    let list = api.get("/v1/routes").token(&reader).send().await;
    assert_eq!(list.json()["routes"].as_array().unwrap().len(), 1);

    // The same body again is a replace, with the token; a stale token is 412; a create of what is there is 409.
    let mut changed = body.clone();
    changed["public"] = json!(true);
    changed["tlsSecret"] = json!("web-tls");
    let replaced = api
        .put("/v1/routes/web")
        .token(&writer)
        .replace(&created.etag())
        .json(&changed)
        .send()
        .await;
    assert_eq!(replaced.code(), 200, "{}", replaced.text());
    assert_eq!(
        replaced.json()["representation"]["form"]["tlsSecret"],
        "web-tls"
    );
    let stale = api
        .put("/v1/routes/web")
        .token(&writer)
        .replace(&created.etag())
        .json(&body)
        .send()
        .await;
    assert_eq!(stale.code(), 412);
    let twice = api
        .put("/v1/routes/web")
        .token(&writer)
        .create()
        .json(&body)
        .send()
        .await;
    assert_eq!(twice.code(), 409);

    let no_tag = api.delete("/v1/routes/web").token(&writer).send().await;
    assert_eq!(no_tag.code(), 428);
    let gone = api
        .delete("/v1/routes/web")
        .token(&writer)
        .replace(&replaced.etag())
        .send()
        .await;
    assert_eq!(gone.code(), 204);
    assert_eq!(
        api.get("/v1/routes/web").token(&reader).send().await.code(),
        404
    );
}

#[tokio::test]
async fn the_status_the_operator_wrote_is_shown() {
    let api = Api::new();
    let writer = api.token("w", &[ROUTES_WRITE, AGENTS_READ]);
    let made = api
        .put("/v1/routes/web")
        .token(&writer)
        .create()
        .json(&route_body("web"))
        .send()
        .await;
    assert_eq!(made.code(), 201);
    assert!(
        made.json().get("status").is_none(),
        "none before the operator wrote one"
    );
    api.objects.set_status(
        Kind::AgentRoute,
        "web",
        json!({ "observedGeneration": 1, "conditions": [
            { "type": "Accepted", "status": "True", "reason": "Accepted", "message": "ok", "lastTransitionTime": "2026-11-14T10:00:00Z" },
            { "type": "Programmed", "status": "False", "reason": "NotExposed", "message": "none provider", "lastTransitionTime": "2026-11-14T10:00:00Z" },
        ] }),
    );
    let got = api.get("/v1/routes/web").token(&writer).send().await;
    let conditions = got.json()["status"]["conditions"].clone();
    assert_eq!(conditions[0]["type"], "Accepted");
    assert_eq!(conditions[1]["reason"], "NotExposed");
    // The operator's status write does not make the caller's token stale.
    assert_eq!(got.etag(), made.etag());
}

#[tokio::test]
async fn a_write_needs_the_route_permission_and_the_right_to_read_agents() {
    let api = Api::new();
    let body = route_body("web");
    // Only the route permission: the caller cannot see the agent they expose.
    let blind = api.token("blind", &[ROUTES_WRITE]);
    let r = api
        .put("/v1/routes/web")
        .token(&blind)
        .create()
        .json(&body)
        .send()
        .await;
    assert_eq!(r.code(), 403);
    assert_eq!(r.json()["permission"], AGENTS_READ);
    // Agent write is not route write, and no other write is.
    for held in [
        vec![AGENTS_WRITE, AGENTS_READ],
        vec![MODELS_WRITE, AGENTS_READ],
    ] {
        let token = api.token("other", &held);
        let r = api
            .put("/v1/routes/web")
            .token(&token)
            .create()
            .json(&body)
            .send()
            .await;
        assert_eq!(r.code(), 403, "{held:?}");
        assert_eq!(r.json()["permission"], ROUTES_WRITE);
    }
    // A reader reads and cannot delete.
    let reader = api.token("r", &[AGENTS_READ]);
    let r = api
        .delete("/v1/routes/web")
        .token(&reader)
        .replace("\"x\"")
        .send()
        .await;
    assert_eq!(r.code(), 403);
    // Nothing was made.
    let admin = api.admin();
    assert_eq!(
        api.get("/v1/routes").token(&admin).send().await.json()["routes"],
        json!([])
    );
}

#[tokio::test]
async fn a_token_with_every_permission_but_the_route_write_is_refused() {
    let api = Api::new();
    let held: Vec<&str> = aap_api::permission::ALL
        .iter()
        .copied()
        .filter(|p| *p != ROUTES_WRITE)
        .collect();
    let token = api.token("all-but", &held);
    let r = api
        .put("/v1/routes/web")
        .token(&token)
        .create()
        .json(&route_body("web"))
        .send()
        .await;
    assert_eq!(r.code(), 403);
    assert_eq!(r.json()["permission"], ROUTES_WRITE);
}

#[tokio::test]
async fn a_route_the_crd_would_refuse_is_a_422_on_its_field() {
    let api = Api::new();
    let writer = api.token("w", &[ROUTES_WRITE, AGENTS_READ]);
    let nine: Vec<String> = (1..=9)
        .map(|i| format!("h{i}.agents.example.com"))
        .collect();
    for (field, value, on) in [
        ("hostnames", json!([]), "hostnames"),
        ("hostnames", json!(nine), "hostnames"),
        ("hostnames", json!(["*.agents.example.com"]), "hostnames[0]"),
        ("hostnames", json!(["Chat"]), "hostnames[0]"),
        ("hostnames", json!(["nodot"]), "hostnames[0]"),
        (
            "hostnames",
            json!(["a.agents.example.com", "a.agents.example.com"]),
            "hostnames[1]",
        ),
        ("agent", json!("Chat"), "agent"),
        ("provider", json!(""), "provider"),
        ("tlsSecret", json!("Not A Name"), "tlsSecret"),
    ] {
        let mut body = route_body("web");
        body[field] = value;
        let r = api
            .put("/v1/routes/web")
            .token(&writer)
            .create()
            .json(&body)
            .send()
            .await;
        assert_eq!(r.code(), 422, "{field}: {}", r.text());
        assert!(
            r.json()["errors"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["field"] == on),
            "{field}: {}",
            r.text()
        );
    }
    // A member the form does not have is refused, and so is a name that is not the path's.
    let mut body = route_body("web");
    body["agentRef"] = json!({ "name": "chat" });
    let r = api
        .put("/v1/routes/web")
        .token(&writer)
        .create()
        .json(&body)
        .send()
        .await;
    assert!(matches!(r.code(), 400 | 422), "{}", r.text());
    let r = api
        .put("/v1/routes/other")
        .token(&writer)
        .create()
        .json(&route_body("web"))
        .send()
        .await;
    assert_eq!(r.code(), 422);
}

#[tokio::test]
async fn a_route_gitops_owns_is_read_and_never_written() {
    let api = Api::new();
    let writer = api.token("w", &[ROUTES_WRITE, AGENTS_READ]);
    api.objects.seed_foreign(
        Kind::AgentRoute,
        "git",
        json!({ "agentRef": { "name": "chat" }, "hostnames": ["git.agents.example.com"], "providerRef": { "name": "internal" } }),
        Foreign::Unlabelled,
    );
    let got = api.get("/v1/routes/git").token(&writer).send().await;
    assert_eq!(got.code(), 200);
    assert_eq!(got.json()["managedBy"], "gitops");
    let r = api
        .put("/v1/routes/git")
        .token(&writer)
        .replace(&got.etag())
        .json(&route_body("git"))
        .send()
        .await;
    assert_eq!(r.code(), 409, "{}", r.text());
    let r = api
        .delete("/v1/routes/git")
        .token(&writer)
        .replace(&got.etag())
        .send()
        .await;
    assert_eq!(r.code(), 409);
}
