//! What the chart refuses of the activity source, the activator and the drain, by name.

use super::cases::{Case, refused, renders};

/// The agents, the peers the operator asks what work they hold.
pub const PEER: &str = r#"json:activity.to=[{"namespaceSelector":{"matchLabels":{"kubernetes.io/metadata.name":"agents"}},"podSelector":{"matchLabels":{"app":"agent"}}}]"#;
/// Who may call the agents, so who may call the activator.
pub const CALLERS: &str = r#"json:activity.activator.allowFrom=[{"namespaceSelector":{"matchLabels":{"kubernetes.io/metadata.name":"orchestrator"}}}]"#;
/// The source on, with the least it and the activator need.
pub const ON: [&str; 3] = [PEER, CALLERS, "activity.tokenSecret.name=agent-bearer"];

/// On top of [`ON`].
pub const ACTIVATOR: &[Case] = &[
    renders(
        "activity on with one watchNamespaces entry needs no agentTokensSecret.name",
        &[r#"json:watchNamespaces=["team-a"]"#],
    ),
    refused(
        "activity.activator must be a map",
        "activity.activator must be a map",
        &["activity.activator=null"],
    ),
    refused(
        "activity.activator: a key that is not a setting is refused",
        "activity.activator.foo is not a setting",
        &["activity.activator.foo=1"],
    ),
    refused(
        "activity.activator.replicas 0 is refused",
        "activity.activator.replicas must be a whole number from 1 to 20",
        &["activity.activator.replicas=0"],
    ),
    refused(
        "activity.activator.listenPort below 1024 is refused",
        "activity.activator.listenPort: 80 is not usable",
        &["activity.activator.listenPort=80"],
    ),
    refused(
        "activity.activator.metricsPort that is no port is refused",
        "activity.activator.metricsPort: 70000 is not a port number",
        &["activity.activator.metricsPort=70000"],
    ),
    refused(
        "activity.activator.listenPort equal to metricsPort is refused",
        "are both 9090",
        &["activity.activator.listenPort=9090"],
    ),
    refused(
        "activity.activator.agentPort 0 is refused",
        "activity.activator.agentPort: 0 is not a port number",
        &["activity.activator.agentPort=0"],
    ),
    refused(
        "activity.activator.hostSuffix with a scheme is refused",
        "is not a DNS suffix",
        &["activity.activator.hostSuffix=https://x"],
    ),
    refused(
        "activity.activator.router: a key that is not a setting is refused",
        "activity.activator.router.foo is not a setting",
        &["activity.activator.router.foo=1"],
    ),
    refused(
        "activity.activator.router.maxInFlight 0 is refused",
        "activity.activator.router.maxInFlight must be a whole number from 1 to 4096",
        &["activity.activator.router.maxInFlight=0"],
    ),
    refused(
        "activity.activator.router.wakeTimeoutSecs above the CRD's 300 is refused",
        "activity.activator.router.wakeTimeoutSecs must be a whole number from 1 to 300",
        &["activity.activator.router.wakeTimeoutSecs=301"],
    ),
    refused(
        "activity.activator.router.retryAfterSecs that is no number is refused",
        "activity.activator.router.retryAfterSecs must be a whole number",
        &["activity.activator.router.retryAfterSecs=soon"],
    ),
    refused(
        "activity.activator.resources without a cpu limit is refused",
        "activity.activator.resources needs requests and limits for both cpu and memory",
        &["activity.activator.resources.limits.cpu=null"],
    ),
    refused(
        "activity.activator.allowFrom with an ipBlock of 0.0.0.0/0 is refused",
        "is every address",
        &[r#"json:activity.activator.allowFrom=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#],
    ),
];

/// Each on a render of its own.
pub const ALONE: &[Case] = &[
    refused(
        "activity.port 8080 (the A2A port) is refused",
        "activity.port: 8080 is not usable",
        &[PEER, "activity.tokenSecret.name=x", "activity.port=8080"],
    ),
    refused(
        "activity.port below 1024 is refused",
        "activity.port: 1023 is not usable",
        &[PEER, "activity.tokenSecret.name=x", "activity.port=1023"],
    ),
    refused(
        "activity.port 8080 is refused even while the source is off",
        "activity.port: 8080 is not usable",
        &["activity.port=8080"],
    ),
    refused(
        "activity on with several watched namespaces and no agentTokensSecret.name is refused",
        "activity.agentTokensSecret.name is required while activity.to is set and watchNamespaces lists more than one namespace",
        &[
            PEER,
            "activity.tokenSecret.name=agent-bearer",
            r#"json:watchNamespaces=["team-a","team-b"]"#,
        ],
    ),
    refused(
        "activity.to without a bearer Secret is refused",
        "activity.tokenSecret.name and activity.tokenSecret.key are required",
        &[PEER],
    ),
    refused(
        "activity.timeoutSecs above 30 is refused",
        "activity.timeoutSecs must be a whole number of seconds from 1 to 30",
        &[
            PEER,
            "activity.tokenSecret.name=x",
            "activity.timeoutSecs=31",
        ],
    ),
    refused(
        "activity.port 0 is refused",
        "activity.port: 0 is not a port number",
        &[PEER, "activity.tokenSecret.name=x", "activity.port=0"],
    ),
    refused(
        "activity.dns.to emptied is refused while the policy is on",
        "activity.dns.to and activity.dns.ports are required",
        &[
            PEER,
            "activity.tokenSecret.name=x",
            "json:activity.dns.to=[]",
        ],
    ),
    refused(
        "activity: a key that is not a setting is refused",
        "activity.foo is not a setting",
        &["activity.foo=1"],
    ),
    refused(
        "activity must be a map",
        "activity must be a map",
        &["activity=null"],
    ),
    refused(
        "an ipBlock of 0.0.0.0/0 as an activity peer is refused",
        "is every address",
        &[
            "activity.tokenSecret.name=x",
            r#"json:activity.to=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#,
        ],
    ),
    refused(
        "activator on with no callers named and the policy on is refused (it has no authentication of its own)",
        "activity.activator.allowFrom (or api.config.defaults.allowFrom) is required",
        &[PEER, "activity.tokenSecret.name=agent-bearer"],
    ),
    refused(
        "drain.enabled without the activity source is refused",
        "drain.enabled needs the activity source",
        &["drain.enabled=true"],
    ),
    refused(
        "drain must be a map with a boolean enabled",
        "drain must be a map",
        &["drain=null"],
    ),
    refused(
        "activity.activator.allowFrom with an empty namespaceSelector is refused",
        "selects every namespace",
        &[
            PEER,
            "activity.tokenSecret.name=agent-bearer",
            r#"json:activity.activator.allowFrom=[{"namespaceSelector":{}}]"#,
        ],
    ),
];
