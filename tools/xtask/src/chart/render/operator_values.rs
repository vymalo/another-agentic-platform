//! What the chart refuses of the operator's own values, by name, and the edge of what it accepts: the operator would refuse the same at
//! start, and a pod that never starts is the worse way to hear of it.

use super::cases::{Case, omits, refused, writes};

const PROBE_TO: &str = r#"json:toolProbe.to=[{"namespaceSelector":{"matchLabels":{"a":"b"}}}]"#;
const PROBE_DNS: &str =
    r#"json:toolProbe.dns.to=[{"namespaceSelector":{"matchLabels":{"a":"b"}}}]"#;

pub const CASES: &[Case] = &[
    omits(
        "K1: by default the file names no cache claim and no ceiling",
        "cacheAllowedClaims|maxAccessTier",
        &[],
    ),
    writes(
        "K1: cacheAllowedClaims and maxAccessTier become the file's cacheAllowedClaims and maxAccessTier",
        &[
            "^      cacheAllowedClaims:$",
            "^        - \"package-cache\"$",
            "^        - \"other-cache\"$",
            "^      maxAccessTier: \"edits\"$",
        ],
        &[
            "cacheAllowedClaims={package-cache,other-cache}",
            "maxAccessTier=edits",
        ],
    ),
    omits(
        "K1: a ceiling of auto renders nothing",
        "maxAccessTier",
        &["maxAccessTier=auto"],
    ),
    refused(
        "K1: an access tier that is not one is refused",
        "maxAccessTier must be plan, edits, auto or bypass",
        &["maxAccessTier=root"],
    ),
    refused(
        "K1: a cache claim that is not a claim name is refused",
        "is not the name of a PersistentVolumeClaim",
        &["cacheAllowedClaims={Not A Name}"],
    ),
    refused(
        "replicaCount is refused: the key is replicas",
        "replicaCount",
        &["replicaCount=2"],
    ),
    refused(
        "replicas: 0 is refused",
        "replicas must be a whole number",
        &["replicas=0"],
    ),
    refused(
        "replicas: a non-number is refused",
        "replicas must be a whole number",
        &["replicas=abc"],
    ),
    refused(
        "leaderElection: an unknown key is refused",
        "leaderElection.foo is not a setting",
        &["leaderElection.foo=1"],
    ),
    refused(
        "leaderElection: renewSecs must be below leaseSecs",
        "retrySecs < renewSecs < leaseSecs",
        &["replicas=2", "leaderElection.renewSecs=15"],
    ),
    refused(
        "replicas: a fraction is refused",
        "replicas must be a whole number",
        &["replicas=2.5"],
    ),
    // `--set replicas=2.5` is a *string* to Helm (strvals parses no float), so the type check refuses it; a values file, or
    // `--set-json`, is a float, and only the whole-number check refuses that one. Both must be refused: the second is the
    // shape that would render `replicas: 2.5` and leave the Deployment to the API server.
    refused(
        "replicas: a fraction that is a float, as a values file gives it, is refused too",
        "replicas must be a whole number",
        &["json:replicas=2.5"],
    ),
    refused(
        "leaderElection: a retry of 0 is refused (the loop's retry is at least a second)",
        "leaderElection.retrySecs must be a whole number of seconds, at least 1",
        &["replicas=2", "leaderElection.retrySecs=0"],
    ),
    refused(
        "leaderElection: a fraction is refused (the file's three are u64, so the operator would refuse it at start)",
        "whole number of seconds",
        &["replicas=2", r#"json:leaderElection={"leaseSecs":15.5}"#],
    ),
    writes(
        "leaderElection: a whole float renders as the integer the file needs",
        &["leaseSecs: 15$"],
        &["replicas=2", r#"json:leaderElection={"leaseSecs":15.0}"#],
    ),
    refused(
        "with the election on, a pass that could outlive the lease margin is refused",
        "reconcileTimeoutSecs must be below leaseSecs - renewSecs",
        &["replicas=2", "tuning.reconcileTimeoutSecs=5"],
    ),
    refused(
        "with the election on, the probe's budget must fit the pass",
        "does not fit the pass",
        &["replicas=2", PROBE_TO, PROBE_DNS, "toolProbe.timeoutSecs=5"],
    ),
    refused(
        "with the election on, the refusal names the pass the probe needs",
        "tuning.reconcileTimeoutSecs of at least 10",
        &["replicas=2", PROBE_TO, PROBE_DNS, "toolProbe.timeoutSecs=5"],
    ),
    refused(
        "with the election on, the refusal names the lease the pass needs",
        "leaderElection.leaseSecs of at least 21",
        &["replicas=2", PROBE_TO, PROBE_DNS, "toolProbe.timeoutSecs=5"],
    ),
    refused(
        "with the election on, the refusal gives one block that fits",
        "for example leaseSecs: 21, renewSecs: 10, tuning.reconcileTimeoutSecs: 10",
        &["replicas=2", PROBE_TO, PROBE_DNS, "toolProbe.timeoutSecs=5"],
    ),
    refused(
        "with the election on, the refusal offers a shorter probe",
        "Or lower toolProbe.timeoutSecs",
        &["replicas=2", PROBE_TO, PROBE_DNS, "toolProbe.timeoutSecs=5"],
    ),
    writes(
        "with the election on, the refusal's block renders: probe 5 s, pass 10 s, lease 21 s",
        &[
            "^    toolProbe:$",
            "^      enabled: true$",
            "^      timeoutSecs: 5$",
            "^    reconcile:$",
            "^      timeoutSecs: 10$",
            "^      leaseSecs: 21$",
        ],
        &[
            "replicas=2",
            "leaderElection.leaseSecs=21",
            "tuning.reconcileTimeoutSecs=10",
            PROBE_TO,
            PROBE_DNS,
            "toolProbe.timeoutSecs=5",
        ],
    ),
    writes(
        "with the election on, a probe of 1 s fits a pass of 6 s and a lease of 17 s",
        &[
            "^    toolProbe:$",
            "^      enabled: true$",
            "^      timeoutSecs: 1$",
            "^    reconcile:$",
            "^      timeoutSecs: 6$",
            "^      leaseSecs: 17$",
        ],
        &[
            "replicas=2",
            "leaderElection.leaseSecs=17",
            "tuning.reconcileTimeoutSecs=6",
            PROBE_TO,
            PROBE_DNS,
            "toolProbe.timeoutSecs=1",
        ],
    ),
    refused(
        "with the election on, a renew of 15 s moves the lease the refusal names (renew + pass + 1, not pass twice)",
        "for example leaseSecs: 81, renewSecs: 15, tuning.reconcileTimeoutSecs: 65",
        &[
            "replicas=2",
            "leaderElection.leaseSecs=30",
            "leaderElection.renewSecs=15",
            PROBE_TO,
            PROBE_DNS,
            "toolProbe.timeoutSecs=60",
        ],
    ),
    writes(
        "with the election on, the renew-15 block renders: probe 60 s, pass 65 s, lease 81 s, renew 15 s",
        &[
            "^    toolProbe:$",
            "^      enabled: true$",
            "^      timeoutSecs: 60$",
            "^    reconcile:$",
            "^      timeoutSecs: 65$",
            "^      leaseSecs: 81$",
            "^      renewSecs: 15$",
        ],
        &[
            "replicas=2",
            "leaderElection.leaseSecs=81",
            "leaderElection.renewSecs=15",
            "tuning.reconcileTimeoutSecs=65",
            PROBE_TO,
            PROBE_DNS,
            "toolProbe.timeoutSecs=60",
        ],
    ),
    refused(
        "with the election on, a probe timeout set to null is the default 5 s, as the file writes it",
        "toolProbe.timeoutSecs (5) does not fit the pass: the pass keeps 5 s for its other steps, so the probe needs tuning.reconcileTimeoutSecs of at least 10",
        &[
            "replicas=2",
            PROBE_TO,
            PROBE_DNS,
            "toolProbe.timeoutSecs=null",
        ],
    ),
    refused(
        "with the election on, the refusal says the time the controller gives (min(probe, pass - 5), not always 1 s)",
        "give the probe 5 s",
        &[
            "replicas=2",
            "leaderElection.leaseSecs=21",
            "tuning.reconcileTimeoutSecs=10",
            PROBE_TO,
            PROBE_DNS,
            "toolProbe.timeoutSecs=30",
        ],
    ),
    refused(
        "with the election on, a probe of 1 s is still refused at a pass of 4 s, and nothing is cut (the controller gives it 1 s)",
        "give the probe 1 s",
        &["replicas=2", PROBE_TO, PROBE_DNS, "toolProbe.timeoutSecs=1"],
    ),
    refused(
        "with the election on, that refusal names the pass of 6 s a 1 s probe needs",
        "tuning.reconcileTimeoutSecs of at least 6",
        &["replicas=2", PROBE_TO, PROBE_DNS, "toolProbe.timeoutSecs=1"],
    ),
    writes(
        "tuning: null is the defaults, not a nil dereference",
        &["^      timeoutSecs: 4$"],
        &["replicas=2", "tuning=null"],
    ),
    refused(
        "an empty image tag is refused",
        "image.tag is required",
        &["image.tag="],
    ),
    refused(
        "the latest tag is refused",
        "must not be latest",
        &["image.tag=latest"],
    ),
    refused(
        "a malformed digest is refused",
        "image.digest must be sha256",
        &["image.digest=abc"],
    ),
    refused(
        "a default agent image with no digest is refused",
        "defaultAgentImage must be repository:tag@sha256",
        &["defaultAgentImage=ghcr.io/vymalo/another-adam-rs/coder:sha-9a1fd4e"],
    ),
    refused(
        "a default agent image with no tag is refused",
        "defaultAgentImage must be repository:tag@sha256",
        &[
            "defaultAgentImage=ghcr.io/vymalo/another-adam-rs/coder@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ],
    ),
    refused(
        "a default agent image with a short digest is refused",
        "defaultAgentImage must be repository:tag@sha256",
        &["defaultAgentImage=ghcr.io/vymalo/another-adam-rs/coder:sha-9a1fd4e@sha256:abc"],
    ),
    refused(
        "a default agent image tagged latest is refused",
        "must not be tagged latest",
        &[
            "defaultAgentImage=ghcr.io/vymalo/another-adam-rs/coder:latest@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ],
    ),
    refused(
        "a default agent image with white space is refused",
        "defaultAgentImage must be repository:tag@sha256",
        &[
            "defaultAgentImage=ghcr.io/x/y:t g@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ],
    ),
    refused(
        "a watchNamespace that is not one namespace name is refused (watchNamespace is one name)",
        "watchNamespace must be one namespace",
        &["string:watchNamespace=A b"],
    ),
    refused(
        "a token Secret and an ExternalSecret together are refused",
        "the token comes from one place",
        &[
            "registry.tokenSecret.name=t",
            "externalSecrets.enabled=true",
        ],
    ),
    refused(
        "a registry with no one allowed to read it is refused",
        "networkPolicy.registry.allowFrom is required",
        &["registry.tokenSecret.name=t"],
    ),
    refused(
        "a peer that names nothing is refused",
        "a peer needs a namespaceSelector",
        &[
            "registry.tokenSecret.name=t",
            "networkPolicy.registry.allowFrom[0].foo=bar",
        ],
    ),
    // ANR-1339: the operator's two peer lists are checked as every other peer list's (a list, never a map; an ipBlock of every address refused).
    refused(
        "networkPolicy.registry.allowFrom as a map is refused (a peer list is a list)",
        "networkPolicy.registry.allowFrom must be a list of NetworkPolicy peers",
        &[r#"json:networkPolicy.registry.allowFrom={"namespaceSelector":{}}"#],
    ),
    refused(
        "an ipBlock of 0.0.0.0/0 among the registry's readers is refused",
        "networkPolicy.registry.allowFrom: an ipBlock of 0.0.0.0/0 is every address",
        &[
            "registry.tokenSecret.name=t",
            r#"json:networkPolicy.registry.allowFrom=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#,
        ],
    ),
    refused(
        "an ipBlock of 0.0.0.0/0 among the metrics peers is refused",
        "networkPolicy.metrics.allowFrom: an ipBlock of 0.0.0.0/0 is every address",
        &[r#"json:networkPolicy.metrics.allowFrom=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#],
    ),
    refused(
        "an ExternalSecret with no property is refused",
        "externalSecrets.properties.registryToken is required",
        &[
            "externalSecrets.enabled=true",
            "externalSecrets.properties.registryToken=",
            "networkPolicy.enabled=false",
        ],
    ),
    refused(
        "an ExternalSecret store of another kind is refused",
        "must be ClusterSecretStore or SecretStore",
        &[
            "externalSecrets.enabled=true",
            "externalSecrets.secretStoreRef.kind=Other",
            "networkPolicy.enabled=false",
        ],
    ),
    refused(
        "a registry.publicUrl with credentials is refused",
        "registry.publicUrl must be an absolute http(s) URL",
        &["registry.publicUrl=http://u:p@x/"],
    ),
    refused(
        "no API server port is refused",
        "networkPolicy.apiServer.ports must name at least one port",
        &["networkPolicy.apiServer.ports=null"],
    ),
    refused(
        "a tuning key that is not a setting is refused",
        "is not a setting",
        &["tuning.foo=1"],
    ),
    refused(
        "a tuning value below 1 is refused",
        "at least 1",
        &["tuning.concurrency=0"],
    ),
    refused(
        "a tuning value that is not a whole number is refused (the operator's file has u64)",
        "whole number",
        &[r#"json:tuning={"reconcileTimeoutSecs":10.5}"#],
    ),
    writes(
        "a tuning value written as a whole float renders as the integer the file needs",
        &["timeoutSecs: 10$"],
        &[r#"json:tuning={"reconcileTimeoutSecs":10.0}"#],
    ),
    refused(
        "storeCnpg must be a boolean",
        "storeCnpg must be true or false",
        &["storeCnpg=yes"],
    ),
    refused(
        "a missing service account name is refused when none is created",
        "serviceAccount.name is required",
        &["serviceAccount.create=false"],
    ),
    omits(
        "retention: by default the file names no afterDeleteDays (the setting is off unless a deployment sets it)",
        "afterDeleteDays",
        &[],
    ),
    writes(
        "retention: retention.afterDeleteDays is the file's afterDeleteDays",
        &["^    retention:$", "^      afterDeleteDays: 30$"],
        &["retention.afterDeleteDays=30"],
    ),
    writes(
        "retention: 0 days keeps for ever, and is written",
        &["^      afterDeleteDays: 0$"],
        &["retention.afterDeleteDays=0"],
    ),
];
