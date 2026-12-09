use super::*;
use serde_json::json;

fn labels(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn running(start: i64) -> PodFacts {
    PodFacts {
        uid: "u".into(),
        phase: "Running".into(),
        started_at: Some(start),
        ..PodFacts::default()
    }
}

#[test]
fn the_agent_service_is_the_group_the_kind_the_uid_and_a_name_a_line_can_carry() {
    let r = |api: &str, kind: &str, name: &str, uid: &str| OwnerRef {
        api_version: api.into(),
        kind: kind.into(),
        name: name.into(),
        uid: uid.into(),
        controller: true,
    };
    let ours = "agents.vymalo.com/v1alpha1";
    assert_eq!(
        agent_service(&r(ours, "AgentService", "coder", "uid-1")),
        Some("coder")
    );
    // No uid is no identity (a name alone is not one), another group is not ours, another kind is not the
    // service, and a name a line cannot carry is none.
    assert_eq!(agent_service(&r(ours, "AgentService", "coder", "")), None);
    assert_eq!(
        agent_service(&r("v1", "AgentService", "coder", "uid-1")),
        None
    );
    assert_eq!(
        agent_service(&r(ours, "AgentConfig", "coder", "uid-1")),
        None
    );
    assert_eq!(
        agent_service(&r(ours, "AgentService", "co der", "uid-1")),
        None
    );
}

#[test]
fn a_run_pod_an_agent_pod_and_the_egress_proxy() {
    let run = PodFacts {
        labels: labels(&[
            (MANAGED_BY_LABEL, "adam-coder"),
            (COMPONENT_LABEL, "run"),
            (NAME_LABEL, "coder-run"),
            (RUN_LABEL, &run_hash("r1")),
        ]),
        annotations: labels(&[(RUN_ID_ANNOTATION, "r1")]),
        ..PodFacts::default()
    };
    assert_eq!(
        classify(&run),
        Kind::Run {
            service: Some("coder".into()),
            run: Some("r1".into())
        }
    );
    let agent = PodFacts {
        labels: labels(&[
            (MANAGED_BY_LABEL, "aap-operator"),
            (COMPONENT_LABEL, "agent"),
            (INSTANCE_LABEL, "coder"),
        ]),
        ..PodFacts::default()
    };
    assert_eq!(classify(&agent), Kind::Agent);
    let proxy = PodFacts {
        labels: labels(&[
            (MANAGED_BY_LABEL, "aap-operator"),
            (COMPONENT_LABEL, "egress-proxy"),
            (INSTANCE_LABEL, "coder"),
        ]),
        ..PodFacts::default()
    };
    assert_eq!(classify(&proxy), Kind::Skip);
    // The coder's own manager with another component is not a run pod either.
    let other = PodFacts {
        labels: labels(&[(MANAGED_BY_LABEL, "adam-coder"), (COMPONENT_LABEL, "x")]),
        ..PodFacts::default()
    };
    assert_eq!(classify(&other), Kind::Skip);
}

/// adam-rs's `adam-env-kubernetes` `names::run_hash` (at `e8809b4d`), copied for the fixtures only: the label
/// a coder puts on a run pod. The meter never computes it.
fn run_hash(run: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(run.as_bytes())
        .iter()
        .take(6)
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[test]
fn the_run_is_the_annotation_and_never_the_hash_label() {
    // A2A task ids are long; the label is their 12-digit hash and the annotation the id itself.
    let id = "0f3c2a9e-1b7d-8e4a-9c21-6d5b7a8e9f10";
    let run_pod = |labels_: &[(&str, &str)], annotations: &[(&str, &str)]| PodFacts {
        labels: labels(
            &[
                &[
                    (MANAGED_BY_LABEL, "adam-coder"),
                    (COMPONENT_LABEL, "run"),
                    (NAME_LABEL, "coder-run"),
                ],
                labels_,
            ]
            .concat(),
        ),
        annotations: labels(annotations),
        ..PodFacts::default()
    };
    let hash = run_hash(id);
    assert_eq!(hash.len(), 12);
    assert_ne!(hash, id);
    let both = run_pod(&[(RUN_LABEL, &hash)], &[(RUN_ID_ANNOTATION, id)]);
    assert_eq!(
        classify(&both),
        Kind::Run {
            service: Some("coder".into()),
            run: Some(id.into())
        }
    );
    // The label alone is no identity: the pod is a run pod with no run, never one named by its hash.
    for (only_label, annotations) in [
        (run_pod(&[(RUN_LABEL, &hash)], &[]), "none"),
        (
            run_pod(&[(RUN_LABEL, &hash)], &[(RUN_ID_ANNOTATION, "")]),
            "empty",
        ),
    ] {
        assert_eq!(
            classify(&only_label),
            Kind::Run {
                service: Some("coder".into()),
                run: None
            },
            "annotation {annotations}"
        );
    }
}

#[test]
fn a_run_id_the_line_cannot_carry_is_no_identity() {
    let pod = |id: &str| PodFacts {
        labels: labels(&[
            (MANAGED_BY_LABEL, "adam-coder"),
            (COMPONENT_LABEL, "run"),
            (NAME_LABEL, "coder-run"),
            (RUN_LABEL, &run_hash(id)),
        ]),
        annotations: labels(&[(RUN_ID_ANNOTATION, id)]),
        ..PodFacts::default()
    };
    let run_of = |id: &str| match classify(&pod(id)) {
        Kind::Run { run, .. } => run,
        other => panic!("not a run pod: {other:?}"),
    };
    // Whitespace, a character outside the alphabet, and one byte too many: each is no run.
    let too_long = "a".repeat(129);
    for bad in [
        " ",
        "\t",
        "\n",
        "run 1",
        " run1",
        "run1 ",
        "run@example",
        "run\u{e9}",
        too_long.as_str(),
    ] {
        assert_eq!(run_of(bad), None, "{bad:?}");
    }
    // The edges that stay: 128 bytes, and every punctuation the line admits.
    let longest = "a".repeat(128);
    for good in [longest.as_str(), "ctx:1/task-2_3.4"] {
        assert_eq!(run_of(good).as_deref(), Some(good), "{good:?}");
    }
}

#[test]
fn the_annotation_is_the_decimal_grid_value() {
    let w = |v: &str| weight_quarters(&labels(&[(SIZE_WEIGHT_ANNOTATION, v)]));
    assert_eq!(w("0.25"), Some(1));
    assert_eq!(w("0.5"), Some(2));
    assert_eq!(w("1"), Some(4));
    assert_eq!(w("8"), Some(32));
    assert_eq!(w("3"), None);
    assert_eq!(w("0"), None);
    assert_eq!(w("x"), None);
    assert_eq!(weight_quarters(&BTreeMap::new()), None);
}

#[test]
fn the_weights_are_the_domain_grid() {
    let domain: Vec<u32> = aap_domain::SizeWeight::GRID
        .iter()
        .map(|q| u32::from(*q))
        .collect();
    assert_eq!(domain, WEIGHT_GRID.to_vec());
    // Every grid value's Display round-trips through the annotation reader. `SizeWeight` has no public
    // constructor from a quarter count, so the decimal texts are the ones its `Display` documents.
    for (text, quarters) in [
        ("0.25", 1),
        ("0.5", 2),
        ("1", 4),
        ("2", 8),
        ("4", 16),
        ("8", 32),
    ] {
        assert_eq!(
            weight_quarters(&labels(&[(SIZE_WEIGHT_ANNOTATION, text)])),
            Some(quarters)
        );
    }
}

fn affinity(terms: Value) -> Value {
    json!({ "requiredDuringSchedulingIgnoredDuringExecution": { "nodeSelectorTerms": terms } })
}

#[test]
fn one_admitted_value_is_the_node_type() {
    let a = affinity(json!([{ "matchExpressions": [
        { "key": "other", "operator": "In", "values": ["x", "y"] },
        { "key": "node-type", "operator": "In", "values": ["big"] }
    ]}]));
    assert_eq!(node_type(Some(&a), "node-type").as_deref(), Some("big"));
}

#[test]
fn several_values_none_or_a_term_without_the_key_is_unknown() {
    let two = affinity(json!([{ "matchExpressions": [
        { "key": "node-type", "operator": "In", "values": ["big", "std"] }
    ]}]));
    assert_eq!(node_type(Some(&two), "node-type"), None);
    let terms_disagree = affinity(json!([
        { "matchExpressions": [{ "key": "node-type", "operator": "In", "values": ["big"] }] },
        { "matchExpressions": [{ "key": "node-type", "operator": "In", "values": ["std"] }] }
    ]));
    assert_eq!(node_type(Some(&terms_disagree), "node-type"), None);
    let one_term_open = affinity(json!([
        { "matchExpressions": [{ "key": "node-type", "operator": "In", "values": ["big"] }] },
        { "matchExpressions": [{ "key": "zone", "operator": "In", "values": ["a"] }] }
    ]));
    assert_eq!(node_type(Some(&one_term_open), "node-type"), None);
    // Terms are alternatives: a second term that admits `std` lets the pod land on `std`.
    let alternative = affinity(json!([
        { "matchExpressions": [{ "key": "node-type", "operator": "In", "values": ["big"] }] },
        { "matchExpressions": [{ "key": "node-type", "operator": "In", "values": ["big", "std"] }] }
    ]));
    assert_eq!(node_type(Some(&alternative), "node-type"), None);
    // Several `In` on the key within one term are ANDed: the intersection is what is admitted.
    let agree = affinity(json!([
        { "matchExpressions": [{ "key": "node-type", "operator": "In", "values": ["big"] }] },
        { "matchExpressions": [
            { "key": "node-type", "operator": "In", "values": ["big", "std"] },
            { "key": "node-type", "operator": "In", "values": ["big"] },
            { "key": "zone", "operator": "In", "values": ["a"] }
        ] }
    ]));
    assert_eq!(node_type(Some(&agree), "node-type").as_deref(), Some("big"));
    let not_in = affinity(json!([{ "matchExpressions": [
        { "key": "node-type", "operator": "NotIn", "values": ["big"] }
    ]}]));
    assert_eq!(node_type(Some(&not_in), "node-type"), None);
    assert_eq!(node_type(None, "node-type"), None);
    assert_eq!(node_type(Some(&agree), ""), None);
    assert_eq!(node_type(Some(&json!({})), "node-type"), None);
}

fn mins(p: &PodFacts, now: i64) -> Option<std::ops::Range<u64>> {
    minutes(p, now, 0).unwrap().map(|r| r.range)
}

#[test]
fn pending_never_counts_and_idle_running_does() {
    // A Pending pod whose container reports a start (a pod that is still being set up) still never counts.
    let mut p = running(120);
    p.phase = "Pending".into();
    assert_eq!(mins(&p, 1_000), None);
    let mut never = running(120);
    never.started_at = None;
    assert_eq!(minutes(&never, 1_000, 0), Err(Unmetered::NoStart));
    // Started at 02:00, now 02:00:30: the minute is not over.
    assert_eq!(mins(&running(120), 150).map(|r| r.is_empty()), Some(true));
    // Now 03:00: minute 2 is over.
    assert_eq!(mins(&running(120), 180), Some(2..3));
    // Started at 02:59 (second 179), now 03:05: minute 2 was run in, for a second.
    assert_eq!(mins(&running(179), 185), Some(2..3));
}

#[test]
fn a_minute_that_is_not_over_is_never_sent_and_the_skew_holds_the_edge() {
    let p = running(120);
    // Now 03:00:03 with a 5 s skew: minute 2 ended 3 s ago on this clock, which may be ahead: not yet.
    assert_eq!(minutes(&p, 183, 5).unwrap().unwrap().range, 2..2);
    assert_eq!(minutes(&p, 185, 5).unwrap().unwrap().range, 2..3);
    // A finished pod waits for its last minute to be over too, and is then complete.
    let mut done = running(120);
    done.phase = "Succeeded".into();
    done.finished_at = Some(130);
    let early = minutes(&done, 150, 5).unwrap().unwrap();
    assert_eq!((early.range, early.complete), (2..2, false));
    let late = minutes(&done, 185, 5).unwrap().unwrap();
    assert_eq!((late.range, late.complete), (2..3, true));
}

#[test]
fn a_terminating_pod_is_not_billed_into_the_minute_its_grace_ends_in() {
    // Deleted: the grace ends at 04:30 (second 270), in the future. Now is 03:20 (200).
    let mut p = running(120);
    p.has_container_status = true;
    p.deleted_at = Some(270);
    let r = minutes(&p, 200, 5).unwrap().unwrap();
    assert_eq!(
        r.range,
        2..3,
        "minute 3 is not over, and the grace end is not the end"
    );
    assert!(!r.complete);
    // Once the grace end is in the past it is the end: minutes 2, 3 and 4 (second 270 is in minute 4).
    let r = minutes(&p, 400, 5).unwrap().unwrap();
    assert_eq!(r.range, 2..5);
    assert!(r.complete);
    // Every container finished: the last finishedAt wins over the deletion time.
    p.finished_at = Some(190);
    let r = minutes(&p, 400, 5).unwrap().unwrap();
    assert_eq!(r.range, 2..4);
}

#[test]
fn a_finished_pod_ends_at_its_last_finish_and_the_end_is_exclusive() {
    let mut p = running(120);
    p.phase = "Succeeded".into();
    p.finished_at = Some(300);
    // 02:00 to 05:00 exactly: minutes 2, 3 and 4; not 5.
    assert_eq!(mins(&p, 10_000), Some(2..5));
    p.finished_at = Some(301);
    assert_eq!(mins(&p, 10_000), Some(2..6));
    // Finished in the minute it started: that minute counts.
    p.finished_at = Some(125);
    assert_eq!(mins(&p, 10_000), Some(2..3));
    // No finish: the deletion time.
    p.finished_at = None;
    p.deleted_at = Some(250);
    assert_eq!(mins(&p, 10_000), Some(2..5));
}

#[test]
fn a_finished_pod_that_says_when_nowhere_has_no_end() {
    let mut p = running(120);
    p.phase = "Failed".into();
    assert_eq!(minutes(&p, 10_000, 0), Err(Unmetered::NoEnd));
    p.phase = "Succeeded".into();
    assert_eq!(minutes(&p, 10_000, 0), Err(Unmetered::NoEnd));
}

#[test]
fn a_deleted_pod_with_no_status_ends_at_its_deletion() {
    let mut p = running(120);
    p.deleted_at = Some(250);
    assert_eq!(mins(&p, 10_000), Some(2..5));
    p.finished_at = Some(200);
    assert_eq!(mins(&p, 10_000), Some(2..4));
}

#[test]
fn a_pod_whose_app_containers_never_started_has_no_start_and_borrows_none() {
    let mut p = running(0);
    p.started_at = None;
    assert_eq!(minutes(&p, 10_000, 0), Err(Unmetered::NoStart));
    // Pending is Pending, not a missing start.
    p.phase = "Pending".into();
    assert_eq!(minutes(&p, 10_000, 0), Ok(None));
}

#[test]
fn backfill_is_bounded_and_counted() {
    let now = 100_000 * 60;
    let ran = 0..100_000u64;
    let d = due(&ran, None, now);
    assert_eq!(d.send.start, 100_000 - BACKFILL_MINUTES);
    assert_eq!(d.skipped, 100_000 - BACKFILL_MINUTES);
    assert_eq!(d.send.end, 100_000);
    // A cursor inside the window is kept, and nothing is skipped.
    let d = due(&ran, Some(99_990), now);
    assert_eq!((d.send, d.skipped), (99_990..100_000, 0));
    // Everything sent: nothing due.
    let d = due(&ran, Some(100_000), now);
    assert!(d.send.is_empty());
    assert_eq!(d.skipped, 0);
}

#[test]
fn the_same_facts_give_the_same_minutes() {
    let p = running(1_234_567);
    assert_eq!(minutes(&p, 2_000_000, 5), minutes(&p.clone(), 2_000_000, 5));
}
