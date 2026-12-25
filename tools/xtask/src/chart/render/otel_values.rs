//! What the chart refuses of the traces (`otel`, `api.otel`) and of signing, by name, and the edge of what it accepts.

use super::cases::{Case, refused, renders};

const TO: &str = r#"json:otel.to=[{"podSelector":{"matchLabels":{"a":"b"}}}]"#;
const API_TO: &str = r#"json:api.otel.to=[{"podSelector":{"matchLabels":{"a":"b"}}}]"#;

/// The operator's traces on, with the least they need.
pub const ON: [&str; 3] = [
    "otel.enabled=true",
    "otel.endpoint=http://c:4318/v1/traces",
    TO,
];
/// The API's traces on, with the least they need.
pub const API_ON: [&str; 4] = [
    super::API,
    "api.otel.enabled=true",
    "api.otel.endpoint=http://c:4318/v1/traces",
    API_TO,
];

/// Each on a render of its own.
pub const ALONE: &[Case] = &[
    refused(
        "signing: a block with some of its three keys is refused, naming them",
        "signing: issuer.url, issuer.audience and sidecar.image are set together or not at all",
        &["signing.issuer.url=https://broker.agents.svc"],
    ),
    refused(
        "signing: resources with no sidecar named are refused",
        "signing.sidecar.resources is set and issuer.url, issuer.audience and sidecar.image are not",
        &[r#"json:signing.sidecar.resources={"limits":{"memory":"64Mi"}}"#],
    ),
    refused(
        "signing: a sidecar image without a tag and a digest is refused",
        "signing.sidecar.image must be repository:tag@sha256",
        &[
            "tests/signing.values.yaml",
            "signing.sidecar.image=ghcr.io/x/run-signer:0.0.0",
        ],
    ),
    refused(
        "signing: resources that are not a map are refused",
        "signing.sidecar.resources must be a map",
        &[
            "tests/signing.values.yaml",
            r#"json:signing.sidecar.resources="x""#,
        ],
    ),
    renders(
        "otel on, the NetworkPolicy off: renders with no policy and no peer needed",
        &[
            "otel.enabled=true",
            "otel.endpoint=http://c:4318/v1/traces",
            "networkPolicy.enabled=false",
        ],
    ),
    renders(
        "api off: api.otel is not checked",
        &["api.otel.enabled=true", "api.otel.endpoint=nonsense"],
    ),
    refused("otel must be a map", "otel must be a map", &["otel=null"]),
    refused(
        "otel.enabled must be a boolean",
        "otel.enabled must be true or false",
        &["otel.enabled=yes"],
    ),
    refused(
        "otel on with no endpoint is refused",
        "otel.endpoint is required when otel.enabled is true",
        &["otel.enabled=true", TO],
    ),
    refused(
        "otel.endpoint http://user:pw@c:4318/v1/traces is refused (no user name, password, query, fragment or other scheme)",
        "otel.endpoint is required when otel.enabled is true",
        &[
            "otel.enabled=true",
            "otel.endpoint=http://user:pw@c:4318/v1/traces",
            TO,
        ],
    ),
    refused(
        "otel.endpoint http://c:4318/v1/traces?token=x is refused (no user name, password, query, fragment or other scheme)",
        "otel.endpoint is required when otel.enabled is true",
        &[
            "otel.enabled=true",
            "otel.endpoint=http://c:4318/v1/traces?token=x",
            TO,
        ],
    ),
    refused(
        "otel.endpoint http://c:4318/v1/traces#frag is refused (no user name, password, query, fragment or other scheme)",
        "otel.endpoint is required when otel.enabled is true",
        &[
            "otel.enabled=true",
            "otel.endpoint=http://c:4318/v1/traces#frag",
            TO,
        ],
    ),
    refused(
        "otel.endpoint ftp://c/v1/traces is refused (no user name, password, query, fragment or other scheme)",
        "otel.endpoint is required when otel.enabled is true",
        &["otel.enabled=true", "otel.endpoint=ftp://c/v1/traces", TO],
    ),
    refused(
        "otel.endpoint c:4318 is refused (no user name, password, query, fragment or other scheme)",
        "otel.endpoint is required when otel.enabled is true",
        &["otel.enabled=true", "otel.endpoint=c:4318", TO],
    ),
    refused(
        "otel on with the NetworkPolicy on and no peers is refused (a rule with ports and no to is open egress)",
        "otel.to is required while otel.enabled is true",
        &["otel.enabled=true", "otel.endpoint=http://c:4318/v1/traces"],
    ),
    renders(
        "otel.headersSecret with an https endpoint renders",
        &[
            "otel.enabled=true",
            "otel.endpoint=https://c:4318/v1/traces",
            "otel.headersSecret.name=h",
            "otel.headersSecret.key=k",
            TO,
        ],
    ),
];

/// Each on `tests/api.values.yaml`.
pub const WITH_API: &[Case] = &[
    renders(
        "api.otel on, the API's NetworkPolicy off: renders with no peer needed",
        &[
            "api.otel.enabled=true",
            "api.otel.endpoint=http://c:4318/v1/traces",
            "api.networkPolicy.enabled=false",
        ],
    ),
    refused(
        "api.otel must be a map",
        "api.otel must be a map",
        &["api.otel=null"],
    ),
    refused(
        "api.otel on with no endpoint is refused",
        "api.otel.endpoint is required when api.otel.enabled is true",
        &["api.otel.enabled=true", API_TO],
    ),
    refused(
        "api.otel on with the policy on and no peers is refused",
        "api.otel.to is required while api.otel.enabled is true",
        &[
            "api.otel.enabled=true",
            "api.otel.endpoint=http://c:4318/v1/traces",
        ],
    ),
    refused(
        "api.otel: a userinfo in the endpoint is refused",
        "api.otel.endpoint is required",
        &[
            "api.otel.enabled=true",
            "api.otel.endpoint=http://u:p@c/v1/traces",
            API_TO,
        ],
    ),
    refused(
        "api.extraEnv may not set an OTEL_ name",
        "api.extraEnv: OTEL_SDK_DISABLED is the chart",
        &[r#"json:api.extraEnv=[{"name":"OTEL_SDK_DISABLED","value":"true"}]"#],
    ),
    refused(
        "api.extraEnv may not set an AAP_OTEL_ name",
        "api.extraEnv: AAP_OTEL_HEADERS_FILE is the chart",
        &[r#"json:api.extraEnv=[{"name":"AAP_OTEL_HEADERS_FILE","value":"/x"}]"#],
    ),
];

/// Each on [`ON`].
pub const OTEL: &[Case] = &[
    refused(
        "otel: a key that is not a setting is refused",
        "otel.foo is not a setting",
        &["otel.foo=1"],
    ),
    refused(
        "an ipBlock of 0.0.0.0/0 as the collector is refused",
        "is every address",
        &[r#"json:otel.to=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#],
    ),
    refused(
        "an ipBlock of ::/0 as the collector is refused",
        "is every address",
        &[r#"json:otel.to=[{"ipBlock":{"cidr":"::/0"}}]"#],
    ),
    refused(
        "otel.dns.to: an ipBlock of 0.0.0.0/0 is refused (the DNS rule is never open either)",
        "otel.dns.to: an ipBlock of 0.0.0.0/0 is every address",
        &[r#"json:otel.dns.to=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#],
    ),
    refused(
        "otel: an ipBlock without a cidr is refused",
        "an ipBlock needs a cidr",
        &[r#"json:otel.to=[{"ipBlock":{"except":["10.0.0.0/8"]}}]"#],
    ),
    refused(
        "a peer of otel.to must say who",
        "otel.to: a peer needs",
        &[r#"json:otel.to=[{"x":1}]"#],
    ),
    refused(
        "otel.ports must name a port",
        "otel.ports must name at least one port",
        &["json:otel.ports=[]"],
    ),
    refused(
        "otel.ports must be port numbers",
        "otel.ports: 70000 is not a port number",
        &["json:otel.ports=[70000]"],
    ),
    refused(
        "otel.sampler must be one the exporter has",
        "otel.sampler must be always_on, always_off or traceidratio",
        &["otel.sampler=jaeger_remote"],
    ),
    refused(
        "otel.samplerRatio must be from 0 to 1",
        "otel.samplerRatio must be a number from 0 to 1",
        &["otel.samplerRatio=1.5"],
    ),
    refused(
        "otel.resourceAttributes keys are a closed list",
        "otel.resourceAttributes.user.email is not allowed",
        &[r#"otel.resourceAttributes.user\.email=a"#],
    ),
    refused(
        "otel.resourceAttributes values are names",
        "otel.resourceAttributes.k8s.cluster.name must match",
        &[r#"otel.resourceAttributes.k8s\.cluster\.name=a b"#],
    ),
    refused(
        "otel.headersSecret needs both name and key",
        "otel.headersSecret needs both name and key, or neither",
        &["otel.headersSecret.name=h"],
    ),
    refused(
        "otel.headersSecret with a plain http endpoint is refused (a token would go out in clear)",
        "otel.headersSecret needs an https endpoint",
        &["otel.headersSecret.name=h", "otel.headersSecret.key=k"],
    ),
    refused(
        "otel.certificate needs both configMap and key",
        "otel.certificate needs both configMap and key, or neither",
        &["otel.certificate.key=ca.pem"],
    ),
    refused(
        "otel.headersSecret.name must be a name",
        "must be names",
        &["otel.headersSecret.name=a/b", "otel.headersSecret.key=k"],
    ),
    refused(
        "otel.dns.to is required with the policy on (the operator's policy has no DNS rule)",
        "otel.dns.to is required",
        &["json:otel.dns.to=[]"],
    ),
    refused(
        "otel.dns.ports must name a port",
        "otel.dns.ports must name at least one port",
        &["json:otel.dns.ports=[]"],
    ),
];

/// Each on [`API_ON`].
pub const API_OTEL: &[Case] = &[
    refused(
        "api.otel: a key that is not a setting is refused (dns is the operator's)",
        "api.otel.dns is not a setting",
        &["json:api.otel.dns={}"],
    ),
    refused(
        "api.otel: an ipBlock of 0.0.0.0/0 is refused",
        "is every address",
        &[r#"json:api.otel.to=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#],
    ),
    refused(
        "api.otel: a bad sampler is refused",
        "api.otel.sampler must be",
        &["api.otel.sampler=nope"],
    ),
    refused(
        "api.otel: headersSecret with only a name is refused",
        "api.otel.headersSecret needs both",
        &["api.otel.headersSecret.name=h"],
    ),
    refused(
        "api.otel.headersSecret with a plain http endpoint is refused (a token would go out in clear)",
        "api.otel.headersSecret needs an https endpoint",
        &[
            "api.otel.headersSecret.name=h",
            "api.otel.headersSecret.key=k",
        ],
    ),
    refused(
        "api.extraEnv may not set POD_NAME while api.otel is on",
        "api.extraEnv: POD_NAME is the chart",
        &[r#"json:api.extraEnv=[{"name":"POD_NAME","value":"x"}]"#],
    ),
    refused(
        "api.extraVolumes may not take the name of the chart's otel volume while api.otel is on",
        "volume of api.otel: name yours otherwise",
        &[r#"json:api.extraVolumes=[{"name":"otel-ca","emptyDir":{}}]"#],
    ),
    refused(
        "api.extraVolumeMounts may not mount under the chart's otel paths while api.otel is on",
        "where api.otel mounts its headers and CA bundle",
        &[
            r#"json:api.extraVolumes=[{"name":"x","emptyDir":{}}]"#,
            r#"json:api.extraVolumeMounts=[{"name":"x","mountPath":"/etc/aap/otel/more"}]"#,
        ],
    ),
];
