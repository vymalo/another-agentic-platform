//! What the chart refuses of the metrics, the autoscaling and the dashboards, by name, and the edge of what it accepts.

use super::cases::{Case, refused, renders};

/// Each on a render of its own.
pub const ALONE: &[Case] = &[
    refused(
        "the operator's ServiceMonitor with no networkPolicy.metrics.allowFrom is refused, by name (the policy would drop the scrape)",
        "metrics.serviceMonitor.enabled needs networkPolicy.metrics.allowFrom",
        &["metrics.serviceMonitor.enabled=true"],
    ),
    renders(
        "the operator's ServiceMonitor with the NetworkPolicy off needs no peer",
        &[
            "metrics.serviceMonitor.enabled=true",
            "networkPolicy.enabled=false",
        ],
    ),
    refused(
        "an interval that is not a duration is refused",
        "metrics.serviceMonitor.interval must be a duration",
        &[
            "metrics.serviceMonitor.enabled=true",
            "networkPolicy.enabled=false",
            "metrics.serviceMonitor.interval=often",
        ],
    ),
    refused(
        "metrics must be a map",
        "metrics.serviceMonitor must be a map",
        &["metrics=null"],
    ),
    // A values file can delete a default with a null. These three cannot be absent, and the refusal says what is missing instead of
    // dying with a nil pointer.
    refused(
        "a null networkPolicy is refused, saying what a null would render",
        "networkPolicy must be a map",
        &["json:networkPolicy=null"],
    ),
    refused(
        "a null externalSecrets is refused, naming the Secret that would never be created",
        "externalSecrets must be a map",
        &["json:externalSecrets=null"],
    ),
    refused(
        "a null registry is refused, naming what the binary would refuse at start",
        "registry must be a map",
        &["json:registry=null"],
    ),
    refused(
        "dashboards.enabled without instanceSelector is refused (the CRD refuses an empty one)",
        "dashboards.instanceSelector is required while dashboards.enabled is true",
        &["dashboards.enabled=true"],
    ),
    refused(
        "dashboards.enabled with an empty folder is refused",
        "dashboards.folder must be the folder",
        &["tests/dashboards.values.yaml", "dashboards.folder="],
    ),
    refused(
        "an unknown dashboards key is refused",
        "dashboards.typo is not a setting",
        &["tests/dashboards.values.yaml", "dashboards.typo=1"],
    ),
    refused(
        "dashboards.labels that is not a map is refused",
        "dashboards.labels must be a map",
        &[
            "tests/dashboards.values.yaml",
            r#"json:dashboards.labels="x""#,
        ],
    ),
];

/// Each on `tests/api.values.yaml`.
pub const WITH_API: &[Case] = &[
    refused(
        "the API's ServiceMonitor with no api.metrics.allowFrom is refused, by name (the policy would drop the scrape)",
        "api.metrics.serviceMonitor.enabled needs api.metrics.allowFrom",
        &["api.metrics.serviceMonitor.enabled=true"],
    ),
    renders(
        "the API's ServiceMonitor with the API's NetworkPolicy off needs no peer",
        &[
            "api.metrics.serviceMonitor.enabled=true",
            "api.networkPolicy.enabled=false",
        ],
    ),
    refused(
        "the API's metrics port may not be the API's port",
        "api.metrics.port must differ",
        &["api.metrics.port=8080"],
    ),
    refused(
        "the API's metrics port may not be the health port",
        "api.metrics.port must differ",
        &["api.metrics.port=8081"],
    ),
    refused(
        "the API's metrics port must be a port",
        "api.metrics.port: 70000 is not a port number",
        &["api.metrics.port=70000"],
    ),
    refused(
        "a peer of api.metrics.allowFrom must say who",
        "api.metrics.allowFrom: a peer needs",
        &[r#"json:api.metrics.allowFrom=[{"x":1}]"#],
    ),
    refused(
        "an API interval that is not a duration is refused",
        "api.metrics.serviceMonitor.interval must be a duration",
        &[
            "api.metrics.serviceMonitor.enabled=true",
            "api.networkPolicy.enabled=false",
            "api.metrics.serviceMonitor.interval=soon",
        ],
    ),
    refused(
        "METRICS_ADDR is read by nothing since ANR-970, as the other two addresses are",
        "api.extraEnv: METRICS_ADDR is read by nothing",
        &[r#"json:api.extraEnv=[{"name":"METRICS_ADDR","value":"0.0.0.0:1"}]"#],
    ),
    refused(
        "api.autoscaling.minReplicas of 0 is refused",
        "api.autoscaling.minReplicas must be a whole number of at least 1",
        &[
            "api.autoscaling.enabled=true",
            "api.autoscaling.minReplicas=0",
        ],
    ),
    refused(
        "api.autoscaling.maxReplicas below minReplicas is refused",
        "api.autoscaling.maxReplicas must be a whole number of at least minReplicas",
        &[
            "api.autoscaling.enabled=true",
            "api.autoscaling.minReplicas=3",
            "api.autoscaling.maxReplicas=2",
        ],
    ),
    refused(
        "an api.autoscaling CPU target above 100 is refused",
        "api.autoscaling.targetCPUUtilizationPercentage must be a whole number from 1 to 100",
        &[
            "api.autoscaling.enabled=true",
            "api.autoscaling.targetCPUUtilizationPercentage=101",
        ],
    ),
    refused(
        "an unknown api.autoscaling key is refused",
        "api.autoscaling.nope is not a setting",
        &["api.autoscaling.enabled=true", "api.autoscaling.nope=1"],
    ),
    refused(
        "api.autoscaling must be a map",
        "api.autoscaling must be a map",
        &[r#"json:api.autoscaling="on""#],
    ),
];
