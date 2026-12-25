//! What the chart refuses of its lists of peers and of the tool probe, by name.

use super::cases::{Case, refused, renders};

/// The peers the operator probes.
pub const TOOLS: &str = r#"json:toolProbe.to=[{"namespaceSelector":{"matchLabels":{"kubernetes.io/metadata.name":"tools"}}}]"#;
/// A DNS of the probe that is accepted.
pub const PROBE_DNS: &str =
    r#"json:toolProbe.dns.to=[{"namespaceSelector":{"matchLabels":{"a":"b"}}}]"#;

/// On top of [`TOOLS`].
pub const ON: &[Case] = &[
    renders(
        "toolProbe on with the NetworkPolicy off: renders with no policy and no dns.to needed",
        &["networkPolicy.enabled=false"],
    ),
    refused(
        "a peer of toolProbe.to must say who",
        "toolProbe.to: a peer needs",
        &[r#"json:toolProbe.to=[{"x":1}]"#],
    ),
    refused(
        "an ipBlock of 0.0.0.0/0 as a probe peer is refused",
        "is every address",
        &[r#"json:toolProbe.to=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#],
    ),
    refused(
        "an ipBlock of ::/0 as a probe peer is refused",
        "is every address",
        &[r#"json:toolProbe.to=[{"ipBlock":{"cidr":"::/0"}}]"#],
    ),
    refused(
        "an ipBlock of 0::/0 is every address and is refused",
        "is every address",
        &[r#"json:toolProbe.to=[{"ipBlock":{"cidr":"0::/0"}}]"#],
    ),
    refused(
        "an ipBlock of 0.0.0.0/00 is every address and is refused",
        "is every address",
        &[r#"json:toolProbe.to=[{"ipBlock":{"cidr":"0.0.0.0/00"}}]"#],
    ),
    refused(
        "an ipBlock without a cidr is refused",
        "an ipBlock needs a cidr",
        &[r#"json:toolProbe.to=[{"ipBlock":{"except":["10.0.0.0/8"]}}]"#],
    ),
    refused(
        "an ipBlock that is not a map is refused",
        "an ipBlock must be a map with a cidr",
        &[r#"json:toolProbe.to=[{"ipBlock":"0.0.0.0/0"}]"#],
    ),
    refused(
        "toolProbe.dns.to: an ipBlock of 0.0.0.0/0 is refused (the DNS rule is never open either)",
        "toolProbe.dns.to: an ipBlock of 0.0.0.0/0 is every address",
        &[r#"json:toolProbe.dns.to=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#],
    ),
    refused(
        "toolProbe.ports must name a port while toolProbe.to is set",
        "toolProbe.ports must name at least one port",
        &["json:toolProbe.ports=[]"],
    ),
    refused(
        "toolProbe.dns must be a map",
        "toolProbe.dns must be a map",
        &["toolProbe.dns=x"],
    ),
    refused(
        "toolProbe.dns is required with the policy on",
        "toolProbe.dns is required",
        &["toolProbe.dns=null"],
    ),
    refused(
        "toolProbe.dns.to is required with the policy on",
        "toolProbe.dns.to is required",
        &["json:toolProbe.dns.to=[]"],
    ),
];

/// Each on a render of its own.
pub const ALONE: &[Case] = &[
    refused(
        "an empty namespaceSelector as a toolProbe peer is refused",
        "toolProbe.to: a namespaceSelector with no matchLabels and no matchExpressions selects every namespace",
        &[r#"json:toolProbe.to=[{"namespaceSelector":{}}]"#, PROBE_DNS],
    ),
    refused(
        "an empty namespaceSelector as an activity peer is refused",
        "activity.to: a namespaceSelector with no matchLabels and no matchExpressions selects every namespace",
        &[
            r#"json:activity.to=[{"namespaceSelector":{}}]"#,
            "activity.tokenSecret.name=agent-bearer",
            r#"json:activity.dns.to=[{"namespaceSelector":{"matchLabels":{"a":"b"}}}]"#,
        ],
    ),
    refused(
        "an empty namespaceSelector as a traces collector peer is refused",
        "otel.to: a namespaceSelector with no matchLabels and no matchExpressions selects every namespace",
        &[
            "tests/otel.values.yaml",
            r#"json:otel.to=[{"namespaceSelector":{}}]"#,
        ],
    ),
    refused(
        "an empty namespaceSelector as a metering broker peer is refused",
        "metering.broker.to: a namespaceSelector with no matchLabels and no matchExpressions selects every namespace",
        &[
            "tests/metering.values.yaml",
            r#"json:metering.broker.to=[{"namespaceSelector":{}}]"#,
        ],
    ),
    refused(
        "an empty namespaceSelector as a registry reader is refused",
        "networkPolicy.registry.allowFrom: a namespaceSelector with no matchLabels and no matchExpressions selects every namespace",
        &[
            "tests/leader.values.yaml",
            r#"json:networkPolicy.registry.allowFrom=[{"namespaceSelector":{}}]"#,
        ],
    ),
    refused(
        "an empty namespaceSelector as a metrics scraper is refused",
        "networkPolicy.metrics.allowFrom: a namespaceSelector with no matchLabels and no matchExpressions selects every namespace",
        &[
            "tests/metrics.values.yaml",
            r#"json:networkPolicy.metrics.allowFrom=[{"namespaceSelector":{}}]"#,
        ],
    ),
    refused(
        "an empty namespaceSelector as an API metrics scraper is refused",
        "api.metrics.allowFrom: a namespaceSelector with no matchLabels and no matchExpressions selects every namespace",
        &[
            "tests/metrics.values.yaml",
            r#"json:api.metrics.allowFrom=[{"namespaceSelector":{}}]"#,
        ],
    ),
    refused(
        "an empty namespaceSelector as an API ingress peer is refused",
        "api.networkPolicy.from: a namespaceSelector with no matchLabels and no matchExpressions selects every namespace",
        &[
            "tests/metrics.values.yaml",
            r#"json:api.networkPolicy.from=[{"namespaceSelector":{}}]"#,
        ],
    ),
    refused(
        "a namespaceSelector of null is refused",
        "toolProbe.to: a namespaceSelector with no matchLabels and no matchExpressions selects every namespace",
        &[
            r#"json:toolProbe.to=[{"namespaceSelector":null}]"#,
            PROBE_DNS,
        ],
    ),
    refused(
        r#"a namespaceSelector of {"matchLabels":{}} is refused"#,
        "toolProbe.to: a namespaceSelector with no matchLabels and no matchExpressions selects every namespace",
        &[
            r#"json:toolProbe.to=[{"namespaceSelector":{"matchLabels":{}}}]"#,
            PROBE_DNS,
        ],
    ),
    refused(
        r#"a namespaceSelector of {"matchExpressions":[]} is refused"#,
        "toolProbe.to: a namespaceSelector with no matchLabels and no matchExpressions selects every namespace",
        &[
            r#"json:toolProbe.to=[{"namespaceSelector":{"matchExpressions":[]}}]"#,
            PROBE_DNS,
        ],
    ),
    refused(
        "an empty namespaceSelector is refused even beside a podSelector",
        "toolProbe.to: a namespaceSelector with no matchLabels and no matchExpressions selects every namespace",
        &[
            r#"json:toolProbe.to=[{"namespaceSelector":{},"podSelector":{"matchLabels":{"a":"b"}}}]"#,
            PROBE_DNS,
        ],
    ),
    refused(
        "an ipBlock of 0.0.0.0/0 as a registry reader is refused",
        "networkPolicy.registry.allowFrom: an ipBlock of 0.0.0.0/0 is every address",
        &[
            "tests/leader.values.yaml",
            r#"json:networkPolicy.registry.allowFrom=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#,
        ],
    ),
    refused(
        "an ipBlock of 0.0.0.0/0 as a metrics scraper is refused",
        "networkPolicy.metrics.allowFrom: an ipBlock of 0.0.0.0/0 is every address",
        &[
            "tests/metrics.values.yaml",
            r#"json:networkPolicy.metrics.allowFrom=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#,
        ],
    ),
    refused(
        "toolProbe.timeoutSecs below 1 is refused",
        "toolProbe.timeoutSecs must be a whole number of seconds from 1 to 60",
        &["toolProbe.timeoutSecs=0"],
    ),
    refused(
        "toolProbe.timeoutSecs above 60 is refused",
        "toolProbe.timeoutSecs must be a whole number of seconds from 1 to 60",
        &["toolProbe.timeoutSecs=61"],
    ),
    refused(
        "toolProbe.timeoutSecs 5.5 is refused (a whole number of seconds)",
        "toolProbe.timeoutSecs must be a whole number of seconds from 1 to 60",
        &[r#"json:toolProbe={"timeoutSecs":5.5}"#],
    ),
    refused(
        "toolProbe.ports 80.5 is refused (a whole number)",
        "toolProbe.ports: 80.5 is not a port number",
        &["json:toolProbe.ports=[80.5]"],
    ),
    refused(
        "toolProbe must be a map",
        "toolProbe must be a map",
        &["toolProbe=null"],
    ),
    refused(
        "toolProbe: a key that is not a setting is refused",
        "toolProbe.foo is not a setting",
        &["toolProbe.foo=1"],
    ),
    refused(
        "toolProbe.to must be a list",
        "toolProbe.to must be a list of NetworkPolicy peers",
        &["toolProbe.to=x"],
    ),
    refused(
        "toolProbe.ports must be port numbers",
        "toolProbe.ports: 70000 is not a port number",
        &["json:toolProbe.ports=[70000]"],
    ),
    refused(
        "toolProbe.dns.ports must name a port",
        "toolProbe.dns.ports must name at least one port",
        &["json:toolProbe.dns.ports=[]"],
    ),
];
