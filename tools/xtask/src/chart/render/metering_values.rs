//! What the chart refuses of the pod-minute meter (`metering`), by name.

use super::cases::{Case, refused};

/// On top of tests/metering.values.yaml.
pub const WITH_VALUES: &[Case] = &[
    refused(
        "metering.collector.caFile: a key that is not a setting is refused",
        "metering.collector.caFile.value is not a setting",
        &[r#"json:metering.collector.caFile={"value":"/x.pem"}"#],
    ),
    refused(
        "metering.collector.caFile that is not a map is refused",
        "metering.collector.caFile must be a map",
        &["metering.collector.caFile=/x.pem"],
    ),
    refused(
        "metering.collector.caFile without key is refused",
        "metering.collector.caFile needs both configMap and key, or neither",
        &["metering.collector.caFile.configMap=cm"],
    ),
    refused(
        "metering.collector.caFile without configMap is refused",
        "metering.collector.caFile needs both configMap and key, or neither",
        &["metering.collector.caFile.key=ca.pem"],
    ),
    refused(
        "metering.collector.caFile with an http endpoint is refused",
        "metering.collector.caFile needs an https endpoint",
        &[
            "metering.collector.caFile.configMap=cm",
            "metering.collector.caFile.key=ca.pem",
        ],
    ),
    refused(
        "metering.collector.caFile with a bad configMap name is refused",
        "must be names",
        &[
            "metering.collector.caFile.configMap=bad_name",
            "metering.collector.caFile.key=ca.pem",
        ],
    ),
    refused(
        "metering.collector.caFile: an unknown key is refused",
        "is not a setting",
        &[r#"json:metering.collector.caFile={"configMap":"cm","key":"k","extra":"x"}"#],
    ),
    refused(
        "metering.broker: a key that is not a setting is refused",
        "metering.broker.foo is not a setting",
        &["metering.broker.foo=1"],
    ),
    refused(
        "metering.dns: a key that is not a setting is refused",
        "metering.dns.foo is not a setting",
        &["metering.dns.foo=1"],
    ),
    refused(
        "metering.enabled without run pods is refused",
        "metering.enabled needs runPods.enabled and runPods.nodeType.admitted with exactly one value",
        &["runPods.enabled=false"],
    ),
    refused(
        "metering.enabled with two admitted node types is refused",
        "with exactly one value",
        &[r#"json:runPods.nodeType.admitted=["a","b"]"#],
    ),
    refused(
        "metering.enabled with no admitted node type is refused",
        "metering.enabled needs runPods.enabled",
        &[
            "runPods.nodeType.labelKey=",
            "json:runPods.nodeType.admitted=[]",
        ],
    ),
    refused(
        "metering.broker.to emptied is refused",
        "metering.broker.to is required while metering.enabled is true",
        &["json:metering.broker.to=[]"],
    ),
    refused(
        "metering.collector.to emptied is refused",
        "metering.collector.to is required while metering.enabled is true",
        &["json:metering.collector.to=[]"],
    ),
    refused(
        "metering.broker.url unset is refused",
        "metering.broker.url must be an http or https URL",
        &["metering.broker.url="],
    ),
    refused(
        "a broker URL with credentials is refused",
        "metering.broker.url must be an http or https URL",
        &["metering.broker.url=http://user:pass@broker:8080"],
    ),
    refused(
        "a broker URL with a query is refused",
        "metering.broker.url must be an http or https URL",
        &["metering.broker.url=http://broker:8080/?a=1"],
    ),
    refused(
        "a collector endpoint that is not http or https is refused",
        "metering.collector.endpoint must be an http or https URL",
        &["metering.collector.endpoint=ftp://c:4318"],
    ),
    refused(
        "metering without the bearer's Secret is refused",
        "metering.broker.tokenSecret.name and metering.broker.tokenSecret.key are required",
        &["metering.broker.tokenSecret.name="],
    ),
    refused(
        "metering.periodSecs below 5 is refused",
        "metering.periodSecs must be a whole number of seconds from 5 to 300",
        &["metering.periodSecs=4"],
    ),
    refused(
        "metering.source with a space is refused",
        "metering.source must be 1 to 128 of",
        &["metering.source=has space"],
    ),
    refused(
        "metering.broker.port 0 is refused",
        "metering.broker.port: 0 is not a port number",
        &["metering.broker.port=0"],
    ),
    refused(
        "metering.collector.queue 0 is refused",
        "metering.collector.queue must be a whole number from 1 to 1000000",
        &["metering.collector.queue=0"],
    ),
    refused(
        "metering.collector.batch above 10000 is refused",
        "metering.collector.batch must be a whole number from 1 to 10000",
        &["metering.collector.batch=10001"],
    ),
    refused(
        "metering.broker.timeoutSecs above 60 is refused",
        "metering.broker.timeoutSecs must be a whole number of seconds from 1 to 60",
        &["metering.broker.timeoutSecs=61"],
    ),
    refused(
        "metering.dns.to emptied is refused while the policy is on",
        "metering.dns.to and metering.dns.ports are required",
        &["json:metering.dns.to=[]"],
    ),
    refused(
        "an ipBlock of 0.0.0.0/0 as a collector peer is refused",
        "is every address",
        &[r#"json:metering.collector.to=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#],
    ),
];

/// Each on a render of its own.
pub const ALONE: &[Case] = &[
    refused(
        "metering: a key that is not a setting is refused",
        "metering.foo is not a setting",
        &["metering.foo=1"],
    ),
    refused(
        "metering must be a map",
        "metering must be a map",
        &["metering=null"],
    ),
];

/// The chart never holds a token value: one set where only a reference belongs has no place.
pub const NO_TOKEN: &[Case] = &[refused(
    "metering: a token value has no place",
    "metering.broker.tokenSecret.value is not a setting",
    &["metering.broker.tokenSecret.value=hunter2"],
)];
