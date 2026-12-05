//! Push notifications and the signed agent card of the A2A server (#75, adam-rs ADR 0030): what `resolve` makes of
//! `interfaces.a2a.push` and `interfaces.a2a.cardSigning`, on which role, and what is refused. The parity with the chart is
//! `parity.rs` (`coder-a2a`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use aap_domain::contract::{self, env};
use aap_ports::{EnvValue, VolumeSource, Workload};
use common::{assert_issue, issues, must_resolve, resolved, set};
use serde_json::{Value, json};

fn lit(w: &Workload, name: &str) -> Option<String> {
    w.container
        .env
        .iter()
        .find(|e| e.name == name)
        .map(|e| match &e.value {
            EnvValue::Literal(v) => v.clone(),
            other => panic!("{name} is not a literal: {other:?}"),
        })
}

fn workload<'a>(r: &'a aap_domain::ResolvedAgent, name: &str) -> &'a Workload {
    r.runtime
        .workloads
        .iter()
        .find(|w| w.name == name)
        .unwrap_or_else(|| panic!("no workload {name}"))
}

fn push(s: &mut Value) {
    set(
        s,
        "/spec/interfaces/a2a/push",
        json!({ "allowedUrls": ["https://hooks.example.com/a2a/", "*.example.org"], "giveUpAfterSecs": 7200, "requestTimeoutSecs": 30 }),
    );
}

fn signing(s: &mut Value) {
    set(
        s,
        "/spec/interfaces/a2a/cardSigning",
        json!({
            "privateKeySecretRef": { "name": "card-key", "key": "key.pem" },
            "keyId": "k1",
            "jku": "https://chat.example.com/.well-known/jwks.json",
        }),
    );
}

const ALL: [&str; 6] = [
    env::A2A_PUSH_ALLOWED_URLS,
    env::A2A_PUSH_GIVE_UP_AFTER_SECS,
    env::A2A_PUSH_REQUEST_TIMEOUT_SECS,
    env::A2A_CARD_SIGNING_KEY_FILE,
    env::A2A_CARD_SIGNING_KEY_ID,
    env::A2A_CARD_SIGNING_JKU,
];

#[test]
fn an_agent_with_neither_is_as_it_was() {
    let r = must_resolve("chat", |_, _| {});
    let w = workload(&r, "chat");
    for name in ALL {
        assert!(lit(w, name).is_none(), "{name}");
    }
    assert!(
        w.volumes
            .iter()
            .all(|v| v.name != contract::CARD_SIGNING_VOLUME)
    );
}

#[test]
fn push_is_the_variables_adam_reads_and_the_unset_ones_are_adams_defaults() {
    let r = must_resolve("chat", |s, _| push(s));
    let w = workload(&r, "chat");
    assert_eq!(
        lit(w, env::A2A_PUSH_ALLOWED_URLS).as_deref(),
        Some("https://hooks.example.com/a2a/,*.example.org")
    );
    assert_eq!(
        lit(w, env::A2A_PUSH_GIVE_UP_AFTER_SECS).as_deref(),
        Some("7200")
    );
    assert_eq!(
        lit(w, env::A2A_PUSH_REQUEST_TIMEOUT_SECS).as_deref(),
        Some("30")
    );
    // never the development switch
    assert!(lit(w, env::A2A_PUSH_ALLOW_PRIVATE).is_none());
    let r = must_resolve("chat", |s, _| {
        set(
            s,
            "/spec/interfaces/a2a/push",
            json!({ "allowedUrls": ["hooks.example.com"] }),
        )
    });
    let w = workload(&r, "chat");
    assert_eq!(
        lit(w, env::A2A_PUSH_ALLOWED_URLS).as_deref(),
        Some("hooks.example.com")
    );
    assert!(lit(w, env::A2A_PUSH_GIVE_UP_AFTER_SECS).is_none());
    assert!(lit(w, env::A2A_PUSH_REQUEST_TIMEOUT_SECS).is_none());
}

#[test]
fn the_signing_key_is_one_file_of_a_secret_mounted_read_only_and_never_a_variable() {
    let r = must_resolve("chat", |s, _| signing(s));
    let w = workload(&r, "chat");
    assert_eq!(
        lit(w, env::A2A_CARD_SIGNING_KEY_FILE).as_deref(),
        Some("/var/run/secrets/card-signing/private-key.pem")
    );
    assert_eq!(lit(w, env::A2A_CARD_SIGNING_KEY_ID).as_deref(), Some("k1"));
    assert_eq!(
        lit(w, env::A2A_CARD_SIGNING_JKU).as_deref(),
        Some("https://chat.example.com/.well-known/jwks.json")
    );
    let volume = w
        .volumes
        .iter()
        .find(|v| v.name == contract::CARD_SIGNING_VOLUME)
        .expect("the key's volume");
    match &volume.source {
        VolumeSource::SecretFile { secret, file, mode } => {
            assert_eq!(
                (secret.name.as_str(), secret.key.as_str()),
                ("card-key", "key.pem")
            );
            assert_eq!(file, "private-key.pem");
            assert_eq!(*mode, 0o440);
        }
        other => panic!("{other:?}"),
    }
    let mount = w
        .container
        .mounts
        .iter()
        .find(|m| m.volume == contract::CARD_SIGNING_VOLUME)
        .expect("its mount");
    assert_eq!(mount.path, "/var/run/secrets/card-signing");
    assert!(mount.read_only);
    // the key is in no variable of the pod, and no other Secret variable was added for it
    for e in &w.container.env {
        if let EnvValue::Secret(r) = &e.value {
            assert_ne!(r.name, "card-key", "{}", e.name);
        }
    }
}

#[test]
fn the_server_settings_go_where_a2a_is_served_and_never_to_a_worker_of_split() {
    let r = must_resolve("chat", |s, _| {
        set(s, "/spec/scaling/topology", json!("split"));
        push(s);
        signing(s);
    });
    let (worker, front) = (workload(&r, "chat"), workload(&r, "chat-front"));
    assert!(lit(front, env::A2A_PUSH_ALLOWED_URLS).is_some());
    assert!(lit(front, env::A2A_CARD_SIGNING_KEY_FILE).is_some());
    assert!(
        front
            .volumes
            .iter()
            .any(|v| v.name == contract::CARD_SIGNING_VOLUME)
    );
    for name in ALL {
        assert!(lit(worker, name).is_none(), "{name} on the worker");
    }
    assert!(
        worker
            .volumes
            .iter()
            .all(|v| v.name != contract::CARD_SIGNING_VOLUME)
    );
}

#[test]
fn a_changed_setting_is_a_new_digest_and_a_new_key_is_one_too() {
    let base = must_resolve("chat", |_, _| {});
    let a = must_resolve("chat", |s, _| push(s));
    let b = must_resolve("chat", |s, _| {
        push(s);
        set(s, "/spec/interfaces/a2a/push/requestTimeoutSecs", json!(31));
    });
    let c = must_resolve("chat", |s, _| signing(s));
    let d = must_resolve("chat", |s, _| {
        signing(s);
        set(
            s,
            "/spec/interfaces/a2a/cardSigning/privateKeySecretRef/name",
            json!("other"),
        );
    });
    let digests = [&base.digest, &a.digest, &b.digest, &c.digest, &d.digest];
    for (i, x) in digests.iter().enumerate() {
        for y in &digests[i + 1..] {
            assert_ne!(x, y);
        }
    }
}

#[test]
fn what_adam_refuses_is_refused_here_with_the_field() {
    let found = issues("chat", |s, _| {
        set(s, "/spec/interfaces/a2a/push", json!({ "allowedUrls": [] }))
    });
    assert_issue(&found, "push.allowedUrls", "push off");
    for (url, why) in [
        ("http://hooks.example.com/", "plain http is refused"),
        ("HTTP://hooks.example.com/", "plain http is refused"),
        ("a,b", "no comma or space"),
        ("a b", "no comma or space"),
    ] {
        let found = issues("chat", |s, _| {
            set(
                s,
                "/spec/interfaces/a2a/push",
                json!({ "allowedUrls": [url] }),
            )
        });
        assert_issue(&found, "push.allowedUrls[0]", why);
    }
    let found = issues("chat", |s, _| {
        set(
            s,
            "/spec/interfaces/a2a/push",
            json!({ "allowedUrls": ["a.example.com", "A.example.com"] }),
        )
    });
    assert_issue(&found, "push.allowedUrls[1]", "twice");
    for (field, bad) in [
        ("giveUpAfterSecs", json!(0)),
        ("giveUpAfterSecs", json!(604_801)),
        ("requestTimeoutSecs", json!(0)),
        ("requestTimeoutSecs", json!(121)),
    ] {
        let found = issues("chat", |s, _| {
            set(
                s,
                "/spec/interfaces/a2a/push",
                json!({ "allowedUrls": ["a.example.com"], field: bad }),
            )
        });
        assert_issue(&found, &format!("push.{field}"), "a whole number from 1 to");
    }
}

#[test]
fn a_push_url_is_measured_in_characters_not_bytes() {
    // `é` is two bytes: 512 characters are 1,024 bytes and are within the schema's `maxLength: 512`.
    let url = |n: usize| format!("a.example.com/{}", "é".repeat(n - "a.example.com/".len()));
    let accepted = resolved("chat", |s, _| {
        set(
            s,
            "/spec/interfaces/a2a/push",
            json!({ "allowedUrls": [url(512)] }),
        )
    });
    assert!(accepted.is_ok(), "{:?}", accepted.err());
    let found = issues("chat", |s, _| {
        set(
            s,
            "/spec/interfaces/a2a/push",
            json!({ "allowedUrls": [url(513)] }),
        )
    });
    assert_issue(&found, "push.allowedUrls[0]", "at most 512 characters");
}

#[test]
fn the_signature_needs_a_key_and_an_https_key_set() {
    for jku in [
        "http://x.example.com/jwks",
        "x.example.com",
        "https://u:p@x.example.com/",
    ] {
        let found = issues("chat", |s, _| {
            signing(s);
            set(s, "/spec/interfaces/a2a/cardSigning/jku", json!(jku));
        });
        assert_issue(&found, "cardSigning.jku", "an https URL");
        assert!(
            found.iter().all(|i| !i.message.contains(":p@")),
            "{found:?}"
        );
    }
    let found = issues("chat", |s, _| {
        signing(s);
        set(
            s,
            "/spec/interfaces/a2a/cardSigning/keyId",
            json!("has space"),
        );
    });
    assert_issue(&found, "cardSigning.keyId", "no space");
    let found = issues("chat", |s, _| {
        signing(s);
        set(
            s,
            "/spec/interfaces/a2a/cardSigning/privateKeySecretRef/key",
            json!(""),
        );
    });
    assert_issue(&found, "cardSigning.privateKeySecretRef", "");
}

#[test]
fn push_and_the_signature_need_a2a_and_an_adam_agent() {
    let found = issues("chat", |s, _| {
        push(s);
        set(s, "/spec/interfaces/a2a/enabled", json!(false));
    });
    assert_issue(&found, "spec.interfaces.a2a.enabled", "A2A is off");
    let found = issues("a2a", |s, _| push(s));
    assert_issue(&found, "interfaces.a2a.push", "serves A2A itself");
    let found = issues("a2a", |s, _| signing(s));
    assert_issue(&found, "interfaces.a2a.cardSigning", "serves A2A itself");
}

#[test]
fn extra_env_may_not_set_any_of_it_and_never_the_private_address_switch() {
    for name in ALL {
        let found = issues("chat", |_, c| {
            set(c, &format!("/spec/extraEnv/{name}"), json!("x"))
        });
        assert_issue(
            &found,
            &format!("spec.extraEnv.{name}"),
            "the operator sets this variable itself",
        );
    }
    let found = issues("chat", |_, c| {
        set(c, "/spec/extraEnv/A2A_PUSH_ALLOW_PRIVATE", json!("true"))
    });
    assert_issue(
        &found,
        "spec.extraEnv.A2A_PUSH_ALLOW_PRIVATE",
        "never sets this variable",
    );
}

#[test]
fn a_volume_may_not_take_the_keys_name_or_path() {
    let volume = |name: &str, path: &str| json!([{ "name": name, "mountPath": path, "scope": "agent", "source": { "persistent": { "size": "1Gi" } } }]);
    let found = issues("chat", |_, c| {
        set(
            c,
            "/spec/environment/volumes",
            volume("card-signing", "/data"),
        )
    });
    assert_issue(
        &found,
        "volumes",
        "the operator uses this volume name itself",
    );
    let found = issues("chat", |_, c| {
        set(
            c,
            "/spec/environment/volumes",
            volume("data", "/var/run/secrets/card-signing/x"),
        )
    });
    assert_issue(
        &found,
        "mountPath",
        "overlaps /var/run/secrets/card-signing",
    );
}
